//! The names of the log's vocabulary: key names and log origins (C2SP `signed-note` and `tlog-cosignature`),
//! the 4-byte key hash and the two signature types (planning/architecture.md section 2.20).
//!
//! A name is checked once, when it is made, so the rest of the crate can trust it: non-empty, at most
//! [`MAX_NAME_BYTES`] bytes (the cosigner-name limit of `tlog-cosignature`), no Unicode space, no plus
//! sign, no control character below U+0020 (`signed-note`: key names "MUST NOT contain any Unicode spaces
//! or plus (U+002B) characters"; `tlog-cosignature`: "containing no Unicode spaces, plus characters
//! (U+002B), or control characters (those below U+0020)"). A log's origin is built by the same rule:
//! "Logs are also identified by strings following the above construction".

use std::fmt;

use azul_crypto::hash::{sha256_parts, sha384_parts};
use azul_crypto::policy::Policy;
use azul_crypto::{registry, SuiteId};

/// The longest key name or origin in bytes (C2SP `tlog-cosignature`: "at most 255 bytes long"; the brief's
/// 64 and 128 are drift row X-DELTA-W1S45C-9).
pub const MAX_NAME_BYTES: usize = 255;

/// The log origin of Azlin's release log (architecture 2.20), the default of this crate.
pub const DEFAULT_ORIGIN: &str = "azlin.io/release-log/v1";

/// Why a key name or an origin is refused. Never a string: a caller decides on the variant.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NameError {
    /// The name is empty.
    Empty,
    /// The name is longer than [`MAX_NAME_BYTES`].
    TooLong,
    /// The name contains a Unicode space (a space would end the name in a signature line).
    Space,
    /// The name contains a plus sign (it separates the parts of a verifier key).
    Plus,
    /// The name contains a control character below U+0020.
    Control,
}

impl fmt::Display for NameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            NameError::Empty => "the name is empty",
            NameError::TooLong => "the name is longer than 255 bytes",
            NameError::Space => "the name contains a space",
            NameError::Plus => "the name contains a plus sign",
            NameError::Control => "the name contains a control character",
        })
    }
}

impl std::error::Error for NameError {}

fn check_name(name: &str) -> Result<(), NameError> {
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    if name.len() > MAX_NAME_BYTES {
        return Err(NameError::TooLong);
    }
    for c in name.chars() {
        if c == '+' {
            return Err(NameError::Plus);
        }
        if c.is_whitespace() {
            return Err(NameError::Space);
        }
        if u32::from(c) < 0x20 {
            return Err(NameError::Control);
        }
    }
    Ok(())
}

/// The name of a signing key as a signature line carries it: a schema-less URL such as
/// `witness.example/w1` is recommended (C2SP `signed-note`).
///
/// Caller: `note::Verifier`, `note::NoteSig`, `note::MemoryKey` and every signature line of a note.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct KeyName(String);

impl KeyName {
    /// A key name, checked once (see the module documentation).
    pub fn new(name: &str) -> Result<KeyName, NameError> {
        check_name(name)?;
        Ok(KeyName(name.to_string()))
    }

    /// The name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for KeyName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The identifier of a log: the first line of its checkpoints (C2SP `tlog-checkpoint`, as defined in
/// `tlog-cosignature`). Azlin's own log is [`Origin::azlin`].
///
/// Caller: `checkpoint::Checkpoint`, `policy::LogKey`, `witness::Witness` (one head per origin),
/// `log::Log`.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Origin(String);

impl Origin {
    /// An origin, checked once (the same rule as a key name).
    pub fn new(origin: &str) -> Result<Origin, NameError> {
        check_name(origin)?;
        Ok(Origin(origin.to_string()))
    }

    /// Azlin's release log, [`DEFAULT_ORIGIN`] (`azlin.io/release-log/v1`).
    pub fn azlin() -> Origin {
        Origin(DEFAULT_ORIGIN.to_string())
    }

