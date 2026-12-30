//! `azctl test money`: the money flows of a purchase on the running local stack, as a payer and the
//! operator meet them, with the payment sandbox standing in for the providers. A card declined
//! twice (the poll and AzCtl say why) and then paid; a renewal at the price its checkout locked; a
//! refund the operator makes with `azctl payments refund`, once, booked by the provider's webhook,
//! a refund of a part that leaves its checkout paid, and the rest refunded at the provider, which
//! reverses it and stops its months; a provider that hangs, given up after its
//! own timeout; a sanctioned country refused before anything is ordered; and the books agreeing
//! with themselves: the journal's chain, the UStVA's figures and the VAT per country recomputed
//! from the journal's own entries. local/e2e.sh's check `money` then asks the watcher whether
//! the open reversals and its pages agree.

use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::dev_helpers::DevView;
use super::purchase::{
    azctl, azctl_doc, expect, issue_one, signup, tick, with_price, Purchase, Stack,
};
use super::Suite;

/// The money a payer's month or year is: what the suite buys.
const TIER: &str = "1TB";
/// The provider's own limit the token server gives a hanging provider (its default) and the
/// slack a slow machine adds.
const PROVIDER_TIMEOUT: Duration =
    Duration::from_secs(azlin_token::providers::DEFAULT_TIMEOUT_SECS.get());
const SLACK: Duration = Duration::from_secs(8);

/// The test cards of the sandbox's card page.
const INSUFFICIENT: &str = "4000000000009995";
const DECLINED: &str = "4000000000000002";
const PAYS: &str = "4242424242424242";

/// The card page of `p` with `card`: the page's answer (a 303 when paid, the page again when not).
async fn card(st: &Stack, p: &Purchase, card: &str) -> Result<(u16, String), String> {
    let url = p.answer["surface"]["url"]
        .as_str()
        .ok_or_else(|| format!("no page: {}", p.answer))?;
    st.submit(
        url,
        &[
            ("card_number", card),
            ("exp", "12 / 34"),
            ("cvc", "123"),
            ("country", "DE"),
        ],
    )
    .await
}

/// The payment events of `kind` on `checkout`, as `payments list --all` has them.
fn events_of(checkout: &str, kind: &str) -> Result<Vec<Value>, String> {
    let list = azctl(&["payments", "list", "--all", "--days", "3650"])?;
    // a list without its events said "none" (RF11: no answer is no observation)
    let events = list["events"]
        .as_array()
        .ok_or_else(|| format!("`payments list` has no events: {list}"))?;
    Ok(events
        .iter()
        .filter(|e| e["checkout_id"] == checkout && e["kind"] == kind)
        .cloned()
        .collect())
}

