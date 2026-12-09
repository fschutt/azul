//! The post-quantum rule of the connection to a server, and the exception one server may get.
//!
//! The client offers a hybrid key exchange first (`mlkem768x25519-sha256`, then
//! `sntrup761x25519-sha512`), out of the ones this computer's `ssh` knows. A server that offers
//! none of them is refused with a diagnostic that names what it offers. The user may allow a
//! weaker exchange for that one server ([`PeerRule`]): the rule has a reason, who set it and when,
//! it ends after 90 days, it is shown next to the server and it is written to the log on every use.
//! It is never a silent fallback: without a rule the connection stays refused.
//!
//! The names are a list in data ([`STRONG_KEX`]), not code: a new exchange is a new line.

use serde::{Deserialize, Serialize};

use crate::{
    limits::{cap_text, Limits},
    words::{Outcome, Words},
};

/// The key exchanges the client offers, the strongest first. `sntrup761x25519-sha512@openssh.com`
/// is the name OpenSSH 8.5 to 9.8 gives the exchange that 9.9 calls `sntrup761x25519-sha512`.
pub static STRONG_KEX: [&str; 3] = ["mlkem768x25519-sha256", "sntrup761x25519-sha512", "sntrup761x25519-sha512@openssh.com"];

/// How long a rule holds: 90 days.
pub const RULE_SECONDS: u64 = 90 * 24 * 60 * 60;

/// Whether `kex` is one of [`STRONG_KEX`].
#[must_use]
pub fn is_strong(kex: &str) -> bool {
    STRONG_KEX.contains(&kex)
}

/// The exception for one server: a weaker key exchange is allowed, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerRule {
    /// The exchanges allowed besides the strong ones, by name. Empty: whatever this computer's
    /// `ssh` offers by default.
    pub allow: Vec<String>,
    /// Why (the user's words; required).
    pub reason: String,
    /// Who set the rule.
    pub set_by: String,
    /// When (seconds since 1970).
    pub set_at: u64,
    /// When it ends (seconds since 1970).
    pub expires_at: u64,
}

fn valid_kex_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 80 && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'@' | b'.' | b'_'))
}

impl PeerRule {
    /// A rule that starts at `now` and holds [`RULE_SECONDS`].
    ///
    /// # Errors
    ///
    /// `azworkspace-rule-reason` for an empty reason, `azworkspace-rule-name` for an exchange name
    /// that is not a name.
    pub fn new(allow: &[String], reason: &str, set_by: &str, now: u64, limits: &Limits) -> Outcome<PeerRule> {
        let (reason, _) = cap_text(reason.trim(), limits.name_chars * 4, "azworkspace-limit-name");
        if reason.trim().is_empty() {
            return Err(Words::new("azworkspace-rule-reason"));
        }
        if let Some(bad) = allow.iter().find(|n| !valid_kex_name(n)) {
            return Err(Words::new("azworkspace-rule-name").arg("name", bad));
        }
        let (set_by, _) = cap_text(set_by.trim(), limits.name_chars, "azworkspace-limit-name");
        Ok(PeerRule { allow: allow.to_vec(), reason, set_by, set_at: now, expires_at: now.saturating_add(RULE_SECONDS) })
    }

    /// Whether the rule still holds at `now`.
    #[must_use]
    pub fn active(&self, now: u64) -> bool {
        now < self.expires_at
    }

    /// The line for the log when a connection used the rule.
    #[must_use]
    pub fn used_words(&self, host: &str, kex: &str) -> Words {
        Words::new("azworkspace-ssh-weaker-kex-used").arg("host", host).arg("kex", kex).arg("reason", &self.reason).arg("set_by", &self.set_by)
    }
}

/// The key exchanges one connection offers, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KexList {
    pub names: Vec<String>,
    /// After `names` comes what this computer's `ssh` offers by default (an exception without a
    /// list of names).
    pub then_default: bool,
}

impl KexList {
    /// The `KexAlgorithms` option, or none when `ssh` is to use its own default.
    #[must_use]
    pub fn option(&self) -> Option<String> {
        if self.names.is_empty() {
            return None;
        }
        let list = self.names.join(",");
        Some(if self.then_default { format!("KexAlgorithms=^{list}") } else { format!("KexAlgorithms={list}") })
    }
}

/// The exchanges to offer: [`STRONG_KEX`] out of what `local` (the answer of `ssh -Q kex`) knows,
/// and the exception, if there is one that holds at `now`.
///
/// # Errors
///
/// `azworkspace-ssh-local-no-pq-kex` when this computer's `ssh` knows no strong exchange and no
/// exception holds: the user is told to update `ssh`, or to make the exception on purpose.
pub fn choose_kex(local: &[String], rule: Option<&PeerRule>, now: u64) -> Outcome<KexList> {
    let known = |name: &str| local.is_empty() || local.iter().any(|l| l == name);
    let mut names: Vec<String> = STRONG_KEX.iter().filter(|n| known(n)).map(|n| (*n).to_string()).collect();
    match rule.filter(|r| r.active(now)) {
        None if names.is_empty() => Err(Words::new("azworkspace-ssh-local-no-pq-kex")),
        None => Ok(KexList { names, then_default: false }),
        Some(rule) if rule.allow.is_empty() => Ok(KexList { names, then_default: true }),
        Some(rule) => {
            names.extend(rule.allow.iter().filter(|n| local.is_empty() || local.contains(n)).cloned());
            Ok(KexList { names, then_default: false })
        }
    }
}

/// The names `ssh -Q kex` printed, one per line.
#[must_use]
pub fn parse_kex_query(stdout: &str) -> Vec<String> {
    stdout.lines().map(str::trim).filter(|l| valid_kex_name(l)).map(str::to_string).collect()
}

/// What a server offered, from ssh's message `no matching key exchange method found. Their offer:
/// a,b,c`.
#[must_use]
pub fn their_offer(stderr: &str) -> Vec<String> {
    stderr
        .lines()
        .find_map(|line| line.split_once("Their offer:").map(|(_, offer)| offer))
        .map(|offer| offer.split(',').map(str::trim).filter(|n| valid_kex_name(n)).map(str::to_string).collect())
        .unwrap_or_default()
}

/// The exchange the connection used, from ssh's own log (`debug1: kex: algorithm: ...`).
#[must_use]
pub fn negotiated_kex(log: &str) -> Option<String> {
    log.lines().find_map(|line| line.split_once("kex: algorithm:").map(|(_, name)| name.trim().to_string())).filter(|n| valid_kex_name(n))
}
