//! The checkout routes of the provider adapters (the claim contract, extended):
//! the offers, a checkout's provider session, another surface for it, abandoning it, ending a
//! recurring plan, the providers' webhooks, and the hourly reconcile that reads pending
//! checkouts back from their provider so a lost webhook only delays the months.
//!
//! A provider event becomes an [`Outcome`], and [`apply`] turns it into the payment side's state
//! through the paths the dev provider uses too (`payments::approve`, `payments::record_reversal`):
//! every transition ignores what already happened, so events may come twice, late or out of
//! order. A checkout is found by our reference, else by any provider object linked to it
//! (`provider_objects`: sessions, PaymentIntents, subscriptions, mandates, payments); an event
//! naming nothing of ours is read back once from the provider before it is dropped.

use azlin_proto::args;
use azlin_proto::hrana::{HranaError, HttpPost, Row, Stmt, Tx, TxError};
use azlin_proto::payment_events::Late;
use serde_json::{json, Value};

use super::{
    offers, ordered, AdapterError, Amount, Checkout, MethodOffer, OfferCtx, Outcome, OutcomeKind,
    Payer, PayerError, Provider, SessionRequest, SurfaceKind, WebhookError,
};
use azlin_contract::{AbandonAnswer, AbandonWire, CheckoutId, CheckoutRefusal, IdempotentScope};

use crate::idempotent::{Committed, Kept, Once};
use crate::money_seal::{self, Sale};
use crate::{db_err, log_err, payments, tx_err, ApiResult, Request, Response, Service};

/// How long a provider session is open for paying (Stripe takes 30 minutes to 24 hours).
pub const SESSION_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(3600);
/// The free month before a recurring plan's first charge.
pub const FREE_DAYS: azlin_proto::units::Days = azlin_proto::units::Days::new(30);
/// How often the tick reads pending checkouts back from their providers.
pub const RECONCILE_EVERY_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(3600);
/// How many pending checkouts one reconcile reads (the rest wait for the next).
pub const RECONCILE_BATCH: i64 = 20;
/// A pending provider checkout older than this is over (sessions end after 1 to 7 days).
pub const PENDING_DAYS: azlin_proto::units::Days = azlin_proto::units::Days::new(8);
/// The most provider objects one event links to a checkout.
const MAX_OBJECTS: usize = 16;

/// The checkout found by our reference.
const BY_REF: &str = "select * from checkouts where provider = ? and provider_ref = ?";
/// The checkout of a provider object.
const BY_OBJECT: &str = "select c.* from provider_objects po join checkouts c on c.id = po.checkout_id where po.provider = ? and po.object_id in";
const LINK: &str =
    "insert or ignore into provider_objects(provider, object_id, checkout_id, day) values(?,?,?,?)";
const OBJECTS_OF: &str = "select object_id from provider_objects where checkout_id = ? limit 64";
/// The provider objects of a checkout (capped): which of them are payments.
const OBJECTS_BY_PROVIDER: &str =
    "select object_id from provider_objects where provider = ? and checkout_id = ? limit ?";
/// The payments of a checkout already booked as second payments ([`payments::LATE_SECOND_PAYMENT`]).
const SECOND_PAYMENTS_BOOKED: &str = "select provider_ref from payment_events where checkout_id = ? and kind = 'paid' and action = ?";
/// The objects of a checkout linked on or after a day, in the order they were linked, capped: the
/// sessions a surface switch may have left open (a session ends within [`SESSION_SECS`]).
const RECENT_OBJECTS: &str = "select object_id from provider_objects where provider = ? and checkout_id = ? and day >= ? order by rowid limit ?";
/// The pseudo-provider and the object of the one `provider_objects` row that holds the reconcile's
/// cursor ([`cursor_keep`]): where its walk over the pending checkouts stands, in the control database
/// and not in one Worker isolate's memory. No existing table holds a `(created_at, id)` position:
/// `service_status` is the heartbeat the watcher alerts on, a lease is deleted when its run ends,
/// `capacity_status` is one row of the capacity gate, `alert_marks` is the watcher's own memory (it
/// deletes the marks it does not make), `webhook_events` is written by payments.rs alone (the RF5
/// gate), and a table of its own is a second schema move after the one batch (control.sql is pinned
/// at its version). The row's readers ask for a real provider's id or for the objects of a checkout,
/// so it is none's; its `checkout_id` is the last checkout the batch before read, and its `day` the day
/// it was written.
///
/// X-MONEY5B-2, FOR THE NEXT SCHEMA BATCH (control.sql has no VERSION+2 until it): the cursor gets its own one-row
/// table, `create table if not exists reconcile_cursor (id integer primary key check (id = 1), after_created_at integer
/// not null, after_id text not null, written_day integer not null)`; [`cursor_read`] reads `after_created_at, after_id`
/// from it (no join with `checkouts`), [`cursor_keep`] writes it with `insert or replace` and clears it with `delete`;
/// the batch's migration deletes the old row (`delete from provider_objects where provider = 'reconcile'`); the table
/// gets its `authority.rs` row (the token server's role only, no node grant: `Use::Money`) and its `stamps.rs` row
/// (`written_day`: the Worker's clock, a day); `OBJECTS_OF` and the other readers of `provider_objects` then meet
/// none of this module's own rows. Until then the row below stays a documented misuse of `provider_objects`.
const CURSOR_PROVIDER: &str = "reconcile";
const CURSOR_OBJECT: &str = "cursor";
/// How many of a checkout's objects the two reads above take.
const OBJECTS_READ: i64 = 64;
/// The most replaced sessions one reconcile ends for a checkout.
const SWEEP_MAX: usize = 4;
/// The most earlier payments of a checkout read back to tell a second payment from the first.
const SECOND_PAYMENT_READS: usize = 4;
/// Why the month of a plan is not counted: the plan is not approved any more (a chargeback or a
/// refund of its whole month reached it on another isolate after this one read it).
const PLAN_CHANGED: &str = "the plan was reversed or ended meanwhile";
const PERIOD_SEEN: &str = "select 1 as seen from payment_events where checkout_id = ? and kind = 'paid' and provider_ref = ? limit 1";
const DECLINE_SEEN: &str = "select 1 as seen from payment_events where checkout_id = ? and kind = 'declined' and provider_ref = ? limit 1";

/// A stored provider checkout, as the routes need it.
#[derive(Debug, Clone)]
pub(crate) struct Stored {
    pub id: String,
    pub status: String,
    pub provider: Option<String>,
    pub provider_ref: Option<String>,
    pub provider_method: Option<String>,
    pub provider_session: Option<String>,
    pub mandate_ref: Option<String>,
    pub recurring: bool,
    pub recurring_ended: bool,
    pub amount_cents: i64,
    pub currency: String,
    pub tier: String,
    pub months: i64,
    pub vat_country: Option<String>,
    pub issue_key_hash: Option<String>,
    /// What it may take, and its seal ([`money_seal`]).
    pub sale: Sale,
    pub mac: Option<String>,
}

impl Stored {
    fn of(r: &Row<'_>) -> Stored {
        Stored {
            id: r.str("id"),
            status: r.str("status"),
            provider: r.opt_str("provider"),
            provider_ref: r.opt_str("provider_ref"),
            provider_method: r.opt_str("provider_method"),
            provider_session: r.opt_str("provider_session"),
            mandate_ref: r.opt_str("mandate_ref"),
            recurring: r.i64("recurring") == 1,
            recurring_ended: r.opt_i64("recurring_ended").is_some(),
            amount_cents: r.i64("amount_cents"),
            currency: r.opt_str("currency").unwrap_or_else(|| "EUR".into()),
            tier: r.str("tier"),
            months: r.i64("months"),
            vat_country: r.opt_str("vat_country"),
            issue_key_hash: r.opt_str("issue_key_hash"),
            sale: Sale::of(&r.str("id"), r),
            mac: r.opt_str("mac"),
        }
    }
}

async fn stored<H: HttpPost>(svc: &Service<H>, id: &str) -> Result<Stored, Response> {
    let rows = svc
        .dbs
        .biz
        .query("select * from checkouts where id = ?", args![id])
        .await
        .map_err(db_err)?;
    rows.first()
        .map(|r| Stored::of(&r))
        .ok_or_else(|| Response::error(404, "no_such_checkout", "unknown checkout"))
}

/// The return pages the provider sends the payer to (pay.azlin.io's, and this server's in the
/// local stack): `{"success", "cancel", "pending"}`.
pub fn returns_json<H: HttpPost>(svc: &Service<H>) -> Value {
    let (ok, cancel, pending) = svc.providers.returns();
    json!({"success": ok, "cancel": cancel, "pending": pending})
}

/// The surfaces of `query`'s `surfaces` (`fields,page,browser`); unknown names are ignored.
fn surfaces_of(list: Option<String>) -> Vec<SurfaceKind> {
    list.unwrap_or_default()
        .split(',')
        .filter_map(|s| SurfaceKind::parse(s.trim()))
        .collect()
}

/// `GET /v1/checkout/options?tier&months&country&currency&surfaces&recurring`: which providers and
/// methods to show, in which order, with the price and the legal texts; 404 on a server without
/// providers (the apps then pay on the v1 page).
pub async fn options<H: HttpPost>(svc: &Service<H>, req: &Request, now: i64) -> ApiResult {
    if svc.providers.is_empty() {
        let why = "this token server has no payment options";
        return Err(Response::error(404, "not_found", why));
    }
    let tier = azlin_proto::prices::normalize_id(&req.query_param("tier").unwrap_or_default());
    let months = match req.query_param("months") {
        Some(m) => m
            .trim()
            .parse::<i64>()
            .map_err(|_| Response::error(400, "bad_months", "months is no number"))?,
        None => 1,
    };
    let upper = |name: &str, default: &str| {
        let v = req
            .query_param(name)
            .unwrap_or_default()
            .trim()
            .to_ascii_uppercase();
        if v.len() == 2 || (name == "currency" && v.len() == 3) {
            v
        } else {
            default.to_string()
        }
    };
    let country = upper("country", "DE");
    // a country Azlin does not sell to is said before anything is ordered
    if let Some(c) = azlin_tax::Country::parse(&country) {
        crate::tax::refuse_country(&svc.dbs.biz, &svc.tax_trust(now).await?, c).await?;
    }
    let asked = Some(upper("currency", "")).filter(|c| c.len() == 3);
    let recurring = req
        .query_param("recurring")
        .is_some_and(|v| v == "1" || v == "true");
    let surfaces = surfaces_of(req.query_param("surfaces"));
    // the price first, in every currency the checkout may charge: each method's amount limits
    // and fee are checked against it
    let view = crate::tiers::view(svc, now).await;
    let ladder = view.active(now);
    let base = ladder
        .as_ref()
        .map_or_else(|| crate::cash::CURRENCY.to_string(), |l| l.currency.clone());
    let tier_of = ladder.as_ref().and_then(|l| l.tier(&tier));
    let wanted = asked
        .or_else(|| local_currency(svc, &country))
        .filter(|c| view.sells_in(c));
    let currencies = currencies_for(wanted.as_deref(), &base, |c| {
        match (ladder.as_ref(), tier_of) {
            (_, Some(t)) => t.price(c).is_some(),
            (Some(l), None) => !l.tiers.is_empty() && l.tiers.iter().all(|t| t.price(c).is_some()),
            (None, None) => false,
        }
    });
    let prices: Vec<Amount> = tier_of
        .map(|t| {
            currencies
                .iter()
                .filter_map(|c| Some(Amount::new(c, t.amount_cents(c, months)?)))
                .collect()
        })
        .unwrap_or_default();
    let ladder_methods = tier_of.map(|t| t.methods.clone()).unwrap_or_default();
    let ctx = OfferCtx {
        country: &country,
        currencies: currencies.clone(),
        base: &base,
        recurring,
        months,
        prices: prices.clone(),
        ladder_methods: &ladder_methods,
        surfaces: &surfaces,
    };
    let offered = offers(&svc.providers, &ctx);
    // the pills: each method once, in the country's order, through its cheapest provider
    let order: Vec<Value> = ordered(&offered)
        .into_iter()
        .map(|(m, p)| json!({"method": m.method, "provider": p, "rank": m.rank}))
        .collect();
    let mut list: Vec<Value> = Vec::new();
    for o in &offered {
        let mut j = o.to_json();
        // SEPA Direct Debit is the default way to pay
        j["default"] = json!(o.provider.ends_with("gocardless"));
        j["return"] = returns_json(svc);
        list.push(j);
    }
    // cash by post where this server takes it (CONTRACT cash v1): a slip on paper, no pages
    if svc.config().cash.is_some() {
        list.push(
            json!({"provider": crate::cash::METHOD, "kind": "processor", "default": false,
                         "methods": [{"method": crate::cash::METHOD, "surfaces": ["paper"],
                                      "settles": "post", "recurring": false}]}),
        );
    }
    if !list.iter().any(|o| o["default"] == true) {
        if let Some(first) = list.first_mut() {
            first["default"] = json!(true);
        }
    }
    // what the answer is for: the declared country and the currency its prices are in (the
    // payer's own where the ladder has a row in it, else the ladder's)
    let shown_in = prices.first().map_or_else(
        || currencies.first().cloned().unwrap_or_else(|| base.clone()),
        |a| a.currency.clone(),
    );
    let mut out = json!({"country": country, "currency": shown_in, "offers": list, "order": order,
                         "legal": crate::tiers::legal()});
    // the price in the payer's currency where the ladder has it, else in its own, with the VAT
    // the checkout will book for this country (the tax module's own provisional booking)
    if let Some(amount) = prices.first() {
        let declared = json!({"country": country, "vat_country": country});
        let vat = crate::tax::provisional(
            &svc.dbs.biz,
            &svc.tax_trust(now).await?,
            req,
            &declared,
            None,
            &tier,
            months,
            amount.minor,
            now,
        )
        .await?;
        out["price"] = json!({"amount_cents": amount.minor, "currency": amount.currency,
                              "vat_rate_permille": vat.entry.rate_permille, "vat_cents": vat.entry.vat,
                              "vat_included": true});
    }
    Ok(Response::json(200, out))
}

