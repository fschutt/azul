//! A top-up: a checkout like the others (tier [`TIER`], no months), opened at the payment provider's
//! hosted page and approved by its verified webhook (`providers::routes`), or paid with cash by
//! post. Beside the checkout stands a `credit_topups` row with the account sealed in it; the app
//! sees the top-up's own id and never the checkout's.
//!
//! An order counts once: its key (else the signed request) is the row's unique `request`. An
//! account has top-ups in one currency only, checked in the transaction that makes the row.

use azlin_contract::credits::{RedeemRequest, TopupAnswer, TopupOrder};
use azlin_contract::{minor_digits, Currency};
use azlin_credits::server::{
    id_of,
    orders::{self, Order},
};
use azlin_credits::{Micros, Round};
use azlin_proto::args;
use azlin_proto::hrana::{Check, HttpPost, Row, Stmt, StmtKind, Tx, TxError};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::credits::{
    self, body, claim, marks, member, no, refuse, tag, tags, today, Now, Settings,
};
use crate::providers::offer::offers;
use crate::providers::routes::{self, Choice};
use crate::providers::{OfferCtx, SurfaceKind};
use crate::{
    cash, credits_book as book, credits_money, db_err, log_err, ApiResult, Request, Response,
    Service,
};

/// The tier of a top-up's checkout.
pub const TIER: &str = "credits";
const ID: &str = "tu_";
/// Why the transaction of a new top-up is refused.
const OTHER_CURRENCY: &str = "another top-up of the account is in another currency";

/// What a top-up's row seals: whose it is, and the name of its movements in the ledger. The name
/// stands in the account's journal, so it is no name of the top-up.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Link {
    pub account: String,
    pub name: String,
    /// The order's key, for its tag under a later token master.
    pub request: String,
    /// The machine that ordered it, which alone is told the code; none for an automatic charge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// What redeems it: random, and no part of the id, which stands in addresses.
    pub code: String,
    /// The provider's names of the way to pay an automatic charge was asked with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept: Option<String>,
}

/// A `credit_topups` row with its checkout's status.
#[derive(Debug, Clone)]
pub(crate) struct Topup {
    pub topup: String,
    pub checkout: String,
    pub said: String,
    pub link: String,
    pub gen: i64,
    pub currency: String,
    pub amount: i64,
    pub page: Option<String>,
    pub keep_method: i64,
    pub charge: Option<String>,
    pub moves: i64,
    pub credited: i64,
    pub intent: Option<i64>,
    pub day: i64,
    pub status: String,
    pub provider: Option<String>,
    pub provider_ref: Option<String>,
    pub method: Option<String>,
    /// The last attempt at it failed.
    pub failed: bool,
}

pub(crate) const SELECT: &str = "select t.*, c.status, c.provider, c.provider_ref, c.provider_method, c.decline_reason from credit_topups t join checkouts c on c.id = t.checkout_id";

impl Topup {
    pub fn of(r: &Row<'_>) -> Topup {
        Topup {
            topup: r.str("topup"),
            checkout: r.str("checkout_id"),
            said: r.str("said"),
            link: r.str("link"),
            gen: r.i64("gen"),
            currency: r.str("currency"),
            amount: r.i64("amount_micros"),
            page: r.opt_str("page"),
            keep_method: r.i64("keep_method"),
            charge: r.opt_str("charge"),
            moves: r.i64("moves"),
            credited: r.i64("credited_micros"),
            intent: r.opt_i64("intent_micros"),
            day: r.i64("day"),
            status: r.str("status"),
            provider: r.opt_str("provider"),
            provider_ref: r.opt_str("provider_ref"),
            method: r.opt_str("provider_method"),
            failed: r.opt_str("decline_reason").is_some(),
        }
    }

    pub fn link<H: HttpPost>(&self, svc: &Service<H>) -> Result<Link, Response> {
        let text = credits::unseal(svc, self.gen, &self.topup, &self.link)?;
        serde_json::from_str(&text)
            .map_err(|_| refuse(500, "internal", "A record of the credits does not read."))
    }

