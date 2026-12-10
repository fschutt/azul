//! One look at the reputation of a mail server: the reverse name of its address (asked from this
//! computer through DNS), and, in one call over SSH, the block lists, the outcomes of the mail of
//! the last day and the DMARC reports the server has read.
//!
//! The Reputation tab shows what one look found. The monitoring source ([`crate::metrics::source_reputation`])
//! takes the same look now and then and keeps the numbers as history. Both call [`look`], so what the
//! tab says and what the graphs show cannot drift apart.
//!
//! With a relay the mail leaves from the addresses of the relay: the reverse name and the lists of the
//! server address say nothing then, and only the lists about the domain are asked.

use std::time::Duration;

use crate::{
    dns::DnsLookup,
    limits::Limits,
    rep_dmarc_server::{self, Read},
    rep_dnsbl::{self, BlResult, Dnsbl, DNSBLS},
    reputation::{self, Delivery, Rdns},
    ssh::{SshTransport, Target},
    words::Words,
};

/// The most seconds the server may take for the block lists, the log and the reports.
pub const LOOK_SECONDS: u64 = 120;

/// The hours of the log that are counted.
pub const DELIVERY_HOURS: u32 = 24;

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
    pub delivery: Option<Delivery>,
    /// The DMARC reports the server has read, when it could be asked for them.
    pub dmarc: Option<Read>,
    /// Why the server could not be asked (the lists, the delivery rates and the reports are then missing).
    pub server: Option<Words>,
}

/// The lists that fit: with a relay only the lists about the domain.
#[must_use]
pub fn lists_for(relay: bool) -> Vec<Dnsbl> {
    DNSBLS.iter().filter(|l| !relay || l.target == rep_dnsbl::Target::Domain).copied().collect()
}

/// Makes the look at `domain`, whose mail server is at `ip` and is reached through `target`. Blocking:
/// it takes seconds.
#[must_use]
pub fn look(ssh: &dyn SshTransport, dns: &dyn DnsLookup, target: &Target, domain: &str, ip: Option<String>, relay: bool, limits: &Limits) -> Found {
    let rdns = match (&ip, relay) {
        (Some(ip), false) => Some(reputation::fcrdns(dns, ip)),
        _ => None,
    };
    let lists = lists_for(relay);
    let mut script = rep_dnsbl::dnsbl_script(&lists, ip.as_deref().unwrap_or_default(), domain, limits).unwrap_or_default();
    script.push_str(&reputation::delivery_script(DELIVERY_HOURS));
    script.push_str(&rep_dmarc_server::dmarc_script(domain).unwrap_or_default());
    let (found_lists, delivery, dmarc, server) = match ssh.run(target, &script, Duration::from_secs(LOOK_SECONDS)) {
        Ok(output) if output.code == 0 => {
            let reports = rep_dmarc_server::parse_reports(&output.stdout, domain, limits);
            (rep_dnsbl::parse_dnsbl(&output.stdout, &lists, limits), reputation::parse_delivery(&output.stdout, limits), reports.asked.then_some(reports), None)
        }
        Ok(_) => (Vec::new(), None, None, Some(Words::new("azworkspace-rep-look-failed"))),
        Err(words) => (Vec::new(), None, None, Some(words)),
    };
    Found { ip, rdns, lists: found_lists, delivery, dmarc, server }
}

#[cfg(test)]
#[path = "rep_look_test.rs"]
mod rep_look_test;
