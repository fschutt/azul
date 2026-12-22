//! The two primitives OpenPGP mail fixes beside the library that does the OpenPGP work: the SHA-1
//! of a Web Key Directory address, and the look at a public key of a curve before anything is
//! sealed to it or checked under it.

/// The hash of the local part of an address in the Web Key Directory
/// (draft-koch-openpgp-webkey-service, section 3.1: SHA-1, written in z-base-32). It names a file on
/// the key's server and protects nothing: two addresses that hash alike get a key whose user ID is
/// compared with the address afterwards. `local_part` has its ASCII capitals already lowered.
#[must_use]
pub fn wkd_local_part_hash(local_part: &[u8]) -> [u8; 20] {
    use sha1::{Digest, Sha1};
    Sha1::digest(local_part).into()
}

/// Whether a 32-byte X25519 public key gives a shared secret that depends on the other side's
/// secret. A point of small order gives zeros whatever the secret is: what is sealed to it can be
/// read by anyone.
#[must_use]
pub fn x25519_public_is_usable(public: &[u8; 32]) -> bool {
    // Any clamped scalar is a multiple of the cofactor, so one fixed scalar tells: the product with
    // a point of small order is the identity for all of them.
    let probe = x25519_dalek::StaticSecret::from([1u8; 32]);
    probe.diffie_hellman(&x25519_dalek::PublicKey::from(*public)).was_contributory()
}

/// Whether RSA private operations are blinded even when the caller passes no random source (feature
/// `rsa-blinding`). A crate that leaves RSA to a library asserts it in a test.
pub const RSA_ALWAYS_BLINDED: bool = cfg!(feature = "rsa-blinding");

#[cfg(test)]
#[path = "compat_openpgp_test.rs"]
mod compat_openpgp_test;
