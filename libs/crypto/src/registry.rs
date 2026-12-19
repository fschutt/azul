//! The suite registry: ONE table, data not code.
//!
//! A suite is a numbered, named bundle of algorithm ids. Ids are never reused. `strength` is an
//! ordered property (larger is stronger); the order of negotiation is by strength, never by id.
//! Status says what a suite may be used for:
//!
//! * `Recommended`: the default for a new write between our own ends.
//! * `Accepted`: for a named peer that cannot do better (a per-peer rule), never by default.
//! * `Deprecated`: open and verify only, never produce.
//! * `Forbidden`: refused everywhere, with a diagnostic.
//!
//! The rows follow the crypto audit of 2026-12-09, section 0.3. Suite 5 is the sealed drop of the
//! mail-to-drive lane (X25519 + ML-KEM-1024, the owner's choice for drops); its seal labels are
//! the byte specification `azlin-drop` 0.1 wrote first. Suites from `0x8000` are per-peer
//! compatibility suites: they exist so a [`crate::policy::PeerRule`] and the log can name them;
//! this crate does not run their protocols.

use crate::error::CryptoError;
use crate::ids::{
    Component, SuiteId, AES_256_GCM, ED25519, FRODO_KEM_1344_SHAKE, ML_DSA_44, ML_DSA_65, ML_DSA_87, ML_KEM_1024, ML_KEM_768, P384_ECDH,
    SLH_DSA_SHAKE_256S, X25519, XCHACHA20_POLY1305,
};
use crate::ids::AlgId;

/// Where a suite stands. Later variants are better.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Status {
    /// Refused everywhere, with a diagnostic.
    Forbidden,
    /// Open and verify only; `produce` refuses.
    Deprecated,
    /// For a named peer that cannot do better.
    Accepted,
    /// The default for a new write between our own ends.
    Recommended,
}

/// The two byte strings that bind the sealing key derivation to a suite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SealLabels {
    pub salt: &'static [u8],
    pub info: &'static [u8],
}

/// One suite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Suite {
    pub id: SuiteId,
    pub name: &'static str,
    /// The audit's strength number, ordered; larger is stronger.
    pub strength: u8,
    pub status: Status,
    /// Unix seconds after which `produce` refuses the suite (`None`: no date set).
    pub deprecate_after: Option<u64>,
    /// The suite a stored object is rewrapped or re-signed under.
    pub successor: Option<SuiteId>,
    /// For roots only (vault, team-drive, escrow and release roots), not for ordinary records.
    pub root_only: bool,
    /// A per-peer compatibility suite: a name for rules and logs, not run by this crate.
    pub compat: bool,
    /// The KEM components in order: the classical half, then ML-KEM, then a third KEM if any.
    pub kem: &'static [Component],
    /// The signature components. Every one must verify. The order is the order of the signed key ids.
    pub sig: &'static [Component],
    /// The AEAD of the sealed envelope.
    pub aead: AlgId,
    pub labels: SealLabels,
}

impl Suite {
    /// Whether this suite has KEM components that `seal_to` can run in this build.
    #[must_use]
    pub fn can_seal(&self) -> bool {
        !self.compat && !self.kem.is_empty() && self.kem.iter().all(|c| crate::kem::kem_implemented(c.alg))
    }

    /// Whether this suite has signature components that `sign` can run in this build.
    #[must_use]
    pub fn can_sign(&self) -> bool {
        !self.compat && !self.sig.is_empty() && self.sig.iter().all(|c| crate::sig::sig_implemented(c.alg))
    }

    /// Whether any KEM component survives a quantum computer.
    #[must_use]
    pub fn kem_post_quantum(&self) -> bool {
        self.kem.iter().any(|c| matches!(c.alg, ML_KEM_768 | ML_KEM_1024 | FRODO_KEM_1344_SHAKE))
    }

