//! The payment side (§13.4, §18.2, D19, D37): checkouts, the fake provider with its test rules, vouchers,
//! payment events. It knows checkout IDs, tiers, amounts and VAT countries, never a drive.
//!
//! Mock rules (phase 0): card `4242 4242 4242 4242` approves, `4000 0000 0000 0002` declines (Luhn-checked,
//! never stored); IBAN `DE89 3704 0044 0532 0130 00` approves at once, any other valid IBAN after 2 s;
//! bank transfer approves after 5 s; vouchers `AZLIN-TEST-1M` / `AZLIN-TEST-EUR10`; a "fail the next
//! debit" switch tests the read-only path.

use azlin_proto::hrana::{Check, Client, HranaError, HttpPost, Stmt, StmtKind, Tx, TxError};
use azlin_proto::outcome::MayHaveApplied;
use azlin_proto::units::{Days, UnixSecs, WorkerClock};
use azlin_proto::{args, voucher};
use serde_json::json;

use azlin_proto::prices::TierState;

use azlin_contract::{
    Cents, CheckoutAnswer, CheckoutId, CheckoutRefusal, CheckoutStatusWire, Currency, DeclineWire,
    IdempotentScope, MailTo, Months, PriceNow, ReceiptWire, Rfc3339, Settles, ShownPrice,
    SHOWN_FIELD,
};
use serde::Serialize;

use crate::claim_key::{self, ClaimKey};
use crate::idempotent::{Committed, Guard, Kept, Once};
use crate::money_seal::{Order, Sale, Spend};
use crate::{
    cash, db_err, drives, log_err, money_seal, pool, tiers, tx_err, ApiResult, Request, Response,
    Service,
};

/// How long a sealed signup stays for its app to fetch (CLAIM CONTRACT v1): it is not deleted on
/// read, so an app that crashed before it saved the drive gets it again; purged this many days
/// after its `day`. A cash buyer's stays [`CASH_HANDOFF_KEPT_DAYS`] ([`purge_handoffs`]). The number is the
/// contract's ([`azlin_contract::HANDOVER_KEPT_DAYS`]), which the client's erase of the hand-over's secret reads
/// as well: a server that kept a hand-over longer than the client keeps its secret leaves a paid drive nobody can
/// open (X-DELTA-MONEY6-7).
pub const HANDOFF_KEPT_DAYS: azlin_proto::units::Days =
    azlin_proto::units::Days::new(azlin_contract::HANDOVER_KEPT_DAYS);

/// How many times as long a CASH buyer's sealed signup stays as a card payer's (MONEY2-2). A cash
/// buyer posted the money and went away: the operator activates the checkout when the post is
/// opened - up to [`cash::EXPIRES_SECS`] (60 days) after the order, whenever that is - and the
/// buyer's app asks once a day, only while it runs (a holiday, a replaced computer). The approval
/// nulls the claim key, so the server cannot seal a signup again: a hand-over purged before the app
/// came for it is a paid drive nobody can open. The factor is the contract's
/// ([`azlin_contract::CASH_HANDOVER_FACTOR`]), as the days are (X-DELTA-MONEY6-7).
pub const CASH_HANDOFF_FACTOR: u32 = azlin_contract::CASH_HANDOVER_FACTOR;

/// How long a cash buyer's sealed signup stays, from the day of the approval: 120 days.
pub const CASH_HANDOFF_KEPT_DAYS: azlin_proto::units::Days =
    azlin_proto::units::Days::new(HANDOFF_KEPT_DAYS.get() * CASH_HANDOFF_FACTOR);

// the hand-over of a cash buyer outlives the order's own wait twice over
const _: () = assert!(
    CASH_HANDOFF_KEPT_DAYS.secs().to_i64() >= 2 * cash::EXPIRES_SECS.to_i64(),
    "a cash buyer's sealed signup must outlive the order's 60 days at least twice"
);

/// The action a stopped mandate's events carry (§18.2: "a repeat: stop issuing tokens to that
/// mandate"); the token server refuses period tokens for every checkout of that mandate.
pub const STOP_MANDATE: &str = "stop issuing tokens for this mandate";
/// The action of a refund that came back from a request of the operator's (`azctl payments
/// refund`): handled when it arrives, and no repeat of anything.
pub const REFUNDED_ON_REQUEST: &str = "refunded on the operator's request";

/// The action `payments accept` records: the loss of one period is accepted (§18.2).
pub const ACCEPTED: &str = "accepted: costs at most one period (§18.2)";

/// The action of a `paid` event that is a second payment of a checkout paid already (the payer paid
/// in a session a surface switch had replaced as well as in the new one, REVIEW28-delta
/// MONEY-APPS-6): the books hold the money, the operator refunds that payment. The checkout stays
/// approved until the refunds reach what was paid in all - this payment's amount counts in
/// [`record_reversal`]'s threshold. The words of the three kinds of late money are
/// `azlin_proto::payment_events::Late`'s, which the watcher's `late-payment` page counts by (X-AR3-M1).
pub const LATE_SECOND_PAYMENT: &str = azlin_proto::payment_events::Late::SecondPayment.as_str();

/// The action of the `paid` event [`restore_reversal`] books for a REFUND that did not stand (it
/// failed at the provider, or was booked by mistake): the books' correction of the reversal. The
/// refund it answers no longer counts among the refunds that stand ([`answered_sql`]), so the
/// checkout is reversed again only by refunds that reach what it was paid for without it.
pub const RESTORED_REFUND: &str = "restored: a refund that did not stand";

/// The action of the `paid` event [`restore_reversal`] books for a SEPA return or a chargeback that
/// did not stand (a dispute the merchant won, a return that was a failure event of an earlier
/// attempt).
pub const RESTORED_RETURN: &str = "restored: a return or a chargeback that did not stand";

/// What [`restore_reversal`] writes on the reversal it undid, when that has no decision on it yet:
/// it is handled (no page waits for an accept of it), and the compensating sale names it.
pub const RESTORED_MARK: &str = "restored: it did not stand; a sale of the same amount is booked";

/// The reversals (`payment_events.kind`): a SEPA return, a chargeback, a refund. Owned by
/// `azlin_proto::payment_events` with the rest of the table's words, so the watcher counts by them too.
pub use azlin_proto::payment_events::REVERSALS;

/// The header the provider signs a webhook in: the hex HMAC-SHA256 of the raw body under the
/// webhook secret (`token-webhook-secret`, the Worker's `WEBHOOK_SECRET`), optionally `sha256=`.
pub const SIGNATURE_HEADER: &str = "x-provider-signature";

/// How old a webhook event may be (its signed `created_at`): the provider's retries stay inside;
/// a replay of an older event is refused even after its id has left `webhook_events`.
pub const WEBHOOK_MAX_AGE_SECS: azlin_proto::units::Secs =
    azlin_proto::units::Secs::new(7 * 86_400);

/// How far a webhook event's time may lie ahead of this server's clock.
pub const WEBHOOK_MAX_SKEW_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(300);

/// How many days an event id stays in `webhook_events`: longer than [`WEBHOOK_MAX_AGE_SECS`].
pub const WEBHOOK_IDS_KEPT_DAYS: azlin_proto::units::Days = azlin_proto::units::Days::new(8);

/// The signature the provider puts in [`SIGNATURE_HEADER`]: lowercase hex HMAC-SHA256 of `body`.
pub fn webhook_signature(secret: &str, body: &[u8]) -> String {
    azlin_proto::hex(&azlin_proto::hmac_sha256(secret.as_bytes(), body))
}

/// Whether `header` is the HMAC of the raw `body` under `secret`, compared in constant time. No
/// secret configured (or an empty one) and no header are never a match.
pub fn webhook_signature_ok(secret: Option<&str>, body: &[u8], header: Option<&str>) -> bool {
    let Some(secret) = secret.filter(|s| !s.is_empty()) else {
        return false;
    };
    let Some(given) = header.map(str::trim) else {
        return false;
    };
    let given = given.strip_prefix("sha256=").unwrap_or(given);
    let Some(given) = azlin_proto::hex_decode(given) else {
        return false;
    };
    let want = azlin_proto::hmac_sha256(secret.as_bytes(), body);
    azlin_proto::ct_eq(&want, &given)
}

/// The event's signed time: `created_at`, unix seconds or RFC 3339 (as GoCardless writes it).
pub fn webhook_event_time(body: &serde_json::Value) -> Option<i64> {
    match body.get("created_at")? {
        serde_json::Value::Number(n) => n.as_i64(),
        serde_json::Value::String(s) => azlin_proto::time::parse_iso(s),
        _ => None,
    }
}

/// An event from inside the window: at most [`WEBHOOK_MAX_AGE_SECS`] old and at most
/// [`WEBHOOK_MAX_SKEW_SECS`] ahead of `now`.
pub fn webhook_fresh(created_at: i64, now: i64) -> bool {
    now - created_at <= WEBHOOK_MAX_AGE_SECS.to_i64()
        && created_at - now <= WEBHOOK_MAX_SKEW_SECS.to_i64()
}

/// What the webhook records with a reversal (§18.2, X27): the first one on a mandate stays open for
/// the operator (`payments accept` or `payments stop-mandate`); a repeat on the same mandate stops
/// it at once.
pub fn reversal_action(kind: &str, earlier_reversals_on_mandate: i64) -> Option<&'static str> {
    if REVERSALS.contains(&kind) && earlier_reversals_on_mandate > 0 {
        Some(STOP_MANDATE)
    } else {
        None
    }
}

pub fn luhn_ok(number: &str) -> bool {
    let digits: Vec<u32> = number
        .chars()
        .filter(|c| c.is_ascii_digit())
        .map(|c| c as u32 - '0' as u32)
        .collect();
    if digits.len() < 12 {
        return false;
    }
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(i, d)| {
            if i % 2 == 1 {
                let x = d * 2;
                if x > 9 {
                    x - 9
                } else {
                    x
                }
            } else {
                *d
            }
        })
        .sum();
    sum.is_multiple_of(10)
}

pub fn iban_ok(iban: &str) -> bool {
    let s: String = iban
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if s.len() < 15 || s.len() > 34 {
        return false;
    }
    let rearranged = format!("{}{}", &s[4..], &s[..4]);
    let mut rem: u32 = 0;
    for c in rearranged.chars() {
        let v = c.to_digit(36).unwrap_or(0);
        if v >= 10 {
            rem = (rem * 100 + v) % 97;
        } else {
            rem = (rem * 10 + v) % 97;
        }
    }
    rem == 1
}

/// What a checkout costs and which ladder version it locks.
struct Priced {
    amount: i64,
    /// The signed ladder version whose price it pays; renewals of it keep that price.
    version: u64,
    currency: String,
    /// The earlier checkout whose lock a renewal uses.
    renews: Option<String>,
    /// What the answer tells the app about its price lock.
    lock: serde_json::Value,
}

impl Priced {
    /// This price in the words of the contract, which compares it with the one the buyer was shown.
    fn now(&self) -> Result<PriceNow, Response> {
        let wrong = || Response::error(500, "internal", "the price of this order cannot be said");
        let price = Cents {
            amount: u64::try_from(self.amount).map_err(|_| wrong())?,
            currency: Currency::parse(&self.currency).map_err(|_| wrong())?,
        };
        Ok(match self.renews {
            Some(_) => PriceNow::Renewal { price },
            None => PriceNow::List {
                list: self.version,
                price,
            },
        })
    }
}

/// Refuses an order that does not name what it costs ([`PriceNow::agreed`]), with the price now in the answer: the operator may have
/// put another list on sale while the buyer read the old one.
fn agreed(body: &serde_json::Value, now: &PriceNow) -> Result<(), Response> {
    let shown = match body.get(SHOWN_FIELD) {
        None | Some(serde_json::Value::Null) => None,
        Some(v) => Some(
            serde_json::from_value::<ShownPrice>(v.clone()).map_err(|_| {
                let why = "the price that was shown does not read as one";
                Response::error(400, "bad_request", why)
            })?,
        ),
    };
    now.agreed(shown.as_ref()).map_err(|refusal| {
        let why = "the order does not name what it costs now; no order was made";
        Response::refused(refusal, why)
    })
}

/// A checkout refused for its period: `allowed` the periods the order may name instead.
fn bad_months(allowed: &[u32], why: &str) -> Response {
    let allowed = allowed
        .iter()
        .filter_map(|m| Months::try_from(*m).ok())
        .collect();
    Response::refused(CheckoutRefusal::BadMonths { allowed }, why)
}

/// A checkout refused because its tier is closed for now (`why`: the gate's reason, for the
/// operator's view): the buyer may join the waitlist.
fn tier_unavailable(why: impl Serialize) -> Response {
    let refusal = CheckoutRefusal::TierUnavailable { waitlist: true };
    let mut v =
        serde_json::to_value(&refusal).unwrap_or_else(|_| json!({"error": refusal.as_str()}));
    v["message"] = json!("temporarily unavailable");
    v["reason"] = json!(why);
    Response::json(refusal.status(), v)
}

/// The price of a new customer's checkout: the active ladder's, and only while the tier's full
/// quota fits the capacity (counted again now: the last sale may have filled it).
#[allow(clippy::too_many_arguments)]
async fn new_price<H: HttpPost>(
    svc: &Service<H>,
    view: &tiers::PriceView,
    tier_id: &str,
    method: &str,
    months: i64,
    currency: &str,
    gated: bool,
    now: i64,
) -> Result<Priced, Response> {
    let ladder = view.active(now).ok_or_else(|| {
        let why = "nothing is for sale right now; try again later";
        Response::refused(CheckoutRefusal::NoPriceLadder, why)
    })?;
    let tier = ladder
        .tier(tier_id)
        .ok_or_else(|| Response::refused(CheckoutRefusal::BadTier, "unknown tier"))?;
    if !tier.takes(method) {
        let why = "this tier is not sold with that payment method";
        return Err(Response::refused(CheckoutRefusal::BadMethod, why));
    }
    let amount = tier.amount_cents(currency, months).ok_or_else(|| {
        if tier.price(currency).is_none() {
            let why = format!("this tier is not sold in {currency}");
            Response::refused(CheckoutRefusal::BadCurrency, why)
        } else {
            bad_months(&[12, 24], "this tier is sold for 12 or 24 months")
        }
    })?;
    if gated {
        let accounts = &svc.dbs.accounts;
        let (sold, _) = tiers::sold_in(accounts, now).await.map_err(db_err)?;
        let gate = tiers::sellable(svc, view, &ladder, &sold, now);
        if let TierState::Closed(why) = gate.state(&tier.id) {
            tiers::count_refusal(svc, &tier.id, now).await;
            return Err(tier_unavailable(why));
        }
    }
    Ok(Priced {
        amount,
        version: ladder.version,
        currency: currency.to_string(),
        renews: None,
        lock: json!({"version": ladder.version, "renews": null, "next": null, "ends_at": null}),
    })
}

/// The price lock a renewal names (`renews`: the earlier checkout's id and its issue key, which
/// only its app has), checked but not taken yet: the renewal keeps that checkout's tier, its
/// currency and its ladder version.
struct Lock {
    /// The earlier checkout.
    earlier: String,
    /// The currency it was charged in: the renewal's.
    currency: String,
    /// The ladder version whose price it locked; none for a checkout from before the signed
    /// ladders.
    version: Option<u64>,
}

async fn lock_of<H: HttpPost>(
    svc: &Service<H>,
    view: &tiers::PriceView,
    renews: &serde_json::Value,
    tier_id: &str,
    now: i64,
) -> Result<Lock, Response> {
    let earlier = renews
        .get("checkout_id")
        .and_then(|c| c.as_str())
        .ok_or_else(|| Response::error(400, "bad_request", "renews.checkout_id required"))?
        .to_string();
    let key = renews.get("issue_key").and_then(|k| k.as_str());
    let sql = format!(
        "select id, status, renewed_by, {} from checkouts where id = ? limit 1",
        money_seal::SALE_COLUMNS
    );
    // a database without the lock's columns is behind the code (503), not a checkout without a
    // lock to offer a different price for (REVIEW28 X-AR3-N6)
    let rows = svc
        .dbs
        .biz
        .query(&sql, args![earlier.clone()])
        .await
        .map_err(db_err)?;
    let row = rows
        .first()
        .ok_or_else(|| Response::error(404, "no_such_checkout", "unknown checkout"))?;
    if row.str("status") != "approved" {
        let why = "the earlier checkout was not paid";
        return Err(Response::error(409, "not_paid", why));
    }
    if !issue_key_ok(row.opt_str("issue_key_hash").as_deref(), key) {
        let why = "not the earlier checkout's issue key";
        return Err(Response::error(403, "lock_key_wrong", why));
    }
    // its price list decides what this one costs: a row that this server did not write keeps no price
    money_seal::check(
        svc,
        "a checkout that is renewed",
        &Sale::of(&earlier, &row).msg(),
        row.opt_str("mac").as_deref(),
        UnixSecs::new(now),
    )
    .await?;
    if azlin_proto::prices::normalize_id(&row.str("tier")) != tier_id {
        let why = "a renewal keeps its tier; buy another tier as a new drive";
        return Err(Response::error(400, "lock_tier", why));
    }
    if let Some(by) = row.opt_str("renewed_by") {
        if renewal_paid(svc, &by).await? {
            let why = "this checkout's price lock was used by a renewal already";
            return Err(Response::error(409, "lock_used", why));
        }
    }
    let currency = row
        .opt_str("currency")
        .or_else(|| view.active(now).map(|l| l.currency))
        .unwrap_or_else(|| cash::CURRENCY.to_string());
    let version = row
        .opt_i64("ladder_version")
        .and_then(|v| u64::try_from(v).ok());
    Ok(Lock {
        earlier,
        currency,
        version,
    })
}

