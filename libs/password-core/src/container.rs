//! The vault file: `keys/vaults/<vault-uuid>.azvault`, ONE file that holds ONE SQLite database,
//! encrypted at rest. The database is whole inside the file (its image, as `sqlite3_serialize`
//! would make it); the file is not an SQLite file itself, so no page of it can be swapped, rolled
//! back or read apart from the rest, and there is no second file (no journal, no WAL) for a sync
//! to catch half written.
//!
//! ```text
//! offset  bytes   what
//! 0       24      the AZX header of azlin-crypto: magic "AZX", kind 5 (vault), layout version 2,
//!                 suite 3 (strong-1024: XChaCha20-Poly1305, HKDF-SHA-512, Argon2id), key id (16
//!                 bytes: SHA-384 over the suite and the vault id), flags 0
//! 24      4       header length H, little endian (at most `Limits::max_header`)
//! 28      H       the header: JSON, readable (the unlock screen lists vaults by name)
//! 28+H    8       body length B, little endian (the image length + 16)
//! 36+H    B       the body: the suite's AEAD over the database image, nonce in the header
//! ```
//!
//! The header holds the vault's id and name, the revision, the cipher and nonce of the body and the
//! KEY SLOTS. One random DATA KEY (256 bits) seals the body. A slot seals the data key under
//! another key:
//! - the `password` slot: Argon2id of the master password, with the cost and the salt stored in
//!   the slot (a lowered cost or a swapped salt does not open). The cost of a new slot comes from
//!   the cost registry of `azlin-crypto` (512 MiB, 3 passes, 4 lanes);
//! - a `device` slot per device that unlocks without the password: the key is a random DEVICE KEY
//!   that only the system keychain of that device holds (Keychain, Android Keystore, Credential
//!   Manager, Secret Service), behind Touch ID, Face ID, Windows Hello or the system's unlock where
//!   the system offers it. The file holds nothing that opens it without the password or that key.
//!
//! The key that seals a slot is HKDF-SHA-512 of the secret (the Argon2id output or the device key)
//! under a label, the slot's kind, the vault id and the slot id, so one secret never seals two
//! slots of two vaults alike.
//!
//! A new master password seals the same data key under a new salt: the body is copied byte for byte,
//! nothing is re-encrypted ([`Container::rewrap_password`]). A lost master password cannot be
//! recovered: there is no other slot. A new data key ([`Container::rekey`]) drops every device slot.
//!
//! What the AEAD authenticates besides the ciphertext: the body binds the format, the id, the name,
//! the revision, the schema version, the image length and the AZX header; each slot binds its kind,
//! id, dates, the AZX header and, for the password slot, every KDF parameter. The slots are not
//! part of the body's data, so changing one needs no re-encryption; a changed byte anywhere else
//! makes the open fail. What no tag covers: a slot's `label` (a name for the user to read) and the
//! order of the slots.
//!
//! The earlier container (version 1: magic `AZVAULT\0`, no AZX header, the Argon2id output as the
//! key of a slot) is read and never written. Each part of the header names how it is bound
//! (`binding`, `body_binding`): `azvault-2` is this build's, `azvault-1` the earlier container's and
//! `azkeys-1` the earlier JSON file's. The first save seals the body anew under `azvault-2`. The
//! first unlock with the master password makes a new password slot ([`Container::upgraded_by_password`]),
//! and a device unlock makes its own slot new ([`Container::upgraded_by_device`]).
//!
//! Hostile files: [`Container::parse`] reads at most [`Limits`] and says which limit a file
//! passed (header, slots, image, KDF cost); it never panics on any input (tests flip every byte
//! of a file and cut it at every length).

// The parser of a file other people may have written: no panic from its bytes (the shipped profile
// is `panic = "abort"`), no indexing that can be out of range.
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

use azul_crypto::aead::{AeadAlg, TAG_BYTES};
use azul_crypto::hash::{hash, HashAlg};
use azul_crypto::header::{Header as AzxHeader, HeaderError, Kind, HEADER_BYTES, MAGIC as AZX_MAGIC};
use azul_crypto::ids::{KeyId, SuiteId};
use azul_crypto::kdf::{kdf, Context};
use azul_crypto::limits::Limits as CryptoLimits;
use azul_crypto::registry::{self, SUITE_STRONG_1024};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::crypto::{
    self, cipher_name, open_bytes_with, open_with, random_hex, seal_bytes_with, seal_with,
    KdfParams, Sealed, SecretKey, VaultError, KEY_LEN,
};
use crate::memory::FreeMemory;

/// The first bytes of a vault file of version 1, the earlier layout. It is read, never written.
pub static MAGIC_V1: [u8; 8] = *b"AZVAULT\0";
/// The `format` of the header.
pub const FORMAT: &str = "azvault";
/// The container version this build writes and reads: the layout that starts with the AZX header.
pub const VERSION: u32 = 2;
/// The earlier container version, read only.
pub const VERSION_V1: u32 = 1;
/// The layout version of the AZX header of a vault file.
const FMT_VER: u8 = 2;
/// The vault file's suffix.
pub const SUFFIX: &str = ".azvault";
/// The cipher the earlier container named for its body and its slots.
pub const CIPHER: &str = crypto::CIPHER;
/// The tag of the AEAD.
pub const TAG_LEN: u64 = TAG_BYTES as u64;
/// The id of the one password slot.
pub const PASSWORD_SLOT: &str = "password";
/// How a part's associated data and key are built: this build's.
pub const BINDING: &str = "azvault-2";
/// How the earlier container (version 1) bound its body and its slots.
pub const BINDING_V1: &str = "azvault-1";
/// How the password slot of the earlier JSON vault file was bound (carried over by the upgrade).
pub const LEGACY_BINDING: &str = "azkeys-1";
/// The suite of a vault file this build writes and reads: the strongest, `strong-1024`. A vault
/// holds no public key, so the suite names the symmetric half only: the AEAD, the key derivation
/// and the password hash.
pub const SUITE: SuiteId = SUITE_STRONG_1024;