    /// Whether any signature component survives a quantum computer.
    #[must_use]
    pub fn sig_post_quantum(&self) -> bool {
        self.sig.iter().any(|c| matches!(c.alg, ML_DSA_44 | ML_DSA_65 | ML_DSA_87 | SLH_DSA_SHAKE_256S))
    }
}

const ONE: u16 = 1;

/// Suite 1, `classic-v2`: X25519 sealed box, Ed25519. Deprecated on day 0: open and verify only.
pub const SUITE_CLASSIC: SuiteId = SuiteId(1);
/// Suite 2, `hybrid-768`: X25519 + ML-KEM-768, Ed25519 + ML-DSA-65. For peers that offer nothing larger.
pub const SUITE_HYBRID_768: SuiteId = SuiteId(2);
/// Suite 3, `strong-1024`: P-384 + ML-KEM-1024, Ed25519 + ML-DSA-87. The default for every new write.
pub const SUITE_STRONG_1024: SuiteId = SuiteId(3);
/// Suite 4, `root-1024`: suite 3 plus FrodoKEM-1344 and SLH-DSA-SHAKE-256s. For roots.
pub const SUITE_ROOT_1024: SuiteId = SuiteId(4);
/// Suite 5, `drop-x25519-1024`: X25519 + ML-KEM-1024 (KEM only). The sealed mail drop.
pub const SUITE_DROP: SuiteId = SuiteId(5);
/// `compat-ssh-mlkem768x25519`: OpenSSH `mlkem768x25519-sha256`.
pub const SUITE_COMPAT_SSH_MLKEM768X25519: SuiteId = SuiteId(0x8001);
/// `compat-ssh-sntrup761x25519`: OpenSSH `sntrup761x25519-sha512`.
pub const SUITE_COMPAT_SSH_SNTRUP761X25519: SuiteId = SuiteId(0x8002);
/// `compat-tls-x25519mlkem768`: the TLS group 0x11EC toward a server that offers nothing larger.
pub const SUITE_COMPAT_TLS_X25519MLKEM768: SuiteId = SuiteId(0x8003);
/// `compat-dkim-rsa`: DKIM `rsa-sha256` (RFC 6376).
pub const SUITE_COMPAT_DKIM_RSA: SuiteId = SuiteId(0x8004);
/// `compat-domainconnect-rs256`: the Domain Connect signature (`a=RS256`).
pub const SUITE_COMPAT_DOMAINCONNECT_RS256: SuiteId = SuiteId(0x8005);
/// `compat-acme-es256`, "protocol-forced classical (RFC 8555)": the ES256 account key and certificate request of an ACME client.
/// The certificate authority fixes ES256 (or RS256), so this step is classical and outside the post-quantum default. It has no key
/// exchange and no signature set: no suite of the default or of the roots reaches it, and nothing else of a page changes.
pub const SUITE_COMPAT_ACME_ES256: SuiteId = SuiteId(0x8006);
/// `compat-ssh-mldsa44-ed25519`: the OpenSSH user and host key `ssh-mldsa44-ed25519` (OpenSSH 10.6,
/// draft-ietf-sshm-composite-sigs): ML-DSA-44 and Ed25519, both must verify. Below suite 3's ML-DSA-87:
/// it is the strongest key type a released OpenSSH takes (`ssh-mldsa87-p384` is not enabled there).
pub const SUITE_COMPAT_SSH_MLDSA44_ED25519: SuiteId = SuiteId(0x8007);
/// `compat-ssh-ed25519`: the OpenSSH key `ssh-ed25519`, classical. For a server or a provider that
/// takes nothing stronger, named per peer; deprecated for a new key where the peer takes the hybrid.
pub const SUITE_COMPAT_SSH_ED25519: SuiteId = SuiteId(0x8008);

