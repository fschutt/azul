//! What the payer's money came to, brought into the ledger. The payer side and the account side are
//! two databases, so no transaction spans them. The order is kept by a row that says what comes
//! next (`credit_topups.intent_micros`), written before the ledger moves:
//!
//! 1. the payment events of the checkout say what the top-up is worth now: what was paid, less
//!    what the provider took back ([`worth_sql`]; the owner's own refund is counted by itself,
//!    [`crate::credits_refund`]);
//! 2. a difference to what the ledger has is written as the intent, in a transaction that holds
//!    only while the events are the ones that were read;
//! 3. the ledger moves by the intent, under the source `topup:<name>:<n>`, which counts once;
//! 4. the row notes the movement and drops the intent, and it starts again at 1.
//!
//! Cut anywhere, or run twice at once, it comes to the same: whoever finds an intent finishes it
//! first, with the same amount and the same source. The tick finishes what nobody asks about.

use azlin_contract::{minor_digits, Currency};
use azlin_credits::{Event, Micros, Source};
use azlin_proto::args;
use azlin_proto::hrana::{Check, HttpPost, Stmt, Tx, TxError};
use azlin_proto::payment_events::{standing_sql, Late, LATE_KEPT};

use crate::credits::Now;
use crate::credits_tick::{late, set_mark, EVENTS};
use crate::credits_topup::{Topup, SELECT};
use crate::{
    credits::refuse, credits_book as book, credits_refund, db_err, tx_err, Response, Service,
};

/// The most steps one call takes: a payment, its reversal, the reversal's correction, and room.
const STEPS: usize = 12;
const MOVED: &str = "the payment events or the top-up changed meanwhile";

/// SQL, `t` the `credit_topups` row: what its checkout is worth now, in cents - what was paid, less
/// what the provider took back and kept.
///
/// - A correction of a reversal is no payment: the reversal it answers does not count either.
/// - The provider's event about a refund the owner asked for is counted by the refund itself
///   (`credit_refunds.event_id`), whose credit left the ledger before the provider was asked.
/// - Money nobody could serve (`Late`) is the operator's to send back, and what goes back answers it
///   first: a refund of a second payment takes nothing from the first.
fn worth_sql() -> String {
    let late: Vec<String> = Late::ALL
        .iter()
        .map(|l| format!("'{}'", l.as_str().replace('\'', "''")))
        .collect();
    // one the operator decided to keep was served by hand: no credit comes of it either
    let late = format!(
        "(coalesce(p.action, '') in ({}) or substr(coalesce(p.action, ''), 1, {}) = '{}')",
        late.join(", "),
        LATE_KEPT.len(),
        LATE_KEPT.replace('\'', "''")
    );
    let paid = format!(
        "select coalesce(sum(p.amount_cents), 0) from payment_events p where p.checkout_id = t.checkout_id and p.kind = 'paid' and not {}",
        crate::payments::correction_sql("p")
    );
    let back = format!(
        "select coalesce(sum(r.amount_cents), 0) from payment_events r where r.checkout_id = t.checkout_id and {} and not exists (select 1 from credit_refunds f where f.event_id = r.id)",
        standing_sql("r")
    );
    format!("max(0, ({paid} and not {late}) - max(0, ({back}) - ({paid} and {late})))")
}

/// The top-up with what it is worth now, in cents.
async fn worth<H: HttpPost>(
    svc: &Service<H>,
    topup: &str,
) -> Result<Option<(Topup, i64)>, Response> {
    let sql = format!(
        "{} where t.topup = ?",
        SELECT.replacen(
            "select ",
            &format!("select {} as worth_cents, ", worth_sql()),
            1
        )
    );
    let rows = svc
        .dbs
        .biz
        .query(&sql, args![topup])
        .await
        .map_err(db_err)?;
    Ok(rows.first().map(|r| (Topup::of(&r), r.i64("worth_cents"))))
}

