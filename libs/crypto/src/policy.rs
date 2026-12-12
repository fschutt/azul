//! The policy object, per-peer rules and suite negotiation. A policy is passed in; there is no
//! global one.
//!
//! The rule of the owner (2026-12-09): the default is the strongest suite. A weaker one is allowed
//! only for COMPATIBILITY with a named peer that cannot do better, per peer, visible, logged and
//! expiring ([`PeerRule`]). Cost, size or battery is never a reason. A refusal is a
//! [`Diagnostic`] with a machine code, both sides' lists and the setting that would allow it.

use crate::error::CryptoError;
use crate::ids::SuiteId;
use crate::limits::Limits;
use crate::registry::{self, Status, Suite, SUITE_DROP, SUITE_ROOT_1024, SUITE_STRONG_1024};

/// How long a peer rule holds: 90 days.
pub const RULE_SECONDS: u64 = 90 * 24 * 60 * 60;

/// The longest reason text of a rule, in bytes.
pub const MAX_REASON_BYTES: usize = 400;
/// The longest peer name or set-by name, in bytes.
pub const MAX_NAME_BYTES: usize = 253;

/// The exception for one peer: a weaker suite (or protocol name) is allowed, and why. It is shown
/// next to the peer ("weaker encryption allowed for `<peer>`: `<reason>`"), written to the log on
/// every use, and ends at `expires_at`. It is never a silent fallback: without a rule the
/// connection stays refused.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct PeerRule {
    /// The peer the rule is for (a host name, a node id, a drive id). One rule per peer.
    #[cfg_attr(feature = "serde", serde(default))]
    pub peer: String,
    /// The suites allowed besides the policy's own.
    #[cfg_attr(feature = "serde", serde(default))]
    pub suites: Vec<SuiteId>,
    /// Protocol names allowed besides the strong ones (SSH key-exchange names, TLS group names).
    /// Empty together with empty `suites`: whatever the local program offers by default.
    #[cfg_attr(feature = "serde", serde(default, rename = "allow", alias = "names"))]
    pub names: Vec<String>,
    /// Why (the user's words; required).
    pub reason: String,
    /// Who set the rule.
    pub set_by: String,
    /// When (seconds since 1970).
    pub set_at: u64,
    /// When it ends (seconds since 1970).
    pub expires_at: u64,
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 80
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'@' | b'.' | b'_'))
}

impl PeerRule {
    /// A rule that starts at `now` and holds [`RULE_SECONDS`].
    ///
    /// # Errors
    ///
    /// `Malformed("rule-reason")` for an empty reason, `Malformed("rule-name")` for a protocol name
    /// that is not a name, `Malformed("rule-peer")` for an empty peer, `TooLarge` over the caps.
    pub fn new(peer: &str, suites: &[SuiteId], names: &[String], reason: &str, set_by: &str, now: u64) -> Result<PeerRule, CryptoError> {
        let reason = reason.trim();
        if reason.is_empty() {
            return Err(CryptoError::Malformed("rule-reason"));
        }
        if peer.trim().is_empty() {
            return Err(CryptoError::Malformed("rule-peer"));
        }
        crate::limits::cap("rule-reason", reason.len(), MAX_REASON_BYTES)?;
        crate::limits::cap("rule-peer", peer.len(), MAX_NAME_BYTES)?;
        crate::limits::cap("rule-set-by", set_by.len(), MAX_NAME_BYTES)?;
        if names.iter().any(|n| !valid_name(n)) {
            return Err(CryptoError::Malformed("rule-name"));
        }
        Ok(PeerRule {
            peer: peer.trim().to_string(),
            suites: suites.to_vec(),
            names: names.to_vec(),
            reason: reason.to_string(),
            set_by: set_by.trim().to_string(),
            set_at: now,
            expires_at: now.saturating_add(RULE_SECONDS),
        })
    }

    /// Whether the rule still holds at `now`.
    #[must_use]
    pub fn active(&self, now: u64) -> bool {
        now < self.expires_at
    }

