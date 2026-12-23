//! The TLS client policy of the Azlin programs (crypto audit 2026-12-09, row CRYPTO-D1-2).
//!
//! A client offers the HYBRID key exchange groups only: `SecP384r1MLKEM1024` (0x11ED) and
//! `X25519MLKEM768` (0x11EC), and TLS 1.3. A host that takes neither is REFUSED: the handshake
//! fails closed and the program never reaches it with a classical group by itself. The refusal is a
//! diagnostic ([`TlsRefusal`]) that names the host, the groups it did not take and the setting that
//! would allow a classical group for it.
//!
//! The only way to a host that has no hybrid group (the public web, a mail provider) is an
//! ALLOWANCE the caller names ([`ClientTls::allowing`]): one host, a domain below a name
//! (`*.example`) or every host (`*`), a reason in the person's words, who set it, and the time it
//! ends (90 days). It is a [`PeerRule`] of `azlin-crypto`, so it is visible, logged on every use
//! ([`announce`]) and expiring. It is never a default. The hosts of the Azlin service get none: a
//! program that talks to them only builds [`ClientTls::strict`] and has no way to add one.
//!
//! This is the one place of the libs and apps that builds the TLS provider (the owner's fork of
//! `rustls-rustcrypto`; `libs/srcgate/tests/tls_provider_gate.rs`). With the feature `ureq`,
//! [`agents::Agents`] builds the ureq agents; the mail connections take the provider for a host
//! ([`ClientTls::provider_for`]) and build their own rustls configuration.
//!
//! Which authorities a client believes is [`trust`]: the roots, and the keys the person has blocked. A
//! client takes both in one piece ([`trust::Trust`]).
//!
//! The owner's rule (2026-12-09): the hardest crypto, hybrid default, no silent fallback. Whether
//! a program may allow a classical group for a named host at all was put to the owner on
//! 2026-12-14, and he had no opinion. This default (fail closed, and an explicit, named, logged
//! allowance) was chosen without his opinion.

use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use azul_crypto::{
    policy::{PeerRule, Policy, RuleUse},
    tls::{rule_classical_groups, tls_groups, TlsGroups},
};
use rustls::{crypto::CryptoProvider, AlertDescription};

pub use azul_crypto::{
    tls::{peer_matches, TlsRefusal},
    CryptoError,
};

#[cfg(feature = "ureq")]
pub mod agents;
#[cfg(feature = "quic")]
pub mod quic;
#[cfg(feature = "run-ca")]
pub mod run_ca;
pub mod trust;

use trust::Blocked;

/// The name of the setting that allows a classical group for one host: what a refusal says and the
/// programs put in their settings.
pub const SETTING: &str = "tls-classical-hosts";

/// The most allowances one client takes. A list longer than this is a mistake, not a policy.
pub const MAX_ALLOWANCES: usize = 64;

/// The hybrid groups and TLS 1.3 only: what a client offers a host that has no allowance.
#[must_use]
pub fn strict_provider() -> CryptoProvider {
    rustls_rustcrypto::provider_post_quantum_only()
}

/// The seconds since 1970 now, 0 when the clock is before it (no rule matches at 0: strict).
#[must_use]
pub fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The TLS policy of one client: the hybrid groups for every host, and the allowances the caller
/// named. A clone shares nothing but the values.
#[derive(Debug, Clone)]
pub struct ClientTls {
    policy: Policy,
    blocked: Blocked,
}

impl Default for ClientTls {
    fn default() -> ClientTls {
        ClientTls::strict()
    }
}

impl ClientTls {
    /// The hybrid groups for every host, and no allowance.
    #[must_use]
    pub fn strict() -> ClientTls {
        ClientTls { policy: Policy::strongest(), blocked: Blocked::none() }
    }

    /// `self` that believes nothing the keys of `blocked` have signed, whatever roots the client has
    /// ([`trust::Trust`] has both).
    #[must_use]
    pub fn blocking(self, blocked: Blocked) -> ClientTls {
        ClientTls { blocked, ..self }
    }

