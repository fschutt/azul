//! Random text from the random source of the system, through the role crate.

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::text::hex;
use azul_crypto::Rng;

/// `bytes` random bytes as lower-case hexadecimal.
///
/// # Errors
///
/// A failure (1, `entropy`) when the random source does not answer.
pub fn hex_token(rng: &mut dyn Rng, bytes: usize) -> Result<String, Failure> {
    let mut buffer = vec![0u8; bytes];
    rng.fill(&mut buffer).map_err(|_| Failure::new(exit::FAILED, "entropy", "the random source of this computer did not answer"))?;
    Ok(hex(&buffer))
}

/// The letters of a made secret: no sign that a shell, an address or a configuration file reads as more than itself.
static LETTERS: &[u8; 62] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

/// A secret for a program: 32 letters and digits (190 bits). A program that takes its key as it is, for a cipher with a key of 32 bytes, has one
/// of the right length in it, and to a program that makes its key out of a text it is a text like any other.
///
/// # Errors
///
/// A failure (1, `entropy`) when the random source does not answer.
pub fn key_text(rng: &mut dyn Rng) -> Result<String, Failure> {
    let mut text = String::with_capacity(KEY_LETTERS);
    let mut buffer = zeroize::Zeroizing::new([0u8; 2 * KEY_LETTERS]);
    while text.len() < KEY_LETTERS {
        rng.fill(&mut buffer[..]).map_err(|_| Failure::new(exit::FAILED, "entropy", "the random source of this computer did not answer"))?;
        // The bytes above the last whole round of the letters are left out, so each letter comes equally often.
        let letters = buffer.iter().filter_map(|byte| (*byte < 248).then(|| LETTERS.get(usize::from(byte % 62))).flatten());
        text.extend(letters.take(KEY_LETTERS - text.len()).map(|letter| char::from(*letter)));
    }
    Ok(text)
}

/// How long the text of [`key_text`] is.
pub const KEY_LETTERS: usize = 32;

#[cfg(test)]
#[path = "random_test.rs"]
mod tests;