    /// The state on the wire.
    fn state(&self) -> &'static str {
        match self.status.as_str() {
            "pending" | cash::AWAITING => "open",
            "approved" => "paid",
            // a part of it was taken back: what is left is in the balance
            "reversed" if self.credited > 0 => "paid",
            "expired" => "expired",
            _ => "failed",
        }
    }

    /// Where it stands, for the machine `device`.
    fn answer(&self, link: &Link, device: &str) -> TopupAnswer {
        let state = self.state();
        TopupAnswer {
            id: self.topup.clone(),
            url: self.page.clone().unwrap_or_default(),
            state: state.to_string(),
            code: (state == "paid" && link.device.as_deref() == Some(device))
                .then(|| link.code.clone()),
        }
    }
}

/// The top-up `id`.
pub(crate) async fn read<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
) -> Result<Option<Topup>, Response> {
    let rows = svc
        .dbs
        .biz
        .query(&format!("{SELECT} where t.topup = ?"), args![id])
        .await
        .map_err(db_err)?;
    Ok(rows.first().map(|r| Topup::of(&r)))
}

/// The top-up an order made before, by its key, whichever generation tagged it.
async fn ordered<H: HttpPost>(svc: &Service<H>, request: &str) -> Result<Option<Topup>, Response> {
    let tags = tags(svc, "request", request);
    let sql = format!("{SELECT} where t.request in ({})", marks(tags.len()));
    let rows = svc
        .dbs
        .biz
        .query(&sql, tags.into_iter().map(Into::into).collect())
        .await
        .map_err(db_err)?;
    Ok(rows.first().map(|r| Topup::of(&r)))
}

/// How a top-up is paid.
enum Way {
    Cash,
    Provider(Box<Choice>),
}

/// The provider and the page for the order's way to pay, as the checkout's offers have them: a
/// hosted page the system browser opens, asking nothing of the app.
fn way<H: HttpPost>(svc: &Service<H>, order: &Order, country: &str) -> Result<Way, Response> {
    let method = orders::method_id(order.method.as_deref());
    let currency = order.currency.as_str();
    if method == cash::METHOD {
        if svc.config().cash.is_none() || currency != cash::CURRENCY {
            return Err(refuse(400, "bad_method", "Cash by post is not taken here."));
        }
        return Ok(Way::Cash);
    }
    let ctx = OfferCtx {
        country,
        currencies: vec![currency.to_string()],
        base: currency,
        months: 1,
        ..OfferCtx::default()
    };
    let hosted = [SurfaceKind::Browser, SurfaceKind::Page];
    let mut best: Option<(bool, String, SurfaceKind)> = None;
    for o in offers(&svc.providers, &ctx) {
        for m in o.methods.iter().filter(|m| {
            m.method == method && m.currency == currency && m.identity_in_app.is_empty()
        }) {
            let keeps = svc
                .providers
                .get(o.provider)
                .is_some_and(|p| p.adapter.keeps_method(method));
            let Some(surface) = hosted.into_iter().find(|s| m.surfaces.contains(s)) else {
                continue;
            };
            if order.keep_method && !keeps {
                continue;
            }
            if best
                .as_ref()
                .is_none_or(|(preferred, ..)| m.preferred && !preferred)
            {
                best = Some((m.preferred, o.provider.to_string(), surface));
            }
        }
    }
    let Some((_, provider, surface)) = best else {
        let why = if order.keep_method {
            "This way to pay cannot be charged again by itself."
        } else {
            "No such way to pay here."
        };
        return Err(refuse(400, "bad_method", why));
    };
    // no service starts with a top-up: what is not spent can go back (`credits_refund`), so there
    // is no withdrawal right to give up and the checkout's question about it has its answer here
    let ask = json!({"provider": provider, "method": method, "country": country, "surface": surface.name(), "withdrawal_consent": true});
    let choice = routes::choice(svc, &ask, &[currency.to_string()], currency)?;
    let mut choice = choice.ok_or_else(|| refuse(400, "bad_method", "No such way to pay here."))?;
    choice.keep = order.keep_method;
    Ok(Way::Provider(Box::new(choice)))
}

