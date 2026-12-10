//! The text forms of the strong lane: a contact card, a recovery request, a sealed share and a
//! reply, as a person pastes them (crypto audit 2026-12-09, row CRYPTO-33).
//!
//! The forms are the old prefixes with a version marker after them:
//!
//! | text | what | bytes |
//! |---|---|---|
//! | `azlin-contact:s3:<hex>` | a [`StrongPublic`]: the KEM key and the signature keys of a contact | 4,291 |
//! | `azlin-recover:s3:<hex>` | the suite-3 KEM public key of the one-time key a recovering computer made | 1,665 |
//! | `azlin-share:s3:<hex>` | a [`StrongEnvelope`] that holds one share and is sealed to a contact | about 6,600 |
//! | `azlin-share-reply:s3:<hex>` | a contact's share sealed to the request's key, the same shape | about 6,600 |
//!
//! The marker is `s3:`, which names the suite. A hex digit is never `s`, so a strong text and an
//! old text cannot be mistaken for each other: the old readers refuse the strong forms, these
//! readers refuse the old forms, and [`text_kind`] tells a caller which reader to use. A marker of
//! another suite is an error, never a guess. The longest strong text is about 13,300 characters,
//! under `MAX_TEXT_LEN` of 16 KiB.
//!
//! Hex is lower case. White space around the text and line breaks inside it are allowed, as in the
//! old forms. Every parser caps its input first and answers with an error, never a panic.
//!
//! Caller: INT-S15-1 (the recovery screen: the contact card, the request, the share and the
//! reply travel as text).

use azul_crypto::error::CryptoError;
use azul_crypto::kem::{kem_public_len, KemPublic};
use azul_crypto::policy::Policy;

use super::{StrongEnvelope, StrongError, StrongPublic, STRONG_SUITE};
use crate::envelope::{CtxKind, RecoveryMethod};
use crate::recovery::contacts::{body_after, hex_bytes, hex_lower, CONTACT_PREFIX, MAX_TEXT_LEN, REPLY_PREFIX, REQUEST_PREFIX, SHARE_PREFIX};
use crate::recovery::RecoveryError;

/// The marker after the prefix of every strong text form: `s` and the suite number, then a colon.
///
/// Caller: every function of this module, the tests.
pub const STRONG_MARK: &str = "s3:";

/// The four forms a person pastes.
///
/// Caller: [`text_kind`], INT-S15-1 (the paste box of the recovery screen).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextForm {
    /// `azlin-contact:`
    Contact,
    /// `azlin-recover:`
    Request,
    /// `azlin-share:`
    Share,
    /// `azlin-share-reply:`
    Reply,
}

/// Which form a text is and whether it is the strong one.
///
/// Caller: INT-S15-1 (it picks the reader, and flags an old form for rotation).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextKind {
    /// The form, from the prefix.
    pub form: TextForm,
    /// Whether the marker `s3:` follows the prefix.
    pub strong: bool,
}

impl TextKind {
    /// Whether the text is an old form. An old contact, request or share names keys that the
    /// strong lane does not use, so the owner is asked to rotate them.
    ///
    /// Caller: INT-S15-1 (the "rotate" flag of the recovery dashboard).
    pub fn rotate(&self) -> bool {
        !self.strong
    }
}

/// The prefixes and the forms they stand for. `azlin-share-reply:` does not start with
/// `azlin-share:`, so the order does not matter.
static FORMS: [(&str, TextForm); 4] = [
    (CONTACT_PREFIX, TextForm::Contact),
    (REQUEST_PREFIX, TextForm::Request),
    (SHARE_PREFIX, TextForm::Share),
    (REPLY_PREFIX, TextForm::Reply),
];

/// The form of a pasted text and whether it is strong: the prefix decides the form, the marker the
/// version. A text of an old form (no marker) is `strong: false`. A marker of another suite
/// (`s4:`) is `Malformed("text-marker")`: this build does not read it and does not guess.
///
/// Caller: INT-S15-1 (the paste box, before it picks a reader).
pub fn text_kind(text: &str) -> Result<TextKind, StrongError> {
    if text.len() > MAX_TEXT_LEN {
        return Err(StrongError::Code(RecoveryError::TextTooLong));
    }
    let text = text.trim();
    for (prefix, form) in FORMS.iter() {
        let Some(rest) = text.strip_prefix(*prefix) else {
            continue;
        };
        if rest.starts_with(STRONG_MARK) {
            return Ok(TextKind { form: *form, strong: true });
        }
        let names_a_version = rest.bytes().next().is_some_and(|byte| byte.is_ascii_alphabetic() && !byte.is_ascii_hexdigit());
        if names_a_version {
            return Err(StrongError::Malformed("text-marker"));
        }
        return Ok(TextKind { form: *form, strong: false });
    }
    Err(StrongError::Code(RecoveryError::TextPrefix))
}

