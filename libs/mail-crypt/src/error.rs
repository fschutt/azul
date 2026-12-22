//! The one error type: a stable code and the numbers that matter. The words for a person are the
//! app's (en.ftl, de.ftl). Nothing of a message, a key or a passphrase is in an error.

use core::fmt;

use azul_crypto::{CryptoError, RngError};
use azul_storage::keyring::KeyringError;

/// What can go wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// An input is larger than its cap.
    TooLarge { what: &'static str, len: usize, max: usize },
    /// The input is not what its format says; the code names the place.
    Malformed(&'static str),
    /// The input is well formed and a rule refuses it (a weak algorithm, no integrity protection).
    Refused(&'static str),
    /// None of the own keys opens the message, or the key asked for is not there.
    KeyMissing,
    /// The passphrase or the recovery code does not open the key.
    WrongPassphrase,
    /// The encrypted data was altered or is cut off: nothing of it is shown.
    Damaged,
    /// This build has no engine for the kind of message.
    NoEngine,
    /// The system keyring did not answer.
    Keyring(KeyringError),
    /// A file could not be read or written.
    Io(std::io::ErrorKind),
    /// The random source failed.
    Rng,
}

impl Error {
    /// A stable code for logs and for the app's word table.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Error::TooLarge { .. } => "crypt-too-large",
            Error::Malformed(_) => "crypt-malformed",
            Error::Refused(_) => "crypt-refused",
            Error::KeyMissing => "crypt-key-missing",
            Error::WrongPassphrase => "crypt-wrong-passphrase",
            Error::Damaged => "crypt-damaged",
            Error::NoEngine => "crypt-no-engine",
            Error::Keyring(_) => "crypt-keyring",
            Error::Io(_) => "crypt-io",
            Error::Rng => "crypt-rng",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())?;
        match self {
            Error::TooLarge { what, len, max } => write!(f, " what={what} len={len} max={max}"),
            Error::Malformed(place) | Error::Refused(place) => write!(f, " at={place}"),
            Error::Keyring(why) => write!(f, " {why}"),
            Error::Io(kind) => write!(f, " {kind}"),
            _ => Ok(()),
        }
    }
}

impl std::error::Error for Error {}

impl From<RngError> for Error {
    fn from(_: RngError) -> Error {
        Error::Rng
    }
}

impl From<KeyringError> for Error {
    fn from(why: KeyringError) -> Error {
        Error::Keyring(why)
    }
}

impl From<std::io::Error> for Error {
    fn from(why: std::io::Error) -> Error {
        Error::Io(why.kind())
    }
}

impl From<CryptoError> for Error {
    fn from(why: CryptoError) -> Error {
        match why {
            CryptoError::TooLarge { what, len, max } => Error::TooLarge { what, len, max },
            CryptoError::Malformed(place) => Error::Malformed(place),
            CryptoError::AuthFailed | CryptoError::WrongKey => Error::Damaged,
            CryptoError::Rng => Error::Rng,
            _ => Error::Refused("crypto"),
        }
    }
}

/// `Ok` when `len` is at most `max`.
///
/// # Errors
///
/// `TooLarge` naming `what`.
pub fn cap(what: &'static str, len: usize, max: usize) -> Result<(), Error> {
    if len <= max {
        Ok(())
    } else {
        Err(Error::TooLarge { what, len, max })
    }
}