/// The price of a renewal under `lock`: that version's price in its currency (or today's when
/// lower) until a signed price change moves it. A renewal adds months to a drive that exists, so
/// the capacity gate does not apply. Each lock renews once; a renewal that was never paid gives
/// it back.
async fn renewal_price<H: HttpPost>(
    svc: &Service<H>,
    view: &tiers::PriceView,
    lock: &Lock,
    tier_id: &str,
    method: &str,
    months: i64,
    now: i64,
) -> Result<Priced, Response> {
    let currency = lock.currency.clone();
    let earlier = lock.earlier.clone();
    let locked = lock
        .version
        .and_then(|v| view.book.locked(v, tier_id, &currency, now));
    let bad_months = || bad_months(&[12, 24], "this tier is sold for 12 or 24 months");
    let (amount, paid_version, lock) = match &locked {
        Some(l) => (
            l.amount_cents(months).ok_or_else(bad_months)?,
            l.version,
            json!({"version": l.version, "renews": earlier, "next": l.next, "ends_at": l.ends_at}),
        ),
        // no lock (a checkout from before the signed ladders) or its price ended: today's price
        // in the locked currency while the active ladder still sells the tier in it
        None => {
            let ladder = view.active(now).ok_or_else(|| {
                Response::error(
                    503,
                    "no_price_ladder",
                    "nothing is for sale right now; try again later",
                )
            })?;
            let t = ladder.tier(tier_id).ok_or_else(|| {
                let why = "this tier is no longer sold; choose another";
                Response::error(409, "tier_ended", why)
            })?;
            if t.price(&currency).is_none() {
                let why =
                    format!("this tier is no longer sold in {currency}; buy it at today's price");
                return Err(Response::error(409, "currency_ended", why));
            }
            let amount = t.amount_cents(&currency, months).ok_or_else(bad_months)?;
            let lock = json!({"version": ladder.version, "renews": earlier, "next": null, "ends_at": null});
            (amount, ladder.version, lock)
        }
    };
    let takes = view
        .book
        .version(paid_version)
        .and_then(|l| l.tier(tier_id))
        .is_none_or(|t| t.takes(method));
    if !takes {
        let why = "this tier is not sold with that payment method";
        return Err(Response::error(400, "bad_method", why));
    }
    // a Worker without this year's issuer key could not issue the paid months' tokens
    let cfg = svc.config();
    if !tiers::missing_issuer_keys(&cfg, std::iter::once(tier_id), now).is_empty() {
        let why = "this tier's period tokens cannot be issued yet; try again later";
        return Err(Response::error(503, "issuer_key_missing", why));
    }
    Ok(Priced {
        amount,
        version: paid_version,
        currency,
        renews: Some(earlier),
        lock,
    })
}

/// The currencies a new customer's checkout may charge, the payer's own first: the `currency`
/// the app asked for, else the declared country's own, where the active ladder prices the tier
/// in it; then the ladder's own (`base`).
fn payer_currencies<H: HttpPost>(
    svc: &Service<H>,
    view: &tiers::PriceView,
    body: &serde_json::Value,
    tier_id: &str,
    base: &str,
    now: i64,
) -> Vec<String> {
    let asked = body
        .get("currency")
        .and_then(|c| c.as_str())
        .map(|c| c.trim().to_ascii_uppercase())
        .filter(|c| c.len() == 3);
    let wanted = asked
        .or_else(|| {
            let country = crate::tax::declared_country(body)?;
            crate::providers::routes::local_currency(svc, country.as_str())
        })
        .filter(|c| view.sells_in(c));
    let ladder = view.active(now);
    let tier = ladder.as_ref().and_then(|l| l.tier(tier_id));
    crate::providers::routes::currencies_for(wanted.as_deref(), base, |c| {
        tier.is_some_and(|t| t.price(c).is_some())
    })
}

/// Whether the checkout that used a lock was paid (an unpaid one gave the lock back).
async fn renewal_paid<H: HttpPost>(svc: &Service<H>, id: &str) -> Result<bool, Response> {
    let rows = svc
        .dbs
        .biz
        .query("select status from checkouts where id = ?", args![id])
        .await
        .map_err(db_err)?;
    Ok(rows.first().is_some_and(|r| r.str("status") == "approved"))
}

/// Takes `earlier`'s price lock for the renewal `id`: one renewal per lock, and only while no
/// paid renewal holds it, so two renewals racing for one lock cannot both get its price.
async fn claim_lock<H: HttpPost>(
    svc: &Service<H>,
    earlier: &str,
    id: &str,
) -> Result<(), Response> {
    let sql = "update checkouts set renewed_by = ? where id = ? and (renewed_by is null or renewed_by not in (select id from checkouts where status = 'approved'))";
    // no `alter table` in a payment's way: a database without the column is behind the code
    // (503 and a page from the tick), REVIEW28 X-AR3-N6
    let taken = svc.dbs.biz.execute(sql, args![id, earlier]).await;
    match taken {
        Ok(1) => Ok(()),
        Ok(_) => {
            let why = "this checkout's price lock was used by a renewal already";
            Err(Response::error(409, "lock_used", why))
        }
        Err(e) => Err(db_err(e)),
    }
}

/// `POST /v1/checkout {"tier", "method", "months", "shown", "claim_kem", "vat_country"?, "renews"?}`: a new
/// customer buys from the active signed ladder while the tier fits the capacity; a renewal names
/// its earlier checkout (`renews`: `checkout_id`, `issue_key`) and keeps that checkout's price.
///
/// The order names the price that the buyer was shown (`shown`, [`ShownPrice`]). Is it not the one that this server works out from
/// its own checked lists, the answer is 409 `price_changed` with the price `now`, and no order is made.
///
/// A checkout named by an `x-azlin-idempotency` key keeps its answer: the same order sent again
/// under that key (its answer was lost) gets the first checkout back, another order under it is
/// refused ([`Kept::answer_to`]). The answer is kept once the checkout is whole (its provider
/// session open); a try cut off before that leaves a pending checkout nobody pays, and its
/// retry makes the one that is answered.
pub async fn create_checkout<H: HttpPost>(svc: &Service<H>, req: &Request, now: i64) -> ApiResult {
    // nothing the caller proved: the key itself names the order, the body's hash checks it
    let once = Once::if_named(req, IdempotentScope::Checkout, "checkout")?;
    let request = crate::idempotent::request_hash(&req.body);
    if let Some(once) = &once {
        if let Some(kept) = once.kept(svc, now).await? {
            return Ok(kept.answer_to(&request));
        }
    }
    let body = req.json();
    // the app's key for this checkout, checked now: the signup is sealed to it once it is paid
    let claim_key = ClaimKey::of_order(&body)?;
    let tier_id =
        azlin_proto::prices::normalize_id(body.get("tier").and_then(|t| t.as_str()).unwrap_or(""));
    let view = tiers::view(svc, now).await;
    let base = view
        .active(now)
        .map_or_else(|| cash::CURRENCY.to_string(), |l| l.currency);
    // a renewal keeps its earlier checkout's lock: its tier, its currency, its version
    let lock = match body.get("renews").filter(|r| !r.is_null()) {
        Some(r) => Some(lock_of(svc, &view, r, &tier_id, now).await?),
        None => None,
    };
    // period tokens only, for a drive the app has (one without a kept lock, or a change of its
    // tier): no pool drive. Its tier's capacity is asked only for a bigger tier, the one sale
    // that grows a drive.
    let tokens_only =
        lock.is_none() && body.get("grant").and_then(|g| g.as_str()) == Some("period_tokens");
    let gated = !tokens_only
        || body
            .get("upgrade")
            .and_then(|u| u.as_bool())
            .unwrap_or(false);
    let currencies = match &lock {
        Some(l) => vec![l.currency.clone()],
        None => payer_currencies(svc, &view, &body, &tier_id, &base, now),
    };
    // through a provider adapter: the provider's method, sold as the
    // ladder's (`sepa_debit` is `sepa`), in the currency its offer charges
    let choice = crate::providers::routes::choice(svc, &body, &currencies, &base)?;
    let cash_provider = body.get("provider").and_then(|p| p.as_str()) == Some(cash::METHOD);
    let method = match &choice {
        Some(c) => c.ladder_method.to_string(),
        None => body
            .get("method")
            .and_then(|m| m.as_str())
            .unwrap_or(if cash_provider { cash::METHOD } else { "sepa" })
            .to_string(),
    };
    if !azlin_proto::prices::METHODS.contains(&method.as_str()) {
        return Err(Response::refused(
            CheckoutRefusal::BadMethod,
            "unknown payment method",
        ));
    }
    let months = body.get("months").and_then(|m| m.as_i64()).unwrap_or(1);
    let recurring = choice.as_ref().is_some_and(|c| c.recurring);
    if recurring && months != 1 {
        return Err(bad_months(
            &[1],
            "a monthly plan is paid one month at a time",
        ));
    }
    if !azlin_proto::prices::PREPAY_MONTHS.contains(&months) {
        return Err(bad_months(
            &[1, 3, 6, 12, 24],
            "prepay 1, 3, 6, 12 or 24 months",
        ));
    }
    if !crate::providers::offer::months_allowed(&method, months) {
        let why = "bank transfer is for yearly plans";
        return Err(Response::refused(CheckoutRefusal::BadMethod, why));
    }
    // cash by post (CONTRACT cash v1): only where the server has its key and the operator's
    // postal address, before anything is recorded
    let cash = if method == cash::METHOD {
        let why = "this server takes no cash by post";
        let c = svc.config().cash;
        Some(c.ok_or_else(|| Response::error(400, "cash_unavailable", why))?)
    } else {
        None
    };
    let vat_country = body
        .get("vat_country")
        .and_then(|c| c.as_str())
        .map(|c| c.to_ascii_uppercase())
        .filter(|c| c.len() == 2);
    // a business's VAT ID: two letters and 2 to 12 letters or digits, kept as the books keep it;
    // a blank field is no ID, free text is refused (REVIEW28 T2-3: nothing the caller proved,
    // and the journal that books it cannot be corrected)
    let business_vat = match body.get("business_vat_id") {
        None | Some(serde_json::Value::Null) => None,
        Some(v) => {
            let text = v.as_str().unwrap_or("");
            if text.trim().is_empty() {
                None
            } else {
                let why = "a VAT ID is two letters and 2 to 12 letters or digits";
                let id = azlin_tax::booking::normalize_vat_id(text);
                Some(id.ok_or_else(|| Response::error(400, "bad_vat_id", why))?)
            }
        }
    };
    // a checkout without a provider (the dev page, cash by post) charges the ladder's own currency
    let currency = match (&choice, &lock) {
        (Some(c), _) => c.currency.clone(),
        (None, Some(l)) => l.currency.clone(),
        (None, None) => base.clone(),
    };
    let priced = match &lock {
        Some(l) => renewal_price(svc, &view, l, &tier_id, &method, months, now).await?,
        None => new_price(svc, &view, &tier_id, &method, months, &currency, gated, now).await?,
    };
    if cash.is_some() && priced.currency != cash::CURRENCY {
        let why = "cash by post is taken in EUR only";
        return Err(Response::error(400, "cash_unavailable", why));
    }
    // before anything of the order is written, taken or sent to a provider
    agreed(&body, &priced.now()?)?;
    let amount = priced.amount;
    // PRICES §18: the evidence and the VAT the order screen shows; a blocked country stops here
    let vat = crate::tax::provisional(
        &svc.dbs.biz,
        &svc.tax_trust(now).await?,
        req,
        &body,
        business_vat.as_deref(),
        &tier_id,
        months,
        amount,
        now,
    )
    .await?;
    let id = azlin_proto::random_id("ck_");
    // the payment side keeps the day only (D37: the provider knows the second)
    let day = azlin_proto::time::day_start(now);
    // a cash checkout waits for the post with its activation code, made before it is stored
    let code = match &cash {
        Some(c) => Some(
            c.code_for(&id, amount)
                .ok_or_else(|| Response::error(500, "internal", "no activation code"))?,
        ),
        None => None,
    };
    let status = if cash.is_some() {
        cash::AWAITING
    } else {
        "pending"
    };
    // a renewal takes its lock before it is stored: one renewal per lock
    if let Some(earlier) = &priced.renews {
        claim_lock(svc, earlier, &id).await?;
    }
    // the only id the provider ever sees: never the checkout id, which is the app's capability
    let provider_ref = choice.as_ref().map(|_| azlin_proto::random_id("pr_"));
    let order = Order {
        id: id.clone(),
        tier: tier_id.clone(),
        method: method.clone(),
        months,
        amount_cents: amount,
        currency: Some(priced.currency.clone()),
        renews: priced.renews.clone(),
        provider: choice.as_ref().map(|c| c.provider.clone()),
        recurring,
        tokens_only,
        ladder_version: i64::try_from(priced.version).ok(),
    };
    let master = svc.current_master().await?;
    let mac = money_seal::seal(&master, &order.msg());
    let insert = Stmt::new(
        "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, business_vat_id, claim_key, ladder_version, currency, renews, provider, provider_ref, provider_method, recurring, tokens_only, mac) values(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        args![id.clone(), tier_id.clone(), method.clone(), months, amount, vat_country.clone(), vat.entry.rate_permille, status, day, business_vat, claim_key.to_row(&master, &id), priced.version, priced.currency.clone(), priced.renews.clone(), choice.as_ref().map(|c| c.provider.clone()), provider_ref.clone(), choice.as_ref().map(|c| c.method.clone()), recurring, i64::from(tokens_only), mac],
    );
    // no `alter table` in a purchase's way: a database `schema apply` has not reached is behind
    // the code (503 and a page from the tick), REVIEW28 X-AR3-N6
    svc.dbs
        .biz
        .execute(&insert.sql, insert.args)
        .await
        .map_err(db_err)?;
    crate::tax::record_checkout(&svc.dbs.biz, &id, &vat, now).await?;
    let cfg = svc.config();
    let pay_url = format!("{}/v1/pay/{id}", cfg.base_url.trim_end_matches('/'));
    let mut out = json!({
        "checkout_id": id,
        "pay_url": pay_url,
        "tier": tier_id,
        "method": method,
        "months": months,
        "amount_cents": amount,
        "currency": priced.currency,
        "ladder_version": priced.version,
        "price_lock": priced.lock,
        "vat_country": vat_country,
        "vat": crate::tax::vat_view(&vat),
        "first_month_free": true,
        "withdrawal_consent_required": true,
        "mock": cfg.dev,
    });
    // cash by post: no provider page; the code, where to post it and until when
    if let (Some(c), Some(code)) = (&cash, code) {
        if let Some(o) = out.as_object_mut() {
            o.remove("pay_url");
        }
        out["status"] = json!(cash::AWAITING);
        out["activation_code"] = json!(code);
        out["mail_to"] = json!(c.mail_to);
        out["expires_at"] = json!(azlin_proto::time::rfc3339(
            day + cash::EXPIRES_SECS.to_i64()
        ));
    }
    // the provider's session: its surface for the app, the return pages, when it ends
    if let (Some(c), Some(r)) = (&choice, &provider_ref) {
        let what = crate::providers::routes::Priced {
            tier: &tier_id,
            months,
            amount_cents: amount,
            currency: &priced.currency,
        };
        let extra = crate::providers::routes::open_session(svc, &id, c, r, &what, now).await?;
        if let (Some(o), Some(e)) = (out.as_object_mut(), extra.as_object()) {
            for (k, v) in e {
                o.insert(k.clone(), v.clone());
            }
        }
    }
    let Some(once) = once else {
        return Ok(Response::json(201, out));
    };
    let kept = Kept::Request {
        request: request.clone(),
        status: 201,
        body: out.clone(),
    };
    match once
        .commit(svc, vec![], Guard::Always, vec![], &kept, now)
        .await
    {
        // the same order made at the same time came first: its checkout is the answer
        Ok(Committed::Repeat(first)) => Ok(first.answer_to(&request)),
        Ok(_) => Ok(Response::json(201, out)),
        // the checkout is whole: its answer goes out even when it could not be kept
        Err(e) => {
            log_err(&format!(
                "a checkout's answer was not kept: {}",
                crate::error_code(&e)
            ));
            Ok(Response::json(201, out))
        }
    }
}

/// The hosted payment page of the fake provider (a form posting to `/pay`), dev only: a real
/// server answers 404 (AZLINSEC17 F7). The checkout id is shown as text, never as markup.
pub fn pay_page(dev: bool, id: &str) -> Response {
    if !dev {
        let why = "payments go through the provider's page";
        return Response::error(404, "not_found", why);
    }
    let id: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    let html = format!(
        "<!doctype html><title>Azlin mock payment</title><h1>Mock payment for checkout {id}</h1>\
         <p>Phase 0: POST JSON to <code>/v1/checkout/{id}/pay</code> with one of: \
         {{\"card_number\": \"4242 4242 4242 4242\"}}, {{\"iban\": \"DE89 3704 0044 0532 0130 00\"}}, \
         {{\"bank_transfer\": true}}, {{\"voucher\": \"AZLIN-TEST-1M\"}}, {{\"prepaid\": true}}, {{\"app_store\": true}}.</p>"
    );
    Response::text(200, &html, "text/html; charset=utf-8")
}