/// The text of `bytes` under `prefix`, with the marker.
fn strong_text(prefix: &str, bytes: &[u8]) -> String {
    format!("{prefix}{STRONG_MARK}{}", hex_lower(bytes))
}

/// The bytes of a text under `prefix`: the prefix, the marker, lower case hex. The text is capped
/// at `MAX_TEXT_LEN` before it is read.
fn strong_bytes(prefix: &str, text: &str) -> Result<Vec<u8>, StrongError> {
    let body = body_after(text, prefix).map_err(StrongError::Code)?;
    let digits = body.strip_prefix(STRONG_MARK).ok_or(StrongError::Malformed("text-marker"))?;
    hex_bytes(digits).map_err(StrongError::Code)
}

/// Whether the envelope holds a share: the context of a recovery slot of the method `Share`.
fn require_share(envelope: &StrongEnvelope) -> Result<(), StrongError> {
    let ctx = envelope.ctx();
    match (ctx.kind(), ctx.method()) {
        (CtxKind::Recovery, Some(RecoveryMethod::Share)) => Ok(()),
        _ => Err(StrongError::Code(RecoveryError::WrongCtx)),
    }
}

/// `azlin-contact:s3:<hex>`: the strong public key of a contact, 4,291 bytes of it.
///
/// Caller: INT-S15-1 (a contact's app shows its card).
pub fn contact_text(public: &StrongPublic) -> String {
    strong_text(CONTACT_PREFIX, &public.to_bytes())
}

/// The strong public key of a contact card (`contact_text`). The keys are checked.
///
/// Caller: INT-S15-1 (the owner reads a contact's card).
pub fn contact_from_text(text: &str) -> Result<StrongPublic, StrongError> {
    StrongPublic::from_bytes(&strong_bytes(CONTACT_PREFIX, text)?)
}

/// `azlin-recover:s3:<hex>`: the suite-3 KEM public key of a recovery request. A key of another
/// suite has no text.
///
/// Caller: INT-S15-1 (the recovering computer shows its request).
pub fn request_text(kem: &KemPublic) -> Result<String, StrongError> {
    if kem.suite.0 != STRONG_SUITE.0 {
        return Err(StrongError::Crypto(CryptoError::UnknownSuite(kem.suite.0)));
    }
    Ok(strong_text(REQUEST_PREFIX, &kem.bytes))
}

/// The KEM public key of a request (`request_text`): the exact length of suite 3, and the key is
/// checked.
///
/// Caller: INT-S15-1 (a contact reads the request).
pub fn request_from_text(text: &str) -> Result<KemPublic, StrongError> {
    let bytes = strong_bytes(REQUEST_PREFIX, text)?;
    if bytes.len() != kem_public_len(STRONG_SUITE)? {
        return Err(StrongError::Malformed("text-request-length"));
    }
    let kem = KemPublic { suite: STRONG_SUITE, bytes };
    kem.validate()?;
    Ok(kem)
}

/// `azlin-share:s3:<hex>`: a sealed share as text. An envelope of another context has no text.
///
/// Caller: INT-S15-1 (the owner hands a contact its share).
pub fn share_text(envelope: &StrongEnvelope) -> Result<String, StrongError> {
    require_share(envelope)?;
    Ok(strong_text(SHARE_PREFIX, &envelope.to_bytes()))
}

/// The sealed share of a text (`share_text`). The input is capped, and the context must be a
/// share's.
///
/// Caller: INT-S15-1 (the contact's app reads what the owner sent).
pub fn share_from_text(policy: &Policy, text: &str) -> Result<StrongEnvelope, StrongError> {
    let envelope = StrongEnvelope::from_bytes(policy, &strong_bytes(SHARE_PREFIX, text)?)?;
    require_share(&envelope)?;
    Ok(envelope)
}

/// `azlin-share-reply:s3:<hex>`: a contact's answer to a request, a share sealed to the request's
/// key.
///
/// Caller: INT-S15-1 (the contact's app answers a request).
pub fn reply_text(envelope: &StrongEnvelope) -> Result<String, StrongError> {
    require_share(envelope)?;
    Ok(strong_text(REPLY_PREFIX, &envelope.to_bytes()))
}

/// The reply of a text (`reply_text`).
///
/// Caller: INT-S15-1 (the recovering computer reads a contact's answer).
pub fn reply_from_text(policy: &Policy, text: &str) -> Result<StrongEnvelope, StrongError> {
    let envelope = StrongEnvelope::from_bytes(policy, &strong_bytes(REPLY_PREFIX, text)?)?;
    require_share(&envelope)?;
    Ok(envelope)
}
