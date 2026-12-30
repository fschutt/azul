//! A monthly plan of which nobody fetches the months any more is ended, and the money of these months goes back.
//!
//! *Example:* Anna pays every month, and she deletes her account. The page on which she does that ends the payments first. But she closes
//! the laptop before the site has answered, and the payment company goes on charging her.
//!
//! Nobody can look up here that these payments were for an account that is gone: no table says which order pays for which account (D37). So
//! it does not help when a server of the storage says "this account was deleted". But everybody can see that nobody comes for the month:
//!
//! ```text
//! day 0    the payment company takes the money for a month, and an app of Anna can fetch it
//! day 25   nobody has: the order ends, the payment company is told to stop, and the money of this month goes back
//! day 30   here it would have charged her again
//! ```
//!
//! As long as an account is in use, each of its devices asks for the month when it is due. Who has all devices off for 25 days gets the
//! money back too, and pays again when he is back. His account ended weeks before, because nobody put the month on it.
//!
//! **When many wait at the same time** it is not the people, but a fault here or in the apps, and then nothing is ended. The operator reads
//! it on his daily page.
//!
//! The operator sends the money back, with `azctl payments refund`. The order stays on his daily page until that is done
//! ([`crate::ending::open`]).

use azlin_contract::INSTALMENT_SECS;
use azlin_proto::args;
use azlin_proto::fill::Fill;
use azlin_proto::hrana::{Client, HranaError, HttpPost};
use azlin_proto::rowsig::DriveMacs;
use azlin_proto::units::{Days, UnixSecs, WorkerClock};

use crate::ending::{self, Books, On, Refused};
use crate::Service;

/// So long a month waits for an app. The payment company charges every 30 days, so the plan ends before the next charge.
const WAITS: Days = Days::new(25);
/// So many plans may wait at the same time without a question.
const FEW: i64 = 3;
/// Above that, one plan in so many.
const ONE_IN: i64 = 50;
/// The most that one tick ends.
const PLANS_PER_TICK: i64 = 20;

/// The plans that run and have a month which has waited for an app for 25 days. The first month is one too: who never opened his account
/// is not charged for the second. An end that was cut goes on, also when the payment company was told already.
fn waiting_sql() -> String {
    format!(
        "from checkouts c where c.recurring = 1 and c.status = 'approved' and c.months > c.tokens_issued \
         and (c.recurring_ended is null or exists (select 1 from ended_orders w where w.checkout_id = c.id and w.done = 0)) \
         and coalesce(c.approved_at, c.created_at) + c.tokens_issued * {INSTALMENT_SECS} < ? \
         and not exists (select 1 from payment_events p where p.checkout_id = c.id and p.kind = 'paid' and p.at >= ?)"
    )
}

/// The orders whose months nobody has fetched for 25 days.
///
/// # Errors
/// The database did not answer.
async fn orders<H: HttpPost>(
    biz: &Client<H>,
    now: UnixSecs<WorkerClock>,
) -> Result<Found, HranaError> {
    let since = now.minus(WAITS.secs()).get();
    let waiting = waiting_sql();
    let counts = format!(
        "select (select count(*) {waiting}) as waiting, \
         (select count(*) from checkouts r where r.recurring = 1 and r.recurring_ended is null and r.status = 'approved') as running"
    );
    let rows = biz.query(&counts, args![since, since]).await?;
    let (waits, running) = rows
        .first()
        .map_or((0, 0), |r| (r.i64("waiting"), r.i64("running")));
    if waits > FEW.max(running / ONE_IN) {
        return Ok(Found::TooMany { waits, running });
    }
    let list = format!("select c.id {waiting} order by c.id limit ?");
    let rows = biz
        .query(&list, args![since, since, PLANS_PER_TICK])
        .await?;
    Ok(Found::These(rows.iter().map(|r| r.str("id")).collect()))
}

#[derive(Debug, PartialEq, Eq)]
enum Found {
    These(Vec<String>),
    /// So many people do not leave at the same time.
    TooMany {
        waits: i64,
        running: i64,
    },
}

/// The tick's part. It ends the orders here, and [`ending::finish`], which comes after it, ends their plans at the payment companies. What
/// it cannot do comes back in words.
pub(crate) async fn end<H: HttpPost>(svc: &Service<H>, now: UnixSecs<WorkerClock>) -> Vec<String> {
    let ids = match orders(&svc.dbs.biz, now).await {
        Ok(Found::These(ids)) => ids,
        Ok(Found::TooMany { waits, running }) => {
            return vec![format!(
                "{waits} of {running} monthly plans have a month that nobody has fetched for 25 days. So many people do not leave at the same time: can the apps fetch their months? None of these plans was ended"
            )]
        }
        // a database without these tables has no plan
        Err(why) if why.is_schema_gap() => return Vec::new(),
        Err(why) => return vec![format!("months that nobody fetched: {why}")],
    };
    let mut out = Vec::new();
    for id in ids {
        if let Err(why) = end_one(svc, &id, now).await {
            out.push(format!(
                "nobody fetches the months of a monthly plan, and it could not be ended: {why}"
            ));
        }
    }
    out
}

async fn end_one<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    now: UnixSecs<WorkerClock>,
) -> Result<(), Refused> {
    let books = Books {
        biz: &svc.dbs.biz,
        accounts: &svc.dbs.accounts,
        ctl: &svc.dbs.ctl,
    };
    let seen = ending::order(books, id).await?.ok_or(Refused::NoOrder)?;
    // An app has fetched the month, and only the books do not have it yet. The next month brings them up to date.
    if seen.issued >= seen.months {
        return Ok(());
    }
    let no_account = DriveMacs::new(&[], svc.drive_mac_required());
    ending::end(
        books,
        no_account,
        id,
        On::NoApp,
        &Fill::default(),
        None,
        now,
    )
    .await
    .map(|_| ())
}

#[cfg(test)]
#[path = "unfetched_test.rs"]
mod tests;
