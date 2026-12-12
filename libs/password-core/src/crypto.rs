//! The keys of a vault and the earlier vault file: `keys/vaults/<vault-uuid>.azkv`, a small JSON
//! envelope. This build reads it (to upgrade it, `migrate.rs`) and never writes it; the vault file
//! it writes is the container of `container.rs`. The key types, the KDF and the AEAD helpers here
//! are the container's as well.
//!
//! ```text
//! { "format": "azkeys-vault", "version": 1, "id": "<uuid>", "name": "Personal",
//!   "kdf":  { "algorithm": "argon2id", "version": 19, "memory_kib": 65536, "iterations": 3,
//!             "parallelism": 1, "salt": "<base64, 16 bytes>" },
//!   "key":  { "cipher": "xchacha20poly1305", "nonce": "<base64, 24 bytes>", "sealed": "..." },
//!   "check": "<base64, 16 bytes of SHA-256 over the vault key>",
//!   "data": { "cipher": "xchacha20poly1305", "nonce": "<base64, 24 bytes>", "sealed": "..." } }
//! ```
//!
//! Two keys. The VAULT KEY (256 random bits) seals the vault's JSON (`data`). The master
//! password, through Argon2id with the file's salt and cost, gives the PASSWORD KEY that seals
//! the vault key (`key`). The vault key is the DATA KEY of the container: an upgrade keeps it, so a
//! device unlock that holds it keeps working until it is replaced by a device key.
//!
//! What is authenticated besides the ciphertext (the AEAD's associated data): for `key` the
//! format, the vault id and every KDF parameter with the salt (a lowered cost or a swapped salt
//! does not open); for `data` the format, the id and the name (a renamed vault file does not
//! open). `check` tells a wrong vault key (the keyring's, of a vault re-created since) from
//! damaged data, and commits the data to their key. XChaCha20-Poly1305's 192-bit nonces are random
//! per seal: no counter to keep between two devices that share the file.
//!
//! Secrets in memory: [`SecretKey`] wipes itself when dropped and prints as `SecretKey(***)`;
//! passwords are taken as `&str` and the derived key bytes are wiped; opened plaintext comes back
//! as a [`Zeroizing`] buffer. Nothing here logs.

use std::fmt;

use azul_crypto::aead::{aead_open_with_nonce, aead_seal_with_nonce, AeadAlg};
use azul_crypto::error::CryptoError;
use azul_crypto::hash::{hash_parts, HashAlg};
use azul_crypto::policy::Policy;
use azul_crypto::pwhash::{password_cost_for, password_hash, DeviceMemory, KdfCost, COST_PHONE};
use azul_crypto::rng::{OsRng, Rng};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use crate::memory::FreeMemory;

/// The `format` of a vault file. It keeps the app's earlier name (AzKeys): every vault file
/// written says it, so it never changes.
pub const FORMAT: &str = "azkeys-vault";
/// The `version` this build writes and reads.
pub const VERSION: u32 = 1;
/// The vault file's suffix.
pub const SUFFIX: &str = ".azkv";
/// The bytes of a key.
pub const KEY_LEN: usize = 32;
/// The bytes of a salt.
pub const SALT_LEN: usize = 16;
/// The bytes of an XChaCha20-Poly1305 nonce.
pub const NONCE_LEN: usize = AeadAlg::XChaCha20Poly1305.nonce_len();
/// The KDF and the cipher, as the file names them.
pub const KDF_ALGORITHM: &str = "argon2id";
pub const CIPHER: &str = "xchacha20poly1305";
/// Argon2 version 1.3 (0x13).
pub const ARGON2_VERSION: u32 = 19;

/// The most memory a vault file may ask Argon2id for (1 GiB): a file asking for more is refused
/// rather than exhausting the machine.
pub const MAX_MEMORY_KIB: u32 = 1024 * 1024;
/// The most passes and lanes a file may ask for.
pub const MAX_ITERATIONS: u32 = 64;
pub const MAX_PARALLELISM: u32 = 16;

