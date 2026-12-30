//! Is the address of the server, or the domain, on a block list? A block list is a DNS zone: the
//! address `203.0.113.7` is looked up as `7.113.0.203.<zone>`, and an answer in `127.0.0.0/8` means
//! "listed". The check also asks each list its test entry first (RFC 5782): a list that does not
//! answer its own test cannot be asked from here, and that is said, never read as "not listed".
//!
//! Spamhaus answers `127.255.255.254` to a query that came through a big public resolver, and
//! `127.255.255.255` to one that asked too much; neither means "listed" (the Spamhaus pages of
//! 2026-12-09, below). So the check should run from the server, with the resolver of the server, and
//! it is paced: one query a second, at most [`MAX_QUERIES`] a run.
//!
//! The same work is done in two ways with the same rules: [`check`] asks through a [`DnsLookup`]
//! (a test with a name server of its own), and [`questions`] are the names that the mail server asks
//! ([`crate::rep_look`]); [`Asked::judge`] reads its answers.
//!
//! Where it may differ from the real lists: the zones, the return codes of ZEN and DBL and the
//! error codes are from the pages named in [`Dnsbl::facts`]; the other lists are from memory
//! (unverified, said in the table). The free service of Spamhaus is for light, non-commercial use:
//! a company that sends a lot may need their paid service ([`TERMS`]).

use std::net::Ipv4Addr;

use azlin_root::names::DnsName;

use crate::{
    dns::{normalize_name, DnsLookup, Kind},
    limits::Limits,
    mail_relay::Fact,
    server_orders::Seen,
    timing::Pace,
};

/// What a list is asked about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// The address of the server.
    Address,
    /// The domain of the mail.
    Domain,
}

/// One block list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dnsbl {
    /// A short stable id.
    pub id: &'static str,
    /// The name as the list writes it. A proper noun: it is not translated.
    pub name: &'static str,
    pub zone: &'static str,
    pub target: Target,
    /// The list takes IPv4 addresses only.
    pub ipv4_only: bool,
    pub facts: &'static [Fact],
}

/// The words that tell a company about the terms of the free lists.
pub const TERMS: &str = "azworkspace-rep-dnsbl-terms";
/// The most queries one run asks (a test entry and a subject for each list).
pub const MAX_QUERIES: usize = 16;

const SPAMHAUS_RETURN_CODES: &str = "https://www.spamhaus.org/resource-hub/dnsbl/using-our-public-mirrors-check-your-return-codes-now/";

/// The lists, in the order the panel shows them.
pub static DNSBLS: [Dnsbl; 4] = [
    Dnsbl {
        id: "spamhaus-zen",
        name: "Spamhaus ZEN",
        zone: "zen.spamhaus.org",
        target: Target::Address,
        ipv4_only: false,
        facts: &[
            Fact { what: "zone", url: SPAMHAUS_RETURN_CODES, verified: true },
            Fact { what: "codes", url: SPAMHAUS_RETURN_CODES, verified: true },
            Fact { what: "public-resolver-refused", url: SPAMHAUS_RETURN_CODES, verified: true },
        ],
    },
    Dnsbl {
        id: "spamhaus-dbl",
        name: "Spamhaus DBL",
        zone: "dbl.spamhaus.org",
        target: Target::Domain,
        ipv4_only: false,
        facts: &[
            Fact { what: "zone", url: SPAMHAUS_RETURN_CODES, verified: true },
            Fact { what: "codes", url: SPAMHAUS_RETURN_CODES, verified: true },
            Fact { what: "domain-only", url: SPAMHAUS_RETURN_CODES, verified: true },
        ],
    },
    Dnsbl {
        id: "spamcop",
        name: "SpamCop",
        zone: "bl.spamcop.net",
        target: Target::Address,
        ipv4_only: true,
        facts: &[Fact { what: "zone", url: "https://www.spamcop.net/bl.shtml", verified: false }],
    },
    Dnsbl {
        id: "barracuda",
        name: "Barracuda Reputation Block List",
        zone: "b.barracudacentral.org",
        target: Target::Address,
        ipv4_only: true,
        facts: &[Fact { what: "zone", url: "https://www.barracudacentral.org/rbl", verified: false }],
    },
];

/// What one list said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlStatus {
    /// The list answered its test entry and has nothing about the subject.
    Clear,
    /// The subject is listed: the answer, for the page of the list.
    Listed(String),
    /// The list refuses the query (it came through a public resolver, or asked too much). Not "listed".
    Refused,
    /// The answer could not be used: no test answer, an answer outside `127.0.0.0/8`, or a failed query.
    Unclear,
}

/// What one list said about one subject.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlResult {
    pub id: &'static str,
    pub name: &'static str,
    pub target: Target,
    pub status: BlStatus,
}

/// The `in-addr.arpa`-style prefix of an address: `7.113.0.203` for `203.0.113.7`; for IPv6 the 32
/// nibbles reversed. `None` for text that is no address.
#[must_use]
pub fn reversed(ip: &str) -> Option<String> {
    match ip.trim().parse::<std::net::IpAddr>().ok()? {
        std::net::IpAddr::V4(v4) => {
            let o = v4.octets();
            Some(format!("{}.{}.{}.{}", o[3], o[2], o[1], o[0]))
        }
        std::net::IpAddr::V6(v6) => {
            let hex: String = v6.octets().iter().map(|b| format!("{b:02x}")).collect();
            Some(hex.chars().rev().map(String::from).collect::<Vec<_>>().join("."))
        }
    }
}