/// The registry. Ids are never reused.
pub static SUITES: [Suite; 13] = [
    Suite {
        id: SUITE_CLASSIC,
        name: "classic-v2",
        strength: 1,
        status: Status::Deprecated,
        deprecate_after: Some(0),
        successor: Some(SUITE_STRONG_1024),
        root_only: false,
        compat: false,
        kem: &[Component::new(X25519, ONE)],
        sig: &[Component::new(ED25519, ONE)],
        aead: XCHACHA20_POLY1305,
        labels: SealLabels { salt: b"azul-crypto/1 seal salt", info: b"azul-crypto/1 seal suite=1 aead-key" },
    },
    Suite {
        id: SUITE_HYBRID_768,
        name: "hybrid-768",
        strength: 2,
        status: Status::Accepted,
        deprecate_after: None,
        successor: Some(SUITE_STRONG_1024),
        root_only: false,
        compat: false,
        kem: &[Component::new(X25519, ONE), Component::new(ML_KEM_768, ONE)],
        sig: &[Component::new(ED25519, ONE), Component::new(ML_DSA_65, ONE)],
        aead: XCHACHA20_POLY1305,
        labels: SealLabels { salt: b"azul-crypto/1 seal salt", info: b"azul-crypto/1 seal suite=2 aead-key" },
    },
    Suite {
        id: SUITE_STRONG_1024,
        name: "strong-1024",
        strength: 3,
        status: Status::Recommended,
        deprecate_after: None,
        successor: None,
        root_only: false,
        compat: false,
        kem: &[Component::new(P384_ECDH, ONE), Component::new(ML_KEM_1024, ONE)],
        sig: &[Component::new(ED25519, ONE), Component::new(ML_DSA_87, ONE)],
        aead: XCHACHA20_POLY1305,
        labels: SealLabels { salt: b"azul-crypto/1 seal salt", info: b"azul-crypto/1 seal suite=3 aead-key" },
    },
    Suite {
        id: SUITE_ROOT_1024,
        name: "root-1024",
        strength: 4,
        status: Status::Recommended,
        deprecate_after: None,
        successor: None,
        root_only: true,
        compat: false,
        kem: &[Component::new(P384_ECDH, ONE), Component::new(ML_KEM_1024, ONE), Component::new(FRODO_KEM_1344_SHAKE, ONE)],
        sig: &[Component::new(ED25519, ONE), Component::new(ML_DSA_87, ONE), Component::new(SLH_DSA_SHAKE_256S, ONE)],
        aead: XCHACHA20_POLY1305,
        labels: SealLabels { salt: b"azul-crypto/1 seal salt", info: b"azul-crypto/1 seal suite=4 aead-key" },
    },
    Suite {
        id: SUITE_DROP,
        name: "drop-x25519-1024",
        strength: 3,
        status: Status::Recommended,
        deprecate_after: None,
        successor: None,
        root_only: false,
        compat: false,
        kem: &[Component::new(X25519, ONE), Component::new(ML_KEM_1024, ONE)],
        sig: &[],
        aead: XCHACHA20_POLY1305,
        // The strings azlin-drop 0.1 wrote first. They name the drop; the bytes are the spec.
        labels: SealLabels { salt: b"azlin-drop/1 salt", info: b"azlin-drop/1 suite=5 aead-key" },
    },
    Suite {
        id: SUITE_COMPAT_SSH_MLKEM768X25519,
        name: "compat-ssh-mlkem768x25519",
        strength: 2,
        status: Status::Accepted,
        deprecate_after: None,
        successor: None,
        root_only: false,
        compat: true,
        kem: &[Component::new(X25519, ONE), Component::new(ML_KEM_768, ONE)],
        sig: &[],
        aead: XCHACHA20_POLY1305,
        labels: SealLabels { salt: b"", info: b"" },
    },
    Suite {
        id: SUITE_COMPAT_SSH_SNTRUP761X25519,
        name: "compat-ssh-sntrup761x25519",
        strength: 2,
        status: Status::Accepted,
        deprecate_after: None,
        successor: None,
        root_only: false,
        compat: true,
        kem: &[],
        sig: &[],
        aead: XCHACHA20_POLY1305,
        labels: SealLabels { salt: b"", info: b"" },
    },
    Suite {
        id: SUITE_COMPAT_TLS_X25519MLKEM768,
        name: "compat-tls-x25519mlkem768",
        strength: 2,
        status: Status::Accepted,
        deprecate_after: None,
        successor: None,
        root_only: false,
        compat: true,
        kem: &[Component::new(X25519, ONE), Component::new(ML_KEM_768, ONE)],
        sig: &[],
        aead: AES_256_GCM,
        labels: SealLabels { salt: b"", info: b"" },
    },
    Suite {
        id: SUITE_COMPAT_DKIM_RSA,
        name: "compat-dkim-rsa",
        strength: 1,
        status: Status::Accepted,
        deprecate_after: None,
        successor: None,
        root_only: false,
        compat: true,
        kem: &[],
        sig: &[],
        aead: XCHACHA20_POLY1305,
        labels: SealLabels { salt: b"", info: b"" },
    },
    Suite {
        id: SUITE_COMPAT_DOMAINCONNECT_RS256,
        name: "compat-domainconnect-rs256",
        strength: 1,
        status: Status::Accepted,
        deprecate_after: None,
        successor: None,
        root_only: false,
        compat: true,
        kem: &[],
        sig: &[],
        aead: XCHACHA20_POLY1305,
        labels: SealLabels { salt: b"", info: b"" },
    },
    Suite {
        id: SUITE_COMPAT_ACME_ES256,
        name: "compat-acme-es256",
        strength: 1,
        status: Status::Accepted,
        deprecate_after: None,
        successor: None,
        root_only: false,
        compat: true,
        kem: &[],
        sig: &[],
        aead: XCHACHA20_POLY1305,
        labels: SealLabels { salt: b"", info: b"" },
    },
    Suite {
        id: SUITE_COMPAT_SSH_MLDSA44_ED25519,
        name: "compat-ssh-mldsa44-ed25519",
        strength: 2,
        status: Status::Accepted,
        deprecate_after: None,
        successor: None,
        root_only: false,
        compat: true,
        kem: &[],
        sig: &[Component::new(ML_DSA_44, ONE), Component::new(ED25519, ONE)],
        aead: XCHACHA20_POLY1305,
        labels: SealLabels { salt: b"", info: b"" },
    },
    Suite {
        id: SUITE_COMPAT_SSH_ED25519,
        name: "compat-ssh-ed25519",
        strength: 1,
        status: Status::Accepted,
        deprecate_after: None,
        successor: Some(SUITE_COMPAT_SSH_MLDSA44_ED25519),
        root_only: false,
        compat: true,
        kem: &[],
        sig: &[Component::new(ED25519, ONE)],
        aead: XCHACHA20_POLY1305,
        labels: SealLabels { salt: b"", info: b"" },
    },
];

/// Every suite of this build.
#[must_use]
pub fn suites() -> &'static [Suite] {
    &SUITES
}

/// The suite with this id.
///
/// # Errors
///
/// `UnknownSuite(id)`: never guessed, never skipped.
pub fn suite(id: SuiteId) -> Result<&'static Suite, CryptoError> {
    SUITES.iter().find(|s| s.id == id).ok_or(CryptoError::UnknownSuite(id.0))
}

/// The suite a new key pair or a new write uses by default: the strongest `Recommended` suite that
/// this build can run, a root suite only when `root` is set. Of two suites with the same strength
/// the lower id wins (so suite 3, not suite 5, unless the caller picks 5 on purpose).
#[must_use]
pub fn default_suite(root: bool, needs_kem: bool, needs_sig: bool) -> Option<&'static Suite> {
    SUITES
        .iter()
        .filter(|s| s.status == Status::Recommended && !s.compat && (root || !s.root_only))
        .filter(|s| !needs_kem || s.can_seal())
        .filter(|s| !needs_sig || s.can_sign())
        .max_by(|a, b| a.strength.cmp(&b.strength).then(b.id.0.cmp(&a.id.0)))
}

#[cfg(test)]
#[path = "registry_test.rs"]
mod registry_test;