/// Why a vault does not open (or cannot be written). Never holds a secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VaultError {
    /// The password key does not open the vault key: a wrong master password (or a file whose
    /// KDF parameters were changed).
    WrongPassword,
    /// The key from the keyring does not open the data (the vault was re-created since).
    WrongKey,
    /// The file is not a vault file, or its data do not authenticate.
    Corrupt(String),
    /// A format, version, KDF or cipher this build does not know, or a cost out of bounds.
    Unsupported(String),
    /// The OS random source failed.
    Random,
    /// The device has less free memory than the key derivation of the vault asks for. Nothing was
    /// derived and nothing was changed: the person can close other apps and try again.
    NotEnoughMemory {
        /// What the derivation asks for, in KiB.
        need_kib: u32,
        /// What the device said it has free, in KiB.
        free_kib: u64,
    },
}

impl fmt::Display for VaultError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VaultError::WrongPassword => f.write_str("the master password is not right"),
            VaultError::WrongKey => {
                f.write_str("the key saved on this device no longer opens the vault")
            }
            VaultError::Corrupt(why) => write!(f, "the vault file is damaged ({why})"),
            VaultError::Unsupported(why) => write!(f, "the vault file cannot be read ({why})"),
            VaultError::Random => f.write_str("the system's random source failed"),
            VaultError::NotEnoughMemory { need_kib, free_kib } => write!(
                f,
                "the key derivation of the vault needs {} MiB of free memory and {} MiB are free; \
                 nothing was changed",
                need_kib.div_ceil(1024),
                free_kib / 1024
            ),
        }
    }
}

/// Fills `buf` from the OS random source.
pub fn random_bytes(buf: &mut [u8]) -> Result<(), VaultError> {
    OsRng.fill(buf).map_err(|_| VaultError::Random)
}

/// A 256-bit key, wiped when dropped, never printed.
pub struct SecretKey([u8; KEY_LEN]);

impl SecretKey {
    /// A new random key.
    pub fn random() -> Result<SecretKey, VaultError> {
        let mut key = SecretKey([0u8; KEY_LEN]);
        random_bytes(&mut key.0)?;
        Ok(key)
    }

    /// The key of exactly [`KEY_LEN`] bytes.
    #[must_use]
    pub fn from_bytes(bytes: &[u8]) -> Option<SecretKey> {
        if bytes.len() != KEY_LEN {
            return None;
        }
        let mut key = SecretKey([0u8; KEY_LEN]);
        key.0.copy_from_slice(bytes);
        Some(key)
    }

    #[must_use]
    pub fn as_bytes(&self) -> &[u8; KEY_LEN] {
        &self.0
    }

    /// The key as base64, for the OS keyring (a buffer wiped when dropped).
    #[must_use]
    pub fn to_base64(&self) -> Zeroizing<String> {
        Zeroizing::new(azul_pim::data_uri::encode_base64(&self.0))
    }

    /// The key of the keyring's base64.
    #[must_use]
    pub fn from_base64(text: &str) -> Option<SecretKey> {
        let bytes = Zeroizing::new(azul_pim::data_uri::decode_base64(text)?);
        SecretKey::from_bytes(&bytes)
    }
}

impl Clone for SecretKey {
    fn clone(&self) -> SecretKey {
        SecretKey(self.0)
    }
}

impl Drop for SecretKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretKey(***)")
    }
}

impl PartialEq for SecretKey {
    /// Constant time over the key's bytes.
    fn eq(&self, other: &SecretKey) -> bool {
        self.0
            .iter()
            .zip(other.0.iter())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0
    }
}

/// How the password key is derived: Argon2id with this cost and salt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KdfParams {
    pub algorithm: String,
    pub version: u32,
    pub memory_kib: u32,
    pub iterations: u32,
    pub parallelism: u32,
    /// Base64 of [`SALT_LEN`] random bytes.
    pub salt: String,
}

/// The cost [`KdfParams::for_device`] chose, and what the person asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceCost {
    pub params: KdfParams,
    /// The memory the person chose, in KiB. `params` has less when the device could not give it.
    pub wanted_kib: u32,
}

