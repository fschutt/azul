//! Every way a drop is refused. The `code` is stable and short; the apps own the words.

use std::fmt;

/// Why a seal, an open or a read of a hand-over file did not work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropError {
    /// The random source failed. Nothing was sealed.
    Entropy,
    /// The public key is not a valid bundle of its suite.
    BadPublicKey,
    /// The secret key is not 96 bytes.
    BadSecretKey,
    /// The public key is of low order: it would key nothing.
    NonContributory,
    /// The post-quantum half refused.
    Kem,
    /// The plaintext (or the sealed file) is over the cap, which is named.
    TooLarge { max: usize },
    /// The bytes end before the format says they do.
    Truncated,
    /// The first three bytes are not `AZX`.
    BadMagic,
    /// A kind this opener does not read (the kind byte).
    WrongKind(u8),
    /// A format version this opener does not read.
    UnknownFormat(u8),
    /// A flag this opener does not know is set (the flags byte).
    UnknownFlags(u8),
    /// A suite this crate does not know. Never guessed, never skipped.
    UnknownSuite(u16),
    /// A suite this crate knows but the caller did not list as accepted.
    Refused(u16),
    /// The drop is sealed to another key than this one.
    WrongKey,
    /// The authentication failed: a changed byte, another context or another key.
    Auth,
    /// The key derivation failed.
    Kdf,
    /// The text inside the drop is not what a drop holds (the reason).
    BadPlain(&'static str),
    /// A file or object name that is not 32 lowercase hexadecimal digits.
    BadName,
    /// A hand-over file (an ack, a key record) that does not parse or does not add up (the reason).
    BadRecord(&'static str),
}

impl DropError {
    /// A stable code for a log line or a check output.
    #[must_use]
    pub fn code(&self) -> String {
        match self {
            DropError::Entropy => "entropy".to_string(),
            DropError::BadPublicKey => "bad-public-key".to_string(),
            DropError::BadSecretKey => "bad-secret-key".to_string(),
            DropError::NonContributory => "non-contributory".to_string(),
            DropError::Kem => "kem".to_string(),
            DropError::TooLarge { max } => format!("too-large:{max}"),
            DropError::Truncated => "truncated".to_string(),
            DropError::BadMagic => "bad-magic".to_string(),
            DropError::WrongKind(k) => format!("wrong-kind:{k}"),
            DropError::UnknownFormat(v) => format!("unknown-format:{v}"),
            DropError::UnknownFlags(f) => format!("unknown-flags:{f}"),
            DropError::UnknownSuite(s) => format!("drop-suite-unknown:{s}"),
            DropError::Refused(s) => format!("suite-refused:{s}"),
            DropError::WrongKey => "wrong-key".to_string(),
            DropError::Auth => "auth".to_string(),
            DropError::Kdf => "kdf".to_string(),
            DropError::BadPlain(why) => format!("bad-plain:{why}"),
            DropError::BadName => "bad-name".to_string(),
            DropError::BadRecord(why) => format!("bad-record:{why}"),
        }
    }
}

impl fmt::Display for DropError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.code())
    }
}

impl std::error::Error for DropError {}
