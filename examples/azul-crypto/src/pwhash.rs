//! Password hashing: Argon2id v1.3 (alg 64), the strongest cost the weakest enrolled device can
//! afford. The cost is stored in the key slot, never hard-coded at a call site, so it can rise.
//!
//! The ledger of today's costs (audit 2.5): 256 MiB / 3 / 1 (drive recovery), 256 MiB / 3 / 4
//! (azlin-keys), 64 MiB / 3 / 1 (vault, release key). One registry: [`KdfCost`] in the slot,
//! [`password_cost_for`] to choose, [`password_hash`] to derive. A floor applies to NEW slots
//! ([`Limits::min_new_kdf_memory_kib`]); an old slot below it still opens and is flagged by
//! [`KdfCost::below_floor`].

use argon2::{Algorithm, Argon2, Params, ParamsBuilder, Version};
use zeroize::Zeroizing;

use crate::error::CryptoError;
use crate::limits::Limits;
use crate::policy::Policy;
use crate::secret::Secret;

/// The Argon2id cost of one password slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct KdfCost {
    /// Memory in KiB.
    pub memory_kib: u32,
    /// Passes over the memory.
    pub passes: u32,
    /// Lanes (parallelism).
    pub lanes: u32,
}

/// The cost for a phone-class enrolled device: 512 MiB, 3 passes, 4 lanes. The bench example
/// (`cargo run --release -p azul-crypto --example bench`) measured 1.0 s on a CI runner, 1.4 s on
/// an Apple M1 and 1.7 s on an Intel Mac. The Pixel 8 is measured with `scripts/bench_device.sh`.
pub const COST_PHONE: KdfCost = KdfCost { memory_kib: 512 * 1024, passes: 3, lanes: 4 };
/// The cost when every enrolled device is a desktop: 1 GiB, 3 passes, 4 lanes.
pub const COST_DESKTOP: KdfCost = KdfCost { memory_kib: 1024 * 1024, passes: 3, lanes: 4 };

impl KdfCost {
    /// Whether this cost is below the floor for a new slot (a slot to flag for rotation).
    #[must_use]
    pub fn below_floor(&self, limits: &Limits) -> bool {
        self.memory_kib < limits.min_new_kdf_memory_kib
    }
}

/// What the weakest enrolled device can allocate for one hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceMemory {
    /// The largest memory, in KiB, the device is willing to spend on one password hash.
    pub max_kib: u64,
}

/// The cost for a NEW password slot: the strongest the weakest enrolled device can afford, at most
/// 1 GiB, at least the floor. A device that cannot afford the floor cannot enrol a password slot
/// (it can still hold a device slot): the error says by how much.
///
/// # Errors
///
/// `CostOutOfRange` when `device.max_kib` is below the floor.
pub fn password_cost_for(policy: &Policy, device: DeviceMemory) -> Result<KdfCost, CryptoError> {
    let floor = u64::from(policy.limits.min_new_kdf_memory_kib);
    let ceiling = u64::from(policy.limits.max_kdf_memory_kib).min(u64::from(COST_DESKTOP.memory_kib));
    if device.max_kib < floor {
        return Err(CryptoError::CostOutOfRange { what: "kdf-memory-kib", value: device.max_kib, min: floor, max: ceiling });
    }
    let memory = device.max_kib.min(ceiling);
    // A multiple of 8 * lanes KiB, as Argon2 rounds memory down to that.
    let step = 8 * u64::from(COST_PHONE.lanes);
    let memory_kib = u32::try_from(memory - memory % step).unwrap_or(COST_DESKTOP.memory_kib);
    Ok(KdfCost { memory_kib, passes: COST_PHONE.passes, lanes: COST_PHONE.lanes })
}

fn check_cost(policy: &Policy, cost: &KdfCost) -> Result<(), CryptoError> {
    let l = &policy.limits;
    let check = |what: &'static str, value: u32, min: u32, max: u32| {
        if value < min || value > max {
            Err(CryptoError::CostOutOfRange { what, value: u64::from(value), min: u64::from(min), max: u64::from(max) })
        } else {
            Ok(())
        }
    };
    check("kdf-lanes", cost.lanes, 1, l.max_kdf_lanes)?;
    check("kdf-passes", cost.passes, 1, l.max_kdf_passes)?;
    check("kdf-memory-kib", cost.memory_kib, 8 * cost.lanes.max(1), l.max_kdf_memory_kib)
}

/// Derives a 32-byte key from a password and a stored salt under the slot's cost. The cost is
/// checked against the policy's caps (a damaged or hostile slot cannot ask for 100 GiB), not
/// against the new-slot floor: old slots still open.
///
/// # Errors
///
/// `CostOutOfRange` for a cost outside the caps, `Malformed("kdf-salt")` for a salt under 8 bytes
/// or over 1 KiB, `TooLarge` for a password over 4 KiB.
pub fn password_hash(policy: &Policy, password: &[u8], salt: &[u8], cost: &KdfCost) -> Result<Secret<32>, CryptoError> {
    check_cost(policy, cost)?;
    crate::limits::cap("password", password.len(), 4096)?;
    let out = argon2id(password, salt, &[], &[], cost)?;
    Ok(Secret::new(*out))
}

/// Argon2id with the optional secret and associated data (RFC 9106). Only tests and the password
/// hash use it.
pub(crate) fn argon2id(password: &[u8], salt: &[u8], secret: &[u8], data: &[u8], cost: &KdfCost) -> Result<Zeroizing<[u8; 32]>, CryptoError> {
    if salt.len() < 8 || salt.len() > 1024 {
        return Err(CryptoError::Malformed("kdf-salt"));
    }
    let mut builder = ParamsBuilder::new();
    builder.m_cost(cost.memory_kib).t_cost(cost.passes).p_cost(cost.lanes).output_len(32);
    if !data.is_empty() {
        let data = argon2::AssociatedData::new(data).map_err(|_| CryptoError::Malformed("kdf-data"))?;
        builder.data(data);
    }
    let params: Params = builder.build().map_err(|_| CryptoError::Malformed("kdf-cost"))?;
    let argon = if secret.is_empty() {
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
    } else {
        Argon2::new_with_secret(secret, Algorithm::Argon2id, Version::V0x13, params).map_err(|_| CryptoError::Malformed("kdf-secret"))?
    };
    let mut out = Zeroizing::new([0u8; 32]);
    argon.hash_password_into(password, salt, &mut *out).map_err(|_| CryptoError::Malformed("kdf-input"))?;
    Ok(out)
}

#[cfg(test)]
#[path = "pwhash_test.rs"]
mod pwhash_test;
