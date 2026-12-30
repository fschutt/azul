//! The typed errors of azlin-regbase (planning/architecture.md section 1.4 rule 4 "Everything has
//! a limit, stated up front"; section 5.3 "pseudonymous" ids; section 2.4 "device key").
//!
//! Every refusal is a typed value that names what was refused and nothing of the refused bytes: no
//! error carries a key, a signature or a sealed blob (QUALITY rule 26). A refusal of a bound does
//! not truncate: the value is not made.

use azlin_keys::EntropyError;

/// Why a text is not an id: an id has exactly one spelling, lower-case hex digits of the id's
/// length and nothing else (no upper case, no whitespace, no `0x`, no other length).
///
/// Implements planning/architecture.md section 5.3 (ids are opaque and pseudonymous).
///
/// Caller: `parse_hex` and `FromStr` of every id of this crate; S9b (the text of a token).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum IdParseError {
    /// The text does not have exactly twice the id's number of bytes in characters.
    #[error("an id has exactly twice its byte length in hex digits")]
    Length,
    /// A character that is not a lower-case hex digit.
    #[error("an id is lower-case hex digits only")]
    BadDigit,
}

/// Why a value could not be made within its bound: the bounded newtypes of
/// [`crate::bytes`] refuse, they never truncate.
///
/// Implements planning/architecture.md section 1.4 rule 4 (limits are stated up front).
///
/// Caller: every constructor of [`crate::bytes`] and [`crate::anchors::AnchorSet::check`]; the
/// rows of azlin-registry (S9a), S9c (sealed blobs), S9d (features, regions).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum BoundError {
    /// A byte string longer than its limit.
    #[error("{what}: {len} bytes, the most is {max}")]
    TooLong {
        /// Which type refused.
        what: &'static str,
        /// The length offered.
        len: usize,
        /// The limit.
        max: usize,
    },
    /// A set with more items than its limit.
    #[error("{what}: {count} items, the most is {max}")]
    TooMany {
        /// Which type refused.
        what: &'static str,
        /// The count offered.
        count: usize,
        /// The limit.
        max: usize,
    },
    /// Trusted keys that say of no map that it named them.
    #[error("the keys do not say which map names them")]
    KeysWithoutMap,
    /// A byte string that is not exactly the length its suite gives.
    #[error("{what}: {len} bytes, the suite gives {want}")]
    WrongLength {
        /// Which type refused.
        what: &'static str,
        /// The length offered.
        len: usize,
        /// The length the suite gives.
        want: usize,
    },
    /// A suite that is unknown, that is weaker than the one for our documents, that is for root keys only, or that
    /// cannot both seal and sign.
    #[error(
        "{what}: suite {suite} is not a suite of the registry that seals and signs our documents"
    )]
    UnknownSuite {
        /// Which type refused.
        what: &'static str,
        /// The suite id offered.
        suite: u16,
    },
    /// Bytes of the right length that are no usable public key.
    #[error("{what}: the bytes are no public key")]
    BadKey {
        /// Which type refused.
        what: &'static str,
    },
    /// A byte string that must not be empty.
    #[error("{what}: must not be empty")]
    Empty {
        /// Which type refused.
        what: &'static str,
    },
    /// A text with a byte outside printable ASCII (or, for a word, outside lower-case letters,
    /// digits and underscore).
    #[error("{what}: not an allowed character")]
    BadChar {
        /// Which type refused.
        what: &'static str,
    },
}

/// Why bytes are not the signature set of a document. A set has exactly one signature for each
/// algorithm of its suite: a document with one signature of two is refused here, before any key is
/// looked up.
///
/// Caller: `SignatureSet::from_bytes`; the decoders of azlin-creds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SetError {
    /// The bytes are no signature set, or its signatures stand in another order.
    #[error("the bytes are no signature set")]
    Malformed,
    /// No document may be signed under this suite: it is unknown, weaker, or kept for root keys.
    #[error("no document may be signed under suite {0}")]
    Suite(u16),
    /// An algorithm of the suite has no signature in the set.
    #[error("the set lacks a signature its suite requires")]
    Missing,
    /// The set is longer or shorter than its suite says.
    #[error("the set has {len} bytes, its suite gives {want}")]
    Length {
        /// The length of the set.
        len: usize,
        /// The length the suite gives.
        want: usize,
    },
}

/// Why a secret key was not made, not read or did not sign.
///
/// Caller: `DocumentKey`; azlin-creds' `SeedSigner`, the voters of azlin-registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum KeyFault {
    /// The random source failed: there is no key and no signature without it.
    #[error("the random source failed: {0}")]
    Entropy(EntropyError),
    /// The bytes are not the seeds of a key a document may be signed with.
    #[error("the bytes are no secret key of a document signer")]
    BadSecret,
    /// The domain is not well formed (1 to 64 printable ASCII bytes, no NUL).
    #[error("the signature domain is not well formed")]
    BadDomain,
    /// The crypto library refused to sign.
    #[error("the signature could not be made")]
    Refused,
}

/// Why the signature of a hardware key is not accepted. A device may have a second key inside a
/// chip; when its row or its credential NAMES that key, the signature must be there and must be good.
///
/// Caller: `check_hardware`; `ProofError::Hardware`, azlin-creds' `CredError::Proof`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum HardwareRefusal {
    /// A hardware key is named and its signature is not there.
    #[error("a hardware key is named and its signature is missing")]
    Missing,
    /// A hardware key is named and the signature is not one of it over these bytes.
    #[error("the signature of the hardware key does not verify")]
    Wrong,
    /// There is a signature of a hardware key and no such key is named. It is refused and not skipped:
    /// whoever sent it believes it was checked.
    #[error("no hardware key is named and one signed")]
    NotNamed,
}

/// Why a key proof does not hold (planning/architecture.md section 2.4 "refresh: device key or
/// token"). The refusal of the device's own signature is one word: it says nothing about which part
/// (purpose, account, subject, connection, signature, key) failed. `OtherKey`, `Missing` and `NotNamed`
/// are answers to a `hello` only: a refresh is checked with the key of the registry's row.
///
/// Caller: `verify_key_proof`, `verify_hello_proof`; S9b (device and app refresh), S9c
/// (`device_enroll_finish`), the connection handler (`hello`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ProofError {
    /// The signature set does not verify under the key for exactly this purpose, account, subject and
    /// connection.
    #[error("the key proof does not verify")]
    Bad,
    /// The proof is made with another key than the one the credential names.
    #[error("the key proof is made with another key than the one named")]
    OtherKey,
    /// A credential names the key of its holder, and no proof came on the connection.
    #[error("the credential names a key and no proof came")]
    Missing,
    /// A proof came with a credential that names no key: there is nothing to check it with, and
    /// whoever sent it believes it was checked.
    #[error("a key proof came and the credential names no key")]
    NotNamed,
    /// The device's own signature verifies, and the one of its hardware key is refused.
    #[error("the key proof is refused: {0}")]
    Hardware(#[from] HardwareRefusal),
}

/// Why a text is not a client version `major.minor.patch`.
///
/// Caller: `ClientVersion::parse`; S9b (`client_too_old` against `reg_account.min_client`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum VersionError {
    /// Not three dot-separated numbers.
    #[error("a version is major.minor.patch")]
    Shape,
    /// A part that is not a plain decimal number below 65,536 (no sign, no leading zero).
    #[error("a version part is a plain decimal number below 65536")]
    Number,
}
