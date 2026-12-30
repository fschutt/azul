//! How much the keyholder signs in an hour.
//!
//! A program that somebody has taken over asks for as many papers as it gets. So each account gets so many, and when all accounts together
//! get more than on any day, the operator hears of it.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use azlin_regbase::AccountId;

/// So many papers one account gets in an hour. Ten thousand devices that all come back in the morning get their credentials and some
/// assertions each (est.).
pub(super) const PAPERS_IN_AN_HOUR: u32 = 50_000;
/// So many credentials for its links one account gets in an hour (est.). They have a count of their own: strangers open a link as often as they
/// like, and that must not take the papers away from the devices of the account.
pub(super) const VISITS_IN_AN_HOUR: u32 = 200_000;
/// So many signed heads one account gets in an hour, those of its team log and of all its spaces (est.). A head counts for ten minutes, so
/// the answers of these minutes can have the same one.
const HEADS_IN_AN_HOUR: u32 = 200_000;
/// So many signatures in an hour are more than the largest cluster of today asks for (est.). They are made all the same, because a busy
/// morning is no fault, and the operator hears of it once an hour: a program that somebody has taken over would ask for many.
const MANY_IN_AN_HOUR: u32 = 1_000_000;
/// So many accounts are counted. When there are more, all begin again at zero: the count is a brake and no lock.
const ACCOUNTS_COUNTED: usize = 200_000;

/// For whom something is signed. Each account has so many papers and so many heads in an hour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum For {
    Paper(AccountId),
    /// Somebody who opened a link of the account.
    Visit(AccountId),
    Head(AccountId),
    /// The time, which many devices get in one document.
    Everybody,
}

/// The account has got all that it gets in this hour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TooMany;

/// How many papers each account got in this hour.
struct Papers {
    most: u32,
    since: Instant,
    of: HashMap<AccountId, u32>,
}

/// How many signatures all accounts together got in this hour.
struct All {
    since: Instant,
    signed: u32,
}

/// How much is signed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Much {
    /// As on any day, or more than that and already said in this hour.
    AsUsual,
    /// This signature is the first one above [`MANY_IN_AN_HOUR`].
    MoreThanUsual,
}

impl All {
    fn new() -> All {
        All {
            since: Instant::now(),
            signed: 0,
        }
    }

    fn one_more(&mut self, now: Instant) -> Much {
        if is_over(self.since, now) {
            *self = All {
                since: now,
                signed: 0,
            };
        }
        self.signed = self.signed.saturating_add(1);
        if self.signed == MANY_IN_AN_HOUR {
            Much::MoreThanUsual
        } else {
            Much::AsUsual
        }
    }
}

/// Whether the hour that began at `since` is over.
fn is_over(since: Instant, now: Instant) -> bool {
    now.saturating_duration_since(since) >= Duration::from_secs(60 * 60)
}

impl Papers {
    fn new(most: u32) -> Papers {
        Papers {
            most,
            since: Instant::now(),
            of: HashMap::new(),
        }
    }

    fn one_more(&mut self, account: AccountId, now: Instant) -> Result<(), TooMany> {
        let is_full = self.of.len() >= ACCOUNTS_COUNTED && !self.of.contains_key(&account);
        if is_over(self.since, now) || is_full {
            self.of.clear();
            self.since = now;
        }
        let papers = self.of.entry(account).or_insert(0);
        if *papers >= self.most {
            return Err(TooMany);
        }
        *papers = papers.saturating_add(1);
        Ok(())
    }
}

/// The counts of this hour.
pub(super) struct Counts {
    papers: Mutex<Papers>,
    visits: Mutex<Papers>,
    heads: Mutex<Papers>,
    all: Mutex<All>,
}

impl Counts {
    pub(super) fn new() -> Counts {
        Counts {
            papers: Mutex::new(Papers::new(PAPERS_IN_AN_HOUR)),
            visits: Mutex::new(Papers::new(VISITS_IN_AN_HOUR)),
            heads: Mutex::new(Papers::new(HEADS_IN_AN_HOUR)),
            all: Mutex::new(All::new()),
        }
    }

    /// Counts one signature for `whom`.
    ///
    /// # Errors
    /// The account has got all that it gets in this hour.
    pub(super) fn one_more(&self, whom: For) -> Result<(), TooMany> {
        let now = Instant::now();
        let counted = match whom {
            For::Paper(account) => Some((&self.papers, account)),
            For::Visit(account) => Some((&self.visits, account)),
            For::Head(account) => Some((&self.heads, account)),
            For::Everybody => None,
        };
        if let Some((papers, account)) = counted {
            let mut papers = papers.lock().unwrap_or_else(PoisonError::into_inner);
            papers.one_more(account, now)?;
        }
        let much = {
            let mut all = self.all.lock().unwrap_or_else(PoisonError::into_inner);
            all.one_more(now)
        };
        match much {
            Much::AsUsual => {}
            Much::MoreThanUsual => crate::event!(
                log::Level::Warn,
                "group_keys",
                "this server has signed {MANY_IN_AN_HOUR} papers and heads within one hour, more than it is asked for on a busy day"
            ),
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "counts_test.rs"]
mod tests;