/// The label of the key that seals a slot (version 2). It names the use: no other key of this
/// program is derived under it.
static SLOT_KEY_CONTEXT: Context = Context("azvault 2026-12 slot wrap key v2");

/// What a vault file may ask of this build. A file past a limit is refused with a sentence that
/// names it; nothing is allocated for it first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The most bytes of a vault file (a passwords vault is some hundred KiB; attachments make
    /// it more).
    pub max_file: u64,
    /// The most bytes of the header.
    pub max_header: u32,
    /// The most bytes of the database image.
    pub max_image: u64,
    /// The most key slots (the password slot and the devices).
    pub max_slots: usize,
    /// The longest vault name, in characters.
    pub max_name: usize,
    /// What the device has free in memory, asked before an Argon2id run. A build that has no reading
    /// passes [`FreeMemory::unknown`].
    pub free_memory: FreeMemory,
}

impl Limits {
    /// The limits of a build that has no setting for them: 256 MiB of image, 64 KiB of header,
    /// 32 slots.
    #[must_use]
    pub const fn standard() -> Limits {
        Limits {
            max_file: 257 * 1024 * 1024,
            max_header: 64 * 1024,
            max_image: 256 * 1024 * 1024,
            max_slots: 32,
            max_name: 256,
            free_memory: FreeMemory::unknown(),
        }
    }

    /// These limits, held to what makes sense: at least what an empty vault needs, at most 2 GiB
    /// of image (a setting that asks for more than a phone can hold is lowered, not obeyed).
    #[must_use]
    pub fn clamped(self) -> Limits {
        let max_image = self.max_image.clamp(1024 * 1024, 2 * 1024 * 1024 * 1024);
        Limits {
            max_image,
            max_file: self
                .max_file
                .clamp(max_image / 2, max_image + u64::from(self.max_header) + 4096),
            max_header: self.max_header.clamp(4096, 1024 * 1024),
            max_slots: self.max_slots.clamp(2, 256),
            max_name: self.max_name.clamp(16, 1024),
            free_memory: self.free_memory,
        }
    }
}

impl Default for Limits {
    fn default() -> Limits {
        Limits::standard()
    }
}

/// Which key opens a slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SlotKind {
    /// Argon2id of the master password.
    Password,
    /// A random key in a device's system keychain.
    Device,
}

impl SlotKind {
    fn name(self) -> &'static str {
        match self {
            SlotKind::Password => "password",
            SlotKind::Device => "device",
        }
    }
}

/// How a part of the file is bound to the file: what its associated data holds and how its key is
/// made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Binding {
    /// This build's: the AZX header is in the associated data, the key of a slot is derived.
    V2,
    /// The earlier container's: the secret is the key of the slot.
    V1,
    /// The earlier JSON file's password slot.
    Legacy,
}

fn binding_of(text: &str) -> Result<Binding, VaultError> {
    match text {
        BINDING => Ok(Binding::V2),
        BINDING_V1 => Ok(Binding::V1),
        LEGACY_BINDING => Ok(Binding::Legacy),
        other => Err(VaultError::Unsupported(format!(
            "a key slot bound as \"{}\"",
            quoted(other, 32)
        ))),
    }
}

/// The AEAD of the suite of the file.
fn suite_alg() -> Result<AeadAlg, VaultError> {
    registry::suite(SUITE)
        .and_then(|suite| AeadAlg::from_id(suite.aead))
        .map_err(|e| VaultError::Unsupported(format!("the suite of the vault file: {e}")))
}

/// The AEAD of a part: the suite's for this build's binding, XChaCha20-Poly1305 for the earlier ones.
fn alg_for(binding: Binding) -> Result<AeadAlg, VaultError> {
    match binding {
        Binding::V2 => suite_alg(),
        Binding::V1 | Binding::Legacy => Ok(AeadAlg::XChaCha20Poly1305),
    }
}

/// The name the AZX header gives a vault: the key id is the first 16 bytes of SHA-384 over the suite
/// and a label with the vault id (a vault holds no public key to name).
fn key_id_of(vault_id: &str) -> KeyId {
    KeyId::of_bundle(SUITE, format!("azvault/2 vault {vault_id}").as_bytes())
}

/// The AZX header of the vault `vault_id`, as this build writes it.
fn azx_header(vault_id: &str) -> AzxHeader {
    AzxHeader::new(Kind::Vault, FMT_VER, SUITE, key_id_of(vault_id))
}

/// Appends the bytes of the AZX header to the associated data of a part bound as [`BINDING`]: a
/// part cannot be moved to a file with another suite or another vault.
fn bind_header(mut aad: Vec<u8>, vault_id: &str) -> Vec<u8> {
    aad.push(0);
    aad.extend_from_slice(&azx_header(vault_id).to_bytes());
    aad
}

