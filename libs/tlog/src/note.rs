//! Signed notes: the text format of every signature the log carries (C2SP `signed-note`;
//! planning/architecture.md section 2.20, "the C2SP witness protocol").
//!
//! A note is a text that ends in a newline, one blank line and one or more signature lines
//! `— <key name> <base64(key hash (4 bytes) || signature)>`. The parse is strict (T2): the text is valid
//! UTF-8 without a control character below U+0020 other than the newline, at most [`MAX_TEXT_BYTES`]; the
//! text is separated from the signatures by the LAST empty line; at most [`MAX_SIGNATURES`] signature
//! lines; canonical base64; a key name without a space or a plus sign; no two lines with the same name AND
//! key hash (C2SP `tlog-checkpoint`: "there MUST NOT be multiple signature lines with both the same key
//! name and the same key id"); nothing after the last signature line.
//!
//! Verification follows `signed-note` word for word (T5): a signature from an unknown key is ignored
//! "even if they share a name or ID (but not both) with a known key"; "if the key name and ID match a known
//! key, verifiers MUST verify the signature", and a known key whose signature fails rejects the whole note;
//! a note with no signature of a known key is rejected. The signature type is part of the key hash (T3,
//! T9): the log's type `0x01` and a witness's type `0x04` are two different keys even for one public key.
//!
//! Four types are built. `0x01` (Ed25519) and `0x04` (timestamped cosignature) stay readable and writable.
//!
//! The strong types ([`SigKind::StrongLog`], [`SigKind::StrongCosignature`]) carry a signature set of
//! `azlin-crypto` (CRYPTO-38). Suite 3 signs with Ed25519 and ML-DSA-87 together. A signature verifies only
//! when both verify. The payload is the binary signature set. Its length is the one
//! `azul_crypto::sig::sigset_len` gives for the suite.
//!
//! Every size limit of a note follows the largest signature set of the registry ([`max_sig_payload`]). A
//! new suite changes the limits. No constant has to change.
//!
//! # Two halves in one line
//!
//! The checkpoint of a new log is signed with two signatures, Ed25519 and ML-DSA-87, and a verifier needs
//! both. They are written as ONE signature line of a strong type. The payload of the line is the signature
//! set of the suite: a header, and one record for each half in the order of the suite.
//!
//! Two lines were the other form. In a note every line is a signature on its own. A line with the Ed25519
//! half alone is a valid line, so a relay could strip the ML-DSA line and leave a note that a verifier with
//! only the Ed25519 key accepts. Nothing in the note format ties two lines together. In one line the halves
//! cannot be taken apart:
//!
//! - the key hash and the verifier key name the bundle of both public keys, so one line has one key;
//! - the set has the exact length of its suite and the suite of its key, so a half cannot be cut off or
//!   added, and a set of another suite is refused;
//! - the records are the components of the suite in the order of the suite, so a swap of the halves is
//!   refused and one signature has one byte form;
//! - each half signs a text that names the suite, the domain and the algorithm, version and key id of both
//!   halves, so a half cannot be moved to a weaker suite or to another place;
//! - the verifier checks every half, and one bad half is a bad signature of the whole note.
//!
//! A log of a tree algorithm other than 1 is signed and cosigned with these types only
//! ([`sign_checkpoint`](crate::sign_checkpoint), [`Policy`](crate::Policy)). The consequences for the
//! witnesses are in the crate documentation.
//!
//! Seam: the first callers are `policy::Policy::check` (nodes' check 8, S45-INT-2) and
//! `witness::Witness::add_checkpoint` (the operator's cosignature round, S45-INT-1). A key that holds a
//! secret is a [`NoteSigner`]: [`MemoryKey`] here, the Keychain-backed signer of AzCtl (Touch ID) in
//! S45-INT-1.

use std::fmt;

use std::cell::RefCell;

use azul_crypto::compat::{
    ed25519_from_seed, ed25519_public_check, ed25519_verify_strict, Ed25519Pair, Ed25519Public,
};
use azul_crypto::ids::ED25519;
use azul_crypto::sig::{
    self, sig_keygen, sigset_len, sigset_len_max, SigSet, SigningKeys, VerifyKeys,
};
use azul_crypto::{registry, CryptoError, Policy, Rng, SuiteId};

use crate::codec::{b64_decode, b64_encode, hex_decode, hex_encode};
use crate::cosign::cosignature_message;
use crate::names::{KeyHash, KeyName, NameError, SigKind, MAX_NAME_BYTES};
use crate::time::UnixTime;

/// The longest note text in bytes (architecture 1.4 rule 4; brief section 5).
pub const MAX_TEXT_BYTES: usize = 16 * 1024;

/// The most signature lines of a note (C2SP `signed-note`: "MUST accept at least up to 16 signatures").
pub const MAX_SIGNATURES: usize = 16;

/// The domain of the signature set of a strong log signature.
pub(crate) const LOG_DOMAIN: &str = "azlin-tlog-note-log-v1";

