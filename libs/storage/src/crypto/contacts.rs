//! Trusted contacts (D51): a drive's recovery code split 2-of-3 ([`super::shamir`]) to three
//! people, each share sealed to the suite 4 key of that person's AzDrive - or printed, for
//! someone without AzDrive.
//!
//! WHAT IS SPLIT is the recovery code itself (its 32 bytes, or 16 for a code made before
//! 2026-12): two shares give back the code, and
//! with it the code's own way back in - the recovery key it derives signs the lockdown at the
//! token server, which waits 48 hours for the owner's devices to cancel (D42). No method skips
//! the notice, and the token server needs nothing new. A new code (a rotation) makes the old
//! shares useless; they are split again.
//!
//! The pieces (only the sealed ones are private):
//! - a CONTACT KEY, as a FILE ([`contact_key_file`]): the public half of a suite 4 key the
//!   contact's AzDrive made for this owner (one per owner: two owners cannot tell they share a
//!   contact). A suite 4 key has 23,185 bytes, so it travels as a file of 23,213 bytes (the AZX
//!   header, a tag and the key), not as a text; the file has a size cap with a diagnostic
//!   ([`max_key_file_bytes`], [`KeyFileError`]);
//! - a SEALED SHARE `azlin-share:<hex>`: one share and the owner's words ("Felix, drive
//!   Photos"), sealed under suite 4 to a contact key. A share is sealed to no other suite;
//! - a PRINTED SHARE `S<n>-<the split's id, 8 hex>-<the share as a recovery code's text>`: on
//!   paper, unsealed - one share alone says nothing about the code;
//! - a RECOVERY REQUEST `azlin-recover:<hex>`: the public half of a one-time suite 3 key the
//!   recovering computer made, with its SAFETY NUMBER (20 digits from it, [`SAFETY_DIGITS`]) that
//!   the contact compares with the owner by phone or in person before answering - against scams
//!   that fake a friend;
//! - a REPLY `azlin-share-reply:<hex>`: the contact's share sealed to the request's key (suite 3).
//!
//! The contact keys of the version before are suite 3 keys (a text `azlin-contact:<hex>` of 1,667
//! bytes) or X25519 keys. They still open the shares sealed to them. No share is sealed to one any
//! more: the owner asks the contact for a key file. The text form of a suite 3 key is still read
//! so the app can say it is an old key.
//!
//! The split's id is the first 4 bytes of a BLAKE3 key derivation of the code: every share
//! carries it, and the code two shares give must have it (a mistyped share, or shares of two
//! splits, are refused rather than giving a wrong code).
//!
//! A sealed box is an envelope of `azlin-crypto` (`seal_to`, the suite of the recipient's key): the
//! AZX header with the recipient key's id, the encapsulated keys, the nonce, and the sealed JSON
//! `{"v":1,"share":"<42 hex>","label":"..."}`. The associated data is a label and the box's kind
//! (a share for a contact, or a reply), so a share does not open as a reply and a reply does not
//! open as a share. A reply (suite 3) is its JSON and 1,733 bytes more: 1,809 bytes for a share
//! with a short label, 3,618 hex digits in its text. A share for a contact (suite 4) is its JSON and
//! about 23.4 KB more (the encapsulated keys of FrodoKEM-1344 are 21 KB), and about 47 KB of hex.
//!
//! The boxes of the version before (AZC1: X25519 and XChaCha20-Poly1305, 93 bytes of header)
//! are read, through the named reader of `azlin-crypto::compat`, with the X25519 part of a key the
//! keyring made then. They are never written again:
//!
//! ```text
//!   bytes  0   4  magic "AZC1"
//!          4   1  kind: 1 a share for a contact, 2 a reply to a recovery request
//!          5  32  the recipient's X25519 public key
//!         37  32  the ephemeral X25519 public key (made for this box only)
//!         69  24  nonce (random)
//!         93   *  XChaCha20-Poly1305(JSON {"v":1,"share":"<42 hex>","label":"..."}), its tag
//!   key = BLAKE3 derive_key(the kind's context, X25519 shared secret || ephemeral || recipient)
//!   aad = "AZC1" || kind || recipient || ephemeral
//! ```

use std::fmt;