/// The words for an AZX header this build refuses.
fn header_error(error: &HeaderError) -> VaultError {
    match error {
        HeaderError::Short => corrupt("too short to be a vault file"),
        HeaderError::BadMagic | HeaderError::BadKind(_) | HeaderError::WrongKind { .. } => {
            corrupt("not a vault file")
        }
        HeaderError::UnknownSuite(n) => VaultError::Unsupported(format!(
            "the vault file is under suite {n}; this build reads suite {} only",
            SUITE.0
        )),
        HeaderError::TooNew { found: 0, .. } => corrupt("the layout version of the file is 0"),
        HeaderError::TooNew { found, .. } => VaultError::Unsupported(format!(
            "vault file version {found} (this AzPasswordManager reads version {VERSION}; a newer one wrote it)"
        )),
        HeaderError::BadKeyId => corrupt("the key id of the file is damaged"),
        HeaderError::Flags(_) => VaultError::Unsupported(
            "the vault file sets a flag this build does not know".to_string(),
        ),
    }
}

/// One way to open the vault: the data key sealed under another key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slot {
    pub kind: SlotKind,
    /// [`PASSWORD_SLOT`], or 16 random hex characters for a device.
    pub id: String,
    /// How the associated data is built ([`BINDING`], [`BINDING_V1`] or [`LEGACY_BINDING`]).
    pub binding: String,
    /// A name for the user ("Pixel 8"): the one part of a slot no tag covers.
    #[serde(default)]
    pub label: String,
    /// Seconds since 1970 when the slot was made.
    pub created: u64,
    /// Seconds since 1970 when the slot's key last changed (the newer password slot wins a merge).
    pub changed: u64,
    /// Argon2id cost and salt of a password slot.
    #[serde(default)]
    pub kdf: Option<KdfParams>,
    /// The data key, sealed.
    pub key: Sealed,
}

/// Who wrote the body last and when.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revision {
    /// Counts the saves of the vault's content.
    pub n: u64,
    /// Random, new with every save.
    pub id: String,
    /// Seconds since 1970 of the save.
    pub saved: u64,
}

/// The header: everything that can be read without a key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Header {
    pub format: String,
    pub version: u32,
    pub id: String,
    pub name: String,
    pub created: u64,
    pub revision: Revision,
    /// The schema version of the database inside (`schema.rs`).
    pub schema: u32,
    pub cipher: String,
    /// Base64 of the body's nonce.
    pub nonce: String,
    /// The bytes of the database image before sealing.
    pub image_len: u64,
    /// How the body's associated data is built ([`BINDING`] or [`BINDING_V1`]). The earlier
    /// container had no such member: a file of version 1 is read as [`BINDING_V1`].
    #[serde(default)]
    pub body_binding: String,
    pub slots: Vec<Slot>,
}

impl Header {
    /// The password slot, if the file has one.
    #[must_use]
    pub fn password_slot(&self) -> Option<&Slot> {
        self.slots.iter().find(|s| s.kind == SlotKind::Password)
    }

    /// The Argon2id cost and salt of the master password.
    #[must_use]
    pub fn password_kdf(&self) -> Option<&KdfParams> {
        self.password_slot().and_then(|s| s.kdf.as_ref())
    }

    /// The device slots.
    pub fn device_slots(&self) -> impl Iterator<Item = &Slot> {
        self.slots.iter().filter(|s| s.kind == SlotKind::Device)
    }

    /// Whether the master password's Argon2id cost is below the floor of the cost registry for a
    /// new slot (`azlin-crypto`: 512 MiB, 3 passes). A file made with less opens as before. A file
    /// of an earlier build always has such a cost; its first unlock makes the slot anew at the
    /// default cost (see [`Container::upgraded_by_password`]).
    #[must_use]
    pub fn kdf_is_weak(&self) -> bool {
        self.password_kdf().is_some_and(|k| {
            k.memory_kib < CryptoLimits::default().min_new_kdf_memory_kib
                || k.iterations < KdfParams::DEFAULT_ITERATIONS
        })
    }

    /// Whether a part of the file is bound the way an earlier build bound it: the next unlock has
    /// something to make new.
    #[must_use]
    pub fn needs_upgrade(&self) -> bool {
        self.body_binding != BINDING || self.slots.iter().any(|s| s.binding != BINDING)
    }

    /// Whether the password slot is bound as an earlier build bound it. An unlock with the master
    /// password makes it anew, and that runs Argon2id once more.
    #[must_use]
    pub fn password_slot_stale(&self) -> bool {
        self.password_slot().is_some_and(|s| s.binding != BINDING)
    }

    /// The associated data of the body.
    fn body_aad(&self, name: &str) -> Result<Vec<u8>, VaultError> {
        let (prefix, binding) = match binding_of(&self.body_binding)? {
            Binding::V2 => (VERSION, Binding::V2),
            Binding::V1 => (VERSION_V1, Binding::V1),
            Binding::Legacy => {
                return Err(VaultError::Unsupported(
                    "a body bound as the earlier JSON file".to_string(),
                ))
            }
        };
        let aad = format!(
            "{FORMAT}/{prefix}/body/{}/{name}/{}/{}/{}/{}",
            self.id, self.revision.n, self.revision.id, self.schema, self.image_len
        )
        .into_bytes();
        Ok(match binding {
            Binding::V2 => bind_header(aad, &self.id),
            _ => aad,
        })
    }
}