/// The domain of the signature set of a strong cosignature.
pub(crate) const COSIGNATURE_DOMAIN: &str = "azlin-tlog-note-cosignature-v1";

/// The bytes of the time in front of the signature of a cosignature.
const TIME_BYTES: usize = 8;

/// The longest signature payload in bytes (the bytes after the 4-byte key hash): the time of a cosignature
/// and the longest signature set that an ordinary record may carry (4,765 bytes for suite 3). The number
/// comes from the registry of `azlin-crypto`, never from a constant of this crate.
pub fn max_sig_payload() -> usize {
    // A classic cosignature is 8 + 64 bytes: the floor keeps it in even if the registry were empty.
    TIME_BYTES + sigset_len_max().max(64)
}

/// The longest signature line: the em dash and its space (4 bytes), a name, a space, base64 of the key hash
/// and the longest payload, the newline.
fn max_sig_line() -> usize {
    4 + MAX_NAME_BYTES + 1 + (4 + max_sig_payload()).div_ceil(3) * 4 + 1
}

/// The longest note in bytes: the text, the blank line and [`MAX_SIGNATURES`] signature lines.
pub fn max_note_bytes() -> usize {
    MAX_TEXT_BYTES + 1 + MAX_SIGNATURES * max_sig_line()
}

/// The longest public key a verifier key may carry: the largest key bundle of a suite that may sign a note,
/// and never less than the 32 bytes of an Ed25519 key.
fn max_public_len() -> usize {
    registry::suites()
        .iter()
        .map(|suite| suite.id)
        .filter(|id| SigKind::StrongLog(*id).suite_usable())
        .filter_map(|id| sig::sig_public_len(id).ok())
        .fold(32, usize::max)
}

/// The longest verifier key text: a name, the two plus signs, the hex key hash, and the base64 of the type
/// byte, its identifier (at most 64 bytes) and the longest public key.
fn max_vkey_bytes() -> usize {
    MAX_NAME_BYTES + 2 + 8 + (1 + 64 + max_public_len()).div_ceil(3) * 4
}

/// The dash and the space that start a signature line.
const DASH: &str = "\u{2014} ";

/// Why a signer did not sign. Never a string.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SignError {
    /// The signer refused (a person declined the Touch ID prompt, a policy said no).
    Refused,
    /// The signer cannot be reached now (a locked keychain, a missing device).
    Unavailable,
    /// The text handed to a cosigner is not a checkpoint text.
    NotACheckpoint,
    /// The checkpoint is of a tree algorithm other than 1 and the key is not a strong key. A log of such a
    /// tree is signed and cosigned with both halves of a strong suite, never with one.
    NeedsStrongKey,
}

impl fmt::Display for SignError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SignError::Refused => "the signer refused to sign",
            SignError::Unavailable => "the signer cannot be reached",
            SignError::NotACheckpoint => "the text to cosign is not a checkpoint text",
            SignError::NeedsStrongKey => {
                "a checkpoint of this tree algorithm needs a strong key with both signature halves"
            }
        })
    }
}

impl std::error::Error for SignError {}

/// Why a note was refused, did not verify, or could not be made. Never a string.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum NoteError {
    /// The text is longer than [`MAX_TEXT_BYTES`], a signature payload longer than [`max_sig_payload`], the
    /// note longer than [`max_note_bytes`], or a verifier key text too long.
    TooLarge,
    /// More than [`MAX_SIGNATURES`] signature lines.
    TooMany,
    /// The bytes are not valid UTF-8.
    NotUtf8,
    /// A control character below U+0020 other than the newline (a carriage return included).
    ControlCharacter,
    /// The note does not end in a newline.
    NoFinalNewline,
    /// There is no empty line between the text and the signatures.
    NoBlankLine,
    /// The text holds nothing but newlines.
    EmptyText,
    /// The note has no signature line.
    NoSignature,
    /// A line after the blank line does not start with the em dash and a space.
    NotASignatureLine,
    /// A signature line has no space between the key name and the signature.
    MissingSpace,
    /// A key name that breaks the name rule.
    BadName(NameError),
    /// The signature is not canonical standard base64 with padding.
    BadBase64,
    /// The signature decodes to 4 bytes or fewer: a key hash and no signature.
    ShortPayload,
    /// Two signature lines with the same key name and the same key hash.
    DuplicateSignature,
    /// A signature of a known key does not verify (the whole note is refused).
    BadSignature {
        /// The key whose signature failed.
        name: KeyName,
    },
    /// No signature of a known key is present.
    NoKnownSignature,
    /// A configured public key is not usable: an Ed25519 key that is not on the curve or is of small order, a
    /// strong key of the wrong size, or a suite that may not sign a note.
    BadKey,
    /// A verifier key text is malformed.
    BadVkey,
    /// A signer failed.
    Sign(SignError),
}

