//! Password hashing: Argon2id v1.3 (alg 64), the strongest cost the weakest enrolled device can
//! afford. The cost is stored in the key slot, never hard-coded at a call site, so it can rise.
//!
//! The costs of the slots made before 2026-12-10 (audit 2.5): 256 MiB / 3 / 1 (drive recovery),
//! 256 MiB / 3 / 4 (azlin-keys), 64 MiB / 3 / 1 (vault, release key). They still open and are
//! flagged for rotation. A new slot has at least [`COST_PHONE`].
//!
//! The cost registry is this module:
//!
//! * [`KdfCost`] is the cost. A slot stores it, so the cost can rise.
//! * [`COST_PHONE`] and [`COST_DESKTOP`] are the two costs of today for a new slot.
//! * [`password_cost_for`] chooses the cost for a new slot from the memory of the weakest device.
//! * [`check_cost`] checks a cost against the caps of the policy, before any memory is taken.
//! * [`password_hash`] derives the key. [`password_hash_in`] does the same in a [`KdfMemory`] that
//!   the caller took and wipes.
//!
//! A floor applies to NEW slots ([`Limits::min_new_kdf_memory_kib`], the memory of [`COST_PHONE`]).
//! An old slot below it still opens and is flagged by [`KdfCost::below_floor`].
//!
//! The first user of the registry for a 256-bit recovery code is `azlin-keys`, module
//! `strong::recovery`. A slot of the drive key (CRYPTO-14) uses the same functions.

use argon2::{Algorithm, Argon2, Block, Params, ParamsBuilder, Version};
use zeroize::{Zeroize, Zeroizing};

use crate::error::CryptoError;
use crate::ids::SuiteId;
use crate::limits::Limits;
use crate::policy::Policy;
use crate::rng::Rng;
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
/// (`cargo run --release -p azlin-crypto --example bench`) measured 1.0 s on a CI runner, 1.4 s on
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

