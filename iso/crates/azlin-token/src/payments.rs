//! The payment side (§13.4, §18.2, D19, D37): checkouts, the fake provider with its test rules, vouchers,
//! payment events. It knows checkout IDs, tiers, amounts and VAT countries, never a drive.
//!
//! Mock rules (phase 0): card `4242 4242 4242 4242` approves, `4000 0000 0000 0002` declines (Luhn-checked,
//! never stored); IBAN `DE89 3704 0044 0532 0130 00` approves at once, any other valid IBAN after 2 s;
//! bank transfer approves after 5 s; vouchers `AZLIN-TEST-1M` / `AZLIN-TEST-EUR10`; a "fail the next
//! debit" switch tests the read-only path.

use azlin_proto::hrana::{HttpPost, Stmt};
use azlin_proto::{args, voucher};
use serde_json::json;

use crate::{db_err, drives, tiers, ApiResult, Request, Response, Service};

/// The action a stopped mandate's events carry (§18.2: "a repeat: stop issuing tokens to that
/// mandate"); the token server refuses period tokens for every checkout of that mandate.
pub const STOP_MANDATE: &str = "stop issuing tokens for this mandate";

/// The action `payments accept` records: the loss of one period is accepted (§18.2).
pub const ACCEPTED: &str = "accepted: costs at most one period (§18.2)";

/// The reversals (`payment_events.kind`): a SEPA return, a chargeback, a refund.
pub const REVERSALS: [&str; 3] = ["sepa_return", "chargeback", "refund"];

/// The header the provider signs a webhook in: the hex HMAC-SHA256 of the raw body under the
/// webhook secret (`token-webhook-secret`, the Worker's `WEBHOOK_SECRET`), optionally `sha256=`.
pub const SIGNATURE_HEADER: &str = "x-provider-signature";

/// How old a webhook event may be (its signed `created_at`): the provider's retries stay inside;
/// a replay of an older event is refused even after its id has left `webhook_events`.
pub const WEBHOOK_MAX_AGE_SECS: i64 = 7 * 86_400;

/// How far a webhook event's time may lie ahead of this server's clock.
pub const WEBHOOK_MAX_SKEW_SECS: i64 = 300;

/// How many days an event id stays in `webhook_events`: longer than [`WEBHOOK_MAX_AGE_SECS`].
pub const WEBHOOK_IDS_KEPT_DAYS: i64 = 8;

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
    now - created_at <= WEBHOOK_MAX_AGE_SECS && created_at - now <= WEBHOOK_MAX_SKEW_SECS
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

pub async fn create_checkout<H: HttpPost>(svc: &Service<H>, req: &Request, now: i64) -> ApiResult {
    let body = req.json();
    let tier = tiers::find(body.get("tier").and_then(|t| t.as_str()).unwrap_or(""))
        .ok_or_else(|| Response::error(400, "bad_tier", "unknown tier"))?;
    let method = body
        .get("method")
        .and_then(|m| m.as_str())
        .unwrap_or("sepa")
        .to_string();
    if ![
        "sepa",
        "bank_transfer",
        "prepaid",
        "voucher",
        "app_store",
        "card",
    ]
    .contains(&method.as_str())
    {
        return Err(Response::error(400, "bad_method", "unknown payment method"));
    }
    let months = body.get("months").and_then(|m| m.as_i64()).unwrap_or(1);
    if ![1, 3, 6, 12, 24].contains(&months) {
        return Err(Response::error(
            400,
            "bad_months",
            "prepay 1, 3, 6, 12 or 24 months",
        ));
    }
    if method == "bank_transfer" && months < 12 {
        return Err(Response::error(
            400,
            "bad_method",
            "bank transfer is for yearly plans",
        ));
    }
    let vat_country = body
        .get("vat_country")
        .and_then(|c| c.as_str())
        .map(|c| c.to_ascii_uppercase())
        .filter(|c| c.len() == 2);
    let business_vat = body
        .get("business_vat_id")
        .and_then(|c| c.as_str())
        .map(String::from);
    let amount = tiers::price_cents(&tier, months);
    let id = azlin_proto::random_id("ck_");
    svc.db
        .execute(
            "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, business_vat_id) values(?,?,?,?,?,?,?,'pending',?,?)",
            args![id.clone(), tier.id, method.clone(), months, amount, vat_country.clone(), vat_rate(vat_country.as_deref()), now, business_vat],
        )
        .await
        .map_err(db_err)?;
    let cfg = svc.config();
    let pay_url = format!("{}/v1/pay/{id}", cfg.base_url.trim_end_matches('/'));
    Ok(Response::json(
        201,
        json!({
            "checkout_id": id,
            "pay_url": pay_url,
            "tier": tier.id,
            "method": method,
            "months": months,
            "amount_cents": amount,
            "currency": "EUR",
            "vat_country": vat_country,
            "first_month_free": true,
            "withdrawal_consent_required": true,
            "mock": cfg.dev,
        }),
    ))
}

