//! The password hashes that a site's own user table holds, checked and never made here.
//!
//! The peer is "the site's own users" (owner decision O3 of 2026-12-19): an application wrote its passwords as bcrypt
//! (PHP's `password_hash`, WordPress since 6.8 with its own first step), argon2 (the PHC text form) or phpass (the portable hashes
//! of WordPress and phpBB). The form is fixed by the table, so this is a compatibility check, named here and used for nothing of ours:
//! our own passwords are the role [`crate::pwhash`].
//!
//! The text of a hash is read strictly. PHP has taken two kinds of broken hash as good ones, and neither passes here: a bcrypt salt that
//! holds a `$` (CVE-2023-0567) is not in the alphabet, and a password with a NUL byte, which bcrypt cuts at the NUL (CVE-2024-3096), is
//! wrong for every bcrypt hash.
//!
//! The cost of a hash is a number of the table, so it is capped: a row that asks for more work than [`MAX_BCRYPT_COST`],
//! [`MAX_ARGON2_KIB`], [`MAX_ARGON2_PASSES`] or [`MAX_PHPASS_LOG2`] is refused before any work is done.

use argon2::{Algorithm, Argon2, Block, Params, Version};
use blowfish::Blowfish;
use hmac::{Hmac, Mac};
use md5::{Digest, Md5};
use zeroize::Zeroizing;

use crate::ct::ct_eq;
use crate::error::CryptoError;

/// The highest cost of a bcrypt hash that is computed (PHP makes 10 to 12).
pub const MAX_BCRYPT_COST: u32 = 15;
/// The most memory of an argon2 hash that is computed, in KiB (PHP makes 65,536).
pub const MAX_ARGON2_KIB: u32 = 256 * 1024;
/// The most passes of an argon2 hash that is computed (PHP makes 4).
pub const MAX_ARGON2_PASSES: u32 = 12;
/// The most lanes of an argon2 hash that is computed.
pub const MAX_ARGON2_LANES: u32 = 8;
/// The highest count of a phpass hash that is computed, as a power of two (WordPress makes 13).
pub const MAX_PHPASS_LOG2: u32 = 18;
/// The longest password that is checked. WordPress and phpass stop at the same length.
pub const MAX_PASSWORD_BYTES: usize = 4096;
/// The longest text of a hash that is read.
pub const MAX_HASH_CHARS: usize = 512;

/// Which kind of hash a text is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PasswordHashKind {
    /// `$2y$`, `$2b$`, `$2a$`, and `$wp$2y$` of WordPress.
    Bcrypt,
    /// `$argon2id$` and `$argon2i$`.
    Argon2,
    /// `$P$` (WordPress) and `$H$` (phpBB).
    Phpass,
}

/// The kind of `hash`, by its first characters. `None` for a text that is none of them (a plain password, an MD5 sum).
#[must_use]
pub fn password_hash_kind(hash: &str) -> Option<PasswordHashKind> {
    if hash.starts_with("$argon2id$") || hash.starts_with("$argon2i$") {
        Some(PasswordHashKind::Argon2)
    } else if hash.starts_with("$P$") || hash.starts_with("$H$") {
        Some(PasswordHashKind::Phpass)
    } else if ["$2y$", "$2b$", "$2a$", "$wp$2y$"].iter().any(|start| hash.starts_with(start)) {
        Some(PasswordHashKind::Bcrypt)
    } else {
        None
    }
}

/// Whether `password` is the one of `hash`. The compare takes the same time for every wrong password; the time of the computation
/// depends on the cost in the hash.
///
/// # Errors
///
/// `Malformed("password-hash")` for a text that is no hash of a known kind, `CostOutOfRange` for a cost above the caps of this module,
/// `TooLarge` for a password over [`MAX_PASSWORD_BYTES`].
pub fn password_verify(hash: &str, password: &[u8]) -> Result<bool, CryptoError> {
    crate::limits::cap("password", password.len(), MAX_PASSWORD_BYTES)?;
    if hash.len() > MAX_HASH_CHARS {
        return Err(bad());
    }
    match password_hash_kind(hash).ok_or_else(bad)? {
        PasswordHashKind::Bcrypt => match hash.strip_prefix("$wp") {
            Some(inner) => bcrypt_verify(inner, wordpress_first_step(password)?.as_bytes()),
            None => bcrypt_verify(hash, password),
        },
        PasswordHashKind::Argon2 => argon2_verify(hash, password),
        PasswordHashKind::Phpass => phpass_verify(hash, password),
    }
}

