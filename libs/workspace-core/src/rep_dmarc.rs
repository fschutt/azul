//! The DMARC aggregate reports (RFC 7489, appendix C). The big mailbox providers send one a day to
//! the `rua` address of the DMARC record (`postmaster@<domain>`, a mailbox on the server). Each
//! report says which addresses sent mail as the domain, how many messages, and whether DKIM and SPF
//! passed.
//!
//! The mail server reads the reports itself, and `azlin-root` adds them up there
//! ([`azlin_root::watch::reputation::Reports`]). What is here are the findings of that sum.

pub use crate::server_orders::watch::Reports;
use crate::{
    checks::{Check, Level},
    words::Words,
};

/// The most failing sources named in the findings.
pub const MAX_NAMED: usize = 3;
/// The share of messages that pass below which the findings warn.
pub const GOOD_SHARE: f64 = 0.98;

/// The share of messages that passed, 0 to 1; 1 for no messages.
#[must_use]
pub fn share(passed: u64, messages: u64) -> f64 {
    if messages == 0 {
        1.0
    } else {
        passed as f64 / messages as f64
    }
}

/// The findings of a sum. `own_ips` are the addresses of the server (and the relay, when there is
/// one): a failing message from one of them is the owner's to fix, one from another address is
/// someone else sending as the domain, or a forwarder.
#[must_use]
pub fn findings(summary: &Reports, own_ips: &[String]) -> Vec<Check> {
    if summary.messages == 0 {
        return vec![Check::new("rep-dmarc-reports", Level::Ok, Words::new("azworkspace-rep-dmarc-none-yet"))];
    }
    let passed = share(summary.passed, summary.messages);
    let percent = format!("{:.0}", passed * 100.0);
    let mut out = Vec::new();
    if passed >= GOOD_SHARE {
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
    for source in summary.senders.iter().filter(|s| share(s.passed, s.messages) < GOOD_SHARE).take(MAX_NAMED) {
        let own = own_ips.iter().any(|ip| ip.trim().parse() == Ok(source.address));
        let key = if own { "azworkspace-rep-dmarc-own-fails" } else { "azworkspace-rep-dmarc-other-fails" };
        out.push(Check::new(
            &format!("rep-dmarc-source-{}", source.address),
            Level::Warn,
            Words::new(key).arg("ip", source.address).arg("failed", source.messages.saturating_sub(source.passed)).arg("messages", source.messages),
        ));
    }
    out
}

#[cfg(test)]
#[path = "rep_dmarc_test.rs"]
mod rep_dmarc_test;