    /// What to write to the log, and show next to the peer, when a connection used the rule.
    #[must_use]
    pub fn used(&self, suite: Option<SuiteId>, name: Option<&str>) -> RuleUse {
        RuleUse {
            code: "crypto-weaker-allowed",
            peer: self.peer.clone(),
            suite,
            name: name.map(str::to_string),
            reason: self.reason.clone(),
            set_by: self.set_by.clone(),
            expires_at: self.expires_at,
        }
    }
}

/// The record of one use of a [`PeerRule`]: log it, and show the badge next to the peer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleUse {
    pub code: &'static str,
    pub peer: String,
    pub suite: Option<SuiteId>,
    pub name: Option<String>,
    pub reason: String,
    pub set_by: String,
    pub expires_at: u64,
}

/// Why a suite or a connection was refused, and what would allow it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    /// A stable code: `suite-forbidden`, `suite-deprecated`, `suite-below-minimum`,
    /// `suite-not-accepted`, `no-post-quantum-part`, `no-common-suite`.
    pub code: &'static str,
    pub peer: Option<String>,
    /// What the other side offered, or the one suite that was asked for.
    pub offered: Vec<SuiteId>,
    /// The policy's minimum strength.
    pub min_strength: u8,
    /// The suites the policy accepts.
    pub accept: Vec<SuiteId>,
    /// The setting that would allow a weaker suite for this peer (for the app's words).
    pub setting: String,
}

/// A refusal of a negotiation.
pub type Refusal = Diagnostic;

/// The policy: what this program produces, accepts and tolerates. Built by the app per operation
/// (with its clock in `now`), never global.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Policy {
    /// The weakest suite strength a NEW write or a negotiation may use. Reading an old object is
    /// governed by `accept`, not by this.
    pub min_strength: u8,
    /// The suites this program writes and reads.
    pub accept: Vec<SuiteId>,
    /// Whether a key exchange must have a post-quantum part (our own ends: yes).
    pub kx_required: bool,
    /// The exceptions, one per peer.
    pub per_peer: Vec<PeerRule>,
    /// The input caps.
    pub limits: Limits,
    /// The current time in seconds since 1970, from the caller's clock. 0 means "unknown": dates
    /// are not checked and no peer rule matches.
    pub now: u64,
}

impl Default for Policy {
    fn default() -> Self {
        Policy::strongest()
    }
}

impl Policy {
    /// The default for our own ends: strength 3 or more, the recommended suites (3, 4 and 5), a
    /// post-quantum part required, no exceptions.
    #[must_use]
    pub fn strongest() -> Policy {
        Policy {
            min_strength: 3,
            accept: vec![SUITE_STRONG_1024, SUITE_ROOT_1024, SUITE_DROP],
            kx_required: true,
            per_peer: Vec::new(),
            limits: Limits::default(),
            now: 0,
        }
    }

    /// The same, set to the caller's clock.
    #[must_use]
    pub fn at(mut self, now: u64) -> Policy {
        self.now = now;
        self
    }

    /// `self` that also reads suites 1 and 2 (a deprecated and an accepted suite): for opening and
    /// verifying old objects. Producing under them stays refused by `min_strength`.
    #[must_use]
    pub fn reading_old(mut self) -> Policy {
        for id in [registry::SUITE_CLASSIC, registry::SUITE_HYBRID_768] {
            if !self.accept.contains(&id) {
                self.accept.push(id);
            }
        }
        self
    }

    /// `self` with the suite added to the accept list.
    #[must_use]
    pub fn with_accepted(mut self, id: SuiteId) -> Policy {
        if !self.accept.contains(&id) {
            self.accept.push(id);
        }
        self
    }

    /// `self` with a peer rule (it replaces an earlier rule for the same peer).
    #[must_use]
    pub fn with_peer_rule(mut self, rule: PeerRule) -> Policy {
        self.per_peer.retain(|r| r.peer != rule.peer);
        self.per_peer.push(rule);
        self
    }

    /// The active rule of `peer` that allows `suite`, if any.
    #[must_use]
    pub fn rule_for(&self, peer: &str, suite: SuiteId) -> Option<&PeerRule> {
        if self.now == 0 {
            return None;
        }
        self.per_peer.iter().find(|r| r.peer == peer && r.active(self.now) && r.suites.contains(&suite))
    }