/// The associated data of a slot: what binds it to its vault, its kind and its dates.
fn slot_aad(vault_id: &str, slot: &Slot) -> Result<Vec<u8>, VaultError> {
    let binding = binding_of(&slot.binding)?;
    if binding == Binding::Legacy {
        return match (&slot.kind, &slot.kdf) {
            (SlotKind::Password, Some(kdf)) => Ok(kdf.key_aad(vault_id)),
            _ => Err(VaultError::Corrupt(
                "a slot of the earlier kind that is no password slot".to_string(),
            )),
        };
    }
    let kdf = match &slot.kdf {
        Some(k) => format!(
            "{}/{}/{}/{}/{}/{}",
            k.algorithm, k.version, k.memory_kib, k.iterations, k.parallelism, k.salt
        ),
        None => String::new(),
    };
    let prefix = if binding == Binding::V2 { VERSION } else { VERSION_V1 };
    let aad = format!(
        "{FORMAT}/{prefix}/slot/{}/{vault_id}/{}/{}/{}/{kdf}",
        slot.kind.name(),
        slot.id,
        slot.created,
        slot.changed
    )
    .into_bytes();
    Ok(if binding == Binding::V2 {
        bind_header(aad, vault_id)
    } else {
        aad
    })
}

/// The key that seals or opens `slot`. For this build's binding it is derived from the secret (the
/// Argon2id output or the device key), the slot's kind, the vault id and the slot id. For the
/// earlier bindings the secret is the key.
fn wrap_key(vault_id: &str, slot: &Slot, secret: &SecretKey) -> Result<SecretKey, VaultError> {
    match binding_of(&slot.binding)? {
        Binding::V1 | Binding::Legacy => Ok(secret.clone()),
        Binding::V2 => {
            let mut out = Zeroizing::new([0u8; KEY_LEN]);
            kdf(
                &SLOT_KEY_CONTEXT,
                &[
                    secret.as_bytes().as_slice(),
                    slot.kind.name().as_bytes(),
                    vault_id.as_bytes(),
                    slot.id.as_bytes(),
                ],
                out.as_mut_slice(),
            )
            .map_err(|e| VaultError::Unsupported(format!("the key of a slot: {e}")))?;
            SecretKey::from_bytes(out.as_slice())
                .ok_or_else(|| corrupt("the key of a slot is not 32 bytes"))
        }
    }
}

/// `data_key` sealed in `slot` under `secret`.
fn seal_slot(
    vault_id: &str,
    slot: &Slot,
    secret: &SecretKey,
    data_key: &SecretKey,
) -> Result<Sealed, VaultError> {
    let alg = alg_for(binding_of(&slot.binding)?)?;
    let key = wrap_key(vault_id, slot, secret)?;
    let aad = slot_aad(vault_id, slot)?;
    seal_with(alg, &key, data_key.as_bytes(), &aad)
}

/// The data key in `slot`, opened with `secret`. `Corrupt` when the secret is not the slot's.
fn open_slot(
    vault_id: &str,
    slot: &Slot,
    secret: &SecretKey,
) -> Result<Zeroizing<Vec<u8>>, VaultError> {
    let alg = alg_for(binding_of(&slot.binding)?)?;
    let aad = slot_aad(vault_id, slot)?;
    let key = wrap_key(vault_id, slot, secret)?;
    open_with(alg, &key, &slot.key, &aad)
}

/// A slot with nothing sealed in it yet.
fn empty_sealed() -> Result<Sealed, VaultError> {
    Ok(Sealed {
        cipher: cipher_name(suite_alg()?).to_string(),
        nonce: String::new(),
        sealed: String::new(),
    })
}

/// What a new vault file is made of.
pub struct NewVault<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub password: &'a str,
    pub kdf: KdfParams,
    /// The schema version of the database image.
    pub schema: u32,
    /// Seconds since 1970.
    pub now: u64,
}

/// A random device key and the slot it opens.
pub struct DeviceKey {
    pub slot_id: String,
    pub key: SecretKey,
}

/// A parsed vault file: the header and the sealed body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Container {
    pub header: Header,
    /// The nonce-less ciphertext with its tag.
    pub body: Vec<u8>,
}

fn corrupt(why: &str) -> VaultError {
    VaultError::Corrupt(why.to_string())
}

/// The first `len` characters of `text`, for a sentence that quotes the file.
fn quoted(text: &str, len: usize) -> String {
    text.chars().take(len).collect()
}