fn bad() -> CryptoError {
    CryptoError::Malformed("password-hash")
}

fn cost(what: &'static str, value: u32, min: u32, max: u32) -> Result<(), CryptoError> {
    if (min..=max).contains(&value) {
        Ok(())
    } else {
        Err(CryptoError::CostOutOfRange { what, value: u64::from(value), min: u64::from(min), max: u64::from(max) })
    }
}

/// The value of `byte` in `alphabet` (64 characters).
fn digit(alphabet: &[u8; 64], byte: u8) -> Option<u32> {
    alphabet.iter().position(|have| *have == byte).and_then(|at| u32::try_from(at).ok())
}

/// Text of 6 bits a character, the first character in the high bits, without padding. The bits left over at the end are dropped.
fn decode_high_first(alphabet: &[u8; 64], text: &str) -> Option<Vec<u8>> {
    let (mut held, mut bits) = (0u32, 0u32);
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    for byte in text.bytes() {
        held = (held << 6) | digit(alphabet, byte)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((held >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

static BCRYPT_ALPHABET: &[u8; 64] = b"./ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
static STANDARD_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
static PHPASS_ALPHABET: &[u8; 64] = b"./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// The first step of WordPress 6.8 and later: base64 of HMAC-SHA-384 of the password, so that bcrypt sees all of a long password.
fn wordpress_first_step(password: &[u8]) -> Result<Zeroizing<String>, CryptoError> {
    let mut mac = <Hmac<sha2::Sha384> as Mac>::new_from_slice(b"wp-sha384").map_err(|_| CryptoError::BadKey("hmac-key"))?;
    mac.update(password);
    let sum = Zeroizing::new(<[u8; 48]>::from(mac.finalize().into_bytes()));
    // 48 bytes are 64 characters with no padding.
    let mut out = Zeroizing::new(String::with_capacity(64));
    for three in sum.chunks_exact(3) {
        let held = (u32::from(three[0]) << 16) | (u32::from(three[1]) << 8) | u32::from(three[2]);
        for shift in [18, 12, 6, 0] {
            out.push(char::from(STANDARD_ALPHABET[((held >> shift) & 63) as usize]));
        }
    }
    Ok(out)
}

/// `$2y$CC$` + 22 characters of salt + 31 characters of hash: 60 characters, no more and no less.
fn bcrypt_verify(hash: &str, password: &[u8]) -> Result<bool, CryptoError> {
    if hash.len() != 60 || !hash.is_ascii() || hash.as_bytes()[6] != b'$' {
        return Err(bad());
    }
    let digits = &hash[4..6];
    if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(bad());
    }
    let rounds: u32 = digits.parse().map_err(|_| bad())?;
    cost("bcrypt-cost", rounds, 4, MAX_BCRYPT_COST)?;
    let salt = decode_high_first(BCRYPT_ALPHABET, &hash[7..29]).ok_or_else(bad)?;
    let stored = decode_high_first(BCRYPT_ALPHABET, &hash[29..60]).ok_or_else(bad)?;
    let salt: [u8; 16] = salt.try_into().map_err(|_| bad())?;
    // bcrypt would cut the password at a NUL byte and take every password with the same start.
    let whole = !password.contains(&0);
    let mut key = Zeroizing::new(password.to_vec());
    key.push(0);
    key.truncate(72);
    let sum = Zeroizing::new(bcrypt_raw(rounds, &salt, &key));
    Ok(ct_eq(&sum[..23], &stored) & whole)
}

fn bcrypt_raw(rounds: u32, salt: &[u8; 16], key: &[u8]) -> [u8; 24] {
    let mut state = Blowfish::bc_init_state();
    state.salted_expand_key(salt, key);
    for _ in 0..(1u32 << rounds) {
        state.bc_expand_key(key);
        state.bc_expand_key(salt);
    }
    // "OrpheanBeholderScryDoubt", as the scheme fixes it.
    let mut text = [0x4f72_7068u32, 0x6561_6e42, 0x6568_6f6c, 0x6465_7253, 0x6372_7944, 0x6f75_6274];
    for pair in text.chunks_exact_mut(2) {
        for _ in 0..64 {
            let sealed = state.bc_encrypt([pair[0], pair[1]]);
            pair.copy_from_slice(&sealed);
        }
    }
    let mut out = [0u8; 24];
    for (four, word) in out.chunks_exact_mut(4).zip(text) {
        four.copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// `$argon2id$v=19$m=65536,t=4,p=1$SALT$HASH`.
fn argon2_verify(hash: &str, password: &[u8]) -> Result<bool, CryptoError> {
    let parts: Vec<&str> = hash.split('$').collect();
    let ["", kind, "v=19", costs, salt, stored] = parts.as_slice() else { return Err(bad()) };
    let algorithm = match *kind {
        "argon2id" => Algorithm::Argon2id,
        "argon2i" => Algorithm::Argon2i,
        _ => return Err(bad()),
    };
    let mut numbers = [0u32; 3];
    let fields: Vec<&str> = costs.split(',').collect();
    if fields.len() != 3 {
        return Err(bad());
    }
    for ((slot, field), name) in numbers.iter_mut().zip(fields).zip(["m=", "t=", "p="]) {
        let digits = field.strip_prefix(name).filter(|digits| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())).ok_or_else(bad)?;
        *slot = digits.parse().map_err(|_| bad())?;
    }
    let [memory, passes, lanes] = numbers;
    cost("argon2-memory-kib", memory, 8, MAX_ARGON2_KIB)?;
    cost("argon2-passes", passes, 1, MAX_ARGON2_PASSES)?;
    cost("argon2-lanes", lanes, 1, MAX_ARGON2_LANES)?;
    let salt = decode_high_first(STANDARD_ALPHABET, salt).filter(|salt| (8..=64).contains(&salt.len())).ok_or_else(bad)?;
    let stored = decode_high_first(STANDARD_ALPHABET, stored).filter(|sum| (16..=64).contains(&sum.len())).ok_or_else(bad)?;
    let params = Params::new(memory, passes, lanes, Some(stored.len())).map_err(|_| bad())?;
    // The memory is taken fallibly: a server that has none left answers with an error and does not end.
    let count = params.block_count();
    let mut blocks: Vec<Block> = Vec::new();
    blocks.try_reserve_exact(count).map_err(|_| CryptoError::CostOutOfRange { what: "kdf-memory-unavailable", value: u64::from(memory), min: 0, max: 0 })?;
    blocks.resize(count, Block::default());
    let mut sum = Zeroizing::new(vec![0u8; stored.len()]);
    Argon2::new(algorithm, Version::V0x13, params).hash_password_into_with_memory(password, &salt, &mut sum, &mut blocks).map_err(|_| bad())?;
    Ok(ct_eq(&sum, &stored))
}

/// `$P$` + one character of count + 8 characters of salt + 22 characters of hash: 34 characters.
fn phpass_verify(hash: &str, password: &[u8]) -> Result<bool, CryptoError> {
    if hash.len() != 34 || !hash.is_ascii() {
        return Err(bad());
    }
    let log2 = digit(PHPASS_ALPHABET, hash.as_bytes()[3]).ok_or_else(bad)?;
    cost("phpass-count", log2, 7, MAX_PHPASS_LOG2)?;
    if !hash.bytes().skip(12).all(|byte| digit(PHPASS_ALPHABET, byte).is_some()) {
        return Err(bad());
    }
    let mut sum: [u8; 16] = Md5::new().chain_update(&hash.as_bytes()[4..12]).chain_update(password).finalize().into();
    for _ in 0..(1u32 << log2) {
        sum = Md5::new().chain_update(sum).chain_update(password).finalize().into();
    }
    // 16 bytes as 22 characters, three bytes at a time, the first character in the low bits.
    let mut text = Vec::with_capacity(22);
    for three in sum.chunks(3) {
        let mut held = 0u32;
        for (at, byte) in three.iter().enumerate() {
            held |= u32::from(*byte) << (8 * at);
        }
        for at in 0..=three.len() {
            text.push(PHPASS_ALPHABET[((held >> (6 * at)) & 63) as usize]);
        }
    }
    Ok(ct_eq(&text, &hash.as_bytes()[12..]))
}

#[cfg(test)]
#[path = "compat_password_test.rs"]
mod compat_password_test;
