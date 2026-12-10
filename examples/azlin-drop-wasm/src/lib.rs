//! The sealing half of `azlin-drop` for a Cloudflare Worker.
//!
//! The Email Worker (`examples/azlin-mail-worker`) seals each incoming message to the drive's drop
//! key. For the hybrid key (suite 5: X25519 and ML-KEM-1024) the browser's Web Crypto has no
//! algorithm, so the Worker runs this module, built for `wasm32-unknown-unknown`, and calls
//! [`seal_into`] through the C functions of [`abi`].
//!
//! - The module takes no random source of its own. The Worker draws [`ENTROPY_LEN`] bytes with
//!   `crypto.getRandomValues` and hands them over, so the module imports nothing from the host.
//!   [`Supplied`] gives them to `azlin_drop::seal` in the order the suite draws them: the X25519
//!   secret, the ML-KEM message, the XChaCha20 nonce.
//! - The key is the drive's public key record (the JSON `azdrive` writes into `drop.json`:
//!   suite, key id, base64 of the bundle). A record whose key id is not the bundle's is refused.
//! - The result is the file `azlin_drop::open` reads: header, key halves, nonce, ciphertext, tag.
//!
//! The module holds no state between two calls.

pub mod abi;
mod supplied;

pub use supplied::Supplied;

use azlin_drop::{keys::DropPublic, seal, DropError, DropPublicRecord};

/// How many random bytes one seal draws: 32 (X25519 secret), 32 (ML-KEM message), 24 (nonce).
pub const ENTROPY_LEN: usize = 32 + 32 + 24;

/// The record is not the JSON of a drop public key record.
pub const ERR_RECORD: i32 = -1;
/// The record names a suite this module does not know, or a key that is not valid for it.
pub const ERR_KEY: i32 = -2;
/// The plaintext is over the cap of a drop.
pub const ERR_TOO_LARGE: i32 = -3;
/// The random bytes are fewer than a seal draws.
pub const ERR_ENTROPY: i32 = -4;
/// The sealing itself failed (a key of low order, the post-quantum half, the cipher).
pub const ERR_SEAL: i32 = -5;
/// The output buffer is smaller than the sealed file.
pub const ERR_OUT: i32 = -6;
/// A length or a pointer the caller gave is not usable.
pub const ERR_ARGUMENT: i32 = -7;

/// What the sealed file weighs over its plaintext: the header, the key halves, the nonce, the
/// length and the tag.
pub const OVERHEAD: usize = seal::OVERHEAD;

/// The code of an error, for the caller on the other side of the module's edge.
#[must_use]
pub fn code_of(error: &DropError) -> i32 {
    match error {
        DropError::Entropy => ERR_ENTROPY,
        DropError::BadPublicKey | DropError::UnknownSuite(_) | DropError::Refused(_) => ERR_KEY,
        DropError::BadRecord(_) => ERR_RECORD,
        DropError::TooLarge { .. } => ERR_TOO_LARGE,
        _ => ERR_SEAL,
    }
}

/// `plaintext` sealed to the key of `record`, bound to `ctx`, written to `out`. Returns the number
/// of bytes written, or a negative code.
///
/// `random` must hold at least [`ENTROPY_LEN`] bytes. `out` must hold [`OVERHEAD`] plus the
/// plaintext's length.
#[must_use]
pub fn seal_into(
    record: &[u8],
    ctx: &[u8],
    plaintext: &[u8],
    random: &[u8],
    out: &mut [u8],
) -> i32 {
    if plaintext.len() > seal::MAX_PLAINTEXT {
        return ERR_TOO_LARGE;
    }
    if out.len() < plaintext.len() + OVERHEAD {
        return ERR_OUT;
    }
    let public = match public_of(record) {
        Ok(public) => public,
        Err(code) => return code,
    };
    let mut supplied = Supplied::new(random);
    let sealed = match seal::seal(&public, ctx, plaintext, &mut supplied) {
        Ok(sealed) => sealed,
        Err(error) => return code_of(&error),
    };
    let Some(target) = out.get_mut(..sealed.len()) else {
        return ERR_OUT;
    };
    target.copy_from_slice(&sealed);
    i32::try_from(sealed.len()).unwrap_or(ERR_ARGUMENT)
}

/// The key a record names. A record that is not JSON is [`ERR_RECORD`].
fn public_of(record: &[u8]) -> Result<DropPublic, i32> {
    let record: DropPublicRecord = serde_json::from_slice(record).map_err(|_| ERR_RECORD)?;
    record.to_public().map_err(|error| code_of(&error))
}

#[cfg(test)]
mod abi_tests;
#[cfg(test)]
mod seal_tests;
