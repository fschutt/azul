//! The wrap of a member key to the escrow key, and the re-wrap to the member's new key.
//!
//! A wrap is the AZX envelope of `seal_to`, suite 4, sealed to the escrow public record. It goes to
//! `reg_wrap`. The context names the member and the escrow key id, so a wrap cannot be moved to
//! another member or another escrow key. The envelope header names the suite and the escrow key
//! id too: nothing guesses which key opens a wrap.
//!
//! After a recovery the agent opens the wrap and seals the member key to the member's NEW key
//! (suite 3 or stronger). That envelope has its own context, [`RECOVERED_CONTEXT`].

use azul_crypto::kem::{KemPublic, KemSecret};
use azul_crypto::limits::cap;
use azul_crypto::registry::{self, SUITE_STRONG_1024};
use azul_crypto::seal::{self, open, seal_to};
use azul_crypto::{CryptoError, KeyId, Policy, Rng};
use zeroize::Zeroizing;

use crate::error::EscrowError;
use crate::key::{check_escrow_suite, EscrowKey};

/// The context label of a wrap.
pub const WRAP_CONTEXT: &[u8] = b"azlin-escrow/v1/wrap";

/// The context label of a member key sealed to the member's new key after a recovery.
pub const RECOVERED_CONTEXT: &[u8] = b"azlin-escrow/v1/recovered";

/// The longest member id, in bytes.
pub const MAX_MEMBER_ID: usize = 128;

/// The longest member key a wrap takes, in bytes.
pub const MAX_MEMBER_KEY: usize = 16 * 1024;

/// The longest wrap, in bytes: a member key of the longest size plus the envelope of suite 4 (about
/// 23 KB) with room to spare.
pub const MAX_WRAP: usize = MAX_MEMBER_KEY + 24 * 1024;

pub(crate) fn check_member(member_id: &[u8]) -> Result<(), EscrowError> {
    if member_id.is_empty() {
        return Err(EscrowError::Malformed("escrow-member-id"));
    }
    if member_id.len() > MAX_MEMBER_ID {
        return Err(EscrowError::TooLarge { what: "escrow-member-id", len: member_id.len(), max: MAX_MEMBER_ID });
    }
    Ok(())
}

fn context(label: &[u8], member_id: &[u8], escrow: &KeyId) -> Vec<u8> {
    let mut ctx = Vec::with_capacity(label.len() + 1 + 2 + member_id.len() + escrow.0.len());
    ctx.extend_from_slice(label);
    ctx.push(0);
    // The member id is at most MAX_MEMBER_ID (128) bytes, so its length fits two bytes.
    let len = u16::try_from(member_id.len()).unwrap_or(u16::MAX);
    ctx.extend_from_slice(&len.to_be_bytes());
    ctx.extend_from_slice(member_id);
    ctx.extend_from_slice(&escrow.0);
    ctx
}

/// The context of the wrap of `member_id` to the escrow key `escrow`.
#[must_use]
pub fn wrap_context(member_id: &[u8], escrow: &KeyId) -> Vec<u8> {
    context(WRAP_CONTEXT, member_id, escrow)
}

/// The context of the member key sealed to the new key of `member_id` after a recovery.
#[must_use]
pub fn recovered_context(member_id: &[u8], escrow: &KeyId) -> Vec<u8> {
    context(RECOVERED_CONTEXT, member_id, escrow)
}

/// Wraps a member's key to the escrow public key: `seal_to` at suite 4.
///
/// # Errors
///
/// `Malformed("escrow-member-id")` or `TooLarge` for a member id that is empty or too long,
/// `Malformed("escrow-member-key")` or `TooLarge` for a key that is empty or over
/// [`MAX_MEMBER_KEY`], and the errors of `seal_to`.
pub fn wrap_member_key(policy: &Policy, member_id: &[u8], member_key: &[u8], escrow: &EscrowKey, rng: &mut dyn Rng) -> Result<Vec<u8>, EscrowError> {
    check_member(member_id)?;
    if member_key.is_empty() {
        return Err(EscrowError::Malformed("escrow-member-key"));
    }
    if member_key.len() > MAX_MEMBER_KEY {
        return Err(EscrowError::TooLarge { what: "escrow-member-key", len: member_key.len(), max: MAX_MEMBER_KEY });
    }
    check_escrow_suite(escrow.public().suite)?;
    let ctx = wrap_context(member_id, &escrow.id());
    Ok(seal_to(policy, escrow.public(), &ctx, member_key, rng)?)
}