impl fmt::Display for NoteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoteError::TooLarge => f.write_str("the note or a part of it is too large"),
            NoteError::TooMany => f.write_str("the note has more than 16 signature lines"),
            NoteError::NotUtf8 => f.write_str("the note is not valid UTF-8"),
            NoteError::ControlCharacter => f.write_str("the note has a control character"),
            NoteError::NoFinalNewline => f.write_str("the note does not end in a newline"),
            NoteError::NoBlankLine => {
                f.write_str("no empty line between the text and the signatures")
            }
            NoteError::EmptyText => f.write_str("the note text is empty"),
            NoteError::NoSignature => f.write_str("the note has no signature"),
            NoteError::NotASignatureLine => {
                f.write_str("a line after the text is not a signature line")
            }
            NoteError::MissingSpace => {
                f.write_str("a signature line has no space before the signature")
            }
            NoteError::BadName(error) => write!(f, "a key name is refused: {error}"),
            NoteError::BadBase64 => f.write_str("a signature is not canonical base64"),
            NoteError::ShortPayload => f.write_str("a signature has no bytes after the key hash"),
            NoteError::DuplicateSignature => {
                f.write_str("two signature lines have the same key name and hash")
            }
            NoteError::BadSignature { name } => {
                write!(f, "the signature of {name} does not verify")
            }
            NoteError::NoKnownSignature => f.write_str("no signature of a known key"),
            NoteError::BadKey => f.write_str("a configured public key is not usable"),
            NoteError::BadVkey => f.write_str("a verifier key text is malformed"),
            NoteError::Sign(error) => write!(f, "signing failed: {error}"),
        }
    }
}

impl std::error::Error for NoteError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            NoteError::BadName(error) => Some(error),
            NoteError::Sign(error) => Some(error),
            _ => None,
        }
    }
}

/// One signature line of a note: the key's name, its 4-byte key hash and the signature bytes (an Ed25519
/// signature of 64 bytes for type `0x01`, a time and a signature of 72 bytes for type `0x04`, a signature
/// set for a strong log type, a time and a signature set for a strong cosignature).
///
/// Seam: made by [`NoteSigner`]s and [`Cosigner`](crate::Cosigner)s; first callers outside the crate are
/// S45-INT-1 (AzCtl's cosignature round).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct NoteSig {
    name: KeyName,
    hash: KeyHash,
    payload: Vec<u8>,
}

impl NoteSig {
    /// A signature line from its parts; the payload (the bytes after the key hash) is 1 to
    /// [`max_sig_payload`] bytes.
    pub fn new(name: KeyName, hash: KeyHash, payload: Vec<u8>) -> Result<NoteSig, NoteError> {
        if payload.is_empty() {
            return Err(NoteError::ShortPayload);
        }
        if payload.len() > max_sig_payload() {
            return Err(NoteError::TooLarge);
        }
        Ok(NoteSig {
            name,
            hash,
            payload,
        })
    }

    /// A signature line whose payload is known to be in bounds (an Ed25519 signature this crate just made: 64
    /// or 72 bytes).
    pub(crate) fn raw(name: KeyName, hash: KeyHash, payload: Vec<u8>) -> NoteSig {
        NoteSig {
            name,
            hash,
            payload,
        }
    }

    /// The key's name.
    pub fn name(&self) -> &KeyName {
        &self.name
    }

    /// The key hash of the line.
    pub fn key_hash(&self) -> KeyHash {
        self.hash
    }

    /// The signature bytes after the key hash.
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }
}

/// A signed note: a text and its signature lines. Made only by [`Note::new`], [`Note::parse`] and
/// [`Note::with_sig`], so every note holds the invariants of the module documentation.
///
/// Seam: the first callers are `checkpoint::sign_checkpoint` and `policy::Policy::check` (S45-INT-1, S45-INT-2).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Note {
    text: String,
    sigs: Vec<NoteSig>,
}

impl Note {
    /// A note from a text and its signatures: the text ends in a newline, is not empty and has no control
    /// character below U+0020 other than the newline, at most [`MAX_TEXT_BYTES`]; one to
    /// [`MAX_SIGNATURES`] signatures without a duplicate name-and-hash pair.
    pub fn new(text: String, sigs: Vec<NoteSig>) -> Result<Note, NoteError> {
        if text.len() > MAX_TEXT_BYTES {
            return Err(NoteError::TooLarge);
        }
        if text.bytes().any(|b| b < 0x20 && b != b'\n') {
            return Err(NoteError::ControlCharacter);
        }
        if !text.ends_with('\n') {
            return Err(NoteError::NoFinalNewline);
        }
        if text.bytes().all(|b| b == b'\n') {
            return Err(NoteError::EmptyText);
        }
        if sigs.is_empty() {
            return Err(NoteError::NoSignature);
        }
        if sigs.len() > MAX_SIGNATURES {
            return Err(NoteError::TooMany);
        }
        for (i, sig) in sigs.iter().enumerate() {
            let duplicate = sigs
                .iter()
                .skip(i + 1)
                .any(|other| other.name == sig.name && other.hash == sig.hash);
            if duplicate {
                return Err(NoteError::DuplicateSignature);
            }
        }
        Ok(Note { text, sigs })
    }