use azul_crypto::{
    compat::open_azlin_contact_box_v1,
    kdf::blake3_derive_key,
    kem::KemPublic,
    policy::Policy,
    registry::{SUITE_ROOT_1024, SUITE_STRONG_1024},
    seal::{open as open_envelope, peek, seal_to},
    CryptoError as SuiteError, SuiteId,
};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use super::{
    from_hex,
    keys::{MemberKey, RecoveryCode, RECOVERY_CODE_LEN, RECOVERY_CODE_STRONG_LEN},
    random::OsRng,
    shamir::{self, Share},
    to_hex, CryptoError, KEY_LEN, NONCE_LEN, TAG_LEN,
};

/// Shares that give the code back, and shares made.
pub const THRESHOLD: u8 = 2;
pub const SHARES: u8 = 3;
/// Bytes of a split's id.
pub const SET_LEN: usize = 4;
/// What the texts start with.
pub const CONTACT_PREFIX: &str = "azlin-contact:";
pub const SHARE_PREFIX: &str = "azlin-share:";
pub const REQUEST_PREFIX: &str = "azlin-recover:";
pub const REPLY_PREFIX: &str = "azlin-share-reply:";

/// BLAKE3 `derive_key` contexts: the split's id, the two kinds of box, the safety number.
const SET_CONTEXT: &str = "Azlin 2026-10-10 trusted contacts: split id of a recovery code";
const SHARE_BOX_CONTEXT: &str = "Azlin 2026-10-10 trusted contacts: share sealed to a contact";
const REPLY_BOX_CONTEXT: &str = "Azlin 2026-10-10 trusted contacts: share sealed to a request";
const SAFETY_CONTEXT: &str = "Azlin 2026-10-10 trusted contacts: safety number of a request";
const MAGIC: &[u8; 4] = b"AZC1";
const KIND_SHARE: u8 = 1;
const KIND_REPLY: u8 = 2;
/// Bytes before the sealed JSON.
const HEADER_LEN: usize = 4 + 1 + KEY_LEN + KEY_LEN + NONCE_LEN;
/// A share's bytes inside a box for a classic code (128 bits): its number, the split's id, the
/// share. The share of a code of 256 bits has [`RECOVERY_CODE_STRONG_LEN`] bytes instead.
const SHARE_BYTES_CLASSIC: usize = 1 + SET_LEN + RECOVERY_CODE_LEN;
/// The same for a code of 256 bits.
const SHARE_BYTES_STRONG: usize = 1 + SET_LEN + RECOVERY_CODE_STRONG_LEN;
/// The longest box opened (a share and the owner's words).
const MAX_BOX_LEN: usize = 64 * 1024;
/// The label of the associated data of an envelope, before the box's kind.
const ENVELOPE_LABEL: &[u8] = b"azul-storage trusted contacts box v2|";
/// The most bytes a contact key's text may hold: the suite's number and its key, 1,667 bytes
/// today, with room for a suite whose key is a little longer.
const MAX_KEY_TEXT_BYTES: usize = 4096;
/// The suite a share for a contact is sealed under: suite 4, the key of a root. A contact's key
/// guards one third of a recovery code for years.
const SHARE_SUITE: SuiteId = SUITE_ROOT_1024;
/// What an envelope starts with: `AZX` and the kind Envelope.
const ENVELOPE_START: &[u8; 4] = b"AZX\x01";

fn damaged(why: impl Into<String>) -> CryptoError {
    CryptoError::Damaged(why.into())
}

/// The id of the split of `code`: the first [`SET_LEN`] bytes of a key derived from it.
#[must_use]
pub fn set_of(code: &RecoveryCode) -> [u8; SET_LEN] {
    let derived = blake3_derive_key(SET_CONTEXT, code.as_bytes());
    let mut set = [0u8; SET_LEN];
    set.copy_from_slice(&derived[..SET_LEN]);
    set
}

/// One of the three shares of a drive's recovery code: 16 bytes of a classic code, 32 bytes of a
/// code of 256 bits. Wiped when dropped, never printed.
#[derive(Clone, PartialEq, Eq)]
pub struct CodeShare {
    index: u8,
    set: [u8; SET_LEN],
    y: Zeroizing<Vec<u8>>,
}

impl fmt::Debug for CodeShare {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "CodeShare({} of {SHARES}, split {}, ***)",
            self.index,
            self.set_hex()
        )
    }
}