    /// Another number each time what is blocked changed ([`Blocked::turn`]): what a client remembers of a server from before
    /// counts no more.
    #[must_use]
    pub fn turn(&self) -> u64 {
        self.blocked.turn()
    }

    /// The provider for a host without an allowance: [`strict_provider`] of this client.
    #[must_use]
    pub fn strict_provider(&self) -> CryptoProvider {
        self.blocked.guard(strict_provider())
    }

    /// `self` that also allows the classical groups for `host` (a name, `*.suffix` or `*`), from
    /// `now` for 90 days. `reason` is required: it is shown next to the host and written to the log
    /// on every use. `set_by` says who set it (the app's name, or the person's).
    ///
    /// # Errors
    ///
    /// `Malformed("rule-reason")` for an empty reason, `Malformed("rule-peer")` for an empty host,
    /// `TooLarge` over the caps, and `Malformed("rule-count")` over [`MAX_ALLOWANCES`].
    pub fn allowing(self, host: &str, reason: &str, set_by: &str, now: u64) -> Result<ClientTls, CryptoError> {
        if self.policy.per_peer.len() >= MAX_ALLOWANCES && !self.policy.per_peer.iter().any(|r| r.peer == host.trim()) {
            return Err(CryptoError::Malformed("rule-count"));
        }
        let rule = PeerRule::new(host, &[], &[], reason, set_by, now)?;
        Ok(ClientTls { policy: self.policy.with_peer_rule(rule), blocked: self.blocked })
    }

    /// The allowances that are in the policy, active or not: the host, the reason and who set it.
    #[must_use]
    pub fn allowances(&self) -> &[PeerRule] {
        &self.policy.per_peer
    }

    /// Whether `host` has no allowance at `now`.
    #[must_use]
    pub fn is_strict_for(&self, host: &str, now: u64) -> bool {
        self.groups_at(host, now).rule_use.is_none()
    }

    /// The groups to offer to `host` at `now`: the hybrid groups, and the classical groups of an
    /// active allowance. `rule_use` is set when an allowance made the list: log it ([`announce`]).
    #[must_use]
    pub fn groups_at(&self, host: &str, now: u64) -> TlsGroups {
        tls_groups(&self.policy.clone().at(now), host)
    }

    /// [`ClientTls::groups_at`] now.
    #[must_use]
    pub fn groups_for(&self, host: &str) -> TlsGroups {
        self.groups_at(host, unix_now())
    }

    /// The provider for `host` at `now`, and the allowance it uses (log it): the strict provider
    /// for a host with no active allowance, else the hybrid provider cut to the groups the
    /// allowances name, with the hybrid groups first.
    #[must_use]
    pub fn provider_at(&self, host: &str, now: u64) -> (Arc<CryptoProvider>, Option<RuleUse>) {
        let groups = self.groups_at(host, now);
        if groups.rule_use.is_none() {
            return (Arc::new(self.strict_provider()), None);
        }
        (Arc::new(self.blocked.guard(relaxed_provider(&groups))), groups.rule_use)
    }

    /// [`ClientTls::provider_at`] now, with the use of an allowance announced ([`announce`]).
    #[must_use]
    pub fn provider_for(&self, host: &str) -> Arc<CryptoProvider> {
        let (provider, used) = self.provider_at(host, unix_now());
        if let Some(used) = &used {
            announce(used);
        }
        provider
    }

    /// The provider for the hosts that have an allowance at `now`: the hybrid groups first and the
    /// classical groups any active allowance names. `None` when no allowance is active.
    #[must_use]
    pub fn relaxed_provider_at(&self, now: u64) -> Option<CryptoProvider> {
        let mut classical: Vec<u16> = Vec::new();
        for rule in self.policy.per_peer.iter().filter(|r| r.active(now)) {
            classical.extend(rule_classical_groups(rule));
        }
        if classical.is_empty() {
            return None;
        }
        let mut groups = azul_crypto::tls::HYBRID_GROUPS.to_vec();
        groups.extend(classical);
        Some(self.blocked.guard(relaxed_provider(&TlsGroups { groups, rule_use: None })))
    }