impl DeviceCost {
    /// Whether the device could not give the memory the person chose. The person is told then.
    #[must_use]
    pub fn lowered(&self) -> bool {
        self.params.memory_kib < self.wanted_kib
    }
}

impl KdfParams {
    /// The cost a new vault gets: the cost of the registry for a phone-class device, 512 MiB, 3
    /// passes, 4 lanes (`azul_crypto::pwhash::COST_PHONE`; about a second on a phone). The vault is
    /// opened with the master password on every device that has no device key yet, so the weakest
    /// device sets the cost. A file keeps the cost it was made with, in the slot, and opens with it.
    pub const DEFAULT_MEMORY_KIB: u32 = COST_PHONE.memory_kib;
    pub const DEFAULT_ITERATIONS: u32 = COST_PHONE.passes;
    pub const DEFAULT_PARALLELISM: u32 = COST_PHONE.lanes;

    /// The default cost with a fresh random salt.
    pub fn fresh() -> Result<KdfParams, VaultError> {
        KdfParams::with_cost(
            KdfParams::DEFAULT_MEMORY_KIB,
            KdfParams::DEFAULT_ITERATIONS,
            KdfParams::DEFAULT_PARALLELISM,
        )
    }

    /// `memory_kib`, `iterations` and `parallelism` with a fresh random salt (the tests use a
    /// tiny cost).
    pub fn with_cost(
        memory_kib: u32,
        iterations: u32,
        parallelism: u32,
    ) -> Result<KdfParams, VaultError> {
        let mut salt = [0u8; SALT_LEN];
        random_bytes(&mut salt)?;
        Ok(KdfParams {
            algorithm: KDF_ALGORITHM.to_string(),
            version: ARGON2_VERSION,
            memory_kib,
            iterations,
            parallelism,
            salt: azul_pim::data_uri::encode_base64(&salt),
        })
    }

    /// The least and the most memory, in MiB, that the person can choose for a new password slot.
    pub const MIN_CHOSEN_MIB: u32 = 64;
    pub const MAX_CHOSEN_MIB: u32 = 1024;

    /// The cost of a NEW password slot on this device. `chosen_mib` is what the person chose. The
    /// default is 512. It is held to 64 up to 1024.
    ///
    /// A choice at or over the floor of a new slot is lowered to what the device has free.
    /// `password_cost_for` of azlin-crypto does that, and `DeviceCost::lowered` says it. The floor is
    /// `min_new_kdf_memory_kib`, 512 MiB. A device with less than the floor free cannot make the
    /// slot. The error names the need.
    ///
    /// A choice under the floor is the person's own override. It is taken as it is when the device
    /// has the memory.
    pub fn for_device(chosen_mib: u32, free: FreeMemory) -> Result<DeviceCost, VaultError> {
        let wanted_kib = chosen_mib.clamp(Self::MIN_CHOSEN_MIB, Self::MAX_CHOSEN_MIB) * 1024;
        let policy = Policy::strongest();
        let floor_kib = policy.limits.min_new_kdf_memory_kib;
        let cost = if wanted_kib < floor_kib {
            free.require(wanted_kib)?;
            KdfCost {
                memory_kib: wanted_kib,
                passes: COST_PHONE.passes,
                lanes: COST_PHONE.lanes,
            }
        } else {
            let max_kib = free
                .free_kib()
                .map_or(u64::from(wanted_kib), |kib| kib.min(u64::from(wanted_kib)));
            password_cost_for(&policy, DeviceMemory { max_kib }).map_err(|_| {
                VaultError::NotEnoughMemory {
                    need_kib: floor_kib,
                    free_kib: max_kib,
                }
            })?
        };
        Ok(DeviceCost {
            params: KdfParams::with_cost(cost.memory_kib, cost.passes, cost.lanes)?,
            wanted_kib,
        })
    }

