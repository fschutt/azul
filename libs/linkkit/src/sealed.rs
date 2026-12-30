//! Small things that belong to a link and lie in the storage, sealed: a random nonce, then the sealed bytes.

use azlin_keys::Entropy;
use azul_crypto::{
    aead::{aead_open_with_nonce, aead_seal_with_nonce, AeadAlg, TAG_BYTES},
    kdf::{kdf, Context},
};
use zeroize::Zeroizing;

const CIPHER: AeadAlg = AeadAlg::XChaCha20Poly1305;
const NONCE: usize = CIPHER.nonce_len();
/// How much longer the sealed bytes are.
pub(crate) const MORE: usize = NONCE + TAG_BYTES;

/// The computer gave no random bytes, or the cipher refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NotSealed;

/// Seals `plain`. The key is made of `key` and `what`, so a title never passes for a message. It opens only with the same
/// `bound`: what stands beside it in the open, for example the id of the link.
pub(crate) fn seal(
    what: &Context,
    key: &[u8; 32],
    bound: &[u8],
    plain: &[u8],
    entropy: &mut dyn Entropy,
) -> Result<Vec<u8>, NotSealed> {
    let key = key_of(what, key).ok_or(NotSealed)?;
    let mut sealed = vec![0u8; NONCE];
    entropy.fill(&mut sealed).map_err(|_| NotSealed)?;
    let body = aead_seal_with_nonce(CIPHER, key.as_slice(), &sealed, bound, plain)
        .map_err(|_| NotSealed)?;
    sealed.extend_from_slice(&body);
    Ok(sealed)
}

/// What [`seal`] has sealed. `None`: another key, something else, or a changed byte. Nobody can tell which.
pub(crate) fn open(
    what: &Context,
    key: &[u8; 32],
    bound: &[u8],
    sealed: &[u8],
) -> Option<Zeroizing<Vec<u8>>> {
    let key = key_of(what, key)?;
    let (nonce, body) = sealed.split_at_checked(NONCE)?;
    aead_open_with_nonce(CIPHER, key.as_slice(), nonce, bound, body).ok()
}

fn key_of(what: &Context, key: &[u8; 32]) -> Option<Zeroizing<[u8; 32]>> {
    let mut out = Zeroizing::new([0u8; 32]);
    kdf(what, &[key], out.as_mut_slice()).ok()?;
    Some(out)
}
