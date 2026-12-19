//! The post-quantum rule of the connection to a server, and the exception one server may get.
//!
//! The client offers a hybrid key exchange first (`mlkem768x25519-sha256`, then
//! `sntrup761x25519-sha512`), out of the ones this computer's `ssh` knows. A server that offers
//! none of them is refused with a diagnostic that names what it offers. The user may allow a
//! weaker exchange for that one server ([`PeerRule`]): the rule has a reason, who set it and when,
//! it ends after 90 days, it is shown next to the server and it is written to the log on every
//! use. It is never a silent fallback: without a rule the connection stays refused. The rule is
//! the `PeerRule` of `azlin-crypto`; [`peer_rule`] makes one from what the user typed.
//!
//! The names are a list in data ([`STRONG_KEX`]), not code: a new exchange is a new line.

use crate::{
    limits::{cap_text, Limits},
    words::{Outcome, Words},
};

pub use azul_crypto::policy::{PeerRule, MAX_NAME_BYTES, MAX_REASON_BYTES, RULE_SECONDS};

/// The key exchanges the client offers, the strongest first. `sntrup761x25519-sha512@openssh.com`
/// is the name OpenSSH 8.5 to 9.8 gives the exchange that 9.9 calls `sntrup761x25519-sha512`.
///
/// These are weaker than suite 3: ML-KEM-768 or sntrup761 with X25519. The peer that fixes it is the
/// SSH server. OpenSSH offers only these two hybrid exchanges. A server that offers neither is
/// refused unless the user sets a rule.
pub static STRONG_KEX: [&str; 3] = ["mlkem768x25519-sha256", "sntrup761x25519-sha512", "sntrup761x25519-sha512@openssh.com"];

/// Whether `kex` is one of [`STRONG_KEX`].
#[must_use]
pub fn is_strong(kex: &str) -> bool {
    STRONG_KEX.contains(&kex)
}

fn valid_kex_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 80 && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'@' | b'.' | b'_'))
}

/// `text` cut on a character boundary to at most `max` bytes.
fn cut_bytes(text: &str, max: usize) -> String {
    let mut out = text.to_string();
    while out.len() > max {
        out.pop();
    }
    out
}

/// A rule for the server `peer` that starts at `now` and holds [`RULE_SECONDS`]. The rule is the
/// type of `azlin-crypto`; this function checks the user's words against the limits of the app and
/// says the refusals in the words of the app.
///
/// # Errors
///
/// `azworkspace-rule-reason` for an empty reason, `azworkspace-rule-name` for an exchange name
/// that is not a name, `azworkspace-rule-peer` for an empty server name.
pub fn peer_rule(peer: &str, allow: &[String], reason: &str, set_by: &str, now: u64, limits: &Limits) -> Outcome<PeerRule> {
    let (reason, _) = cap_text(reason.trim(), limits.name_chars * 4, "azworkspace-limit-name");
    if reason.trim().is_empty() {
        return Err(Words::new("azworkspace-rule-reason"));
    }
    if let Some(bad) = allow.iter().find(|n| !valid_kex_name(n)) {
        return Err(Words::new("azworkspace-rule-name").arg("name", bad));
    }
    if peer.trim().is_empty() {
        return Err(Words::new("azworkspace-rule-peer"));
    }
    let (set_by, _) = cap_text(set_by.trim(), limits.name_chars, "azworkspace-limit-name");
    let reason = cut_bytes(&reason, MAX_REASON_BYTES);
    let set_by = cut_bytes(&set_by, MAX_NAME_BYTES);
    let peer = cut_bytes(peer.trim(), MAX_NAME_BYTES);
    PeerRule::new(&peer, &[], allow, &reason, &set_by, now).map_err(|e| Words::new("azworkspace-rule-refused").arg("code", e))
}

/// The line for the log when a connection used `rule`.
#[must_use]
pub fn used_words(rule: &PeerRule, host: &str, kex: &str) -> Words {
    Words::new("azworkspace-ssh-weaker-kex-used").arg("host", host).arg("kex", kex).arg("reason", &rule.reason).arg("set_by", &rule.set_by)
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
        Some(rule) if rule.names.is_empty() => Ok(KexList { names, then_default: true }),
        Some(rule) => {
            names.extend(rule.names.iter().filter(|n| local.is_empty() || local.contains(n)).cloned());
            Ok(KexList { names, then_default: false })
        }
    }
}

/// The flag of the command-line tools (azproxy, azci) that lets them reach a server that offers no
/// post-quantum key exchange. It is the exception of the command line: given on purpose, on the
/// command that needs it, and said in one line when a connection really used a classical exchange.
pub const ALLOW_CLASSICAL_FLAG: &str = "--allow-classical-kex";

/// The exchanges a command-line tool offers: [`STRONG_KEX`] out of what `local` (the answer of
/// `ssh -Q kex`) knows, and with `allow_classical` ([`ALLOW_CLASSICAL_FLAG`]) after them what `ssh`
/// offers by default.
///
/// # Errors
///
/// `azworkspace-ssh-local-no-pq-kex` when this computer's `ssh` knows no strong exchange and the
/// flag was not given.
pub fn cli_kex(local: &[String], allow_classical: bool) -> Outcome<KexList> {
    match choose_kex(local, None, 0) {
        Ok(list) => Ok(KexList { then_default: allow_classical, ..list }),
        Err(_) if allow_classical => Ok(KexList { names: Vec::new(), then_default: true }),
        Err(words) => Err(words),
    }
}

/// The one line a command-line tool prints when a connection to `host` used `kex`, an exchange
/// outside [`STRONG_KEX`]. None for a strong exchange, and none when the exchange is not known.
#[must_use]
pub fn classical_line(host: &str, kex: Option<&str>) -> Option<String> {
    kex.filter(|name| !is_strong(name))
        .map(|name| format!("{host} offers no post-quantum key exchange: this connection used the classical {name} ({ALLOW_CLASSICAL_FLAG})"))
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