/// The mock submission (§13.4 rules). In production the provider's hosted page replaces this and its
/// webhook calls `approve`.
pub async fn pay<H: HttpPost>(svc: &Service<H>, id: &str, req: &Request, now: i64) -> ApiResult {
    if !svc.config().dev {
        return Err(Response::error(
            404,
            "not_found",
            "payments go through the provider's page",
        ));
    }
    let r = svc
        .dbs
        .biz
        .query(
            "select status, method, months from checkouts where id = ?",
            args![id],
        )
        .await
        .map_err(db_err)?;
    let row = r
        .first()
        .ok_or_else(|| Response::error(404, "no_such_checkout", "unknown checkout"))?;
    if row.str("status") != "pending" {
        return Ok(Response::json(200, json!({"status": row.str("status")})));
    }
    let body = req.json();
    crate::tax::on_mock_payment(&svc.dbs.biz, id, &body, now).await;
    if body.get("withdrawal_consent").and_then(|c| c.as_bool()) == Some(false) {
        return Err(Response::error(
            400,
            "consent_required",
            "the service starts at once; consent to losing the withdrawal right is required",
        ));
    }
    let fail_next = {
        let mut st = svc.state.lock().unwrap_or_else(|p| p.into_inner());
        std::mem::replace(&mut st.fail_next_debit, false)
    };
    let decision: Result<Option<i64>, &str> =
        if let Some(card) = body.get("card_number").and_then(|c| c.as_str()) {
            let digits: String = card.chars().filter(|c| c.is_ascii_digit()).collect();
            // The number is checked and discarded, never stored or logged.
            if !luhn_ok(&digits) {
                Err("card number failed the Luhn check")
            } else if digits == "4000000000000002" {
                Err("declined")
            } else if digits == "4242424242424242" {
                Ok(None)
            } else {
                Err("declined")
            }
        } else if let Some(iban) = body.get("iban").and_then(|c| c.as_str()) {
            if !iban_ok(iban) {
                Err("invalid IBAN")
            } else if iban
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect::<String>()
                .eq_ignore_ascii_case("DE89370400440532013000")
            {
                Ok(None)
            } else {
                Ok(Some(2))
            }
        } else if body.get("bank_transfer").and_then(|b| b.as_bool()) == Some(true) {
            Ok(Some(5))
        } else if let Some(code) = body.get("voucher").and_then(|c| c.as_str()) {
            match redeem_code(svc, code, UnixSecs::new(now)).await? {
                Some(_) => Ok(None),
                None => Err("voucher not valid"),
            }
        } else if body.get("prepaid").and_then(|b| b.as_bool()) == Some(true)
            || body.get("app_store").and_then(|b| b.as_bool()) == Some(true)
        {
            Ok(None)
        } else {
            Err("no payment details")
        };
    let decision = if fail_next {
        Err("the debit failed (test switch)")
    } else {
        decision
    };
    match decision {
        Ok(None) => {
            approve(svc, id, now).await?;
            Ok(Response::json(200, json!({"status": "approved"})))
        }
        Ok(Some(delay)) => {
            svc.state
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .pending_approvals
                .insert(id.to_string(), now + delay);
            Ok(Response::json(
                202,
                json!({"status": "pending", "approves_in_secs": delay}),
            ))
        }
        Err(reason) => {
            // the status and the event that says why are one fact, one transaction (REVIEW28
            // X-AR1-13): a declined checkout without its event, or an event for a checkout that
            // stayed pending, are two answers to one question
            let day = azlin_proto::time::day_start(now);
            svc.dbs
                .biz
                .transaction(&[
                    Stmt::new(
                        "update checkouts set status = 'declined' where id = ?",
                        args![id],
                    ),
                    azlin_proto::private::stmts::payment_without_money(day, id, "declined", reason),
                ])
                .await
                .map_err(db_err)?;
            Ok(Response::json(
                200,
                json!({"status": "declined", "reason": reason}),
            ))
        }
    }
}

/// Approval: takes a drive of the pool (provisioned ahead of any purchase, D37), seals its signup
/// to the checkout's claim key and records the payment event; the first debit comes after the free
/// month (§13.4). Nothing on the drive side is written here, and the payment side keeps the day
/// only. Idempotent: a second approval of a checkout changes nothing (the handoff's key admits
/// one).
/// A new issue key for a paid checkout's period tokens (AZLINSEC17 F24): `(key, its hash)`. Made
/// at approval, handed to the app only inside the sealed signup (`period_tokens.issue_key`), kept
/// as its hash on the checkout: the checkout id alone (which the provider knows) issues nothing.
pub fn new_issue_key() -> (String, String) {
    let key = azlin_proto::b64url(&azlin_proto::random_vec(32));
    let hash = issue_key_hash(&key);
    (key, hash)
}

/// What a checkout keeps of its issue key.
pub(crate) fn issue_key_hash(key: &str) -> String {
    azlin_proto::hex(&azlin_proto::sha256(
        format!("azlin issue key v1:{key}").as_bytes(),
    ))
}

/// Whether `given` is the issue key whose hash a checkout keeps (constant time).
pub fn issue_key_ok(stored_hash: Option<&str>, given: Option<&str>) -> bool {
    let (Some(want), Some(key)) = (stored_hash, given) else {
        return false;
    };
    !key.is_empty() && azlin_proto::ct_eq(issue_key_hash(key).as_bytes(), want.as_bytes())
}

/// Whether `mandate` is stopped (§18.2: a repeated reversal, or `payments stop-mandate`): no drive
/// and no period token for any checkout of it. A stop that sits on a reversal a correction answers
/// ([`restore_reversal`]: a refund that failed, a dispute the merchant won) is no stop any more
/// ([`stopping_sql`], MONEY5-7).
///
/// Two places say it, and one is enough: the note in `accounts` ([`money_seal::mandate_note`]) and the events in
/// `biz`. So the stop stays when somebody deletes the events, and it holds when the note could not be written.
pub async fn mandate_stopped<H: HttpPost>(
    svc: &Service<H>,
    mandate: &str,
) -> Result<bool, Response> {
    let noted = money_seal::mandate_noted(&svc.dbs.accounts, mandate).await;
    if noted.map_err(db_err)? {
        return Ok(true);
    }
    let sql = format!(
        "select 1 as stopped from payment_events pe join checkouts c on c.id = pe.checkout_id where c.mandate_ref = ? and {} limit 1",
        stopping_sql("pe")
    );
    let rows = svc
        .dbs
        .biz
        .query(&sql, args![mandate])
        .await
        .map_err(db_err)?;
    Ok(!rows.is_empty())
}

pub async fn approve<H: HttpPost>(svc: &Service<H>, id: &str, now: i64) -> Result<(), Response> {
    approve_paid(svc, id, None, now).await
}

/// [`approve`], booking `paid_cents` as what arrived (cash by post: what the operator counted,
/// CONTRACT cash v1); none: the checkout's price. A cash checkout past its 60 days is not
/// activated (409 `cash_expired`, and marked expired).
pub async fn approve_paid<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    paid_cents: Option<i64>,
    now: i64,
) -> Result<(), Response> {
    approve_with(svc, id, paid_cents, true, now).await
}

/// [`approve_paid`]; `book`: whether the approval is a sale. A recurring plan starts with its
/// free month (nothing was charged, so nothing is booked) and books each later month when the
/// provider says it was paid (`providers::routes`).
pub async fn approve_with<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    paid_cents: Option<i64>,
    book: bool,
    now: i64,
) -> Result<(), Response> {
    approve_noted(svc, id, paid_cents, book, now, None).await
}

/// Why an approval's transaction is refused: the checkout was approved (or ended) meanwhile.
const APPROVED_MEANWHILE: &str = "the checkout was approved or ended meanwhile";

/// Why a renewal's approval is refused: another renewal of the same price lock was approved first
/// (MONEY2-6).
const LOCK_TAKEN: &str = "the price lock was used by another renewal paid first";

/// A renewal takes its earlier checkout's price lock when it is approved - the first one PAID wins:
/// a renewal that was never paid gives the lock back, so a pending renewal that holds the name
/// (two renewals of one lock were made, the second took the name from the first) never blocks the
/// one that is paid, and only an APPROVED holder other than this renewal does. Two renewals paid at
/// once serialise on this statement: the second finds the first approved and changes nothing.
const TAKE_LOCK: &str = "update checkouts set renewed_by = ? where id = ? and (renewed_by is null or renewed_by = ? or renewed_by not in (select id from checkouts where status = 'approved'))";

/// [`approve_with`], with `note` (a provider event's, [`webhook_note`]) in the approval's own
/// transaction. The approval holds only while the checkout is still waiting for it (RF5: a
/// guarded status, not a read from before), so two approvals at once approve and book once.
pub(crate) async fn approve_noted<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    paid_cents: Option<i64>,
    book: bool,
    now: i64,
    note: Option<Stmt>,
) -> Result<(), Response> {
    let r = svc
        .dbs
        .biz
        .query("select * from checkouts where id = ?", args![id])
        .await
        .map_err(db_err)?;
    let row = r
        .first()
        .ok_or_else(|| Response::error(404, "no_such_checkout", "unknown checkout"))?;
    let status = row.str("status");
    if status == "reversed" && book {
        let amount = paid_cents.unwrap_or(row.i64("amount_cents"));
        let currency = row
            .opt_str("currency")
            .unwrap_or_else(|| crate::tax::BOOKS_CURRENCY.to_string());
        let sale = (amount, currency.as_str(), row.opt_str("vat_country"));
        return late_sale(svc, id, sale, now, note).await;
    }
    if status != "pending" && status != cash::AWAITING {
        return Ok(());
    }
    if status == cash::AWAITING && now >= row.i64("created_at") + cash::EXPIRES_SECS.to_i64() {
        svc.dbs
            .biz
            .execute(EXPIRE_CASH, args![id])
            .await
            .map_err(db_err)?;
        let why = "this cash checkout expired before the cash was activated";
        return Err(Response::error(409, "cash_expired", why));
    }
    // The order as it was made: one that somebody changed while its payment was on the way (more months, a bigger tier) is
    // not approved. The provider sends the payment again, the log names it, and the money can go back. (A top-up of credits
    // takes no months; its amounts are the credits' own.)
    let top_up = row.str("tier") == crate::credits_topup::TIER;
    if !top_up {
        let kept = row.opt_str("mac");
        money_seal::check(
            svc,
            "a paid checkout",
            &Order::of(&row).msg(),
            kept.as_deref(),
            UnixSecs::new(now),
        )
        .await?;
    }
    let day = azlin_proto::time::day_start(now);
    // a checkout under a stopped mandate gets nothing (AZLINSEC17 F32, §18.2): declined
    if let Some(mandate) = row.opt_str("mandate_ref") {
        if mandate_stopped(svc, &mandate).await? {
            let mut declined = Tx::new();
            declined.extend(note.clone()).extend([
                Stmt::new(
                    "update checkouts set status = 'declined' where id = ? and status = 'pending'",
                    args![id],
                ),
                azlin_proto::private::stmts::payment_without_money(
                    day,
                    id,
                    "declined",
                    "mandate stopped",
                ),
            ]);
            svc.dbs.biz.commit(&declined).await.map_err(tx_err)?;
            return Err(Response::error(
                409,
                "mandate_stopped",
                "this payment mandate was stopped",
            ));
        }
    }
    // the approval itself, guarded on the status (RF5): the checks run after it
    let approval = Stmt::new(
        "update checkouts set status = 'approved', approved_at = ? where id = ? and status in ('pending', 'awaiting_cash')",
        args![day, id],
    );
    let mut paid = Vec::new();
    if book {
        let amount = paid_cents.unwrap_or(row.i64("amount_cents"));
        let currency = row
            .opt_str("currency")
            .unwrap_or_else(|| crate::tax::BOOKS_CURRENCY.to_string());
        paid.push(Stmt::new(crate::schema_table("payment_fx"), vec![]));
        paid.push(Stmt::new("insert into payment_events(at, checkout_id, kind, amount_cents, vat_country) values(?,?,'paid',?,?)", args![day, id, amount, row.opt_str("vat_country")]));
        // a sale in another currency: its euros come with the money (providers::routes)
        paid.extend(fx_row(&currency, amount, None, day));
    }
    let claim_key = match row.opt_str("claim_key") {
        None if top_up => None,
        // every order names a key when it is made: without one, nobody could open the drive that it pays for. So
        // nothing is booked, the provider sends the payment again, and the log says why
        None => return Err(claim_key::unproven("the claim key, which is missing,")),
        // a key that is there and does not read is no order without one: the money is not booked
        // for a drive that cannot be handed out
        Some(kept) => {
            let masters = svc.verifying_masters(now).await?;
            let key = ClaimKey::of_row(&masters, id, &kept);
            Some(key.ok_or_else(|| claim_key::unproven("the claim key"))?)
        }
    };
    let Some(claim_key) = claim_key else {
        // a top-up of credits: it hands out no drive, so it names no key
        let mut tx = Tx::new();
        tx.extend(note.clone())
            .push(approval)
            .check(Check::Changed(1), APPROVED_MEANWHILE)
            .extend(paid);
        return match svc.dbs.biz.commit(&tx).await {
            Ok(_) | Err(TxError::Refused(_)) => Ok(()),
            Err(TxError::Failed(e)) => Err(db_err(e)),
        };
    };
    // A renewal (it used an earlier checkout's price lock) or a checkout of period tokens only
    // adds months to a drive its app has: the sealed signup carries only the period tokens' key,
    // no drive.
    let renewal = row.opt_str("renews");
    let tokens_only = row.opt_i64("tokens_only") == Some(1);
    let tier = row.str("tier");
    // the key the app's period tokens are issued against, sealed with the drive (AZLINSEC17 F24)
    let (issue_key, issue_hash) = new_issue_key();
    let months = row.i64("months");
    // a monthly plan's key stays with the app for the months each payment adds
    let recurring = row.opt_i64("recurring") == Some(1);
    let handoff_day = now.div_euclid(86_400);
    // what it may take from now on
    let sale = Sale {
        id: id.to_string(),
        tier: tier.clone(),
        months,
        issue_key_hash: Some(issue_hash.clone()),
        approved_at: Some(UnixSecs::new(day)),
        recurring,
        amount_cents: row.i64("amount_cents"),
        currency: row.opt_str("currency"),
        ladder_version: row.opt_i64("ladder_version"),
    };
    let mac = money_seal::seal(&svc.current_master().await?, &sale.msg());
    // Nothing is taken before the transaction below: the drive is picked (it writes nothing), and
    // the transaction's FIRST statement takes its slot (ARCH28 RF24). Every end of that
    // transaction - refused, cut, its answer lost - leaves the slot where it was or the drive
    // handed out by the handoff row it wrote: nothing is given back, and nothing is guessed
    // about an answer that was lost. A slot taken meanwhile refuses the whole, with nothing
    // written, and the next pick is another drive.
    for _ in 0..pool::PICKS_MAX {
        // The drive side: a drive of the pool, made before this checkout existed (D37). The app
        // learns about it only by opening the sealed signup with the key it made for this
        // checkout; the plaintext never rests anywhere. Its first credentials start at the
        // approval's 6-hour slot.
        let picked = if renewal.is_some() || tokens_only {
            None
        } else {
            Some(pool::pick(svc, &tier, now).await?)
        };
        let (mut signup, key) = match &picked {
            Some(p) => {
                let first = pool::first_credentials_at(now);
                let token = p.token.expose();
                drives::signup_response_tx(
                    svc,
                    &p.drive,
                    "Azlin Storage",
                    drives::OWNER_MEMBER,
                    token,
                    first,
                )
                .await?
            }
            None => (
                json!({"renewal_of": renewal, "grant": "period_tokens", "tier": tier}),
                Tx::new(),
            ),
        };
        signup["period_tokens"] = json!({"checkout_id": id, "months": months, "issue_key": issue_key, "recurring": recurring});
        // each computer that opens it claims a token family of its own (CASHBAN17)
        if let Some(p) = &picked {
            signup["claim"] = pool::claim_fields(p.token.expose());
        }
        let plain = zeroize::Zeroizing::new(
            serde_json::to_vec(&signup)
                .map_err(|e| Response::error(500, "internal", e.to_string()))?,
        );
        let sealed = claim_key.seal(id, &plain)?;
        let master = svc.current_master().await?;
        let sealed = claim_key::kept(&master, claim_key::SEALED, id, &sealed);
        let mut stmts = Tx::new();
        if let Some(p) = &picked {
            p.claim(&mut stmts);
        }
        stmts
            .extend(note.clone())
            .push(Stmt::new(
                "insert into signup_handoff(checkout_id, sealed, day) values(?,?,?)",
                args![id, sealed.clone(), handoff_day],
            ))
            .push(approval.clone())
            .check(Check::Changed(1), APPROVED_MEANWHILE);
        // a renewal takes its earlier checkout's price lock in the approval's own transaction
        // (MONEY2-6): the lower price is never used twice, and a refused approval writes nothing
        if let Some(earlier) = &renewal {
            stmts
                .push(Stmt::new(TAKE_LOCK, args![id, earlier.clone(), id]))
                .check(Check::Changed(1), LOCK_TAKEN);
        }
        stmts
            .extend(paid.clone())
            .push(Stmt::new(
                "update checkouts set claim_key = null, issue_key_hash = ?, mac = ? where id = ?",
                args![issue_hash.clone(), mac.clone(), id],
            ))
            // today's AzDrive's long-lived key (off in every deployed environment): with the
            // handoff or not at all
            .merge(key);
        // no `alter table` and no `drop table` in an approval's way: a database whose columns or
        // handoff table are of before is behind the code (503 and a page from the tick), REVIEW28
        // X-AR3-N6
        match svc.dbs.biz.commit(&stmts).await {
            Ok(_) => {
                // the sale this approval wrote reaches the journal now, so the receipt of the
                // very next poll names it (MONEY2-3) - unless its country can still move, or the
                // country of a sale before it: the posting stops before such a sale and the tick
                // posts it (MONEY3-3, MONEY5-2)
                if book {
                    // no word of the masters now: the tick books it
                    if let Ok(trust) = svc.tax_trust(now).await {
                        crate::tax::post_booked(
                            &svc.dbs.biz,
                            &trust,
                            &svc.providers,
                            azlin_proto::units::UnixSecs::new(now),
                        )
                        .await;
                    }
                }
                return Ok(());
            }
            // another approval or a voucher took the slot between the pick and this commit
            Err(TxError::Refused(why)) if why == pool::SLOT_TAKEN => continue,
            // another approval of this checkout came first (its status moved): nothing of this
            // try was written, its slot is where it was, and nothing about it is logged next to
            // the checkout
            Err(TxError::Refused(why)) if why == APPROVED_MEANWHILE => {
                // a chargeback came, or the operator ended it, between the read and this commit: the money is here
                // and is booked as money for an order that ended, not dropped
                if book && reversed(svc, id).await? {
                    let amount = paid_cents.unwrap_or(row.i64("amount_cents"));
                    let currency = row
                        .opt_str("currency")
                        .unwrap_or_else(|| crate::tax::BOOKS_CURRENCY.to_string());
                    let sale = (amount, currency.as_str(), row.opt_str("vat_country"));
                    return late_sale(svc, id, sale, now, note).await;
                }
                log_err("approve: a second approval of one checkout; the first one stands");
                return Ok(());
            }
            // another renewal of this lock was approved first: this payment is money for a
            // checkout that is closed now (late money, refunded), and nothing was written
            Err(TxError::Refused(why)) if why == LOCK_TAKEN => {
                return lock_taken(svc, id, azlin_proto::units::UnixSecs::new(now)).await;
            }
            // anything else a check refuses (the block's box key changed under a long-lived key):
            // nothing was written, the provider sends it again
            Err(e @ TxError::Refused(_)) => return Err(tx_err(e)),
            // its handoff row exists, or another delivery of the same event came first, its note
            // there: the same
            Err(TxError::Failed(e)) if e.kind() == Some(StmtKind::Unique) => {
                log_err("approve: a second approval of one checkout; the first one stands");
                return Ok(());
            }
            // ARCH27 K2-16: the answer was lost and the approval may have gone in, handing the
            // drive out: this try's handoff (its sealed bytes are its own) says whether it did.
            // Not found, it did not (yet) and the slot is where it was or the provider's retry
            // finds the checkout approved; a guess either way would be two customers on one drive
            Err(TxError::Failed(e)) if e.may_have_applied() => {
                let ours =
                    "select 1 as ours from signup_handoff where checkout_id = ? and sealed = ?";
                return match svc.dbs.biz.query(ours, args![id, sealed]).await {
                    Ok(rows) if !rows.is_empty() => Ok(()),
                    _ => Err(db_err(e)),
                };
            }
            Err(TxError::Failed(e)) => return Err(db_err(e)),
        }
    }
    // three picks in a row were taken before the commit: the provider sends the event again
    Err(Response::error(503, "try_again", "try the request again"))
}