/// Every top-up whose ledger is not what its payments are worth, with no step under way: the check
/// of the account side against the payer side, once a day.
pub(crate) async fn check<H: HttpPost>(svc: &Service<H>) -> Vec<String> {
    // the currencies of an account have two decimals (`azlin_contract::credits::CURRENCIES`): a cent is
    // 10,000 micro-units
    let sql = format!("select count(*) as n from credit_topups t where t.intent_micros is null and t.credited_micros != 10000 * {}", worth_sql());
    match svc.dbs.biz.query(&sql, vec![]).await {
        Ok(rows) => match rows.first().map_or(0, |r| r.i64("n")) {
            0 => Vec::new(),
            n => vec![format!("credits: {n} top-up(s) are in their accounts with another amount than their payments are worth")],
        },
        Err(e) => vec![format!("credits: the top-ups were not checked against their payments: {e}")],
    }
}

fn micros(currency: &str, cents: i64) -> Result<i64, Response> {
    let cents = u64::try_from(cents).unwrap_or(0);
    let m = Micros::from_minor(cents, minor_digits(currency))
        .ok_or_else(|| refuse(500, "internal", "an amount is out of range"))?;
    book::int(m.0)
}

/// Everything a top-up has open: its refund carried on, and the ledger brought to what the payments
/// are worth. A refund that waits for its provider holds up no payment.
pub(crate) async fn bring<H: HttpPost>(
    svc: &Service<H>,
    topup: &str,
    now: Now,
) -> Result<(), Response> {
    let Some(t) = crate::credits_topup::read(svc, topup).await? else {
        return Ok(());
    };
    credits_refund::tie(svc, &t).await?;
    let carried = credits_refund::carry(svc, topup, now).await;
    follow(svc, &t, now).await?;
    // 409: the owner's refund found too little left, which is an answer to him and to nobody else
    carried.or_else(|e| if e.status == 409 { Ok(()) } else { Err(e) })
}

/// Brings the ledger to what the top-up is worth now.
///
/// # Errors
/// 503 when a database did not answer (asked again it goes on where it stopped); the ledger's
/// refusal, with the intent left for the operator to see.
async fn follow<H: HttpPost>(svc: &Service<H>, of: &Topup, now: Now) -> Result<(), Response> {
    let topup = of.topup.as_str();
    for _ in 0..STEPS {
        // the event of the owner's own refund may be booked at any moment: it is tied to its refund
        // before the payments are added up, and is no money taken back
        credits_refund::tie(svc, of).await?;
        let Some((t, cents)) = worth(svc, topup).await? else {
            return Ok(());
        };
        if let Some(intent) = t.intent {
            step(svc, &t, intent, now).await?;
            continue;
        }
        let want = micros(&t.currency, cents)?;
        if want == t.credited {
            if t.keep_method == 1 && t.moves > 0 {
                // the credit is there whatever the provider says about its way to pay; the tick
                // asks again
                if let Err(e) = crate::credits_auto::keep(svc, &t, now).await {
                    crate::log_err(&format!(
                        "credits: a way to pay is not kept yet: {}",
                        said(&e)
                    ));
                }
            }
            return Ok(());
        }
        let mut tx = Tx::new();
        // the events that were read are the events that are there: a reversal booked meanwhile is
        // either in the sum or finds this intent
        let same = format!(
            "select 1 from credit_topups t where t.topup = ? and {} = ?",
            worth_sql()
        );
        tx.check(Check::Exists(same, args![topup, cents]), MOVED);
        tx.cas(
            Stmt::new(
                "update credit_topups set intent_micros = ? where topup = ? and moves = ? and intent_micros is null",
                args![want - t.credited, topup, t.moves],
            ),
            MOVED,
        );
        match svc.dbs.biz.commit(&tx).await {
            Ok(_) | Err(TxError::Refused(_)) => {}
            Err(e) => return Err(tx_err(e)),
        }
    }
    Err(book::busy())
}

