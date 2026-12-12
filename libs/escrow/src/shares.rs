//! Shares of the master seed: the split, the join, and the share seals to the officers.
//!
//! A share is 65 bytes: the index byte (1 to 255) and 64 bytes of `y`. The split is the GF(256)
//! Shamir code of `azul_crypto::shamir`. Nobody holds two shares in the clear: a share is sealed with
//! `seal_to` to one officer's key bundle, at the strongest suite that bundle has. A bundle weaker
//! than the custody's suite is refused for a new share (the owner's root: suite 4; the escrow of a
//! managed member: suite 3).
//!
//! The context of a sealed share names the escrow key, the generation of the shares and the share
//! index, so a sealed share cannot be moved to another key, another generation or another slot.

use core::fmt;

use azul_crypto::kem::{kem_keygen, KemPublic, KemSecret};
use azul_crypto::registry::{self, Suite};
use azul_crypto::seal::{self, open, seal_to};
use azul_crypto::shamir::{self, combine};
use azul_crypto::sig::{sig_keygen, SigningKeys, VerifyKeys};
use azul_crypto::{ct, CryptoError, KeyId, Policy, Rng, SuiteId};
use zeroize::{Zeroize, Zeroizing};

use crate::custody::{Custody, SEED_BYTES, SHARE_BYTES};
use crate::error::EscrowError;
use crate::key::{derive_escrow_key, EscrowKey, MasterSeed};

/// The context label of a sealed share.
pub const SHARE_CONTEXT: &[u8] = b"azlin-escrow/v1/share";

/// One share of the master seed. Wiped when dropped, never printed.
pub struct SeedShare {
    index: u8,
    y: Zeroizing<[u8; SEED_BYTES]>,
}

impl fmt::Debug for SeedShare {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SeedShare(index {}, ..)", self.index)
    }
}

impl PartialEq for SeedShare {
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index && ct::ct_eq(self.y.as_slice(), other.y.as_slice())
    }
}

impl Eq for SeedShare {}

impl SeedShare {
    /// The share index, 1 to 255.
    #[must_use]
    pub fn index(&self) -> u8 {
        self.index
    }

    /// A second owner of the same share (also wiped on drop).
    #[must_use]
    pub fn duplicate(&self) -> SeedShare {
        SeedShare { index: self.index, y: Zeroizing::new(*self.y) }
    }

    /// The wire form: the index byte and the 64 bytes of `y`. [`SHARE_BYTES`] bytes.
    #[must_use]
    pub fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        let mut out = Zeroizing::new(Vec::<u8>::with_capacity(SHARE_BYTES));
        out.push(self.index);
        out.extend_from_slice(self.y.as_slice());
        out
    }

    /// Reads the wire form.
    ///
    /// # Errors
    ///
    /// `Malformed("escrow-share-length")` for any length other than [`SHARE_BYTES`],
    /// `Malformed("escrow-share-index")` for index 0.
    pub fn from_bytes(bytes: &[u8]) -> Result<SeedShare, EscrowError> {
        if bytes.len() != SHARE_BYTES {
            return Err(EscrowError::Malformed("escrow-share-length"));
        }
        let (index, y) = bytes.split_first().ok_or(EscrowError::Malformed("escrow-share-length"))?;
        if *index == 0 {
            return Err(EscrowError::Malformed("escrow-share-index"));
        }
        let mut out = Zeroizing::new([0u8; SEED_BYTES]);
        out.copy_from_slice(y);
        Ok(SeedShare { index: *index, y: out })
    }

    /// Zeroes the `y` bytes in place. Gives whether every byte is zero afterwards (the key agent
    /// reports it).
    pub fn wipe(&mut self) -> bool {
        self.y.zeroize();
        self.y.iter().all(|byte| *byte == 0)
    }

    fn to_shamir(&self) -> shamir::Share {
        shamir::Share { x: self.index, y: Zeroizing::new(self.y.to_vec()) }
    }
}