/// The currency of `country`'s payers, as the payment methods registry has it; none for a country
/// without its own entry.
pub(crate) fn local_currency<H: HttpPost>(svc: &Service<H>, country: &str) -> Option<String> {
    let c = svc.providers.registry.country(country)?;
    (c.code == country && !c.currency.is_empty()).then(|| c.currency.clone())
}

/// The currencies a checkout may charge, the payer's own first: `wanted` where the ladder has a
/// price in it (`priced`), then the ladder's own (`base`).
pub(crate) fn currencies_for(
    wanted: Option<&str>,
    base: &str,
    priced: impl Fn(&str) -> bool,
) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(w) = wanted.filter(|w| *w != base && priced(w)) {
        out.push(w.to_string());
    }
    out.push(base.to_string());
    out
}

/// What a checkout body asks of a provider, checked against what this server offers.
#[derive(Debug, Clone)]
pub(crate) struct Choice {
    pub provider: String,
    /// The registry's method id (`card`, `sepa_debit`, `blik`, ...).
    pub method: String,
    /// The currency the offer charges in (`PLN`): the session's and the checkout's.
    pub currency: String,
    /// The provider's own id for it, which the session names.
    pub provider_type: String,
    /// The provider converts the euro charge into the payer's currency (a one-off BLIK).
    pub convert: bool,
    /// The price ladder's method it is sold as (a debit is `sepa`).
    pub ladder_method: &'static str,
    pub surface: SurfaceKind,
    pub recurring: bool,
    /// The payer's declared country, the session's.
    pub country: String,
    /// The payer's identity, only for a method whose provider wants it in our request: handed to
    /// the adapter for the session and dropped with the checkout's request.
    pub payer: Option<Payer>,
    /// The payer lets us charge this way to pay again (a credits top-up's `keep_method`).
    pub keep: bool,
}

/// A `payer` in a checkout whose method takes none (the dev page, cash by post): refused, so an
/// anonymous method stays anonymous.
fn refuse_payer(body: &Value) -> Result<(), Response> {
    payer_of(body, &[]).map(|_| ())
}

/// The checkout body's `payer` for a method whose provider wants `wanted`: the answer names the
/// fields and never a value.
fn payer_of(body: &Value, wanted: &[&str]) -> Result<Option<Payer>, Response> {
    let list = |fields: &[String]| fields.join(", ");
    Payer::of_body(body, wanted).map_err(|e| match e {
        PayerError::Required(f) => {
            let why = format!(
                "this way to pay needs the payer's {}, sent once to the provider and kept nowhere",
                list(&f)
            );
            Response::error(400, "payer_required", why)
        }
        PayerError::Unexpected(f) => {
            let why = format!(
                "this way to pay takes no {}: the provider asks on its own page, or nobody does",
                list(&f)
            );
            Response::error(400, "payer_unexpected", why)
        }
        PayerError::Invalid(f) => {
            Response::error(400, "payer_invalid", format!("not a valid {}", list(&f)))
        }
    })
}

/// The provider part of `POST /v1/checkout`; none for a v1 checkout (no `provider`, or the dev
/// provider's `fake`). `currencies` are what the checkout may charge (the payer's own first; a
/// renewal's locked one), `base` the ladder's own.
pub(crate) fn choice<H: HttpPost>(
    svc: &Service<H>,
    body: &Value,
    currencies: &[String],
    base: &str,
) -> Result<Option<Choice>, Response> {
    let Some(provider) = body.get("provider").and_then(Value::as_str) else {
        refuse_payer(body)?;
        return Ok(None);
    };
    // the dev provider pays on the v1 page; cash by post is Azlin's own, on paper
    if provider == "fake" || provider == crate::cash::METHOD {
        refuse_payer(body)?;
        return Ok(None);
    }
    let p = svc.providers.get(provider).ok_or_else(|| {
        Response::error(
            400,
            "bad_provider",
            "this token server offers no such provider",
        )
    })?;
    let wanted = body.get("method").and_then(Value::as_str).unwrap_or("");
    let recurring = body
        .get("recurring")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let months = body.get("months").and_then(Value::as_i64).unwrap_or(1);
    // the declared country of residence (the VAT evidence's), whose methods are offered
    let country =
        crate::tax::declared_country(body).map_or_else(|| "DE".to_string(), |c| c.to_string());
    // the price itself is checked by the checkout
    let ctx = OfferCtx {
        country: &country,
        currencies: currencies.to_vec(),
        base,
        recurring,
        months,
        ..OfferCtx::default()
    };
    let offered = offered(svc, p, wanted, &ctx).ok_or_else(|| {
        Response::error(
            400,
            "bad_method",
            format!("{provider} takes no {wanted} here"),
        )
    })?;
    let payer = payer_of(body, &offered.identity_in_app)?;
    let ladder_method = super::ladder_method(&svc.providers.registry, &offered.method)
        .ok_or_else(|| Response::error(400, "bad_method", "unknown payment method"))?;
    let surface = match body.get("surface").and_then(Value::as_str) {
        Some(name) => SurfaceKind::parse(name)
            .filter(|s| offered.surfaces.contains(s))
            .ok_or_else(|| {
                Response::error(
                    400,
                    "surface_unavailable",
                    format!("{provider} cannot show {name} for {wanted}"),
                )
            })?,
        None => *offered.surfaces.first().ok_or_else(|| {
            Response::error(400, "surface_unavailable", "no surface for this method")
        })?,
    };
    if body.get("withdrawal_consent").and_then(Value::as_bool) != Some(true) {
        let why = "the service starts at once; consent to losing the withdrawal right is required";
        return Err(Response::error(400, "consent_required", why));
    }
    Ok(Some(Choice {
        provider: p.keys.id.clone(),
        convert: offered.presented_in.is_some(),
        currency: offered.currency,
        method: offered.method,
        provider_type: offered.provider_type,
        ladder_method,
        surface,
        recurring,
        country,
        payer,
        keep: false,
    }))
}

/// Provider `p`'s offer of `method` for `ctx`, the same one the options route shows.
fn offered<H: HttpPost>(
    svc: &Service<H>,
    p: &Provider,
    method: &str,
    ctx: &OfferCtx<'_>,
) -> Option<MethodOffer> {
    offers(&svc.providers, ctx)
        .into_iter()
        .find(|o| o.provider == p.keys.id)
        .and_then(|o| o.methods.into_iter().find(|m| m.method == method))
}

/// What the payer sees on the provider's page: the tier and the period, nothing of the checkout.
fn description(tier: &str, months: i64, recurring: bool) -> String {
    if tier == crate::credits_topup::TIER {
        "Azlin credits".to_string()
    } else if recurring {
        format!("Azlin Storage {tier}, monthly")
    } else if months == 1 {
        format!("Azlin Storage {tier}, 1 month")
    } else {
        format!("Azlin Storage {tier}, {months} months")
    }
}

/// The session request of a stored checkout on `surface`.
fn session_request<'a>(
    c: &'a Stored,
    offer: &'a MethodOffer,
    provider_ref: &'a str,
    desc: &'a str,
    surface: SurfaceKind,
    success: &'a str,
    cancel: &'a str,
    country: &'a str,
    now: i64,
) -> SessionRequest<'a> {
    SessionRequest {
        provider_ref,
        key: None,
        method: &offer.method,
        provider_type: &offer.provider_type,
        convert: offer.presented_in.is_some(),
        surface,
        amount_cents: c.amount_cents,
        currency: &c.currency,
        description: desc,
        recurring: c.recurring,
        free_days: if c.recurring { FREE_DAYS.to_i64() } else { 0 },
        success_url: success,
        cancel_url: cancel,
        expires_at: now + SESSION_SECS.to_i64(),
        locale: None,
        now,
        country,
        // the identity went with the first session only: another surface asks the provider's page
        payer: None,
    }
}

/// The host's transport to the providers; none on a server built without one.
fn http_of<H: HttpPost>(svc: &Service<H>) -> Result<&dyn super::Http, Response> {
    svc.provider_http.as_deref().ok_or_else(|| {
        Response::refused(
            CheckoutRefusal::ProviderUnavailable,
            "this server cannot reach a payment provider",
        )
    })
}

/// A provider that failed: the answer for the app (the provider's own words stay in the log).
fn unavailable(p: &Provider, what: &str, e: &AdapterError) -> Response {
    log_err(&format!("{}: {what}: {e}", p.keys.id));
    let why = "the payment provider did not answer; try again or pick another way to pay";
    Response::refused(CheckoutRefusal::ProviderUnavailable, why)
}

/// An event whose amount the provider's record did not give (K5): nothing is booked, the
/// webhook fails, and the provider sends it again.
fn amount_unread(obj: &str) -> Response {
    Response::error(
        502,
        "amount_unread",
        format!("the amount of {obj} could not be read from the provider; nothing was booked"),
    )
}

/// Links provider objects to a checkout (the payment side's own table: it never names an account of the storage).
async fn link<H: HttpPost>(
    svc: &Service<H>,
    provider: &str,
    checkout: &str,
    objects: &[String],
    now: i64,
) -> Result<(), Response> {
    if objects.is_empty() {
        return Ok(());
    }
    let day = now.div_euclid(86_400);
    let mut stmts = vec![Stmt::new(crate::schema_table("provider_objects"), vec![])];
    for o in objects.iter().take(MAX_OBJECTS) {
        stmts.push(Stmt::new(LINK, args![provider, o.clone(), checkout, day]));
    }
    svc.dbs
        .biz
        .execute_many(&stmts)
        .await
        .map(|_| ())
        .map_err(db_err)
}

async fn objects_of<H: HttpPost>(
    svc: &Service<H>,
    checkout: &str,
) -> Result<Vec<String>, Response> {
    // a database without the table is behind the code (503), not a checkout with no provider
    // objects to expire (REVIEW28 X-AR3-N6)
    let rows = svc
        .dbs
        .biz
        .query(OBJECTS_OF, args![checkout])
        .await
        .map_err(db_err)?;
    Ok(rows.iter().map(|r| r.str("object_id")).collect())
}

fn adapter_view(c: &Stored, objects: Vec<String>) -> Checkout {
    Checkout {
        provider_ref: c.provider_ref.clone().unwrap_or_default(),
        currency: c.currency.clone(),
        session_id: c.provider_session.clone(),
        mandate_ref: c.mandate_ref.clone(),
        objects,
        recurring: c.recurring,
    }
}

/// What a new checkout's session charges.
pub(crate) struct Priced<'a> {
    pub tier: &'a str,
    pub months: i64,
    pub amount_cents: i64,
    pub currency: &'a str,
}

/// The provider session of the new checkout `id` (stored by `payments::create_checkout` with
/// its `provider_ref`): the answer's provider fields, or 502 with the checkout expired (nobody
/// can pay it, the app asks again).
pub(crate) async fn open_session<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    choice: &Choice,
    provider_ref: &str,
    priced: &Priced<'_>,
    now: i64,
) -> Result<Value, Response> {
    let p = svc.providers.get(&choice.provider).ok_or_else(|| {
        Response::error(
            400,
            "bad_provider",
            "this token server offers no such provider",
        )
    })?;
    let (success, cancel, _) = svc.providers.returns();
    let desc = description(priced.tier, priced.months, choice.recurring);
    // the order of a top-up may be sent again after a cut: in the same half hour it asks for the
    // same session, later for another one, since the provider refuses a key whose request changed
    let (expires_at, key) = if priced.tier == crate::credits_topup::TIER {
        let half = 1800;
        let at = (now.div_euclid(half) + 1) * half + SESSION_SECS.to_i64();
        (at, Some(format!("{provider_ref}-{at}")))
    } else {
        (now + SESSION_SECS.to_i64(), None)
    };
    let req = SessionRequest {
        provider_ref,
        key: key.as_deref(),
        method: &choice.method,
        provider_type: &choice.provider_type,
        convert: choice.convert,
        surface: choice.surface,
        amount_cents: priced.amount_cents,
        currency: priced.currency,
        description: &desc,
        recurring: choice.recurring,
        free_days: if choice.recurring {
            FREE_DAYS.to_i64()
        } else {
            0
        },
        success_url: &success,
        cancel_url: &cancel,
        expires_at,
        locale: None,
        now,
        country: &choice.country,
        payer: choice.payer.as_ref(),
    };
    let mut elsewhere = false;
    let made = match http_of(svc) {
        Ok(http) => if choice.keep {
            p.adapter.create_session_kept(http, &p.keys, &req).await
        } else {
            p.adapter.create_session(http, &p.keys, &req).await
        }
        .map_err(|e| {
            // another request with this reference is making the session in this moment: its page is
            // good, and so is the checkout
            elsewhere = matches!(&e, AdapterError::Refused { status: 409, .. });
            unavailable(p, "a session was not made", &e)
        }),
        Err(e) => Err(e),
    };
    // a page on a host that is not the provider's own is never handed to the app
    let made = made.and_then(|s| match s.surface.url() {
        Some(url) if !svc.providers.page_host_ok(p, url) => {
            log_err(&format!(
                "{}: a session's page is on a host that is not the provider's",
                p.keys.id
            ));
            Err(unavailable(
                p,
                "a session was not made",
                &AdapterError::Answer("a page on an unexpected host".into()),
            ))
        }
        _ => Ok(s),
    });
    let s = match made {
        Ok(s) => s,
        Err(e) if elsewhere => return Err(e),
        Err(e) => {
            let sql = "update checkouts set status = 'expired' where id = ? and status = 'pending'";
            if let Err(db) = svc.dbs.biz.execute(sql, args![id]).await {
                log_err(&format!(
                    "{}: a checkout without a session stayed open: {db}",
                    p.keys.id
                ));
            }
            return Err(e);
        }
    };
    let sql = "update checkouts set provider_session = ? where id = ?";
    svc.dbs
        .biz
        .execute(sql, args![s.session_id.clone(), id])
        .await
        .map_err(db_err)?;
    link(svc, &p.keys.id, id, &s.objects, now).await?;
    Ok(json!({
        "provider": p.keys.id,
        "method": choice.method,
        "surface": s.surface.to_json(),
        "return": returns_json(svc),
        "expires_at": azlin_proto::time::rfc3339(s.expires_at),
        "recurring": choice.recurring,
    }))
}