    /// The salt's bytes when the parameters are ones this build derives with: Argon2id 1.3, the
    /// cost in bounds (Argon2 needs 8 KiB of memory per lane), a salt of [`SALT_LEN`] bytes.
    fn checked_salt(&self) -> Result<Vec<u8>, VaultError> {
        if self.algorithm != KDF_ALGORITHM {
            return Err(VaultError::Unsupported(format!(
                "the key derivation \"{}\" is not Argon2id",
                self.algorithm
            )));
        }
        if self.version != ARGON2_VERSION {
            return Err(VaultError::Unsupported(format!(
                "Argon2 version {} (only 19, i.e. 1.3)",
                self.version
            )));
        }
        // Every limit is named, and every check runs before any memory is taken.
        if self.parallelism == 0 || self.parallelism > MAX_PARALLELISM {
            return Err(VaultError::Unsupported(format!(
                "the key derivation asks for {} lanes, and this build takes 1 to {MAX_PARALLELISM}",
                self.parallelism
            )));
        }
        if self.iterations == 0 || self.iterations > MAX_ITERATIONS {
            return Err(VaultError::Unsupported(format!(
                "the key derivation asks for {} passes, and this build takes 1 to {MAX_ITERATIONS}",
                self.iterations
            )));
        }
        if self.memory_kib > MAX_MEMORY_KIB {
            return Err(VaultError::Unsupported(format!(
                "the key derivation asks for {} MiB of memory, and this build takes at most {} MiB",
                self.memory_kib.div_ceil(1024),
                MAX_MEMORY_KIB / 1024
            )));
        }
        if u64::from(self.memory_kib) < 8 * u64::from(self.parallelism) {
            return Err(VaultError::Unsupported(format!(
                "the key derivation asks for {} KiB of memory for {} lanes, and Argon2 needs 8 KiB per lane at least",
                self.memory_kib, self.parallelism
            )));
        }
        match azul_pim::data_uri::decode_base64(&self.salt) {
            Some(salt) if salt.len() == SALT_LEN => Ok(salt),
            _ => Err(VaultError::Corrupt(
                "the salt is not 16 bytes of base64".to_string(),
            )),
        }
    }

    /// Whether this build can derive with these parameters (known algorithm, cost in bounds, a
    /// salt of the right length).
    pub fn check(&self) -> Result<(), VaultError> {
        self.checked_salt().map(|_| ())
    }

    /// The password key of `password`: the Argon2id output under this cost and salt, taken by the
    /// password role of `azlin-crypto`. The cost is checked against the caps of the policy before
    /// any memory is taken, and a device that cannot give the memory gets an error.
    pub fn derive(&self, password: &str) -> Result<SecretKey, VaultError> {
        let salt = self.checked_salt()?;
        let cost = KdfCost {
            memory_kib: self.memory_kib,
            passes: self.iterations,
            lanes: self.parallelism,
        };
        let hash = password_hash(&Policy::strongest(), password.as_bytes(), &salt, &cost)
            .map_err(|e| kdf_error(&e))?;
        SecretKey::from_bytes(hash.expose())
            .ok_or_else(|| VaultError::Unsupported("Argon2id gave no key".to_string()))
    }

    /// The associated data that binds a sealed vault key to these parameters and the vault id.
    pub fn key_aad(&self, id: &str) -> Vec<u8> {
        format!(
            "{FORMAT}/{VERSION}/key/{id}/{}/{}/{}/{}/{}/{}",
            self.algorithm,
            self.version,
            self.memory_kib,
            self.iterations,
            self.parallelism,
            self.salt
        )
        .into_bytes()
    }
}

/// The associated data that binds the sealed vault JSON to the vault's id and name.
pub fn data_aad(id: &str, name: &str) -> Vec<u8> {
    format!("{FORMAT}/{VERSION}/data/{id}/{name}").into_bytes()
}

/// The check value of a vault key: base64 of the first 16 bytes of SHA-256 over a label and the
/// key. Says whether a key is the vault's before the data are tried (a 256-bit random key cannot
/// be found from it), and commits the data to their key. The earlier file wrote it, so it stays
/// SHA-256.
#[must_use]
pub fn key_check(key: &SecretKey) -> String {
    // The label of every check value written so far (the format's name): it never changes.
    let digest = hash_parts(
        HashAlg::Sha256,
        &[b"azkeys-vault/key-check/".as_slice(), key.as_bytes().as_slice()],
    );
    azul_pim::data_uri::encode_base64(digest.bytes.get(..16).unwrap_or_default())
}