impl CodeShare {
    /// The three shares of `code`, any two of which give it back.
    pub fn split(code: &RecoveryCode) -> Result<Vec<CodeShare>, CryptoError> {
        let set = set_of(code);
        shamir::split(code.as_bytes(), THRESHOLD, SHARES)?
            .into_iter()
            .map(|share| {
                if share.y.len() != code.as_bytes().len() {
                    return Err(damaged("a share of the wrong length"));
                }
                Ok(CodeShare {
                    index: share.x,
                    set,
                    y: Zeroizing::new(share.y.to_vec()),
                })
            })
            .collect()
    }

    /// The recovery code of two or three shares of one split. `Unsupported` for fewer than two;
    /// `Damaged` for shares of different splits, the same share twice, or shares that do not
    /// give back a code of their split (one mistyped, or of two splits of the code).
    pub fn combine(shares: &[CodeShare]) -> Result<RecoveryCode, CryptoError> {
        if shares.len() < usize::from(THRESHOLD) {
            return Err(CryptoError::Unsupported(format!(
                "{} shares: {THRESHOLD} of the {SHARES} give the code back",
                shares.len()
            )));
        }
        let set = shares[0].set;
        if shares.iter().any(|share| share.set != set) {
            return Err(damaged(
                "shares of different splits (one is of an older code)",
            ));
        }
        if shares.iter().any(|share| share.y.len() != shares[0].y.len()) {
            return Err(damaged(
                "shares of codes of different lengths (one is of a code of 128 bits)",
            ));
        }
        let points: Vec<Share> = shares
            .iter()
            .map(|share| Share {
                x: share.index,
                y: Zeroizing::new(share.y.to_vec()),
            })
            .collect();
        let bytes = shamir::combine(&points)?;
        let code =
            RecoveryCode::from_slice(&bytes).ok_or_else(|| damaged("a share of the wrong length"))?;
        if set_of(&code) != set {
            // Two splits of one code have one split id (it is the code's), so a share of an older
            // split and one of a newer split cannot be told from a mistyped share: the sentence
            // names both. Shares of ONE split give the code whichever split it is - a new split
            // revokes no old share (EDGE.md E8, X-DELTA-EDGE-9).
            return Err(damaged(
                "the shares do not give back a code of their split: they are of two splits of the \
                 same code (an older split's shares give the code together, not mixed with a newer \
                 split's), or one is mistyped",
            ));
        }
        Ok(code)
    }

    /// Which share it is (1 to 3).
    #[must_use]
    pub fn index(&self) -> u8 {
        self.index
    }

    /// The split's id, 8 hex digits (upper case, as printed).
    #[must_use]
    pub fn set_hex(&self) -> String {
        to_hex(&self.set).to_ascii_uppercase()
    }

    /// Its bytes inside a box: the number, the split's id, the share.
    fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        let mut bytes = Zeroizing::new(Vec::with_capacity(SHARE_BYTES_STRONG));
        bytes.push(self.index);
        bytes.extend_from_slice(&self.set);
        bytes.extend_from_slice(&self.y);
        bytes
    }

    fn from_bytes(bytes: &[u8]) -> Result<CodeShare, CryptoError> {
        let sized = bytes.len() == SHARE_BYTES_CLASSIC || bytes.len() == SHARE_BYTES_STRONG;
        if !sized || !(1..=SHARES).contains(&bytes[0]) {
            return Err(damaged("not a share of a recovery code"));
        }
        let mut set = [0u8; SET_LEN];
        set.copy_from_slice(&bytes[1..1 + SET_LEN]);
        Ok(CodeShare {
            index: bytes[0],
            set,
            y: Zeroizing::new(bytes[1 + SET_LEN..].to_vec()),
        })
    }

    /// Whether this is a share of a classic code (128 bits), which a new split replaces.
    #[must_use]
    pub fn is_classic(&self) -> bool {
        self.y.len() == RECOVERY_CODE_LEN
    }

    /// The printed share: `S<n>-<split id>-<the share as a recovery code's text>`. The text of the
    /// share of a code of 256 bits has 52 symbols, the text of a classic share 26.
    #[must_use]
    pub fn to_text(&self) -> Zeroizing<String> {
        let as_code = RecoveryCode::from_slice(&self.y);
        let text = match &as_code {
            Some(code) => code.to_text(),
            None => Zeroizing::new(String::new()),
        };
        Zeroizing::new(format!("S{}-{}-{}", self.index, self.set_hex(), text.as_str()))
    }

    /// A printed share as a person types it back: any case, dashes or spaces anywhere, `O` for
    /// 0 and `I` / `L` for 1.
    #[must_use]
    pub fn parse(text: &str) -> Option<CodeShare> {
        let compact: Zeroizing<String> = Zeroizing::new(
            text.chars()
                .filter(|c| *c != '-' && !c.is_whitespace())
                .map(|c| c.to_ascii_uppercase())
                .collect(),
        );
        let rest = compact.strip_prefix('S')?;
        let index = u8::try_from(rest.chars().next()?.to_digit(10)?).ok()?;
        if !(1..=SHARES).contains(&index) {
            return None;
        }
        let hex: String = rest
            .get(1..1 + 2 * SET_LEN)?
            .chars()
            .map(|c| match c {
                'O' => '0',
                'I' | 'L' => '1',
                other => other,
            })
            .collect();
        let set: [u8; SET_LEN] = from_hex(&hex)?.try_into().ok()?;
        let y = RecoveryCode::parse(rest.get(1 + 2 * SET_LEN..)?)?;
        Some(CodeShare {
            index,
            set,
            y: Zeroizing::new(y.as_bytes().to_vec()),
        })
    }
}

