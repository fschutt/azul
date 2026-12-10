//! The DMARC aggregate reports (RFC 7489, appendix C). The big mailbox providers send one a day to
//! the `rua` address of the DMARC record (`postmaster@<domain>`, a mailbox on the server). Each
//! report says which addresses sent mail as the domain, how many messages, and whether DKIM and SPF
//! passed. This module reads the XML and sums it up by sending address.
//!
//! What is here: the reader of one report ([`parse_report`]), the sum ([`summarise`]) and the
//! findings ([`findings`]). What is not here: taking the reports out of the server. Stalwart reads
//! the reports itself and keeps them as objects; [`crate::rep_dmarc_server`] asks for them over SSH
//! and gives the reports of this module.
//!
//! The reader is a plain scanner, not an XML parser: it follows no entity, no DOCTYPE and no
//! include, so a report cannot make it read a file or grow. A report over [`MAX_REPORT_BYTES`] or
//! with over [`MAX_ROWS`] rows is cut with a diagnostic, never refused whole.

use std::collections::BTreeMap;

use crate::{
    checks::{Check, Level},
    limits::{cap_text, Limits},
    words::{Outcome, Words},
};

/// The longest report read. A day of a big sender is a few hundred kilobytes.
pub const MAX_REPORT_BYTES: usize = 1 << 20;
/// The most rows of one report that are read.
pub const MAX_ROWS: usize = 5000;
/// The most sending addresses a sum keeps.
pub const MAX_SOURCES: usize = 200;
/// The most failing sources named in the findings.
pub const MAX_NAMED: usize = 3;
/// The share of messages that pass below which the findings warn.
pub const GOOD_SHARE: f64 = 0.98;

/// One row of a report: one sending address, one result, a number of messages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub source_ip: String,
    pub count: u64,
    pub dkim_pass: bool,
    pub spf_pass: bool,
    /// What the receiver did: `none`, `quarantine`, `reject`.
    pub disposition: String,
}

impl Row {
    /// DMARC passes when DKIM or SPF passes and lines up with the domain.
    #[must_use]
    pub fn passes(&self) -> bool {
        self.dkim_pass || self.spf_pass
    }
}

/// One report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    /// Who sent it (`google.com`).
    pub reporter: String,
    pub id: String,
    /// The first and the last second of the day it covers.
    pub begin: i64,
    pub end: i64,
    /// The domain it is about.
    pub domain: String,
    pub rows: Vec<Row>,
    /// Rows were left out (a report over the limits).
    pub cut: bool,
}

/// The text between `<name>` and `</name>`, the first time it is there. The start tag may carry
/// attributes.
fn tag<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}");
    let mut from = 0;
    while let Some(at) = text[from..].find(&open) {
        let start = from + at + open.len();
        match text[start..].chars().next() {
            Some('>') => {
                let body = start + 1;
                let end = text[body..].find(&format!("</{name}>"))?;
                return Some(&text[body..body + end]);
            }
            Some(c) if c.is_whitespace() => {
                let close = text[start..].find('>')? + start;
                if text[..close].ends_with('/') {
                    return Some("");
                }
                let body = close + 1;
                let end = text[body..].find(&format!("</{name}>"))?;
                return Some(&text[body..body + end]);
            }
            _ => from = start,
        }
    }
    None
}

/// The text of `name`, trimmed, with the five entities every XML has and nothing else.
fn text_of(text: &str, name: &str, max: usize) -> String {
    let raw = tag(text, name).unwrap_or_default().trim();
    let raw = raw.strip_prefix("<![CDATA[").and_then(|r| r.strip_suffix("]]>")).unwrap_or(raw);
    let decoded = raw.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&");
    cap_text(&decoded, max, "dmarc-report").0
}

fn number(text: &str) -> Option<u64> {
    text.trim().parse().ok()
}