/// A checkout whose provider this server no longer offers: `provider_unavailable`, the
/// contract's status.
fn provider_gone() -> Response {
    Response::refused(
        CheckoutRefusal::ProviderUnavailable,
        "this server no longer offers that provider",
    )
}

/// The provider and the stored provider checkout `id`, while it is open.
async fn open_checkout<'a, H: HttpPost>(
    svc: &'a Service<H>,
    id: &str,
) -> Result<(&'a Provider, Stored), Response> {
    let c = stored(svc, id).await?;
    let Some(provider) = c.provider.clone() else {
        return Err(Response::refused(
            CheckoutRefusal::SurfaceUnavailable,
            "a v1 checkout has its pay_url only",
        ));
    };
    let p = svc.providers.get(&provider).ok_or_else(provider_gone)?;
    Ok((p, c))
}

/// `POST /v1/checkout/{id}/surface {"kind"}`: the same checkout on another surface of its method
/// (the app's fallback chain): a page after the fields failed to load, the browser after that.
pub async fn surface<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    req: &Request,
    now: i64,
) -> ApiResult {
    let (p, c) = open_checkout(svc, id).await?;
    if c.status != "pending" {
        return Err(Response::error(
            409,
            "checkout_closed",
            format!("the checkout is {}", c.status),
        ));
    }
    let method = c.provider_method.clone().unwrap_or_default();
    let name = req
        .json()
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let country = c.vat_country.clone().unwrap_or_else(|| "DE".into());
    // the checkout's own currency: offered again, the method charges it as it did
    let ctx = OfferCtx {
        country: &country,
        currencies: vec![c.currency.clone()],
        base: &c.currency,
        recurring: c.recurring,
        months: c.months,
        ..OfferCtx::default()
    };
    let unavailable_here = || {
        Response::refused(
            CheckoutRefusal::SurfaceUnavailable,
            format!("no {name} for this checkout"),
        )
    };
    let offer = offered(svc, p, &method, &ctx).ok_or_else(unavailable_here)?;
    let kind = SurfaceKind::parse(&name)
        .filter(|k| offer.surfaces.contains(k))
        .ok_or_else(unavailable_here)?;
    let provider_ref = c.provider_ref.clone().unwrap_or_default();
    let (success, cancel, _) = svc.providers.returns();
    let desc = description(&c.tier, c.months, c.recurring);
    let view = adapter_view(&c, objects_of(svc, id).await?);
    let sreq = session_request(
        &c,
        &offer,
        &provider_ref,
        &desc,
        kind,
        &success,
        &cancel,
        &country,
        now,
    );
    let http = http_of(svc)?;
    let s = match p.adapter.switch_surface(http, &p.keys, &view, &sreq).await {
        Ok(s) => s,
        Err(AdapterError::Refused { code, .. }) if code == "session_complete" => {
            let why = "the payment went through; the checkout waits for the provider";
            return Err(Response::error(409, "checkout_closed", why));
        }
        Err(e) => return Err(unavailable(p, "another surface was not made", &e)),
    };
    if s.surface
        .url()
        .is_some_and(|url| !svc.providers.page_host_ok(p, url))
    {
        log_err(&format!(
            "{}: a session's page is on a host that is not the provider's",
            p.keys.id
        ));
        return Err(unavailable(
            p,
            "another surface was not made",
            &AdapterError::Answer("a page on an unexpected host".into()),
        ));
    }
    let sql = "update checkouts set provider_session = ? where id = ?";
    svc.dbs
        .biz
        .execute(sql, args![s.session_id.clone(), id])
        .await
        .map_err(db_err)?;
    link(svc, &p.keys.id, id, &s.objects, now).await?;
    // only now the previous session: its expiry event finds the checkout on the new one (REVIEW28
    // T1-1). A provider whose switch keeps the session id (GoCardless: a new flow on the same
    // Billing Request) has nothing to expire.
    if let Some(old) = c
        .provider_session
        .as_deref()
        .filter(|old| *old != s.session_id)
    {
        match p.adapter.expire_session(http, &p.keys, old, now).await {
            Ok(()) => {}
            // the old session was paid meanwhile: its webhook approves the checkout; the checkout
            // goes back to it (the reconcile reads provider_session) and the new one is left to end
            Err(AdapterError::Refused { code, .. }) if code == "session_complete" => {
                let back = "update checkouts set provider_session = ? where id = ? and provider_session = ?";
                svc.dbs
                    .biz
                    .execute(back, args![old, id, s.session_id.clone()])
                    .await
                    .map_err(db_err)?;
                let why = "the payment went through; the checkout waits for the provider";
                return Err(Response::error(409, "checkout_closed", why));
            }
            // not expired: the checkout is on the new session; the old one ends by itself (an
            // hour), and its expiry closes nothing
            Err(e) => log_err(&format!(
                "{}: the replaced session was not expired: {e}",
                p.keys.id
            )),
        }
    }
    Ok(Response::json(
        200,
        json!({
            "checkout_id": id,
            "surface": s.surface.to_json(),
            "return": returns_json(svc),
            "expires_at": azlin_proto::time::rfc3339(s.expires_at),
        }),
    ))
}

/// `POST /v1/checkout/{id}/abandon`: the popover closed before the payment was confirmed; the
/// provider session is expired so a forgotten tab cannot take money later. The answer is the
/// contract's `AbandonWire`: `expired` (and `declined`, `reversed`, `rejected` for one that
/// ended before) lets the app drop the checkout's claim key; a cash checkout waits for its
/// letter (`pending`). A checkout that was paid - approved, or a session completed meanwhile
/// whose webhook is still on its way - is refused as 409 `checkout_paid`: its months come with
/// the payment, and an app that read a 200 as "abandoned" would throw its key away. One named by
/// an `x-azlin-idempotency` key ([`IdempotentScope::Abandon`]) keeps its answer with the
/// checkout's expiry, and the same abandon asked again gets it.
pub async fn abandon<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    req: &Request,
    now: i64,
) -> ApiResult {
    let c = stored(svc, id).await?;
    let checkout_id = CheckoutId::parse(id)
        .map_err(|_| Response::refused(CheckoutRefusal::NoSuchCheckout, "unknown checkout"))?;
    let once = Once::if_named(req, IdempotentScope::Abandon, &format!("checkout:{id}"))?;
    if let Some(once) = &once {
        if let Some(kept) = once.kept(svc, now).await? {
            return Ok(kept.answer_to(""));
        }
    }
    let answered = |answer: AbandonAnswer| {
        Response::answer(
            200,
            &AbandonWire {
                checkout_id: checkout_id.clone(),
                answer,
            },
        )
    };
    let paid = || {
        let why = "the checkout was paid: its months come with the payment's confirmation";
        Response::refused(CheckoutRefusal::CheckoutPaid, why)
    };
    match c.status.as_str() {
        "pending" => {}
        "approved" => return Err(paid()),
        "expired" => return Ok(answered(AbandonAnswer::Expired)),
        "declined" => return Ok(answered(AbandonAnswer::Declined)),
        "reversed" => return Ok(answered(AbandonAnswer::Reversed)),
        "rejected" => return Ok(answered(AbandonAnswer::Rejected)),
        // a letter of cash in the post, or a status no abandon knows: nothing ends it here
        _ => return Ok(answered(AbandonAnswer::StillPending)),
    }
    if let (Some(provider), Some(session)) = (&c.provider, &c.provider_session) {
        let p = svc.providers.get(provider).ok_or_else(provider_gone)?;
        let http = http_of(svc)?;
        match p.adapter.expire_session(http, &p.keys, session, now).await {
            Ok(()) => {}
            // paid meanwhile: the checkout stays pending, its webhook approves it
            Err(AdapterError::Refused { code, .. }) if code == "session_complete" => {
                return Err(paid())
            }
            // not expired: the app may ask again, the checkout stays as it is
            Err(e) => return Err(unavailable(p, "a session was not expired", &e)),
        }
    }
    let sql = "update checkouts set status = 'expired' where id = ? and status = 'pending'";
    let Some(once) = once else {
        svc.dbs.biz.execute(sql, args![id]).await.map_err(db_err)?;
        return Ok(answered(AbandonAnswer::Expired));
    };
    let wire = AbandonWire {
        checkout_id: checkout_id.clone(),
        answer: AbandonAnswer::Expired,
    };
    let body =
        serde_json::to_value(&wire).map_err(|e| Response::error(500, "internal", e.to_string()))?;
    let kept = Kept::Answer {
        status: 200,
        body: body.clone(),
    };
    let expire = vec![Stmt::new(sql, args![id])];
    match once
        .commit(svc, expire, &kept, now)
        .await?
    {
        Committed::Repeat(first) => Ok(first.answer_to("")),
        Committed::Written(_) | Committed::Refused => Ok(Response::json(200, body)),
    }
}

/// `POST /v1/checkout/{id}/cancel {"issue_key"}`: ends a recurring plan (§ 312k BGB's cancel
/// button): only the app that holds the checkout's issue key (sealed in its signup) may. The
/// months paid stay; their tokens can still be issued.
pub async fn cancel<H: HttpPost>(svc: &Service<H>, id: &str, req: &Request, now: i64) -> ApiResult {
    let (p, c) = open_checkout(svc, id).await?;
    if !c.recurring {
        return Err(Response::error(
            409,
            "not_recurring",
            "a prepaid checkout simply runs out",
        ));
    }
    let body = req.json();
    let given = body.get("issue_key").and_then(Value::as_str);
    if given.is_none() {
        return Err(Response::error(
            400,
            "issue_key_required",
            "the issue key from the signup",
        ));
    }
    if !payments::issue_key_ok(c.issue_key_hash.as_deref(), given) {
        return Err(Response::error(
            403,
            "issue_key_wrong",
            "not this checkout's issue key",
        ));
    }
    if !c.recurring_ended {
        let view = adapter_view(&c, objects_of(svc, id).await?);
        let http = http_of(svc)?;
        if let Err(e) = p.adapter.cancel_recurring(http, &p.keys, &view, now).await {
            return Err(unavailable(p, "a plan was not cancelled", &e));
        }
        end_recurring(svc, &c.id, "cancelled by the payer", now, None).await?;
    }
    Ok(Response::json(
        200,
        json!({"checkout_id": id, "recurring": false, "months": c.months}),
    ))
}

/// `POST /v1/checkout/{id}/action {"issue_key"}`: whether a recurring plan waits for its payer
/// (the issuer's confirmation of a month, 3-D Secure), and the provider's own page where the
/// payer answers. Only the app that holds the checkout's issue key may ask, as for the cancel
/// button; the key is checked before the provider is read, so a stranger costs no provider call.
///
/// Nothing is stored: the provider's state is the one record, read fresh at each question, so the
/// page's address is current and a payment made on it is seen at once. The answers are
/// [`azlin_contract::ActionAnswer`]'s; a provider that did not answer is `provider_unavailable`
/// and the app asks again.
pub async fn action<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    req: &Request,
    now: azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>,
) -> ApiResult {
    let (p, c) = open_checkout(svc, id).await?;
    let body = req.json();
    let given = body.get("issue_key").and_then(Value::as_str);
    if given.is_none() {
        return Err(Response::error(
            400,
            "issue_key_required",
            "the issue key from the signup",
        ));
    }
    if !payments::issue_key_ok(c.issue_key_hash.as_deref(), given) {
        return Err(Response::error(
            403,
            "issue_key_wrong",
            "not this checkout's issue key",
        ));
    }
    if !c.recurring {
        return Err(Response::error(
            409,
            "not_recurring",
            "a prepaid checkout has no renewals to confirm",
        ));
    }
    if c.recurring_ended {
        return Ok(Response::json(200, json!({"status": "plan_ended"})));
    }
    let view = adapter_view(&c, objects_of(svc, id).await?);
    let http = http_of(svc)?;
    match p.adapter.plan_action(http, &p.keys, &view, now.get()).await {
        Ok(super::PlanAction::Settled) => Ok(Response::json(200, json!({"status": "none"}))),
        Ok(super::PlanAction::Ended) => Ok(Response::json(200, json!({"status": "plan_ended"}))),
        Ok(super::PlanAction::Waiting { since, url }) => Ok(Response::json(
            200,
            json!({
                "status": "needs_confirmation",
                "kind": "authentication_required",
                // the day only (D37: the server keeps and tells days, never an exact time)
                "since": azlin_contract::Rfc3339::from_unix(azlin_proto::time::day_start(since)),
                "url": url,
            }),
        )),
        Err(e) => Err(unavailable(p, "a plan's action was not read", &e)),
    }
}

/// Ends the plan of an order that was ended by hand ([`crate::ending`]) at its provider, so that nothing is charged again.
/// The tick asks until it is done.
pub(crate) async fn end_plan<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    now: azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>,
) -> Result<(), Response> {
    let now = now.get();
    let c = stored(svc, id).await?;
    let Some(provider) = &c.provider else {
        return Ok(());
    };
    if !c.recurring || c.recurring_ended {
        return Ok(());
    }
    let p = svc.providers.get(provider).ok_or_else(provider_gone)?;
    let view = adapter_view(&c, objects_of(svc, id).await?);
    if let Err(e) = p
        .adapter
        .cancel_recurring(http_of(svc)?, &p.keys, &view, now)
        .await
    {
        return Err(unavailable(
            p,
            "the plan of an ended order was not ended",
            &e,
        ));
    }
    end_recurring(svc, &c.id, "its order has ended", now, None).await
}