/// Whether the checkout `id` is reversed now.
async fn reversed<H: HttpPost>(svc: &Service<H>, id: &str) -> Result<bool, Response> {
    let sql = "select 1 as reversed from checkouts where id = ? and status = 'reversed'";
    let rows = svc.dbs.biz.query(sql, args![id]).await.map_err(db_err)?;
    Ok(!rows.is_empty())
}

/// A renewal paid after another renewal of its price lock was approved (MONEY2-6): it is closed
/// as declined, with the reason on record, and its payment is booked as money for a closed checkout
/// (the refund the operator makes, [`azlin_proto::payment_events::Late::Payment`]) by the arm of the
/// webhook that sees the payment. The event's note is the caller's: written here, the booking of
/// that late money would meet it. Nothing is handed out.
async fn lock_taken<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    now: azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>,
) -> Result<(), Response> {
    let day = azlin_proto::time::day_start(now.get());
    let mut declined = Tx::new();
    declined.extend([
        Stmt::new(
            "update checkouts set status = 'declined' where id = ? and status in ('pending', 'awaiting_cash')",
            args![id],
        ),
        azlin_proto::private::stmts::payment_without_money(day, id, "declined", LOCK_TAKEN),
    ]);
    svc.dbs.biz.commit(&declined).await.map_err(tx_err)?;
    Err(Response::error(
        409,
        "lock_used",
        "this checkout's price lock was used by another renewal paid first",
    ))
}

/// A payment its provider confirms for a checkout whose reversal arrived first (a refund's or a
/// chargeback's webhook ahead of the payment's): the money came and went back, so the sale is
/// booked - its reversal takes it back in the books, which before kept the reversal of a sale they
/// never had - and nothing is handed out (the checkout stays reversed). `sale`: the amount, its
/// currency and the VAT country. Once: a checkout with a sale books no second one, so a second
/// delivery or a payment approved before its reversal books nothing.
async fn late_sale<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    sale: (i64, &str, Option<String>),
    now: i64,
    note: Option<Stmt>,
) -> Result<(), Response> {
    let (amount, currency, vat_country) = sale;
    let day = azlin_proto::time::day_start(now);
    let mut tx = Tx::new();
    tx.extend(note)
        .push(Stmt::new(crate::schema_table("payment_fx"), vec![]))
        .push(Stmt::new(
            "insert into payment_events(at, checkout_id, kind, amount_cents, vat_country) \
             select ?, ?, 'paid', ?, ? where exists (select 1 from checkouts where id = ? and status = 'reversed') \
             and not exists (select 1 from payment_events where checkout_id = ? and kind = 'paid')",
            args![day, id, amount, vat_country, id, id],
        ))
        .check(Check::Changed(1), "the checkout's sale is booked already")
        // a sale in another currency: its euros come with the money (providers::routes)
        .extend(fx_row(currency, amount, None, day));
    match svc.dbs.biz.commit(&tx).await {
        Ok(_) => {
            // no checkout in the line (D37): the booked row names it for the operator
            log_err(
                "approve: a checkout was reversed before its payment arrived; the sale is booked, nothing handed out",
            );
            Ok(())
        }
        Err(TxError::Refused(_)) => Ok(()),
        Err(e) => Err(tx_err(e)),
    }
}

/// Makes `signup_handoff` the table of CLAIM CONTRACT v1. The table from before held the drive id
/// and the PLAINTEXT drive token next to the checkout id (a stored payer-drive link, and a leaked
/// Turso token stole the drive): it is dropped, not migrated, since none of its drives can be
/// handed over sealed. `true` when it dropped one. Run by `schema apply`, the native server's start
/// and lazily by the Worker.
pub async fn migrate_handoff<H: HttpPost>(db: &Client<H>) -> Result<bool, HranaError> {
    let cols = db
        .query("pragma table_info(signup_handoff)", vec![])
        .await?;
    let old = cols.iter().any(|c| c.str("name") == "token");
    let mut stmts = Vec::new();
    if old {
        stmts.push(Stmt::new("drop table signup_handoff", vec![]));
    }
    stmts.push(Stmt::new(crate::schema_table("signup_handoff"), vec![]));
    db.execute_many(&stmts).await?;
    Ok(old)
}

/// Purges the sealed signups older than [`HANDOFF_KEPT_DAYS`], and those of a cash checkout older
/// than [`CASH_HANDOFF_KEPT_DAYS`] (from `tick`; MONEY2-2: the 30 days of a card payer, whose app
/// polls within seconds, took a paid cash buyer's drive away).
pub async fn purge_handoffs<H: HttpPost>(svc: &Service<H>, now: i64) {
    let day = now.div_euclid(86_400);
    let sql = "delete from signup_handoff where day < ? or (day < ? and checkout_id not in (select id from checkouts where method = ?))";
    match svc
        .dbs
        .biz
        .execute(
            sql,
            args![
                day - CASH_HANDOFF_KEPT_DAYS.to_i64(),
                day - HANDOFF_KEPT_DAYS.to_i64(),
                cash::METHOD
            ],
        )
        .await
    {
        Ok(_) => {}
        // what only grows, swept: the table of before CLAIM CONTRACT v1 is `schema apply`'s to
        // drop (`migrate_handoff`), not the tick's
        Err(e) => log_err(&format!("signup_handoff purge: {e}")),
    }
}

/// `GET /v1/checkout/{id}`: the contract's `CheckoutAnswer` - pending | awaiting_cash |
/// approved (+ `sealed_signup`, the signup response sealed to the checkout's claim key, CLAIM
/// CONTRACT v1) | declined | reversed | rejected | expired. It reads and writes the checkout's
/// own rows only: the periodic work is the scheduler's ([`crate::SchedulerToken`]), so a poll
/// never waits for it. The dev provider's delayed approval of this checkout is its one
/// exception ([`crate::providers::fake::due_approval`]).
pub async fn get_checkout<H: HttpPost>(svc: &Service<H>, id: &str, now: i64) -> ApiResult {
    crate::providers::fake::due_approval(svc, id, azlin_proto::units::UnixSecs::new(now)).await?;
    let with_provider = "select status, tier, months, amount_cents, method, created_at, provider, provider_method, recurring, recurring_ended from checkouts where id = ?";
    // a database without the provider columns is behind the code: the poll of a provider's
    // checkout must not answer from the columns it has (REVIEW28 X-AR3-N6)
    let r = svc
        .dbs
        .biz
        .query(with_provider, args![id])
        .await
        .map_err(db_err)?;
    let row = r
        .first()
        .ok_or_else(|| Response::refused(CheckoutRefusal::NoSuchCheckout, "unknown checkout"))?;
    let checkout_id = CheckoutId::parse(id)
        .map_err(|_| Response::refused(CheckoutRefusal::NoSuchCheckout, "unknown checkout"))?;
    let mut status = row.str("status");
    let amount = row.i64("amount_cents");
    // cash by post (CONTRACT cash v1): waiting until the 60 days are over, then expired
    let is_cash = row.str("method") == cash::METHOD;
    let expires = row.i64("created_at") + cash::EXPIRES_SECS.to_i64();
    if is_cash && status == cash::AWAITING && now >= expires {
        svc.dbs
            .biz
            .execute(EXPIRE_CASH, args![id])
            .await
            .map_err(db_err)?;
        status = cash::EXPIRED.to_string();
    }
    let mut out = CheckoutAnswer {
        checkout_id,
        status: CheckoutStatusWire::Unknown,
        tier: row.str("tier"),
        months: u32::try_from(row.i64("months")).unwrap_or(0),
        amount_cents: u64::try_from(amount).unwrap_or(0),
        expires_at: is_cash.then(|| Rfc3339::from_unix(expires)),
        provider: None,
        settles: None,
        months_paid: None,
        recurring: None,
        receipt: None,
    };
    // a provider checkout: how fast it settles, the months paid so far, a recurring plan
    let mut decline = None;
    if let Some(provider) = row.opt_str("provider") {
        let days = row.opt_str("provider_method").as_deref() == Some("sepa_debit");
        let paid = if status == "approved" {
            row.i64("months")
        } else {
            0
        };
        out.provider = Some(provider);
        out.settles = Some(if days {
            Settles::Days
        } else {
            Settles::Instant
        });
        out.months_paid = Some(u32::try_from(paid).unwrap_or(0));
        out.recurring = Some(row.i64("recurring") == 1 && row.opt_i64("recurring_ended").is_none());
        // why the last attempt failed, while the payer may still try again (or it closed the
        // checkout); a database without the columns has none to say
        if status == "pending" || status == "declined" {
            let sql =
                "select decline_reason, decline_code, decline_text from checkouts where id = ?";
            if let Ok(found) = svc.dbs.biz.query(sql, args![id]).await {
                if let Some(d) = found
                    .first()
                    .filter(|d| d.opt_str("decline_reason").is_some())
                {
                    decline = Some(DeclineWire {
                        reason: d.opt_str("decline_reason"),
                        code: d.opt_str("decline_code"),
                        text: d.opt_str("decline_text"),
                    });
                }
            }
        }
    }
    out.status = match status.as_str() {
        "pending" => CheckoutStatusWire::Pending { decline },
        // still waiting: the code and the address again (an app that lost its PDF prints it anew)
        s if s == cash::AWAITING => {
            let code = svc.config().cash.and_then(|c| {
                let code = c.code_for(id, amount)?;
                Some((
                    code,
                    MailTo {
                        name: c.mail_to.name.clone(),
                        lines: c.mail_to.lines.clone(),
                    },
                ))
            });
            let (activation_code, mail_to) = match code {
                Some((code, mail_to)) => (Some(code), Some(mail_to)),
                None => (None, None),
            };
            CheckoutStatusWire::AwaitingCash {
                activation_code,
                mail_to,
            }
        }
        // the sealed text only; the row stays for the next poll (the app may crash before it
        // saves the drive) until purge_handoffs removes it
        "approved" => CheckoutStatusWire::Approved {
            sealed_signup: claim_key::sealed_text(svc, id, azlin_proto::units::UnixSecs::new(now))
                .await?,
        },
        "declined" => CheckoutStatusWire::Declined {
            decline,
            reason: None,
        },
        "reversed" => CheckoutStatusWire::Reversed { reason: None },
        s if s == cash::REJECTED => {
            let sql = "select reason from payment_events where checkout_id = ? and kind = 'cash_rejected' order by id desc limit 1";
            let found = svc.dbs.biz.query(sql, args![id]).await.map_err(db_err)?;
            CheckoutStatusWire::Rejected {
                reason: found.first().map(|r| r.str("reason")),
            }
        }
        "expired" => CheckoutStatusWire::Expired { reason: None },
        other => {
            log_err(&format!(
                "a checkout has the status {other:?}, which no app reads"
            ));
            CheckoutStatusWire::Unknown
        }
    };
    // PRICES §22: the receipt's fields once the sale is booked
    let receipt = crate::tax::receipt(&svc.dbs.biz, id)
        .await
        .map_err(db_err)?;
    if let Some(receipt) = receipt {
        match serde_json::from_value::<ReceiptWire>(receipt) {
            Ok(receipt) => out.receipt = Some(receipt),
            Err(e) => log_err(&format!("a receipt does not read as the contract's: {e}")),
        }
    }
    Ok(Response::answer(200, &out))
}

/// A cash checkout past its 60 days (CONTRACT cash v1).
const EXPIRE_CASH: &str =
    "update checkouts set status = 'expired' where id = ? and status = 'awaiting_cash'";

/// The provider's webhook: one event per body, `{"event": "paid"|"sepa_return"|"chargeback"|
/// "refund", "event_id", "created_at", "checkout_id", "amount_cents", "provider_ref",
/// "mandate_ref"}`, signed in [`SIGNATURE_HEADER`] with the HMAC-SHA256 of the raw body under the
/// webhook secret (`token-webhook-secret`). Unsigned or wrongly signed: 401 and nothing recorded.
/// Replays: an event id counts once (`webhook_events`, [`WEBHOOK_IDS_KEPT_DAYS`]), and an event
/// outside the window ([`webhook_fresh`]) is refused, so a replay after its id left is refused too.
pub async fn webhook<H: HttpPost>(svc: &Service<H>, req: &Request, now: i64) -> ApiResult {
    let secret = svc.config().webhook_secret;
    let signature = req.header(SIGNATURE_HEADER);
    // the dev provider is one adapter among the others (providers::fake)
    let secrets: Vec<azlin_proto::Secret<String>> = secret.iter().cloned().collect();
    if !crate::providers::fake::signature_ok(&secrets, &req.body, signature) {
        if secret.as_ref().is_none_or(|s| s.is_empty()) {
            crate::log_err("webhook: no webhook secret configured: every event is refused");
        }
        return Err(Response::error(
            401,
            "bad_signature",
            "the webhook signature does not verify",
        ));
    }
    let body = req.json();
    let event_id = body
        .get("event_id")
        .and_then(|c| c.as_str())
        .filter(|s| !s.is_empty() && s.len() <= 200)
        .ok_or_else(|| Response::error(400, "bad_request", "event_id"))?
        .to_string();
    let created_at = webhook_event_time(&body)
        .ok_or_else(|| Response::error(400, "bad_request", "created_at"))?;
    if !webhook_fresh(created_at, now) {
        return Err(Response::error(
            400,
            "stale_event",
            "the event is outside the replay window",
        ));
    }
    let event = body.get("event").and_then(|c| c.as_str()).unwrap_or("");
    if event != "paid" && !REVERSALS.contains(&event) {
        return Err(Response::error(400, "bad_event", "unknown event"));
    }
    // each event once: the provider's retries and a replay of a signed body change nothing
    if webhook_seen(&svc.dbs.biz, &event_id).await? {
        return Ok(Response::json(200, json!({"ok": true, "duplicate": true})));
    }
    let applied = record_event(svc, &body, now, webhook_note(&event_id, now)).await;
    if applied.is_ok() {
        webhook_applied(&svc.dbs.biz, &event_id, now).await;
    }
    applied
}

/// What a short payment's `declined` row carries in its `action` once the tick has paged it
/// ([`money_problems`]).
const SHORT_PAYMENT_PAGED: &str = "paged: a short payment";

/// A handed-out pool drive nobody claimed is looked at this many days after it left the pool
/// (the review of MONEY2-5; a pool drive is at most [`pool::POOL_MAX_AGE_DAYS`] old when taken).
pub const UNCLAIMED_AFTER_DAYS: Days = Days::new(20);

/// The tick's daily look is the one that runs in the first seconds of a UTC day (the cron ticks
/// every five minutes, so one run in 288).
const DAILY_LOOK_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(300);

