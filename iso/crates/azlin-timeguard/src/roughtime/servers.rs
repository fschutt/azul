//! The list of time servers: who they are, and who runs them.
//!
//! What counts is the operator. Five servers of one company are one opinion, so a list needs three different operators, and
//! [`ServerList::pick`] takes a second server of an operator only when every operator has been taken once.
//!
//! The list comes with the program, and the map of the cluster, which the operator signs, can name another one. This module reads no file
//! and looks up no address; the address is a text that the network code of the server understands.

use azlin_regbase::SmallText;

use super::request::ServerKey;
use crate::sources::{OperatorId, SourceId};

/// The longest list.
pub const MAX_SERVERS: usize = 32;

/// A list has servers of so many operators at least (planning/architecture.md section 2.4, RFC 10049 section 8.1).
pub const MIN_OPERATORS: usize = 3;

/// One time server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerEntry {
    /// Its number in the list, for the status page.
    pub source: SourceId,
    /// Who runs it.
    pub operator: OperatorId,
    /// Its long-term key.
    pub key: ServerKey,
    /// Where it is, such as `roughtime.example.com:5319`.
    pub address: SmallText,
}

/// Why a list was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ListFault {
    /// More than [`MAX_SERVERS`].
    #[error("a list of {0} time servers is too long")]
    TooLong(usize),
    /// Two entries have the same number or the same key. One server would then count twice.
    #[error("time server {} is listed twice", .0.get())]
    Twice(SourceId),
    /// An entry without an address.
    #[error("time server {} has no address", .0.get())]
    NoAddress(SourceId),
    /// Fewer than [`MIN_OPERATORS`].
    #[error("{0} operators of time servers are too few")]
    TooFewOperators(usize),
}

/// A list that was checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerList {
    entries: Vec<ServerEntry>,
}

/// The different operators, in the order of their first server.
fn operators<'a>(entries: impl Iterator<Item = &'a ServerEntry>) -> Vec<OperatorId> {
    let mut seen = Vec::new();
    for entry in entries {
        if !seen.contains(&entry.operator) {
            seen.push(entry.operator);
        }
    }
    seen
}

impl ServerList {
    /// Checks a list.
    pub fn new(entries: Vec<ServerEntry>) -> Result<ServerList, ListFault> {
        if entries.len() > MAX_SERVERS {
            return Err(ListFault::TooLong(entries.len()));
        }
        for (at, entry) in entries.iter().enumerate() {
            if entry.address.is_empty() {
                return Err(ListFault::NoAddress(entry.source));
            }
            if entries
                .iter()
                .take(at)
                .any(|other| other.source == entry.source || other.key == entry.key)
            {
                return Err(ListFault::Twice(entry.source));
            }
        }
        match operators(entries.iter()).len() {
            too_few if too_few < MIN_OPERATORS => Err(ListFault::TooFewOperators(too_few)),
            _ => Ok(ServerList { entries }),
        }
    }

    /// How many different operators the list has.
    #[must_use]
    pub fn operators(&self) -> usize {
        operators(self.entries.iter()).len()
    }

    /// Servers for one round, at least [`MIN_OPERATORS`] of them. `random` is a number that was just drawn: it decides which operators
    /// come first and which of their servers is asked. The first servers are all of different operators.
    #[must_use]
    pub fn pick(&self, random: u64, count: usize) -> Vec<ServerEntry> {
        let mut dice = Shuffle(random);
        let mut order: Vec<&ServerEntry> = self.entries.iter().collect();
        for last in (1..order.len()).rev() {
            order.swap(last, dice.below(last + 1));
        }
        let mut picked: Vec<ServerEntry> = Vec::new();
        while picked.len() < order.len() {
            // One server of each operator, then a second one of each, and so on.
            let mut this_time: Vec<OperatorId> = Vec::new();
            for entry in &order {
                if !this_time.contains(&entry.operator)
                    && !picked.iter().any(|taken| taken.source == entry.source)
                {
                    this_time.push(entry.operator);
                    picked.push((*entry).clone());
                }
            }
        }
        picked.truncate(count.max(MIN_OPERATORS));
        picked
    }
}

/// Turns one random number into an order (the generator `splitmix64`). The order is no secret.
struct Shuffle(u64);

impl Shuffle {
    /// A number below `end`.
    fn below(&mut self, end: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^= mixed >> 31;
        let end = u64::try_from(end).unwrap_or(u64::MAX).max(1);
        usize::try_from(mixed % end).unwrap_or(0)
    }
}

#[cfg(test)]
#[path = "servers_test.rs"]
mod servers_test;