/// The report in `xml`.
///
/// # Errors
///
/// `azworkspace-rep-dmarc-unreadable` when the text has no `<feedback>` element, or no record in it.
pub fn parse_report(xml: &str, limits: &Limits) -> Outcome<Report> {
    let (xml, mut cut) = if xml.len() > MAX_REPORT_BYTES {
        let mut at = MAX_REPORT_BYTES;
        while !xml.is_char_boundary(at) {
            at -= 1;
        }
        (&xml[..at], true)
    } else {
        (xml, false)
    };
    let Some(feedback) = tag(xml, "feedback") else {
        return Err(Words::new("azworkspace-rep-dmarc-unreadable"));
    };
    let meta = tag(feedback, "report_metadata").unwrap_or_default();
    let range = tag(meta, "date_range").unwrap_or_default();
    let published = tag(feedback, "policy_published").unwrap_or_default();
    let mut rows = Vec::new();
    let mut rest = feedback;
    let mut records = 0;
    while let Some(at) = rest.find("<record>") {
        let body_start = at + "<record>".len();
        let Some(len) = rest[body_start..].find("</record>") else { break };
        let record = &rest[body_start..body_start + len];
        rest = &rest[body_start + len + "</record>".len()..];
        records += 1;
        if rows.len() >= MAX_ROWS {
            cut = true;
            continue;
        }
        let row = tag(record, "row").unwrap_or_default();
        let evaluated = tag(row, "policy_evaluated").unwrap_or_default();
        let ip = text_of(row, "source_ip", limits.address_chars);
        if ip.parse::<std::net::IpAddr>().is_err() {
            continue;
        }
        rows.push(Row {
            source_ip: ip,
            count: number(&text_of(row, "count", 20)).unwrap_or(1),
            dkim_pass: text_of(evaluated, "dkim", 16).eq_ignore_ascii_case("pass"),
            spf_pass: text_of(evaluated, "spf", 16).eq_ignore_ascii_case("pass"),
            disposition: text_of(evaluated, "disposition", 16),
        });
    }
    if records == 0 {
        return Err(Words::new("azworkspace-rep-dmarc-unreadable"));
    }
    Ok(Report {
        reporter: text_of(meta, "org_name", limits.name_chars),
        id: text_of(meta, "report_id", limits.name_chars),
        begin: text_of(range, "begin", 20).parse().unwrap_or(0),
        end: text_of(range, "end", 20).parse().unwrap_or(0),
        domain: text_of(published, "domain", limits.domain_chars),
        rows,
        cut,
    })
}

/// What one sending address did over the reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceStat {
    pub ip: String,
    pub messages: u64,
    pub passed: u64,
}

impl SourceStat {
    /// The share of messages that passed, 0 to 1.
    #[must_use]
    pub fn share(&self) -> f64 {
        if self.messages == 0 {
            1.0
        } else {
            self.passed as f64 / self.messages as f64
        }
    }
}

/// The sum of a number of reports.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub reports: usize,
    pub messages: u64,
    pub passed: u64,
    /// The most messages first, at most [`MAX_SOURCES`].
    pub sources: Vec<SourceStat>,
}

impl Summary {
    /// The share of all messages that passed, 0 to 1; 1 for no messages.
    #[must_use]
    pub fn share(&self) -> f64 {
        if self.messages == 0 {
            1.0
        } else {
            self.passed as f64 / self.messages as f64
        }
    }
}

/// Sums reports by sending address.
#[must_use]
pub fn summarise(reports: &[Report]) -> Summary {
    let mut by_ip: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
    let mut summary = Summary { reports: reports.len(), ..Summary::default() };
    for row in reports.iter().flat_map(|r| &r.rows) {
        let entry = by_ip.entry(row.source_ip.as_str()).or_default();
        entry.0 = entry.0.saturating_add(row.count);
        summary.messages = summary.messages.saturating_add(row.count);
        if row.passes() {
            entry.1 = entry.1.saturating_add(row.count);
            summary.passed = summary.passed.saturating_add(row.count);
        }
    }
    let mut sources: Vec<SourceStat> = by_ip.into_iter().map(|(ip, (messages, passed))| SourceStat { ip: ip.to_string(), messages, passed }).collect();
    sources.sort_by(|a, b| b.messages.cmp(&a.messages).then_with(|| a.ip.cmp(&b.ip)));
    sources.truncate(MAX_SOURCES);
    summary.sources = sources;
    summary
}

/// The findings of a sum. `own_ips` are the addresses of the server (and the relay, when there is
/// one): a failing message from one of them is the owner's to fix, one from another address is
/// someone else sending as the domain, or a forwarder.
#[must_use]
pub fn findings(summary: &Summary, own_ips: &[String]) -> Vec<Check> {
    if summary.messages == 0 {
        return vec![Check::new("rep-dmarc-reports", Level::Ok, Words::new("azworkspace-rep-dmarc-none-yet"))];
    }
    let percent = format!("{:.0}", summary.share() * 100.0);
    let mut out = Vec::new();
    if summary.share() >= GOOD_SHARE {
        out.push(Check::new(
            "rep-dmarc-reports",
            Level::Ok,
            Words::new("azworkspace-rep-dmarc-good").arg("percent", &percent).arg("messages", summary.messages).arg("reports", summary.reports),
        ));
    } else {
        out.push(Check::new(
            "rep-dmarc-reports",
            Level::Warn,
            Words::new("azworkspace-rep-dmarc-some-fail").arg("percent", &percent).arg("messages", summary.messages).arg("reports", summary.reports),
        ));
    }
    for source in summary.sources.iter().filter(|s| s.share() < GOOD_SHARE).take(MAX_NAMED) {
        let own = own_ips.iter().any(|ip| ip.trim().eq_ignore_ascii_case(&source.ip));
        let key = if own { "azworkspace-rep-dmarc-own-fails" } else { "azworkspace-rep-dmarc-other-fails" };
        out.push(Check::new(
            &format!("rep-dmarc-source-{}", source.ip),
            Level::Warn,
            Words::new(key).arg("ip", &source.ip).arg("failed", source.messages - source.passed).arg("messages", source.messages),
        ));
    }
    out
}

#[cfg(test)]
#[path = "rep_dmarc_test.rs"]
mod rep_dmarc_test;
