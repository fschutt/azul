//! The token of an account: the one secret text of the code base ([`azul_crypto::SecretText`]). It prints as nothing, it is wiped when it goes,
//! and a transport borrows it for the length of a closure to build its header.

pub use azul_crypto::SecretText as Secret;

/// `text` with every occurrence of each of `secrets` replaced by `***`. A child's stderr and a
/// host's error message pass through it before they reach a log.
#[must_use]
pub fn scrub(text: &str, secrets: &[&Secret]) -> String {
    let mut out = text.to_string();
    for secret in secrets {
        if !secret.is_empty() {
            out = secret.with(|needle| out.replace(needle, "***"));
        }
    }
    out
}