/// What a box holds.
#[derive(Serialize, Deserialize)]
struct BoxContent {
    v: u32,
    share: String,
    #[serde(default)]
    label: String,
}

/// The public half of a contact key, or of a recovery request key: a suite 3 key. The owner seals
/// a share to it.
#[derive(Clone, PartialEq, Eq)]
pub struct ContactPublic(KemPublic);

impl ContactPublic {
    /// The suite of the key.
    #[must_use]
    pub fn suite(&self) -> SuiteId {
        self.0.suite
    }

    /// The public half of `key`. `None` for a key with no suite 3 part (an old keyring entry that
    /// has the X25519 key of before only).
    #[must_use]
    pub fn of_key(key: &MemberKey) -> Option<ContactPublic> {
        key.public().strong_key().cloned().map(ContactPublic)
    }

    /// The key's id as the keyring and the envelope's header name it: 32 hex digits.
    #[must_use]
    pub fn id(&self) -> String {
        self.0.key_id().to_hex()
    }

    /// The suite's number (2 bytes, big endian) and the key's bytes: what the texts hold as hex.
    fn text_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(2 + self.0.bytes.len());
        bytes.extend_from_slice(&self.0.suite.0.to_be_bytes());
        bytes.extend_from_slice(&self.0.bytes);
        bytes
    }

    /// The key of the bytes [`ContactPublic::text_bytes`] gives. `None` for another suite than
    /// suite 3, for a length no key has and for a key that is no valid point.
    fn from_text_bytes(bytes: &[u8]) -> Option<ContactPublic> {
        if bytes.len() < 2 || bytes.len() > MAX_KEY_TEXT_BYTES {
            return None;
        }
        let (suite, rest) = bytes.split_at(2);
        let suite = SuiteId(u16::from_be_bytes([suite[0], suite[1]]));
        if suite != SUITE_STRONG_1024 {
            return None;
        }
        let public = KemPublic { suite, bytes: rest.to_vec() };
        public.validate().ok()?;
        Some(ContactPublic(public))
    }
}

impl fmt::Debug for ContactPublic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ContactPublic({})", self.id())
    }
}

/// An `azlin-crypto` error as this module's error. A wrong key stays a wrong key. A suite this
/// build does not know, or its policy refuses, stays visible as `Unsupported`. Bytes that are not
/// what their format says are `Damaged`.
fn suite_error(e: SuiteError) -> CryptoError {
    match e {
        SuiteError::AuthFailed | SuiteError::WrongKey => CryptoError::WrongKey,
        SuiteError::Rng => CryptoError::Random,
        SuiteError::UnknownSuite(_)
        | SuiteError::UnknownAlg(_)
        | SuiteError::Unsupported { .. }
        | SuiteError::Refused(_) => CryptoError::Unsupported(format!("a sealed share ({e})")),
        SuiteError::Malformed(_)
        | SuiteError::TooLarge { .. }
        | SuiteError::BadKey(_)
        | SuiteError::CostOutOfRange { .. } => damaged(format!("a sealed share ({e})")),
    }
}

