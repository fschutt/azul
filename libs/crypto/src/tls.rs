//! The TLS key exchange groups a program may offer to one peer (CRYPTO-1b).
//!
//! The default is the hybrid groups only, the strongest first: `SecP384r1MLKEM1024` (0x11ED) and
//! `X25519MLKEM768` (0x11EC). A classical group is added for a peer only when the program does not
//! require a post-quantum part, or when an active [`PeerRule`] of that peer names it. The rule is
//! per peer, visible, logged and expiring, as for every other weaker choice. The answer carries the
//! [`RuleUse`] to log and to show next to the peer.
//!
//! A peer that takes no hybrid group is REFUSED, never reached with a classical one: the handshake
//! fails closed, and [`TlsRefusal`] is the diagnostic that names the peer, the groups it did not
//! take and the setting that would allow a classical group for it. The only way to such a peer is a
//! [`PeerRule`] of that peer: explicit, named, with a reason, logged on every use and expiring. The
//! rule's peer is a host name, `*.suffix` for every host below a domain, or `*` for every host
//! ([`peer_matches`]).
//!
//! This crate has no TLS library. A caller applies the answer to its provider: it keeps the groups
//! of its provider whose code point [`TlsGroups::allows`], for example
//! `provider.kx_groups.retain(|g| groups.allows(u16::from(g.name())))`. After the handshake it
//! reads the negotiated group and marks a classical result with [`is_post_quantum`].

use std::fmt;

use crate::policy::{PeerRule, Policy, RuleUse};

/// `SecP384r1MLKEM1024`: P-384 and ML-KEM-1024, the strongest group.
pub const SECP384R1_MLKEM1024: u16 = 0x11ED;
/// `X25519MLKEM768`: the compatibility hybrid group.
///
/// It is offered to every peer, after the strongest group, and it is a weaker choice than suite 3.
/// The peer that fixes it: the public HTTPS servers of 2026 (CDNs, cloud and mail providers). Where
/// they have a post-quantum group at all, it is this one. The strongest group goes first, so a
/// peer that knows it never gets this one.
pub const X25519_MLKEM768: u16 = 0x11EC;
/// `secp256r1MLKEM768`: a hybrid group this crate does not offer, named so that a negotiated one is
/// still marked as post-quantum.
pub const SECP256R1_MLKEM768: u16 = 0x11EB;
/// `x25519`.
pub const X25519: u16 = 0x001D;
/// `secp256r1`.
pub const SECP256R1: u16 = 0x0017;
/// `secp384r1`.
pub const SECP384R1: u16 = 0x0018;

/// The hybrid groups a program offers by default, the strongest first.
pub const HYBRID_GROUPS: [u16; 2] = [SECP384R1_MLKEM1024, X25519_MLKEM768];

/// The name of a group as the TLS registry spells it, for a diagnostic. `None` for a code point this
/// crate does not know.
#[must_use]
pub fn group_name(code: u16) -> Option<&'static str> {
    Some(match code {
        SECP384R1_MLKEM1024 => "SecP384r1MLKEM1024",
        X25519_MLKEM768 => "X25519MLKEM768",
        SECP256R1_MLKEM768 => "secp256r1MLKEM768",
        X25519 => "x25519",
        SECP256R1 => "secp256r1",
        SECP384R1 => "secp384r1",
        _ => return None,
    })
}

/// The classical groups and the names a [`PeerRule`] uses for them.
const CLASSICAL: [(&str, u16); 3] = [("x25519", X25519), ("secp256r1", SECP256R1), ("secp384r1", SECP384R1)];

/// The groups to offer to one peer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TlsGroups {
    /// The code points, the strongest first. The hybrid groups are always first.
    pub groups: Vec<u16>,
    /// Set when a classical group is in the list only because a peer rule says so: log it and show
    /// the badge next to the peer.
    pub rule_use: Option<RuleUse>,
}

impl TlsGroups {
    /// Whether the code point may be offered.
    #[must_use]
    pub fn allows(&self, code: u16) -> bool {
        self.groups.contains(&code)
    }

    /// Whether every group in the list has a post-quantum part. A handshake with such a list either
    /// completes with a hybrid group or fails: there is no silent downgrade.
    #[must_use]
    pub fn post_quantum_only(&self) -> bool {
        self.groups.iter().all(|g| is_post_quantum(*g))
    }
}

/// Whether the group with this code point has a post-quantum part. Mark a handshake that ended
/// with another group as classical, in the log and next to the peer.
#[must_use]
pub fn is_post_quantum(code: u16) -> bool {
    matches!(code, SECP384R1_MLKEM1024 | X25519_MLKEM768 | SECP256R1_MLKEM768)
}