    /// The refusal of `host`, when `error` says the host took none of the hybrid groups and `host`
    /// has no allowance (a host with one failed for another reason: its own error is the answer).
    #[must_use]
    pub fn explain(&self, host: &str, error: &rustls::Error) -> Option<TlsRefusal> {
        self.explain_at(host, error, unix_now())
    }

    /// [`ClientTls::explain`] at `now`.
    #[must_use]
    pub fn explain_at(&self, host: &str, error: &rustls::Error, now: u64) -> Option<TlsRefusal> {
        if !is_missing_group(error) || !self.is_strict_for(host, now) {
            return None;
        }
        Some(TlsRefusal::new(host, &self.groups_at(host, now), SETTING))
    }

    /// [`ClientTls::explain`] for an error that carries a rustls error somewhere in its chain (an
    /// `io::Error` from a stream, a `lettre` or `ureq` error).
    #[must_use]
    pub fn explain_chain(&self, host: &str, error: &(dyn std::error::Error + 'static)) -> Option<TlsRefusal> {
        let mut current: Option<&(dyn std::error::Error + 'static)> = Some(error);
        while let Some(error) = current {
            if let Some(found) = rustls_error_in(error) {
                return self.explain(host, found);
            }
            current = error.source();
        }
        None
    }

    /// The words for `error` of a connection to `host`: the refusal when the host took no hybrid
    /// group, else the error as it is ([`ClientTls::with_the_list`]).
    #[must_use]
    pub fn describe(&self, host: &str, error: &(dyn std::error::Error + 'static)) -> String {
        match self.explain_chain(host, error) {
            Some(refusal) => refusal.to_string(),
            None => self.with_the_list(error.to_string()),
        }
    }

    /// `words` of an error, and, when they say that a signature is bad and keys are blocked here, that this may be why:
    /// the check of a signature says no to a blocked key and cannot say more.
    #[must_use]
    pub fn with_the_list(&self, words: String) -> String {
        if self.blocked.is_empty() || !is_bad_signature(&words) {
            return words;
        }
        format!("{words}: perhaps from an authority that is blocked on this computer (`trust` in the shared config)")
    }
}

/// Whether the words of an error are rustls's for a signature that is not believed.
fn is_bad_signature(words: &str) -> bool {
    words.contains("BadSignature")
}

/// The hybrid provider (the hybrid groups first, every cipher suite) cut to the groups of `groups`.
fn relaxed_provider(groups: &TlsGroups) -> CryptoProvider {
    let mut provider = rustls_rustcrypto::provider_hybrid();
    provider.kx_groups.retain(|group| groups.allows(u16::from(group.name())));
    provider
}

/// The rustls error `error` is, or holds when it is an `io::Error` made of one.
fn rustls_error_in<'a>(error: &'a (dyn std::error::Error + 'static)) -> Option<&'a rustls::Error> {
    if let Some(found) = error.downcast_ref::<rustls::Error>() {
        return Some(found);
    }
    error.downcast_ref::<std::io::Error>()?.get_ref()?.downcast_ref::<rustls::Error>()
}

/// Whether `error` says that the peer and this client have no key exchange group (or no protocol
/// version) in common: the alerts a server sends then, and the client's own check of the server's
/// answer.
#[must_use]
pub fn is_missing_group(error: &rustls::Error) -> bool {
    matches!(
        error,
        rustls::Error::AlertReceived(
            AlertDescription::HandshakeFailure
                | AlertDescription::InsufficientSecurity
                | AlertDescription::ProtocolVersion
                | AlertDescription::IllegalParameter
        ) | rustls::Error::PeerIncompatible(_)
    )
}

/// What the log says when a connection used an allowance: the host, why, who set it and when it
/// ends. Written to the standard error stream, once for each use.
#[must_use]
pub fn announcement(used: &RuleUse) -> String {
    format!(
        "[tls] weaker key exchange allowed for {}: {} (set by {}, until {}; {})",
        used.peer, used.reason, used.set_by, used.expires_at, used.code
    )
}

/// Writes [`announcement`] to the standard error stream.
pub fn announce(used: &RuleUse) {
    eprintln!("{}", announcement(used));
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod lib_test;