/// `POST /v1/credits/topup`.
pub(crate) async fn create<H: HttpPost>(
    svc: &Service<H>,
    set: &Settings,
    req: &Request,
    now: Now,
) -> ApiResult {
    let b: TopupOrder = body(req)?;
    let caller = member(svc, set, req, &b.account, now).await?;
    let (device, owner) = orders::machine(&caller).map_err(no)?;
    let known = book::load(svc, &b.account, now)
        .await?
        .ok_or_else(book::no_account)?;
    let order = orders::topup(&b, &known.ledger, &set.config, owner).map_err(no)?;
    let source = credits::source_of(req, &claim(req, now)?, b.key.as_deref());
    let request = format!("{}\n{}", b.account, source.0);
    let said = id_of(&[
        order.amount.0.to_string().as_bytes(),
        order.currency.as_str().as_bytes(),
        order.method.as_deref().unwrap_or("").as_bytes(),
        &[u8::from(order.keep_method)],
    ]);
    let answer = |t: Topup| {
        let link = t.link(svc)?;
        Ok(Response::answer(200, &t.answer(&link, device)))
    };
    let again = |t: Topup| {
        if t.said == said {
            answer(t)
        } else {
            Err(refuse(422, "key_reused", "This key named another top-up."))
        }
    };
    if let Some(t) = ordered(svc, &request).await? {
        // a try that was cut before its page was made: its evidence is written again, and the
        // provider makes the same session again
        if t.said == said && t.page.is_none() && t.status == "pending" {
            let (country, vat) = evidence(svc, req, &order, now).await?;
            if let Way::Provider(choice) = way(svc, &order, &country)? {
                crate::tax::record_checkout(&svc.dbs.biz, &t.checkout, &vat, now.get()).await?;
                return answer(open(svc, t, &choice, now).await?);
            }
        }
        return again(t);
    }
    let new = NewTopup {
        account: &b.account,
        device: Some(device),
        request: &request,
        said: &said,
        currency: &order.currency,
        amount: order.amount,
        cents: minor(order.currency.as_str(), order.amount.0),
        keep: order.keep_method,
    };
    let made = store(svc, req, &order, &new, now).await?;
    match made {
        Some((t, Way::Provider(choice))) => answer(open(svc, t, &choice, now).await?),
        Some((t, Way::Cash)) => answer(t),
        // the same order at the same moment came first
        None => ordered(svc, &request)
            .await?
            .map_or_else(|| Err(book::busy()), again),
    }
}

/// Cents of the currency for micro-units: a pack is a whole number of units.
pub(crate) fn minor(currency: &str, micros: u64) -> i64 {
    i64::try_from(Micros(micros).to_minor(minor_digits(currency), Round::Down)).unwrap_or(0)
}

/// The payer's country - what the order says, else where the request comes from - and the VAT the
/// sale gets if the payment confirms it: a top-up is taxed when it is paid.
async fn evidence<H: HttpPost>(
    svc: &Service<H>,
    req: &Request,
    order: &Order,
    now: Now,
) -> Result<(String, crate::tax::Provisional), Response> {
    let ip = || {
        req.header("cf-ipcountry")
            .map(|c| c.trim().to_ascii_uppercase())
            .filter(|c| c.len() == 2 && c != "XX" && c != "T1")
    };
    let country = order
        .country
        .clone()
        .or_else(ip)
        .unwrap_or_else(|| "DE".into());
    let cents = minor(order.currency.as_str(), order.amount.0);
    let declared = order
        .country
        .as_ref()
        .map_or_else(|| json!({}), |c| json!({"country": c}));
    let vat = crate::tax::provisional(
        &svc.dbs.biz,
        &svc.tax_trust(now.get()).await?,
        req,
        &declared,
        None,
        TIER,
        0,
        cents,
        now.get(),
    )
    .await?;
    Ok((country, vat))
}

