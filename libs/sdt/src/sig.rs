//! `sdt.sig` (design 2.4): a small text that holds the signature over the exact bytes of `sdt.toml`.
//!
//! ```text
//! azproxy-sdt-sig 1
//! suite 3
//! publisher HEX64
//! signer HEX
//! signature HEX
//! ```
//!
//! The signature is made over the hash of the meta bytes under the label `azlin-sdt/v4 meta`, with the signing key of the owner that
//! signs the old container, so the publisher id of every site stays the same and no proxy is pinned again. `publisher` is
//! [`Suite::publisher_id`] of `signer`; the reader derives it again and compares.

use azul_crypto::rng::Rng;

use crate::{
    error::{Result, SdtError},
    keys::OwnerKeys,
    suite::{Suite, DIGEST_BYTES},
    text::{hex, unhex, unhex_vec},
};

/// The first line of the file.
pub const HEADER: &str = "azproxy-sdt-sig 1";
/// The label under which the hash of the meta bytes is signed.
pub const DOMAIN: &[u8] = b"azlin-sdt/v4 meta";

/// A signature text that was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sig {
    pub suite: Suite,
    pub publisher: [u8; DIGEST_BYTES],
    pub signer: Vec<u8>,
    pub signature: Vec<u8>,
}

fn bad(detail: impl Into<String>) -> SdtError {
    SdtError::zip("sdt-sig-format", detail)
}

/// What is signed: the hash of the label and the meta bytes.
#[must_use]
pub fn message(suite: Suite, meta: &[u8]) -> [u8; DIGEST_BYTES] {
    suite.digest(&[DOMAIN, meta])
}

/// The text of `sdt.sig` for `meta`, signed with the key of `owner`.
///
/// # Errors
///
/// `sdt-key-*` or `sdt-rng` when the key or the random source fails.
pub fn sign(meta: &[u8], owner: &OwnerKeys, rng: &mut dyn Rng) -> Result<String> {
    let suite = owner.suite;
    let signer = suite.signer_public(&owner.signing_seed)?;
    let signature = suite.sign(&owner.signing_seed, &message(suite, meta), rng)?;
    let publisher = suite.publisher_id(&signer);
    Ok(format!("{HEADER}\nsuite {}\npublisher {}\nsigner {}\nsignature {}\n", suite.id(), hex(&publisher), hex(&signer), hex(&signature)))
}

/// Reads the text of `sdt.sig`. Nothing is verified yet.
///
/// # Errors
///
/// `sdt-sig-format` for text that is not exactly the five lines above, for a suite this build does not know, or for a key or a
/// signature of the wrong length.
pub fn parse(text: &str) -> Result<Sig> {
    let mut lines = text.strip_suffix('\n').ok_or_else(|| bad("sdt.sig does not end with a line break"))?.split('\n');
    if lines.next() != Some(HEADER) {
        return Err(bad(format!("sdt.sig does not start with the line {HEADER}")));
    }
    let mut field = |name: &str| -> Result<&str> {
        let line = lines.next().ok_or_else(|| bad(format!("sdt.sig has no line {name}")))?;
        line.strip_prefix(name).and_then(|rest| rest.strip_prefix(' ')).ok_or_else(|| bad(format!("sdt.sig has {line:.40?} where the line {name} is expected")))
    };
    let suite_text = field("suite")?;
    let publisher_text = field("publisher")?;
    let signer_text = field("signer")?;
    let signature_text = field("signature")?;
    if lines.next().is_some() {
        return Err(bad("sdt.sig has lines after the signature"));
    }
    let id: u8 = suite_text.parse().map_err(|_| bad(format!("the suite {suite_text:?} of sdt.sig is no number")))?;
    let suite = Suite::from_id(id).map_err(|_| bad(format!("the suite {id} of sdt.sig is none of the suites this build knows")))?;
    let publisher = unhex::<DIGEST_BYTES>(publisher_text).ok_or_else(|| bad("the publisher of sdt.sig is 64 lower-case hexadecimal digits"))?;
    let signer = unhex_vec(signer_text).filter(|bytes| bytes.len() == suite.signer_public_bytes()).ok_or_else(|| bad(format!("the signer of sdt.sig is {} lower-case hexadecimal digits for suite {id}", 2 * suite.signer_public_bytes())))?;
    let signature = unhex_vec(signature_text).filter(|bytes| bytes.len() == suite.signature_bytes()).ok_or_else(|| bad(format!("the signature of sdt.sig is {} lower-case hexadecimal digits for suite {id}", 2 * suite.signature_bytes())))?;
    Ok(Sig { suite, publisher, signer, signature })
}

/// Checks that the signature holds for `meta` and that `publisher` is the id of `signer`.
///
/// # Errors
///
/// `sdt-reject-signature` when either fails.
pub fn verify(meta: &[u8], sig: &Sig) -> Result<()> {
    if sig.suite.publisher_id(&sig.signer) != sig.publisher {
        return Err(SdtError::zip("sdt-reject-signature", "the publisher of sdt.sig is not the id of its signer key"));
    }
    if !sig.suite.verify(&sig.signer, &message(sig.suite, meta), &sig.signature) {
        return Err(SdtError::zip("sdt-reject-signature", "the signature of sdt.sig does not hold for the bytes of sdt.toml (the file was changed after it was signed)"));
    }
    Ok(())
}

#[cfg(test)]
#[path = "sig_test.rs"]
mod tests;
