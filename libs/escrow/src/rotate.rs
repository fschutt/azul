//! Reshare and rotation of the escrow key.
//!
//! Both run inside the key agent, where the seed exists for the length of a task. They are plain
//! functions, so a test can run them without an agent.
//!
//! * [`reshare`] keeps the seed and the key pair. It splits the seed again with a fresh polynomial
//!   and seals the new shares to the officers of a [`Handover`], under the NEXT generation. Every wrap
//!   stays valid, because the key did not change. The old shares are retired: the agent accepts the
//!   current generation only, and an officer's client releases only the generation a request names.
//!   The honest limit: `k` copies of OLD shares still give the seed. If `k` old shares may have
//!   leaked, rotate.
//! * [`rotate`] makes a new seed and a new key pair. It opens every wrap with the old key, seals the
//!   member key again to the new public key, splits the new seed and seals the new shares. The old
//!   key is retired for good once every wrap is replaced.
//!
//! Both are all or nothing: one wrap that does not open stops the rotation and gives nothing. The new
//! seed, the new KEM secret, the fresh shares and every opened member key are wiped before the
//! function returns, and the [`WipeReport`] says so.

use azul_crypto::kem::KemSecret;
use azul_crypto::limits::cap;
use azul_crypto::{KeyId, Policy, Rng};

use crate::agent::RosterEntry;
use crate::custody::Custody;
use crate::error::EscrowError;
use crate::key::{derive_escrow_key, EscrowKey, MasterSeed};
use crate::request::put;
use crate::shares::{seal_share, split_seed, OfficerBundle, SealedShare};
use crate::wipe::WipeReport;
use crate::wrap::{open_wrap, wrap_member_key, wrap_open_error};

/// The generation of the shares of a new key.
pub const INITIAL_GENERATION: u32 = 1;

/// The most wraps one rotation re-seals. A customer's wraps are in the hundreds; 10,000 leaves room
/// and keeps the agent's memory bounded (each wrap is about 24 KB).
pub const MAX_ROTATION_WRAPS: usize = 10_000;

/// The custody the new shares go to: `k` of `n` and the `n` officers' public bundles. Every bundle is
/// checked when the handover is made, so a task never fails half way for a bundle that cannot take a
/// share.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handover {
    custody: Custody,
    officers: Vec<OfficerBundle>,
}

impl Handover {
    /// A handover of the shares to `officers`, in the order of the share indices (1 to `n`).
    ///
    /// # Errors
    ///
    /// `Custody` when the number of officers is not `n`, `SuiteTooWeak` for a bundle that cannot seal
    /// at the custody's share suite, `Malformed("escrow-officer-sig-suite")` for signing keys of
    /// another suite than the custody's, `Malformed("escrow-officers-repeated")` for one officer
    /// twice.
    pub fn new(custody: Custody, officers: Vec<OfficerBundle>) -> Result<Handover, EscrowError> {
        let n = usize::from(custody.n());
        if officers.len() != n {
            return Err(EscrowError::Custody { field: "officers", value: officers.len(), min: n, max: n });
        }
        for (i, officer) in officers.iter().enumerate() {
            officer.strongest_kem(custody.share_suite())?;
            if officer.verify.suite != custody.sig_suite() {
                return Err(EscrowError::Malformed("escrow-officer-sig-suite"));
            }
            if officers.iter().take(i).any(|other| other.id() == officer.id()) {
                return Err(EscrowError::Malformed("escrow-officers-repeated"));
            }
        }
        Ok(Handover { custody, officers })
    }

    /// The custody of the new shares.
    #[must_use]
    pub fn custody(&self) -> &Custody {
        &self.custody
    }

    /// The officers, in the order of the share indices.
    #[must_use]
    pub fn officers(&self) -> &[OfficerBundle] {
        &self.officers
    }

    /// The roster an agent of the new generation is started with: officer `i` holds share `i + 1`.
    #[must_use]
    pub fn roster(&self) -> Vec<RosterEntry> {
        self.officers
            .iter()
            .enumerate()
            // n is at most 255, so the index fits a byte. The handover is checked in `new`.
            .map(|(i, officer)| RosterEntry { index: u8::try_from(i + 1).unwrap_or(u8::MAX), keys: officer.verify.clone() })
            .collect()
    }

    /// Appends what the request id binds: the custody and, for each officer, the signing bundle and
    /// every KEM key.
    pub(crate) fn absorb(&self, out: &mut Vec<u8>) {
        out.push(self.custody.k());
        out.push(self.custody.n());
        out.extend_from_slice(&self.custody.share_suite().0.to_be_bytes());
        out.extend_from_slice(&self.custody.sig_suite().0.to_be_bytes());
        for officer in &self.officers {
            put(out, &officer.id().0);
            put(out, &u32::try_from(officer.kem.len()).unwrap_or(u32::MAX).to_be_bytes());
            for key in &officer.kem {
                put(out, &key.suite.0.to_be_bytes());
                put(out, &key.key_id().0);
            }
        }
    }
}

/// One member's wrap: the member and the wrap to the escrow public key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberWrap {
    /// The member the wrap belongs to.
    pub member_id: Vec<u8>,
    /// The wrap (an AZX envelope of suite 4).
    pub wrap: Vec<u8>,
}

/// The result of a reshare.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reshared {
    /// The new generation of the shares: the old one plus 1.
    pub generation: u32,
    /// The new shares, sealed to the officers of the handover, in the order of the indices.
    pub sealed: Vec<SealedShare>,
}