/// A money state the tick pages: its words for the events, and the statement that notes the rows it
/// counted as paged. The statement is run only once the page is written ([`Service::record_noted`]):
/// noted before, a page that was not written (an invocation cut, a Turso 503 in the write) left its
/// rows marked and the payer, charged less than asked, never paged again (MONEY3-8).
#[derive(Debug, Clone)]
pub struct Page {
    /// The words of the tick's event.
    pub what: String,
    /// What notes the rows as paged, once the event is written; none for a state re-derived from
    /// the books at every look.
    pub noted: Option<Stmt>,
}

impl Page {
    /// A page that notes nothing: the state is read again at the next look.
    fn said(what: String) -> Page {
        Page { what, noted: None }
    }
}

/// The money states that raise no page of their own, for the tick's events (MONEY2-5): one problem
/// per class with its count. The watcher counts the token server's error events of the last hour,
/// so each is said once when it happens and not every tick. (A webhook event the replay window
/// refused is said by the webhook route itself, the moment it is refused: it has no state to
/// look at later.)
/// - payments that arrived for less than a checkout asks or in another currency
///   ([`crate::providers::routes::SHORT_PAYMENT`]): the `declined` rows not paged yet, noted by the
///   page's own statement ([`Page::noted`]) after its event is written;
/// - paid drives nobody picked up: pool drives handed out and still `pool` after
///   [`UNCLAIMED_AFTER_DAYS`] (a pool drive is retired after [`pool::POOL_MAX_AGE_DAYS`] unused, so
///   an older one left its slot), looked at once a day until a cash buyer's hand-over is purged
///   ([`CASH_HANDOFF_KEPT_DAYS`]). The count needs no link to the payer (D37);
/// - orders that were ended and whose money is not back, once a day ([`crate::ending::waiting`]).
///
/// A foreign sale that waits for its euros is [`crate::tax::tick`]'s. A database behind the code is
/// the schema check's to say.
pub async fn money_problems<H: HttpPost>(
    svc: &Service<H>,
    now: azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>,
) -> Vec<Page> {
    let mut found = Vec::new();
    let looks = [
        short_payments(&svc.dbs.biz).await,
        unclaimed_drives(&svc.dbs.accounts, now)
            .await
            .map(|n| n.map(Page::said)),
        ended_waiting(&svc.dbs.biz, now)
            .await
            .map(|n| n.map(Page::said)),
    ];
    for look in looks {
        match look {
            Ok(Some(page)) => found.push(page),
            Ok(None) => {}
            Err(e) if e.is_schema_gap() => {}
            Err(e) => found.push(Page::said(format!("money pages: {e}"))),
        }
    }
    found
}

/// How many short payments one page counts and notes (the rest are the next tick's).
const SHORT_PAYMENTS_PER_PAGE: i64 = 100;

/// The short payments not paged yet, read and NOT noted: the page carries the statement that notes
/// exactly the rows it counted ([`Page::noted`]), by id, so a payment recorded after the read is
/// not noted unseen.
async fn short_payments<H: HttpPost>(db: &Client<H>) -> Result<Option<Page>, HranaError> {
    let sql = "select id from payment_events where kind = 'declined' and (action is null or action = '') and reason like ? order by id limit ?";
    let like = format!("{}%", crate::providers::routes::SHORT_PAYMENT);
    let rows = db.query(sql, args![like, SHORT_PAYMENTS_PER_PAGE]).await?;
    let ids: Vec<i64> = rows.iter().map(|r| r.i64("id")).collect();
    if ids.is_empty() {
        return Ok(None);
    }
    let marks = vec!["?"; ids.len()].join(", ");
    let mut noted = args![SHORT_PAYMENT_PAGED];
    noted.extend(ids.iter().map(|id| azlin_proto::hrana::Value::from(*id)));
    let n = ids.len();
    Ok(Some(Page {
        what: format!("{n} payment(s) arrived for less than a checkout asks, or in another currency: the payer was charged and the checkout stays pending - `azctl payments list --all --kind declined` names them, the provider's dashboard refunds them"),
        noted: Some(Stmt::new(
            format!("update payment_events set action = ? where id in ({marks}) and (action is null or action = '')"),
            noted,
        )),
    }))
}

async fn ended_waiting<H: HttpPost>(
    db: &Client<H>,
    now: azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>,
) -> Result<Option<String>, HranaError> {
    if now.get().rem_euclid(86_400) >= DAILY_LOOK_SECS.to_i64() {
        return Ok(None);
    }
    crate::ending::waiting(db).await
}

async fn unclaimed_drives<H: HttpPost>(
    db: &Client<H>,
    now: azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>,
) -> Result<Option<String>, HranaError> {
    let now = now.get();
    if now.rem_euclid(86_400) >= DAILY_LOOK_SECS.to_i64() {
        return Ok(None);
    }
    let left = pool::POOL_MAX_AGE_DAYS.secs().to_i64();
    let newest = now - (left + UNCLAIMED_AFTER_DAYS.secs().to_i64());
    let oldest = now - (left + CASH_HANDOFF_KEPT_DAYS.secs().to_i64());
    let sql = "select count(*) as n from drives where status = 'pool' and deleted_at is null and created_at < ? and created_at >= ?";
    let rows = db.query(sql, args![newest, oldest]).await?;
    let Some(row) = rows.first() else {
        return Err(HranaError::Protocol(
            "the count of unclaimed drives answered no row".into(),
        ));
    };
    let n = row.i64("n");
    Ok((n > 0).then(|| {
        format!("{n} paid drive(s) were handed out more than {} days ago and nobody claimed them: the payer's app never fetched the drive (a hand-over is kept {} days, a cash buyer's {}); a refund or a voucher is all that can be done", UNCLAIMED_AFTER_DAYS.get(), HANDOFF_KEPT_DAYS.get(), CASH_HANDOFF_KEPT_DAYS.get())
    }))
}

/// Whether webhook event `id` was applied in the last [`WEBHOOK_IDS_KEPT_DAYS`]: its retry, or
/// a replay of its signed body, changes nothing then.
pub(crate) async fn webhook_seen<H: HttpPost>(db: &Client<H>, id: &str) -> Result<bool, Response> {
    let r = db
        .execute_many(&[
            Stmt::new(crate::schema_table("webhook_events"), vec![]),
            Stmt::new(
                "select 1 as seen from webhook_events where event_id = ?",
                args![id],
            ),
        ])
        .await
        .map_err(db_err)?;
    Ok(r.get(1).is_some_and(|rows| !rows.is_empty()))
}

/// Notes webhook event `id` as seen, once its effects are written (K2-17). Noted before them,
/// an apply that failed (a Turso error, the Worker cut off half way) left the id behind, and
/// the provider's retries were taken as duplicates for [`WEBHOOK_IDS_KEPT_DAYS`]: a renewal,
/// refund or chargeback never booked. A note that fails costs a second apply of the retry,
/// which changes nothing: each effect checks its own record first.
pub(crate) async fn webhook_applied<H: HttpPost>(db: &Client<H>, id: &str, now: i64) {
    let day = now.div_euclid(86_400);
    let noted = db
        .execute_many(&[
            Stmt::new(crate::schema_table("webhook_events"), vec![]),
            Stmt::new(
                "insert or ignore into webhook_events(event_id, day) values(?, ?)",
                args![id, day],
            ),
            Stmt::new(
                "delete from webhook_events where day < ?",
                args![day - WEBHOOK_IDS_KEPT_DAYS.to_i64()],
            ),
        ])
        .await;
    if let Err(e) = noted {
        log_err(&format!("webhook: an applied event was not noted: {e}"));
    }
}

/// The note that provider event `id` was applied (ARCH27 K2-17, RF5's Once), for the
/// transaction of the effect it has: the effect and its note go in together or not at all, and a
/// second delivery of the same event at the same moment - its note refused by the first's, its
/// transaction with it - writes no second effect. A plain insert: a note there already refuses
/// the transaction. [`webhook_applied`] notes an event whose effect wrote nothing.
pub(crate) fn webhook_note(id: &str, now: i64) -> Stmt {
    Stmt::new(
        "insert into webhook_events(event_id, day) values(?, ?)",
        args![id, now.div_euclid(86_400)],
    )
}

/// What a verified, fresh, first-seen provider event does.
async fn record_event<H: HttpPost>(
    svc: &Service<H>,
    body: &serde_json::Value,
    now: i64,
    note: Stmt,
) -> ApiResult {
    let checkout = body
        .get("checkout_id")
        .and_then(|c| c.as_str())
        .ok_or_else(|| Response::error(400, "bad_request", "checkout_id"))?;
    let known = svc
        .dbs
        .biz
        .query(
            "select id, method from checkouts where id = ?",
            args![checkout],
        )
        .await
        .map_err(db_err)?;
    if known.is_empty() {
        return Err(Response::error(404, "no_such_checkout", "unknown checkout"));
    }
    // cash by post: the operator's event says what arrived (CONTRACT cash v1)
    let is_cash = known
        .first()
        .is_some_and(|r| r.str("method") == cash::METHOD);
    // on a real server this channel carries cash by post, which the operator's azctl signs; a
    // provider's payments arrive on its own webhook. Whoever held the secret could otherwise
    // approve any checkout (a free drive, a sale booked without money) or reverse one
    // (REVIEW28 T1-9). The development server's fake provider uses it for every method.
    if !is_cash && !svc.config().dev {
        return Err(Response::error(
            403,
            "not_cash",
            "this webhook carries cash checkouts only",
        ));
    }
    let event = body.get("event").and_then(|c| c.as_str()).unwrap_or("");
    // K5: what arrived (cash) or was taken back (a reversal) is the event's amount: one that is
    // missing, not a number or not positive is refused before anything is written, never booked
    // as 0 (a cash checkout approved for nothing, a refund of 0 that leaves it paid)
    let amount = body.get("amount_cents").and_then(|c| c.as_i64());
    let amount = match amount {
        Some(a) if a > 0 => a,
        _ if event == "paid" && !is_cash => 0,
        _ => {
            return Err(Response::error(
                400,
                "bad_request",
                "amount_cents: the event's amount in cents, above 0",
            ))
        }
    };
    let provider_ref = body
        .get("provider_ref")
        .and_then(|c| c.as_str())
        .map(String::from);
    let mandate_ref = body
        .get("mandate_ref")
        .and_then(|c| c.as_str())
        .map(String::from);
    // the provider's references, kept on the checkout (the payment side only, D37)
    svc.dbs.biz
        .execute(
            "update checkouts set mandate_ref = coalesce(mandate_ref, ?), provider_ref = coalesce(provider_ref, ?) where id = ?",
            args![mandate_ref, provider_ref.clone(), checkout],
        )
        .await
        .map_err(db_err)?;
    crate::tax::on_webhook(&svc.dbs.biz, checkout, body, now).await;
    if event == "paid" {
        let paid = is_cash.then_some(amount);
        approve_noted(svc, checkout, paid, true, now, Some(note)).await?;
        return Ok(Response::json(200, json!({"ok": true})));
    }
    // the dev provider is in euros
    let euros = Fx {
        currency: crate::tax::BOOKS_CURRENCY,
        eur_cents: None,
    };
    // the operator's refund of cash is held to what was paid (MONEY3-2); the dev provider's
    // events on other methods are the provider's word, as before
    let limit = if is_cash && event == "refund" {
        Limit::Paid
    } else {
        Limit::Provider
    };
    reverse_within(
        svc,
        checkout,
        event,
        amount,
        provider_ref,
        euros,
        azlin_proto::units::UnixSecs::new(now),
        Some(note),
        limit,
    )
    .await?;
    Ok(Response::json(200, json!({"ok": true})))
}

/// The currency of a payment event and the euros it became, where known.
#[derive(Debug, Clone, Copy)]
pub struct Fx<'a> {
    /// ISO 4217 (`EUR`, `PLN`).
    pub currency: &'a str,
    /// The euro cents the provider settled or took back; none when it did not say.
    pub eur_cents: Option<i64>,
}

/// The `payment_fx` row of the payment event inserted just before (`last_insert_rowid()`, so it
/// goes in the same batch right after it): none for a euro event, whose euros are its amount.
pub(crate) fn fx_row(currency: &str, charged: i64, eur: Option<i64>, day: i64) -> Option<Stmt> {
    if currency == crate::tax::BOOKS_CURRENCY {
        return None;
    }
    Some(Stmt::new(
        "insert into payment_fx(event_id, currency, charged_cents, eur_cents, settled_day) values(last_insert_rowid(), ?, ?, ?, ?)",
        args![currency, charged, eur, eur.map(|_| day)],
    ))
}

/// What may limit the amount of a reversal the token server books (MONEY3-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    /// A provider's own record of what it took back: the provider is the authority and the books
    /// follow it, whatever the amount.
    Provider,
    /// The operator's record of cash that went back by hand (`azctl payments cash refund`): the
    /// refunds of the checkout together may not pass what was paid for it, and that is checked in
    /// the transaction that books the refund, so two runs at once cannot both pass a read.
    Paid,
}

/// Records a reversal (`kind`: one of [`REVERSALS`]) of `checkout` and blocks its tokens. A
/// reversal costs at most one period: the first stays open for the operator, a repeat
/// on the same mandate (or the same checkout without one) stops the mandate.
/// `provider_ref` is the provider's id of what was reversed (a payment, a refund, a dispute);
/// `fx` the currency it is in and the euros the provider took back.
#[allow(clippy::too_many_arguments)]
pub async fn record_reversal<H: HttpPost>(
    svc: &Service<H>,
    checkout: &str,
    kind: &str,
    amount: i64,
    provider_ref: Option<String>,
    fx: Fx<'_>,
    now: i64,
    note: Option<Stmt>,
) -> Result<(), Response> {
    reverse_within(
        svc,
        checkout,
        kind,
        amount,
        provider_ref,
        fx,
        azlin_proto::units::UnixSecs::new(now),
        note,
        Limit::Provider,
    )
    .await
}

/// [`record_reversal`] under `limit`, on the Worker's clock.
#[allow(clippy::too_many_arguments)]
async fn reverse_within<H: HttpPost>(
    svc: &Service<H>,
    checkout: &str,
    kind: &str,
    amount: i64,
    provider_ref: Option<String>,
    fx: Fx<'_>,
    now: azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>,
    note: Option<Stmt>,
    limit: Limit,
) -> Result<(), Response> {
    // the reversals before this one on its mandate (or checkout): the second stops the mandate
    // (a reversal that was restored never stood: the second one is the first, not a repeat)
    let earlier_sql = format!(
        "select count(*) as n from payment_events pe join checkouts c on c.id = pe.checkout_id \
         where {} and coalesce(pe.action, '') != ? \
         and ((c.mandate_ref is not null and c.mandate_ref = (select mandate_ref from checkouts where id = ?)) or pe.checkout_id = ?)",
        standing_sql("pe")
    );
    let earlier_args = args![REFUNDED_ON_REQUEST, checkout, checkout];
    // a refund the operator asked for is the operator's own decision: handled, never a repeat;
    // a database that does not answer is an error, never "not asked" (ARCH27 K5-11)
    let asked = kind == "refund"
        && !svc
            .dbs
            .biz
            .query(
                "select 1 as asked from refund_requests where checkout_id = ? limit 1",
                args![checkout],
            )
            .await
            .map_err(db_err)?
            .is_empty();
    let day = azlin_proto::time::day_start(now.get());
    for _ in 0..azlin_proto::rowsig::CAS_TRIES {
        let earlier = svc
            .dbs
            .biz
            .query(&earlier_sql, earlier_args.clone())
            .await
            .map_err(db_err)?
            .first()
            .map(|r| r.i64("n"))
            .unwrap_or(0);
        let action = if asked {
            Some(REFUNDED_ON_REQUEST)
        } else {
            reversal_action(kind, earlier)
        };
        // the note before the event: a cut between the two leaves the mandate stopped, and the provider sends the
        // event again
        if action == Some(STOP_MANDATE) {
            stop_mandate_of(svc, checkout).await?;
        }
        let mut tx = Tx::new();
        tx.extend(note.clone())
            // the count it decided by still holds (ARCH27 K2-22): two reversals at once are
            // never both the first, so the second stops the mandate
            .check(
                Check::Exists(format!("select 1 where ({earlier_sql}) = ?"), {
                    let mut a = earlier_args.clone();
                    a.push(azlin_proto::hrana::Value::from(earlier));
                    a
                }),
                "another reversal was recorded meanwhile",
            );
        // MONEY3-2: what the operator says went back by hand is held to what was paid, here and
        // not in a read of azctl's from before: the refunds booked so far (a run that committed a
        // moment ago is among them) plus this one stay within what was paid
        if limit == Limit::Paid {
            tx.check(
                Check::Exists(
                    format!(
                        "select 1 from checkouts where id = ? and {} + ? <= {}",
                        standing_refunds_sql(false),
                        base_sql()
                    ),
                    args![checkout, amount],
                ),
                REFUND_OVER_PAID,
            );
        }
        tx.push(Stmt::new(crate::schema_table("payment_fx"), vec![]))
            .push(Stmt::new("insert into payment_events(at, checkout_id, kind, amount_cents, provider_ref, action) values(?,?,?,?,?,?)", args![day, checkout, kind, amount, provider_ref.clone(), action]))
            .extend(fx_row(fx.currency, amount, fx.eur_cents, day))
            // a refund of a part (goodwill) leaves the checkout paid until the refunds that stand
            // reach what it was paid for (this refund counted); every other reversal reverses it
            .push(Stmt::new(
                format!("update checkouts set status = 'reversed' where id = ? and (? != 'refund' or {} >= {})", standing_refunds_sql(false), base_sql()),
                args![checkout, kind],
            ));
        match svc.dbs.biz.commit(&tx).await {
            Ok(rows) => {
                // the last statement: whether the checkout is reversed by it
                if rows.last().is_some_and(|r| r.affected_rows == 1) {
                    money_seal::note_stopped(svc, checkout, true).await;
                }
                return Ok(());
            }
            Err(TxError::Refused(why)) if why == REFUND_OVER_PAID => {
                return Err(Response::error(
                    409,
                    "refund_over_paid",
                    "the refunds of this checkout would pass what was paid for it: `azctl payments list --all` shows what is booked",
                ));
            }
            Err(TxError::Refused(_)) => continue,
            Err(e) => return Err(tx_err(e)),
        }
    }
    Err(Response::error(503, "try_again", "try the request again"))
}

