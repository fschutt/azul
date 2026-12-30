//! The steps of the payments that nobody waits for: what the payment companies sent goes into the books, and the storage gets
//! to know what an account has paid for.
//!
//! `azctl pay deliver` asks for one step at a time ([`Work`]), because a function of a site runs for a minute at most. Every
//! step can be asked for again: a payment is booked once, however often its delivery is read, and an entitlement keeps its
//! number until the storage has it.

use azlin_entitle::{AccountId, EntitlementDraft};
use azlin_proto::b64;
use azlin_proto::hrana::HttpPost;
use azlin_proto::units::{Secs, UnixSecs, WorkerClock};

use crate::heard::{Delivery, Inbox, Oldest, KEPT};
use crate::money_tick::Turn;
use crate::paid::{again, delivered, owed, Plans};
use crate::pay_asks::{Did, Paper, SharedKey, Told, Work, MOST_PAPERS};
use crate::{db_err, error_code, log_err, Request, Response, Service};

/// The deliveries of one step. For each of them a payment company is asked once or twice.
pub const MOST_READ: u32 = 20;

/// The accounts of one step of [`Work::Again`]: each of them is read and written once.
const MOST_AGAIN: u32 = 50;

/// No new delivery is begun after this time. A company may take seconds for an answer, and a step ends after a minute.
const BEGIN_WITHIN: Secs = Secs::new(25);

/// What a step works with.
pub struct Desk<'a, H: HttpPost, I: HttpPost> {
    pub svc: &'a Service<H>,
    pub inbox: &'a Inbox<I>,
    pub plans: &'a Plans,
    /// Seals the papers for the function that signs them.
    pub owed: &'a SharedKey,
    /// The second it is.
    pub clock: &'a dyn Fn() -> UnixSecs<WorkerClock>,
}

/// What came of one delivery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Read {
    Booked,
    /// It has no good signature, or nobody understands it.
    Junk,
    /// Somebody did not answer.
    Later,
}

impl<H: HttpPost, I: HttpPost> Desk<'_, H, I> {
    /// One step.
    ///
    /// # Errors
    ///
    /// The refusal of the database that did not answer. The same step can be asked for again.
    pub async fn work(&self, work: &Work) -> Result<Did, Response> {
        match work {
            Work::Heard => self.heard().await,
            Work::Tick => Ok(match self.svc.tick_money((self.clock)()).await {
                Turn::Ran { problems } => Did::Tick {
                    problems: u32::try_from(problems).unwrap_or(u32::MAX),
                },
                Turn::AnotherRuns | Turn::NotKnown => Did::LeftOut,
            }),
            Work::Owed { told, after } => self.owed(told, after.as_deref()).await,
            Work::Again { after } => {
                let after = account_in(after.as_deref())?;
                let now = (self.clock)();
                let page = again(self.svc, self.plans, after.as_ref(), MOST_AGAIN, now).await?;
                Ok(Did::Again {
                    accounts: page.accounts,
                    next: page.next.map(|account| account.to_string()),
                })
            }
        }
    }

    async fn heard(&self) -> Result<Did, Response> {
        let began = (self.clock)();
        let Oldest {
            deliveries,
            unreadable,
        } = self.inbox.oldest(MOST_READ).await.map_err(db_err)?;
        let found = deliveries.len() + unreadable.len();
        let mut seen = unreadable.len();
        let (mut junk, mut booked) = (count(&unreadable), 0);
        let (mut done, mut wait) = (unreadable, Vec::new());
        for delivery in deliveries {
            let now = (self.clock)();
            if now.get().saturating_sub(began.get()) > BEGIN_WITHIN.to_i64() {
                break;
            }
            seen += 1;
            let read = self.read(&delivery).await;
            let is_old = now.get().saturating_sub(delivery.at.get()) > KEPT.secs().to_i64();
            match read {
                Read::Booked => booked += 1,
                Read::Junk => junk += 1,
                Read::Later if is_old => log_err(&format!(
                    "{}: a notification waited for {} days and is given up; the order itself is asked for every hour",
                    delivery.provider,
                    KEPT.get()
                )),
                Read::Later => {
                    wait.push(delivery.id);
                    continue;
                }
            }
            done.push(delivery.id);
        }
        self.inbox.note(&done, &wait).await.map_err(db_err)?;
        Ok(Did::Heard {
            booked,
            junk,
            wait: count(&wait),
            more: found == MOST_READ as usize || seen < found,
        })
    }

    /// Checks the signature, asks the company what happened, and books it.
    async fn read(&self, delivery: &Delivery) -> Read {
        let request = Request {
            method: "POST".to_string(),
            path: format!("/v1/webhook/{}", delivery.provider),
            query: None,
            headers: delivery.headers.clone(),
            body: delivery.body.clone(),
            client_ip: None,
        };
        // With the second it came: a signature is good for a few minutes, and it may have waited here for longer.
        let answer = self.svc.handle(request, delivery.at.get()).await;
        match answer.status {
            200..=299 => Read::Booked,
            // The payment company is not in the settings of this program, though a function takes its deliveries.
            404 | 408 | 429 => Read::Later,
            400..=499 => Read::Junk,
            _ => {
                log_err(&format!(
                    "{}: a notification waits: {}",
                    delivery.provider,
                    error_code(&answer)
                ));
                Read::Later
            }
        }
    }

    async fn owed(&self, told: &[Told], after: Option<&str>) -> Result<Did, Response> {
        let now = (self.clock)();
        let mut not_noted = 0;
        for one in told {
            let noted = match one.account.parse() {
                Ok(account) => delivered(self.svc, self.plans, &account, one.said, now).await,
                Err(_) => Err(no_number()),
            };
            if let Err(why) = noted {
                not_noted += 1;
                log_err(&format!(
                    "what the storage said to an entitlement is not noted: {}",
                    error_code(&why)
                ));
            }
        }
        let after = account_in(after)?;
        let page = owed(self.svc, self.plans, after.as_ref(), MOST_PAPERS, now).await?;
        let papers = page
            .drafts
            .iter()
            .filter_map(|draft| paper_of(draft, self.owed))
            .collect();
        Ok(Did::Owed {
            papers,
            not_noted,
            next: page.next.map(|account| account.to_string()),
        })
    }
}

fn account_in(text: Option<&str>) -> Result<Option<AccountId>, Response> {
    text.map(str::parse).transpose().map_err(|_| no_number())
}

fn no_number() -> Response {
    Response::error(400, "bad_account", "this is no number of an account")
}

/// `draft` for the function that signs it. `None`, with a line in the log, when it cannot be written.
#[must_use]
pub fn paper_of(draft: &EntitlementDraft, owed: &SharedKey) -> Option<Paper> {
    match draft.to_sign() {
        Ok(bytes) => {
            let claims = b64(&bytes);
            Some(Paper {
                account: draft.account.to_string(),
                version: draft.version,
                seal: owed.seal(&claims),
                claims,
            })
        }
        Err(why) => {
            log_err(&format!("an entitlement cannot be written: {why}"));
            None
        }
    }
}

fn count<T>(list: &[T]) -> u32 {
    u32::try_from(list.len()).unwrap_or(u32::MAX)
}

#[cfg(test)]
#[path = "settle_test.rs"]
mod tests;
