//! What AzCtl looks at before it asks for the fingerprint: may this entry be skipped, may it be tried again?
//!
//! A skip is safe only when no server has the effect of the entry. If one server applied it and the others pass it over, their states differ
//! from then on, and nobody notices when a device asks the wrong one. So every server that applies the log has to answer, the voters and the
//! learners, and each one has to be stuck at this entry or still before it.
//!
//! A new try is the other way round: it is safe only when no server has passed the entry over, or is about to.
//!
//! Example: the operator skips entry 50, servers 1 and 2 take the word, and server 3 does not answer. An hour later it is back and stuck.
//! AzCtl asks again: servers 1 and 2 have it behind them, so the same skip goes to server 3 alone. A new try would be refused, because
//! server 3 would then have what the others do not have.

use azlin_regbase::{DayStart, LogIndex, VoterId};

use crate::crashloop::Stuck;
use crate::entry::EntryHash;
use crate::skip::{SkipPlace, SkipRecord};

/// What one server said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerReport {
    /// It leaves this entry alone.
    Stuck(Stuck),
    /// It applies entries, and this is the last one it has.
    Running { applied: LogIndex },
    /// It has passed this entry over. That stands in its state.
    PassedOver(Stuck),
    /// The operator's word lies there, and the server passes the entry over when it comes to it.
    SkipWaits(Stuck),
    /// It did not answer.
    NoAnswer,
}

/// The answer to "may entry N be skipped?".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Preflight {
    /// Yes: this is to be signed, and sent to the servers in this order. Those that still stand before the entry come first: one that got no
    /// skip would try the entry when it comes to it, after the others have passed it over. AzCtl stops at the first one that does not
    /// say it has the skip.
    Yes {
        record: SkipRecord,
        order: Vec<VoterId>,
    },
    /// Every server has passed it over or has the word that it will. There is no more to do.
    Done,
    /// These servers have applied it. A skip would split the group. The stuck servers need a snapshot of one of these.
    Applied { by: Vec<VoterId> },
    /// These did not answer, or were not asked. Until they do there is no yes.
    NoAnswer { from: Vec<VoterId> },
    /// The servers name different entries at this number. Their logs differ: that is a graver fault than an entry.
    DifferentEntries { at: Vec<VoterId> },
    /// No server is stuck at this entry.
    NobodyIsStuck,
}

/// The answer to "may the servers try entry N again?".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RetryPreflight {
    /// Yes: these servers are stuck at this entry.
    Yes {
        entry: EntryHash,
        order: Vec<VoterId>,
    },
    /// These have passed it over, or have the word that they will. Only a skip for the others leads on.
    PassedOver { by: Vec<VoterId> },
    /// These did not answer, or were not asked. One of them may have passed it over.
    NoAnswer { from: Vec<VoterId> },
    /// The servers are stuck at different entries with this number.
    DifferentEntries { at: Vec<VoterId> },
    /// No server is stuck at this entry.
    NobodyIsStuck,
}

/// The servers of the group by what they are to one entry.
#[derive(Debug, Default)]
struct Sorted {
    /// They have its effect.
    applied: Vec<VoterId>,
    silent: Vec<VoterId>,
    /// They come to it later.
    before: Vec<VoterId>,
    stuck: Vec<(VoterId, EntryHash)>,
    /// They have passed it over, or have the word that they will.
    skipped: Vec<(VoterId, EntryHash)>,
}