/// Checks `cost` against the caps of the policy: lanes, passes and memory. A caller that takes
/// [`KdfMemory`] itself runs this first, so that no memory is taken for a cost over the caps.
///
/// # Errors
///
/// `CostOutOfRange` for the first value that is out of range.
pub fn check_cost(policy: &Policy, cost: &KdfCost) -> Result<(), CryptoError> {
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

/// The working memory of one Argon2id run: `memory_kib` KiB of blocks, taken fallibly. A device
/// that cannot give it gets an error and not an abort. The caller wipes it with `zeroize` when the
/// derivation is done (the memory has seen the password). One value serves several runs of a
/// cost that is not larger.
pub struct KdfMemory {
    blocks: Vec<Block>,
}

impl KdfMemory {
    /// Takes the memory `cost` asks for.
    ///
    /// # Errors
    ///
    /// `CostOutOfRange` (`kdf-memory-unavailable`, max 0) when the memory cannot be taken,
    /// `Malformed("kdf-cost")` for a cost Argon2 refuses.
    pub fn try_new(cost: &KdfCost) -> Result<KdfMemory, CryptoError> {
        let mut memory = KdfMemory { blocks: Vec::new() };
        memory.ensure(cost, &argon_params(cost, &[])?)?;
        Ok(memory)
    }

    /// Makes sure there are as many blocks as `params` need.
    fn ensure(&mut self, cost: &KdfCost, params: &Params) -> Result<(), CryptoError> {
        let wanted = params.block_count();
        if self.blocks.len() >= wanted {
            return Ok(());
        }
        let unavailable = || CryptoError::CostOutOfRange { what: "kdf-memory-unavailable", value: u64::from(cost.memory_kib), min: 0, max: 0 };
        self.blocks.try_reserve_exact(wanted - self.blocks.len()).map_err(|_| unavailable())?;
        self.blocks.resize(wanted, Block::default());
        Ok(())
    }
}

impl Zeroize for KdfMemory {
    fn zeroize(&mut self) {
        self.blocks.zeroize();
    }
}

impl Drop for KdfMemory {
    fn drop(&mut self) {
        self.blocks.zeroize();
    }
}

/// Derives a 32-byte key from a password and a stored salt under the slot's cost. The cost is
/// checked against the policy's caps (a damaged or hostile slot cannot ask for 100 GiB), not
/// against the new-slot floor: old slots still open.
///
/// # Errors
///
/// `CostOutOfRange` for a cost outside the caps or memory that this device cannot give,
/// `Malformed("kdf-salt")` for a salt under 8 bytes or over 1 KiB, `TooLarge` for a password over
/// 4 KiB.
pub fn password_hash(policy: &Policy, password: &[u8], salt: &[u8], cost: &KdfCost) -> Result<Secret<32>, CryptoError> {
    check_cost(policy, cost)?;
    crate::limits::cap("password", password.len(), 4096)?;
    let out = argon2id(password, salt, &[], &[], cost)?;
    Ok(Secret::new(*out))
}

/// As [`password_hash`], with the working memory in the caller's hands. The caller takes it with
/// [`KdfMemory::try_new`] (fallibly, once the cost is known to be within its limits) and wipes it
/// with `zeroize` afterwards. The checks run before any memory is touched, in the order of
/// [`password_hash`].
///
/// # Errors
///
/// As [`password_hash`].
pub fn password_hash_in(policy: &Policy, password: &[u8], salt: &[u8], cost: &KdfCost, memory: &mut KdfMemory) -> Result<Secret<32>, CryptoError> {
    check_cost(policy, cost)?;
    crate::limits::cap("password", password.len(), 4096)?;
    let out = argon2id_in(password, salt, &[], &[], cost, memory)?;
    Ok(Secret::new(*out))
}

fn argon_params(cost: &KdfCost, data: &[u8]) -> Result<Params, CryptoError> {
    let mut builder = ParamsBuilder::new();
    builder.m_cost(cost.memory_kib).t_cost(cost.passes).p_cost(cost.lanes).output_len(32);
    if !data.is_empty() {
        let data = argon2::AssociatedData::new(data).map_err(|_| CryptoError::Malformed("kdf-data"))?;
        builder.data(data);
    }
    builder.build().map_err(|_| CryptoError::Malformed("kdf-cost"))
}

/// Argon2id with the optional secret and associated data (RFC 9106). Only tests and the password
/// hash use it. It takes its own memory and wipes it.
pub(crate) fn argon2id(password: &[u8], salt: &[u8], secret: &[u8], data: &[u8], cost: &KdfCost) -> Result<Zeroizing<[u8; 32]>, CryptoError> {
    check_salt(salt)?;
    let mut memory = KdfMemory::try_new(cost)?;
    let outcome = argon2id_in(password, salt, secret, data, cost, &mut memory);
    memory.zeroize();
    outcome
}

fn check_salt(salt: &[u8]) -> Result<(), CryptoError> {
    if salt.len() < 8 || salt.len() > 1024 {
        return Err(CryptoError::Malformed("kdf-salt"));
    }
    Ok(())
}

fn argon2id_in(password: &[u8], salt: &[u8], secret: &[u8], data: &[u8], cost: &KdfCost, memory: &mut KdfMemory) -> Result<Zeroizing<[u8; 32]>, CryptoError> {
    check_salt(salt)?;
    let params = argon_params(cost, data)?;
    memory.ensure(cost, &params)?;
    let argon = if secret.is_empty() {
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
    } else {
        Argon2::new_with_secret(secret, Algorithm::Argon2id, Version::V0x13, params).map_err(|_| CryptoError::Malformed("kdf-secret"))?
    };
    let mut out = Zeroizing::new([0u8; 32]);
    argon.hash_password_into_with_memory(password, salt, &mut *out, &mut memory.blocks).map_err(|_| CryptoError::Malformed("kdf-input"))?;
    Ok(out)
}

// ==== The password record ====

/// The version prefix of the text of a [`PasswordRecord`]. The label of the tag below is part of
/// this version: a change of the label is a new prefix (`azp2`).
const RECORD_PREFIX: &str = "azp1";

/// The context of the tag (domain separation): the tag is not the bare hash of the derived key.
const RECORD_CONTEXT: &str = "azul-crypto password record v1";

/// The longest password a record takes, in bytes. A longer one is refused with a typed error before
/// it reaches Argon2 (the cap of [`password_hash`] itself is 4 KiB).
pub const RECORD_MAX_PASSWORD: usize = 1024;

/// The longest text [`PasswordRecord::parse`] reads, in bytes (a record is about 120).
pub const RECORD_MAX_TEXT: usize = 256;

/// What an app stores to check a password later: the suite, the cost, the salt and a tag. The tag
/// is a keyed-context hash of the Argon2id key (`blake3_derive_key`, context
/// `azlin-crypto password record v1`), so the stored value is not the derived key and the tag of a
/// password is not a key of anything else.
///
/// The text is `azp1.<suite>.<memory_kib>.<passes>.<lanes>.<salt hex>.<tag hex>`, all numbers in
/// plain decimal and all hex in lower case. The suite is the id of `crate::registry` the record was
/// made under (today 3, `SUITE_STRONG_1024`): a later suite adds its id to the registry and to the
/// match in [`password_record_new`]; a record of the old suite keeps its id in its text and still
/// opens. The cost is in the text too, so it can rise for a new record while an old record
/// still opens.
///
/// A caller that finds `record.cost().below_floor(&policy.limits)` after a successful
/// [`password_record_verify`] makes a new record of the password it holds and stores that one
/// (rehash on login). This module does not do it: it holds no storage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasswordRecord {
    suite: SuiteId,
    cost: KdfCost,
    salt: [u8; 16],
    tag: [u8; 32],
}

impl PasswordRecord {
    /// The suite the record was made under.
    #[must_use]
    pub fn suite(&self) -> SuiteId {
        self.suite
    }

    /// The Argon2id cost the record holds.
    #[must_use]
    pub fn cost(&self) -> KdfCost {
        self.cost
    }