async fn end_recurring<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    reason: &str,
    now: i64,
    note: Option<Stmt>,
) -> Result<(), Response> {
    let day = azlin_proto::time::day_start(now);
    let mut stmts = vec![
        Stmt::new(
            "update checkouts set recurring_ended = ? where id = ? and recurring_ended is null",
            args![day, id],
        ),
        azlin_proto::private::stmts::payment_without_money(day, id, "recurring_cancelled", reason),
    ];
    stmts.extend(note);
    svc.dbs
        .biz
        .transaction(&stmts)
        .await
        .map(|_| ())
        .map_err(db_err)
}

/// `POST /v1/webhook/{provider}`: the provider's own signature checked, each event id once, each
/// event inside the replay window applied. An event the payment side could not record answers
/// 500 and its id is forgotten, so the provider's retry is taken.
pub async fn webhook<H: HttpPost>(
    svc: &Service<H>,
    provider: &str,
    req: &Request,
    now: i64,
) -> ApiResult {
    let p = svc
        .providers
        .get(provider)
        .ok_or_else(|| Response::error(404, "not_found", format!("no webhook for {provider}")))?;
    let checked = match p.adapter.verify_webhook(req, &p.keys, now) {
        Ok(v) => p.adapter.verify_signature(req, &p.keys).await.map(|()| v),
        Err(e) => Err(e),
    };
    let verified = match checked {
        Ok(v) => v,
        Err(e @ (WebhookError::NotConfigured | WebhookError::BadSignature)) => {
            if e == WebhookError::NotConfigured {
                log_err(&format!(
                    "{provider}: no webhook secret: every event is refused"
                ));
            }
            return Err(Response::error(
                p.adapter.refusal_status(),
                "bad_signature",
                e.to_string(),
            ));
        }
        Err(WebhookError::Stale) => {
            return Err(Response::error(
                400,
                "stale_event",
                "the signature's time is outside the tolerance",
            ));
        }
        Err(WebhookError::Malformed(why)) => {
            log_err(&format!(
                "{provider}: a signed webhook that is not the provider's: {why}"
            ));
            return Err(Response::error(
                400,
                "bad_request",
                "the webhook body is not understood",
            ));
        }
    };
    let mut events = verified.events;
    // a hint only names an object: the provider's own answer to our read is the event, so a
    // forged notification makes us read and nothing more
    if !verified.hints.is_empty() {
        let http = http_of(svc)?;
        for hint in &verified.hints {
            match p.adapter.read_hint(http, &p.keys, hint, now).await {
                Ok(read) => events.extend(read),
                Err(e) if e.retryable() => {
                    return Err(unavailable(p, "a notification was not read back", &e))
                }
                Err(e) => log_err(&format!(
                    "{provider}: a notification was not read back: {e}"
                )),
            }
        }
    }
    let (mut applied, mut duplicates, mut ignored, mut stale) = (0, 0, 0, 0);
    for ev in &events {
        match take(svc, p, ev, now).await? {
            Taken::Applied => applied += 1,
            Taken::Duplicate => duplicates += 1,
            Taken::Ignored => ignored += 1,
            Taken::Stale => stale += 1,
        }
    }
    if stale > 0 {
        log_err(&format!(
            "{provider}: {stale} event(s) outside the replay window were refused"
        ));
        // the provider answers 200 and never retries one, and nothing recorded it: a payment, a
        // refund or a dispute may be missing from the books with no sign. The watcher counts the
        // token server's error events of the last hour, so it is said here, once per delivery
        // (MONEY2-5)
        let what = format!(
            "{stale} {provider} webhook event(s) were older than the replay window and refused: the provider does not retry them, so a payment, a refund or a dispute may be missing from the books - read the provider's dashboard"
        );
        svc.record(&[crate::Problem::new(crate::EVENT_TICK, what)], now)
            .await;
    }
    Ok(Response::json(
        200,
        json!({"received": events.len(), "applied": applied,
                                  "duplicates": duplicates, "ignored": ignored, "stale": stale}),
    ))
}

/// What became of one verified event.
enum Taken {
    Applied,
    Duplicate,
    Ignored,
    Stale,
}

/// One verified event, once: outside the replay window it is refused, a repeat of one applied
/// changes nothing. Its id is noted only once its effects are written (K2-17): one the payment
/// side could not record, or whose run was cut off, is taken again at the provider's retry.
async fn take<H: HttpPost>(
    svc: &Service<H>,
    p: &Provider,
    ev: &super::ProviderEvent,
    now: i64,
) -> Result<Taken, Response> {
    if !payments::webhook_fresh(ev.created_at, now) {
        return Ok(Taken::Stale);
    }
    let key = format!("{}:{}", p.keys.id, ev.id);
    let mapped = p.adapter.map(ev);
    let named = mapped.as_ref().and_then(|o| o.provider_ref.as_deref());
    let journal = |outcome: &str| dev_journal(svc, &key, &ev.kind, named, outcome);
    if payments::webhook_seen(&svc.dbs.biz, &key).await? {
        dev_retried(svc, &key, "duplicate");
        journal("duplicate");
        return Ok(Taken::Duplicate);
    }
    let Some(o) = mapped.as_ref() else {
        journal("ignored");
        return Ok(Taken::Ignored);
    };
    if dev_fails(svc, &key, &ev.kind) {
        journal("failed");
        let why = "the development server's webhook fault failed this event before its effect";
        return Err(Response::error(503, "unavailable", why));
    }
    apply(svc, p, o, now, &payments::webhook_note(&key, now)).await?;
    // an event whose effect wrote nothing (or was written before) is noted here
    payments::webhook_applied(&svc.dbs.biz, &key, now).await;
    dev_retried(svc, &key, "applied");
    journal("applied");
    Ok(Taken::Applied)
}

/// A development server's journal of provider events ([`crate::State::webhook_journal`]): the
/// event (`key`), its type, the checkout reference it named and what became of it. Never on a
/// production server.
fn dev_journal<H: HttpPost>(
    svc: &Service<H>,
    key: &str,
    kind: &str,
    reference: Option<&str>,
    outcome: &str,
) {
    if !svc.config().dev {
        return;
    }
    let mut st = svc.state.lock().unwrap_or_else(|p| p.into_inner());
    if st.webhook_journal.len() >= crate::WEBHOOK_JOURNAL_MAX {
        st.webhook_journal.pop_front();
    }
    st.webhook_journal
        .push_back(json!({"key": key, "type": kind, "reference": reference, "outcome": outcome}));
}

/// A development server armed to fail the next delivery of event type `kind`
/// (`/v1/dev/fail-next-webhook-apply`): whether this one (`key`) fails, before its effect. Never
/// on a production server.
fn dev_fails<H: HttpPost>(svc: &Service<H>, key: &str, kind: &str) -> bool {
    if !svc.config().dev {
        return false;
    }
    let mut st = svc.state.lock().unwrap_or_else(|p| p.into_inner());
    let f = &mut st.webhook_fault;
    if f.armed.as_deref() != Some(kind) {
        return false;
    }
    f.armed = None;
    f.failed = Some(key.to_string());
    f.retry = None;
    true
}

/// What the next delivery of the event the development fault failed became (`applied` or
/// `duplicate`), once.
fn dev_retried<H: HttpPost>(svc: &Service<H>, key: &str, what: &str) {
    if !svc.config().dev {
        return;
    }
    let mut st = svc.state.lock().unwrap_or_else(|p| p.into_inner());
    let f = &mut st.webhook_fault;
    if f.failed.as_deref() == Some(key) && f.retry.is_none() {
        f.retry = Some(what.to_string());
    }
}

/// The checkout an outcome names: by our reference, else by a linked provider object.
async fn resolve<H: HttpPost>(
    svc: &Service<H>,
    provider: &str,
    o: &Outcome,
) -> Result<Option<Stored>, Response> {
    if let Some(r) = &o.provider_ref {
        let rows = svc
            .dbs
            .biz
            .query(BY_REF, args![provider, r.clone()])
            .await
            .map_err(db_err)?;
        if let Some(row) = rows.first() {
            return Ok(Some(Stored::of(&row)));
        }
    }
    let named: Vec<String> = o
        .objects
        .iter()
        .chain(o.key.iter())
        .take(MAX_OBJECTS)
        .cloned()
        .collect();
    if named.is_empty() {
        return Ok(None);
    }
    let marks = vec!["?"; named.len()].join(", ");
    let sql = format!("{BY_OBJECT} ({marks}) limit 1");
    let mut a = args![provider];
    a.extend(named.into_iter().map(azlin_proto::hrana::Value::from));
    // a database without the table is behind the code (503, so the provider sends the event
    // again), not a checkout nobody knows: that answer drops the event for good (REVIEW28
    // X-AR3-N6)
    let rows = svc.dbs.biz.query(&sql, a).await.map_err(db_err)?;
    Ok(rows.first().map(|r| Stored::of(&r)))
}

/// Whether a payment event of `kind` with the provider's `key` was recorded for `checkout`.
async fn recorded<H: HttpPost>(
    svc: &Service<H>,
    sql: &str,
    a: Vec<azlin_proto::hrana::Value>,
) -> Result<bool, Response> {
    // `payment_events`: the books
    svc.dbs
        .biz
        .query(sql, a)
        .await
        .map(|r| !r.is_empty())
        .map_err(db_err)
}