    /// The origin line.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The signature types of this crate, as the byte of the key hash names them (C2SP `signed-note`, signature
/// types). The log signs with [`SigKind::Ed25519`] or [`SigKind::StrongLog`]. A witness cosigns with
/// [`SigKind::Cosignature`] or [`SigKind::StrongCosignature`].
///
/// The types `0x01` and `0x04` stay readable and writable. A log and witnesses that exist today keep
/// working.
///
/// The two strong types are new. They carry a signature set of `azlin-crypto`. Suite 3 signs with Ed25519
/// and ML-DSA-87 together, and both must verify. C2SP has no byte for them. They use the byte `0xFF`, which
/// `signed-note` reserves for "signature types without an identifier byte assigned". A longer identifier
/// "unlikely to collide" follows the byte: `azlin.io/signed-note/suite-<n>/log` or
/// `azlin.io/signed-note/suite-<n>/cosignature`, then a zero byte.
///
/// The suite number is in the identifier, so a key of one suite is never a key of another. The sizes of the
/// key and of the signature come from the suite and from no constant of this crate.
///
/// The post-quantum type `0x06` of the current C2SP texts is not built. It is ML-DSA-44 alone, one weaker
/// component (drift row X-DELTA-W1S45C-10).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum SigKind {
    /// Type `0x01`: an Ed25519 signature over the note text (the log's own signature).
    Ed25519,
    /// Type `0x04`: a timestamped Ed25519 checkpoint cosignature (`tlog-cosignature`, "cosignature/v1").
    Cosignature,
    /// Type `0xFF` and the identifier of the suite: a signature set under the suite over the note text (the
    /// log's own signature).
    StrongLog(SuiteId),
    /// Type `0xFF` and the identifier of the suite: a timestamped cosignature of the same message as
    /// type `0x04`, signed with a signature set under the suite.
    StrongCosignature(SuiteId),
}

/// The text before the suite number in the identifier of a strong type.
const STRONG_PREFIX: &str = "azlin.io/signed-note/suite-";

/// The end of the identifier of the log's strong type, after the suite number.
const STRONG_LOG_TAIL: &str = "/log";

/// The end of the identifier of the witnesses' strong type, after the suite number.
const STRONG_COSIGNATURE_TAIL: &str = "/cosignature";

/// The type byte of the types without a byte of their own (C2SP `signed-note`: "reserved for signature
/// types without an identifier byte assigned").
const TYPE_BYTE_IDENTIFIED: u8 = 0xFF;

impl SigKind {
    /// The signature type byte of the key hash. The strong types give `0xFF` and are told apart by their
    /// identifier ([`SigKind::key_material`]).
    pub const fn type_byte(self) -> u8 {
        match self {
            SigKind::Ed25519 => 0x01,
            SigKind::Cosignature => 0x04,
            SigKind::StrongLog(_) | SigKind::StrongCosignature(_) => TYPE_BYTE_IDENTIFIED,
        }
    }

    /// The classic kind a type byte names; `None` for any other byte. The byte `0xFF` names no kind alone:
    /// read it with [`SigKind::from_key_material`].
    pub const fn from_type_byte(byte: u8) -> Option<SigKind> {
        match byte {
            0x01 => Some(SigKind::Ed25519),
            0x04 => Some(SigKind::Cosignature),
            _ => None,
        }
    }

    /// Whether this is a type that signs the log's checkpoints.
    pub const fn is_log(self) -> bool {
        matches!(self, SigKind::Ed25519 | SigKind::StrongLog(_))
    }

    /// Whether this is a type of a witness's cosignature.
    pub const fn is_cosignature(self) -> bool {
        matches!(self, SigKind::Cosignature | SigKind::StrongCosignature(_))
    }

    /// The suite of a strong type; `None` for the classic types.
    pub const fn suite(self) -> Option<SuiteId> {
        match self {
            SigKind::StrongLog(suite) | SigKind::StrongCosignature(suite) => Some(suite),
            SigKind::Ed25519 | SigKind::Cosignature => None,
        }
    }

    /// The bytes that stand before the public key in the key hash and in the verifier key: the type byte, and
    /// for a strong type its identifier and a zero byte.
    pub fn prefix(self) -> Vec<u8> {
        let mut out = vec![self.type_byte()];
        let (suite, tail) = match self {
            SigKind::StrongLog(suite) => (suite, STRONG_LOG_TAIL),
            SigKind::StrongCosignature(suite) => (suite, STRONG_COSIGNATURE_TAIL),
            SigKind::Ed25519 | SigKind::Cosignature => return out,
        };
        out.extend_from_slice(STRONG_PREFIX.as_bytes());
        out.extend_from_slice(suite.0.to_string().as_bytes());
        out.extend_from_slice(tail.as_bytes());
        out.push(0);
        out
    }