/// The fingerprint of a vault file's bytes: hex SHA-256. A device that saved the file knows it
/// again; a file that changed since (another device's sync) has another.
#[must_use]
pub fn fingerprint(bytes: &[u8]) -> String {
    hash(HashAlg::Sha256, bytes)
        .bytes
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl Container {
    /// The header and the body's place in `bytes`, with every limit checked and nothing
    /// decrypted. `Unsupported` names what this build cannot read (another format, a newer
    /// version, a size past a limit); `Corrupt` says the file is not whole. A file of version 1 is
    /// read as a container whose parts are bound as [`BINDING_V1`]; it is written as version 2.
    pub fn parse(bytes: &[u8], limits: &Limits) -> Result<Container, VaultError> {
        if bytes.len() as u64 > limits.max_file {
            return Err(VaultError::Unsupported(format!(
                "the file is {} bytes, more than the limit of {} bytes for a vault file",
                bytes.len(),
                limits.max_file
            )));
        }
        let Some(front) = bytes.first_chunk::<16>() else {
            return Err(corrupt("too short to be a vault file"));
        };
        if front.starts_with(MAGIC_V1.as_slice()) {
            return Container::parse_v1(bytes, limits, front);
        }
        if front.starts_with(AZX_MAGIC.as_slice()) {
            return Container::parse_v2(bytes, limits);
        }
        Err(if front[0] == b'{' {
            VaultError::Unsupported(
                "this is the earlier JSON vault file (.azkv): unlock it once to upgrade it"
                    .to_string(),
            )
        } else {
            corrupt("not a vault file")
        })
    }

    /// The file of version 1: magic, version, flags, header length, header, body length, body.
    fn parse_v1(bytes: &[u8], limits: &Limits, front: &[u8; 16]) -> Result<Container, VaultError> {
        let version = u16::from_le_bytes([front[8], front[9]]);
        if u32::from(version) != VERSION_V1 {
            return Err(VaultError::Unsupported(format!(
                "vault file version {version} (this AzPasswordManager reads version {VERSION}; a newer one wrote it)"
            )));
        }
        let header_len = u32::from_le_bytes([front[12], front[13], front[14], front[15]]);
        let mut container = Container::split(bytes, limits, 16, header_len, |header| {
            if header.version != VERSION_V1 {
                return Err(VaultError::Unsupported(format!(
                    "vault version {} (this AzPasswordManager reads version {VERSION}; a newer one wrote it)",
                    header.version
                )));
            }
            // The earlier container is read as what it was: its body and slots keep the binding
            // they were sealed with, and its header counts as the one of this build.
            header.version = VERSION;
            header.body_binding = BINDING_V1.to_string();
            Ok(())
        })?;
        container.header.version = VERSION;
        Ok(container)
    }

    /// The file of version 2: the AZX header, header length, header, body length, body.
    fn parse_v2(bytes: &[u8], limits: &Limits) -> Result<Container, VaultError> {
        let azx = AzxHeader::from_bytes(bytes).map_err(|e| header_error(&e))?;
        azx.accepted(Kind::Vault, FMT_VER, &[SUITE])
            .map_err(|e| header_error(&e))?;
        if azx.fmt_ver != FMT_VER {
            return Err(corrupt("the layout version of the AZX header is not one this build wrote"));
        }
        let len_bytes = bytes
            .get(HEADER_BYTES..HEADER_BYTES + 4)
            .and_then(|b| <[u8; 4]>::try_from(b).ok())
            .ok_or_else(|| corrupt("the file ends inside the header"))?;
        let header_len = u32::from_le_bytes(len_bytes);
        let container = Container::split(bytes, limits, HEADER_BYTES + 4, header_len, |header| {
            if header.version != VERSION {
                return Err(VaultError::Unsupported(format!(
                    "vault version {} (this AzPasswordManager reads version {VERSION}; a newer one wrote it)",
                    header.version
                )));
            }
            if header.body_binding.is_empty() {
                return Err(corrupt("the header does not say how the body is bound"));
            }
            Ok(())
        })?;
        if azx.key_id != key_id_of(&container.header.id) {
            return Err(corrupt("the key id of the file is not its vault's"));
        }
        Ok(container)
    }

    /// The header JSON and the body after a front of `front_len` bytes whose last four bytes (or
    /// bytes 12 to 16 of the earlier front) say the header's length. `adjust` checks and changes
    /// the parsed header before the rest is checked.
    fn split(
        bytes: &[u8],
        limits: &Limits,
        front_len: usize,
        header_len: u32,
        adjust: impl FnOnce(&mut Header) -> Result<(), VaultError>,
    ) -> Result<Container, VaultError> {
        if header_len > limits.max_header {
            return Err(VaultError::Unsupported(format!(
                "the header is {header_len} bytes, more than the limit of {} bytes",
                limits.max_header
            )));
        }
        let header_end = front_len
            .checked_add(header_len as usize)
            .ok_or_else(|| corrupt("the header length is absurd"))?;
        let body_start = header_end
            .checked_add(8)
            .ok_or_else(|| corrupt("the header length is absurd"))?;
        let header_bytes = bytes
            .get(front_len..header_end)
            .ok_or_else(|| corrupt("the file ends inside the header"))?;
        let body_len_bytes = bytes
            .get(header_end..body_start)
            .and_then(|b| <[u8; 8]>::try_from(b).ok())
            .ok_or_else(|| corrupt("the file ends inside the header"))?;
        let mut header: Header = serde_json::from_slice(header_bytes)
            .map_err(|e| corrupt(&format!("the header is not readable (column {})", e.column())))?;
        let body = bytes
            .get(body_start..)
            .ok_or_else(|| corrupt("the file ends inside the header"))?;
        let body_len = u64::from_le_bytes(body_len_bytes);
        if body_len != body.len() as u64 {
            return Err(corrupt("the body is cut short or has bytes after it"));
        }
        adjust(&mut header)?;
        header.check(limits, body_len)?;
        Ok(Container {
            header,
            body: body.to_vec(),
        })
    }

    /// The header of a vault file (the unlock screen's list), nothing decrypted.
    pub fn peek(bytes: &[u8], limits: &Limits) -> Result<Header, VaultError> {
        Container::parse(bytes, limits).map(|c| c.header)
    }

    /// The file's bytes: always the layout of version 2.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let header = serde_json::to_vec(&self.header).unwrap_or_default();
        let mut out = Vec::with_capacity(HEADER_BYTES + 12 + header.len() + self.body.len());
        out.extend_from_slice(&azx_header(&self.header.id).to_bytes());
        out.extend_from_slice(&(header.len() as u32).to_le_bytes());
        out.extend_from_slice(&header);
        out.extend_from_slice(&(self.body.len() as u64).to_le_bytes());
        out.extend_from_slice(&self.body);
        out
    }

    /// The data key, opened with the master password. `WrongPassword` when it is not right.
    pub fn data_key_with_password(&self, password: &str) -> Result<SecretKey, VaultError> {
        let slot = self
            .header
            .password_slot()
            .ok_or_else(|| corrupt("the file has no password slot"))?;
        let kdf = slot
            .kdf
            .as_ref()
            .ok_or_else(|| corrupt("the password slot has no key derivation"))?;
        // A binding this build does not know is told before any memory is spent.
        binding_of(&slot.binding)?;
        let password_key = kdf.derive(password)?;
        match open_slot(&self.header.id, slot, &password_key) {
            Ok(bytes) => SecretKey::from_bytes(&bytes)
                .ok_or_else(|| corrupt("the data key is not 32 bytes")),
            Err(VaultError::Corrupt(_)) => Err(VaultError::WrongPassword),
            Err(e) => Err(e),
        }
    }

    /// The data key, opened with a device key: the slot it opens is told with it. `WrongKey` when
    /// no device slot opens (the vault was re-created, the slot removed, the key is another's).
    pub fn data_key_with_device(
        &self,
        device_key: &SecretKey,
    ) -> Result<(SecretKey, String), VaultError> {
        for slot in self.header.device_slots() {
            if let Ok(bytes) = open_slot(&self.header.id, slot, device_key) {
                if let Some(key) = SecretKey::from_bytes(&bytes) {
                    return Ok((key, slot.id.clone()));
                }
            }
        }
        Err(VaultError::WrongKey)
    }

    /// The database image, opened with the data key. `Corrupt` when the tag does not verify: a key
    /// that came out of one of the file's own slots is the right one, so the body is damaged or
    /// was changed.
    pub fn open_image(&self, data_key: &SecretKey) -> Result<Zeroizing<Vec<u8>>, VaultError> {
        let alg = alg_for(binding_of(&self.header.body_binding)?)?;
        let nonce = azul_pim::data_uri::decode_base64(&self.header.nonce)
            .filter(|n| n.len() == alg.nonce_len())
            .ok_or_else(|| {
                corrupt(&format!(
                    "the body's nonce is not {} bytes of base64",
                    alg.nonce_len()
                ))
            })?;
        let aad = self.header.body_aad(&self.header.name)?;
        let image = open_bytes_with(alg, data_key, &nonce, &self.body, &aad)?;
        if image.len() as u64 != self.header.image_len {
            return Err(corrupt("the image is not the length the header says"));
        }
        Ok(image)
    }

    /// A new vault file: a fresh data key, the password slot, the body sealed over `image`.
    pub fn create(
        spec: &NewVault<'_>,
        image: &[u8],
        limits: &Limits,
    ) -> Result<(Container, SecretKey), VaultError> {
        let data_key = SecretKey::random()?;
        let slot = password_slot(spec.id, &data_key, spec.password, spec.kdf.clone(), spec.now)?;
        let header = Header {
            format: FORMAT.to_string(),
            version: VERSION,
            id: spec.id.to_string(),
            name: spec.name.to_string(),
            created: spec.now,
            revision: Revision {
                n: 0,
                id: random_hex(8)?,
                saved: spec.now,
            },
            schema: spec.schema,
            cipher: cipher_name(suite_alg()?).to_string(),
            nonce: String::new(),
            image_len: image.len() as u64,
            body_binding: BINDING.to_string(),
            slots: vec![slot],
        };
        let container = Container::seal_body(header, &data_key, spec.name, image, limits)?;
        Ok((container, data_key))
    }

    /// The same vault after a save: `image` sealed afresh under a new revision (a new nonce, the
    /// count up by one), the name `name`; the slots as they are. A body of the earlier container is
    /// sealed as this build's.
    pub fn reseal(
        &self,
        data_key: &SecretKey,
        name: &str,
        image: &[u8],
        schema: u32,
        now: u64,
        limits: &Limits,
    ) -> Result<Container, VaultError> {
        let mut header = self.header.clone();
        header.name = name.to_string();
        header.schema = schema;
        header.image_len = image.len() as u64;
        header.revision = Revision {
            n: self.header.revision.n.saturating_add(1),
            id: random_hex(8)?,
            saved: now,
        };
        Container::seal_body(header, data_key, name, image, limits)
    }

    fn seal_body(
        mut header: Header,
        data_key: &SecretKey,
        name: &str,
        image: &[u8],
        limits: &Limits,
    ) -> Result<Container, VaultError> {
        if image.len() as u64 > limits.max_image {
            return Err(VaultError::Unsupported(format!(
                "the vault is {} bytes, more than the limit of {} bytes for its database",
                image.len(),
                limits.max_image
            )));
        }
        let alg = suite_alg()?;
        header.version = VERSION;
        header.cipher = cipher_name(alg).to_string();
        header.body_binding = BINDING.to_string();
        let aad = header.body_aad(name)?;
        let (nonce, body) = seal_bytes_with(alg, data_key, image, &aad)?;
        header.nonce = azul_pim::data_uri::encode_base64(&nonce);
        Ok(Container { header, body })
    }

    /// The file after a new master password: the same data key sealed under `kdf` (a fresh salt)
    /// and `new_password`; the body copied as it was. A device slot stays valid.
    pub fn rewrap_password(
        &self,
        data_key: &SecretKey,
        new_password: &str,
        kdf: KdfParams,
        now: u64,
    ) -> Result<Container, VaultError> {
        let slot = password_slot(&self.header.id, data_key, new_password, kdf, now)?;
        let mut next = self.clone();
        next.header.slots.retain(|s| s.kind != SlotKind::Password);
        next.header.slots.insert(0, slot);
        Ok(next)
    }

    /// The file after an unlock with the master password, when the password slot or the body is
    /// bound as an earlier build bound it: a new password slot under `kdf`, and the body sealed as
    /// this build seals it. The device slots stay. `None` when there is nothing this unlock can
    /// make new.
    pub fn upgraded_by_password(
        &self,
        data_key: &SecretKey,
        password: &str,
        kdf: KdfParams,
        now: u64,
        limits: &Limits,
    ) -> Result<Option<Container>, VaultError> {
        let slot_stale = self.header.password_slot_stale();
        let body_stale = self.header.body_binding != BINDING;
        if !slot_stale && !body_stale {
            return Ok(None);
        }
        let image = if body_stale {
            Some(self.open_image(data_key)?)
        } else {
            None
        };
        let mut next = if slot_stale {
            self.rewrap_password(data_key, password, kdf, now)?
        } else {
            self.clone()
        };
        if let Some(image) = image {
            next = next.reseal(
                data_key,
                &self.header.name,
                &image,
                self.header.schema,
                now,
                limits,
            )?;
        }
        Ok(Some(next))
    }

    /// The file after an unlock with a device key, when that device's slot or the body is bound as
    /// an earlier build bound it: the slot sealed anew under the same device key, and the body
    /// sealed as this build seals it. `None` when there is nothing to make new. The password slot
    /// stays: only the master password makes it new.
    pub fn upgraded_by_device(
        &self,
        data_key: &SecretKey,
        device_key: &SecretKey,
        now: u64,
        limits: &Limits,
    ) -> Result<Option<Container>, VaultError> {
        let (opened, slot_id) = self.data_key_with_device(device_key)?;
        if opened != *data_key {
            return Err(VaultError::WrongKey);
        }
        let stale_slot = self
            .header
            .device_slots()
            .any(|s| s.id == slot_id && s.binding != BINDING);
        let stale_body = self.header.body_binding != BINDING;
        if !stale_slot && !stale_body {
            return Ok(None);
        }
        let mut next = self.clone();
        if stale_slot {
            for slot in next
                .header
                .slots
                .iter_mut()
                .filter(|s| s.kind == SlotKind::Device && s.id == slot_id)
            {
                slot.binding = BINDING.to_string();
                slot.changed = now;
                slot.key = empty_sealed()?;
                let sealed = seal_slot(&self.header.id, slot, device_key, data_key)?;
                slot.key = sealed;
            }
        }
        if stale_body {
            let image = self.open_image(data_key)?;
            next = next.reseal(data_key, &self.header.name, &image, self.header.schema, now, limits)?;
        }
        Ok(Some(next))
    }

    /// The file with one more device that opens it: a new device slot and the device key to keep
    /// in the system keychain. `label` is the name the user reads ("Pixel 8"). More than
    /// [`Limits::max_slots`] slots is refused (the oldest device is to be removed first).
    pub fn add_device(
        &self,
        data_key: &SecretKey,
        label: &str,
        now: u64,
        limits: &Limits,
    ) -> Result<(Container, DeviceKey), VaultError> {
        if self.header.slots.len() >= limits.max_slots {
            return Err(VaultError::Unsupported(format!(
                "the vault already has {} key slots, the most it may have",
                limits.max_slots
            )));
        }
        let device_key = SecretKey::random()?;
        let mut slot = Slot {
            kind: SlotKind::Device,
            id: random_hex(8)?,
            binding: BINDING.to_string(),
            label: quoted(label.trim(), 64),
            created: now,
            changed: now,
            kdf: None,
            key: empty_sealed()?,
        };
        slot.key = seal_slot(&self.header.id, &slot, &device_key, data_key)?;
        let mut next = self.clone();
        let slot_id = slot.id.clone();
        next.header.slots.push(slot);
        Ok((
            next,
            DeviceKey {
                slot_id,
                key: device_key,
            },
        ))
    }

    /// The file without the device slot `slot_id` (nothing to decrypt: the device keeps a key
    /// that opens nothing).
    #[must_use]
    pub fn remove_device(&self, slot_id: &str) -> Container {
        let mut next = self.clone();
        next.header
            .slots
            .retain(|s| !(s.kind == SlotKind::Device && s.id == slot_id));
        next
    }

    /// A new data key: the body is opened with `old_key` and sealed again under a fresh key, the
    /// password slot is made anew (`password`, `kdf`), every device slot is dropped. For a vault
    /// whose data key may have been seen (a lost device): the devices turn their unlock on again.
    pub fn rekey(
        &self,
        old_key: &SecretKey,
        password: &str,
        kdf: KdfParams,
        now: u64,
        limits: &Limits,
    ) -> Result<(Container, SecretKey), VaultError> {
        let image = self.open_image(old_key)?;
        let new_key = SecretKey::random()?;
        let slot = password_slot(&self.header.id, &new_key, password, kdf, now)?;
        let mut header = self.header.clone();
        header.slots = vec![slot];
        header.revision = Revision {
            n: self.header.revision.n.saturating_add(1),
            id: random_hex(8)?,
            saved: now,
        };
        let container = Container::seal_body(header, &new_key, &self.header.name, &image, limits)?;
        Ok((container, new_key))
    }
}

