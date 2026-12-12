//! The DMARC reports that the mail server has read itself (WS-30d).
//!
//! The big mailbox providers send one aggregate report a day to the `rua` address of the DMARC
//! record, `postmaster@<domain>`. Stalwart watches that address (the setting `inboundReportAddresses`
//! of the singleton `ReportSettings` holds `postmaster@*` by default), reads the report, unpacks a
//! `gzip` or `zip` attachment and keeps it as an object `DmarcExternalReport` for the time of
//! `holdMtaReportsFor` (30 days by default). So the app does not need the password of a mailbox, a
//! mail client or an unpacker: it asks the server for those objects over the same SSH call as the
//! rest of the look, and reads the JSON of the tool.
//!
//! What is read: the objects of the reference page `DmarcExternalReport`: the `report` with
//! `orgName`, `reportId`, `dateRangeStart`, `dateRangeEnd`, `policyDomain` and the `records`, each
//! with `sourceIp`, `count`, `evaluatedDisposition`, `evaluatedDkim` and `evaluatedSpf`.
//!
//! Seen on a real Stalwart 1.2.4 (the program `azworkspace-vmrelay`, case 6):
//!
//! - `stalwart-cli get DmarcExternalReport <id> --json` prints the object with its `id` last, and the
//!   `report` inside it. The rows are NOT a JSON array but an object whose keys are the places
//!   (`"records":{"0":{...}}`). The reader takes both.
//! - `stalwart-cli query DmarcExternalReport --where domain=...` is refused (`unsupportedFilter`), so
//!   the script asks for all the ids and the reader keeps the reports of the domain. The tool lists
//!   the newest report first, and the script takes the first ones; the program checks that order.
//! - Without a mailbox of that name the server refuses the report with 550: the install makes
//!   `postmaster@` for that reason ([`crate::stalwart_plan::POSTMASTER`]).
//!
//! A block that is not JSON, or has no report, is counted as unreadable and never turned into
//! numbers. The script holds no secret and names nothing but the tool. The result is the reports of
//! [`crate::rep_dmarc`], so its sum and its findings work unchanged.

use serde_json::Value;

use crate::{
    limits::{cap_text, Limits},
    rep_dmarc::{Report, Row, MAX_REPORT_BYTES, MAX_ROWS},
    stalwart_plan::{values, CLI_FUNCTION},
    timing::days_from_civil,
};

/// The most reports read in one look.
pub const MAX_REPORTS: usize = 60;

/// The line before a report in the answer of [`dmarc_script`].
pub const BEGIN: &str = "AZ-DMARC-BEGIN";
/// The line after a report.
pub const END: &str = "AZ-DMARC-END";

/// What one look at the reports of the server gave.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Read {
    /// The server answered the question: the tool ran and the list came back (it may be empty). When
    /// it is false there is nothing to say about the reports, not even "none yet".
    pub asked: bool,
    /// The reports about the domain, newest information first as the server gave them.
    pub reports: Vec<Report>,
    /// The answers that could not be read.
    pub unreadable: usize,
}

fn domain_ok(domain: &str) -> bool {
    !domain.is_empty() && domain.len() <= 253 && domain.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
}

/// The script that prints the newest reports of the server (the tool lists them newest first), each between `AZ-DMARC-BEGIN` and
/// `AZ-DMARC-END`, after `AZ-DMARC-QUERY=ok` (or `AZ-DMARC-QUERY=failed` when the tool did not run).
/// The tool cannot ask for one domain, so [`parse_reports`] keeps the ones of `domain`. `None` for a
/// name that is no domain name.
#[must_use]
pub fn dmarc_script(domain: &str) -> Option<String> {
    if !domain_ok(domain) {
        return None;
    }
    Some(format!(
        "if [ \"$(id -u)\" = 0 ]; then SUDO=''; else SUDO='sudo -n'; fi\n\
         {CLI_FUNCTION}\
         if IDS=$(cli query DmarcExternalReport --json --fields id 2>/dev/null); then\n\
         \x20 echo AZ-DMARC-QUERY=ok\n\
         \x20 for ID in $(printf '%s\\n' \"$IDS\" | grep -o '\"id\" *: *\"[A-Za-z0-9]*\"' | sed 's/^.*: *\"//; s/\"$//' | head -n {MAX_REPORTS}); do\n\
         \x20   echo {BEGIN}\n\
         \x20   cli get DmarcExternalReport \"$ID\" --json 2>/dev/null || cli get DmarcExternalReport \"$ID\" 2>/dev/null || true\n\
         \x20   echo\n\
         \x20   echo {END}\n\
         \x20 done\n\
         else\n\
         \x20 echo AZ-DMARC-QUERY=failed\n\
         fi\n",
    ))
}

fn normalise(domain: &str) -> String {
    domain.trim().trim_end_matches('.').to_ascii_lowercase()
}

fn text_of(value: &Value, key: &str, max: usize) -> String {
    let text = value.get(key).and_then(Value::as_str).unwrap_or_default().trim();
    cap_text(text, max, "dmarc-report").0
}