/// Whether the rule peer `pattern` names `host`: the host itself (names compare without regard to
/// case, and a trailing dot of the host is no part of its name), `*.suffix` for every host below `suffix` (not
/// `suffix` itself), or `*` for every host. Nothing else is a pattern: `a*.example` matches nothing.
#[must_use]
pub fn peer_matches(pattern: &str, host: &str) -> bool {
    let pattern = pattern.trim();
    let host = host.trim().trim_end_matches('.');
    if pattern.is_empty() || host.is_empty() {
        return false;
    }
    if pattern == "*" {
        return true;
    }
    match pattern.strip_prefix("*.") {
        Some(suffix) if !suffix.is_empty() && !suffix.contains('*') => {
            // The host is a label, a dot and the suffix: at least one character before the dot.
            let Some(cut) = host.len().checked_sub(suffix.len() + 1) else {
                return false;
            };
            cut > 0
                && host.as_bytes().get(cut) == Some(&b'.')
                && host.get(cut + 1..).is_some_and(|tail| tail.eq_ignore_ascii_case(suffix))
        }
        Some(_) => false,
        None => !pattern.contains('*') && pattern.eq_ignore_ascii_case(host),
    }
}

/// The classical groups `rule` allows for TLS: the groups it names, or all three when it names
/// neither a suite nor a protocol name. Empty for a rule that says nothing about TLS (a rule for a
/// sealing suite, or for names that are no TLS group).
#[must_use]
pub fn rule_classical_groups(rule: &PeerRule) -> Vec<u16> {
    // A rule for suites only (a sealing exception) says nothing about TLS.
    if rule.names.is_empty() && !rule.suites.is_empty() {
        return Vec::new();
    }
    if rule.names.is_empty() {
        // No names and no suites: whatever the program offers by default.
        return CLASSICAL.iter().map(|(_, code)| *code).collect();
    }
    CLASSICAL
        .iter()
        .filter(|(name, _)| rule.names.iter().any(|n| n == name))
        .map(|(_, code)| *code)
        .collect()
}

/// The classical groups an active rule of `peer` allows, and the rule.
fn classical_for<'a>(policy: &'a Policy, peer: &str) -> Option<(Vec<u16>, &'a PeerRule)> {
    if policy.now == 0 {
        return None;
    }
    let rule = policy.per_peer.iter().find(|r| peer_matches(&r.peer, peer) && r.active(policy.now))?;
    let allowed = rule_classical_groups(rule);
    if allowed.is_empty() {
        None
    } else {
        Some((allowed, rule))
    }
}

/// The groups to offer to `peer` under `policy`.
///
/// A policy that requires a post-quantum part (`kx_required`, the default) gets the two hybrid
/// groups, and the classical groups its active rule for the peer names. A policy that does not
/// require one gets all five groups, with the hybrid groups first, and no rule use.
#[must_use]
pub fn tls_groups(policy: &Policy, peer: &str) -> TlsGroups {
    let mut groups = vec![SECP384R1_MLKEM1024, X25519_MLKEM768];
    if !policy.kx_required {
        groups.extend(CLASSICAL.iter().map(|(_, code)| *code));
        return TlsGroups { groups, rule_use: None };
    }
    match classical_for(policy, peer) {
        Some((classical, rule)) => {
            groups.extend(classical);
            let name = rule.names.first().map(String::as_str);
            TlsGroups { groups, rule_use: Some(rule.used(None, name)) }
        }
        None => TlsGroups { groups, rule_use: None },
    }
}

/// A peer that took none of the hybrid groups, and what the refusal says: the peer, the groups it
/// did not take and the setting that would allow a classical group for it. A program shows its
/// [`Display`](fmt::Display) text to the person and writes it to its log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TlsRefusal {
    /// The host the program tried to reach.
    pub peer: String,
    /// The groups the program offered and the peer did not take, the strongest first.
    pub missing: Vec<u16>,
    /// What the program calls the setting that allows a classical group for one host.
    pub setting: String,
}

impl TlsRefusal {
    /// A stable code for logs and word tables.
    pub const CODE: &'static str = "tls-no-post-quantum-group";

    /// The refusal of `peer`, which took none of the groups of `offered` (a list that holds the
    /// hybrid groups only). `setting` is the name of the program's setting for a named exception.
    #[must_use]
    pub fn new(peer: &str, offered: &TlsGroups, setting: &str) -> TlsRefusal {
        TlsRefusal {
            peer: peer.to_string(),
            missing: offered.groups.iter().copied().filter(|g| is_post_quantum(*g)).collect(),
            setting: setting.to_string(),
        }
    }

    /// A stable code for logs and word tables.
    #[must_use]
    pub fn code(&self) -> &'static str {
        TlsRefusal::CODE
    }
}

impl fmt::Display for TlsRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {} does not take a key exchange group with a post-quantum part (", TlsRefusal::CODE, self.peer)?;
        for (i, code) in self.missing.iter().enumerate() {
            if i > 0 {
                f.write_str(", ")?;
            }
            write!(f, "{} {code:#06x}", group_name(*code).unwrap_or("unknown"))?;
        }
        write!(
            f,
            "), and this program does not fall back to a classical group. The connection was refused and nothing was sent. \
             Only a host that cannot do better may be named in the setting {} (with the reason): that is a weaker choice, \
             logged on every use",
            self.setting
        )
    }
}

impl std::error::Error for TlsRefusal {}

#[cfg(test)]
#[path = "tls_test.rs"]
mod tls_test;