/// One sealed part of the file: the cipher, the nonce and ciphertext + tag (base64).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sealed {
    pub cipher: String,
    pub nonce: String,
    pub sealed: String,
}

/// The name the file gives an AEAD of the registry.
#[must_use]
pub fn cipher_name(alg: AeadAlg) -> &'static str {
    match alg {
        AeadAlg::XChaCha20Poly1305 => CIPHER,
        AeadAlg::Aes256Gcm => "aes256gcm",
    }
}

/// Why the role refused a seal or an open, in the vault's words.
fn aead_error(error: &CryptoError) -> VaultError {
    match error {
        CryptoError::AuthFailed => {
            VaultError::Corrupt("a sealed part does not authenticate".to_string())
        }
        CryptoError::BadKey(_) | CryptoError::Malformed(_) | CryptoError::TooLarge { .. } => {
            VaultError::Corrupt("the cipher refused to seal".to_string())
        }
        other => VaultError::Unsupported(format!("the cipher: {other}")),
    }
}

/// The words for a refusal of the password role.
pub(crate) fn kdf_error(error: &CryptoError) -> VaultError {
    match error {
        CryptoError::CostOutOfRange {
            what: "kdf-memory-unavailable",
            value,
            ..
        } => VaultError::Unsupported(format!(
            "this device cannot give the {} MiB of memory that the key derivation of the vault asks for",
            value / 1024
        )),
        CryptoError::CostOutOfRange {
            what,
            value,
            min,
            max,
        } => VaultError::Unsupported(format!(
            "an Argon2id cost out of bounds ({what} {value}, from {min} to {max})"
        )),
        CryptoError::TooLarge {
            what: "password",
            max,
            ..
        } => VaultError::Unsupported(format!(
            "the master password is longer than {max} bytes"
        )),
        other => VaultError::Unsupported(format!("Argon2id: {other}")),
    }
}

/// Seals `plaintext` with `key` and a fresh random nonce under the cipher `alg`, authenticating
/// `aad` with it.
pub fn seal_with(
    alg: AeadAlg,
    key: &SecretKey,
    plaintext: &[u8],
    aad: &[u8],
) -> Result<Sealed, VaultError> {
    let (nonce, sealed) = seal_bytes_with(alg, key, plaintext, aad)?;
    Ok(Sealed {
        cipher: cipher_name(alg).to_string(),
        nonce: azul_pim::data_uri::encode_base64(&nonce),
        sealed: azul_pim::data_uri::encode_base64(&sealed),
    })
}

/// Seals `plaintext` with `key` and a fresh random nonce, authenticating `aad` with it.
pub fn seal(key: &SecretKey, plaintext: &[u8], aad: &[u8]) -> Result<Sealed, VaultError> {
    seal_with(AeadAlg::XChaCha20Poly1305, key, plaintext, aad)
}

/// Opens what [`seal_with`] sealed under `alg`; `Err(Corrupt)` when the key, the nonce, the
/// ciphertext or `aad` is not the sealed one (the callers turn that into `WrongPassword` /
/// `WrongKey`).
pub fn open_with(
    alg: AeadAlg,
    key: &SecretKey,
    sealed: &Sealed,
    aad: &[u8],
) -> Result<Zeroizing<Vec<u8>>, VaultError> {
    if sealed.cipher != cipher_name(alg) {
        return Err(VaultError::Unsupported(format!(
            "the cipher \"{}\" is not {}",
            sealed.cipher.chars().take(32).collect::<String>(),
            cipher_name(alg)
        )));
    }
    let nonce = match azul_pim::data_uri::decode_base64(&sealed.nonce) {
        Some(n) if n.len() == alg.nonce_len() => n,
        _ => {
            return Err(VaultError::Corrupt(format!(
                "a nonce is not {} bytes of base64",
                alg.nonce_len()
            )))
        }
    };
    let Some(ciphertext) = azul_pim::data_uri::decode_base64(&sealed.sealed) else {
        return Err(VaultError::Corrupt(
            "a sealed part is not base64".to_string(),
        ));
    };
    open_bytes_with(alg, key, &nonce, &ciphertext, aad)
}