/// Records what `o` means for its checkout; `Err` only for what a retry can fix (the database,
/// a provider read that did not answer). What it did, for the logs of the tests. `note` (the
/// event's, [`payments::webhook_note`]) goes in the transaction of each effect (ARCH27 K2-17).
pub(crate) async fn apply<H: HttpPost>(
    svc: &Service<H>,
    p: &Provider,
    o: &Outcome,
    now: i64,
    note: &Stmt,
) -> Result<&'static str, Response> {
    let provider = p.keys.id.as_str();
    let mut o = o.clone();
    let mut found = resolve(svc, provider, &o).await?;
    // an event that names nothing of ours yet (a dispute before its PaymentIntent was linked):
    // the provider's own record of an object may carry our reference
    if found.is_none() {
        if let Some(http) = svc.provider_http.as_deref() {
            let probes: Vec<String> = o
                .objects
                .iter()
                .chain(o.key.iter())
                .take(3)
                .cloned()
                .collect();
            // a probe that may work later, when none found the checkout
            let mut retry_later = None;
            for obj in probes {
                let ev = match p.adapter.fetch(http, &p.keys, &obj, now).await {
                    Ok(ev) => ev,
                    Err(e) => {
                        if e.retryable() && retry_later.is_none() {
                            retry_later = Some(e);
                        } else {
                            log_err(&format!("{provider}: {obj} was not read: {e}"));
                        }
                        continue;
                    }
                };
                o.provider_ref = o.provider_ref.take().or(ev.provider_ref);
                for id in ev.objects {
                    if !o.objects.contains(&id) {
                        o.objects.push(id);
                    }
                }
                found = resolve(svc, provider, &o).await?;
                if found.is_some() {
                    break;
                }
            }
            // K5: a read that may work later is no "not ours". Read as unknown, the event was
            // answered 200 and kept, and a chargeback whose PaymentIntent read timed out was never
            // booked; now it fails and the provider sends it again
            if let (None, Some(e)) = (&found, retry_later) {
                return Err(unavailable(p, "an event's object was not read", &e));
            }
        }
    }
    let Some(c) = found else {
        log_err(&format!("{provider}: an event for no checkout of ours"));
        return Ok("unknown");
    };
    // the amount the event leaves out (a GoCardless chargeback or refund). K5: one that was not
    // read is never the checkout's whole price: a partial refund booked whole reverses the
    // checkout. The event fails (the provider sends it again) and the operator sees why.
    if o.amount_cents.is_none() {
        if let (Some(obj), Some(http)) = (o.fetch.clone(), svc.provider_http.as_deref()) {
            match p.adapter.fetch(http, &p.keys, &obj, now).await {
                Ok(ev) if ev.amount_cents.is_some() => o.amount_cents = ev.amount_cents,
                Ok(_) => {
                    log_err(&format!("{provider}: {obj} names no amount"));
                    return Err(amount_unread(&obj));
                }
                Err(e) if e.retryable() => {
                    return Err(unavailable(p, "an amount was not read", &e))
                }
                Err(e) => {
                    log_err(&format!("{provider}: an amount was not read: {e}"));
                    return Err(amount_unread(&obj));
                }
            }
        }
    }
    // a payment in another currency: the euros it became, for the books, from the provider's own
    // record (its balance transaction, its payout); a euro payment needs no read
    let foreign = c.currency != crate::tax::BOOKS_CURRENCY;
    let money_moved = matches!(
        o.kind,
        OutcomeKind::Paid { .. } | OutcomeKind::Settled | OutcomeKind::Reversal(_)
    );
    if foreign && money_moved && o.settled_eur.is_none() {
        if let (Some(obj), Some(http)) = (o.settle.clone(), svc.provider_http.as_deref()) {
            match p.adapter.fetch(http, &p.keys, &obj, now).await {
                Ok(ev) => o.settled_eur = ev.settled_eur,
                Err(e) if e.retryable() => {
                    return Err(unavailable(p, "the euros of a payment were not read", &e))
                }
                Err(e) => log_err(&format!(
                    "{provider}: the euros of a payment were not read: {e}"
                )),
            }
        }
    }
    let eur = o.settled_eur.filter(|_| foreign);
    let mut linked = o.objects.clone();
    linked.extend(o.key.iter().cloned());
    link(svc, provider, &c.id, &linked, now).await?;
    if let Some(m) = &o.mandate_ref {
        let sql = "update checkouts set mandate_ref = coalesce(mandate_ref, ?) where id = ?";
        svc.dbs
            .biz
            .execute(sql, args![m.clone(), c.id.clone()])
            .await
            .map_err(db_err)?;
    }
    if let Some(cc) = o.country {
        let country = String::from_utf8_lossy(&cc).into_owned();
        crate::tax::on_webhook(
            &svc.dbs.biz,
            &c.id,
            &json!({ "instrument_country": country }),
            now,
        )
        .await;
    }
    let day = azlin_proto::time::day_start(now);
    let amount = o.amount_cents.unwrap_or(c.amount_cents);
    // what the provider took, against what the checkout asks (TESTREVIEW27, money): a payment of
    // less, or in another currency, approves and credits nothing - the checkout stays as it is,
    // the shortfall is on record and in the log for the operator
    if let Some(why) = short_payment(&c, &o, pays_by_debit(svc, &c)) {
        // no checkout in the line (D37): the declined row names it for the operator
        log_err(&format!("{provider}: {why}; nothing approved"));
        let stmt = azlin_proto::private::stmts::payment_without_money(day, &c.id, "declined", &why);
        svc.dbs
            .biz
            .transaction(&[stmt, note.clone()])
            .await
            .map_err(db_err)?;
        return Ok("short payment");
    }
    // credits are spent within minutes, so a top-up is paid by money alone: not by a debit that was
    // submitted or a payment that was agreed to (D37's good faith is for the months of an account), and
    // money that comes after its page ran out is the payer's all the same
    let c = if c.tier == crate::credits_topup::TIER {
        let agreed = matches!(o.kind, OutcomeKind::Pending | OutcomeKind::Authorized);
        if agreed && (pays_by_debit(svc, &c) || !p.adapter.authorized_is_paid()) {
            return Ok("pending");
        }
        let paid = matches!(o.kind, OutcomeKind::Paid { .. } | OutcomeKind::Authorized);
        if paid && matches!(c.status.as_str(), "expired" | "declined") {
            crate::credits_topup::reopen(svc, &c.id).await?;
            stored(svc, &c.id).await?
        } else {
            c
        }
    } else {
        c
    };
    match &o.kind {
        OutcomeKind::Authorized => authorize(svc, &c, now, Some(note)).await,
        // a submitted debit is approved in good faith (D37); a voucher, a transfer or a code
        // waits for its money, which arrives as Paid
        OutcomeKind::Pending if pays_by_debit(svc, &c) => authorize(svc, &c, now, Some(note)).await,
        OutcomeKind::Pending => Ok("pending"),
        OutcomeKind::Paid { period } => {
            // the note goes with the last effect: the month or the euros when there is one, else
            // the approval (one note per event, so a second delivery at once is refused)
            let later = period.is_some() && c.recurring || eur.is_some();
            // a checkout its reversal reached first books the sale it takes back (late_sale).
            // What follows is judged on the checkout as the approval left it, not as it was read
            // before the provider fetches: one that expired meanwhile got no approval, and its
            // money is late money, never "settled" (REVIEW28-delta MONEY-APPS-8)
            let approved_before = c.status == "approved";
            let after;
            let c = if c.status == "pending" || c.status == "reversed" {
                authorize(svc, &c, now, (!later).then_some(note)).await?;
                after = stored(svc, &c.id).await?;
                &after
            } else {
                &c
            };
            // K5: money that arrives for a checkout closed without it (expired, declined) is
            // booked for the operator to refund or approve, never answered "settled" with nothing
            // written (a transfer or a voucher paid after the reconcile expired its checkout)
            if CLOSED_WITHOUT_MONEY.contains(&c.status.as_str()) {
                let paid_ref = o.provider_ref.clone();
                let late = LateMoney {
                    action: Late::Payment,
                    per_period: false,
                };
                return book_late_payment(svc, c, amount, paid_ref, eur, now, note, late).await;
            }
            // a month of a plan its reversal ended, or whose mandate was stopped: the provider
            // goes on charging and `issue` hands out nothing, so the money is booked for the
            // operator and never counted as a paid month (REVIEW28 T1-10; MONEY-APPS-7: a stopped
            // mandate declined the month with an amount of 0, and the money collected was booked
            // nowhere)
            if c.recurring {
                if let Some(period) = period {
                    let stopped = match &c.mandate_ref {
                        Some(m) => payments::mandate_stopped(svc, m).await?,
                        None => false,
                    };
                    if c.status == "reversed" || stopped {
                        return late_month(svc, c, period, amount, eur, now, note).await;
                    }
                }
            }
            // a second payment of a prepaid checkout that is paid already (the payer paid in the
            // session a switch replaced as well as in the new one): booked for the operator to
            // refund, keyed by the payment (REVIEW28-delta MONEY-APPS-6). Not for the event that
            // approved the checkout just now: that payment is the sale, and its note is written
            // already
            if approved_before && !c.recurring && c.status == "approved" {
                if let Some(payment) = o.settle.as_deref() {
                    if second_payment(svc, p, c, payment, now).await? {
                        let late = LateMoney {
                            action: Late::SecondPayment,
                            per_period: true,
                        };
                        let by = Some(payment.to_string());
                        return book_late_payment(svc, c, amount, by, eur, now, note, late).await;
                    }
                }
            }
            match period {
                Some(period) if c.recurring => {
                    credit_period(svc, c, period, amount, eur, now, note).await
                }
                _ => match eur {
                    Some(e) => record_settlement(svc, c, None, e, now, note).await,
                    None => Ok("settled"),
                },
            }
        }
        OutcomeKind::Settled => match eur {
            Some(e) => record_settlement(svc, &c, o.settle.as_deref(), e, now, note).await,
            None => Ok("linked"),
        },
        OutcomeKind::Failed { reason } => {
            // a debit that was submitted before its order was ended, and now comes back: the books have it as paid
            let ended = c.status == "reversed" && crate::ending::was_ended(svc, &c.id).await?;
            if c.status != "approved" && !ended {
                // the session stays open: the payer may try another card, and the poll says why
                // this one failed
                keep_decline(
                    svc,
                    &c,
                    reason,
                    o.reason_text.as_deref(),
                    &o.event_id,
                    None,
                    now,
                    note,
                    "",
                )
                .await?;
                return Ok("open");
            }
            let key = o.key.clone();
            let credited = match &key {
                Some(k) => recorded(svc, PERIOD_SEEN, args![c.id.clone(), k.clone()]).await?,
                None => false,
            };
            if c.recurring && !credited {
                // a month that was never credited: nothing to reverse, the month is not paid
                let stmt = azlin_proto::private::stmts::payment_without_money(
                    day, &c.id, "declined", reason,
                );
                svc.dbs
                    .biz
                    .transaction(&[stmt, note.clone()])
                    .await
                    .map_err(db_err)?;
                return Ok("period unpaid");
            }
            // MONEY2-1: a failure event of an approved checkout takes its money back only for a
            // debit the provider's own read still says did not succeed. An earlier attempt's
            // failure delivered (or retried) after the approval - a card that failed 3-D Secure,
            // then the payer paid with another in the same session; a debit that was submitted
            // again - is no return: it reversed the paying customer's checkout for good, and the
            // months not yet issued were refused. What it is, is the attempt's record.
            if let Some(keeps) = failure_keeps_money(
                svc,
                p,
                &c,
                key.as_deref(),
                azlin_proto::units::UnixSecs::new(now),
            )
            .await?
            {
                let why = keeps.why();
                log_err(&format!(
                    "{provider}: a failed payment of an approved checkout reverses nothing: {why}"
                ));
                // a debit whose failure could not be read back is kept the same way - nothing is
                // booked, the books never carry a return nobody saw - but it is SAID (MONEY3-9): the
                // row names it for `payments list --kind declined`, and the tick's events count them
                let unread = matches!(keeps, Keeps::Unread(_));
                keep_decline(
                    svc,
                    &c,
                    reason,
                    o.reason_text.as_deref(),
                    &o.event_id,
                    None,
                    now,
                    note,
                    if unread { UNREAD_DEBIT_FAILURE } else { "" },
                )
                .await?;
                if unread {
                    let at = azlin_proto::units::UnixSecs::new(now);
                    say_unread_debits(svc, provider, why, at).await;
                }
                return Ok("failure kept");
            }
            reverse(
                svc,
                &c,
                super::Reversal::SepaReturn,
                amount,
                key,
                None,
                now,
                note,
            )
            .await
        }
        OutcomeKind::Declined { reason } => {
            if c.status != "pending" {
                return Ok("closed");
            }
            let closed = Stmt::new(
                "update checkouts set status = 'declined' where id = ? and status = 'pending'",
                args![c.id.clone()],
            );
            keep_decline(
                svc,
                &c,
                reason,
                o.reason_text.as_deref(),
                &o.event_id,
                Some(closed),
                now,
                note,
                "",
            )
            .await?;
            Ok("declined")
        }
        OutcomeKind::Expired => {
            // closes the checkout only when it is the expiry of the session the checkout is on
            // now: a surface switch expires the previous one on purpose (REVIEW28 T1-1). Compared
            // in the statement, with the status, so no read from before decides it. The note goes
            // in either way.
            let close = match &o.session {
                Some(session) => Stmt::new(
                    "update checkouts set status = 'expired' where id = ? and status = 'pending' and (provider_session is null or provider_session = ?)",
                    args![c.id.clone(), session.clone()],
                ),
                None => Stmt::new(
                    "update checkouts set status = 'expired' where id = ? and status = 'pending'",
                    args![c.id.clone()],
                ),
            };
            let rows = svc
                .dbs
                .biz
                .transaction(&[close, note.clone()])
                .await
                .map_err(db_err)?;
            Ok(if rows.first().is_some_and(|r| r.affected_rows == 0) {
                "expiry ignored"
            } else {
                "expired"
            })
        }
        OutcomeKind::Reversal(r) => {
            // a refund of an extra payment whose own event is not booked yet waits for it, so the books
            // judge the refund against what the payer paid in all (X-DELTA-NODE9-3)
            if *r == super::Reversal::Refund {
                refund_waits_for_its_payment(
                    svc,
                    p,
                    &c,
                    &o,
                    azlin_proto::units::UnixSecs::new(now),
                )
                .await?;
            }
            if o.once && undone_before(svc, &c, *r, o.key.as_deref()).await? {
                return Ok("reversal undone before");
            }
            reverse(svc, &c, *r, amount, o.key.clone(), eur, now, note).await
        }
        OutcomeKind::Restore => {
            restore_booked(
                svc,
                &c,
                o.key.as_deref(),
                azlin_proto::units::UnixSecs::new(now),
                note,
            )
            .await
        }
        OutcomeKind::RecurringCancelled => {
            if c.recurring && !c.recurring_ended {
                end_recurring(svc, &c.id, "ended at the provider", now, Some(note.clone())).await?;
            }
            Ok("recurring ended")
        }
        OutcomeKind::Linked => Ok("linked"),
        // nothing is written: the payer's app asks for the provider's own state (`action`)
        OutcomeKind::ActionRequired => Ok("action required"),
    }
}

/// How the reason of a short payment starts ([`short_payment`]'s words): the one literal the
/// tick's page ([`payments::money_problems`]) finds its `declined` rows by (MONEY2-5).
pub const SHORT_PAYMENT: &str = "the provider charged ";

/// Why the money `o` says the provider took does not pay `c`, if it does not: another currency
/// than the checkout's, or fewer minor units than it asks. A payment that approves or credits
/// something is compared - a prepaid checkout's approval (its whole amount) and every paid month
/// of a recurring one (its month's price); a recurring plan's sign-up starts with its free month
/// and takes nothing, and a pending payment approves only a direct debit (`debit`). An event that
/// names no amount or currency is not compared on that count.
pub(crate) fn short_payment(c: &Stored, o: &Outcome, debit: bool) -> Option<String> {
    let approves = match &o.kind {
        OutcomeKind::Paid { .. } => true,
        OutcomeKind::Authorized => !c.recurring,
        OutcomeKind::Pending => !c.recurring && debit,
        _ => false,
    };
    if !approves {
        return None;
    }
    if let Some(currency) = o.currency.as_deref() {
        if !currency.eq_ignore_ascii_case(&c.currency) {
            return Some(format!(
                "{SHORT_PAYMENT}{currency}, the checkout is in {}",
                c.currency
            ));
        }
    }
    match o.amount_cents {
        Some(paid) if paid < c.amount_cents => Some(format!(
            "{SHORT_PAYMENT}{paid}, the checkout asks {} (minor units of {})",
            c.amount_cents, c.currency
        )),
        _ => None,
    }
}

/// Keeps why an attempt at `c` failed: the checkout's latest decline in shared words with the
/// provider's code and sentence (the poll and AzCtl say it) and a `declined` payment event, once
/// per attempt (`attempt`: the provider's event about it; Stripe keeps one PaymentIntent across a
/// session's retries, so the payment's id would hide the second attempt); `then` changes the
/// checkout in the same transaction (closing it). `prefix` starts the payment event's reason (the
/// checkout's own decline words, which the poll says, stay the provider's).
async fn keep_decline<H: HttpPost>(
    svc: &Service<H>,
    c: &Stored,
    code: &str,
    text: Option<&str>,
    attempt: &str,
    then: Option<Stmt>,
    now: i64,
    note: &Stmt,
    prefix: &str,
) -> Result<(), Response> {
    if recorded(svc, DECLINE_SEEN, args![c.id.clone(), attempt]).await? {
        return Ok(());
    }
    let word = super::Decline::of(code).name();
    let said = match text {
        Some(t) => format!("{prefix}{word} ({code}): {t}"),
        None => format!("{prefix}{word} ({code})"),
    };
    let day = azlin_proto::time::day_start(now);
    let mut stmts = vec![
        Stmt::new(
            "update checkouts set decline_reason = ?, decline_code = ?, decline_text = ? where id = ?",
            args![word, code, text.map(String::from), c.id.clone()],
        ),
        azlin_proto::private::stmts::payment_declined(day, &c.id, &said, Some(attempt)),
    ];
    stmts.extend(then);
    stmts.push(note.clone());
    // no `alter table` in a payment's way: a database without the decline columns is behind the
    // code (503 and a page from the tick), REVIEW28 X-AR3-N6
    svc.dbs
        .biz
        .transaction(&stmts)
        .await
        .map(|_| ())
        .map_err(db_err)
}