    /// The same note with one more signature line (a cosignature a witness returned).
    pub fn with_sig(&self, sig: NoteSig) -> Result<Note, NoteError> {
        let mut sigs = self.sigs.clone();
        sigs.push(sig);
        Note::new(self.text.clone(), sigs)
    }

    /// The text, with its last newline (the bytes every signature covers).
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The signature lines, in the order of the note.
    pub fn sigs(&self) -> &[NoteSig] {
        &self.sigs
    }

    /// The note as bytes: the text, the empty line and one line per signature.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = String::with_capacity(self.text.len() + 1 + self.sigs.len() * 200);
        out.push_str(&self.text);
        out.push('\n');
        for sig in &self.sigs {
            out.push_str(DASH);
            out.push_str(sig.name.as_str());
            out.push(' ');
            let mut raw = Vec::with_capacity(4 + sig.payload.len());
            raw.extend_from_slice(sig.hash.as_bytes());
            raw.extend_from_slice(&sig.payload);
            out.push_str(&b64_encode(&raw));
            out.push('\n');
        }
        out.into_bytes()
    }

    /// Parses a note strictly (see the module documentation); `parse(to_bytes(n)) == n`.
    pub fn parse(bytes: &[u8]) -> Result<Note, NoteError> {
        if bytes.len() > max_note_bytes() {
            return Err(NoteError::TooLarge);
        }
        let all = std::str::from_utf8(bytes).map_err(|_| NoteError::NotUtf8)?;
        if all.bytes().any(|b| b < 0x20 && b != b'\n') {
            return Err(NoteError::ControlCharacter);
        }
        if !all.ends_with('\n') {
            return Err(NoteError::NoFinalNewline);
        }
        let split = all.rfind("\n\n").ok_or(NoteError::NoBlankLine)?;
        let (text, rest) = all
            .split_at_checked(split + 1)
            .ok_or(NoteError::NoBlankLine)?;
        let signatures = rest.strip_prefix('\n').ok_or(NoteError::NoBlankLine)?;
        if text.len() > MAX_TEXT_BYTES {
            return Err(NoteError::TooLarge);
        }
        if signatures.is_empty() {
            return Err(NoteError::NoSignature);
        }
        let signatures = signatures
            .strip_suffix('\n')
            .ok_or(NoteError::NoFinalNewline)?;
        let mut sigs = Vec::new();
        for line in signatures.split('\n') {
            if sigs.len() == MAX_SIGNATURES {
                return Err(NoteError::TooMany);
            }
            sigs.push(parse_signature_line(line)?);
        }
        Note::new(text.to_string(), sigs)
    }

    /// Verifies the note against `known` keys, as C2SP `signed-note` says: signatures of unknown keys are
    /// ignored; a signature whose key name and key hash match a known key MUST verify, else the whole note
    /// is refused ([`NoteError::BadSignature`]); with no signature of a known key the note is refused
    /// ([`NoteError::NoKnownSignature`]). Returns one [`Verified`] per known key that signed, in the order
    /// of `known`. A key of a cosignature kind verifies the signed time as well.
    ///
    /// Seam: first caller is S45-INT-1 (AzCtl checks its own note before it publishes).
    pub fn verify(&self, known: &[Verifier]) -> Result<Vec<Verified>, NoteError> {
        let mut out = Vec::new();
        for verifier in known {
            let key = Known::new(verifier).map_err(|_| NoteError::BadKey)?;
            let Some(line) = key.find(self) else {
                continue;
            };
            match key.check(&self.text, line) {
                Some(Check::Log) => out.push(Verified {
                    name: verifier.name.clone(),
                    kind: verifier.kind,
                    time: None,
                }),
                Some(Check::Cosigned(time)) => out.push(Verified {
                    name: verifier.name.clone(),
                    kind: verifier.kind,
                    time: Some(time),
                }),
                None => {
                    return Err(NoteError::BadSignature {
                        name: verifier.name.clone(),
                    })
                }
            }
        }
        if out.is_empty() {
            return Err(NoteError::NoKnownSignature);
        }
        Ok(out)
    }
}

fn parse_signature_line(line: &str) -> Result<NoteSig, NoteError> {
    let rest = line
        .strip_prefix(DASH)
        .ok_or(NoteError::NotASignatureLine)?;
    let (name, encoded) = rest.rsplit_once(' ').ok_or(NoteError::MissingSpace)?;
    let name = KeyName::new(name).map_err(NoteError::BadName)?;
    // Bound the decode before it runs: 4 bytes of key hash and the longest payload.
    if encoded.len() > (4 + max_sig_payload()).div_ceil(3) * 4 {
        return Err(NoteError::TooLarge);
    }
    let raw = b64_decode(encoded).ok_or(NoteError::BadBase64)?;
    let (hash, payload) = raw.split_at_checked(4).ok_or(NoteError::ShortPayload)?;
    let hash: [u8; 4] = hash.try_into().map_err(|_| NoteError::ShortPayload)?;
    NoteSig::new(name, KeyHash::from_bytes(hash), payload.to_vec())
}