/// Opens what [`seal`] sealed.
pub fn open(
    key: &SecretKey,
    sealed: &Sealed,
    aad: &[u8],
) -> Result<Zeroizing<Vec<u8>>, VaultError> {
    open_with(AeadAlg::XChaCha20Poly1305, key, sealed, aad)
}

/// A vault file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    pub format: String,
    pub version: u32,
    pub id: String,
    pub name: String,
    pub kdf: KdfParams,
    pub key: Sealed,
    /// [`key_check`] of the vault key: tells a wrong key from damaged data.
    pub check: String,
    pub data: Sealed,
}

impl Envelope {
    /// A new vault file for `plaintext` (the vault's JSON): a fresh vault key, sealed with the
    /// key `password` derives under `kdf`. Hands the vault key back for the next saves.
    pub fn create(
        id: &str,
        name: &str,
        password: &str,
        kdf: KdfParams,
        plaintext: &[u8],
    ) -> Result<(Envelope, SecretKey), VaultError> {
        let vault_key = SecretKey::random()?;
        let password_key = kdf.derive(password)?;
        let key = seal(&password_key, vault_key.as_bytes(), &kdf.key_aad(id))?;
        let data = seal(&vault_key, plaintext, &data_aad(id, name))?;
        let envelope = Envelope {
            format: FORMAT.to_string(),
            version: VERSION,
            id: id.to_string(),
            name: name.to_string(),
            kdf,
            key,
            check: key_check(&vault_key),
            data,
        };
        Ok((envelope, vault_key))
    }

    /// The file's header and sealed parts, without opening anything (the unlock screen lists
    /// vaults by name). Refuses another format or version.
    pub fn parse(bytes: &[u8]) -> Result<Envelope, VaultError> {
        let envelope: Envelope = serde_json::from_slice(bytes)
            .map_err(|e| VaultError::Corrupt(format!("not a vault file: line {}", e.line())))?;
        if envelope.format != FORMAT {
            return Err(VaultError::Unsupported(format!(
                "the format \"{}\" is not an AzPasswordManager vault",
                envelope.format
            )));
        }
        if envelope.version != VERSION {
            return Err(VaultError::Unsupported(format!(
                "vault version {} (this AzPasswordManager reads version {VERSION}; a newer AzPasswordManager wrote it)",
                envelope.version
            )));
        }
        Ok(envelope)
    }

    /// The file's bytes (pretty JSON: the header is readable, the rest is sealed).
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = serde_json::to_vec_pretty(self).unwrap_or_default();
        bytes.push(b'\n');
        bytes
    }

    /// The vault key, opened with the master password.
    pub fn unwrap_key(&self, password: &str) -> Result<SecretKey, VaultError> {
        let password_key = self.kdf.derive(password)?;
        let bytes = match open(&password_key, &self.key, &self.kdf.key_aad(&self.id)) {
            Ok(bytes) => bytes,
            Err(VaultError::Corrupt(_)) => return Err(VaultError::WrongPassword),
            Err(e) => return Err(e),
        };
        let key = SecretKey::from_bytes(&bytes)
            .ok_or_else(|| VaultError::Corrupt("the vault key is not 32 bytes".to_string()))?;
        if key_check(&key) != self.check {
            return Err(VaultError::Corrupt(
                "the vault key does not match its check value".to_string(),
            ));
        }
        Ok(key)
    }

    /// The vault's JSON, opened with the vault key. `WrongKey` when `key` is not this vault's
    /// (its check value differs: the keyring holds the key of a vault re-created since),
    /// `Corrupt` when it is but the data do not authenticate.
    pub fn open_data(&self, key: &SecretKey) -> Result<Zeroizing<Vec<u8>>, VaultError> {
        if key_check(key) != self.check {
            return Err(VaultError::WrongKey);
        }
        open(key, &self.data, &data_aad(&self.id, &self.name))
    }

    /// The file after a save: `plaintext` sealed with the vault key under a fresh nonce, the name
    /// `name`; the sealed vault key as it was.
    pub fn reseal(
        &self,
        key: &SecretKey,
        name: &str,
        plaintext: &[u8],
    ) -> Result<Envelope, VaultError> {
        let data = seal(key, plaintext, &data_aad(&self.id, name))?;
        Ok(Envelope {
            name: name.to_string(),
            data,
            ..self.clone()
        })
    }

    /// The file after a new master password: the same vault key sealed under `kdf` (a fresh salt)
    /// and `new_password`; the data as they were.
    pub fn rewrap(
        &self,
        key: &SecretKey,
        new_password: &str,
        kdf: KdfParams,
    ) -> Result<Envelope, VaultError> {
        let password_key = kdf.derive(new_password)?;
        let sealed_key = seal(&password_key, key.as_bytes(), &kdf.key_aad(&self.id))?;
        Ok(Envelope {
            kdf,
            key: sealed_key,
            ..self.clone()
        })
    }
}