/// Splits the master seed into the custody's `n` shares, any `k` of which give it back. The shares
/// are at index 1 to `n`. The polynomial is drawn from `rng`.
///
/// # Errors
///
/// `Crypto(Rng)` when the source fails (no share exists then).
pub fn split_seed(seed: &MasterSeed, custody: &Custody, rng: &mut dyn Rng) -> Result<Vec<SeedShare>, EscrowError> {
    let parts = shamir::split(seed.expose(), custody.k(), custody.n(), rng)?;
    parts
        .iter()
        .map(|part| {
            let mut y = Zeroizing::new([0u8; SEED_BYTES]);
            if part.y.len() != SEED_BYTES {
                return Err(EscrowError::Malformed("escrow-share-length"));
            }
            y.copy_from_slice(&part.y);
            Ok(SeedShare { index: part.x, y })
        })
        .collect()
}

/// Joins shares into a seed. Fewer shares than the threshold give another seed, not an error: check
/// the result with [`join_and_check`].
///
/// # Errors
///
/// `Crypto(Malformed)` for no share or the same index twice, `TooLarge` for more than 255 shares.
pub fn join_seed(shares: &[SeedShare]) -> Result<MasterSeed, EscrowError> {
    let parts: Vec<shamir::Share> = shares.iter().map(SeedShare::to_shamir).collect();
    let joined = combine(&parts)?;
    MasterSeed::from_bytes(&joined)
}

/// Joins shares and checks the result against the escrow key: the seed must give the key pair
/// whose public half is `escrow`. Gives the seed and the KEM secret.
///
/// # Errors
///
/// The errors of [`join_seed`], and `SeedMismatch` when the shares do not rebuild the escrow key
/// (too few, a damaged one among them, shares of another key).
pub fn join_and_check(shares: &[SeedShare], escrow: &EscrowKey) -> Result<(MasterSeed, KemSecret), EscrowError> {
    let seed = join_seed(shares)?;
    let (rebuilt, secret) = derive_escrow_key(&seed)?;
    if !ct::ct_eq(&rebuilt.id().0, &escrow.id().0) {
        return Err(EscrowError::SeedMismatch);
    }
    Ok((seed, secret))
}

/// The public keys of an officer: the KEM keys shares are sealed to (one per suite the officer
/// holds) and the keys the officer's releases are verified with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfficerBundle {
    pub kem: Vec<KemPublic>,
    pub verify: VerifyKeys,
}

impl OfficerBundle {
    /// The id of the officer: the id of the signing bundle. The audit record names officers by it.
    #[must_use]
    pub fn id(&self) -> KeyId {
        self.verify.bundle_id()
    }

    /// The KEM key of the strongest suite the bundle has. The strength is the registry's, and of two
    /// suites of one strength the lower id wins. It must be at least as strong as `min`.
    ///
    /// # Errors
    ///
    /// `Crypto(UnknownSuite)` for a key of a suite this build does not know (never skipped),
    /// `SuiteTooWeak` when the strongest key is below `min`, `Malformed("escrow-officer-no-kem")`
    /// when the bundle has no key that can seal.
    pub fn strongest_kem(&self, min: SuiteId) -> Result<&KemPublic, EscrowError> {
        let floor = registry::suite(min)?.strength;
        let mut best: Option<(&KemPublic, &'static Suite)> = None;
        for key in &self.kem {
            let suite = registry::suite(key.suite)?;
            if !suite.can_seal() {
                continue;
            }
            let better = match best {
                None => true,
                Some((_, held)) => suite.strength > held.strength || (suite.strength == held.strength && suite.id.0 < held.id.0),
            };
            if better {
                best = Some((key, suite));
            }
        }
        match best {
            None => Err(EscrowError::Malformed("escrow-officer-no-kem")),
            Some((key, suite)) if suite.strength >= floor => Ok(key),
            Some((_, suite)) => Err(EscrowError::SuiteTooWeak { suite: suite.id.0, needed: min.0 }),
        }
    }
}

/// The secret keys of an officer. They stay on the officer's own device.
pub struct OfficerSecrets {
    pub kem: Vec<KemSecret>,
    pub sign: SigningKeys,
}

impl fmt::Debug for OfficerSecrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("OfficerSecrets(..)")
    }
}