/// Steps 3 and 4: the ledger moves by `intent`, then the row notes it.
async fn step<H: HttpPost>(
    svc: &Service<H>,
    t: &Topup,
    intent: i64,
    now: Now,
) -> Result<(), Response> {
    let link = t.link(svc)?;
    let source = Source(format!("topup:{}:{}", link.name, t.moves + 1));
    let amount = Micros(intent.unsigned_abs());
    let currency = Currency::parse(&t.currency)
        .map_err(|_| refuse(500, "internal", "a top-up has no currency"))?;
    let event = if intent > 0 {
        Event::Deposit { source, amount }
    } else {
        Event::Reversal { source, amount }
    };
    let currency = (intent > 0).then_some(&currency);
    book::movement(svc, &link.account, event, currency, &|_| Ok(Tx::new()), now).await?;
    // the page is the payer's secret and is of no use any more
    let sql = "update credit_topups set moves = moves + 1, credited_micros = credited_micros + intent_micros, intent_micros = null, page = null where topup = ? and moves = ? and intent_micros = ?";
    svc.dbs
        .biz
        .execute(sql, args![t.topup.as_str(), t.moves, intent])
        .await
        .map(|_| ())
        .map_err(db_err)
}

/// How many payment events and how many left intents one tick follows.
const BATCH: i64 = 40;

/// The tick's part: every payment event of a top-up since the last look, then the intents somebody
/// left. A top-up that does not follow for another reason than the database is said, and the look
/// goes on behind it; its intent stays.
pub(crate) async fn tick<H: HttpPost>(svc: &Service<H>, first: bool, now: Now) -> Vec<String> {
    let mut problems = Vec::new();
    // a failed attempt moves nothing, and its row is the one kind the retention deletes: the cursor
    // stands on rows that stay, so no later row ever gets an id at or below it
    let sql = "select pe.id, t.topup from payment_events pe join credit_topups t on t.checkout_id = pe.checkout_id where pe.id > coalesce((select value from credit_marks where name = ?), 0) and pe.kind != 'declined' order by pe.id limit ?";
    let rows = match svc.dbs.biz.query(sql, args![EVENTS, BATCH]).await {
        Ok(rows) => rows,
        Err(e) => return vec![format!("credits: the payment events were not read: {e}")],
    };
    let mut done = None;
    let mut open = Vec::new();
    for r in rows.iter() {
        if late(svc, now) {
            break;
        }
        match bring(svc, &r.str("topup"), now).await {
            Ok(()) => {}
            // the databases: the next tick starts at this event again
            Err(e) if waits(&e) => {
                problems.push(format!(
                    "credits: a payment waits for the next tick: {}",
                    said(&e)
                ));
                break;
            }
            Err(e) => problems.push(format!(
                "credits: a payment is not in its account: {}",
                said(&e)
            )),
        }
        open.push(r.str("topup"));
        done = Some(r.i64("id"));
    }
    if let Some(id) = done {
        if let Err(e) = set_mark(svc, EVENTS, id).await {
            problems.push(format!("credits: the payment events: {}", said(&e)));
        }
    }
    let sql = "select topup from credit_topups where intent_micros is not null or (keep_method = 1 and moves > 0) order by random() limit ?";
    match svc.dbs.biz.query(sql, args![BATCH]).await {
        Ok(rows) => {
            for t in rows
                .iter()
                .map(|r| r.str("topup"))
                .filter(|t| !open.contains(t))
            {
                if late(svc, now) {
                    break;
                }
                // one that is stuck is said once a day, not at every tick
                let e = bring(svc, &t, now)
                    .await
                    .err()
                    .filter(|e| waits(e) || first);
                if let Some(e) = e {
                    problems.push(format!(
                        "credits: a payment is not in its account: {}",
                        said(&e)
                    ));
                }
            }
        }
        Err(e) => problems.push(format!("credits: the open top-ups were not read: {e}")),
    }
    problems
}

/// Whether an answer says that a database or a provider did not answer or that somebody else was
/// faster, by the names those answers have in this crate: asked again it may come to its end.
pub(crate) fn waits(r: &Response) -> bool {
    matches!(
        code(r).as_str(),
        "unavailable" | "try_again" | "provider_unavailable"
    )
}

/// The code of an answer for the operator's page: it names no top-up and no account (D37).
pub(crate) fn said(r: &Response) -> String {
    format!("{} (HTTP {})", code(r), r.status)
}

fn code(r: &Response) -> String {
    let v: serde_json::Value = serde_json::from_slice(&r.body).unwrap_or_default();
    let code = v.get("code").or_else(|| v.get("error"));
    code.and_then(|c| c.as_str()).unwrap_or("error").to_string()
}