/// The key-derivation context of a box of `kind` in the version before (it is part of the key,
/// so a share does not open as a reply and a reply does not open as a share).
fn legacy_box_context(kind: u8) -> &'static str {
    if kind == KIND_SHARE {
        SHARE_BOX_CONTEXT
    } else {
        REPLY_BOX_CONTEXT
    }
}

/// The associated data of a box of `kind` in the version before.
fn legacy_box_aad(kind: u8, recipient: &[u8; KEY_LEN], ephemeral: &[u8; KEY_LEN]) -> Vec<u8> {
    let mut aad = MAGIC.to_vec();
    aad.push(kind);
    aad.extend_from_slice(recipient);
    aad.extend_from_slice(ephemeral);
    aad
}

/// The associated data of an envelope of `kind`: a label and the kind.
fn envelope_context(kind: u8) -> Vec<u8> {
    let mut context = ENVELOPE_LABEL.to_vec();
    context.push(if kind == KIND_SHARE { b's' } else { b'r' });
    context
}

/// `share` and `label` sealed to `to` as a box of `kind`: an envelope of the suite of `to`. A share
/// for a contact is sealed to a key of suite 4 only ([`SHARE_SUITE`]); a reply goes to the request's
/// key, a suite 3 key.
fn seal(
    kind: u8,
    share: &CodeShare,
    label: &str,
    to: &ContactPublic,
) -> Result<Vec<u8>, CryptoError> {
    if kind == KIND_SHARE && to.0.suite != SHARE_SUITE {
        return Err(CryptoError::Unsupported(format!(
            "a share is sealed to a contact key of suite 4, and this key is of suite {}: a version \
             before made it. Ask the contact for a new key file",
            to.0.suite
        )));
    }
    let content = BoxContent {
        v: 1,
        share: to_hex(&share.to_bytes()),
        label: label.to_string(),
    };
    let mut plain = Zeroizing::new(
        serde_json::to_vec(&content).map_err(|_| damaged("the share was not written"))?,
    );
    let mut hex = content.share;
    hex.zeroize();
    let sealed = seal_to(&Policy::strongest(), &to.0, &envelope_context(kind), &plain, &mut OsRng)
        .map_err(suite_error)?;
    plain.zeroize();
    if sealed.len() > MAX_BOX_LEN {
        return Err(damaged(format!(
            "a sealed share of {} bytes, over the cap of {MAX_BOX_LEN}",
            sealed.len()
        )));
    }
    Ok(sealed)
}

/// The keyring id of the key a box of `kind` is sealed to, from its bytes. An envelope names its
/// recipient's key by the 32 hex digits of its id. A box of the version before names the X25519
/// key, and its id is [`super::keys::MemberPublic::id`] of it.
fn recipient_of(kind: u8, bytes: &[u8]) -> Result<String, CryptoError> {
    if bytes.len() > MAX_BOX_LEN {
        return Err(damaged("not a sealed share"));
    }
    if bytes.starts_with(ENVELOPE_START) {
        let header = peek(bytes).map_err(suite_error)?;
        return Ok(header.key_id.to_hex());
    }
    if bytes.len() < HEADER_LEN + TAG_LEN || &bytes[..4] != MAGIC {
        return Err(damaged("not a sealed share"));
    }
    if bytes[4] != kind {
        return Err(wrong_kind(kind));
    }
    let mut recipient = [0u8; KEY_LEN];
    recipient.copy_from_slice(&bytes[5..5 + KEY_LEN]);
    Ok(super::keys::MemberPublic(recipient).id())
}

fn wrong_kind(kind: u8) -> CryptoError {
    damaged(if kind == KIND_SHARE {
        "a reply to a recovery request where a share for a contact belongs"
    } else {
        "a share for a contact where a reply to a recovery request belongs"
    })
}

/// The share and the label in a box of `kind`, opened with `key`. `WrongKey` for a box sealed to
/// another key, or changed.
fn open(kind: u8, bytes: &[u8], key: &impl BoxKey) -> Result<(CodeShare, String), CryptoError> {
    if bytes.len() > MAX_BOX_LEN {
        return Err(damaged("not a sealed share"));
    }
    let plain = if bytes.starts_with(ENVELOPE_START) {
        let Some(secret) = key.envelope_secret() else {
            return Err(CryptoError::WrongKey);
        };
        open_envelope(&Policy::strongest(), secret, &envelope_context(kind), bytes).map_err(suite_error)?
    } else {
        open_legacy(kind, bytes, key)?
    };
    let content: BoxContent =
        serde_json::from_slice(&plain).map_err(|_| damaged("not a share inside"))?;
    if content.v != 1 {
        return Err(CryptoError::Unsupported(format!(
            "a share box version {}",
            content.v
        )));
    }
    let mut hex = content.share;
    let bytes = from_hex(&hex).map(Zeroizing::new);
    hex.zeroize();
    let share = CodeShare::from_bytes(&bytes.ok_or_else(|| damaged("not a share inside"))?)?;
    Ok((share, content.label))
}