/// Notes that the mandate of `checkout` is stopped. An order that was paid without one has nothing to stop.
async fn stop_mandate_of<H: HttpPost>(svc: &Service<H>, checkout: &str) -> Result<(), Response> {
    let sql = "select mandate_ref from checkouts where id = ?";
    let rows = svc
        .dbs
        .biz
        .query(sql, args![checkout])
        .await
        .map_err(db_err)?;
    let Some(mandate) = rows.first().and_then(|r| r.opt_str("mandate_ref")) else {
        return Ok(());
    };
    let note = money_seal::mandate_note(&mandate, true);
    let done = svc.dbs.accounts.execute(&note.sql, note.args).await;
    done.map(|_| ()).map_err(db_err)
}

/// After the reversal `event` was restored: its mandate runs again when the stop sat on this reversal and no other
/// stop stands. Asked a second time, it says the same, so a run that was cut is only started again.
///
/// # Errors
/// A database did not answer. The mandate stays stopped then.
pub async fn lift_stop<H: HttpPost>(
    biz: &Client<H>,
    accounts: &Client<H>,
    event: i64,
) -> Result<(), HranaError> {
    let sql = format!(
        "select c.mandate_ref from payment_events pe join checkouts c on c.id = pe.checkout_id \
         where pe.id = ? and pe.action = '{STOP_MANDATE}' and {} and c.mandate_ref is not null \
         and not exists (select 1 from payment_events o join checkouts d on d.id = o.checkout_id \
         where d.mandate_ref = c.mandate_ref and {})",
        answered_sql("pe"),
        stopping_sql("o")
    );
    let rows = biz.query(&sql, args![event]).await?;
    let Some(mandate) = rows.first().and_then(|r| r.opt_str("mandate_ref")) else {
        return Ok(());
    };
    let note = money_seal::mandate_note(&mandate, false);
    accounts.execute(&note.sql, note.args).await?;
    Ok(())
}

/// Why a cash refund's transaction is refused: the refunds of the checkout together would pass what
/// was paid for it (MONEY3-2).
const REFUND_OVER_PAID: &str = "the refunds would pass what was paid for the checkout";

/// Whether `s` can stand inside a SQL string literal as it is. The actions, the method and the
/// prefix spliced into the books' expressions below hold no quote; a change that gave one a quote
/// fails to compile.
const fn literal_safe(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\'' {
            return false;
        }
        i += 1;
    }
    true
}

const _: () = assert!(
    literal_safe(LATE_SECOND_PAYMENT)
        && literal_safe(RESTORE_PREFIX)
        && literal_safe(cash::METHOD)
        && literal_safe(STOP_MANDATE),
    "a word spliced into the books' expressions must hold no quote"
);

// The start of a correction's provider reference ([`restore_ref`]), the SQL of "a correction answers
// this reversal" ([`answered_sql`], the one reading every reader of the books shares: MONEY3-4, K24,
// MONEY5-7) and of "this reversal stands" ([`standing_sql`]) are `azlin_proto::payment_events`'s, where the
// watcher's `late-payment` count reads them too (X-AR3-M1): one derivation for the token server, azctl
// and the watcher.
use azlin_proto::payment_events::RESTORE_PREFIX;
pub use azlin_proto::payment_events::{answered_sql, standing_sql};

/// SQL, `pe` an alias of `payment_events`: `pe` carries the stop of its checkout's mandate
/// ([`STOP_MANDATE`]) and the reversal it sits on stands ([`answered_sql`]). A stop is a decision about
/// a reversal that stood - the second one on a mandate, which the webhook stops it by itself on, or
/// the one the operator stopped it on (`azctl payments stop-mandate`) - and a reversal a correction
/// answers did not stand, so its stop goes with it: the mandate runs again, its months are issued and
/// its payments approved. Read as the bare action, a restored stop kept the mandate stopped for good
/// with every month refused by a final word and no command to lift it (MONEY5-7). The one reading of
/// "this mandate is stopped": the token server's refusals ([`mandate_stopped`]) and azctl's view of
/// the mandate and its restore plan read this and no copy of it.
pub fn stopping_sql(pe: &str) -> String {
    format!(
        "{pe}.action = '{STOP_MANDATE}' and not {}",
        answered_sql(pe)
    )
}

/// SQL, `p` an alias of `payment_events`: `p` is a correction - the `paid` event [`restore_reversal`]
/// books for a reversal that did not stand, not a sale: the receipt of a checkout, and the money it
/// was paid, are not its. A sale has no provider reference at all (null), which is no correction: the
/// `coalesce` keeps the negation of this true for it (SQL's `not null` is null).
pub fn correction_sql(p: &str) -> String {
    format!(
        "({p}.kind = 'paid' and coalesce(substr({p}.provider_ref, 1, {}), '') = '{RESTORE_PREFIX}')",
        RESTORE_PREFIX.len()
    )
}

/// What the refunds of the checkout (`checkouts.id` of the statement it sits in) that stand come to,
/// in cents, as a scalar subquery: its `refund` events no correction answers. `except`: one more
/// argument, an event id left out as if it had its correction already ([`restore_approval`], the
/// plan of a restore, judges the books as they will be).
fn standing_refunds_sql(except: bool) -> String {
    let except = if except { " and r.id != ?" } else { "" };
    format!(
        "(select coalesce(sum(r.amount_cents), 0) from payment_events r where r.checkout_id = checkouts.id and r.kind = 'refund' and not {}{except})",
        answered_sql("r")
    )
}

/// How many cents of refunds were ever booked for the checkout (`checkouts.id` of the statement it
/// sits in), those that did not stand included.
const BOOKED_REFUNDS_SQL: &str = "(select coalesce(sum(r.amount_cents), 0) from payment_events r where r.checkout_id = checkouts.id and r.kind = 'refund')";

/// What the checkout (`checkouts.id` of the statement it sits in) was paid for, in cents, as one
/// expression: what its refunds that stand must reach before it is reversed, and what they may not
/// pass for cash (MONEY3-2, MONEY3-4: the one rule the transaction that books a refund, the plan of
/// azctl's cash refund and the restore's approval all read).
/// - cash by post: the cash booked (every `paid` event that is not a correction). The cash the
///   operator counted is what the customer got back, whatever the price said: an `--accept-short`
///   activation that took less than the price is reversed by a refund of all of it, and the
///   customer keeps no months for money returned;
/// - every other method: the checkout's price, and what a second payment of it
///   ([`LATE_SECOND_PAYMENT`]) adds: refunding the payment the payer made twice leaves the checkout,
///   and the months the payer paid once, as they were (MONEY-APPS-6).
fn base_sql() -> String {
    format!(
        "case when checkouts.method = '{}' then (select coalesce(sum(p.amount_cents), 0) from payment_events p where p.checkout_id = checkouts.id and p.kind = 'paid' and not {}) else checkouts.amount_cents + (select coalesce(sum(p.amount_cents), 0) from payment_events p where p.checkout_id = checkouts.id and p.kind = 'paid' and p.action = '{LATE_SECOND_PAYMENT}') end",
        cash::METHOD,
        correction_sql("p")
    )
}

/// What the books say of one checkout's money, for a refund and for the reversal it may cause.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RefundBooks {
    /// What it was paid for in all, the corrections not counted: for cash the cash booked, for any
    /// other method the price and its second payments. What its refunds must reach to reverse it.
    pub paid: i64,
    /// What stands of the refunds booked: those no correction answers.
    pub refunded: i64,
    /// How many cents of refunds were ever booked, those that did not stand included. It only
    /// grows, so the id of a refund derived from it (azctl) is never that of another refund.
    pub booked: i64,
}

impl RefundBooks {
    /// What may still be refunded: never below 0.
    pub fn left(&self) -> i64 {
        (self.paid - self.refunded).max(0)
    }

    /// Whether the refunds that stand, with `amount` more, reverse the checkout: the server's rule
    /// for the plan's sentence.
    pub fn reversed_by(&self, amount: i64) -> bool {
        self.refunded.saturating_add(amount) >= self.paid
    }
}

/// The books of `checkout` as [`RefundBooks`], read with the same expressions the server's
/// transaction judges by; none when there is no such checkout.
pub async fn refund_books<H: HttpPost>(
    db: &Client<H>,
    checkout: &str,
) -> Result<Option<RefundBooks>, HranaError> {
    let sql = format!(
        "select {} as paid, {} as refunded, {BOOKED_REFUNDS_SQL} as booked from checkouts where id = ?",
        base_sql(),
        standing_refunds_sql(false)
    );
    let rows = db.query(&sql, args![checkout]).await?;
    Ok(rows.first().map(|r| RefundBooks {
        paid: r.i64("paid"),
        refunded: r.i64("refunded"),
        booked: r.i64("booked"),
    }))
}

/// The provider reference a reversal is booked under, judged against the ones booked under its key
/// before (MONEY3-4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReversalRef {
    /// A reversal under this key stands: the event repeats it, and books nothing.
    Standing,
    /// The reference to book under: the key itself, or `<key>~<n>` when reversals under the key
    /// were restored before (they did not stand, and the books hold one reversal per checkout, kind
    /// and reference: a debit that fails again after its first failure was restored is a reversal of
    /// its own).
    Book(String),
}

/// What a reversal of `kind` under the provider's `key` is, for `checkout`: a repeat of one that
/// stands, or a new reversal and its reference ([`ReversalRef`]). The reversals under the key are
/// `key` itself and `key~<n>`, matched by prefix without a pattern (a key holds `_`).
pub(crate) async fn reversal_ref<H: HttpPost>(
    db: &Client<H>,
    checkout: &str,
    kind: &str,
    key: &str,
) -> Result<ReversalRef, HranaError> {
    let sql = format!(
        "select {} as restored from payment_events r where r.checkout_id = ? and r.kind = ? and (r.provider_ref = ? or substr(r.provider_ref, 1, length(?) + 1) = ? || '~')",
        answered_sql("r")
    );
    let rows = db.query(&sql, args![checkout, kind, key, key, key]).await?;
    if rows.iter().any(|r| r.i64("restored") == 0) {
        return Ok(ReversalRef::Standing);
    }
    Ok(ReversalRef::Book(match rows.len() {
        0 => key.to_string(),
        n => format!("{key}~{}", n + 1),
    }))
}

/// Why [`restore_reversal`]'s transaction is refused: the event is no reversal, or it was restored
/// before.
const NOT_RESTORABLE: &str = "the event is no reversal, or it was restored already";

/// The provider reference of the compensating `paid` event of reversal `event`: what ties the two.
pub fn restore_ref(event: i64) -> String {
    format!("{RESTORE_PREFIX}{event}")
}

/// Whose clock dates the correction [`restore_reversal`] books (its `at`, the day the journal books
/// the sale on: a correction dated into another VAT quarter is booked there).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dated {
    /// A Worker's own request (a provider's webhook): its clock, as every other `payment_events.at`.
    Worker(azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>),
    /// The control database's clock, read in the same transaction: the operator's path
    /// (`azctl payments restore`). `payment_events.at` is the Worker's stamp, never the operator's
    /// computer's: one a day behind or ahead restored a reversal on the last day of a quarter into
    /// the other one (MONEY3-6).
    Database,
}

/// What [`restore_reversal`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Restored {
    /// The compensating sale is booked. `approved`: the checkout is approved again; false: what
    /// still stands (a chargeback or a return no correction answers, refunds that reach what was
    /// paid) reverses it, or it never was approved ([`Approval`]), and it stays reversed.
    Booked { approved: bool },
    /// Nothing was written: the event is no reversal, or it was restored before (or the event's
    /// own note was written first by another delivery).
    Nothing,
}

/// What restoring a reversal does to its checkout, as [`restore_reversal`] decides it and as azctl's
/// plan says it (MONEY3-4, MONEY3-5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Approval {
    /// The checkout is approved again.
    Yes,
    /// The checkout is not reversed (its status): only the books' correction is written.
    NotReversed(String),
    /// The checkout never was approved: its payment arrived after its reversal, so no drive was
    /// handed out and no issue key made (`late_sale`). The correction is booked and the checkout
    /// stays reversed: approving it would answer `approved` with nothing to open, and `issue` would
    /// refuse every month. The payment is to be refunded.
    NeverApproved,
    /// The operator ended the order ([`crate::ending`]): its months are gone, so a refund that failed does not start it
    /// again. The correction is booked and the money is due again.
    Ended,
    /// It stays reversed: a chargeback or a SEPA return no correction answers still stands
    /// (`returns`, their events), or the refunds that stand still reach what was paid (`refunds`,
    /// their events; none while they do not).
    Stands {
        returns: Vec<i64>,
        refunds: Vec<i64>,
    },
}

/// What restoring reversal `event` would do to its checkout - the books as they will be once its
/// correction is in, by the expressions [`restore_reversal`]'s own statement reads - or none when
/// there is no such event. The plan of `azctl payments restore` says it before anything is written.
pub async fn restore_approval<H: HttpPost>(
    db: &Client<H>,
    event: i64,
) -> Result<Option<Approval>, HranaError> {
    let sql = "select c.id as checkout, c.status as status, c.approved_at is not null as approved, exists (select 1 from ended_orders w where w.checkout_id = c.id) as ended from payment_events e join checkouts c on c.id = e.checkout_id where e.id = ?";
    let rows = db.query(sql, args![event]).await?;
    let Some(row) = rows.first() else {
        return Ok(None);
    };
    let (checkout, status) = (row.str("checkout"), row.str("status"));
    if status != "reversed" {
        return Ok(Some(Approval::NotReversed(status)));
    }
    if row.i64("approved") == 0 {
        return Ok(Some(Approval::NeverApproved));
    }
    if row.i64("ended") == 1 {
        return Ok(Some(Approval::Ended));
    }
    // what stands without this reversal: chargebacks and returns, and the refunds that still reach
    let returns_sql = format!(
        "select r.id from payment_events r where r.checkout_id = ? and r.id != ? and r.kind in ('sepa_return', 'chargeback') and not {} order by r.id",
        answered_sql("r")
    );
    let returns: Vec<i64> = db
        .query(&returns_sql, args![checkout.clone(), event])
        .await?
        .iter()
        .map(|r| r.i64("id"))
        .collect();
    let reach_sql = format!(
        "select {} >= {} as reach from checkouts where id = ?",
        standing_refunds_sql(true),
        base_sql()
    );
    let reach = db.query(&reach_sql, args![event, checkout.clone()]).await?;
    let Some(reach) = reach.first() else {
        return Err(HranaError::Protocol(
            "the books of a checkout answered no row".into(),
        ));
    };
    let refunds: Vec<i64> = if reach.i64("reach") == 1 {
        let sql = format!(
            "select r.id from payment_events r where r.checkout_id = ? and r.id != ? and r.kind = 'refund' and not {} order by r.id",
            answered_sql("r")
        );
        db.query(&sql, args![checkout, event])
            .await?
            .iter()
            .map(|r| r.i64("id"))
            .collect()
    } else {
        Vec::new()
    };
    Ok(Some(if returns.is_empty() && refunds.is_empty() {
        Approval::Yes
    } else {
        Approval::Stands { returns, refunds }
    }))
}