fn vat_rate(country: Option<&str>) -> i64 {
    match country {
        Some("DE") => 190,
        Some("AT") => 200,
        Some("FR") => 200,
        Some("NL") => 210,
        Some("IT") => 220,
        Some("ES") => 210,
        Some("CH") | Some("GB") | Some("US") => 0,
        Some(_) => 200,
        None => 190,
    }
}

/// The hosted payment page of the fake provider (a form posting to `/pay`), dev only.
pub fn pay_page(id: &str) -> Response {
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
        .db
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
            match redeem_code(svc, code, now).await? {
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
            svc.db
                .execute(
                    "update checkouts set status = 'declined' where id = ?",
                    args![id],
                )
                .await
                .map_err(db_err)?;
            svc.db
                .execute("insert into payment_events(at, checkout_id, kind, amount_cents, reason) values(?,?,'declined',0,?)", args![now, id, reason])
                .await
                .map_err(db_err)?;
            Ok(Response::json(
                200,
                json!({"status": "declined", "reason": reason}),
            ))
        }
    }
}

/// Approval: creates the drive and records the payment event. The drive is created at approval; the
/// first debit comes after the free month (§13.4). Idempotent.
pub async fn approve<H: HttpPost>(svc: &Service<H>, id: &str, now: i64) -> Result<(), Response> {
    let r = svc
        .db
        .query("select * from checkouts where id = ?", args![id])
        .await
        .map_err(db_err)?;
    let row = r
        .first()
        .ok_or_else(|| Response::error(404, "no_such_checkout", "unknown checkout"))?;
    if row.str("status") != "pending" {
        return Ok(());
    }
    svc.db
        .execute_many(&[
            Stmt::new("update checkouts set status = 'approved', approved_at = ? where id = ?", args![now, id]),
            Stmt::new("insert into payment_events(at, checkout_id, kind, amount_cents, vat_country) values(?,?,'paid',?,?)", args![now, id, row.i64("amount_cents"), row.opt_str("vat_country")]),
        ])
        .await
        .map_err(db_err)?;
    // The drive side: created without any link to the checkout (D37); the app learns about it only
    // through the checkout poll it started, which is the one unavoidable link, and it is not stored.
    let (drive, token) = drives::create_drive(svc, &row.str("tier"), false, 0, None, now).await?;
    let st = svc.state.lock().unwrap_or_else(|p| p.into_inner());
    drop(st);
    stash_signup(svc, id, &drive.id, &token, now).await
}

/// The signup result is handed to the polling app once, through a short-lived in-memory handoff table
/// (never joined with checkouts afterwards; evicted after 14 days with the logs).
async fn stash_signup<H: HttpPost>(
    svc: &Service<H>,
    checkout: &str,
    drive: &str,
    token: &str,
    now: i64,
) -> Result<(), Response> {
    svc.db
        .execute("create table if not exists signup_handoff(checkout_id text primary key, drive text not null, token text not null, at integer not null)", vec![])
        .await
        .map_err(db_err)?;
    svc.db
        .execute(
            "insert or replace into signup_handoff(checkout_id, drive, token, at) values(?,?,?,?)",
            args![checkout, drive, token, now],
        )
        .await
        .map_err(db_err)?;
    Ok(())
}

/// `GET /v1/checkout/{id}`: pending | approved (+ the signup response once) | declined.
pub async fn get_checkout<H: HttpPost>(svc: &Service<H>, id: &str, now: i64) -> ApiResult {
    svc.tick(now).await;
    let r = svc
        .db
        .query(
            "select status, tier, months, amount_cents from checkouts where id = ?",
            args![id],
        )
        .await
        .map_err(db_err)?;
    let row = r
        .first()
        .ok_or_else(|| Response::error(404, "no_such_checkout", "unknown checkout"))?;
    let status = row.str("status");
    let mut out = json!({"checkout_id": id, "status": status, "tier": row.str("tier"), "months": row.i64("months"), "amount_cents": row.i64("amount_cents")});
    if status == "approved" {
        let h = svc
            .db
            .query(
                "select drive, token from signup_handoff where checkout_id = ?",
                args![id],
            )
            .await
            .unwrap_or_default();
        if let Some(hr) = h.first() {
            let drive = drives::load_drive(svc, &hr.str("drive")).await?;
            let signup = drives::signup_response(
                svc,
                &drive,
                "Azlin Storage",
                "owner",
                &hr.str("token"),
                now,
            )
            .await?;
            svc.db
                .execute(
                    "delete from signup_handoff where checkout_id = ?",
                    args![id],
                )
                .await
                .map_err(db_err)?;
            svc.db
                .execute(
                    "delete from signup_handoff where at < ?",
                    args![now - 14 * 86_400],
                )
                .await
                .map_err(db_err)?;
            out["signup"] = signup;
        }
    }
    Ok(Response::json(200, out))
}