/// The plain JSON of a box of the version before (AZC1), opened with the key's X25519 part.
fn open_legacy(kind: u8, bytes: &[u8], key: &impl BoxKey) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    if bytes.len() < HEADER_LEN + TAG_LEN || &bytes[..4] != MAGIC {
        return Err(damaged("not a sealed share"));
    }
    if bytes[4] != kind {
        return Err(wrong_kind(kind));
    }
    let mut recipient = [0u8; KEY_LEN];
    recipient.copy_from_slice(&bytes[5..5 + KEY_LEN]);
    let Some(secret) = key.before_secret() else {
        return Err(CryptoError::WrongKey);
    };
    if secret.public().0 != recipient {
        return Err(CryptoError::WrongKey);
    }
    let mut ephemeral = [0u8; KEY_LEN];
    ephemeral.copy_from_slice(&bytes[5 + KEY_LEN..5 + 2 * KEY_LEN]);
    let nonce: [u8; NONCE_LEN] = bytes[5 + 2 * KEY_LEN..HEADER_LEN]
        .try_into()
        .map_err(|_| damaged("a box's nonce"))?;
    open_azlin_contact_box_v1(
        legacy_box_context(kind),
        &secret.to_bytes(),
        &ephemeral,
        &nonce,
        &legacy_box_aad(kind, &recipient, &ephemeral),
        &bytes[HEADER_LEN..],
    )
    .map_err(|e| match e {
        SuiteError::BadKey(_) => damaged("the box's key is of low order"),
        _ => CryptoError::WrongKey,
    })
}

/// The bytes of a text `prefix` + hex.
fn text_bytes(text: &str, prefix: &str) -> Option<Vec<u8>> {
    let body = text.trim().strip_prefix(prefix)?;
    let compact: String = body.chars().filter(|c| !c.is_whitespace()).collect();
    from_hex(&compact)
}

/// A contact key as its text: `azlin-contact:<hex>`.
#[must_use]
pub fn contact_text(key: &ContactPublic) -> String {
    format!("{CONTACT_PREFIX}{}", to_hex(&key.text_bytes()))
}

/// The contact key of a text ([`contact_text`]). `None` for a text of the version before (its key
/// is an X25519 key, which a share is no longer sealed to) and for anything that is no key.
#[must_use]
pub fn contact_from_text(text: &str) -> Option<ContactPublic> {
    ContactPublic::from_text_bytes(&text_bytes(text, CONTACT_PREFIX)?)
}

/// Whether `text` is a contact key of the version before suite 3: an X25519 key of 32 bytes. A
/// share is no longer sealed to one. The caller names it as an old key, not as a bad one.
#[must_use]
pub fn contact_is_of_before_suite_3(text: &str) -> bool {
    text_bytes(text, CONTACT_PREFIX).is_some_and(|bytes| bytes.len() == KEY_LEN)
}

/// `share` sealed to the contact key `to` with the owner's words `label`:
/// `azlin-share:<hex>`.
pub fn seal_share(
    share: &CodeShare,
    label: &str,
    to: &ContactPublic,
) -> Result<String, CryptoError> {
    Ok(format!(
        "{SHARE_PREFIX}{}",
        to_hex(&seal(KIND_SHARE, share, label, to)?)
    ))
}

/// The id of the contact key a sealed share is for: the keyring entry that opens it
/// ([`super::device::load_contact_key`]).
#[must_use]
pub fn share_recipient(text: &str) -> Option<String> {
    recipient_of(KIND_SHARE, &text_bytes(text, SHARE_PREFIX)?).ok()
}

/// A sealed share opened with the contact's key: the share and the owner's words.
pub fn open_share(text: &str, key: &impl BoxKey) -> Result<(CodeShare, String), CryptoError> {
    let bytes = text_bytes(text, SHARE_PREFIX).ok_or_else(|| damaged("not a sealed share"))?;
    open(KIND_SHARE, &bytes, key)
}