/// Opens a wrap with the escrow KEM secret. The header must name the escrow suite and the key id
/// `escrow`.
///
/// # Errors
///
/// `Crypto(UnknownSuite)` for a suite this build does not know, `SuiteTooWeak` for a wrap under
/// another suite than 4, `WrongEscrowKey` for a wrap of another escrow key, and the errors of `open`
/// (`AuthFailed` for a damaged wrap or another member).
pub fn open_wrap(policy: &Policy, secret: &KemSecret, escrow: &KeyId, member_id: &[u8], wrap: &[u8]) -> Result<Zeroizing<Vec<u8>>, EscrowError> {
    check_member(member_id)?;
    cap("escrow-wrap", wrap.len(), MAX_WRAP)?;
    let header = seal::peek(wrap)?;
    check_escrow_suite(header.suite)?;
    if header.key_id != *escrow {
        return Err(EscrowError::WrongEscrowKey);
    }
    Ok(open(policy, secret, &wrap_context(member_id, escrow), wrap)?)
}

/// A wrap whose tag fails is a wrap the key does not open. Any other error stays as it is.
pub(crate) fn wrap_open_error(error: EscrowError) -> EscrowError {
    if matches!(error.crypto(), Some(CryptoError::AuthFailed)) {
        EscrowError::WrapDoesNotOpen
    } else {
        error
    }
}

/// The escrow key a wrap was made for, from its header.
///
/// # Errors
///
/// `Crypto(Malformed)` for a header that is none.
pub fn wrap_key_id(wrap: &[u8]) -> Result<KeyId, EscrowError> {
    Ok(seal::peek(wrap)?.key_id)
}

/// Checks the new key of a member: it must be a valid key of suite 3 or stronger. A weaker suite is
/// refused for a new write.
///
/// # Errors
///
/// `SuiteTooWeak` for a key below suite 3, `Crypto(UnknownSuite)`, `Crypto(BadKey)`.
pub(crate) fn check_new_key(new_key: &KemPublic) -> Result<(), EscrowError> {
    let suite = registry::suite(new_key.suite)?;
    let floor = registry::suite(SUITE_STRONG_1024)?.strength;
    if suite.strength < floor {
        return Err(EscrowError::SuiteTooWeak { suite: new_key.suite.0, needed: SUITE_STRONG_1024.0 });
    }
    new_key.validate()?;
    Ok(())
}

/// Seals a recovered member key to the member's new key. The new key must be suite 3 or stronger.
///
/// # Errors
///
/// `SuiteTooWeak` for a key below suite 3, `Crypto(UnknownSuite)`, and the errors of `seal_to`.
pub fn seal_recovered(policy: &Policy, member_id: &[u8], escrow: &KeyId, member_key: &[u8], new_key: &KemPublic, rng: &mut dyn Rng) -> Result<Vec<u8>, EscrowError> {
    check_member(member_id)?;
    check_new_key(new_key)?;
    Ok(seal_to(policy, new_key, &recovered_context(member_id, escrow), member_key, rng)?)
}

/// Opens a member key that was sealed to the member's new key after a recovery.
///
/// # Errors
///
/// The errors of `open`.
pub fn open_recovered(policy: &Policy, secret: &KemSecret, member_id: &[u8], escrow: &KeyId, envelope: &[u8]) -> Result<Zeroizing<Vec<u8>>, EscrowError> {
    check_member(member_id)?;
    Ok(open(policy, secret, &recovered_context(member_id, escrow), envelope)?)
}

#[cfg(test)]
#[path = "wrap_test.rs"]
mod wrap_test;
