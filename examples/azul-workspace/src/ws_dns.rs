//! The lines of a domain as the Names page and the Advanced page show them: one row per line with
//! its state in words and its level, and the texts to copy (one row, all rows, the zone file).
//! Plain functions of the core crate's `Expected`: no widgets, no DNS.

use azul_workspace_core::{
    checks::Level,
    dns_records::{self, Expected, Need, State},
};

/// One row of the table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) name: String,
    /// `A`, `MX`, `TXT`, ...
    pub(crate) kind: &'static str,
    /// The value as a provider's form wants it (an MX line shows its priority in front).
    pub(crate) value: String,
    pub(crate) ttl: u32,
    pub(crate) level: Level,
    /// The key of the state in words.
    pub(crate) state: &'static str,
    /// What DNS held instead, for a line that needs a change.
    pub(crate) found: Option<String>,
    pub(crate) need: Need,
}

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

/// The rows of `records`, in their order.
#[must_use]
pub(crate) fn rows(records: &[Expected]) -> Vec<Row> {
    records
        .iter()
        .map(|r| {
            let (level, state) = judge(r.need, &r.state);
            Row {
                name: r.name.clone(),
                kind: r.kind.label(),
                value: r.value.clone(),
                ttl: r.ttl,
                level,
                state,
                found: match &r.state {
                    State::Wrong(found) => Some(found.clone()),
                    _ => None,
                },
                need: r.need,
            }
        })
        .collect()
}

/// One row as plain text: name, type, time to live and value, tab between.
#[must_use]
pub(crate) fn row_text(record: &Expected) -> String {
    format!("{}\t{}\t{}\t{}", record.name, record.kind.label(), record.ttl, record.value)
}

/// Every row as a plain table: one line each.
#[must_use]
pub(crate) fn table_text(records: &[Expected]) -> String {
    records.iter().map(row_text).collect::<Vec<_>>().join("\n")
}

/// The lines as a zone file: the origin and the default time to live first, then one line per record.
#[must_use]
pub(crate) fn zone_file(domain: &str, records: &[Expected]) -> String {
    format!("$ORIGIN {domain}.\n$TTL 3600\n{}", dns_records::zone_text(records))
}

/// How many lines are right, and how many there are.
#[must_use]
pub(crate) fn tally(records: &[Expected]) -> (usize, usize) {
    (records.iter().filter(|r| r.state == State::Found).count(), records.len())
}

/// The three lines that must be green before mail works: the address of the mail host, MX and SPF.
#[must_use]
pub(crate) fn required_ready(records: &[Expected]) -> bool {
    dns_records::required_ready(records)
}

#[cfg(test)]
#[path = "ws_dns_test.rs"]
mod ws_dns_test;