/// What a verifier key checks: a name, a signature type and the public key (a "vkey" of C2SP `signed-note`).
/// The key is 32 bytes for the classic types and the key bundle of the suite for a strong type
/// (`azul_crypto::sig::VerifyKeys::to_bytes`: 2,624 bytes for suite 3). It is data, compiled into every
/// verifier through the signed updater chain (drift row X-DELTA-W1S45C-4); [`Policy::new`](crate::Policy::new)
/// and [`Witness::new`](crate::Witness::new) check that the key is usable.
///
/// Seam: first callers are the policy data of S45-INT-2 and S45-INT-3.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Verifier {
    /// The key's name.
    pub name: KeyName,
    /// The signature type: [`SigKind::Ed25519`] or [`SigKind::StrongLog`] for the log, [`SigKind::Cosignature`]
    /// or [`SigKind::StrongCosignature`] for a witness.
    pub kind: SigKind,
    /// The public key: an Ed25519 key, or the key bundle of the suite of a strong type.
    pub public: Vec<u8>,
}

impl Verifier {
    /// The key hash of this key: the first 4 bytes of the hash of `name || 0x0A || type || public key`
    /// (SHA-256 for the types `0x01` and `0x04`, SHA-384 for the strong types; see [`KeyHash`]).
    pub fn key_hash(&self) -> KeyHash {
        KeyHash::of(&self.name, self.kind, &self.public)
    }

    /// The verifier key text of C2SP `signed-note`: `<name>+<hex key hash>+<base64(type || public key)>`. A
    /// strong type has its identifier between the type byte and the key. Seam: first callers are the policy
    /// data of S45-INT-2 and S45-INT-3 (one vkey line per key).
    pub fn vkey(&self) -> String {
        format!(
            "{}+{}+{}",
            self.name,
            hex_encode(self.key_hash().as_bytes()),
            b64_encode(&self.kind.key_material(&self.public))
        )
    }

    /// Reads a verifier key text; the hex key hash in the text must be the one computed from the name, the
    /// type and the key; the type must be `0x01`, `0x04` or a strong type with its identifier; and the key
    /// must have the size of the type (32 bytes, or the key bundle of the suite). Seam: first callers are the
    /// policy data of S45-INT-2 and S45-INT-3.
    pub fn from_vkey(text: &str) -> Result<Verifier, NoteError> {
        if text.len() > max_vkey_bytes() {
            return Err(NoteError::TooLarge);
        }
        let mut parts = text.splitn(3, '+');
        let (Some(name), Some(id), Some(material)) = (parts.next(), parts.next(), parts.next())
        else {
            return Err(NoteError::BadVkey);
        };
        let name = KeyName::new(name).map_err(NoteError::BadName)?;
        let id: [u8; 4] = hex_decode(id).ok_or(NoteError::BadVkey)?;
        let material = b64_decode(material).ok_or(NoteError::BadVkey)?;
        let (kind, public) = SigKind::from_key_material(&material).ok_or(NoteError::BadVkey)?;
        if !kind.public_len_ok(public.len()) {
            return Err(NoteError::BadVkey);
        }
        let verifier = Verifier {
            name,
            kind,
            public: public.to_vec(),
        };
        if verifier.key_hash() != KeyHash::from_bytes(id) {
            return Err(NoteError::BadVkey);
        }
        Ok(verifier)
    }
}

/// A key that verified on a note: which key, and for a cosignature the time it signed.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Verified {
    /// The key's name.
    pub name: KeyName,
    /// The signature type that verified.
    pub kind: SigKind,
    /// The time a cosignature carries; `None` for a log signature.
    pub time: Option<UnixTime>,
}

/// A key that signs a note's text: the log's key, with an Ed25519 signature (type `0x01`) or with a signature
/// set (a strong log type). The caller that holds the key in the Keychain implements this trait (S45-INT-1);
/// [`MemoryKey`] is the one that holds an Ed25519 seed in memory and [`StrongKey`] the one that holds the
/// signing keys of a suite.
///
/// Seam: first caller is `checkpoint::sign_checkpoint`, for AzCtl's release flow (S45-INT-1).
pub trait NoteSigner {
    /// The key's name (the log's origin is recommended: C2SP `tlog-checkpoint`).
    fn name(&self) -> &KeyName;
    /// The key hash of this key for its own type.
    fn key_hash(&self) -> KeyHash;
    /// The signature payload over `text`: the 64 bytes of an Ed25519 signature (RFC 8032: deterministic, no
    /// randomness), or the binary signature set of a strong type.
    fn sign_text(&self, text: &[u8]) -> Result<Vec<u8>, SignError>;
    /// Whether the key signs with a signature set of a strong suite, both halves together. A checkpoint of a
    /// tree algorithm other than 1 is signed by such a key only ([`sign_checkpoint`](crate::sign_checkpoint)).
    /// The default is `false`, so an implementation that does not say it is refused for such a log.
    fn is_strong(&self) -> bool {
        false
    }
}