/// Stores the checkout and the top-up in one transaction; none when the order is there already.
async fn store<H: HttpPost>(
    svc: &Service<H>,
    req: &Request,
    order: &Order,
    new: &NewTopup<'_>,
    now: Now,
) -> Result<Option<(Topup, Way)>, Response> {
    let (country, vat) = evidence(svc, req, order, now).await?;
    let way = way(svc, order, &country)?;
    let (choice, status, method) = match &way {
        Way::Cash => (None, cash::AWAITING, cash::METHOD.to_string()),
        Way::Provider(c) => (Some(&**c), "pending", c.ladder_method.to_string()),
    };
    let pay = Pay {
        status,
        method,
        provider: choice.map(|c| (c.provider.clone(), c.method.clone())),
        rate: vat.entry.rate_permille,
        country: Some(country),
    };
    let Some(t) = insert(svc, new, &pay, now).await? else {
        return Ok(None);
    };
    crate::tax::record_checkout(&svc.dbs.biz, &t.checkout, &vat, now.get()).await?;
    Ok(Some((t, way)))
}

/// A top-up to be made.
pub(crate) struct NewTopup<'a> {
    pub account: &'a str,
    /// The machine that orders it; none for an automatic charge.
    pub device: Option<&'a str>,
    pub request: &'a str,
    pub said: &'a str,
    pub currency: &'a Currency,
    pub amount: Micros,
    pub cents: i64,
    pub keep: bool,
}

/// How its checkout is paid.
pub(crate) struct Pay {
    pub status: &'static str,
    pub method: String,
    /// The provider and its method.
    pub provider: Option<(String, String)>,
    pub rate: u32,
    pub country: Option<String>,
}

/// The two rows of a new top-up; none when its order is there already.
pub(crate) async fn insert<H: HttpPost>(
    svc: &Service<H>,
    new: &NewTopup<'_>,
    pay: &Pay,
    now: Now,
) -> Result<Option<Topup>, Response> {
    let master = svc.current_master().await?;
    let gen = i64::from(master.gen);
    let (checkout, topup) = (azlin_proto::random_id("ck_"), azlin_proto::random_id(ID));
    let link = Link {
        account: new.account.to_string(),
        name: azlin_proto::random_id(""),
        request: new.request.to_string(),
        device: new.device.map(Into::into),
        code: azlin_proto::random_id(orders::CODE),
        kept: None,
    };
    let code = tag(&master, "code", &link.code);
    let link = serde_json::to_string(&link).map_err(|e| refuse(500, "internal", &e.to_string()))?;
    let sealed = credits::seal(&master, &topup, &link);
    let page = (pay.status == cash::AWAITING).then(|| {
        let base = svc.config().base_url;
        format!("{}/v1/credits/cash/{topup}", base.trim_end_matches('/'))
    });
    // the payment side keeps the day only (D37)
    let (day_start, day) = (azlin_proto::time::day_start(now.get()), today(now));
    let provider_ref = pay.provider.as_ref().map(|_| azlin_proto::random_id("pr_"));
    let amount = book::int(new.amount.0)?;
    let tags = tags(svc, "account", new.account);
    let mut other: Vec<azlin_proto::hrana::Value> =
        tags.iter().map(|t| t.as_str().into()).collect();
    other.push(new.currency.as_str().into());
    let mut tx = Tx::new();
    // one currency for an account, also before its first top-up is paid; one that ended unpaid
    // does not count
    tx.check(
        Check::Absent(
            format!(
                "select 1 from credit_topups t join checkouts c on c.id = t.checkout_id where t.account_tag in ({}) and t.currency != ? and c.status not in ('expired', 'declined', 'rejected')",
                marks(tags.len())
            ),
            other,
        ),
        OTHER_CURRENCY,
    );
    tx.push(Stmt::new(
        "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, currency, provider, provider_ref, provider_method, recurring, tokens_only) values(?,?,?,0,?,?,?,?,?,?,?,?,?,0,1)",
        args![
            checkout.as_str(),
            TIER,
            pay.method.as_str(),
            new.cents,
            pay.country.clone(),
            pay.rate,
            pay.status,
            day_start,
            new.currency.as_str(),
            pay.provider.as_ref().map(|p| p.0.clone()),
            provider_ref,
            pay.provider.as_ref().map(|p| p.1.clone())
        ],
    ));
    tx.push(Stmt::new(
        "insert into credit_topups(topup, checkout_id, request, said, account_tag, code_tag, link, gen, currency, amount_micros, page, auto, keep_method, day) values(?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        args![
            topup.as_str(),
            checkout.as_str(),
            tag(&master, "request", new.request),
            new.said,
            tag(&master, "account", new.account),
            code,
            sealed,
            gen,
            new.currency.as_str(),
            amount,
            page,
            i64::from(new.device.is_none()),
            i64::from(new.keep),
            day
        ],
    ));
    match svc.dbs.biz.commit(&tx).await {
        Ok(_) => {}
        Err(TxError::Refused(why)) if why == OTHER_CURRENCY => {
            let text = "Another top-up of this account is in another currency.";
            return Err(refuse(409, "other_currency", text));
        }
        Err(TxError::Refused(_)) => return Err(book::busy()),
        Err(TxError::Failed(e)) if e.kind() == Some(StmtKind::Unique) => return Ok(None),
        // not known whether it went in: nothing was asked of a provider, and the same order asked
        // again finds the row or makes it
        Err(TxError::Failed(e)) => return Err(db_err(e)),
    }
    read(svc, &topup).await?.map(Some).ok_or_else(book::busy)
}