/// The result of a rotation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rotated {
    /// The new escrow public key.
    pub escrow: EscrowKey,
    /// The generation of the new shares: [`INITIAL_GENERATION`].
    pub generation: u32,
    /// The new shares, sealed to the officers of the handover, in the order of the indices.
    pub sealed: Vec<SealedShare>,
    /// Every wrap again, sealed to the new public key, in the order of the old wraps.
    pub wraps: Vec<MemberWrap>,
}

/// The key that is being retired: its public record and the KEM secret that opens its wraps.
#[derive(Debug, Clone, Copy)]
pub struct RetiringKey<'a> {
    /// The public key the wraps were made for.
    pub escrow: &'a EscrowKey,
    /// The KEM secret rebuilt from the shares.
    pub secret: &'a KemSecret,
}

/// Whether `seed` is the seed of `escrow`. The KEM secret made for the check is wiped.
fn check_seed(seed: &MasterSeed, escrow: &EscrowKey, wiped: &mut WipeReport) -> Result<(), EscrowError> {
    let (rebuilt, mut secret) = derive_escrow_key(seed)?;
    wiped.wipe_secret("escrow-secret", &mut secret);
    if rebuilt.id() == escrow.id() {
        Ok(())
    } else {
        Err(EscrowError::SeedMismatch)
    }
}

/// Splits `seed` and seals each share to its officer. The fresh shares are wiped whatever happens.
fn split_and_seal(
    policy: &Policy,
    seed: &MasterSeed,
    escrow: &KeyId,
    generation: u32,
    handover: &Handover,
    rng: &mut dyn Rng,
    wiped: &mut WipeReport,
) -> Result<Vec<SealedShare>, EscrowError> {
    let mut shares = split_seed(seed, &handover.custody, rng)?;
    let sealed = shares
        .iter()
        .zip(&handover.officers)
        .map(|(share, officer)| seal_share(policy, share, escrow, generation, officer, &handover.custody, rng))
        .collect();
    for share in &mut shares {
        wiped.wipe_share(share);
    }
    sealed
}

/// Splits the same seed again with a fresh polynomial and seals the new shares to the officers of
/// `handover`, under generation `generation + 1`. The key pair does not change, so every wrap stays
/// valid.
///
/// # Errors
///
/// `SeedMismatch` when `seed` is not the seed of `escrow`, `Malformed("escrow-generation")` when the
/// generation counter is at its end, and the errors of the split and the share seals.
pub fn reshare(
    policy: &Policy,
    seed: &MasterSeed,
    escrow: &EscrowKey,
    generation: u32,
    handover: &Handover,
    rng: &mut dyn Rng,
    wiped: &mut WipeReport,
) -> Result<Reshared, EscrowError> {
    let next = generation.checked_add(1).ok_or(EscrowError::Malformed("escrow-generation"))?;
    check_seed(seed, escrow, wiped)?;
    let sealed = split_and_seal(policy, seed, &escrow.id(), next, handover, rng, wiped)?;
    Ok(Reshared { generation: next, sealed })
}

fn rotate_with(
    policy: &Policy,
    old: &RetiringKey<'_>,
    seed: &MasterSeed,
    wraps: &[MemberWrap],
    handover: &Handover,
    rng: &mut dyn Rng,
    wiped: &mut WipeReport,
) -> Result<Rotated, EscrowError> {
    let (escrow, mut secret) = derive_escrow_key(seed)?;
    wiped.wipe_secret("escrow-secret", &mut secret);
    if escrow.id() == old.escrow.id() {
        // Only a random source that repeats itself gets here.
        return Err(EscrowError::Malformed("escrow-rotation-same-key"));
    }
    let old_id = old.escrow.id();
    let mut moved = Vec::with_capacity(wraps.len());
    for item in wraps {
        let mut plain = open_wrap(policy, old.secret, &old_id, &item.member_id, &item.wrap).map_err(wrap_open_error)?;
        let sealed = wrap_member_key(policy, &item.member_id, &plain, &escrow, rng);
        wiped.wipe_bytes("member-key", plain.as_mut_slice());
        moved.push(MemberWrap { member_id: item.member_id.clone(), wrap: sealed? });
    }
    let sealed = split_and_seal(policy, seed, &escrow.id(), INITIAL_GENERATION, handover, rng, wiped)?;
    Ok(Rotated { escrow, generation: INITIAL_GENERATION, sealed, wraps: moved })
}

/// Makes a new seed and a new key pair, opens every wrap with the old key, seals each member key to
/// the new public key, splits the new seed and seals the new shares to the officers of `handover`
/// (generation [`INITIAL_GENERATION`]). All or nothing.
///
/// # Errors
///
/// `TooLarge` over [`MAX_ROTATION_WRAPS`], `WrapDoesNotOpen` for a wrap the old key does not open,
/// `WrongEscrowKey` for a wrap of another key, `Malformed("escrow-rotation-same-key")` when the new
/// key equals the old one, and the errors of the random source, the wraps and the share seals.
pub fn rotate(
    policy: &Policy,
    old: &RetiringKey<'_>,
    wraps: &[MemberWrap],
    handover: &Handover,
    rng: &mut dyn Rng,
    wiped: &mut WipeReport,
) -> Result<Rotated, EscrowError> {
    cap("escrow-rotation-wraps", wraps.len(), MAX_ROTATION_WRAPS)?;
    let mut seed = MasterSeed::generate(rng)?;
    let result = rotate_with(policy, old, &seed, wraps, handover, rng, wiped);
    wiped.wipe_seed("new-seed", &mut seed);
    result
}

#[cfg(test)]
#[path = "rotate_test.rs"]
mod rotate_test;
