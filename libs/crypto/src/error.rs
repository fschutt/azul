//! The one error type. It carries a stable machine CODE and the numbers that matter; the words for
//! a person belong to the app (strict l10n). `Display` prints the code and the numbers only.

use core::fmt;

use crate::ids::SuiteId;
use crate::policy::Diagnostic;

/// What can go wrong. Nothing here panics; every input is checked and capped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CryptoError {
    /// The suite id is not in the registry of this build. Never guessed, never skipped.
    UnknownSuite(u16),
    /// The algorithm id is not known to this build.
    UnknownAlg(u16),
    /// The suite is known and reserved: its id exists, this build has no implementation.
    Unsupported { suite: SuiteId, what: &'static str },
    /// The policy refuses the suite (too weak, deprecated for writing, not in the accept list,
    /// forbidden). The diagnostic names both sides and the setting that would allow it.
    Refused(Diagnostic),
    /// The authentication tag or a signature check failed.
    AuthFailed,
    /// The input is not what its format says (the code names the field).
    Malformed(&'static str),
    /// An input is larger than its cap. `what` names the input; the cap can be raised in the limits.
    TooLarge { what: &'static str, len: usize, max: usize },
    /// A key is not valid (wrong length, not on the curve, not canonical, not contributory).
    BadKey(&'static str),
    /// The key given to `open` is not the one the envelope was sealed to.
    WrongKey,
    /// The random source failed. Nothing is produced without randomness.
    Rng,
    /// A cost parameter is outside what the caller allowed.
    CostOutOfRange { what: &'static str, value: u64, min: u64, max: u64 },
}

impl CryptoError {
    /// A stable code for logs and for the app's word table.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            CryptoError::UnknownSuite(_) => "crypto-unknown-suite",
            CryptoError::UnknownAlg(_) => "crypto-unknown-alg",
            CryptoError::Unsupported { .. } => "crypto-unsupported",
            CryptoError::Refused(_) => "crypto-refused",
            CryptoError::AuthFailed => "crypto-auth-failed",
            CryptoError::Malformed(_) => "crypto-malformed",
            CryptoError::TooLarge { .. } => "crypto-too-large",
            CryptoError::BadKey(_) => "crypto-bad-key",
            CryptoError::WrongKey => "crypto-wrong-key",
            CryptoError::Rng => "crypto-rng",
            CryptoError::CostOutOfRange { .. } => "crypto-cost-out-of-range",
        }
    }
}

impl fmt::Display for CryptoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.code())?;
        match self {
            CryptoError::UnknownSuite(n) => write!(f, " suite={n}"),
            CryptoError::UnknownAlg(n) => write!(f, " alg={n}"),
            CryptoError::Unsupported { suite, what } => write!(f, " suite={suite} what={what}"),
            CryptoError::Refused(d) => write!(f, " {}", d.code),
            CryptoError::Malformed(field) | CryptoError::BadKey(field) => write!(f, " field={field}"),
            CryptoError::TooLarge { what, len, max } => write!(f, " what={what} len={len} max={max}"),
            CryptoError::CostOutOfRange { what, value, min, max } => {
                write!(f, " what={what} value={value} min={min} max={max}")
            }
            CryptoError::AuthFailed | CryptoError::WrongKey | CryptoError::Rng => Ok(()),
        }
    }
}

impl std::error::Error for CryptoError {}

/// The random source failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RngError;

impl fmt::Display for RngError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("crypto-rng")
    }
}

impl std::error::Error for RngError {}

impl From<RngError> for CryptoError {
    fn from(_: RngError) -> Self {
        CryptoError::Rng
    }
}