/// Waits until `events_of(checkout, kind)` has `n` events (the provider's webhook books them).
async fn until_events(
    st: &Stack,
    checkout: &str,
    kind: &str,
    n: usize,
) -> Result<Vec<Value>, String> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        tick(st).await?;
        let found = events_of(checkout, kind)?;
        if found.len() >= n {
            return Ok(found);
        }
        if Instant::now() > deadline {
            return Err(format!(
                "{checkout}: {} {kind} event(s), not {n}",
                found.len()
            ));
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

pub async fn run(view: &DevView) -> Suite {
    let mut s = Suite::new("money");
    let stack = match Stack::of(view) {
        Ok(st) => st,
        Err(e) => {
            s.run_text("an HTTP client", || async move { Err(e) }).await;
            return s;
        }
    };
    let st = &stack;

    // 0. TESTREVIEW27 (hrana.rs:1032): the control database itself refuses a transaction whose
    // check does not hold, and writes nothing of it - what every money guard of the token server
    // stands on (an approval held while the checkout still waits, a reversal's count, a kept
    // answer). Asked of the database the stack runs (sqld), not of a script or the stand-in's
    // own reading of the check.
    s.run_text(
        "the control database refuses a transaction whose check fails and writes nothing of it",
        || async {
            use azlin_proto::hrana::{Check, Stmt, Tx, TxError};
            let ctl = crate::ctl::dev::dev_ctl(&view.dev);
            let c = &ctl.client;
            let err = |e: &dyn std::fmt::Display| e.to_string();
            c.execute("drop table if exists moneytest_guard", vec![])
                .await
                .map_err(|e| err(&e))?;
            c.execute(
                "create table moneytest_guard (id integer primary key, v integer not null)",
                vec![],
            )
            .await
            .map_err(|e| err(&e))?;
            let count = || async {
                let rows = c
                    .query("select count(*) as n from moneytest_guard", vec![])
                    .await
                    .map_err(|e| err(&e))?;
                Ok::<i64, String>(rows.first().map_or(-1, |r| r.i64("n")))
            };
            let mut refused = Tx::new();
            refused
                .push(Stmt::new(
                    "insert into moneytest_guard(v) values(1)",
                    vec![],
                ))
                .check(
                    Check::Exists("select 1 from moneytest_guard where v = 2".into(), vec![]),
                    "no row of 2",
                );
            match c.commit(&refused).await {
                Err(TxError::Refused(why)) if why == "no row of 2" => {}
                other => return Err(format!("a failing check: {other:?}")),
            }
            expect(
                count().await? == 0,
                "the refused transaction wrote its row".into(),
            )?;
            // the control: the check holding, the same transaction commits
            let mut held = Tx::new();
            held.push(Stmt::new(
                "insert into moneytest_guard(v) values(2)",
                vec![],
            ))
            .check(
                Check::Exists("select 1 from moneytest_guard where v = 2".into(), vec![]),
                "no row of 2",
            );
            c.commit(&held)
                .await
                .map_err(|e| format!("a check that holds: {e}"))?;
            expect(
                count().await? == 1,
                "the transaction whose check held".into(),
            )?;
            c.execute("drop table moneytest_guard", vec![])
                .await
                .map_err(|e| err(&e))?;
            Ok("refused with its reason and nothing written; the control committed".into())
        },
    )
    .await;

    // 1. a card declined twice, each reason said, then paid
    let paid = std::sync::Mutex::new(None::<(Purchase, Value)>);
    s.run_text(
        "a declined card says why on the poll and in AzCtl, and the next card pays",
        || async {
            tick(st).await?;
            let p = st
                .checkout("fake-stripe", "card", "page", json!({"tier": TIER}))
                .await?;
            let (status, page) = card(st, &p, INSUFFICIENT).await?;
            expect(
                status == 200,
                format!("the declined card's page answered {status}: {page}"),
            )?;
            let poll = st
                .poll(&p.id, |v| v["decline"]["reason"] == "insufficient_funds")
                .await?;
            expect(
                poll["status"] == "pending",
                format!("still open for another card: {poll}"),
            )?;
            expect(
                poll["decline"]["text"]
                    .as_str()
                    .is_some_and(|t| t.contains("insufficient funds")),
                format!("Stripe's sentence: {}", poll["decline"]),
            )?;
            card(st, &p, DECLINED).await?;
            st.poll(&p.id, |v| v["decline"]["reason"] == "card_declined")
                .await?;
            let (status, back) = card(st, &p, PAYS).await?;
            expect(
                status == 303,
                format!("the paying card's page answered {status}: {back}"),
            )?;
            let poll = st
                .poll(&p.id, |v| {
                    v["status"] == "approved" && v["sealed_signup"].is_string()
                })
                .await?;
            let su = signup(&p, &poll)?;
            let declined = until_events(st, &p.id, "declined", 2).await?;
            let reasons: Vec<&str> = declined
                .iter()
                .filter_map(|e| e["reason"].as_str())
                .collect();
            expect(
                reasons.iter().any(|r| r.starts_with("insufficient_funds"))
                    && reasons.iter().any(|r| r.starts_with("card_declined")),
                format!("AzCtl's reasons: {reasons:?}"),
            )?;
            *paid.lock().unwrap_or_else(|x| x.into_inner()) = Some((p.clone(), su));
            Ok(format!("{} declined twice ({reasons:?}), then paid", p.id))
        },
    )
    .await;
    let first = paid.lock().unwrap_or_else(|x| x.into_inner()).clone();

    // 1b. ARCH27 K2-17 end to end (TESTREVIEW27 money.rs:87): a webhook whose apply fails is
    // booked at the provider's retry, and the retry is applied - not answered as a duplicate of
    // the delivery that failed (the event id noted before its effect: the retries of a failed
    // payment were all "duplicates" for 8 days)
    s.run_text(
        "a webhook whose apply fails is booked once on the provider's retry",
        || async {
            tick(st).await?;
            let p = st
                .checkout("fake-stripe", "card", "page", json!({"tier": TIER}))
                .await?;
            let event = "payment_intent.succeeded";
            let fault = move |body: Value| st.post("/v1/dev/fail-next-webhook-apply", body);
            let (status, armed) = fault(json!({ "event": event })).await?;
            expect(
                status == 200 && armed["armed"] == event,
                format!("the fault armed: {status} {armed}"),
            )?;
            let (status, back) = card(st, &p, PAYS).await?;
            expect(
                status == 303,
                format!("the card page answered {status}: {back}"),
            )?;
            // the sandbox sends a delivery the token server refused again 2 s later
            let deadline = Instant::now() + Duration::from_secs(30);
            let state = loop {
                let (_, state) = fault(json!({})).await?;
                if state["retry"].is_string() {
                    break state;
                }
                expect(
                    Instant::now() < deadline,
                    format!("no retry of the failed {event}: {state}"),
                )?;
                tokio::time::sleep(Duration::from_millis(500)).await;
            };
            expect(
                state["failed"].is_string(),
                format!("the fault fired: {state}"),
            )?;
            expect(
                state["retry"] == "applied",
                format!(
                    "the provider's retry was taken as a {}: {state}",
                    state["retry"]
                ),
            )?;
            let poll = st
                .poll(&p.id, |v| {
                    v["status"] == "approved" && v["sealed_signup"].is_string()
                })
                .await?;
            signup(&p, &poll)?;
            let paid = until_events(st, &p.id, "paid", 1).await?;
            expect(paid.len() == 1, format!("{}: {paid:?}", p.id))?;
            Ok(format!(
                "{}: {} failed once, applied at its retry; one paid event",
                p.id, state["failed"]
            ))
        },
    )
    .await;

    // 1c. the same with a real outage: the control database stopped while the payment's
    // webhooks arrive. Each delivery is refused (503), nothing is noted, and the provider's
    // retries after the database is back book the payment once.
    s.run_text(
        "a payment whose webhooks meet a stopped database is booked once at the provider's retry",
        || async {
            tick(st).await?;
            let p = st
                .checkout("fake-stripe", "card", "page", json!({"tier": TIER}))
                .await?;
            let before = st.sandbox_state().await?["webhooks"]["log"]
                .as_array()
                .map_or(0, Vec::len);
            super::dev_helpers::stop_sqld()?;
            let paid = card(st, &p, PAYS).await;
            // sqld comes back once a delivery has met the outage - not after a fixed 3 s, which a
            // slow first delivery outran (TESTREVIEW27 money.rs:233); the provider's later
            // retries then find it running
            let met = async {
                let deadline = Instant::now() + Duration::from_secs(30);
                loop {
                    let log = st.sandbox_state().await?["webhooks"]["log"]
                        .as_array()
                        .cloned()
                        .ok_or("the sandbox's state has no webhook log")?;
                    if log
                        .iter()
                        .skip(before.min(log.len()))
                        .any(|d| d["outcome"] != "200")
                    {
                        return Ok::<(), String>(());
                    }
                    if Instant::now() >= deadline {
                        return Err("no delivery met the stopped database within 30 s".to_string());
                    }
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            }
            .await;
            let started = super::dev_helpers::start_sqld();
            met?;
            let (status, back) = paid?;
            started.map_err(|e| format!("sqld did not start again: {e:#}"))?;
            expect(
                status == 303,
                format!("the card page answered {status}: {back}"),
            )?;
            let poll = st
                .poll(&p.id, |v| {
                    v["status"] == "approved" && v["sealed_signup"].is_string()
                })
                .await?;
            signup(&p, &poll)?;
            let paid = until_events(st, &p.id, "paid", 1).await?;
            expect(paid.len() == 1, format!("{}: {paid:?}", p.id))?;
            // the outage was met: a delivery since this payment refused, a retry taken
            let state = st.sandbox_state().await?;
            let log = state["webhooks"]["log"]
                .as_array()
                .cloned()
                .ok_or_else(|| format!("the sandbox's state has no webhooks.log: {state}"))?;
            let since: Vec<&Value> = log.iter().skip(before.min(log.len())).collect();
            let refused = since.iter().any(|d| d["outcome"] != "200");
            let retried = since
                .iter()
                .any(|d| d["outcome"] == "200" && d["attempt"].as_u64().unwrap_or(0) >= 1);
            expect(
                refused && retried,
                format!("no delivery met the outage, or none was retried: {since:?}"),
            )?;
            Ok(format!(
                "{}: refused while the database was down, booked once at the retry",
                p.id
            ))
        },
    )
    .await;

    // 1d. TESTREVIEW27 (money.rs:162, P4): an approval that fails AFTER it took a pool drive -
    // its commit refused by the database (a trigger on the stack's own sqld refuses the sealed
    // signup of this checkout) - gives the drive back to the pool, notes nothing, and the
    // provider's retry, the refusal gone, hands out one drive and books one sale. The faults of
    // 1b and 1c both strike before the approval writes anything.
    s.run_text(
        "an approval whose commit fails after it took a pool drive gives it back, and its retry hands out one",
        || async {
            tick(st).await?;
            let ctl = crate::ctl::dev::dev_ctl(&view.dev);
            let c = &ctl.client;
            let pool = || async {
                let rows = c
                    .query(
                        "select count(*) as n from drive_pool where tier = ?",
                        azlin_proto::args![TIER],
                    )
                    .await
                    .map_err(|e| format!("the pool: {e}"))?;
                Ok::<i64, String>(rows.first().map_or(-1, |r| r.i64("n")))
            };
            // the pool's drives out of the pool: made for it ('pool') but in no slot. A refill
            // adds to both counts, a drive given back to neither; only a drive taken and not
            // given back adds here (the ready count compared with >= let a refill hide it,
            // TESTREVIEW27 money.rs:219)
            let orphans = || async {
                let rows = c
                    .query(
                        "select (select count(*) from drives where status = 'pool' and tier = ?) - (select count(*) from drive_pool where tier = ?) as n",
                        azlin_proto::args![TIER, TIER],
                    )
                    .await
                    .map_err(|e| format!("the pool's drives: {e}"))?;
                rows.first()
                    .map(|r| r.i64("n"))
                    .ok_or_else(|| "the pool's drives: no row".to_string())
            };
            let p = st
                .checkout("fake-stripe", "card", "page", json!({"tier": TIER}))
                .await?;
            let before = pool().await?;
            expect(before >= 1, format!("no {TIER} drive in the pool to take ({before})"))?;
            let orphans_before = orphans().await?;
            let trigger = format!(
                "create trigger moneytest_refuse_handoff before insert on signup_handoff when new.checkout_id = '{}' begin select raise(abort, 'moneytest: this approval''s commit is refused'); end",
                p.id
            );
            c.execute("drop trigger if exists moneytest_refuse_handoff", vec![])
                .await
                .map_err(|e| format!("{e}"))?;
            c.execute(&trigger, vec![])
                .await
                .map_err(|e| format!("the trigger: {e}"))?;
            let seen = st.sandbox_state().await?["webhooks"]["log"]
                .as_array()
                .map_or(0, Vec::len);
            // the payment, and its first deliveries refused while the trigger stands
            let failed = async {
                let (status, back) = card(st, &p, PAYS).await?;
                expect(status == 303, format!("the card page answered {status}: {back}"))?;
                let deadline = Instant::now() + Duration::from_secs(30);
                loop {
                    let log = st.sandbox_state().await?["webhooks"]["log"]
                        .as_array()
                        .cloned()
                        .ok_or("the sandbox's state has no webhook log")?;
                    if log.iter().skip(seen.min(log.len())).any(|d| d["outcome"] != "200") {
                        break;
                    }
                    expect(
                        Instant::now() < deadline,
                        "no delivery was refused by the approval's commit".into(),
                    )?;
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                // read while the refusal still stands: no retry can have taken a drive since
                let back_in_pool = pool().await?;
                let orphans_after = orphans().await?;
                let handed = c
                    .query(
                        "select count(*) as n from signup_handoff where checkout_id = ?",
                        azlin_proto::args![p.id.clone()],
                    )
                    .await
                    .map_err(|e| format!("{e}"))?;
                Ok::<(i64, i64, i64), String>((
                    back_in_pool,
                    orphans_after,
                    handed.first().map_or(-1, |r| r.i64("n")),
                ))
            }
            .await;
            // the refusal goes whatever happened, so the stack's later steps are not refused
            let dropped = c
                .execute("drop trigger if exists moneytest_refuse_handoff", vec![])
                .await;
            let (back_in_pool, orphans_after, handed) = failed?;
            dropped.map_err(|e| format!("the trigger stays: {e}"))?;
            expect(
                handed == 0,
                format!("{}: a sealed signup written by the refused commit ({handed})", p.id),
            )?;
            expect(
                orphans_after == orphans_before,
                format!("the taken drive is not back in the pool: {orphans_before} pool drives in no slot before, {orphans_after} after the refused commit ({before} -> {back_in_pool} ready)"),
            )?;
            let poll = st
                .poll(&p.id, |v| v["status"] == "approved" && v["sealed_signup"].is_string())
                .await?;
            signup(&p, &poll)?;
            let paid = until_events(st, &p.id, "paid", 1).await?;
            expect(paid.len() == 1, format!("{}: {paid:?}", p.id))?;
            Ok(format!(
                "{}: refused after the take, the drive back ({before} -> {back_in_pool}), one drive and one sale at the retry",
                p.id
            ))
        },
    )
    .await;

    // 2. a renewal at the price its checkout locked
    let renewal = std::sync::Mutex::new(None::<(Purchase, Value)>);
    s.run_text("a renewal pays the price its checkout locked", || async {
        let (p, su) = first
            .clone()
            .ok_or("no paid checkout (an earlier check failed)")?;
        let key = su["period_tokens"]["issue_key"]
            .as_str()
            .unwrap_or("")
            .to_string();
        let r = st
            .checkout(
                "fake-stripe",
                "card",
                "page",
                json!({"tier": TIER, "renews": {"checkout_id": p.id, "issue_key": key}}),
            )
            .await?;
        expect(
            r.answer["amount_cents"] == p.answer["amount_cents"],
            format!(
                "{} after {}",
                r.answer["amount_cents"], p.answer["amount_cents"]
            ),
        )?;
        expect(
            r.answer["price_lock"]["renews"] == p.id.as_str(),
            format!("lock {}", r.answer["price_lock"]),
        )?;
        let (status, back) = card(st, &r, PAYS).await?;
        expect(
            status == 303,
            format!("the renewal's card page answered {status}: {back}"),
        )?;
        let poll = st
            .poll(&r.id, |v| {
                v["status"] == "approved" && v["sealed_signup"].is_string()
            })
            .await?;
        let rsu = signup(&r, &poll)?;
        *renewal.lock().unwrap_or_else(|x| x.into_inner()) = Some((r.clone(), rsu));
        Ok(format!("renewal {} at {}", r.id, r.answer["amount_cents"]))
    })
    .await;
    let renewed = renewal.lock().unwrap_or_else(|x| x.into_inner()).clone();

    // 3. the operator's refunds: all of the first payment, a part of the renewal's
    s.run_text(
        "a refund the operator makes is asked once, booked by the webhook and handled",
        || async {
            let (p, _) = first.clone().ok_or("no paid checkout")?;
            let sale = until_events(st, &p.id, "paid", 1).await?;
            let id = sale[0]["id"].as_i64().ok_or("no event id")?.to_string();
            // its month was handed out: a refund of all of it says where that ends
            let unsaid = azctl(&["payments", "refund", &id, "--dry-run"]);
            expect(
                unsaid.as_ref().is_err_and(|e| e.contains("--account")),
                format!("an order that runs is not refunded and left running: {unsaid:?}"),
            )?;
            let cents = sale[0]["amount_cents"].as_i64().ok_or("no amount")?;
            let all = format!("{}.{:02}", cents / 100, cents % 100);
            let whole = [
                "payments",
                "refund",
                &id,
                "--amount",
                &all,
                "--account",
                "none",
            ];
            let plan = azctl(&[&whole[..], &["--dry-run"]].concat())?;
            expect(
                plan["details"]["payment"]
                    .as_str()
                    .is_some_and(|x| x.starts_with("pi_")),
                format!("the plan names the PaymentIntent: {plan}"),
            )?;
            azctl(&whole)?;
            let refunds = until_events(st, &p.id, "refund", 1).await?;
            expect(
                refunds[0]["action"]
                    .as_str()
                    .is_some_and(|a| a.starts_with("refunded on the operator's request")),
                format!("handled, not open: {}", refunds[0]),
            )?;
            expect(
                refunds[0]["amount_cents"] == sale[0]["amount_cents"],
                format!("all of it: {}", refunds[0]),
            )?;
            let again = azctl(&whole);
            expect(
                again
                    .as_ref()
                    .is_err_and(|e| e.contains("asked for before")),
                format!("a second refund of the same payment: {again:?}"),
            )?;
            let poll = st.poll(&p.id, |v| v["status"] == "reversed").await?;
            let show = azctl(&["payments", "show", &id])?;
            expect(
                show["dashboard"]
                    .as_str()
                    .is_some_and(|d| d.contains("/_dev/state")),
                format!("the stand-in's page: {}", show["dashboard"]),
            )?;
            Ok(format!(
                "{} refunded once, checkout {}",
                p.id, poll["status"]
            ))
        },
    )
    .await;

    s.run_text("a refund of a part leaves its checkout paid", || async {
        let (r, _) = renewed
            .clone()
            .ok_or("no renewal (an earlier check failed)")?;
        let sale = until_events(st, &r.id, "paid", 1).await?;
        let id = sale[0]["id"].as_i64().ok_or("no event id")?.to_string();
        azctl(&["payments", "refund", &id, "--amount", "1.00"])?;
        let refunds = until_events(st, &r.id, "refund", 1).await?;
        expect(
            refunds[0]["amount_cents"] == 100,
            format!("a part: {}", refunds[0]),
        )?;
        let (_, poll) = st.get(&format!("/v1/checkout/{}", r.id)).await?;
        expect(
            poll["status"] == "approved",
            format!("still paid: {}", poll["status"]),
        )?;
        Ok(format!("{} refunded EUR 1.00, still approved", r.id))
    })
    .await;

    // TESTREVIEW27 (money.rs:246): the rest refunded at the provider (its dashboard; azctl asks a
    // payment's refund once) - two parts that together are the whole reverse the checkout, and its
    // payer mints no more months
    s.run_text(
        "two part refunds that reach the whole reverse the checkout and stop its months",
        || async {
            let (r, rsu) = renewed
                .clone()
                .ok_or("no renewal (an earlier check failed)")?;
            let sale = until_events(st, &r.id, "paid", 1).await?;
            let amount = sale[0]["amount_cents"].as_i64().ok_or("no amount")?;
            let pi = st.payment_intent_of(&r).await?;
            let rest = (amount - 100).to_string();
            let (status, refund) = st
                .stripe_api(
                    reqwest::Method::POST,
                    "/v1/refunds",
                    &[("payment_intent", pi.as_str()), ("amount", rest.as_str())],
                )
                .await?;
            expect(status == 200, format!("refund {status}: {refund}"))?;
            let refunds = until_events(st, &r.id, "refund", 2).await?;
            let total: i64 = refunds
                .iter()
                .filter_map(|e| e["amount_cents"].as_i64())
                .sum();
            expect(
                total == amount,
                format!("refunded {total} of {amount}: {refunds:?}"),
            )?;
            st.poll(&r.id, |v| v["status"] == "reversed").await?;
            let key = rsu["period_tokens"]["issue_key"].as_str().unwrap_or("");
            let (status, refused) = issue_one(st, &r.id, key).await?;
            expect(
                status == 409 && refused["error"] == "not_paid",
                format!("a refunded checkout issued a period token: {status} {refused}"),
            )?;
            Ok(format!(
                "{} refunded EUR 1.00 and the rest: reversed, no period token",
                r.id
            ))
        },
    )
    .await;

    // 4. a provider that takes the request and never answers
    s.run_text("a provider that hangs is given up after its own timeout", || async {
        let (status, v) = st.sandbox("/_dev/hang", json!({"prefix": "/stripe/v1/checkout/sessions", "secs": 90})).await?;
        expect(status == 200, format!("hang {status}: {v}"))?;
        let (_, public) = azlin_proto::claim::generate();
        let order = json!({"tier": TIER, "months": 12, "provider": "fake-stripe", "method": "card", "surface": "page",
                           "claim_key": azlin_proto::b64(&public), "withdrawal_consent": true, "vat_country": "DE", "country": "DE"});
        let order = with_price(&st.http, &st.token, order).await?;
        let started = Instant::now();
        let (status, v) = st.json_within(st.http.post(format!("{}/v1/checkout", st.token)).json(&order), PROVIDER_TIMEOUT + SLACK * 4).await?;
        let took = started.elapsed();
        expect(status == 502 && v["error"] == "provider_unavailable", format!("{status}: {v}"))?;
        expect(took >= PROVIDER_TIMEOUT && took <= PROVIDER_TIMEOUT + SLACK, format!("given up after {took:?}, its limit {PROVIDER_TIMEOUT:?}"))?;
        Ok(format!("502 after {:.1} s", took.as_secs_f64()))
    })
    .await;

    // 5. sanctions, before anything is ordered
    s.run_text("a sanctioned country is refused on the options, the tiers and a checkout", || async {
        for path in [format!("/v1/checkout/options?tier={TIER}&country=RU"), "/v1/tiers?country=RU".to_string()] {
            let (status, v) = st.get(&path).await?;
            expect(status == 403 && v["error"] == "blocked_country", format!("{path}: {status} {v}"))?;
        }
        let (_, public) = azlin_proto::claim::generate();
        let order = json!({"tier": TIER, "months": 12, "method": "card", "vat_country": "RU", "country": "RU",
                           "withdrawal_consent": true, "claim_key": azlin_proto::b64(&public)});
        let order = with_price(&st.http, &st.token, order).await?;
        let (status, v) = st.post("/v1/checkout", order).await?;
        expect(status == 403 && v["error"] == "blocked_country", format!("a checkout from RU: {status} {v}"))?;
        Ok("RU: 403 three times".into())
    })
    .await;

    // 6. the books agree with themselves
    s.run_text(
        "the journal's chain verifies and holds the sales and refunds",
        || async {
            tick(st).await?;
            let journal = azctl(&["finance", "journal"])?;
            expect(
                journal["verified"] == true,
                format!("the chain: {}", journal["chain_error"]),
            )?;
            let entries = journal["entries"]
                .as_array()
                .cloned()
                .ok_or_else(|| format!("the journal has no entries: {journal}"))?;
            let (p, _) = first.clone().ok_or("no paid checkout")?;
            let of = |id: &str, kind: &str| {
                entries
                    .iter()
                    .filter(|e| e["checkout_id"] == id && e["kind"] == kind)
                    .count()
            };
            expect(
                of(&p.id, "sale") == 1 && of(&p.id, "reversal") == 1,
                format!("{}: one sale, one reversal", p.id),
            )?;
            if let Some((r, _)) = &renewed {
                expect(
                    of(&r.id, "sale") == 1 && of(&r.id, "reversal") == 2,
                    format!("{}: one sale, two part reversals", r.id),
                )?;
                // the two parts take back the whole sale, no more
                let gross = |kind: &str| -> i64 {
                    entries
                        .iter()
                        .filter(|e| e["checkout_id"] == r.id.as_str() && e["kind"] == kind)
                        .filter_map(|e| e["gross_cents"].as_i64())
                        .sum()
                };
                expect(
                    gross("reversal") == -gross("sale"),
                    format!(
                        "{}: sold {}, reversed {}",
                        r.id,
                        gross("sale"),
                        gross("reversal")
                    ),
                )?;
            }
            Ok(format!("{} entries", entries.len()))
        },
    )
    .await;

    s.run_text(
        "the UStVA and the VAT per country are the journal's own sums",
        || async {
            let journal = azctl(&["finance", "journal"])?;
            let entries = journal["entries"]
                .as_array()
                .cloned()
                .ok_or_else(|| format!("the journal has no entries: {journal}"))?;
            let month = entries
                .last()
                .and_then(|e| e["month"].as_str())
                .ok_or("an empty journal")?
                .to_string();
            let mine: Vec<&Value> = entries
                .iter()
                .filter(|e| e["month"] == month.as_str())
                .collect();
            let cents = |e: &Value, k: &str| e[k].as_i64().unwrap_or(0);
            // the running month's return is not ready to file (its period has not ended), which
            // its dry run reports as a finding; the figures are what this check compares
            let ustva = azctl_doc(&["finance", "ustva", &month])?;
            // and nothing else stops it: the dev environment's company has no tax number either
            let errors: Vec<&str> = ustva["checks"]
                .as_array()
                .ok_or_else(|| format!("the UStVA dry run has no checks: {ustva}"))?
                .iter()
                .filter(|c| c["level"] == "error")
                .filter_map(|c| c["text"].as_str())
                .collect();
            let expected =
                |t: &&str| t.contains("file it afterwards") || t.contains("no tax number");
            expect(
                errors.iter().all(expected),
                format!("the dry run of {month} also says: {errors:?}"),
            )?;
            // a German sale charged in another currency is declared at the BMF's monthly average
            // of its month (the rate the return names), not at the euros its provider settled
            let rates = ustva["rates"]
                .as_array()
                .cloned()
                .ok_or_else(|| format!("the UStVA names no rates: {ustva}"))?;
            let settled: Vec<i64> = ustva["by_settlement"]
                .as_array()
                .ok_or_else(|| format!("the UStVA has no by_settlement: {ustva}"))?
                .iter()
                .filter_map(Value::as_i64)
                .collect();
            let declared = |e: &Value| -> Result<(i64, i64), String> {
                let charged = &e["charged"];
                if charged.is_null() || settled.contains(&cents(e, "seq")) {
                    return Ok((cents(e, "gross_cents"), cents(e, "vat_cents")));
                }
                let cur = charged["currency"].as_str().unwrap_or("");
                let rate = rates
                    .iter()
                    .find(|r| {
                        r["currency"] == cur
                            && r["rule"] == "bmf_monthly_average"
                            && r["at"] == e["month"]
                    })
                    .and_then(|r| r["per_eur_micro"].as_i64())
                    .ok_or_else(|| format!("the UStVA names no rate for {cur} in {month}"))?;
                let gross = azul_pay_methods::currency::convert_minor(
                    cents(charged, "gross"),
                    cur,
                    rate,
                    "EUR",
                    azul_pay_methods::currency::MICRO,
                )
                .ok_or_else(|| format!("{cur} {} does not convert", charged["gross"]))?;
                let permille = e["rate_permille"].as_u64().unwrap_or(0) as u32;
                Ok((gross, azlin_tax::money::split_gross(gross, permille).vat))
            };
            let (mut gross19, mut booked) = (0, 0);
            for e in mine.iter().filter(|e| e["scheme"] == "domestic") {
                let (gross, vat) = declared(e)?;
                booked += vat;
                if e["rate_permille"] == 190 {
                    gross19 += gross;
                }
            }
            let kz81 =
                azlin_tax::money::whole_euros(azlin_tax::money::split_gross(gross19, 190).net);
            let figures = &ustva["figures"];
            expect(
                figures["kz81_euros"].as_i64() == Some(kz81),
                format!(
                    "Kz 81 {} against the journal's {kz81}",
                    figures["kz81_euros"]
                ),
            )?;
            expect(
                figures["booked_vat_cents"].as_i64() == Some(booked),
                format!(
                    "booked VAT {} against the journal's {booked}",
                    figures["booked_vat_cents"]
                ),
            )?;
            // per country and scheme: the year's summary against the journal's entries of the year
            let year = month.get(..4).unwrap_or("").to_string();
            let summary = azctl(&["finance", "summary", "--year", &year])?;
            let in_year: Vec<&Value> = entries
                .iter()
                .filter(|e| e["month"].as_str().is_some_and(|m| m.starts_with(&year)))
                .collect();
            // the summary's (country, scheme) pairs are the journal's: an empty or missing list
            // passed, and a pair the summary left out was never looked for (TESTREVIEW27
            // the_oss_summary_covers_every_journal_country)
            let countries = summary["countries"]
                .as_array()
                .ok_or_else(|| format!("the summary has no countries: {summary}"))?;
            let pair = |e: &Value| (e["country"].to_string(), e["scheme"].to_string());
            let theirs: std::collections::BTreeSet<(String, String)> =
                countries.iter().map(pair).collect();
            let journal: std::collections::BTreeSet<(String, String)> =
                in_year.iter().map(|e| pair(e)).collect();
            expect(
                !journal.is_empty() && journal.iter().any(|(c, _)| c == "\"DE\""),
                format!("the journal of {year} has no German entry: {journal:?}"),
            )?;
            expect(
                theirs == journal,
                format!("the summary's countries {theirs:?}, the journal's {journal:?}"),
            )?;
            for c in countries {
                let vat: i64 = in_year
                    .iter()
                    .filter(|e| e["country"] == c["country"] && e["scheme"] == c["scheme"])
                    .map(|e| cents(e, "vat_cents"))
                    .sum();
                expect(
                    c["vat_cents"].as_i64() == Some(vat),
                    format!(
                        "{} {}: VAT {} against the journal's {vat}",
                        c["country"], c["scheme"], c["vat_cents"]
                    ),
                )?;
            }
            Ok(format!(
                "{month}: Kz 81 = EUR {kz81}, booked VAT {booked} cents; {} countries",
                summary["countries"].as_array().map_or(0, Vec::len)
            ))
        },
    )
    .await;
    s
}
