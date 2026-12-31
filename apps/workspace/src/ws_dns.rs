//! The lines of a domain as the Names page and the Advanced page show them: how a line stands, in words and as a level, and the texts to copy
//! (one row, all rows, the zone file).
//! Plain functions of the core crate's `Expected`: no widgets, no DNS.

use azworkspace_core::{
    advanced,
    checks::Level,
    dns_records::{Expected, Need, State},
};

/// How a line stands: its level and the key of its words.
#[must_use]
pub(crate) fn judge(need: Need, state: &State) -> (Level, &'static str) {
    match (state, need) {
        (State::Found, _) => (Level::Ok, "azworkspace-row-ok"),
        (State::Waiting, _) => (Level::Warn, "azworkspace-row-waiting"),
        (State::Missing, Need::Required) => (Level::Fail, "azworkspace-row-missing"),
        (State::Missing, Need::Advised) => (Level::Warn, "azworkspace-row-optional"),
        (State::Wrong(_), Need::Required) => (Level::Fail, "azworkspace-row-change"),
        (State::Wrong(_), Need::Advised) => (Level::Warn, "azworkspace-row-change"),
        (State::CouldNotAsk, _) => (Level::Warn, "azworkspace-row-could-not-ask"),
    }
}

/// What DNS held instead, for a line that needs a change.
#[must_use]
pub(crate) fn found(state: &State) -> Option<&str> {
    match state {
        State::Wrong(found) => Some(found),
        State::Found | State::Missing | State::Waiting | State::CouldNotAsk => None,
    }
}

/// One row as plain text: name, type, time to live and value, tab between.
#[must_use]
pub(crate) fn row_text(record: &Expected) -> String {
    format!("{}\t{}\t{}\t{}", record.name, record.kind.label(), record.ttl, record.value)
}

/// "Copy all": every line as a plain table, one record per line (the core crate's text).
#[must_use]
pub(crate) fn table_text(domain: &str, records: &[Expected]) -> String {
    advanced::copy_all_text(domain, records)
}

/// The lines as a BIND zone-file excerpt (the core crate's text, with the strings cut at 255 bytes).
#[must_use]
pub(crate) fn zone_file(domain: &str, records: &[Expected]) -> String {
    advanced::bind_zone(domain, records)
}

/// How many lines are right, and how many there are.
#[must_use]
pub(crate) fn tally(records: &[Expected]) -> (usize, usize) {
    (records.iter().filter(|r| r.state == State::Found).count(), records.len())
}

#[cfg(test)]
#[path = "ws_dns_test.rs"]
mod ws_dns_test;