/// A recovery request as its text: `azlin-recover:<hex>`.
#[must_use]
pub fn request_text(key: &ContactPublic) -> String {
    format!("{REQUEST_PREFIX}{}", to_hex(&key.text_bytes()))
}

/// The request key of a text ([`request_text`]). `None` for a text of the version before (an
/// X25519 key) and for anything that is no key.
#[must_use]
pub fn request_from_text(text: &str) -> Option<ContactPublic> {
    ContactPublic::from_text_bytes(&text_bytes(text, REQUEST_PREFIX)?)
}

/// Whether `text` is a recovery request of the version before suite 3 (an X25519 key of 32 bytes).
#[must_use]
pub fn request_is_of_before_suite_3(text: &str) -> bool {
    text_bytes(text, REQUEST_PREFIX).is_some_and(|bytes| bytes.len() == KEY_LEN)
}

/// How many digits a safety number has: 20 (about 66 bits), in five groups of four.
///
/// The number is what stops a substituted request key: whoever sits between the owner and the
/// contact must find a key whose number matches the genuine one's, and each try costs one suite 3
/// key pair (an ML-KEM-1024 and a P-384 key) and one hash. 12 digits (about 40 bits) were a few
/// GPU-hours of tries; 20 are not within reach, and a person still reads 20 digits to someone on
/// the phone.
pub const SAFETY_DIGITS: usize = 20;

/// The safety number of a request: [`SAFETY_DIGITS`] digits in five groups of four
/// (`0429 1355 7120 3344 7765`) that the owner and the contact compare before the contact
/// answers.
#[must_use]
pub fn safety_number(request: &ContactPublic) -> String {
    safety_number_of(&request.text_bytes())
}

/// The safety number of the bytes of a request key (the suite's number and the key).
pub(crate) fn safety_number_of(request: &[u8]) -> String {
    let derived = blake3_derive_key(SAFETY_CONTEXT, request);
    let mut first = [0u8; 16];
    first.copy_from_slice(&derived[..16]);
    // 2^128 is not a multiple of 10^20, and the bias of the remainder is under one in 10^18.
    let modulus = 10u128.pow(SAFETY_DIGITS as u32);
    let digits = format!("{:020}", u128::from_le_bytes(first) % modulus);
    let groups: Vec<&str> = (0..SAFETY_DIGITS / 4)
        .map(|i| &digits[4 * i..4 * i + 4])
        .collect();
    groups.join(" ")
}

/// A contact's answer to a request: `share` sealed to the request key `to`,
/// `azlin-share-reply:<hex>`.
pub fn seal_reply(share: &CodeShare, to: &ContactPublic) -> Result<String, CryptoError> {
    Ok(format!(
        "{REPLY_PREFIX}{}",
        to_hex(&seal(KIND_REPLY, share, "", to)?)
    ))
}

/// A reply opened with the request's key.
pub fn open_reply(text: &str, request: &MemberKey) -> Result<CodeShare, CryptoError> {
    let bytes = text_bytes(text, REPLY_PREFIX).ok_or_else(|| damaged("not a reply"))?;
    open(KIND_REPLY, &bytes, request).map(|(share, _)| share)
}

/// A share as the recovering computer gets it: a reply (opened with the request's key) or a
/// printed share's text.
pub fn read_share(text: &str, request: &MemberKey) -> Result<CodeShare, CryptoError> {
    if text.trim().starts_with(REPLY_PREFIX) {
        return open_reply(text, request);
    }
    CodeShare::parse(text)
        .ok_or_else(|| damaged("neither a reply nor a printed share (S1-..., S2-... or S3-...)"))
}

#[path = "contacts_file.rs"]
mod file;
#[path = "contacts_key.rs"]
mod key;
pub use key::{BoxKey, ContactKey, ContactSecret};
pub use file::{
    contact_key_file, contact_key_from_file, max_key_file_bytes, read_contact_key_file,
    write_contact_key_file, KeyFileError, KEY_FILE_EXTENSION,
};

#[cfg(test)]
#[path = "contacts_box_test.rs"]
mod contacts_box_test;

#[cfg(test)]
#[path = "contacts_file_test.rs"]
mod contacts_file_test;

#[cfg(test)]
#[path = "contacts_strong_test.rs"]
mod contacts_strong_test;
