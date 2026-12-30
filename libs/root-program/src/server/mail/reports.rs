//! The reports that other mail servers send about a domain (DMARC, RFC 7489).
//!
//! The large ones send one a day to the address in the DNS record of the domain. The mail server unpacks a report by itself and keeps what it says:
//!
//! ```text
//! { "report": { "orgName": "example.net", "reportId": "17", "policyDomain": "example.org",
//!     "records": { "0": { "sourceIp": "192.0.2.9", "count": 3, "evaluatedDkim": "fail", "evaluatedSpf": "pass" } } } }
//! ```
//!
//! Anybody can send such a report. Only numbers and addresses of it leave this file.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::IpAddr,
};

use azlin_orders::server::Place;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{Administered, MailServer};
use crate::{
    mail::No,
    names::DnsName,
    watch::reputation::{Reports, Sender},
};

/// How many are read, the newest first: about a month of the large mail servers.
const REPORTS_MOST: usize = 60;

#[derive(Deserialize)]
struct Kept {
    report: Report,
}

#[derive(Deserialize)]
struct Report {
    #[serde(rename = "orgName")]
    from: String,
    #[serde(rename = "reportId")]
    id: String,
    #[serde(rename = "policyDomain")]
    domain: String,
    records: Rows,
}

/// Version 1.3.2 writes the places as names: `{"0": {...}, "1": {...}}`.
#[derive(Deserialize)]
#[serde(untagged)]
enum Rows {
    List(Vec<Row>),
    Places(BTreeMap<String, Row>),
}

#[derive(Deserialize)]
struct Row {
    /// A report may leave it out, and then the row says nothing about anybody.
    #[serde(rename = "sourceIp")]
    address: Option<IpAddr>,
    count: u64,
    #[serde(rename = "evaluatedDkim")]
    dkim: Option<String>,
    #[serde(rename = "evaluatedSpf")]
    spf: Option<String>,
}

impl Row {
    /// One of the two is enough.
    fn passed(&self) -> bool {
        [&self.dkim, &self.spf].into_iter().flatten().any(|result| result == "pass")
    }
}

pub(in crate::server) fn reports(server: &dyn MailServer, place: &Place, domain: &DnsName) -> Result<Reports, No> {
    // the mail server has no filter for the domain of a report
    let mut answers = Administered::new(server, place)?.ask(&json!([
        ["x:DmarcExternalReport/query", { "limit": REPORTS_MOST }, "q"],
        ["x:DmarcExternalReport/get", {
            "#ids": { "resultOf": "q", "name": "x:DmarcExternalReport/query", "path": "/ids" },
            "properties": ["report"],
        }, "r"],
    ]))?;
    Ok(sum(answers.list("x:DmarcExternalReport/get", "r")?, domain))
}

fn sum(all: Vec<Value>, domain: &DnsName) -> Reports {
    let mut sum = Reports::default();
    let mut seen = BTreeSet::new();
    let mut senders: BTreeMap<IpAddr, (u64, u64)> = BTreeMap::new();
    for kept in all {
        let Ok(Kept { report }) = serde_json::from_value(kept) else {
            sum.unreadable += 1;
            continue;
        };
        // the same report can come twice
        if !report.domain.trim_end_matches('.').eq_ignore_ascii_case(domain.as_str()) || !seen.insert((report.from, report.id)) {
            continue;
        }
        sum.reports += 1;
        let rows: Vec<Row> = match report.records {
            Rows::List(rows) => rows,
            Rows::Places(places) => places.into_values().collect(),
        };
        for row in rows {
            let Some(address) = row.address else { continue };
            let passed = if row.passed() { row.count } else { 0 };
            let (messages_of, passed_of) = senders.entry(address).or_default();
            for (total, more) in [(&mut sum.messages, row.count), (&mut sum.passed, passed), (messages_of, row.count), (passed_of, passed)] {
                *total = total.saturating_add(more);
            }
        }
    }
    sum.senders = senders.into_iter().map(|(address, (messages, passed))| Sender { address, messages, passed }).collect();
    // the sort keeps the order of the addresses where two sent the same number
    sum.senders.sort_by(|one, other| other.messages.cmp(&one.messages));
    sum.senders.truncate(Reports::SENDERS_MOST);
    sum
}

#[cfg(test)]
#[path = "reports_test.rs"]
mod reports_test;
