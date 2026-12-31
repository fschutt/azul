//! The periodic work of the payments: the tax journal, the looks at money that is not where it should be, the plans of
//! ended orders, the orders that a lost webhook left waiting, the credits.
//!
//! A server that also looks after drives runs it as a part of [`Service::tick`]. A program that only does the payments runs
//! [`Service::tick_money`], which changes no drive.

use azlin_proto::args;
use azlin_proto::hrana::{HttpPost, Stmt};
use azlin_proto::units::{UnixSecs, WorkerClock};

use crate::{
    blind, claim_key, credits_tick, ending, error_code, kept, log_err, payments, providers, tax,
    unfetched, Problem, Service, EVENT_TICK, QUIET, UNPAID,
};

/// The lease of a payments program: two that run side by side take turns.
const LEASE: &str = "pay-tick";

/// How long a turn may take before another one goes on.
const LEASE_SECS: i64 = 5 * 60;

/// What a look at the money found.
pub(crate) struct Found {
    pub(crate) problems: Vec<Problem>,
    /// Notes rows as told. They are written with the event that tells them, and not before: else nobody hears of the row.
    pub(crate) noted: Vec<Stmt>,
}

/// Whether [`Service::tick_money`] had its turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
    /// It ran, and told so many problems.
    Ran { problems: usize },
    /// Another one is at it.
    AnotherRuns,
    /// Whether another one is at it could not be read, so this turn is left out.
    NotKnown,
}

/// The rows of payments that nobody needs any more. Orders of which money moved stay for the books.
pub(crate) fn kept_money(now: UnixSecs<WorkerClock>) -> Vec<Stmt> {
    let now = now.get();
    let unpaid = || args![now - kept::UNPAID_CHECKOUTS_SECS.to_i64()];
    let quiet = || args![now - kept::PAYMENT_LINKS_SECS.to_i64()];
    vec![
        // checkouts that moved no money (RC9): their evidence, attempts and objects while the
        // checkout still names them, then the checkout
        Stmt::new(
            format!("delete from tax_evidence where checkout_id in (select id from checkouts where {UNPAID})"),
            unpaid(),
        ),
        Stmt::new(
            format!("delete from provider_objects where checkout_id in (select id from checkouts where {UNPAID})"),
            unpaid(),
        ),
        Stmt::new(
            format!("delete from payment_events where kind = 'declined' and checkout_id in (select id from checkouts where {UNPAID})"),
            unpaid(),
        ),
        Stmt::new(
            format!("delete from checkouts where {UNPAID}"),
            unpaid(),
        ),
        // a failed attempt moved no money: not the books
        Stmt::new(
            "delete from payment_events where kind = 'declined' and at < ?",
            unpaid(),
        ),
        // what lets a late reversal find a paid checkout, once none can come
        Stmt::new(
            format!("delete from provider_objects where checkout_id in ({QUIET})"),
            quiet(),
        ),
        Stmt::new(
            format!("delete from refund_requests where checkout_id in ({QUIET})"),
            quiet(),
        ),
        // a grant's kept answer: a lost answer is asked for again within minutes, not months
        Stmt::new(
            "delete from idempotent_answers where day < ?",
            args![now.div_euclid(86_400) - crate::idempotent::ANSWERS_KEPT_DAYS.to_i64()],
        ),
    ]
}

impl<H: HttpPost> Service<H> {
    /// The books and the looks at them. It asks no provider for anything but the end of a plan.
    pub(crate) async fn look_at_the_money(&self, now: UnixSecs<WorkerClock>) -> Found {
        let mut problems: Vec<Problem> = Vec::new();
        let mut noted: Vec<Stmt> = Vec::new();
        let mut fail = |what: String| problems.push(Problem::new(EVENT_TICK, what));
        // PRICES §26: the payment events into the journal, at most a tick behind; a run that
        // fails, or events that stay behind, reach the watcher (REVIEW28 T2-4)
        match self.tax_trust(now.get()).await {
            Ok(trust) => {
                for what in tax::tick(&self.dbs.biz, &trust, now.get()).await {
                    fail(what);
                }
            }
            Err(e) => fail(format!("the tax journal: {}", error_code(&e))),
        }
        // the money states that raise no page of their own (MONEY2-5); the rows a page counted are
        // noted as paged only once its event is written (MONEY3-8)
        for page in payments::money_problems(self, now).await {
            fail(page.what);
            noted.extend(page.noted);
        }
        // before the look: what an earlier token master proved is proven by the one in use
        if let Err(e) = claim_key::prove_again(self, now).await {
            fail(format!("the waiting orders: {}", error_code(&e)));
        }
        if let Some(what) = claim_key::problem(self, now).await {
            fail(what);
        }
        payments::purge_handoffs(self, now.get()).await;
        // before the plans of ended orders: it ends more of them
        for what in unfetched::end(self, now).await {
            fail(what);
        }
        // plans of ended orders that still run at their provider
        for what in ending::finish(self, now).await {
            fail(what);
        }
        blind::purge_issues(self, now.get()).await;
        Found { problems, noted }
    }

    /// What waits for a payment provider: the orders whose webhook got lost are read back, once an hour each, and the
    /// credits. It comes last, because a provider may be slow.
    pub(crate) async fn ask_the_providers(&self, now: UnixSecs<WorkerClock>) -> Vec<Problem> {
        let mut told = providers::routes::reconcile(self, now.get()).await;
        told.extend(credits_tick::run(self, now).await);
        told.into_iter()
            .map(|what| Problem::new(EVENT_TICK, what))
            .collect()
    }

    /// The periodic work of a program that only does the payments. A program calls it every minute.
    pub async fn tick_money(&self, now: UnixSecs<WorkerClock>) -> Turn {
        use azlin_proto::lease::{holder, take, Taken};
        let lease = match take(&self.dbs.accounts, LEASE, &holder(LEASE), LEASE_SECS).await {
            Ok(Taken::Ours(lease)) => lease,
            Ok(Taken::Held { .. }) => return Turn::AnotherRuns,
            Err(why) => {
                log_err(&format!(
                    "the turn of the payments could not be taken: {why}"
                ));
                return Turn::NotKnown;
            }
        };
        let Found {
            mut problems,
            noted,
        } = self.look_at_the_money(now).await;
        match self.dbs.execute_routed(&kept_money(now)).await {
            Ok(_) => {}
            // A table that the database does not have yet holds no old rows.
            Err(why) if why.is_schema_gap() => {}
            Err(why) => problems.push(Problem::new(EVENT_TICK, format!("retention: {why}"))),
        }
        problems.extend(self.ask_the_providers(now).await);
        self.record_noted(&problems, &noted, now).await;
        if let Err(why) = lease.release(&self.dbs.accounts).await {
            log_err(&format!(
                "the turn of the payments was not given back ({why}); it ends by itself"
            ));
        }
        Turn::Ran {
            problems: problems.len(),
        }
    }
}

#[cfg(test)]
#[path = "money_tick_test.rs"]
mod tests;