/// The password slot that seals `data_key` under the key of `password`.
fn password_slot(
    vault_id: &str,
    data_key: &SecretKey,
    password: &str,
    kdf: KdfParams,
    now: u64,
) -> Result<Slot, VaultError> {
    let mut slot = Slot {
        kind: SlotKind::Password,
        id: PASSWORD_SLOT.to_string(),
        binding: BINDING.to_string(),
        label: String::new(),
        created: now,
        changed: now,
        kdf: Some(kdf),
        key: empty_sealed()?,
    };
    let password_key = match &slot.kdf {
        Some(kdf) => kdf.derive(password)?,
        None => return Err(corrupt("a password slot needs a key derivation")),
    };
    slot.key = seal_slot(vault_id, &slot, &password_key, data_key)?;
    Ok(slot)
}

impl Header {
    /// Whether the header is one this build can use: the format, the version, plain sizes for every
    /// text, the slots, the lengths that must agree. Run on every parsed header.
    fn check(&self, limits: &Limits, body_len: u64) -> Result<(), VaultError> {
        if self.format != FORMAT {
            return Err(VaultError::Unsupported(format!(
                "the format \"{}\" is not an AzPasswordManager vault",
                quoted(&self.format, 32)
            )));
        }
        if self.version != VERSION {
            return Err(VaultError::Unsupported(format!(
                "vault version {} (this AzPasswordManager reads version {VERSION}; a newer one wrote it)",
                self.version
            )));
        }
        if self.cipher != cipher_name(suite_alg()?) {
            return Err(VaultError::Unsupported(format!(
                "the cipher \"{}\" is not the one of the suite of the file",
                quoted(&self.cipher, 32)
            )));
        }
        if !matches!(self.body_binding.as_str(), BINDING | BINDING_V1) {
            return Err(VaultError::Unsupported(format!(
                "a body bound as \"{}\"",
                quoted(&self.body_binding, 32)
            )));
        }
        let id_ok = !self.id.is_empty()
            && self.id.len() <= 64
            && self
                .id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !id_ok {
            return Err(corrupt("the vault id is not a plain name"));
        }
        if self.name.chars().count() > limits.max_name || self.name.contains('\0') {
            return Err(VaultError::Unsupported(format!(
                "the vault's name is longer than {} characters",
                limits.max_name
            )));
        }
        if self.image_len > limits.max_image {
            return Err(VaultError::Unsupported(format!(
                "the database is {} bytes, more than the limit of {} bytes",
                self.image_len, limits.max_image
            )));
        }
        if self.image_len.checked_add(TAG_LEN) != Some(body_len) {
            return Err(corrupt("the body is not the length the header says"));
        }
        if self.slots.is_empty() || self.slots.len() > limits.max_slots {
            return Err(VaultError::Unsupported(format!(
                "{} key slots (from 1 to {})",
                self.slots.len(),
                limits.max_slots
            )));
        }
        let mut passwords = 0;
        for slot in &self.slots {
            if slot.id.is_empty() || slot.id.len() > 64 || slot.label.chars().count() > 128 {
                return Err(corrupt("a key slot's id or label is out of bounds"));
            }
            if slot.kind == SlotKind::Password {
                passwords += 1;
                match &slot.kdf {
                    Some(kdf) => kdf.check()?,
                    None => return Err(corrupt("a password slot has no key derivation")),
                }
            }
        }
        if passwords > 1 {
            return Err(corrupt("more than one password slot"));
        }
        Ok(())
    }
}