/// Opens the provider's page of a stored top-up. The provider makes one session for one reference,
/// so a second call after a cut one gets the first one's page.
async fn open<H: HttpPost>(
    svc: &Service<H>,
    mut t: Topup,
    choice: &Choice,
    now: Now,
) -> Result<Topup, Response> {
    let reference = t.provider_ref.clone().unwrap_or_default();
    let priced = routes::Priced {
        tier: TIER,
        months: 0,
        amount_cents: minor(&t.currency, u64::try_from(t.amount).unwrap_or(0)),
        currency: &t.currency,
    };
    let made = match routes::open_session(svc, &t.checkout, choice, &reference, &priced, now.get())
        .await
    {
        Ok(made) => made,
        // the same order at the same moment may have the page by now
        Err(e) => {
            return read(svc, &t.topup)
                .await?
                .filter(|t| t.page.is_some())
                .ok_or(e)
        }
    };
    let url = made
        .pointer("/surface/url")
        .and_then(|u| u.as_str())
        .map(str::to_string);
    let url = url.ok_or_else(|| {
        refuse(
            502,
            "provider_unavailable",
            "The payment provider gave no page.",
        )
    })?;
    let sql = "update credit_topups set page = ? where topup = ? and page is null";
    let a = args![url.as_str(), t.topup.as_str()];
    if svc.dbs.biz.execute(sql, a).await.map_err(db_err)? == 1 {
        t.page = Some(url);
        return Ok(t);
    }
    // the same order at the same moment was first: a top-up has one page
    read(svc, &t.topup).await?.ok_or_else(book::busy)
}

fn no_such_topup() -> Response {
    refuse(404, "no_such_topup", "This top-up is unknown.")
}

/// The form of a top-up's id.
fn is_id(text: &str) -> bool {
    text.strip_prefix(ID).is_some_and(|r| {
        r.len() == 26
            && r.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    })
}

/// `GET /v1/credits/topup/{id}`: a paid one is in the balance once this has answered.
pub(crate) async fn get<H: HttpPost>(
    svc: &Service<H>,
    set: &Settings,
    req: &Request,
    id: &str,
    now: Now,
) -> ApiResult {
    // the form of the signature first: an unsigned question reads nothing
    claim(req, now)?;
    let found = if is_id(id) {
        read(svc, id).await?
    } else {
        None
    };
    let t = found.ok_or_else(no_such_topup)?;
    let account = t.link(svc)?.account;
    let caller = member(svc, set, req, &account, now).await.map_err(|r| {
        // a stranger learns nothing about a top-up, not even that it is there
        if credits_money::said(&r).starts_with("unknown_device") {
            no_such_topup()
        } else {
            r
        }
    })?;
    let (device, _) = orders::machine(&caller).map_err(no)?;
    credits_money::bring(svc, &t.topup, now).await?;
    let t = read(svc, id).await?.ok_or_else(no_such_topup)?;
    let link = t.link(svc)?;
    Ok(Response::answer(200, &t.answer(&link, device)))
}

