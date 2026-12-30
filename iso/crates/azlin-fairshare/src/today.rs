//! What each public link has given out today.
//!
//! A plan says how much one public link may give out in a day. `azlin_links` decides with it (`ResolveCtx::served_today`
//! and `admit_bytes`); it wants to know the number, and this is where the node counts it. It is kept in memory only.
//!
//! The table has an end, and one customer with very many links must not reach it for the others. So each account has a
//! number of links that are counted one by one, and all its further links are counted together, as if they were one.

use std::collections::BTreeMap;

use azlin_proto::units::{ByteSize, Clock, Secs, UnixSecs};

const DAY: i64 = 86_400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TodayLimits {
    /// The accounts with a public link that gives out something on one day.
    pub accounts: usize,
    /// The links of one account that are counted one by one.
    pub links_of_an_account: usize,
}

/// There is no place for one more account today. The caller refuses the download and says when to come again; it does
/// not serve bytes that nobody counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the links of too many accounts gave out something today; a new day begins in {again:?}")]
pub struct TodayFull {
    pub again: Secs,
}

#[derive(Debug)]
struct Links<L: Ord> {
    single: BTreeMap<L, ByteSize>,
    /// All links beyond the number that is counted one by one.
    together: ByteSize,
}

/// `A` is the account that shares, `L` its link.
#[derive(Debug)]
pub struct ServedToday<A: Ord, L: Ord> {
    limits: TodayLimits,
    day: i64,
    accounts: BTreeMap<A, Links<L>>,
}

impl<A: Ord, L: Ord> ServedToday<A, L> {
    #[must_use]
    pub const fn new(limits: TodayLimits) -> ServedToday<A, L> {
        ServedToday {
            limits,
            day: i64::MIN,
            accounts: BTreeMap::new(),
        }
    }

    /// Counts `bytes` and answers with the sum of the day.
    pub fn count<C: Clock>(
        &mut self,
        account: A,
        link: L,
        bytes: ByteSize,
        now: UnixSecs<C>,
    ) -> Result<ByteSize, TodayFull> {
        let day = now.get().div_euclid(DAY);
        // a clock that went back gives nobody a new day
        if day > self.day {
            self.day = day;
            self.accounts.clear();
        }
        if !self.accounts.contains_key(&account) && self.accounts.len() >= self.limits.accounts {
            let left = DAY - now.get().rem_euclid(DAY);
            return Err(TodayFull {
                again: Secs::new(left.unsigned_abs()),
            });
        }
        let links = self.accounts.entry(account).or_insert_with(|| Links {
            single: BTreeMap::new(),
            together: ByteSize::ZERO,
        });
        let sum = links.sum_of(link, self.limits.links_of_an_account);
        *sum = sum.saturating_add(bytes);
        Ok(*sum)
    }

    /// What the link has given out today. For a link that is counted together with others it is what they gave out
    /// together.
    #[must_use]
    pub fn served<C: Clock>(&self, account: &A, link: &L, now: UnixSecs<C>) -> ByteSize {
        if now.get().div_euclid(DAY) > self.day {
            return ByteSize::ZERO;
        }
        let Some(links) = self.accounts.get(account) else {
            return ByteSize::ZERO;
        };
        match links.single.get(link) {
            Some(sum) => *sum,
            None if links.single.len() < self.limits.links_of_an_account => ByteSize::ZERO,
            None => links.together,
        }
    }
}

impl<L: Ord> Links<L> {
    fn sum_of(&mut self, link: L, most: usize) -> &mut ByteSize {
        if self.single.len() >= most && !self.single.contains_key(&link) {
            return &mut self.together;
        }
        self.single.entry(link).or_insert(ByteSize::ZERO)
    }
}

#[cfg(test)]
#[path = "today_test.rs"]
mod tests;