impl Sorted {
    fn of(index: LogIndex, servers: &[VoterId], reports: &[(VoterId, ServerReport)]) -> Sorted {
        let mut all = Sorted::default();
        for server in servers {
            let said: Vec<ServerReport> = reports
                .iter()
                .filter(|(from, _)| from == server)
                .map(|(_, report)| *report)
                .collect();
            // one server with two answers has none that counts
            let report = match said.as_slice() {
                [one] => *one,
                _ => ServerReport::NoAnswer,
            };
            match report {
                ServerReport::NoAnswer => all.silent.push(*server),
                ServerReport::Running { applied } if applied >= index => all.applied.push(*server),
                ServerReport::Running { .. } => all.before.push(*server),
                ServerReport::Stuck(at) if at.index > index => all.applied.push(*server),
                ServerReport::Stuck(at) if at.index < index => all.before.push(*server),
                ServerReport::Stuck(at) => all.stuck.push((*server, at.entry)),
                ServerReport::PassedOver(at) | ServerReport::SkipWaits(at) if at.index == index => {
                    all.skipped.push((*server, at.entry));
                }
                // a word about another entry says nothing about this one
                ServerReport::PassedOver(_) | ServerReport::SkipWaits(_) => {
                    all.silent.push(*server);
                }
            }
        }
        all
    }
}

/// The one entry that these servers name.
enum OneEntry {
    One(EntryHash),
    Several,
    NoServer,
}

impl OneEntry {
    fn of<'a>(named: impl Iterator<Item = &'a (VoterId, EntryHash)>) -> OneEntry {
        named.fold(OneEntry::NoServer, |so_far, (_, entry)| match so_far {
            OneEntry::NoServer => OneEntry::One(*entry),
            OneEntry::One(known) if known == *entry => OneEntry::One(known),
            OneEntry::One(_) | OneEntry::Several => OneEntry::Several,
        })
    }
}

fn numbers(named: &[(VoterId, EntryHash)]) -> impl Iterator<Item = VoterId> + '_ {
    named.iter().map(|(server, _)| *server)
}

/// Looks at the reports of all `servers` that apply the log of the group.
///
/// Caller: `azctl meta skip`.
#[must_use]
pub fn skip_preflight(
    place: SkipPlace,
    index: LogIndex,
    day: DayStart,
    servers: &[VoterId],
    reports: &[(VoterId, ServerReport)],
) -> Preflight {
    let all = Sorted::of(index, servers, reports);
    if !all.applied.is_empty() {
        return Preflight::Applied { by: all.applied };
    }
    if !all.silent.is_empty() {
        return Preflight::NoAnswer { from: all.silent };
    }
    let entry = match OneEntry::of(all.stuck.iter().chain(&all.skipped)) {
        OneEntry::One(entry) => entry,
        OneEntry::NoServer => return Preflight::NobodyIsStuck,
        OneEntry::Several => {
            let at = servers.iter().copied().filter(|server| {
                numbers(&all.stuck)
                    .chain(numbers(&all.skipped))
                    .any(|named| named == *server)
            });
            return Preflight::DifferentEntries { at: at.collect() };
        }
    };
    if all.before.is_empty() && all.stuck.is_empty() {
        return Preflight::Done;
    }
    Preflight::Yes {
        record: SkipRecord {
            place,
            index,
            entry,
            day,
        },
        order: all
            .before
            .iter()
            .copied()
            .chain(numbers(&all.stuck))
            .collect(),
    }
}

/// Looks whether the servers that are stuck at entry `index` may try it again. A server that has applied it is no hindrance: the others then
/// get the same state as it has.
///
/// Caller: `azctl meta retry`.
#[must_use]
pub fn retry_preflight(
    index: LogIndex,
    servers: &[VoterId],
    reports: &[(VoterId, ServerReport)],
) -> RetryPreflight {
    let all = Sorted::of(index, servers, reports);
    if !all.skipped.is_empty() {
        let by = numbers(&all.skipped).collect();
        return RetryPreflight::PassedOver { by };
    }
    if !all.silent.is_empty() {
        return RetryPreflight::NoAnswer { from: all.silent };
    }
    let order = numbers(&all.stuck).collect();
    match OneEntry::of(all.stuck.iter()) {
        OneEntry::One(entry) => RetryPreflight::Yes { entry, order },
        OneEntry::Several => RetryPreflight::DifferentEntries { at: order },
        OneEntry::NoServer => RetryPreflight::NobodyIsStuck,
    }
}

#[cfg(test)]
#[path = "preflight_test.rs"]
mod tests;