/// A number the tool may print as a number or as a text.
fn number_of(value: Option<&Value>) -> Option<u64> {
    match value? {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// Seconds since 1970 of `2026-12-08T00:00:00Z` (a zone or a fraction after the seconds is left
/// out: the reports are in UTC), or of a number.
fn time_of(value: Option<&Value>) -> i64 {
    match value {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
        Some(Value::String(s)) => epoch_of(s).unwrap_or(0),
        _ => 0,
    }
}

fn epoch_of(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() < 19 || bytes[4] != b'-' || bytes[7] != b'-' || !matches!(bytes[10], b'T' | b' ') || bytes[13] != b':' || bytes[16] != b':' {
        return None;
    }
    let part = |from: usize, len: usize| -> Option<i64> {
        let digits = text.get(from..from + len)?;
        digits.bytes().all(|b| b.is_ascii_digit()).then(|| digits.parse().ok()).flatten()
    };
    let (year, month, day, hour, minute, second) = (part(0, 4)?, part(5, 2)?, part(8, 2)?, part(11, 2)?, part(14, 2)?, part(17, 2)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second)
}

/// The `report` object of what the tool printed: the object itself, the object with its `id`, or a list.
fn report_object(value: &Value) -> Option<&Value> {
    let found = value.get("report").or_else(|| value.get("list").and_then(|l| l.get(0)).and_then(|o| o.get("report"))).or_else(|| value.get("records").map(|_| value))?;
    found.is_object().then_some(found)
}

/// The items of a list as the tool prints it: a JSON array, or an object whose keys are the places
/// (`{"0": {...}, "1": {...}}`), which is how Stalwart 1.2.4 prints the rows of a report. The places
/// are read as numbers, so that `10` comes after `9`.
fn items_of(value: Option<&Value>) -> Vec<&Value> {
    match value {
        Some(Value::Array(items)) => items.iter().collect(),
        Some(Value::Object(map)) => {
            let mut keyed: Vec<(u64, &Value)> = map.iter().map(|(place, item)| (place.parse().unwrap_or(u64::MAX), item)).collect();
            keyed.sort_by_key(|(place, _)| *place);
            keyed.into_iter().map(|(_, item)| item).collect()
        }
        _ => Vec::new(),
    }
}

fn passes(value: Option<&Value>) -> bool {
    value.and_then(Value::as_str).is_some_and(|s| s.trim().eq_ignore_ascii_case("pass"))
}

fn report_of_block(block: &str, limits: &Limits) -> Option<Report> {
    let (start, end) = (block.find('{')?, block.rfind('}')?);
    if end < start || end - start > MAX_REPORT_BYTES {
        return None;
    }
    let value: Value = serde_json::from_str(&block[start..=end]).ok()?;
    let report = report_object(&value)?;
    let id = text_of(report, "reportId", limits.name_chars);
    let domain = text_of(report, "policyDomain", limits.domain_chars);
    if id.is_empty() || domain.is_empty() {
        return None;
    }
    let records = items_of(report.get("records"));
    let rows = records
        .iter()
        .take(MAX_ROWS)
        .filter_map(|record| {
            let source_ip = text_of(record, "sourceIp", limits.name_chars);
            if source_ip.is_empty() {
                return None;
            }
            let disposition = text_of(record, "evaluatedDisposition", 16).to_ascii_lowercase();
            Some(Row {
                source_ip,
                count: number_of(record.get("count")).unwrap_or(0),
                dkim_pass: passes(record.get("evaluatedDkim")),
                spf_pass: passes(record.get("evaluatedSpf")),
                disposition: if disposition.is_empty() { "none".to_string() } else { disposition },
            })
        })
        .collect();
    Some(Report {
        reporter: text_of(report, "orgName", limits.domain_chars),
        id,
        begin: time_of(report.get("dateRangeStart")),
        end: time_of(report.get("dateRangeEnd")),
        domain,
        rows,
        cut: records.len() > MAX_ROWS,
    })
}

/// The reports about `domain` in the answer of [`dmarc_script`]. A report about another domain, a
/// second copy of a report and a row without a sending address are left out.
#[must_use]
pub fn parse_reports(stdout: &str, domain: &str, limits: &Limits) -> Read {
    let asked = values(stdout, "AZ-DMARC-QUERY", 16).first().is_some_and(|v| *v == "ok");
    let mut read = Read { asked, ..Read::default() };
    if !asked {
        return read;
    }
    let wanted = normalise(domain);
    let mut rest = stdout;
    let mut seen = 0;
    while let Some(start) = rest.find(BEGIN) {
        let after = &rest[start + BEGIN.len()..];
        let Some(end) = after.find(END) else { break };
        let block = &after[..end];
        rest = &after[end + END.len()..];
        seen += 1;
        if seen > MAX_REPORTS {
            break;
        }
        match report_of_block(block, limits) {
            None => read.unreadable += 1,
            Some(report) => {
                let again = read.reports.iter().any(|r| r.id == report.id && r.reporter == report.reporter);
                if normalise(&report.domain) == wanted && !again {
                    read.reports.push(report);
                }
            }
        }
    }
    read
}

#[cfg(test)]
#[path = "rep_dmarc_server_test.rs"]
mod rep_dmarc_server_test;

#[cfg(test)]
#[path = "rep_dmarc_real_test.rs"]
mod rep_dmarc_real_test;
