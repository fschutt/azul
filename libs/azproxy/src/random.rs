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

#[cfg(test)]
#[path = "random_test.rs"]
mod tests;
