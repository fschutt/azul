//! The journal of deletions (planning/architecture.md section 5.17 step 5, storage protocol 8.10).
//!
//! One line stays for each erased account: its number, the version of its last paper about the payment, and the day. The line has no name,
//! no address and no key.
//!
//! The lines are rows of the registry, so every snapshot has them. They also lie as a file on each server and beside the snapshots off-site,
//! because a snapshot from before the deletion does not have the line. Whoever sets the servers back puts all journals together that he
//! finds ([`Journal::add`]) and writes their lines into the restored registry **before** it answers anybody. That is the whole replay: an
//! account that has a line and rows is [`Standing::SetAside`].
//!
//! Example: Anna's account was erased on Tuesday. On Friday all servers burn, and the only copy is from Monday. In this copy the account is
//! there, with its order that had waited 13 days. The journal has the line from Tuesday, so nobody can open the account in the meantime. The
//! order counts within a day, and the account is erased a second time.
//!
//! A line alone erases no account. It closes it. So a journal that somebody has changed can lock people out, and an operator sees that and
//! takes a good one; but it can destroy no files. Only the order in the team log does that. When the copy is older than the order, the
//! devices of the account send the missing entries again, as after every restore, and the 14 days run once more. Until then it stays closed.
//!
//! # The file
//!
//! ```text
//! "azlin-erased-v1\n"          16 bytes
//! number of lines              8 bytes, the big end first
//! for each line, by account    32 bytes: account 16, version 8, day 8 (its first second since 1970)
//! hash over all of this        48 bytes
//! ```

use std::collections::btree_map::Entry;
use std::collections::BTreeMap;

use azlin_regbase::{AccountId, DayStart, LeaderTime};
use azlin_seams::hash48;
use azlin_teamlog::EntitlementVersion;

use crate::steps::Erasing;

const HEAD: &[u8; 16] = b"azlin-erased-v1\n";
const HASH_DOMAIN: &str = "azlin-erased-journal-v1";
const LINE_LEN: usize = 32;
const HASH_LEN: usize = 48;

/// The line of one erased account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Erased {
    /// The account.
    pub account: AccountId,
    /// The highest version of a paper about its payment.
    pub paper: EntitlementVersion,
    /// The day on which its deletion began.
    pub day: DayStart,
}

/// How a paper about a payment stands to an erased account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paper {
    /// It is from before the deletion. It makes no account.
    Old,
    /// The payments service wrote it afterwards.
    New,
}

impl Erased {
    /// What a paper with this version is to the account.
    ///
    /// Example: the payments service sends all papers of the last month again after a restore. The one for Anna's erased account has the
    /// version that stands here, so no empty account comes out of it.
    #[must_use]
    pub fn paper_is(&self, version: EntitlementVersion) -> Paper {
        if version > self.paper {
            Paper::New
        } else {
            Paper::Old
        }
    }

    /// Two lines of the same account as one: the higher version and the first day.
    fn with(self, other: Erased) -> Erased {
        Erased {
            account: self.account,
            paper: self.paper.max(other.paper),
            day: self.day.min(other.day),
        }
    }
}

/// All lines, for the file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Journal(BTreeMap<AccountId, Erased>);

/// Why a file is no journal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum JournalFault {
    /// It begins with other words, or it was written by a later release.
    #[error("not a journal of deletions, or one of a later release")]
    OtherHead,
    /// It is shorter or longer than its number of lines says.
    #[error("the journal has another length than it says")]
    Length,
    /// Its hash is another one.
    #[error("the journal was changed or damaged")]
    Hash,
    /// A line does not come behind the one before it.
    #[error("line {0} of the journal is not in order")]
    Order(u64),
    /// A day does not begin at midnight.
    #[error("line {0} of the journal has a time that is no day")]
    Day(u64),
}

impl Journal {
    /// Puts a line in. A second one for the same account makes one line of both.
    pub fn add_line(&mut self, line: Erased) {
        match self.0.entry(line.account) {
            Entry::Vacant(place) => {
                place.insert(line);
            }
            Entry::Occupied(mut place) => {
                let both = place.get().with(line);
                place.insert(both);
            }
        }
    }

    /// Puts all lines of another journal in. The order in which journals are put together makes no difference.
    pub fn add(&mut self, other: &Journal) {
        for line in other.lines() {
            self.add_line(*line);
        }
    }

    /// The line of an account.
    #[must_use]
    pub fn line(&self, account: &AccountId) -> Option<&Erased> {
        self.0.get(account)
    }