/// Whether the checkout's method is a direct debit (the registry's family): the only kind a
/// pending payment approves.
fn pays_by_debit<H: HttpPost>(svc: &Service<H>, c: &Stored) -> bool {
    let method = c
        .provider_method
        .as_deref()
        .and_then(|m| svc.providers.registry.method(m));
    method.is_some_and(|m| m.family == azul_pay_methods::Family::BankDebit)
}

/// Why a failure event of an approved checkout does not take its money back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keeps {
    /// Only a direct debit comes back by a failure event.
    NotADebit,
    /// The provider's own read of the payment says it did not fail: the event is an earlier
    /// attempt's.
    ReadsAsPaid,
    /// A debit's failure that could not be read back: no payment named, no provider to ask, or a
    /// read that fails for good (a restricted key without the read, a payment the provider does not
    /// know). Nothing is booked - fail closed, as before - and it is said (MONEY3-9).
    Unread(&'static str),
}

impl Keeps {
    /// The words for the log and the operator.
    fn why(&self) -> &'static str {
        match self {
            Keeps::NotADebit => "only a debit comes back by a failure event",
            Keeps::ReadsAsPaid => "the provider's own read of the payment says it did not fail: the event is an earlier attempt's",
            Keeps::Unread(why) => why,
        }
    }
}

/// How the reason of a `declined` event starts when the failed debit could not be read back
/// ([`Keeps::Unread`]): the one literal [`say_unread_debits`] counts them by and `azctl payments list
/// --kind declined` shows them under (MONEY3-9).
pub const UNREAD_DEBIT_FAILURE: &str = "a failed debit could not be read back from the provider: ";

/// Says that failed debits could not be read back, with how many there are (the last
/// [`UNREAD_DEBITS_DAYS`] days), as an event of the tick for the watcher: no return was booked for any
/// of them, so each payer keeps the months, also those not yet issued, and the Worker keeps no log.
/// A failed write is logged; the decision itself is not changed.
async fn say_unread_debits<H: HttpPost>(
    svc: &Service<H>,
    provider: &str,
    why: &str,
    now: azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>,
) {
    let since = azlin_proto::time::day_start(now.get()) - UNREAD_DEBITS_DAYS.secs().to_i64();
    let sql = "select count(*) as n from payment_events where kind = 'declined' and substr(reason, 1, ?) = ? and at >= ?";
    let n = match svc
        .dbs
        .biz
        .query(
            sql,
            args![
                UNREAD_DEBIT_FAILURE.chars().count() as i64,
                UNREAD_DEBIT_FAILURE,
                since
            ],
        )
        .await
    {
        Ok(rows) => rows.first().map(|r| r.i64("n")),
        Err(e) => {
            log_err(&format!("unread debit failures not counted: {e}"));
            None
        }
    };
    let count = n.map_or_else(|| "some".to_string(), |n| n.to_string());
    let what = format!(
        "{count} failed debit(s) could not be read back from {provider} ({why}): no return was booked, so each payer keeps the months, also those not yet issued - `azctl payments list --all --kind declined` names them; the restricted key's read of payments (PRICES.md 13.4) is the usual cause"
    );
    svc.record_noted(&[crate::Problem::new(crate::EVENT_TICK, what)], &[], now)
        .await;
}

/// How far back [`say_unread_debits`] counts the failed debits it could not read back.
const UNREAD_DEBITS_DAYS: azlin_proto::units::Days = azlin_proto::units::Days::new(30);

/// Why a failure event of the APPROVED checkout `c` does not take its money back (MONEY2-1), or
/// `None` when it does: only a direct debit comes back by a bank's return, and only while the
/// provider's own read of the failed payment (`payment`, the event's key; its answer is the event,
/// as a hint's is) does not say the money arrived or is on its way. A card's failure after the
/// approval is an attempt that came before the payment that approved it (Stripe keeps one
/// PaymentIntent for a session's retries); a debit read as succeeded or processing is the same
/// attempt's repeat. A read that may work later fails the event (the provider sends it again); one
/// that never will, and an event that names no payment, keep the money as it is - the books never
/// carry a return nobody saw - and the record says so for the operator ([`Keeps::Unread`]).
async fn failure_keeps_money<H: HttpPost>(
    svc: &Service<H>,
    p: &Provider,
    c: &Stored,
    payment: Option<&str>,
    now: azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>,
) -> Result<Option<Keeps>, Response> {
    if !pays_by_debit(svc, c) {
        return Ok(Some(Keeps::NotADebit));
    }
    let (Some(payment), Some(http)) = (payment, svc.provider_http.as_deref()) else {
        return Ok(Some(Keeps::Unread(
            "the failed payment cannot be read back from the provider",
        )));
    };
    match p.adapter.fetch(http, &p.keys, payment, now.get()).await {
        Ok(read) => {
            let on_its_way = matches!(
                p.adapter.map(&read),
                Some(Outcome {
                    kind: OutcomeKind::Paid { .. } | OutcomeKind::Pending | OutcomeKind::Authorized,
                    ..
                })
            );
            Ok(on_its_way.then_some(Keeps::ReadsAsPaid))
        }
        Err(e) if e.retryable() => Err(unavailable(p, "a failed payment was not read back", &e)),
        Err(e) => {
            log_err(&format!(
                "{}: a failed payment was not read back: {e}",
                p.keys.id
            ));
            Ok(Some(Keeps::Unread(
                "the failed payment could not be read back from the provider",
            )))
        }
    }
}

/// The states of a checkout that closed without its money: a payment arriving for one is booked
/// as late ([`book_late_payment`]).
const CLOSED_WITHOUT_MONEY: [&str; 3] = ["expired", "declined", "rejected"];

/// How money that arrived for a checkout that cannot be served is booked.
struct LateMoney {
    /// Which late money it is: what the event tells the operator (no tool approves a closed checkout,
    /// the app dropped its claim key with it, so the one remedy of every kind is the refund), and what
    /// the watcher's `late-payment` page counts the booked events by (X-AR3-M1). A kind the watcher
    /// does not know cannot be written: this is its type, not a text.
    action: Late,
    /// One booking per provider reference (a plan's month: the invoice) rather than one `paid`
    /// event per checkout.
    per_period: bool,
}

/// Books money that arrived for checkout `c`, closed without it: one `paid` event per checkout
/// (a second event for the same money adds nothing; `late.per_period`: one per provider
/// reference, a plan's month per invoice), with `late.action` as its action and an error line, so
/// the books hold what was taken and the operator refunds it.
async fn book_late_payment<H: HttpPost>(
    svc: &Service<H>,
    c: &Stored,
    amount: i64,
    provider_ref: Option<String>,
    eur: Option<i64>,
    now: i64,
    note: &Stmt,
    late: LateMoney,
) -> Result<&'static str, Response> {
    let day = azlin_proto::time::day_start(now);
    let mut stmts = vec![
        Stmt::new(crate::schema_table("payment_fx"), vec![]),
        Stmt::new(
            "insert into payment_events(at, checkout_id, kind, amount_cents, vat_country, provider_ref, action) \
             select ?, ?, 'paid', ?, ?, ?, ? where not exists \
             (select 1 from payment_events where checkout_id = ? and kind = 'paid' and (? = 0 or provider_ref = ?))",
            args![
                day,
                c.id.clone(),
                amount,
                c.vat_country.clone(),
                provider_ref.clone(),
                late.action.as_str(),
                c.id.clone(),
                i64::from(late.per_period),
                provider_ref
            ],
        ),
    ];
    if c.currency != crate::tax::BOOKS_CURRENCY {
        stmts.push(Stmt::new(
            "insert into payment_fx(event_id, currency, charged_cents, eur_cents, settled_day) \
             select last_insert_rowid(), ?, ?, ?, ? where changes() > 0",
            args![c.currency.clone(), amount, eur, eur.map(|_| day)],
        ));
    }
    // the event's note with its effect (K2-17)
    stmts.push(note.clone());
    svc.dbs.biz.transaction(&stmts).await.map_err(db_err)?;
    // no checkout in the line (D37): the booked row names it for the operator
    log_err(&format!(
        "{amount} arrived for a checkout that is {}; booked for a refund",
        c.status
    ));
    Ok("paid late")
}

/// Approves `c` (idempotent): a prepaid checkout books its sale, a recurring one starts with its
/// free month and books each month when it is paid. A payment side refusal (a stopped mandate)
/// is the outcome, not an error the provider should retry.
async fn authorize<H: HttpPost>(
    svc: &Service<H>,
    c: &Stored,
    now: i64,
    note: Option<&Stmt>,
) -> Result<&'static str, Response> {
    let noted = note.cloned();
    match payments::approve_noted(svc, &c.id, None, !c.recurring, now, noted).await {
        Ok(()) => Ok("approved"),
        Err(r) if r.status < 500 => {
            log_err(&format!(
                "an approval was refused: {}",
                crate::error_code(&r)
            ));
            Ok("refused")
        }
        Err(r) => Err(r),
    }
}

/// The euros an earlier payment of `c` became (`payment`: the provider's id of it, where its
/// event was recorded under one), once known: the books book it then.
async fn record_settlement<H: HttpPost>(
    svc: &Service<H>,
    c: &Stored,
    payment: Option<&str>,
    eur: i64,
    now: i64,
    note: &Stmt,
) -> Result<&'static str, Response> {
    let day = azlin_proto::time::day_start(now);
    let sql = "update payment_fx set eur_cents = ?, settled_day = ? where eur_cents is null and event_id = \
               (select pe.id from payment_events pe join payment_fx fx on fx.event_id = pe.id \
               where pe.checkout_id = ? and pe.kind = 'paid' and fx.eur_cents is null \
               and (pe.provider_ref = ? or pe.provider_ref is null) order by pe.id desc limit 1)";
    let stmts = [
        Stmt::new(crate::schema_table("payment_fx"), vec![]),
        note.clone(),
        Stmt::new(
            sql,
            args![eur, day, c.id.clone(), payment.map(String::from)],
        ),
    ];
    svc.dbs.biz.transaction(&stmts).await.map_err(db_err)?;
    Ok("settled")
}

/// One more paid month of a recurring checkout, once per provider period; in another currency
/// with the euros it became where the provider said (`eur`). The month counts only while the plan
/// is approved - the write that counts it is a compare-and-set on the status, in the transaction
/// of the month's row and the event's note: a chargeback or a refund of the whole month that
/// reached the plan on another isolate after this one read it leaves the transaction refused and
/// nothing written, and the month is judged again on the plan as it is now (REVIEW28-delta
/// MONEY-APPS-8: it was counted on the status read before the provider fetches, a `paid` row with
/// no action on a reversed plan).
async fn credit_period<H: HttpPost>(
    svc: &Service<H>,
    c: &Stored,
    period: &str,
    amount: i64,
    eur: Option<i64>,
    now: i64,
    note: &Stmt,
) -> Result<&'static str, Response> {
    if recorded(svc, PERIOD_SEEN, args![c.id.clone(), period]).await? {
        return Ok("period counted before");
    }
    let day = azlin_proto::time::day_start(now);
    // one month more, under a new seal
    money_seal::check(
        svc,
        "a monthly plan",
        &c.sale.msg(),
        c.mac.as_deref(),
        azlin_proto::units::UnixSecs::new(now),
    )
    .await?;
    let more = Sale {
        months: c.months.saturating_add(1),
        ..c.sale.clone()
    };
    let mac = money_seal::seal(&svc.current_master().await?, &more.msg());
    let mut tx = Tx::new();
    tx.push(Stmt::new(crate::schema_table("payment_fx"), vec![]))
        .push(note.clone())
        .push(Stmt::new(
            "insert into payment_events(at, checkout_id, kind, amount_cents, vat_country, provider_ref) values(?,?,'paid',?,?,?)",
            args![day, c.id.clone(), amount, c.vat_country.clone(), period],
        ))
        .extend(payments::fx_row(&c.currency, amount, eur, day))
        .cas(
            Stmt::new(
                "update checkouts set months = ?, mac = ? where id = ? and status = 'approved' and months = ?",
                args![more.months, mac, c.id.clone(), c.months],
            ),
            PLAN_CHANGED,
        );
    match svc.dbs.biz.commit(&tx).await {
        Ok(_) => Ok("period paid"),
        Err(TxError::Refused(why)) if why == PLAN_CHANGED => {
            // nothing was written: the month is money for a plan that is not approved any more
            let now_plan = stored(svc, &c.id).await?;
            if now_plan.status == "reversed" {
                return late_month(svc, &now_plan, period, amount, eur, now, note).await;
            }
            // any other state: the provider sends the event again and it is judged then
            Err(tx_err(TxError::Refused(why)))
        }
        Err(e) => Err(tx_err(e)),
    }
}

/// Books the month `period` of the plan `c`, money the provider collected that the plan cannot
/// take (its reversal ended it, or its mandate was stopped), as late money for the operator to
/// refund or end at the provider, and counts no month: once per provider period (REVIEW28 T1-10).
async fn late_month<H: HttpPost>(
    svc: &Service<H>,
    c: &Stored,
    period: &str,
    amount: i64,
    eur: Option<i64>,
    now: i64,
    note: &Stmt,
) -> Result<&'static str, Response> {
    if recorded(svc, PERIOD_SEEN, args![c.id.clone(), period]).await? {
        return Ok("period counted before");
    }
    let late = LateMoney {
        action: Late::Period,
        per_period: true,
    };
    let month = Some(period.to_string());
    book_late_payment(svc, c, amount, month, eur, now, note, late).await
}