    /// The key material of a verifier key: [`SigKind::prefix`] and the public key.
    pub fn key_material(self, public: &[u8]) -> Vec<u8> {
        let mut out = self.prefix();
        out.extend_from_slice(public);
        out
    }

    /// Splits key material into its kind and its public key. `None` for a type this crate does not know, an
    /// identifier that is not the canonical one of a strong type (a leading zero, a plus sign, another tail)
    /// and a missing zero byte.
    pub fn from_key_material(material: &[u8]) -> Option<(SigKind, &[u8])> {
        let (&byte, rest) = material.split_first()?;
        if byte != TYPE_BYTE_IDENTIFIED {
            return SigKind::from_type_byte(byte).map(|kind| (kind, rest));
        }
        let end = rest.iter().position(|b| *b == 0)?;
        let (identifier, public) = rest.split_at_checked(end)?;
        let (_, public) = public.split_first()?;
        let identifier = std::str::from_utf8(identifier).ok()?;
        let tail = identifier.strip_prefix(STRONG_PREFIX)?;
        let (number, tail) = tail.split_once('/')?;
        let suite = SuiteId(number.parse::<u16>().ok()?);
        let kind = match tail {
            "log" => SigKind::StrongLog(suite),
            "cosignature" => SigKind::StrongCosignature(suite),
            _ => return None,
        };
        // Only the canonical text is a name of the kind: no leading zero, no plus sign.
        (kind.prefix().get(1..)? == rest.get(..=end)?).then_some((kind, public))
    }

    /// Whether a public key of `len` bytes is the size this type takes: 32 bytes for the classic types, and
    /// for a strong type the size of the key bundle of its suite (`azul_crypto::sig::sig_public_len`).
    pub fn public_len_ok(self, len: usize) -> bool {
        match self.suite() {
            None => len == 32,
            Some(suite) => azul_crypto::sig::sig_public_len(suite).is_ok_and(|bytes| bytes == len),
        }
    }

    /// Whether the suite of a strong type may sign a note: a suite that signs, that is not for roots only
    /// (its signature set must fit a note line) and that the strongest policy of `azlin-crypto` accepts. The
    /// classic types have no suite and are always fine here.
    pub fn suite_usable(self) -> bool {
        match self.suite() {
            None => true,
            Some(suite) => {
                let signs = registry::suite(suite).is_ok_and(|s| s.can_sign() && !s.root_only);
                signs && Policy::strongest().accept.contains(&suite)
            }
        }
    }
}

/// The 4-byte key identifier of a signature line: the first 4 bytes of a hash of `name || 0x0A || type ||
/// public key` (C2SP `signed-note`; for a strong type the identifier of the type stands between the type
/// byte and the key).
///
/// The hash depends on the type. The types `0x01` and `0x04` are C2SP's, and C2SP fixes SHA-256 for them.
/// The strong types are ours, the byte `0xFF` and a name that C2SP does not define, so they use SHA-384, the
/// hash of the public ids of suite 3. A verifier is configured with the key and checks the signature (T3),
/// so the identifier only finds the key of a line.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeyHash([u8; 4]);

impl KeyHash {
    /// The key hash of a key `public` with the name `name` under the signature type `kind`.
    pub fn of(name: &KeyName, kind: SigKind, public: &[u8]) -> KeyHash {
        let prefix = kind.prefix();
        let parts: [&[u8]; 4] = [name.as_str().as_bytes(), &[0x0A], &prefix, public];
        let head = match kind.suite() {
            Some(_) => {
                let [a, b, c, d, ..] = sha384_parts(&parts);
                [a, b, c, d]
            }
            None => {
                let [a, b, c, d, ..] = sha256_parts(&parts);
                [a, b, c, d]
            }
        };
        KeyHash(head)
    }

    /// A key hash from its 4 bytes (as a signature line carries them).
    pub const fn from_bytes(bytes: [u8; 4]) -> KeyHash {
        KeyHash(bytes)
    }

    /// The 4 bytes.
    pub const fn as_bytes(&self) -> &[u8; 4] {
        &self.0
    }
}

impl fmt::Display for KeyHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in &self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for KeyHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