/// A signing key held in memory, made from a 32-byte seed: for tests and for tools that hold a key of their
/// own. It implements [`NoteSigner`] (type `0x01`) and [`Cosigner`](crate::Cosigner) (type `0x04`); one
/// seed under one name has two key hashes (T9). The seed lives in the Ed25519 key pair of `azlin-crypto`,
/// which wipes it on drop; `Debug` prints the name and nothing secret; the type is not `Clone`, has no
/// `Default` and no `From` (planning/architecture.md section 1.4: secrets only in witness types). The strong
/// types are [`StrongKey`]'s.
///
/// Seam: first non-test callers are the tools of S45-INT-1; AzCtl's own signer is Keychain-backed.
pub struct MemoryKey {
    name: KeyName,
    pair: Ed25519Pair,
}

impl MemoryKey {
    /// A key from its seed. The caller's copy of the seed stays the caller's to wipe.
    pub fn from_seed(name: KeyName, seed: [u8; 32]) -> MemoryKey {
        MemoryKey {
            name,
            pair: ed25519_from_seed(&seed),
        }
    }

    /// The key's name.
    pub fn name(&self) -> &KeyName {
        &self.name
    }

    /// The Ed25519 public key.
    pub fn public(&self) -> [u8; 32] {
        self.pair.public()
    }

    /// The key hash under the signature type `kind` (`0x01` or `0x04`).
    pub fn hash_for(&self, kind: SigKind) -> KeyHash {
        KeyHash::of(&self.name, kind, &self.public())
    }

    /// What verifies this key's signatures of type `kind` (`0x01` or `0x04`).
    pub fn verifier(&self, kind: SigKind) -> Verifier {
        Verifier {
            name: self.name.clone(),
            kind,
            public: self.public().to_vec(),
        }
    }

    /// The raw Ed25519 signature over `message`.
    pub(crate) fn sign_bytes(&self, message: &[u8]) -> [u8; 64] {
        self.pair.sign(message)
    }
}

impl fmt::Debug for MemoryKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryKey")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl NoteSigner for MemoryKey {
    fn name(&self) -> &KeyName {
        &self.name
    }

    fn key_hash(&self) -> KeyHash {
        self.hash_for(SigKind::Ed25519)
    }

    fn sign_text(&self, text: &[u8]) -> Result<Vec<u8>, SignError> {
        Ok(self.sign_bytes(text).to_vec())
    }
}

/// What a failed signature of `azlin-crypto` means for a signer: no randomness is a signer that cannot be
/// reached, everything else (a suite the policy refuses, a cap) is a refusal.
fn sign_error(error: &CryptoError) -> SignError {
    match error {
        CryptoError::Rng => SignError::Unavailable,
        _ => SignError::Refused,
    }
}

/// A signing key of a suite held in memory: the log's key (strong type) and a witness's key (strong
/// cosignature type) in one, like [`MemoryKey`] for the classic types. Suite 3 signs with Ed25519 and
/// ML-DSA-87 together. ML-DSA signs with fresh randomness, so the key owns the caller's random source:
/// this crate reads no source of its own. The signing keys are wiped on drop, `Debug` prints the name and
/// the suite, and the type is not `Clone`.
///
/// Seam: first non-test callers are the tools of S45-INT-1; AzCtl's own signer is Keychain-backed and
/// implements [`NoteSigner`] and [`Cosigner`](crate::Cosigner) itself.
pub struct StrongKey {
    name: KeyName,
    suite: SuiteId,
    keys: SigningKeys,
    public: Vec<u8>,
    rng: RefCell<Box<dyn Rng>>,
}

impl StrongKey {
    /// A new key pair of `suite` from the caller's random source, which the key keeps for its signatures.
    /// Refused when the suite may not sign a note ([`SigKind::suite_usable`]).
    pub fn generate(
        name: KeyName,
        suite: SuiteId,
        mut rng: Box<dyn Rng>,
    ) -> Result<StrongKey, SignError> {
        if !SigKind::StrongLog(suite).suite_usable() {
            return Err(SignError::Refused);
        }
        let (verify, keys) = sig_keygen(suite, &mut *rng).map_err(|error| sign_error(&error))?;
        Ok(StrongKey {
            name,
            suite,
            keys,
            public: verify.to_bytes(),
            rng: RefCell::new(rng),
        })
    }

