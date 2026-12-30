//! The key of a request.
//!
//! A request has a key of its own, and files are sealed to its public half. The secret half is made from the key of the space and the id
//! of the request, so nobody has to store it or send it to anybody: whoever can read the space can open what comes into the request.
//!
//! *Example.* Anna's laptop makes a request for her mails and puts the public half into the member list ([`azlin_spaces::FileRequest`]). A
//! month later she gets a phone. It has the key of the space, and it opens the mails.
//!
//! **After a new key of the space the request keeps its key** until a manager writes another one into the list. Whoever was taken out knows
//! the old key of the space, so he could open what is sealed to the old key of the request, and the storage does not give it to him. A
//! device tries the keys of the space one after the other ([`secret_for`]).

use azlin_regbase::{RequestId, SealPublic};
use azlin_seams::SpaceId;
use azul_crypto::{
    kdf::blake3_derive_key,
    kem::{kem_keygen_from_seed, KemSecret},
    SuiteId,
};
use zeroize::Zeroizing;

use crate::sealed::SealError;

/// For which use the seed is derived.
const SEED: &str = "azlin 2026-12 key of a file request v1";

/// Both halves of the key of a request. `seal` is the key with which the space seals its packs (`SpaceKey::k_seal` of azlin-keys), and
/// `suite` the one that new keys have.
///
/// # Errors
///
/// [`SealError::NotSealed`]: this program cannot make a key of this suite.
pub fn request_key(
    suite: SuiteId,
    seal: &[u8; 32],
    space: &SpaceId,
    request: &RequestId,
) -> Result<(SealPublic, KemSecret), SealError> {
    let mut from = Zeroizing::new(Vec::with_capacity(64));
    from.extend_from_slice(seal);
    from.extend_from_slice(space.as_bytes());
    from.extend_from_slice(request.as_bytes());
    let seed = blake3_derive_key(SEED, &from);
    let (public, secret) = kem_keygen_from_seed(suite, &seed).map_err(|_| SealError::NotSealed)?;
    let public =
        SealPublic::new(public.suite, public.bytes).map_err(|_| SealError::NotSealed)?;
    Ok((public, secret))
}

/// The secret half of `key`, which the member list names for this request, when it was made from this key of the space.
#[must_use]
pub fn secret_for(
    key: &SealPublic,
    seal: &[u8; 32],
    space: &SpaceId,
    request: &RequestId,
) -> Option<KemSecret> {
    let (public, secret) = request_key(key.suite(), seal, space, request).ok()?;
    (public == *key).then_some(secret)
}

#[cfg(test)]
#[path = "key_test.rs"]
mod tests;