/// The webhook event ids seen in the last [`WEBHOOK_IDS_KEPT_DAYS`] (the payment side only).
const WEBHOOK_EVENTS_TABLE: &str =
    "create table if not exists webhook_events(event_id text primary key, day integer not null)";

/// The provider's webhook: one event per body, `{"event": "paid"|"sepa_return"|"chargeback"|
/// "refund", "event_id", "created_at", "checkout_id", "amount_cents", "provider_ref",
/// "mandate_ref"}`, signed in [`SIGNATURE_HEADER`] with the HMAC-SHA256 of the raw body under the
/// webhook secret (`token-webhook-secret`). Unsigned or wrongly signed: 401 and nothing recorded.
/// Replays: an event id counts once (`webhook_events`, [`WEBHOOK_IDS_KEPT_DAYS`]), and an event
/// outside the window ([`webhook_fresh`]) is refused, so a replay after its id left is refused too.
pub async fn webhook<H: HttpPost>(svc: &Service<H>, req: &Request, now: i64) -> ApiResult {
    let secret = svc.config().webhook_secret;
    let signature = req.header(SIGNATURE_HEADER);
    if !webhook_signature_ok(secret.as_deref(), &req.body, signature) {
        if secret.as_deref().is_none_or(str::is_empty) {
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
    let day = now.div_euclid(86_400);
    let seen = svc
        .db
        .execute_many(&[
            Stmt::new(WEBHOOK_EVENTS_TABLE, vec![]),
            Stmt::new(
                "insert or ignore into webhook_events(event_id, day) values(?, ?)",
                args![event_id.clone(), day],
            ),
            Stmt::new(
                "delete from webhook_events where day < ?",
                args![day - WEBHOOK_IDS_KEPT_DAYS],
            ),
        ])
        .await
        .map_err(db_err)?;
    if seen.get(1).map(|r| r.affected_rows) == Some(0) {
        return Ok(Response::json(200, json!({"ok": true, "duplicate": true})));
    }
    let applied = record_event(svc, &body, now).await;
    if applied.is_err() {
        // not recorded: forget the id, so the provider's retry is taken
        let forget = "delete from webhook_events where event_id = ?";
        if let Err(e) = svc.db.execute(forget, args![event_id]).await {
            crate::log_err(&format!("webhook: forgetting a failed event: {e}"));
        }
    }
    applied
}

/// What a verified, fresh, first-seen provider event does.
async fn record_event<H: HttpPost>(
    svc: &Service<H>,
    body: &serde_json::Value,
    now: i64,
) -> ApiResult {
    let checkout = body
        .get("checkout_id")
        .and_then(|c| c.as_str())
        .ok_or_else(|| Response::error(400, "bad_request", "checkout_id"))?;
    let known = svc
        .db
        .query("select id from checkouts where id = ?", args![checkout])
        .await
        .map_err(db_err)?;
    if known.is_empty() {
        return Err(Response::error(404, "no_such_checkout", "unknown checkout"));
    }
    let event = body.get("event").and_then(|c| c.as_str()).unwrap_or("");
    let amount = body
        .get("amount_cents")
        .and_then(|c| c.as_i64())
        .unwrap_or(0);
    let provider_ref = body
        .get("provider_ref")
        .and_then(|c| c.as_str())
        .map(String::from);
    let mandate_ref = body
        .get("mandate_ref")
        .and_then(|c| c.as_str())
        .map(String::from);
    // the provider's references, kept on the checkout (the payment side only, D37)
    svc.db
        .execute(
            "update checkouts set mandate_ref = coalesce(mandate_ref, ?), provider_ref = coalesce(provider_ref, ?) where id = ?",
            args![mandate_ref, provider_ref.clone(), checkout],
        )
        .await
        .map_err(db_err)?;
    if event == "paid" {
        approve(svc, checkout, now).await?;
        return Ok(Response::json(200, json!({"ok": true})));
    }
    // A reversal costs at most one period (§18.2): the first stays open for the operator, a repeat
    // on the same mandate (or the same checkout without one) stops the mandate (X27).
    let earlier = svc
        .db
        .query(
            "select count(*) as n from payment_events pe join checkouts c on c.id = pe.checkout_id \
             where pe.kind in ('sepa_return', 'chargeback', 'refund') \
             and ((c.mandate_ref is not null and c.mandate_ref = (select mandate_ref from checkouts where id = ?)) or pe.checkout_id = ?)",
            args![checkout, checkout],
        )
        .await
        .map_err(db_err)?
        .first()
        .map(|r| r.i64("n"))
        .unwrap_or(0);
    let action = reversal_action(event, earlier);
    svc.db
        .execute_many(&[
            Stmt::new("insert into payment_events(at, checkout_id, kind, amount_cents, provider_ref, action) values(?,?,?,?,?,?)", args![now, checkout, event, amount, provider_ref, action]),
            Stmt::new("update checkouts set status = 'reversed' where id = ?", args![checkout]),
        ])
        .await
        .map_err(db_err)?;
    Ok(Response::json(200, json!({"ok": true})))
}

/// Redeems a voucher code: `Some((tier, months, value_cents))` and marks it redeemed, or `None`.
pub async fn redeem_code<H: HttpPost>(
    svc: &Service<H>,
    code: &str,
    _now: i64,
) -> Result<Option<(Option<String>, i64, i64)>, Response> {
    let normalized = code.trim().to_ascii_uppercase();
    if svc.config().dev {
        if normalized == voucher::TEST_ONE_MONTH {
            return Ok(Some((None, 1, 0)));
        }
        if normalized == voucher::TEST_EUR10 {
            return Ok(Some((None, 0, 1000)));
        }
    }
    let Some(n) = voucher::normalize(code) else {
        return Ok(None);
    };
    let h = voucher::hash(&n);
    let r = svc
        .db
        .query(
            "select tier, months, value_cents, redeemed, voided from vouchers where code_hash = ?",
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
    // No redemption time is recorded (D57).
    let n_upd = svc
        .db
        .execute(
            "update vouchers set redeemed = 1 where code_hash = ? and redeemed = 0",
            args![h],
        )
        .await
        .map_err(db_err)?;
    if n_upd == 0 {
        return Ok(None);
    }
    Ok(Some((
        row.opt_str("tier"),
        row.opt_i64("months").unwrap_or(0),
        row.opt_i64("value_cents").unwrap_or(0),
    )))
}

/// `POST /v1/vouchers/redeem {"code"}` (Bearer drive_token for an existing drive, or none for a new one).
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
    let Some((tier, months, value_cents)) = redeem_code(svc, code, now).await? else {
        return Err(Response::error(
            400,
            "voucher_invalid",
            "this voucher is not valid",
        ));
    };
    match drive_id {
        Some(id) => {
            drives::authenticate(svc, &id, req, now).await?;
            let d = drives::load_drive(svc, &id).await?;
            let tier = tiers::find(&d.tier)
                .ok_or_else(|| Response::error(500, "internal", "drive tier"))?;
            let add_months = months
                + if value_cents > 0 {
                    value_cents / tier.cents_month
                } else {
                    0
                };
            let base = d.period_until.unwrap_or(now).max(now);
            let until = base + add_months * 30 * 86_400;
            svc.db
                .execute(
                    "update drives set period_until = ?, status = 'active' where id = ?",
                    args![until, id],
                )
                .await
                .map_err(db_err)?;
            svc.db
                .execute(
                    "update buckets set read_only = 0 where name = ?",
                    args![d.bucket],
                )
                .await
                .map_err(db_err)?;
            Ok(Response::json(
                200,
                json!({"months_added": add_months, "period_until": azlin_proto::time::rfc3339(until)}),
            ))
        }
        None => {
            let tier_id = tier
                .or_else(|| body.get("tier").and_then(|t| t.as_str()).map(String::from))
                .unwrap_or_else(|| "100GB".into());
            let t = tiers::find(&tier_id)
                .ok_or_else(|| Response::error(400, "bad_tier", "unknown tier"))?;
            let add_months = months
                + if value_cents > 0 {
                    value_cents / t.cents_month
                } else {
                    0
                };
            let (drive, token) =
                drives::create_drive(svc, &tier_id, false, add_months, None, now).await?;
            Ok(Response::json(
                201,
                drives::signup_response(svc, &drive, "Azlin Storage", "owner", &token, now).await?,
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(webhook_fresh(now - WEBHOOK_MAX_AGE_SECS, now), "a late retry");
        assert!(!webhook_fresh(now - WEBHOOK_MAX_AGE_SECS - 1, now), "a replay");
        assert!(webhook_fresh(now + WEBHOOK_MAX_SKEW_SECS, now));
        assert!(!webhook_fresh(now + WEBHOOK_MAX_SKEW_SECS + 1, now), "from the future");
        assert!(
            WEBHOOK_IDS_KEPT_DAYS * 86_400 > WEBHOOK_MAX_AGE_SECS,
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
