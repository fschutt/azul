//! The OpenSSH user and host key types as compatibility suites, and the key pair of the hybrid.
//!
//! An SSH key type is fixed by the protocol, so it is a compat suite ([`crate::registry`]): the
//! code that makes or chooses a key names the suite, and this table gives the name OpenSSH writes.
//! A later type (`ssh-mldsa87-p384` once OpenSSH enables it, or the name of a final RFC) is a new
//! suite id and a new row, not an edit of the callers.
//!
//! `ssh-mldsa44-ed25519` (draft-ietf-sshm-composite-sigs-01, OpenSSH 10.6): the public key is the
//! ML-DSA-44 public key (1312 bytes) followed by the Ed25519 public key (32 bytes); the private key
//! is the two seeds, ML-DSA first (32 + 32 bytes). Both are made here from the seeds, with the
//! `ml-dsa` and `ed25519-dalek` crates the suites already use.

use zeroize::Zeroizing;

use crate::compat::ed25519_from_seed;
use crate::error::CryptoError;
use crate::ids::SuiteId;
use crate::registry::{SUITE_COMPAT_SSH_ED25519, SUITE_COMPAT_SSH_MLDSA44_ED25519};
use crate::rng::Rng;

/// The OpenSSH key type names, strongest first, with the suite that names each. A key is made
/// under the first suite the peer takes.
pub static SSH_SIG: [(&str, SuiteId); 2] = [("ssh-mldsa44-ed25519", SUITE_COMPAT_SSH_MLDSA44_ED25519), ("ssh-ed25519", SUITE_COMPAT_SSH_ED25519)];

/// The bytes of the public key of `ssh-mldsa44-ed25519`.
pub const SSH_MLDSA44_ED25519_PUBLIC_BYTES: usize = 1344;
/// The bytes of the private key of `ssh-mldsa44-ed25519`: the two seeds.
pub const SSH_MLDSA44_ED25519_SEED_BYTES: usize = 64;

/// The OpenSSH name of the key type of `suite`; `None` for a suite that is no SSH key type.
#[must_use]
pub fn ssh_sig_name(suite: SuiteId) -> Option<&'static str> {
    SSH_SIG.iter().find(|(_, s)| *s == suite).map(|(name, _)| *name)
}

/// The suite of the OpenSSH key type `name`; `None` for a type this build does not name.
#[must_use]
pub fn ssh_sig_suite(name: &str) -> Option<SuiteId> {
    SSH_SIG.iter().find(|(n, _)| *n == name).map(|(_, suite)| *suite)
}

/// The public key of `ssh-mldsa44-ed25519` for the two seeds (ML-DSA-44 seed, then Ed25519 seed).
#[must_use]
pub fn ssh_mldsa44_ed25519_public(seeds: &[u8; SSH_MLDSA44_ED25519_SEED_BYTES]) -> Vec<u8> {
    let mut mldsa_seed = ml_dsa::Seed::default();
    mldsa_seed.copy_from_slice(&seeds[..32]);
    let key = ml_dsa::ExpandedSigningKey::<ml_dsa::MlDsa44>::from_seed(&mldsa_seed);
    let mut ed_seed = Zeroizing::new([0u8; 32]);
    ed_seed.copy_from_slice(&seeds[32..]);
    let mut public = key.verifying_key().encode().as_slice().to_vec();
    public.extend_from_slice(&ed25519_from_seed(&ed_seed).public());
    public
}

/// A new `ssh-mldsa44-ed25519` key pair: the two seeds (the private key) and the public key.
///
/// # Errors
///
/// `Rng` when the source fails.
pub fn ssh_mldsa44_ed25519_generate(rng: &mut dyn Rng) -> Result<(Zeroizing<[u8; SSH_MLDSA44_ED25519_SEED_BYTES]>, Vec<u8>), CryptoError> {
    let mut seeds = Zeroizing::new([0u8; SSH_MLDSA44_ED25519_SEED_BYTES]);
    rng.fill(&mut *seeds)?;
    let public = ssh_mldsa44_ed25519_public(&seeds);
    Ok((seeds, public))
}