    /// A key from signing keys that were stored (`SigningKeys::to_bytes`), with the random source for its
    /// signatures. Refused when the suite may not sign a note.
    pub fn from_keys(
        name: KeyName,
        keys: SigningKeys,
        rng: Box<dyn Rng>,
    ) -> Result<StrongKey, SignError> {
        let suite = keys.suite();
        if !SigKind::StrongLog(suite).suite_usable() {
            return Err(SignError::Refused);
        }
        Ok(StrongKey {
            name,
            suite,
            public: keys.verify_keys().to_bytes(),
            keys,
            rng: RefCell::new(rng),
        })
    }

    /// The key's name.
    pub fn name(&self) -> &KeyName {
        &self.name
    }

    /// The suite of the key.
    pub fn suite(&self) -> SuiteId {
        self.suite
    }

    /// The public key bundle: the public keys of the suite's components one after the other.
    pub fn public(&self) -> &[u8] {
        &self.public
    }

    /// The key hash under a strong type of this key's suite.
    pub fn hash_for(&self, kind: SigKind) -> KeyHash {
        KeyHash::of(&self.name, kind, &self.public)
    }

    /// What verifies this key as the log's key.
    pub fn log_verifier(&self) -> Verifier {
        Verifier {
            name: self.name.clone(),
            kind: SigKind::StrongLog(self.suite),
            public: self.public.clone(),
        }
    }

    /// What verifies this key as a witness's key.
    pub fn cosignature_verifier(&self) -> Verifier {
        Verifier {
            name: self.name.clone(),
            kind: SigKind::StrongCosignature(self.suite),
            public: self.public.clone(),
        }
    }

    /// The binary signature set over `message` under `domain`, with every component of the suite.
    pub(crate) fn sign_set(&self, domain: &str, message: &[u8]) -> Result<Vec<u8>, SignError> {
        let mut rng = self
            .rng
            .try_borrow_mut()
            .map_err(|_| SignError::Unavailable)?;
        let set = sig::sign(
            &Policy::strongest(),
            &self.keys,
            domain,
            message,
            &mut **rng,
        )
        .map_err(|error| sign_error(&error))?;
        Ok(set.to_bytes())
    }
}

impl fmt::Debug for StrongKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StrongKey")
            .field("name", &self.name)
            .field("suite", &self.suite)
            .finish_non_exhaustive()
    }
}

impl NoteSigner for StrongKey {
    fn name(&self) -> &KeyName {
        &self.name
    }

    fn key_hash(&self) -> KeyHash {
        self.hash_for(SigKind::StrongLog(self.suite))
    }

    fn sign_text(&self, text: &[u8]) -> Result<Vec<u8>, SignError> {
        self.sign_set(LOG_DOMAIN, text)
    }

    fn is_strong(&self) -> bool {
        true
    }
}

/// What a successful signature check found.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Check {
    /// The log's own signature over the text verified.
    Log,
    /// A cosignature verified, signed at this time.
    Cosigned(UnixTime),
}

/// The public key of a known verifier, parsed once.
#[derive(Clone, Debug)]
enum KnownKey {
    /// A usable Ed25519 key (types `0x01` and `0x04`).
    Ed25519([u8; 32]),
    /// The key bundle of a suite (the strong types).
    Strong(VerifyKeys),
}

/// A verifier whose public key was parsed once: the form `Policy` and `Witness` keep, so a key that is
/// not on the curve, is of small order or has the wrong size is refused when the policy is built, not at
/// every check.
#[derive(Clone, Debug)]
pub(crate) struct Known {
    verifier: Verifier,
    hash: KeyHash,
    key: KnownKey,
}

impl Known {
    /// Parses the key of `verifier`. Refused: an Ed25519 key that is not a point or is of small order (also
    /// as the Ed25519 component of a bundle), a key of the wrong size, a suite that may not sign a note.
    pub(crate) fn new(verifier: &Verifier) -> Result<Known, NoteError> {
        let kind = verifier.kind;
        if !kind.suite_usable() || !kind.public_len_ok(verifier.public.len()) {
            return Err(NoteError::BadKey);
        }
        let key = match kind.suite() {
            None => KnownKey::Ed25519(usable_ed25519(&verifier.public)?),
            Some(suite) => {
                let keys = VerifyKeys::from_bytes(suite, &verifier.public)
                    .map_err(|_| NoteError::BadKey)?;
                for part in keys.parts.iter().filter(|part| part.alg == ED25519) {
                    usable_ed25519(&part.public)?;
                }
                KnownKey::Strong(keys)
            }
        };
        Ok(Known {
            verifier: verifier.clone(),
            hash: verifier.key_hash(),
            key,
        })
    }

    pub(crate) fn name(&self) -> &KeyName {
        &self.verifier.name
    }

    /// Whether the key is a strong key: its signatures are signature sets of a suite, both halves together.
    pub(crate) fn is_strong(&self) -> bool {
        self.verifier.kind.suite().is_some()
    }