/// Whether `payment`, which the provider says arrived for the approved prepaid checkout `c`, is a
/// second payment of it (REVIEW28-delta MONEY-APPS-6): another payment object linked to the
/// checkout, one not booked as a second payment yet, was read back from the provider and had
/// succeeded too. The checkout's sale is one payment; each further payment that succeeded is
/// booked for the operator to refund - the payer paid in a session a surface switch replaced as
/// well as in the new one. Which event comes first does not matter: counted this way, exactly one
/// payment of two is left unflagged, and the event of a payment already booked finds it so.
/// A read that may work later fails the event (the provider sends it again); one that never will
/// counts the other object as no payment.
async fn second_payment<H: HttpPost>(
    svc: &Service<H>,
    p: &Provider,
    c: &Stored,
    payment: &str,
    now: i64,
) -> Result<bool, Response> {
    let Some(http) = svc.provider_http.as_deref() else {
        return Ok(false);
    };
    let rows = svc
        .dbs
        .biz
        .query(
            OBJECTS_BY_PROVIDER,
            args![p.keys.id.as_str(), c.id.clone(), OBJECTS_READ],
        )
        .await
        .map_err(db_err)?;
    let linked: Vec<String> = rows.iter().map(|r| r.str("object_id")).collect();
    let payments = p.adapter.payments_among(&linked);
    if payments.len() < 2 || !payments.iter().any(|o| o.as_str() == payment) {
        return Ok(false);
    }
    let booked = second_payments_booked(svc, c).await?;
    let others = payments
        .iter()
        .filter(|o| o.as_str() != payment && !booked.contains(o))
        .take(SECOND_PAYMENT_READS);
    for other in others {
        match p.adapter.fetch(http, &p.keys, other, now).await {
            Ok(ev) => {
                let paid = p.adapter.map(&ev);
                if matches!(
                    paid,
                    Some(Outcome {
                        kind: OutcomeKind::Paid { .. },
                        ..
                    })
                ) {
                    return Ok(true);
                }
            }
            Err(e) if e.retryable() => {
                return Err(unavailable(p, "another payment was not read", &e))
            }
            Err(e) => log_err(&format!("{}: another payment was not read: {e}", p.keys.id)),
        }
    }
    Ok(false)
}

/// The payments of `c` already booked as second payments ([`payments::LATE_SECOND_PAYMENT`]), by the
/// provider's id of each: the money the books count into what the checkout was paid for
/// ([`payments::refund_books`]'s `paid`). A failed read is the caller's error, never "none booked".
async fn second_payments_booked<H: HttpPost>(
    svc: &Service<H>,
    c: &Stored,
) -> Result<Vec<String>, Response> {
    let rows = svc
        .dbs
        .biz
        .query(
            SECOND_PAYMENTS_BOOKED,
            args![c.id.clone(), payments::LATE_SECOND_PAYMENT],
        )
        .await
        .map_err(db_err)?;
    Ok(rows
        .iter()
        .filter_map(|r| r.opt_str("provider_ref"))
        .collect())
}

/// A refund of a payment of the approved prepaid checkout `c` that is one of two the payer made, and
/// whose own event is not booked yet, waits: it answers 503 and books nothing, so the provider sends
/// it again once that payment's event is booked (X-DELTA-NODE9-3). The books judge a refund against
/// what the checkout was paid for ([`payments::refund_books`]): its price and the second payments
/// booked so far. The extra payment's money is booked by ITS event, and a refund of it that arrives
/// first (the event failed its first delivery, the provider retried it hours later, and the operator
/// refunded the payer meanwhile) met a base one payment short: the refunds that stand reached it, the
/// checkout was reversed (the months the payer paid once stopped) and the extra payment's own event
/// then found a reversed checkout, which books no second payment: its money was on no row.
///
/// Not held: a refund of a payment already booked as a second payment (its money is in the base), of
/// a payment with no other unbooked payment that succeeded ([`second_payment`] reads the others back: a
/// refund of the checkout's one payment, or of the sale payment once the extra one is booked, books at
/// once), a refund that names no payment of the adapter's, and a checkout that is not an approved
/// prepaid one. A read that may work later fails the event, as it does for a payment's own event.
async fn refund_waits_for_its_payment<H: HttpPost>(
    svc: &Service<H>,
    p: &Provider,
    c: &Stored,
    o: &Outcome,
    now: azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>,
) -> Result<(), Response> {
    if c.status != "approved" || c.recurring {
        return Ok(());
    }
    let named: Vec<&String> = p.adapter.payments_among(&o.objects);
    if named.is_empty() {
        return Ok(());
    }
    let booked = second_payments_booked(svc, c).await?;
    for payment in named {
        if booked.contains(payment) {
            continue;
        }
        if second_payment(svc, p, c, payment, now.get()).await? {
            log_err(&format!(
                "{}: a refund of one of two payments of a checkout waits until that payment's own event is booked",
                p.keys.id
            ));
            return Err(Response::error(
                503,
                "payment_not_booked",
                "this refund names a payment of a checkout that was paid twice and whose own event is not booked yet; the provider sends the refund again",
            ));
        }
    }
    Ok(())
}

/// A reversal of `c`, once per provider key, through the payment side's reversal path; in
/// another currency with the euros the provider took back where it said (`eur`).
async fn reverse<H: HttpPost>(
    svc: &Service<H>,
    c: &Stored,
    r: super::Reversal,
    amount: i64,
    key: Option<String>,
    eur: Option<i64>,
    now: i64,
    note: &Stmt,
) -> Result<&'static str, Response> {
    // once per provider key, and one that was restored never stood (MONEY3-4): a reversal under
    // this key that no correction answers is the event's repeat; a restored one is not, and a debit
    // that fails again after its first failure was restored is a reversal of its own, booked under
    // a reference of its own (the books hold one per checkout, kind and reference)
    let key = match key {
        Some(k) => match payments::reversal_ref(&svc.dbs.biz, &c.id, r.kind(), &k)
            .await
            .map_err(db_err)?
        {
            payments::ReversalRef::Standing => return Ok("reversal counted before"),
            payments::ReversalRef::Book(booked) => Some(booked),
        },
        None => None,
    };
    let fx = payments::Fx {
        currency: &c.currency,
        eur_cents: eur,
    };
    let noted = Some(note.clone());
    payments::record_reversal(svc, &c.id, r.kind(), amount, key, fx, now, noted).await?;
    Ok("reversed")
}

/// Whether a reversal under the provider's `key` was booked for `c` and undone.
async fn undone_before<H: HttpPost>(
    svc: &Service<H>,
    c: &Stored,
    r: super::Reversal,
    key: Option<&str>,
) -> Result<bool, Response> {
    let Some(key) = key else {
        return Ok(false);
    };
    let found = payments::reversal_ref(&svc.dbs.biz, &c.id, r.kind(), key)
        .await
        .map_err(db_err)?;
    Ok(matches!(found, payments::ReversalRef::Book(booked) if booked != key))
}

/// A reversal of `c` that did not stand (MONEY2-9: a refund that failed at the provider, a dispute
/// the merchant won): the reversal this server booked under the provider's `key` is undone - the
/// books' correction and the checkout approved again once no other reversal of it stands
/// ([`payments::restore_reversal`]), in one transaction with the event's note. A key that names no
/// reversal of this checkout (the event that booked it was never taken, or the key is another's)
/// leaves everything as it is: nothing is undone that was never done, and the operator's list
/// shows what the provider said.
async fn restore_booked<H: HttpPost>(
    svc: &Service<H>,
    c: &Stored,
    key: Option<&str>,
    now: azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>,
    note: &Stmt,
) -> Result<&'static str, Response> {
    let Some(key) = key else {
        log_err("a reversal was undone at the provider without naming it: nothing is restored");
        return Ok("nothing to restore");
    };
    let sql = "select id from payment_events where checkout_id = ? and kind in ('refund', 'chargeback') and provider_ref = ? order by id limit 1";
    let found = svc
        .dbs
        .biz
        .query(sql, args![c.id.clone(), key])
        .await
        .map_err(db_err)?;
    let Some(event) = found.first().map(|r| r.i64("id")) else {
        log_err(&format!(
            "{key} undoes a reversal this server never booked: nothing is restored"
        ));
        return Ok("nothing to restore");
    };
    match payments::restore_reversal(
        &svc.dbs.biz,
        event,
        payments::Dated::Worker(now),
        Some(note.clone()),
    )
    .await
    .map_err(db_err)?
    {
        payments::Restored::Booked { approved } => {
            if approved {
                let sql = "select checkout_id from payment_events where id = ?";
                let rows = svc.dbs.biz.query(sql, args![event]).await.map_err(db_err)?;
                if let Some(checkout) = rows.first().map(|r| r.str("checkout_id")) {
                    money_seal::note_stopped(svc, &checkout, false).await;
                }
            }
            payments::lift_stop(&svc.dbs.biz, &svc.dbs.accounts, event)
                .await
                .map_err(db_err)?;
            Ok("restored")
        }
        payments::Restored::Nothing => {
            // a first try that was cut may have left the mandate stopped
            payments::lift_stop(&svc.dbs.biz, &svc.dbs.accounts, event)
                .await
                .map_err(db_err)?;
            Ok("restored before")
        }
    }
}

/// Ends again the sessions of the pending checkout `c` that a surface switch replaced
/// (REVIEW28 T1-1 step 7; MONEY-APPS-6). The switch expires the old session once the checkout
/// names the new one and logs a failure of that expiry only, so an old session whose expiry failed
/// stays payable for its hour beside the new one, and a payer who paid in both was charged twice.
/// The checkout's objects are read first and its session after, so a switch running at that
/// moment is never ended by its own sweep (a session linked after the session was stored is the
/// new one). Only the objects of the last two days are looked at: a session ends within an hour
/// of its making. An old session found already paid (`session_complete`) is the one the checkout
/// waits for: it goes back to it, as the switch does, and the read that follows approves it.
/// Problems go to `problems` (the tick's events); the checkout comes back on the session it is on.
async fn sweep_replaced<H: HttpPost>(
    svc: &Service<H>,
    p: &Provider,
    http: &dyn super::Http,
    c: Stored,
    now: i64,
    problems: &mut Vec<String>,
) -> Stored {
    let since = now.div_euclid(86_400) - 1;
    let rows = svc
        .dbs
        .biz
        .query(
            RECENT_OBJECTS,
            args![p.keys.id.as_str(), c.id.clone(), since, OBJECTS_READ],
        )
        .await;
    let linked: Vec<String> = match rows {
        Ok(rows) => rows.iter().map(|r| r.str("object_id")).collect(),
        Err(e) => {
            problems.push(format!("reconcile: {e}"));
            return c;
        }
    };
    let sessions = p.adapter.sessions_among(&linked);
    if sessions.len() < 2 {
        return c;
    }
    // the checkout's session now, read after its objects
    let mut c = match stored(svc, &c.id).await {
        Ok(fresh) if fresh.status == "pending" => fresh,
        Ok(fresh) => return fresh,
        Err(e) => {
            problems.push(format!("reconcile: {}", crate::error_code(&e)));
            return c;
        }
    };
    let Some(on) = c.provider_session.clone() else {
        return c;
    };
    for old in sessions
        .into_iter()
        .filter(|s| s.as_str() != on)
        .take(SWEEP_MAX)
    {
        match p.adapter.expire_session(http, &p.keys, old, now).await {
            Ok(()) => {}
            Err(AdapterError::Refused { code, .. }) if code == "session_complete" => {
                let back = "update checkouts set provider_session = ? where id = ? and provider_session = ?";
                match svc
                    .dbs
                    .biz
                    .execute(back, args![old.clone(), c.id.clone(), on.clone()])
                    .await
                {
                    Ok(_) => c.provider_session = Some(old.clone()),
                    Err(e) => problems.push(format!("reconcile: {e}")),
                }
                // the checkout is on another session now: the others wait for the next run
                break;
            }
            Err(e) => problems.push(format!(
                "reconcile: {}: a replaced session was not ended: {e}",
                p.keys.id
            )),
        }
    }
    c
}

/// Ends the pending checkout `id` past its days (`created_at` before `old`) once its provider's
/// session was read (MONEY2-5): whatever the read said - unpaid, open, a payment that is approved
/// or booked as late money by now - the checkout is over unless the read made it something else;
/// the statement changes only a checkout that is still pending. A checkout still within its days
/// is left alone.
async fn expire_read<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    created_at: Option<azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>>,
    old: azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>,
    problems: &mut Vec<String>,
) {
    // a row that names no day is never expired here
    if !created_at.is_some_and(|t| t < old) {
        return;
    }
    let sql = "update checkouts set status = 'expired' where id = ? and status = 'pending'";
    if let Err(e) = svc.dbs.biz.execute(sql, args![id]).await {
        problems.push(format!("reconcile: {e}"));
    }
}

/// The checkout the last reconcile's batch ended at, as `(created_at, id)`: none when the last batch was
/// not full (the list ended; this run starts at the oldest), or no checkout is left to name. The row is
/// joined to its checkout: one the retention took is no cursor.
async fn cursor_read<H: HttpPost>(svc: &Service<H>) -> Result<Option<(i64, String)>, HranaError> {
    let sql = "select c.created_at as at, o.checkout_id as id from provider_objects o join checkouts c on c.id = o.checkout_id where o.provider = ? and o.object_id = ?";
    let rows = svc
        .dbs
        .biz
        .query(sql, args![CURSOR_PROVIDER, CURSOR_OBJECT])
        .await?;
    Ok(rows.first().map(|r| (r.i64("at"), r.str("id"))))
}