    /// The text to store.
    #[must_use]
    pub fn to_text(&self) -> String {
        format!(
            "{RECORD_PREFIX}.{}.{}.{}.{}.{}.{}",
            self.suite.0,
            self.cost.memory_kib,
            self.cost.passes,
            self.cost.lanes,
            crate::vectors::encode_hex(&self.salt),
            crate::vectors::encode_hex(&self.tag)
        )
    }

    /// Reads the stored text.
    ///
    /// # Errors
    ///
    /// `Malformed("password-record")` for a text over [`RECORD_MAX_TEXT`] bytes (before it is
    /// split), another version prefix, a wrong number of fields (extra fields included), a space,
    /// a number that is not plain decimal, a hex field with an upper-case or other non-hex digit,
    /// a salt that is not 16 bytes or a tag that is not 32 bytes; `UnknownSuite` for a suite id
    /// the registry does not know.
    pub fn parse(text: &str) -> Result<PasswordRecord, CryptoError> {
        let bad = || CryptoError::Malformed("password-record");
        if text.len() > RECORD_MAX_TEXT {
            return Err(bad());
        }
        let parts: Vec<&str> = text.split('.').collect();
        let [prefix, suite, memory, passes, lanes, salt, tag] = parts.as_slice() else {
            return Err(bad());
        };
        if *prefix != RECORD_PREFIX {
            return Err(bad());
        }
        let number = |t: &str| -> Result<u32, CryptoError> {
            let plain = !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()) && (t == "0" || !t.starts_with('0'));
            if plain {
                t.parse::<u32>().map_err(|_| bad())
            } else {
                Err(bad())
            }
        };
        let hex = |t: &str| -> Result<Vec<u8>, CryptoError> {
            if t.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
                crate::vectors::decode_hex(t).ok_or_else(bad)
            } else {
                Err(bad())
            }
        };
        let suite = SuiteId(u16::try_from(number(suite)?).map_err(|_| bad())?);
        crate::registry::suite(suite)?;
        let cost = KdfCost { memory_kib: number(memory)?, passes: number(passes)?, lanes: number(lanes)? };
        let salt = <[u8; 16]>::try_from(hex(salt)?).map_err(|_| bad())?;
        let tag = <[u8; 32]>::try_from(hex(tag)?).map_err(|_| bad())?;
        Ok(PasswordRecord { suite, cost, salt, tag })
    }
}

/// The tag of `password` under `salt` and `cost`. The Argon2id key lives only in here: it is wiped
/// (`Secret` zeroizes on drop) before the function returns, and no text holds it.
fn record_tag(policy: &Policy, password: &[u8], salt: &[u8; 16], cost: &KdfCost) -> Result<[u8; 32], CryptoError> {
    crate::limits::cap("password", password.len(), RECORD_MAX_PASSWORD)?;
    let key = password_hash(policy, password, salt, cost)?;
    let tag = crate::kdf::blake3_derive_key(RECORD_CONTEXT, key.expose());
    drop(key);
    Ok(*tag)
}

/// Makes the record of `password` under `cost`: a fresh salt from `rng`, the Argon2id key, its tag.
/// A NEW record needs at least the floor of the policy ([`KdfCost::below_floor`]).
///
/// # Errors
///
/// `CostOutOfRange` for a cost over the caps or under the floor, `TooLarge` for a password over
/// [`RECORD_MAX_PASSWORD`] bytes, `Rng` when the random source fails.
pub fn password_record_new(policy: &Policy, password: &[u8], cost: &KdfCost, rng: &mut dyn Rng) -> Result<PasswordRecord, CryptoError> {
    crate::limits::cap("password", password.len(), RECORD_MAX_PASSWORD)?;
    check_cost(policy, cost)?;
    if cost.below_floor(&policy.limits) {
        return Err(CryptoError::CostOutOfRange {
            what: "kdf-memory-kib",
            value: u64::from(cost.memory_kib),
            min: u64::from(policy.limits.min_new_kdf_memory_kib),
            max: u64::from(policy.limits.max_kdf_memory_kib),
        });
    }
    let mut salt = [0u8; 16];
    rng.fill(&mut salt)?;
    let tag = record_tag(policy, password, &salt, cost)?;
    Ok(PasswordRecord { suite: crate::registry::SUITE_STRONG_1024, cost: *cost, salt, tag })
}

/// Whether `password` is the one `record` was made of. An old cost still opens: the caps apply,
/// not the floor. The tags are compared in constant time.
///
/// # Errors
///
/// `CostOutOfRange` for a record whose cost is over the caps, `TooLarge` for a password over
/// [`RECORD_MAX_PASSWORD`] bytes. A wrong password is `Ok(false)`.
pub fn password_record_verify(policy: &Policy, record: &PasswordRecord, password: &[u8]) -> Result<bool, CryptoError> {
    let tag = record_tag(policy, password, &record.salt, &record.cost)?;
    Ok(crate::ct::ct_eq(&tag, &record.tag))
}

#[cfg(test)]
#[path = "pwhash_test.rs"]
mod pwhash_test;

#[cfg(test)]
#[path = "pwhash_record_test.rs"]
mod pwhash_record_test;

#[cfg(test)]
#[path = "pwhash_memory_test.rs"]
mod pwhash_memory_test;
