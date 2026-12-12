//! The one error type of the crate. Every variant has a stable machine code ([`EscrowError::code`]).
//! `Display` prints the code and the numbers that matter. The words for a person belong to the app
//! (strict l10n).

use core::fmt;

use azul_crypto::{CryptoError, RngError};

/// Why an attestation was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttestationFault {
    /// The signed list of accepted measurements does not verify under the release keys.
    ListNotAuthentic,
    /// The signature of the platform on the report does not verify.
    PlatformSignature,
    /// The report carries another nonce than the one asked for.
    Nonce,
    /// The session key of the report is not a valid suite 4 key.
    SessionKey,
    /// The measurement of the agent image is not on the signed list.
    MeasurementNotListed,
    /// A field of the report is not what its format says.
    Malformed,
}

impl AttestationFault {
    /// A stable code for logs and for the app's word table.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            AttestationFault::ListNotAuthentic => "list-not-authentic",
            AttestationFault::PlatformSignature => "platform-signature",
            AttestationFault::Nonce => "nonce",
            AttestationFault::SessionKey => "session-key",
            AttestationFault::MeasurementNotListed => "measurement-not-listed",
            AttestationFault::Malformed => "malformed",
        }
    }
}

impl fmt::Display for AttestationFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// What can go wrong. Nothing in this crate panics: every input is checked and capped.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EscrowError {
    /// A failure of `azlin-crypto`: an unknown suite, a bad key, a tag that does not verify, a cap.
    /// Boxed, so the error stays small.
    #[error("escrow-crypto {0}")]
    Crypto(Box<CryptoError>),
    /// A threshold or a count outside what a custody allows. `field` is `k` or `n`.
    #[error("escrow-custody field={field} value={value} min={min} max={max}")]
    Custody { field: &'static str, value: usize, min: usize, max: usize },
    /// A suite below the strength the role needs. A wrap, a share seal and an audit record never
    /// use a weak suite, whatever the cost.
    #[error("escrow-suite-too-weak suite={suite} needed={needed}")]
    SuiteTooWeak { suite: u16, needed: u16 },
    /// An input is not what its format says. The code names the field.
    #[error("escrow-malformed field={0}")]
    Malformed(&'static str),
    /// An input is larger than its cap.
    #[error("escrow-too-large what={what} len={len} max={max}")]
    TooLarge { what: &'static str, len: usize, max: usize },
    /// A share, a wrap or a release belongs to another escrow key than the one in use.
    #[error("escrow-wrong-escrow-key")]
    WrongEscrowKey,
    /// A release is of another generation of the shares than the request names.
    #[error("escrow-stale-generation got={got} want={want}")]
    StaleGeneration { got: u32, want: u32 },
    /// The shares given do not rebuild the escrow key: too few, a wrong one among them, or shares
    /// of another key.
    #[error("escrow-seed-mismatch")]
    SeedMismatch,
    /// The agent holds fewer shares than the threshold.
    #[error("escrow-too-few-shares have={have} need={need}")]
    TooFewShares { have: usize, need: usize },
    /// The rebuilt escrow key does not open the wrap.
    #[error("escrow-wrap-does-not-open")]
    WrapDoesNotOpen,
    /// A call that needs a running recovery came without one.
    #[error("escrow-no-recovery")]
    NoRecovery,
    /// A recovery is running already. The agent serves one at a time.
    #[error("escrow-recovery-running")]
    RecoveryRunning,
    /// An attestation was refused.
    #[error("escrow-attestation reason={0}")]
    Attestation(AttestationFault),
    /// A release is not bound to a report this agent issued, or to this request.
    #[error("escrow-release-not-bound")]
    ReleaseNotBound,
    /// The officer of a release is not on the roster of the agent, or holds another share index.
    #[error("escrow-officer-not-listed")]
    OfficerNotListed,
    /// The signature of an officer on a release does not verify.
    #[error("escrow-officer-signature")]
    OfficerSignature,
    /// A second release for a share index the agent holds already.
    #[error("escrow-repeated-share index={0}")]
    RepeatedShare(u8),
    /// The share of a release does not open with the session key of the agent.
    #[error("escrow-share-does-not-open")]
    ShareDoesNotOpen,
    /// The audit record does not verify.
    #[error("escrow-audit-signature")]
    AuditSignature,
    /// The log refused the audit record. No key leaves the agent then.
    #[error("escrow-sink code={0}")]
    Sink(&'static str),
}

impl From<CryptoError> for EscrowError {
    fn from(error: CryptoError) -> Self {
        EscrowError::Crypto(Box::new(error))
    }
}

impl From<RngError> for EscrowError {
    fn from(_: RngError) -> Self {
        EscrowError::Crypto(Box::new(CryptoError::Rng))
    }
}

impl EscrowError {
    /// The error of `azlin-crypto` inside, if this is one.
    #[must_use]
    pub fn crypto(&self) -> Option<&CryptoError> {
        match self {
            EscrowError::Crypto(inner) => Some(inner.as_ref()),
            _ => None,
        }
    }

    /// A stable code for logs and for the app's word table.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            EscrowError::Crypto(inner) => inner.code(),
            EscrowError::Custody { .. } => "escrow-custody",
            EscrowError::SuiteTooWeak { .. } => "escrow-suite-too-weak",
            EscrowError::Malformed(_) => "escrow-malformed",
            EscrowError::TooLarge { .. } => "escrow-too-large",
            EscrowError::WrongEscrowKey => "escrow-wrong-escrow-key",
            EscrowError::StaleGeneration { .. } => "escrow-stale-generation",
            EscrowError::SeedMismatch => "escrow-seed-mismatch",
            EscrowError::TooFewShares { .. } => "escrow-too-few-shares",
            EscrowError::WrapDoesNotOpen => "escrow-wrap-does-not-open",
            EscrowError::NoRecovery => "escrow-no-recovery",
            EscrowError::RecoveryRunning => "escrow-recovery-running",
            EscrowError::Attestation(_) => "escrow-attestation",
            EscrowError::ReleaseNotBound => "escrow-release-not-bound",
            EscrowError::OfficerNotListed => "escrow-officer-not-listed",
            EscrowError::OfficerSignature => "escrow-officer-signature",
            EscrowError::RepeatedShare(_) => "escrow-repeated-share",
            EscrowError::ShareDoesNotOpen => "escrow-share-does-not-open",
            EscrowError::AuditSignature => "escrow-audit-signature",
            EscrowError::Sink(_) => "escrow-sink",
        }
    }
}

#[cfg(test)]
#[path = "error_test.rs"]
mod error_test;