/// The name to ask `list` about `subject`: the reversed address, or the domain, then the zone.
/// `None` when the subject does not fit the list (an IPv6 address at an IPv4 list, a domain at an
/// address list, text that is neither).
#[must_use]
pub fn query_name(list: &Dnsbl, subject: &str, limits: &Limits) -> Option<String> {
    match list.target {
        Target::Address => {
            let ip: std::net::IpAddr = subject.trim().parse().ok()?;
            if list.ipv4_only && ip.is_ipv6() {
                return None;
            }
            Some(format!("{}.{}", reversed(subject)?, list.zone))
        }
        Target::Domain => {
            let domain = normalize_name(subject, limits).ok()?;
            domain.contains('.').then(|| format!("{domain}.{}", list.zone))
        }
    }
}

/// The name of the test entry of `list` (RFC 5782: `2.0.0.127` for an address list, `test` for a
/// domain list). A working list answers `127.0.0.2` (or a code of its own) there.
#[must_use]
pub fn test_name(list: &Dnsbl) -> String {
    match list.target {
        Target::Address => format!("2.0.0.127.{}", list.zone),
        Target::Domain => format!("test.{}", list.zone),
    }
}

/// What the answers of a list mean. `answers` are the addresses of its A records.
#[must_use]
pub fn interpret(answers: &[String]) -> BlStatus {
    let Some(first) = answers.first() else { return BlStatus::Clear };
    if answers.iter().any(|a| a.starts_with("127.255.255.")) {
        return BlStatus::Refused;
    }
    if answers.iter().all(|a| a.starts_with("127.")) {
        BlStatus::Listed(first.clone())
    } else {
        BlStatus::Unclear
    }
}

/// The status from the answers to the test entry and to the subject.
#[must_use]
pub fn judge(test: Option<&[String]>, subject: Option<&[String]>) -> BlStatus {
    let (Some(test), Some(subject)) = (test, subject) else { return BlStatus::Unclear };
    match interpret(test) {
        // the list does not answer its own test: it cannot be asked from here
        BlStatus::Clear | BlStatus::Unclear => BlStatus::Unclear,
        BlStatus::Refused => BlStatus::Refused,
        BlStatus::Listed(_) => interpret(subject),
    }
}

/// Asks every list that fits. One query a second (`pace`), at most [`MAX_QUERIES`] queries. A
/// query that fails makes the list `Unclear`, never `Clear`.
pub fn check(dns: &dyn DnsLookup, pace: &dyn Pace, lists: &[Dnsbl], address: &str, domain: &str, limits: &Limits) -> Vec<BlResult> {
    let mut results = Vec::new();
    let mut asked = 0;
    for list in lists {
        let subject = match list.target {
            Target::Address => address,
            Target::Domain => domain,
        };
        let Some(name) = query_name(list, subject, limits) else { continue };
        if asked + 2 > MAX_QUERIES {
            break;
        }
        let mut ask = |name: &str| {
            if asked > 0 {
                pace.sleep(1);
            }
            asked += 1;
            dns.lookup(name, Kind::A).ok()
        };
        let test = ask(&test_name(list));
        let found = ask(&name);
        results.push(BlResult { id: list.id, name: list.name, target: list.target, status: judge(test.as_deref(), found.as_deref()) });
    }
    results
}

/// One list with the two names to ask it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    pub list: Dnsbl,
    pub test: DnsName,
    pub subject: DnsName,
}

/// The names to ask the lists that fit, at most [`MAX_QUERIES`] in all.
#[must_use]
pub fn questions(lists: &[Dnsbl], address: &str, domain: &str, limits: &Limits) -> Vec<Asked> {
    let one = |list: &Dnsbl| {
        let subject = match list.target {
            Target::Address => address,
            Target::Domain => domain,
        };
        let subject = DnsName::try_from(query_name(list, subject, limits)?).ok()?;
        Some(Asked { list: *list, test: DnsName::try_from(test_name(list)).ok()?, subject })
    };
    lists.iter().filter_map(one).take(MAX_QUERIES / 2).collect()
}

impl Asked {
    /// What the list said, by the addresses that the server found for the two names.
    #[must_use]
    pub fn judge(&self, test: &Seen<Vec<Ipv4Addr>>, subject: &Seen<Vec<Ipv4Addr>>) -> BlResult {
        let answers = |found: &Seen<Vec<Ipv4Addr>>| match found {
            Seen::Known(addresses) => Some(addresses.iter().map(ToString::to_string).collect::<Vec<_>>()),
            Seen::NotKnown => None,
        };
        BlResult { id: self.list.id, name: self.list.name, target: self.list.target, status: judge(answers(test).as_deref(), answers(subject).as_deref()) }
    }
}

#[cfg(test)]
#[path = "rep_dnsbl_test.rs"]
mod rep_dnsbl_test;