/// Undoes reversal `event` (a SEPA return, a chargeback or a refund that did not stand: MONEY2-1's
/// wrong reversal of a paid card checkout, a refund that failed at the provider, a dispute the
/// merchant won) in ONE transaction, with `note` (a provider event's) where one caused it:
/// - the books' correction: a `paid` event of the same amount (and, for a payment in another
///   currency, its `payment_fx` row copied: the euros that went back) naming the reversal in its
///   provider reference ([`restore_ref`]) and its kind in its action ([`RESTORED_REFUND`],
///   [`RESTORED_RETURN`]). The journal is append-only: the reversal's entry stays and the tick books
///   the correction as a sale of the day it is made, which later reversals take back like any sale;
/// - the reversal itself is marked handled when it has no decision on it yet ([`RESTORED_MARK`]);
/// - the checkout is approved again (`reversed` -> `approved`, a compare-and-set) when it was
///   approved before, the operator did not end it ([`Approval::Ended`]) and nothing that stands reverses it any more: no chargeback or return without a
///   correction, and the refunds without one below what it was paid for - the rule
///   [`record_reversal`] applies the other way (MONEY3-4: a goodwill refund that stands does not keep
///   a wrongly reversed checkout reversed). A checkout that never was approved stays reversed
///   (MONEY3-5; [`Approval::NeverApproved`]). The stop a restored reversal carries goes with it (the
///   action stays on the row as the record of what it was; [`stopping_sql`] reads a stop only where no
///   correction answers the reversal, MONEY5-7): the mandate runs again unless another stop that
///   stands sits on it. A stop on another reversal stays.
///
/// Once per reversal: a second restore finds the correction and writes nothing. `dated` says whose
/// clock dates the correction - only its day is written, as `at` of the `paid` event, which the
/// journal books the sale on ([`Dated`]).
pub async fn restore_reversal<H: HttpPost>(
    db: &Client<H>,
    event: i64,
    dated: Dated,
    note: Option<Stmt>,
) -> Result<Restored, HranaError> {
    // the day of the correction: a Worker's own, bound; the database's, read in the transaction
    let now = azlin_proto::control::DB_NOW_SQL;
    let (day_sql, mut booked_args) = match dated {
        Dated::Worker(at) => (
            "?".to_string(),
            args![azlin_proto::time::day_start(at.get())],
        ),
        Dated::Database => (format!("({now} - {now} % 86400)"), Vec::new()),
    };
    booked_args.extend(args![RESTORED_REFUND, RESTORED_RETURN, event]);
    let booked = format!(
        "insert into payment_events(at, checkout_id, kind, amount_cents, vat_country, provider_ref, action) \
         select {day_sql}, r.checkout_id, 'paid', r.amount_cents, c.vat_country, '{RESTORE_PREFIX}' || r.id, case r.kind when 'refund' then ? else ? end \
         from payment_events r join checkouts c on c.id = r.checkout_id \
         where r.id = ? and r.kind in ('{}') \
         and not {}",
        REVERSALS.join("', '"),
        answered_sql("r")
    );
    // the correction of this reversal is in by now (the statement above), so the checkout's
    // standing returns and refunds are those of the books as they will be
    let approved = format!(
        "update checkouts set status = 'approved' where id = (select checkout_id from payment_events where id = ?) and status = 'reversed' and approved_at is not null \
         and not exists (select 1 from ended_orders w where w.checkout_id = checkouts.id) \
         and not exists (select 1 from payment_events r where r.checkout_id = checkouts.id and r.kind in ('sepa_return', 'chargeback') and not {}) \
         and {} < {}",
        answered_sql("r"),
        standing_refunds_sql(false),
        base_sql()
    );
    let mut tx = Tx::new();
    tx.extend(note)
        .push(Stmt::new(crate::schema_table("payment_fx"), vec![]))
        .push(Stmt::new(&booked, booked_args))
        .check(Check::Changed(1), NOT_RESTORABLE)
        // the euros that went back, for a payment in another currency (none for a euro one: the
        // select finds no row)
        .push(Stmt::new(
            "insert into payment_fx(event_id, currency, charged_cents, eur_cents, settled_day) \
             select last_insert_rowid(), f.currency, f.charged_cents, f.eur_cents, f.settled_day from payment_fx f where f.event_id = ?",
            args![event],
        ))
        .push(Stmt::new(
            "update payment_events set action = ? where id = ? and (action is null or action = '')",
            args![RESTORED_MARK, event],
        ))
        .push(Stmt::new(&approved, args![event]));
    match db.commit(&tx).await {
        Ok(rows) => {
            // the last statement: whether the checkout is approved again
            let back = rows.last().is_some_and(|r| r.affected_rows == 1);
            Ok(Restored::Booked { approved: back })
        }
        Err(TxError::Refused(_)) => Ok(Restored::Nothing),
        // another delivery of the event that caused this wrote its note first: its effect stands
        Err(TxError::Failed(e)) if e.kind() == Some(StmtKind::Unique) => Ok(Restored::Nothing),
        Err(TxError::Failed(e)) => Err(e),
    }
}

/// A voucher not redeemed yet: its code hash (`None` for the dev test codes), tier, months and
/// value.
pub type Voucher = (Option<String>, Option<String>, i64, i64);

/// Looks a voucher code up without redeeming it: `None` when it is unknown, redeemed or voided.
pub async fn find_code<H: HttpPost>(
    svc: &Service<H>,
    code: &str,
    now: UnixSecs<WorkerClock>,
) -> Result<Option<Voucher>, Response> {
    let now = now.get();
    let normalized = code.trim().to_ascii_uppercase();
    if svc.config().dev {
        if normalized == voucher::TEST_ONE_MONTH {
            return Ok(Some((None, None, 1, 0)));
        }
        if normalized == voucher::TEST_EUR10 {
            return Ok(Some((None, None, 0, 1000)));
        }
    }
    let Some(n) = voucher::normalize(code) else {
        return Ok(None);
    };
    let h = voucher::hash(&n);
    let r = svc
        .dbs
        .biz
        .query(
            "select tier, months, value_cents, redeemed, voided, mac from vouchers where code_hash = ?",
            args![h.clone()],
        )
        .await
        .map_err(db_err)?;
    let Some(row) = r.first() else {
        return Ok(None);
    };
    if row.bool("redeemed") || row.bool("voided") {
        return Ok(None);
    }
    let (tier, months, value) = (
        row.opt_str("tier"),
        row.opt_i64("months"),
        row.opt_i64("value_cents"),
    );
    let msg = money_seal::voucher_msg(&h, tier.as_deref(), months, value);
    money_seal::check(
        svc,
        "a voucher",
        &msg,
        row.opt_str("mac").as_deref(),
        UnixSecs::new(now),
    )
    .await?;
    // its row says that it is not spent; the second note may say that it was
    if !Spend::Voucher(&h).begin(svc).await? {
        log_err("a voucher that was spent reads as unspent in its row; it is refused");
        return Ok(None);
    }
    Ok(Some((
        Some(h),
        row.opt_str("tier"),
        row.opt_i64("months").unwrap_or(0),
        row.opt_i64("value_cents").unwrap_or(0),
    )))
}

/// Marks a voucher [`find_code`] found redeemed: `false` when another request was first. No
/// redemption time is recorded (D57).
pub async fn consume_code<H: HttpPost>(
    svc: &Service<H>,
    hash: Option<&str>,
) -> Result<bool, Response> {
    let Some(h) = hash else {
        return Ok(true);
    };
    let sql =
        "update vouchers set redeemed = 1 where code_hash = ? and redeemed = 0 and voided = 0";
    let n = svc.dbs.biz.execute(sql, args![h]).await.map_err(db_err)?;
    if n == 1 {
        Spend::Voucher(h).finish(svc).await;
    }
    Ok(n == 1)
}

/// Redeems a voucher code: `Some((tier, months, value_cents))` and marks it redeemed, or `None`.
pub async fn redeem_code<H: HttpPost>(
    svc: &Service<H>,
    code: &str,
    now: UnixSecs<WorkerClock>,
) -> Result<Option<(Option<String>, i64, i64)>, Response> {
    let now = now.get();
    let Some((hash, tier, months, value_cents)) = find_code(svc, code, UnixSecs::new(now)).await?
    else {
        return Ok(None);
    };
    if !consume_code(svc, hash.as_deref()).await? {
        return Ok(None);
    }
    Ok(Some((tier, months, value_cents)))
}

/// The currency of a voucher's value (`azctl voucher` names it `EUR 10.00`): what a month of the
/// drive's tier costs is read in it, never in the ladder's own currency (ARCH27 K8-12: euros
/// divided by a zloty price bought a quarter of their worth).
pub const VOUCHER_CURRENCY: &str = "EUR";

/// The days a voucher adds on a tier of `cents_month` (in [`VOUCHER_CURRENCY`]): its months, and
/// its value pro rata (AZLINSEC17 F29). 0: worth less than a day there - refused, and not
/// consumed. At most [`VOUCHER_DAYS_MAX`]: an absurd voucher (a typo in its value) never
/// overflows into a negative period.
pub fn voucher_days(months: i64, value_cents: i64, cents_month: i64) -> Days {
    let worth = if value_cents > 0 && cents_month > 0 {
        value_cents.saturating_mul(30) / cents_month
    } else {
        0
    };
    let days = months.max(0).saturating_mul(30).saturating_add(worth);
    Days::from_i64(days).unwrap_or(VOUCHER_DAYS_MAX)
}

/// The most days one voucher adds: a hundred years, so its seconds always fit a period.
pub const VOUCHER_DAYS_MAX: Days = Days::MAX;

fn voucher_invalid() -> Response {
    Response::error(400, "voucher_invalid", "this voucher is not valid")
}

fn voucher_too_small() -> Response {
    let why = "this voucher is worth less than a day of this tier; it was not redeemed";
    Response::error(400, "voucher_too_small", why)
}

/// A voucher's kept answer, asked again: the days it added and the period as it stands now. The
/// bucket is made writable again too: a first try whose bucket change failed heals with it.
async fn voucher_again<H: HttpPost>(
    svc: &Service<H>,
    d: &drives::Drive,
    kept: Kept,
    now: UnixSecs<WorkerClock>,
) -> ApiResult {
    let now = now.get();
    let Kept::Answer { status, mut body } = kept else {
        return Err(Response::error(
            500,
            "internal",
            "a voucher's kept answer holds a family",
        ));
    };
    // the period as the drive's MAC vouches for it (WO-1), not as the first try's load had it
    let until = drives::load_drive(svc, &d.id).await?.period_until;
    body["period_until"] = json!(until.map(azlin_proto::time::rfc3339));
    // the unpaid hold lifted, and only it: a pending lockdown or an operator's freeze holds on
    // (K1-1, K2-23)
    drives::change_bucket(svc, &d.bucket, UnixSecs::new(now), |_, holds| {
        holds.lift(azlin_proto::control::ReadOnlyWhy::Unpaid)
    })
    .await?;
    Ok(Response::json(status, body))
}

