//! The TLS key exchange groups a program may offer to one peer (CRYPTO-1b).
//!
//! The default is the hybrid groups only, the strongest first: `SecP384r1MLKEM1024` (0x11ED) and
//! `X25519MLKEM768` (0x11EC). A classical group is added for a peer only when the program does not
//! require a post-quantum part, or when an active [`PeerRule`] of that peer names it. The rule is
//! per peer, visible, logged and expiring, as for every other weaker choice. The answer carries the
//! [`RuleUse`] to log and to show next to the peer.
//!
//! This crate has no TLS library. A caller applies the answer to its provider: it keeps the groups
//! of its provider whose code point [`TlsGroups::allows`], for example
//! `provider.kx_groups.retain(|g| groups.allows(u16::from(g.name())))`. After the handshake it
//! reads the negotiated group and marks a classical result with [`is_post_quantum`].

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

/// The classical groups an active rule of `peer` allows, and the rule.
fn classical_for<'a>(policy: &'a Policy, peer: &str) -> Option<(Vec<u16>, &'a PeerRule)> {
    if policy.now == 0 {
        return None;
    }
    let rule = policy.per_peer.iter().find(|r| r.peer == peer && r.active(policy.now))?;
    // A rule for suites only (a sealing exception) says nothing about TLS.
    if rule.names.is_empty() && !rule.suites.is_empty() {
        return None;
    }
    let allowed: Vec<u16> = if rule.names.is_empty() {
        // No names and no suites: whatever the program offers by default.
        CLASSICAL.iter().map(|(_, code)| *code).collect()
    } else {
        CLASSICAL
            .iter()
            .filter(|(name, _)| rule.names.iter().any(|n| n == name))
            .map(|(_, code)| *code)
            .collect()
    };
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

#[cfg(test)]
#[path = "tls_test.rs"]
mod tls_test;