/// `POST /v1/credits/redeem`: what the app does with the code of a paid top-up. The credit is the
/// top-up's and comes once, so a code asked again answers the same balance.
pub(crate) async fn redeem<H: HttpPost>(
    svc: &Service<H>,
    set: &Settings,
    req: &Request,
    now: Now,
) -> ApiResult {
    let b: RedeemRequest = body(req)?;
    let caller = member(svc, set, req, &b.account, now).await?;
    orders::machine(&caller).map_err(no)?;
    let unknown = || refuse(400, "bad_code", "This code is unknown.");
    if !b.code.starts_with(orders::CODE) || b.code.len() > 64 {
        return Err(unknown());
    }
    // found by a keyed hash of the code: no comparison here says how much of a guess was right
    let tags = tags(svc, "code", &b.code);
    let sql = format!("{SELECT} where t.code_tag in ({})", marks(tags.len()));
    let a = tags.into_iter().map(Into::into).collect();
    let rows = svc.dbs.biz.query(&sql, a).await.map_err(db_err)?;
    let t = rows.first().map(|r| Topup::of(&r)).ok_or_else(unknown)?;
    if t.link(svc)?.account != b.account || !matches!(t.status.as_str(), "approved" | "reversed") {
        return Err(unknown());
    }
    credits_money::bring(svc, &t.topup, now).await?;
    credits::status(svc, &b.account, &caller, now).await
}

/// Opens a top-up that ended without its money, for money that came after all: the payer paid,
/// so it is credited (`providers::routes::apply`, before it approves the checkout). Not when the
/// account has gone on in another currency: then the payment is booked for the operator to send
/// back, as any payment of a closed checkout.
pub(crate) async fn reopen<H: HttpPost>(svc: &Service<H>, checkout: &str) -> Result<(), Response> {
    let rows = svc
        .dbs
        .biz
        .query(
            &format!("{SELECT} where t.checkout_id = ?"),
            args![checkout],
        )
        .await
        .map_err(db_err)?;
    let Some(t) = rows.first().map(|r| Topup::of(&r)) else {
        return Ok(());
    };
    // the account's top-ups under every token master
    let tags = tags(svc, "account", &t.link(svc)?.account);
    let sql = format!(
        "update checkouts set status = 'pending' where id = ? and tier = ? and status in ('expired', 'declined') and not exists \
         (select 1 from credit_topups o join checkouts c on c.id = o.checkout_id \
          where o.currency != ? and c.status not in ('expired', 'declined', 'rejected') and o.account_tag in ({}))",
        marks(tags.len())
    );
    let mut a = args![checkout, TIER, t.currency.as_str()];
    a.extend(tags.into_iter().map(azlin_proto::hrana::Value::from));
    svc.dbs
        .biz
        .execute(&sql, a)
        .await
        .map(|_| ())
        .map_err(db_err)
}

/// `GET /v1/credits/cash/{id}`: what the payer posts, and where. The id is the page's only key: it
/// is 128 random bits, and the page names no account.
pub(crate) async fn cash_page<H: HttpPost>(
    svc: &Service<H>,
    req: &Request,
    id: &str,
    now: Now,
) -> ApiResult {
    let found = if is_id(id) {
        read(svc, id).await?
    } else {
        None
    };
    let t = found
        .filter(|t| t.status == cash::AWAITING)
        .ok_or_else(no_such_topup)?;
    let c = svc.config().cash.ok_or_else(no_such_topup)?;
    let cents = minor(&t.currency, u64::try_from(t.amount).unwrap_or(0));
    let code = c.code_for(&t.checkout, cents).ok_or_else(|| {
        log_err("credits: a cash top-up without an activation code");
        refuse(500, "internal", "This page could not be made.")
    })?;
    let until = azlin_proto::time::ymd(
        (t.day * 86_400)
            .saturating_add(cash::EXPIRES_SECS.to_i64())
            .max(now.get()),
    );
    let german = req
        .header("accept-language")
        .is_some_and(|l| l.trim_start().to_ascii_lowercase().starts_with("de"));
    Ok(crate::credits_page::cash(
        &t, &code, &c.mail_to, &until, german,
    ))
}