/// Seals `plaintext` with `key` and a fresh random nonce under `alg` as raw bytes (the nonce and
/// the ciphertext with its tag), authenticating `aad` with it. The container's body is this: no
/// base64, so a vault with attachments is not a third bigger.
pub fn seal_bytes_with(
    alg: AeadAlg,
    key: &SecretKey,
    plaintext: &[u8],
    aad: &[u8],
) -> Result<(Vec<u8>, Vec<u8>), VaultError> {
    let mut nonce = vec![0u8; alg.nonce_len()];
    random_bytes(&mut nonce)?;
    let sealed = aead_seal_with_nonce(alg, key.as_bytes(), &nonce, aad, plaintext)
        .map_err(|e| aead_error(&e))?;
    Ok((nonce, sealed))
}

/// Seals as [`seal_bytes_with`] under XChaCha20-Poly1305.
pub fn seal_bytes(
    key: &SecretKey,
    plaintext: &[u8],
    aad: &[u8],
) -> Result<([u8; NONCE_LEN], Vec<u8>), VaultError> {
    let (nonce, sealed) = seal_bytes_with(AeadAlg::XChaCha20Poly1305, key, plaintext, aad)?;
    let nonce = <[u8; NONCE_LEN]>::try_from(nonce.as_slice())
        .map_err(|_| VaultError::Corrupt("a nonce is not 24 bytes".to_string()))?;
    Ok((nonce, sealed))
}

/// Opens what [`seal_bytes_with`] sealed under `alg`; `Err(Corrupt)` when the key, the nonce, the
/// ciphertext or `aad` is not the sealed one.
pub fn open_bytes_with(
    alg: AeadAlg,
    key: &SecretKey,
    nonce: &[u8],
    ciphertext: &[u8],
    aad: &[u8],
) -> Result<Zeroizing<Vec<u8>>, VaultError> {
    if nonce.len() != alg.nonce_len() {
        return Err(VaultError::Corrupt(format!(
            "a nonce is not {} bytes",
            alg.nonce_len()
        )));
    }
    aead_open_with_nonce(alg, key.as_bytes(), nonce, aad, ciphertext).map_err(|e| aead_error(&e))
}

/// Opens what [`seal_bytes`] sealed.
pub fn open_bytes(
    key: &SecretKey,
    nonce: &[u8],
    ciphertext: &[u8],
    aad: &[u8],
) -> Result<Zeroizing<Vec<u8>>, VaultError> {
    open_bytes_with(AeadAlg::XChaCha20Poly1305, key, nonce, ciphertext, aad)
}

/// `len` random bytes as lower-case hex (ids of slots and revisions).
pub fn random_hex(len: usize) -> Result<String, VaultError> {
    let mut bytes = vec![0u8; len];
    random_bytes(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