    /// Whether the two keys have a public key in common: the whole key of a classic type, any component of
    /// a strong bundle. One key behind two names counts as one key, also across the types.
    pub(crate) fn shares_key_with(&self, other: &Known) -> bool {
        let theirs = other.component_keys();
        self.component_keys().iter().any(|key| theirs.contains(key))
    }

    fn component_keys(&self) -> Vec<&[u8]> {
        match &self.key {
            KnownKey::Ed25519(public) => vec![public.as_slice()],
            KnownKey::Strong(keys) => keys
                .parts
                .iter()
                .map(|part| part.public.as_slice())
                .collect(),
        }
    }

    /// The signature line of this key in `note`: the one whose name AND key hash match.
    pub(crate) fn find<'n>(&self, note: &'n Note) -> Option<&'n NoteSig> {
        note.sigs
            .iter()
            .find(|sig| sig.name == self.verifier.name && sig.hash == self.hash)
    }

    /// Checks the signature line `sig` of this key over the note text: a type `0x01` key checks 64 bytes
    /// over the text; a type `0x04` key checks 72 bytes (a time and a signature) over the cosignature
    /// message of that time (T8, T10); a strong log key checks a signature set over the text; a strong
    /// cosignature key checks a time and a signature set over the cosignature message. `None` when the
    /// signature does not verify.
    pub(crate) fn check(&self, text: &str, sig: &NoteSig) -> Option<Check> {
        match (self.verifier.kind, &self.key) {
            (SigKind::Ed25519, KnownKey::Ed25519(public)) => {
                let raw: [u8; 64] = sig.payload.as_slice().try_into().ok()?;
                ed25519_verify_strict(public, text.as_bytes(), &raw).then_some(Check::Log)
            }
            (SigKind::Cosignature, KnownKey::Ed25519(public)) => {
                let (time, raw) = split_time(&sig.payload)?;
                let raw: [u8; 64] = raw.try_into().ok()?;
                ed25519_verify_strict(public, &cosignature_message(text, time), &raw)
                    .then_some(Check::Cosigned(time))
            }
            (SigKind::StrongLog(_), KnownKey::Strong(keys)) => {
                verify_set(keys, LOG_DOMAIN, text.as_bytes(), &sig.payload).then_some(Check::Log)
            }
            (SigKind::StrongCosignature(_), KnownKey::Strong(keys)) => {
                let (time, set) = split_time(&sig.payload)?;
                verify_set(
                    keys,
                    COSIGNATURE_DOMAIN,
                    &cosignature_message(text, time),
                    set,
                )
                .then_some(Check::Cosigned(time))
            }
            _ => None,
        }
    }
}

/// An Ed25519 public key that a signature can verify under: a point of large order.
fn usable_ed25519(public: &[u8]) -> Result<[u8; 32], NoteError> {
    let public: [u8; 32] = public.try_into().map_err(|_| NoteError::BadKey)?;
    match ed25519_public_check(&public) {
        Ed25519Public::Usable => Ok(public),
        Ed25519Public::SmallOrder | Ed25519Public::NotAPoint => Err(NoteError::BadKey),
    }
}

/// The time and the signature bytes of the payload of a cosignature.
fn split_time(payload: &[u8]) -> Option<(UnixTime, &[u8])> {
    let (time, rest) = payload.split_at_checked(TIME_BYTES)?;
    let time: [u8; TIME_BYTES] = time.try_into().ok()?;
    Some((UnixTime::from_secs(u64::from_be_bytes(time)), rest))
}

/// Whether `bytes` is a signature set of the suite of `keys` over `message` under `domain`, and nothing
/// else. The length must be the one the suite gives, so a set with a record more or less is no signature
/// of this key: a relay cannot add bytes to a signature that verifies. A set of another suite is refused,
/// never read under the suite of the key.
fn verify_set(keys: &VerifyKeys, domain: &str, message: &[u8], bytes: &[u8]) -> bool {
    if !sigset_len(keys.suite).is_ok_and(|len| len == bytes.len()) {
        return false;
    }
    let policy = Policy::strongest();
    let Ok(set) = SigSet::from_bytes(bytes, &policy.limits) else {
        return false;
    };
    set.suite == keys.suite
        && records_in_suite_order(&set)
        && sig::verify(&policy, keys, domain, message, &set).is_verified()
}

/// Whether the records of the set are the components of its suite, one each, in the order of the suite. The
/// check of `azlin-crypto` finds a record by its algorithm, so it does not see the order. A relay that swaps
/// the halves would make a second byte string for one signature. Here the swap is refused, so one signature
/// has one form.
fn records_in_suite_order(set: &SigSet) -> bool {
    let Ok(suite) = registry::suite(set.suite) else {
        return false;
    };
    suite.sig.len() == set.records.len()
        && suite
            .sig
            .iter()
            .zip(&set.records)
            .all(|(component, record)| record.alg == component.alg && record.ver == component.ver)
}