/// `POST /v1/vouchers/redeem {"code"}` (Bearer drive_token for an existing drive, or none for a new one).
/// The voucher is redeemed only once what it pays for is known to apply (AZLINSEC17 F13, F29): the
/// drive's token checked, its worth on the tier at least a day.
pub async fn redeem_voucher<H: HttpPost>(svc: &Service<H>, req: &Request, now: i64) -> ApiResult {
    let body = req.json();
    let code = body
        .get("code")
        .and_then(|c| c.as_str())
        .ok_or_else(|| Response::error(400, "bad_request", "code required"))?;
    let drive_id = body
        .get("drive_id")
        .and_then(|c| c.as_str())
        .map(String::from);
    match drive_id {
        Some(id) => {
            let (family, member) = drives::authenticate_read(svc, &id, req, now).await?;
            let d = drives::load_drive(svc, &id).await?;
            drives::not_pending(&d, &member)?;
            // a banned drive cannot use the days, so the voucher is not spent on it
            crate::ban::not_banned(&d)?;
            // a locked drive comes back only to its owner: the proof first, the voucher kept
            crate::archive::may_pay(svc, &d).await?;
            // the same voucher asked again (its answer was lost): its first answer, with the
            // period as it stands - the voucher is spent by then
            let once = Once::of(req, IdempotentScope::Voucher, &format!("family:{family}"))?;
            if let Some(kept) = once.kept(svc, now).await? {
                return voucher_again(svc, &d, kept, UnixSecs::new(now)).await;
            }
            let found = find_code(svc, code, UnixSecs::new(now)).await?;
            let (hash, _, months, value_cents) = found.ok_or_else(voucher_invalid)?;
            // whole months are 30 days each on any tier; only an amount is worth what the
            // drive's tier costs in the voucher's euros, as the signed ladders price it (a tier
            // no longer sold included); a tier without a euro price leaves the voucher unspent
            let cents = if value_cents > 0 {
                let view = tiers::view(svc, now).await;
                view.tier_anywhere(&d.tier)
                    .and_then(|t| tiers::cents_per_month(&t, VOUCHER_CURRENCY))
                    .ok_or_else(|| {
                        Response::error(
                            503,
                            "no_price_ladder",
                            "no price in euros for this drive's tier",
                        )
                    })?
            } else {
                0
            };
            let days = voucher_days(months, value_cents, cents);
            if days.get() == 0 {
                return Err(voucher_too_small());
            }
            // Spent, its days added and its answer kept in one transaction: a failure leaves the
            // voucher unspent, a voucher spent meanwhile adds nothing (the guard on its spend).
            // From a day's start (D37): a lapsed drive's new period says nothing finer than the
            // day. The drive's row is MAC'd (WO-1): its new period is made here from the row as it
            // was read and written with a compare-and-set on its version, in the same transaction
            // as the spend - a period token redeemed at the same time moved the version, and this
            // one reads the row again, so neither is overwritten.
            let spend: Vec<Stmt> = hash
                .iter()
                .map(|h| {
                    Stmt::new(
                        "update vouchers set redeemed = 1 where code_hash = ? and redeemed = 0 and voided = 0",
                        args![h.clone()],
                    )
                })
                .collect();
            let tomorrow = azlin_proto::time::day_start(now) + 86_400;
            let added = json!({"months_added": days.get() / 30, "days_added": days.get()});
            let kept = Kept::Answer {
                status: 200,
                body: added.clone(),
            };
            let mut paid_until = None;
            for _ in 0..azlin_proto::rowsig::CAS_TRIES {
                let Some(read) =
                    drives::entitlement::read(svc, &id, drives::entitlement::day(now)).await?
                else {
                    return Err(Response::error(404, "no_such_drive", "unknown drive"));
                };
                let master = svc.current_master().await?;
                let (after, step) = read.row.step(&master, |f| {
                    crate::archive::add_period(f, tomorrow, days.secs())
                });
                // the drive first, then the spend its guard follows
                let mut before = Tx::new();
                before.cas(step, drives::entitlement::MOVED);
                before.push(crate::ending::given(
                    &id,
                    after.period_until.unwrap_or_default(),
                ));
                before.extend(spend.iter().cloned());
                let guard = if spend.is_empty() {
                    Guard::Always
                } else {
                    Guard::Changed
                };
                match once
                    .commit_why(svc, before, guard, vec![], &kept, now)
                    .await?
                {
                    (Committed::Written(_), _) => {
                        if let Some(h) = &hash {
                            Spend::Voucher(h).finish(svc).await;
                        }
                        paid_until = after.period_until.map(|t| t.get());
                        break;
                    }
                    (Committed::Repeat(kept), _) => {
                        return voucher_again(svc, &d, kept, UnixSecs::new(now)).await
                    }
                    // the drive moved after the read: read again
                    (Committed::GuardFailed, Some(why)) if why == drives::entitlement::MOVED => {}
                    (Committed::GuardFailed, _) => return Err(voucher_invalid()),
                }
            }
            let until = paid_until.ok_or_else(|| {
                Response::error(503, "try_again", "the drive kept changing; try again")
            })?;
            if crate::archive::is_locked(&d.status) {
                // a locked drive stays locked until it is proven and paid through the day it
                // was locked; then it comes back
                let archive = crate::archive::restore_due(svc, &id, now).await?;
                let until = match &archive {
                    Some(_) => until,
                    None => drives::load_drive(svc, &id)
                        .await?
                        .period_until
                        .unwrap_or(until),
                };
                let mut answer = added;
                answer["period_until"] = json!(azlin_proto::time::rfc3339(until));
                answer["archive"] = serde_json::to_value(&archive).unwrap_or_default();
                return Ok(Response::json(200, answer));
            }
            // paid: the unpaid hold lifted, and only it - a recovery-key lockdown pending (D42) or
            // an operator's freeze holds on (K1-1, K2-23)
            drives::change_bucket(svc, &d.bucket, UnixSecs::new(now), |_, holds| {
                holds.lift(azlin_proto::control::ReadOnlyWhy::Unpaid)
            })
            .await?;
            let mut answer = added;
            answer["period_until"] = json!(azlin_proto::time::rfc3339(until));
            Ok(Response::json(200, answer))
        }
        None => {
            // the same voucher asked again (its answer was lost): the drive it made, by the
            // code's hash - who holds the code is the caller, and the voucher reads as spent now
            let caller = match voucher::normalize(code) {
                Some(n) => format!("voucher:{}", voucher::hash(&n)),
                None => format!("voucher:{}", code.trim().to_ascii_uppercase()),
            };
            let once = Once::of(req, IdempotentScope::Voucher, &caller)?;
            if let Some(kept) = once.kept(svc, now).await? {
                return drives::signup_again(svc, &once, kept, now).await;
            }
            let found = find_code(svc, code, UnixSecs::new(now)).await?;
            let (hash, tier, months, value_cents) = found.ok_or_else(voucher_invalid)?;
            let tier_id = tier
                .or_else(|| body.get("tier").and_then(|t| t.as_str()).map(String::from))
                .unwrap_or_else(|| "100GB".into());
            let view = tiers::view(svc, now).await;
            let ladder = view.active(now).ok_or_else(|| {
                Response::error(
                    503,
                    "no_price_ladder",
                    "nothing is for sale right now; try again later",
                )
            })?;
            let t = ladder
                .tier(&tier_id)
                .cloned()
                .ok_or_else(|| Response::error(400, "bad_tier", "unknown tier"))?;
            // an amount buys the tier's months at their price in the voucher's euros
            let cents = if value_cents > 0 {
                tiers::cents_per_month(&t, VOUCHER_CURRENCY).ok_or_else(|| {
                    Response::error(400, "bad_tier", "no price in euros for this tier")
                })?
            } else {
                0
            };
            let days = voucher_days(months, value_cents, cents);
            if days.get() == 0 {
                return Err(voucher_too_small());
            }
            // a voucher's new drive reserves its full quota like a sale (the voucher stays unused)
            let accounts = &svc.dbs.accounts;
            let (sold, _) = tiers::sold_in(accounts, now).await.map_err(db_err)?;
            let gate = tiers::sellable(svc, &view, &ladder, &sold, now);
            if let TierState::Closed(why) = gate.state(&t.id) {
                tiers::count_refusal(svc, &t.id, now).await;
                return Err(tier_unavailable(why));
            }
            // a drive of the pool, as for a paid checkout (D37): the voucher is anonymous, its
            // redemption must not date the drive either. The drive is PICKED here and taken by
            // the transaction below, whose first statement is its slot's claim (ARCH28 RF24):
            // every end of that transaction - refused, cut, its answer lost - leaves the voucher
            // unspent and the drive in the pool, or the voucher spent and the drive named by the
            // kept answer. Nothing is given back. A slot taken meanwhile refuses the whole, with
            // nothing written, and the next pick is another drive.
            for _ in 0..pool::PICKS_MAX {
                let picked = pool::pick(svc, &t.id, now).await?;
                let mut drive = picked.drive.clone();
                let token = picked.token.expose().clone();
                // the drive's period as the row says: a pool drive always has one
                let Some(period_from) = drive.period_until else {
                    log_err("voucher: a pool drive without a period; nothing is spent on it");
                    let why = "a record of the account database does not read";
                    return Err(Response::error(500, "internal", why));
                };
                let until = period_from.saturating_add(days.secs().to_i64());
                // the voucher spent, the drive's period and the answer kept in one transaction: a
                // failure spends nothing, a voucher spent meanwhile adds nothing; the answer
                // keeps only the drive and its family, rotated on a repeat
                let spend: Vec<Stmt> = hash
                    .iter()
                    .map(|h| {
                        Stmt::new(
                            "update vouchers set redeemed = 1 where code_hash = ? and redeemed = 0 and voided = 0",
                            args![h.clone()],
                        )
                    })
                    .collect();
                let guard = if spend.is_empty() {
                    Guard::Always
                } else {
                    Guard::Changed
                };
                // the drive's period (MAC'd, WO-1): made from the row the pick read and written with
                // a compare-and-set on its version, right after the slot's claim
                let master = svc.current_master().await?;
                let (_, period) = drive.row().step(&master, |f| {
                    f.period_until = Some(drives::entitlement::day(until))
                });
                let generation = token
                    .split('.')
                    .nth(1)
                    .and_then(|g| g.parse::<i64>().ok())
                    .unwrap_or(0);
                let kept = Kept::Family {
                    family: drives::family_in(&token).unwrap_or_default().to_string(),
                    generation,
                    status: 201,
                    body: json!({ "drive": drive.id }),
                };
                // the slot first, then the drive's period, then the spend its guard follows
                let mut before = Tx::new();
                picked.claim(&mut before);
                before.cas(period, drives::entitlement::MOVED);
                before.push(crate::ending::given(
                    &drive.id,
                    drives::entitlement::day(until),
                ));
                before.extend(spend);
                match once
                    .commit_why(svc, before, guard, Vec::new(), &kept, now)
                    .await?
                {
                    (Committed::Written(_), _) => {
                        if let Some(h) = &hash {
                            Spend::Voucher(h).finish(svc).await;
                        }
                    }
                    // the same request came first: its drive, whichever this try picked stays in
                    // the pool
                    (Committed::Repeat(found), _) => {
                        return drives::signup_again(svc, &once, found, now).await;
                    }
                    // another approval or voucher took the slot between the pick and the commit,
                    // or the drive's row moved after the pick: the next pick reads it again
                    (Committed::GuardFailed, Some(why))
                        if why == pool::SLOT_TAKEN || why == drives::entitlement::MOVED =>
                    {
                        continue
                    }
                    // the voucher was spent meanwhile
                    (Committed::GuardFailed, _) => return Err(voucher_invalid()),
                }
                drive.period_until = Some(until);
                let first = pool::first_credentials_at(now);
                let signup = drives::signup_response(
                    svc,
                    &drive,
                    "Azlin Storage",
                    drives::OWNER_MEMBER,
                    &token,
                    first,
                );
                let mut signup = signup.await?;
                signup["claim"] = pool::claim_fields(&token);
                return Ok(Response::json(201, signup));
            }
            // three picks in a row were taken before the commit: the app asks again
            Err(Response::error(503, "try_again", "try the request again"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{post, ready, service};
    use azlin_proto::claim;

    #[test]
    fn a_checkout_under_a_stopped_mandate_is_declined_and_gets_no_drive() {
        let (_, public) = claim::generate();
        let checkout: crate::tests::Row = vec![
            ("id", json!("ck_1")),
            ("status", json!("pending")),
            ("tier", json!("100GB")),
            ("amount_cents", json!(99)),
            ("mandate_ref", json!("MD1")),
            (
                "claim_key",
                json!(crate::claim_key_tests::row("ck_1", &public)),
            ),
        ];
        let stopped: crate::tests::Row = vec![("stopped", json!(1))];
        let (svc, seen) = crate::tests::scripted(vec![
            ("from checkouts where id", vec![checkout]),
            ("as stopped from payment_events", vec![stopped]),
        ]);
        let r = ready(approve(&svc, "ck_1", 1_791_255_600));
        let seen = seen.lock().unwrap().clone();
        assert!(r.is_err(), "{seen:#?}");
        let sealed = seen.iter().any(|s| s.contains("signup_handoff"));
        assert!(!sealed, "no drive is sealed for it: {seen:#?}");
        let declined = seen.iter().any(|s| s.contains("status = 'declined'"));
        assert!(declined, "{seen:#?}");
    }

    /// K5-11: the operator's own refund is told apart from a customer's reversal by a
    /// `refund_requests` lookup. When the lookup fails (a database error, an older schema) the
    /// event is not booked at all, and the provider delivers it again. Before the fix the failure
    /// read as "not asked": the refund was booked as a customer reversal, and after an earlier
    /// one the mandate was stopped.
    #[test]
    fn k5_11_a_refund_lookup_that_fails_books_no_customer_reversal() {
        let earlier: crate::tests::Row = vec![("n", json!(1))];
        let (svc, seen, _, applied) = crate::tests::scripted_failing(
            vec![("select count(*) as n from payment_events", vec![earlier])],
            vec!["from refund_requests"],
        );
        let fx = Fx {
            currency: "EUR",
            eur_cents: Some(500),
        };
        let r = ready(record_reversal(
            &svc,
            "ck_1",
            "refund",
            500,
            Some("re_1".into()),
            fx,
            1_791_255_600,
            None,
        ));
        let seen = seen.lock().unwrap().clone();
        assert!(
            seen.iter().any(|s| s.contains("from refund_requests")),
            "setup: the lookup was asked and failed (the fault fired): {seen:#?}"
        );
        assert!(r.is_err(), "K5-11: a failed refund lookup booked the event");
        let applied = applied.lock().unwrap().clone();
        assert!(
            !applied
                .iter()
                .any(|s| s.contains("insert into payment_events")),
            "K5-11: the operator's refund was booked as a customer reversal: {applied:#?}"
        );
        assert!(
            !applied.iter().any(|s| s.contains("status = 'reversed'")),
            "{applied:#?}"
        );
    }

    /// K2-16 (TESTREVIEW27), ARCH28 RF24: a checkout's approval whose commit answer was lost (the
    /// handoff was written, the answer never came back) keeps its pool drive out of the pool - its
    /// slot was taken by the same transaction - where before the fix every error gave it back and a
    /// drive sealed to this customer could be handed out again. A transaction the database refused
    /// takes nothing: no slot taken, none inserted, nothing to give back.
    #[test]
    fn an_approval_whose_commit_answer_was_lost_keeps_its_pool_drive_taken() {
        use crate::drives::pending_tests::rows;
        use crate::price_tests::{decided, priced_answers, prices_cfg, T0};
        use crate::tests::{service_on, Fail, Scripted};
        const FIRST: &str = "dt_f_first.0.the-first-token-of-the-pool-drive";
        let master = azlin_proto::master::MasterKey::new(0, [7; 32]);
        let (_, public) = claim::generate();
        let checkout: crate::tests::Row = vec![
            ("id", json!("ck_1")),
            ("status", json!("pending")),
            ("tier", json!("100GB")),
            ("months", json!(12)),
            ("amount_cents", json!(5999)),
            ("mandate_ref", serde_json::Value::Null),
            ("renews", serde_json::Value::Null),
            (
                "claim_key",
                json!(crate::claim_key_tests::row("ck_1", &public)),
            ),
        ];
        let sealed = crate::pool::seal_slot(&crate::pool::pool_key(&master), "p_1", "d_x", FIRST);
        let slot: crate::tests::Row = vec![
            ("slot", json!("p_1")),
            ("gen", json!(0)),
            ("sealed", json!(sealed)),
        ];
        let run = |how: Fail| {
            let mut a = priced_answers(&[(decided(1, 0), true)]);
            a.extend(rows("owner", false));
            a.push(("from checkouts where id", vec![checkout.clone()]));
            a.push(("from drive_pool where tier", vec![slot.clone()]));
            let db = Scripted::new(a).fail_with("insert into signup_handoff", 1, how);
            let probe = db.probe();
            let svc = service_on(db).with_prices(prices_cfg());
            (ready(approve(&svc, "ck_1", T0)), probe)
        };
        // what changed the pool: a write of it. The pick READS the pool (`select ... from
        // drive_pool`, which `applied` lists as it lists every statement that ran on its own) and
        // writes nothing - the slot is taken by the transaction (pool::pick) - so a statement that
        // only names the table is no take and no give-back
        let pool_writes = |applied: &[String]| -> Vec<String> {
            applied
                .iter()
                .filter(|s| s.contains("drive_pool"))
                .filter(|s| {
                    let verb = s.trim_start().to_ascii_lowercase();
                    ["insert", "update", "delete", "replace"]
                        .iter()
                        .any(|w| verb.starts_with(w))
                })
                .cloned()
                .collect()
        };
        let (r, lost) = run(Fail::LostAnswer);
        assert!(r.is_err(), "setup: the approval heard an error");
        let applied = lost.applied();
        assert!(
            applied.iter().any(|s| s.contains("into signup_handoff")),
            "setup: the commit landed (the fault fired): {applied:#?}"
        );
        assert!(
            applied
                .iter()
                .any(|s| s.starts_with("delete from drive_pool where slot")),
            "RF24: the slot was taken by the commit that landed: {applied:#?}"
        );
        assert!(
            !applied.iter().any(|s| s.contains("insert into drive_pool")),
            "K2-16: a drive whose commit may have landed went back to the pool: {applied:#?}"
        );
        // the control of the check below: it sees the take when the commit landed
        assert_eq!(
            pool_writes(&applied),
            vec!["delete from drive_pool where slot = ?".to_string()],
            "the write filter finds the one take"
        );
        let (r, refused) = run(Fail::Stmt);
        assert!(r.is_err(), "setup: refused");
        let applied = refused.applied();
        assert!(
            !applied.iter().any(|s| s.contains("into signup_handoff")),
            "setup: nothing of the transaction was written: {applied:#?}"
        );
        assert!(
            applied.iter().any(|s| s.starts_with("select slot, gen, sealed from drive_pool")),
            "setup: the pick read the pool (a read that names the table, and no write): {applied:#?}"
        );
        assert_eq!(
            pool_writes(&applied),
            Vec::<String>::new(),
            "RF24: a refused transaction takes no slot and gives none back: {applied:#?}"
        );
    }

    #[test]
    fn an_issue_key_counts_only_against_the_hash_its_checkout_keeps() {
        let (key, hash) = new_issue_key();
        let (other, _) = new_issue_key();
        assert!(key.len() >= 43, "256 bits: {key:?}");
        assert_ne!(key, other);
        assert!(!hash.contains(&key), "the hash is not the key");
        assert!(issue_key_ok(Some(&hash), Some(&key)));
        let theirs = issue_key_ok(Some(&hash), Some(&other));
        assert!(!theirs, "another checkout's key");
        assert!(!issue_key_ok(Some(&hash), None), "the checkout id alone");
        let unkeyed = issue_key_ok(None, Some(&key));
        assert!(!unkeyed, "a checkout approved without one");
        assert!(!issue_key_ok(Some(&hash), Some("")));
    }

    #[test]
    fn period_tokens_without_the_issue_key_from_the_sealed_signup_are_refused() {
        let svc = service(false);
        let body = json!({"checkout_id": "ck_1", "blinded": ["AAAA"]}).to_string();
        let r = ready(svc.handle(post("/v1/tokens/issue", &body), 1_791_255_600));
        let answer = String::from_utf8_lossy(&r.body);
        assert_eq!(r.status, 400, "{answer}");
        assert!(answer.contains("issue_key_required"), "{answer}");
    }

    #[test]
    fn a_value_voucher_adds_its_worth_in_days_on_every_tier() {
        for l in azlin_proto::prices::seeds() {
            for t in &l.tiers {
                let cents = tiers::cents_per_month(t, "EUR").expect("a price");
                let days = i64::from(voucher_days(0, 1000, cents).get());
                assert!(days > 0, "{} {}: EUR 10 adds nothing", l.name, t.id);
                let worth = days * cents;
                assert!(
                    worth <= 1000 * 30,
                    "{} {}: more than it is worth",
                    l.name,
                    t.id
                );
            }
        }
        assert_eq!(
            voucher_days(0, 1000, 1999).get(),
            15,
            "EUR 10 on 19.99 a month"
        );
        assert_eq!(
            voucher_days(0, 1000, 3499).get(),
            8,
            "EUR 10 on 34.99 a month"
        );
        assert_eq!(voucher_days(1, 0, 1999).get(), 30, "a month voucher");
        assert_eq!(voucher_days(0, 1, 3499).get(), 0, "worth less than a day");
    }

    #[test]
    fn a_voucher_for_a_drive_is_looked_at_only_with_that_drive_s_token() {
        let svc = service(false);
        let body = json!({"code": voucher::generate(), "drive_id": "d_x"}).to_string();
        let r = ready(svc.handle(post("/v1/vouchers/redeem", &body), 1_791_255_600));
        let why = String::from_utf8_lossy(&r.body);
        assert_eq!(r.status, 401, "no drive token, voucher untouched: {why}");
    }

    #[test]
    fn a_first_reversal_stays_open_and_a_repeat_on_the_mandate_stops_it() {
        assert_eq!(
            reversal_action("chargeback", 0),
            None,
            "open for the operator"
        );
        assert_eq!(reversal_action("sepa_return", 1), Some(STOP_MANDATE));
        assert_eq!(reversal_action("refund", 3), Some(STOP_MANDATE));
        assert_eq!(reversal_action("paid", 5), None, "not a reversal");
        assert!(REVERSALS.contains(&"chargeback"));
    }

    #[test]
    fn the_webhook_accepts_only_the_hmac_of_its_raw_body_under_the_secret() {
        let secret = "whsec_test";
        let body = br#"{"event":"chargeback","checkout_id":"ck_x","event_id":"EV1"}"#;
        let sig = webhook_signature(secret, body);
        assert_eq!(sig.len(), 64, "hex of 32 bytes: {sig:?}");
        assert_eq!(
            sig,
            azlin_proto::hex(&azlin_proto::hmac_sha256(secret.as_bytes(), body))
        );
        assert!(webhook_signature_ok(Some(secret), body, Some(&sig)));
        let prefixed = format!("sha256={sig}");
        assert!(webhook_signature_ok(Some(secret), body, Some(&prefixed)));
        let upper = sig.to_ascii_uppercase();
        assert!(webhook_signature_ok(Some(secret), body, Some(&upper)));
        assert!(!webhook_signature_ok(Some(secret), body, None), "no header");
        assert!(!webhook_signature_ok(Some(secret), body, Some("")));
        assert!(!webhook_signature_ok(Some(secret), body, Some("nothex")));
        let short = &sig[..62];
        assert!(!webhook_signature_ok(Some(secret), body, Some(short)));
        let other = webhook_signature("another secret", body);
        assert!(!webhook_signature_ok(Some(secret), body, Some(&other)));
        let mut flipped = body.to_vec();
        flipped[10] ^= 1;
        assert!(
            !webhook_signature_ok(Some(secret), &flipped, Some(&sig)),
            "the raw body is signed, byte for byte"
        );
        let spaced = br#"{"event": "chargeback", "checkout_id": "ck_x", "event_id": "EV1"}"#;
        assert!(
            !webhook_signature_ok(Some(secret), spaced, Some(&sig)),
            "the same JSON in other bytes is another body"
        );
        assert!(
            !webhook_signature_ok(None, body, Some(&sig)),
            "no secret configured: nothing is accepted"
        );
        let empty = webhook_signature("", body);
        assert!(!webhook_signature_ok(Some(""), body, Some(&empty)));
    }

    #[test]
    fn a_webhook_event_counts_only_with_its_signed_time_inside_the_window() {
        let now = 1_791_255_600; // 2026-10-06T03:00:00Z
        let at = |v: serde_json::Value| webhook_event_time(&json!({"created_at": v}));
        assert_eq!(at(json!(now - 60)), Some(now - 60));
        assert_eq!(at(json!("2026-10-06T03:00:00.000Z")), Some(now));
        assert_eq!(at(json!(true)), None);
        assert_eq!(webhook_event_time(&json!({"event": "paid"})), None);
        assert!(webhook_fresh(now, now));
        assert!(
            webhook_fresh(now - WEBHOOK_MAX_AGE_SECS.to_i64(), now),
            "a late retry"
        );
        assert!(
            !webhook_fresh(now - WEBHOOK_MAX_AGE_SECS.to_i64() - 1, now),
            "a replay"
        );
        assert!(webhook_fresh(now + WEBHOOK_MAX_SKEW_SECS.to_i64(), now));
        assert!(
            !webhook_fresh(now + WEBHOOK_MAX_SKEW_SECS.to_i64() + 1, now),
            "from the future"
        );
        const _: () = assert!(
            WEBHOOK_IDS_KEPT_DAYS.secs().to_i64() > WEBHOOK_MAX_AGE_SECS.to_i64(),
            "an id is kept for as long as its event can be replayed"
        );
    }

    #[test]
    fn luhn_and_iban() {
        assert!(luhn_ok("4242 4242 4242 4242"));
        assert!(luhn_ok("4000 0000 0000 0002"));
        assert!(!luhn_ok("4242 4242 4242 4241"));
        assert!(iban_ok("DE89 3704 0044 0532 0130 00"));
        assert!(iban_ok("GB82 WEST 1234 5698 7654 32"));
        assert!(!iban_ok("DE89 3704 0044 0532 0130 01"));
    }
}