/// What a vault file is assembled from when its slots exist already (the upgrade of the earlier
/// file, a merge of two copies).
pub struct Assembly<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub created: u64,
    pub slots: Vec<Slot>,
    pub schema: u32,
    /// Seconds since 1970.
    pub now: u64,
    /// The revision count the file starts at.
    pub revision: u64,
}

impl Container {
    /// A vault file of `slots` that open to `data_key`, the body sealed over `image`.
    pub fn assemble(
        spec: Assembly<'_>,
        data_key: &SecretKey,
        image: &[u8],
        limits: &Limits,
    ) -> Result<Container, VaultError> {
        let header = Header {
            format: FORMAT.to_string(),
            version: VERSION,
            id: spec.id.to_string(),
            name: spec.name.to_string(),
            created: spec.created,
            revision: Revision {
                n: spec.revision,
                id: random_hex(8)?,
                saved: spec.now,
            },
            schema: spec.schema,
            cipher: cipher_name(suite_alg()?).to_string(),
            nonce: String::new(),
            image_len: image.len() as u64,
            body_binding: BINDING.to_string(),
            slots: spec.slots,
        };
        Container::seal_body(header, data_key, spec.name, image, limits)
    }

    /// This file's slots and `other`'s as one list, for a merge of two copies of one vault: the
    /// password slot that changed last, and every device slot of either (the later `changed` of an
    /// id).
    #[must_use]
    pub fn merged_slots(&self, other: &Container) -> Vec<Slot> {
        let mut out: Vec<Slot> = Vec::new();
        for slot in self.header.slots.iter().chain(other.header.slots.iter()) {
            match out
                .iter_mut()
                .find(|s| s.kind == slot.kind && s.id == slot.id)
            {
                Some(known) => {
                    if (slot.changed, &slot.key.sealed) > (known.changed, &known.key.sealed) {
                        *known = slot.clone();
                    }
                }
                None => out.push(slot.clone()),
            }
        }
        out
    }
}
