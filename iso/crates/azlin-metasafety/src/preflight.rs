//! What AzCtl looks at before it asks for the fingerprint: may this entry be skipped?
//!
//! A skip is safe only when no server has the effect of the entry. If one server applied it and the others pass it over, their states differ
//! from then on, and nobody notices when a device asks the wrong one. So every server that applies the log has to answer, the voters and the
//! learners, and each one has to be stuck at this entry or still before it.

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
    /// These servers have applied it. A skip would split the group. The stuck servers need a snapshot of one of these.
    Applied { by: Vec<VoterId> },
    /// These did not answer, or were not asked. Until they do there is no yes.
    NoAnswer { from: Vec<VoterId> },
    /// The servers are stuck at this number, and at different entries. Their logs differ: that is a graver fault than an entry.
    DifferentEntries { at: Vec<VoterId> },
    /// No server is stuck at this entry.
    NobodyIsStuck,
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
    let mut applied = Vec::new();
    let mut silent = Vec::new();
    let mut before = Vec::new();
    let mut stuck: Vec<(VoterId, EntryHash)> = Vec::new();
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
            ServerReport::NoAnswer => silent.push(*server),
            ServerReport::Running { applied: last } if last >= index => applied.push(*server),
            ServerReport::Running { .. } => before.push(*server),
            ServerReport::Stuck(at) if at.index > index => applied.push(*server),
            ServerReport::Stuck(at) if at.index < index => before.push(*server),
            ServerReport::Stuck(at) => stuck.push((*server, at.entry)),
        }
    }
    if !applied.is_empty() {
        return Preflight::Applied { by: applied };
    }
    if !silent.is_empty() {
        return Preflight::NoAnswer { from: silent };
    }
    let Some((_, entry)) = stuck.first().copied() else {
        return Preflight::NobodyIsStuck;
    };
    if stuck.iter().any(|(_, other)| *other != entry) {
        return Preflight::DifferentEntries {
            at: stuck.iter().map(|(server, _)| *server).collect(),
        };
    }
    let order = before
        .into_iter()
        .chain(stuck.iter().map(|(server, _)| *server))
        .collect();
    Preflight::Yes {
        record: SkipRecord {
            place,
            index,
            entry,
            day,
        },
        order,
    }
}

#[cfg(test)]
#[path = "preflight_test.rs"]
mod tests;