impl OfficerSecrets {
    /// Makes an officer's keys: one KEM key pair for each suite of `kem_suites` and one signing key
    /// set under `sig_suite`. Returns the public bundle and the secrets.
    ///
    /// # Errors
    ///
    /// The errors of the key generation (`UnknownSuite`, `Unsupported`, `Rng`).
    pub fn generate(kem_suites: &[SuiteId], sig_suite: SuiteId, rng: &mut dyn Rng) -> Result<(OfficerBundle, OfficerSecrets), EscrowError> {
        let mut publics = Vec::with_capacity(kem_suites.len());
        let mut secrets = Vec::with_capacity(kem_suites.len());
        for suite in kem_suites {
            let (public, secret) = kem_keygen(*suite, rng)?;
            publics.push(public);
            secrets.push(secret);
        }
        let (verify, sign) = sig_keygen(sig_suite, rng)?;
        Ok((OfficerBundle { kem: publics, verify }, OfficerSecrets { kem: secrets, sign }))
    }
}

/// One share, sealed to one officer. The record is public data: it can stay in the registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedShare {
    /// The escrow key the share belongs to.
    pub escrow_key_id: KeyId,
    /// The generation of the shares. A reshare makes the next one.
    pub generation: u32,
    /// The share index (the slot of the officer).
    pub index: u8,
    /// The AZX envelope. Its header names the suite and the officer's key.
    pub envelope: Vec<u8>,
}

/// The context of a sealed share: label, escrow key id, generation (4 bytes, big endian), index.
#[must_use]
pub fn share_context(escrow: &KeyId, generation: u32, index: u8) -> Vec<u8> {
    let mut ctx = Vec::with_capacity(SHARE_CONTEXT.len() + 1 + escrow.0.len() + 4 + 1);
    ctx.extend_from_slice(SHARE_CONTEXT);
    ctx.push(0);
    ctx.extend_from_slice(&escrow.0);
    ctx.extend_from_slice(&generation.to_be_bytes());
    ctx.push(index);
    ctx
}

/// Seals a share to an officer at the strongest suite the officer's bundle has. The custody sets
/// the floor: a bundle below it is refused.
///
/// # Errors
///
/// `SuiteTooWeak`, `Crypto(UnknownSuite)`, `Malformed("escrow-officer-no-kem")`, and the errors of
/// `seal_to`.
pub fn seal_share(
    policy: &Policy,
    share: &SeedShare,
    escrow: &KeyId,
    generation: u32,
    officer: &OfficerBundle,
    custody: &Custody,
    rng: &mut dyn Rng,
) -> Result<SealedShare, EscrowError> {
    let key = officer.strongest_kem(custody.share_suite())?;
    let ctx = share_context(escrow, generation, share.index());
    let envelope = seal_to(policy, key, &ctx, &share.to_bytes(), rng)?;
    Ok(SealedShare { escrow_key_id: *escrow, generation, index: share.index(), envelope })
}

/// Opens a sealed share with the officer's KEM secrets: the one of the suite the envelope names.
///
/// # Errors
///
/// `Crypto(WrongKey)` when the officer holds no key of that suite or the key is not the one the
/// share was sealed to, `Crypto(AuthFailed)` for a damaged envelope or a context that does not
/// match, `Malformed` for a plaintext that is no share or names another index than the record.
pub fn open_share(policy: &Policy, sealed: &SealedShare, secrets: &[KemSecret]) -> Result<SeedShare, EscrowError> {
    let header = seal::peek(&sealed.envelope)?;
    let secret = secrets.iter().find(|secret| secret.suite() == header.suite).ok_or(CryptoError::WrongKey)?;
    let ctx = share_context(&sealed.escrow_key_id, sealed.generation, sealed.index);
    let plain = open(policy, secret, &ctx, &sealed.envelope)?;
    let share = SeedShare::from_bytes(&plain)?;
    if share.index() != sealed.index {
        return Err(EscrowError::Malformed("escrow-share-index"));
    }
    Ok(share)
}

#[cfg(test)]
#[path = "shares_test.rs"]
mod shares_test;