/// Keeps the cursor: the walk goes on after checkout `next`, or (none) starts at the oldest again. One
/// statement, so the row is the old cursor or the new one and never two or none in between.
async fn cursor_keep<H: HttpPost>(
    svc: &Service<H>,
    next: Option<&str>,
    now: azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>,
) -> Result<(), HranaError> {
    let day = now.get().div_euclid(86_400);
    let stmt = match next {
        Some(id) => Stmt::new(
            "insert or replace into provider_objects(provider, object_id, checkout_id, day) values(?, ?, ?, ?)",
            args![CURSOR_PROVIDER, CURSOR_OBJECT, id, day],
        ),
        None => Stmt::new(
            "delete from provider_objects where provider = ? and object_id = ?",
            args![CURSOR_PROVIDER, CURSOR_OBJECT],
        ),
    };
    svc.dbs.biz.execute(&stmt.sql, stmt.args).await.map(|_| ())
}

/// The hourly reconcile from the tick: pending provider checkouts are read back from their
/// provider (a webhook may have been lost), and the ones past [`PENDING_DAYS`] are expired.
/// Problems are returned for the tick's events.
pub async fn reconcile<H: HttpPost>(svc: &Service<H>, now: i64) -> Vec<String> {
    let mut problems = Vec::new();
    if svc.providers.is_empty() {
        return problems;
    }
    {
        let mut st = svc.state.lock().unwrap_or_else(|p| p.into_inner());
        if now - st.last_reconcile < RECONCILE_EVERY_SECS.to_i64() {
            return problems;
        }
        st.last_reconcile = now;
    }
    let old = azlin_proto::time::day_start(now) - PENDING_DAYS.secs().to_i64();
    let old_at = azlin_proto::units::UnixSecs::new(old);
    // a pending checkout with no session at its provider can never be paid: it ends at its days.
    // One WITH a session is read back FIRST, below - a payment made on day 1 whose webhook never
    // arrived (a bad deploy, a rotated secret nobody noticed) is approved or booked as late money,
    // never expired unread (MONEY2-5: the blanket expiry came before the read) - and ends after
    // its read
    let expire = "update checkouts set status = 'expired' where status = 'pending' and provider is not null and provider_session is null and created_at < ?";
    if let Err(e) = svc.dbs.biz.execute(expire, args![old]).await {
        problems.push(format!("reconcile: {e}"));
        return problems;
    }
    // The checkouts of a provider this server holds no settings for cannot be read back, ever: they
    // take no place in the batch below (20 of them, the oldest, held back every other provider's
    // reads until the retention took the rows: MONEY3-7) and end at their days, said once with how
    // many. Their payments, if any, arrive on that provider's webhook, which this server has no
    // adapter for either.
    let ids: Vec<&str> = svc
        .providers
        .list
        .iter()
        .map(|p| p.keys.id.as_str())
        .collect();
    let marks = vec!["?"; ids.len()].join(", ");
    let mut gone = ids
        .iter()
        .map(|id| azlin_proto::hrana::Value::from(*id))
        .collect::<Vec<_>>();
    gone.push(azlin_proto::hrana::Value::from(old));
    let expire_gone = format!("update checkouts set status = 'expired' where status = 'pending' and provider is not null and provider_session is not null and provider not in ({marks}) and created_at < ?");
    match svc.dbs.biz.execute(&expire_gone, gone).await {
        Ok(0) => {}
        Ok(n) => problems.push(format!(
            "reconcile: {n} pending checkout(s) of a provider this server has no settings for were expired at their days: nothing can read them back"
        )),
        Err(e) => {
            problems.push(format!("reconcile: {e}"));
            return problems;
        }
    }
    // The batch: the checkouts of the providers it can read, in the order of (created_at, id) AFTER
    // the cursor the last run left (MONEY3-7). The oldest 20 every time made a window that checkouts
    // it could not read, or that stay unpaid within their days, held for good; the cursor walks the
    // list, and a run that reaches its end starts again at the oldest. The cursor is in the control
    // database: kept in this isolate's memory, a Worker recycled between two ticks read the same
    // oldest 20 again and again (MONEY5-3).
    let cursor = match cursor_read(svc).await {
        Ok(found) => found,
        // a database `schema apply` has not reached has no cursor: the walk starts at the oldest
        Err(e) if e.is_schema_gap() => None,
        // not "the list ended": said, and the walk starts at the oldest as it did before there
        // was a cursor
        Err(e) => {
            problems.push(format!(
                "reconcile: the cursor was not read, the batch starts at the oldest: {e}"
            ));
            None
        }
    };
    let (after_at, after_id) = cursor.clone().unwrap_or((-1, String::new()));
    let sql = format!("select * from checkouts where status = 'pending' and provider in ({marks}) and provider_session is not null and (created_at > ? or (created_at = ? and id > ?)) order by created_at, id limit ?");
    let mut a = ids
        .iter()
        .map(|id| azlin_proto::hrana::Value::from(*id))
        .collect::<Vec<_>>();
    a.push(azlin_proto::hrana::Value::from(after_at));
    a.push(azlin_proto::hrana::Value::from(after_at));
    a.push(azlin_proto::hrana::Value::from(after_id));
    a.push(azlin_proto::hrana::Value::from(RECONCILE_BATCH));
    // a database without the provider columns is behind the code: a problem for the tick's
    // events, not a reconcile that found nothing to read back (REVIEW28 X-AR3-N6)
    let rows = match svc.dbs.biz.query(&sql, a).await {
        Ok(r) => r,
        Err(e) => {
            problems.push(format!("reconcile: {e}"));
            return problems;
        }
    };
    // advanced by the batch, before its reads: a checkout that fails - or a run cut half way - never
    // holds the walk; written only when there is a cursor to move or to clear
    let next = (rows.len() as i64 >= RECONCILE_BATCH)
        .then(|| rows.iter().last().map(|r| r.str("id")))
        .flatten();
    if next.is_some() || cursor.is_some() {
        if let Err(e) =
            cursor_keep(svc, next.as_deref(), azlin_proto::units::UnixSecs::new(now)).await
        {
            problems.push(format!(
                "reconcile: the cursor was not kept, the next run reads this batch again: {e}"
            ));
        }
    }
    let Some(http) = svc.provider_http.as_deref() else {
        return problems;
    };
    let pending: Vec<(
        Stored,
        Option<azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>>,
    )> = rows
        .iter()
        .map(|r| {
            (
                Stored::of(&r),
                r.opt_i64("created_at")
                    .map(azlin_proto::units::UnixSecs::new),
            )
        })
        .collect();
    for (c, created_at) in pending {
        let (Some(provider), Some(_)) = (&c.provider, &c.provider_session) else {
            continue;
        };
        let provider = provider.clone();
        let Some(p) = svc.providers.get(&provider) else {
            continue;
        };
        let id = c.id.clone();
        // a session a surface switch replaced and could not end is ended here (REVIEW28 T1-1 step
        // 7; MONEY-APPS-6), and the read below is of the session the checkout is on after that
        let c = sweep_replaced(svc, p, http, c, now, &mut problems).await;
        let Some(session) = c.provider_session.clone() else {
            continue;
        };
        let ev = match p.adapter.fetch(http, &p.keys, &session, now).await {
            Ok(ev) => ev,
            Err(e) => {
                // the code only: a checkout id next to a time would date its payment
                problems.push(format!("reconcile: {provider}: {e}"));
                // unread, a pending checkout is not expired: the provider may hold a payment for
                // it. One that stayed unreadable for twice its days is over anyway - no session
                // lasts so long - and says so once
                if created_at.is_some_and(|t| t.get() < old - PENDING_DAYS.secs().to_i64()) {
                    problems.push(format!(
                        "reconcile: {provider}: a checkout older than {} days was expired unread",
                        2 * PENDING_DAYS.get()
                    ));
                    expire_read(svc, &id, created_at, old_at, &mut problems).await;
                }
                continue;
            }
        };
        let Some(mut o) = p.adapter.map(&ev) else {
            expire_read(svc, &id, created_at, old_at, &mut problems).await;
            continue;
        };
        // a read names its session: the checkout it was made for
        if o.provider_ref.is_none() {
            o.provider_ref = c.provider_ref.clone();
        }
        // as a webhook: seen once applied, noted only after its effects (K2-17)
        let key = format!("{provider}:{}", o.event_id);
        match payments::webhook_seen(&svc.dbs.biz, &key).await {
            Ok(false) => {}
            Ok(true) => {
                expire_read(svc, &id, created_at, old_at, &mut problems).await;
                continue;
            }
            Err(e) => {
                problems.push(format!("reconcile: {}", crate::error_code(&e)));
                continue;
            }
        }
        match apply(svc, p, &o, now, &payments::webhook_note(&key, now)).await {
            Ok(_) => {
                payments::webhook_applied(&svc.dbs.biz, &key, now).await;
                expire_read(svc, &id, created_at, old_at, &mut problems).await;
            }
            Err(e) => problems.push(format!("reconcile: {provider}: {}", crate::error_code(&e))),
        }
    }
    problems
}

/// `GET /return/{ok|cancel|pending}`: the page a provider sends the payer back to. It names no
/// checkout (the app knows which one it waits for); in the app's webview the navigation is
/// cancelled before it loads, in a browser it says what happens next.
pub fn return_page(which: &str) -> Response {
    let (title, text) = match which {
        "ok" => ("Payment received", "AzDrive adds your storage in a moment. You can close this tab."),
        "cancel" => ("Payment cancelled", "Nothing was charged. You can close this tab and pick another way to pay in AzDrive."),
        "pending" => ("Payment on its way", "Your bank confirms the payment in a few days; AzDrive adds your storage then. You can close this tab."),
        _ => return Response::error(404, "not_found", "no such page"),
    };
    let html = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title></head>\
         <body style=\"font: 15px system-ui, sans-serif; margin: 32px\"><h1>{title}</h1><p>{text}</p></body></html>"
    );
    let mut r = Response::text(200, &html, "text/html; charset=utf-8");
    r.headers.push((
        "content-security-policy".into(),
        "default-src 'none'; style-src 'unsafe-inline'".into(),
    ));
    r.headers.push(("cache-control".into(), "no-store".into()));
    r
}

/// The pay site's Stripe card fields page for the app's popover (`/fields/stripe/v1`): static,
/// Stripe.js and its own script only, its inputs in the fragment.
const STRIPE_FIELDS_HTML: &str = include_str!("../../pages/fields-stripe-v1.html");
const STRIPE_FIELDS_JS: &str = include_str!("../../pages/fields-stripe-v1.js");
/// The sources Stripe's security guide names for Stripe.js and its frames, and nothing else.
const STRIPE_FIELDS_CSP: &str = "default-src 'none'; \
    script-src 'self' https://js.stripe.com https://*.js.stripe.com; \
    frame-src https://js.stripe.com https://*.js.stripe.com https://hooks.stripe.com; \
    connect-src https://api.stripe.com; img-src https://*.stripe.com; style-src 'unsafe-inline'; \
    base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

fn static_page(body: &str, content_type: &str) -> Response {
    let mut r = Response::text(200, body, content_type);
    r.headers.push(("cache-control".into(), "no-store".into()));
    r.headers
        .push(("x-content-type-options".into(), "nosniff".into()));
    r
}

/// Whether `key` is a publishable key of Stripe as it may stand in the page: letters, digits and `_` only.
fn publishable(key: &str) -> bool {
    (key.starts_with("pk_live_") || key.starts_with("pk_test_"))
        && key.len() <= 256
        && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// `GET /fields/stripe/v1`. `account` is this server's publishable key, and the page pays nobody else: a link to it
/// cannot name another one. A server without a key has no card page.
pub fn stripe_fields_page(account: Option<&str>) -> Response {
    let Some(account) = account.filter(|key| publishable(key)) else {
        return Response::error(404, "not_found", "this server takes no cards");
    };
    let html = STRIPE_FIELDS_HTML.replace("{account}", account);
    let mut r = static_page(&html, "text/html; charset=utf-8");
    r.headers
        .push(("content-security-policy".into(), STRIPE_FIELDS_CSP.into()));
    r.headers
        .push(("referrer-policy".into(), "no-referrer".into()));
    // the page of somebody who opened this one in a window gets no hold of that window: it could send "pay now" to it
    r.headers
        .push(("cross-origin-opener-policy".into(), "same-origin".into()));
    r
}

/// `GET /fields/stripe/v1.js`.
pub fn stripe_fields_script() -> Response {
    static_page(STRIPE_FIELDS_JS, "text/javascript; charset=utf-8")
}

/// `GET /_bridge/{message}`: a fields page's message to the app. The app cancels these before
/// they load; a browser showing the page gets nothing and the page stays.
pub fn bridge_answer() -> Response {
    Response {
        status: 204,
        headers: vec![("cache-control".into(), "no-store".into())],
        body: Vec::new(),
    }
}

/// The pay site's page at `path` (a GET): the fields page and its script, the bridge's answer
/// and the return pages. `account` is this server's publishable key ([`stripe_fields_page`]). They need no database, so
/// the Worker answers them before anything else is set up.
pub fn pay_page(path: &str, account: Option<&str>) -> Option<Response> {
    match path {
        "/fields/stripe/v1" => return Some(stripe_fields_page(account)),
        "/fields/stripe/v1.js" => return Some(stripe_fields_script()),
        _ => {}
    }
    if path
        .strip_prefix("/_bridge/")
        .is_some_and(|m| !m.is_empty() && !m.contains('/'))
    {
        return Some(bridge_answer());
    }
    let page = return_page(path.strip_prefix("/return/")?);
    (page.status == 200).then_some(page)
}

/// Whether the pay site's origin answers `path`: its pages only, never the token API (a page
/// there could otherwise reach the API from the origin the popover trusts).
pub fn pay_site_serves(path: &str) -> bool {
    pay_page(path, None).is_some()
}