    /// The lines in the order of their accounts.
    pub fn lines(&self) -> impl Iterator<Item = &Erased> {
        self.0.values()
    }

    /// The bytes of the file. Equal journals have equal bytes.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEAD.len() + 8 + self.0.len() * LINE_LEN + HASH_LEN);
        out.extend_from_slice(HEAD);
        out.extend_from_slice(&(self.0.len() as u64).to_be_bytes());
        for line in self.0.values() {
            out.extend_from_slice(line.account.as_bytes());
            out.extend_from_slice(&line.paper.0.to_be_bytes());
            out.extend_from_slice(&line.day.start().as_secs().to_be_bytes());
        }
        let hash = hash48(HASH_DOMAIN, &[&out]);
        out.extend_from_slice(hash.as_bytes());
        out
    }

    /// Reads a file.
    ///
    /// # Errors
    ///
    /// [`JournalFault`]. A journal with a fault is not used at all: with half of the lines, accounts would come back.
    pub fn from_bytes(bytes: &[u8]) -> Result<Journal, JournalFault> {
        let (text, hash) = bytes
            .split_last_chunk::<HASH_LEN>()
            .ok_or(JournalFault::Length)?;
        let (head, rest) = text.split_first_chunk::<16>().ok_or(JournalFault::Length)?;
        if head != HEAD {
            return Err(JournalFault::OtherHead);
        }
        let (count, lines) = rest.split_first_chunk::<8>().ok_or(JournalFault::Length)?;
        let count = usize::try_from(u64::from_be_bytes(*count)).ok();
        if count.and_then(|count| count.checked_mul(LINE_LEN)) != Some(lines.len()) {
            return Err(JournalFault::Length);
        }
        if hash48(HASH_DOMAIN, &[text]).as_bytes() != hash {
            return Err(JournalFault::Hash);
        }
        let mut all = BTreeMap::new();
        let mut before: Option<AccountId> = None;
        for (number, line) in (1u64..).zip(lines.chunks_exact(LINE_LEN)) {
            let line = read_line(line, number)?;
            if before.is_some_and(|before| before >= line.account) {
                return Err(JournalFault::Order(number));
            }
            before = Some(line.account);
            all.insert(line.account, line);
        }
        Ok(Journal(all))
    }
}

fn read_line(line: &[u8], number: u64) -> Result<Erased, JournalFault> {
    let (account, rest) = line.split_first_chunk::<16>().ok_or(JournalFault::Length)?;
    let (paper, rest) = rest.split_first_chunk::<8>().ok_or(JournalFault::Length)?;
    let day = rest.first_chunk::<8>().ok_or(JournalFault::Length)?;
    let day = LeaderTime::from_secs(u64::from_be_bytes(*day));
    Ok(Erased {
        account: AccountId::from_bytes(*account),
        paper: EntitlementVersion(u64::from_be_bytes(*paper)),
        day: DayStart::from_start(day).ok_or(JournalFault::Day(number))?,
    })
}

/// Whether the registry has a row of the account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum There {
    /// It has.
    Yes,
    /// It has none.
    No,
}

/// What the journal says about an account. The registry asks before it asks anything else about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// The journal does not know it. Whether there is such an account, its row says.
    NotErased,
    /// Its deletion is under way. Only a space with a [`crate::Kept`] row can be read, by those who could read it before. Every write is
    /// refused, except the end of a hold.
    Erasing,
    /// A restored copy from before the deletion has it. It is closed for everybody. It takes one thing: entries of its team log that are
    /// sent again, because the order may be among them.
    SetAside,
    /// It is gone.
    Gone,
}

/// A deletion is under way for an account that has no line in the journal. The rows are damaged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("a deletion is under way, and the journal has no line for it")]
pub struct NoLine;

/// What an account is, by its three rows: its line in the journal, how far its deletion is, and its own row.
///
/// # Errors
///
/// [`NoLine`].
pub fn standing(
    line: Option<&Erased>,
    erasing: Option<&Erasing>,
    row: There,
) -> Result<Standing, NoLine> {
    match (line, erasing, row) {
        (Some(_), Some(_), There::Yes | There::No) => Ok(Standing::Erasing),
        (Some(_), None, There::Yes) => Ok(Standing::SetAside),
        (Some(_), None, There::No) => Ok(Standing::Gone),
        (None, None, There::Yes | There::No) => Ok(Standing::NotErased),
        (None, Some(_), There::Yes | There::No) => Err(NoLine),
    }
}

#[cfg(test)]
#[path = "journal_test.rs"]
mod tests;
