//! One look at the reputation of a mail server: the reverse name of its address (asked from this
//! computer through DNS), and, in one order to the server ([`Asks::look_reputation`]), the block lists, the outcomes of the mail of
//! the last day and the DMARC reports the server has read.
//!
//! The Reputation tab shows what one look found. The monitoring source ([`crate::metrics::source_reputation`])
//! takes the same look now and then and keeps the numbers as history. Both call [`look`], so what the
//! tab says and what the graphs show cannot drift apart.
//!
//! With a relay the mail leaves from the addresses of the relay: the reverse name and the lists of the
//! server address say nothing then, and only the lists about the domain are asked.

use azlin_root::names::DnsName;

use crate::{
    dns::DnsLookup,
    limits::Limits,
    rep_dnsbl::{self, Asked, BlResult, Dnsbl, DNSBLS},
    reputation::{self, Rdns},
    server_orders::{
        watch::{Asks, Deliveries, Reports, Reputation},
        Seen,
    },
    words::{Outcome, Words},
};

/// What one look found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// The address of the server the look was about.
    pub ip: Option<String>,
    /// The reverse name, when it was asked.
    pub rdns: Option<Rdns>,
    /// What the block lists said.
    pub lists: Vec<BlResult>,
    /// The outcomes of the mail of the last day, when the log could be read.
    pub delivery: Option<Deliveries>,
    /// The DMARC reports the server has read, when it could be asked for them.
    pub dmarc: Option<Reports>,
    /// Why the server could not be asked (the lists, the delivery rates and the reports are then missing).
    pub server: Option<Words>,
}

/// The lists that fit: with a relay only the lists about the domain.
#[must_use]
pub fn lists_for(relay: bool) -> Vec<Dnsbl> {
    DNSBLS.iter().filter(|l| !relay || l.target == rep_dnsbl::Target::Domain).copied().collect()
}

/// Makes the look at `domain`, whose mail server is at `ip` and is asked through `asks`. Blocking:
/// it takes seconds.
#[must_use]
pub fn look(asks: &dyn Asks, dns: &dyn DnsLookup, domain: &str, ip: Option<String>, relay: bool, limits: &Limits) -> Found {
    let rdns = match (&ip, relay) {
        (Some(ip), false) => Some(reputation::fcrdns(dns, ip)),
        _ => None,
    };
    let asked = rep_dnsbl::questions(&lists_for(relay), ip.as_deref().unwrap_or_default(), domain, limits);
    match ask(asks, &asked, domain) {
        Ok(found) => Found {
            ip,
            rdns,
            // two names for each list, in the order of the question
            lists: asked.iter().zip(found.names.chunks_exact(2)).map(|(asked, names)| asked.judge(&names[0], &names[1])).collect(),
            delivery: known(found.deliveries),
            dmarc: known(found.reports),
            server: None,
        },
        Err(words) => Found { ip, rdns, lists: Vec::new(), delivery: None, dmarc: None, server: Some(words) },
    }
}

fn ask(asks: &dyn Asks, asked: &[Asked], domain: &str) -> Outcome<Reputation> {
    let domain = DnsName::try_from(domain.trim_end_matches('.').to_string()).map_err(|_| Words::new("azworkspace-rep-look-failed"))?;
    asks.look_reputation(asked.iter().flat_map(|asked| [asked.test.clone(), asked.subject.clone()]).collect(), domain)
}

fn known<T>(seen: Seen<T>) -> Option<T> {
    match seen {
        Seen::Known(value) => Some(value),
        Seen::NotKnown => None,
    }
}

#[cfg(test)]
#[path = "rep_look_test.rs"]
mod rep_look_test;