    fn diagnostic(&self, code: &'static str, peer: Option<&str>, offered: &[SuiteId]) -> Diagnostic {
        Diagnostic {
            code,
            peer: peer.map(str::to_string),
            offered: offered.to_vec(),
            min_strength: self.min_strength,
            accept: self.accept.clone(),
            setting: match peer {
                Some(p) => format!("peers.{p}.allow_weaker"),
                None => "policy.accept".to_string(),
            },
        }
    }

    /// Whether this policy may WRITE under `suite` (for `peer`, if the write is for one).
    ///
    /// # Errors
    ///
    /// `Refused(diagnostic)`. `Ok(Some(rule))` means the write is allowed only by that peer rule:
    /// the caller logs [`PeerRule::used`] and shows the badge.
    pub fn admit_produce<'a>(&'a self, suite: &Suite, peer: Option<&str>) -> Result<Option<&'a PeerRule>, CryptoError> {
        let refuse = |code| Err(CryptoError::Refused(self.diagnostic(code, peer, &[suite.id])));
        if suite.status == Status::Forbidden {
            return refuse("suite-forbidden");
        }
        let rule = peer.and_then(|p| self.rule_for(p, suite.id));
        let past_date = suite.deprecate_after.is_some_and(|t| self.now >= t && self.now != 0);
        if suite.status == Status::Deprecated || past_date {
            return refuse("suite-deprecated");
        }
        let mut weaker = false;
        if suite.strength < self.min_strength {
            weaker = true;
        }
        if !self.accept.contains(&suite.id) {
            weaker = true;
        }
        if self.kx_required && !suite.kem.is_empty() && !suite.kem_post_quantum() {
            weaker = true;
        }
        if weaker {
            return match rule {
                Some(rule) => Ok(Some(rule)),
                None if suite.strength < self.min_strength => refuse("suite-below-minimum"),
                None if !self.accept.contains(&suite.id) => refuse("suite-not-accepted"),
                None => refuse("no-post-quantum-part"),
            };
        }
        Ok(None)
    }

    /// Whether this policy may READ (open, verify) under `suite`.
    ///
    /// # Errors
    ///
    /// `Refused(diagnostic)` for a forbidden suite or one outside the accept list (unless a peer
    /// rule allows it). A deprecated suite in the accept list is read.
    pub fn admit_consume<'a>(&'a self, suite: &Suite, peer: Option<&str>) -> Result<Option<&'a PeerRule>, CryptoError> {
        if suite.status == Status::Forbidden {
            return Err(CryptoError::Refused(self.diagnostic("suite-forbidden", peer, &[suite.id])));
        }
        if self.accept.contains(&suite.id) {
            return Ok(None);
        }
        match peer.and_then(|p| self.rule_for(p, suite.id)) {
            Some(rule) => Ok(Some(rule)),
            None => Err(CryptoError::Refused(self.diagnostic("suite-not-accepted", peer, &[suite.id]))),
        }
    }
}

/// The strongest suite both sides support and this policy allows for `peer`: at or above the
/// minimum strength and in the accept list (or allowed by an active rule for the peer). Order is
/// by strength, never by id; of two suites of equal strength the lower id wins. A suite id this
/// build does not know is skipped, never guessed.
///
/// # Errors
///
/// `Refusal` with code `no-common-suite`, both lists and the setting name.
pub fn negotiate(policy: &Policy, peer: &str, offered: &[SuiteId]) -> Result<SuiteId, Refusal> {
    let mut best: Option<&'static Suite> = None;
    for id in offered {
        let Ok(suite) = registry::suite(*id) else { continue };
        if policy.admit_produce(suite, Some(peer)).is_err() {
            continue;
        }
        let better = match best {
            None => true,
            Some(b) => suite.strength > b.strength || (suite.strength == b.strength && suite.id.0 < b.id.0),
        };
        if better {
            best = Some(suite);
        }
    }
    match best {
        Some(suite) => Ok(suite.id),
        None => Err(policy.diagnostic("no-common-suite", Some(peer), offered)),
    }
}

#[cfg(test)]
#[path = "policy_test.rs"]
mod policy_test;
