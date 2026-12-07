//! The vault file: `keys/vaults/<vault-uuid>.azvault`, ONE file that holds ONE SQLite database,
//! encrypted at rest. The database is whole inside the file (its image, as `sqlite3_serialize`
//! would make it); the file is not an SQLite file itself, so no page of it can be swapped, rolled
//! back or read apart from the rest, and there is no second file (no journal, no WAL) for a sync
//! to catch half written.
//!
//! ```text
//! offset  bytes   what
//! 0       8       magic "AZVAULT\0"
//! 8       2       format version, little endian (1)
//! 10      2       flags, 0
//! 12      4       header length H, little endian (at most `Limits::max_header`)
//! 16      H       the header: JSON, readable (the unlock screen lists vaults by name)
//! 16+H    8       body length B, little endian (the image length + 16)
//! 24+H    B       the body: XChaCha20-Poly1305 over the database image, nonce in the header
//! ```
//!
//! The header holds the vault's id and name, the revision, the cipher and nonce of the body and the
//! KEY SLOTS. One random DATA KEY (256 bits) seals the body. A slot seals the data key under
//! another key:
//! - the `password` slot: the key is Argon2id of the master password, with the cost and the salt
//!   stored in the slot (a lowered cost or a swapped salt does not open);
//! - a `device` slot per device that unlocks without the password: the key is a random DEVICE KEY
//!   that only the system keychain of that device holds (Keychain, Android Keystore, Credential
//!   Manager, Secret Service), behind Touch ID, Face ID, Windows Hello or the system's unlock where
//!   the system offers it. The file holds nothing that opens it without the password or that key.
//!
//! A new master password seals the same data key under a new salt: the body is copied byte for byte,
//! nothing is re-encrypted ([`Container::rewrap_password`]). A lost master password cannot be
//! recovered: there is no other slot. A new data key ([`Container::rekey`]) drops every device slot.
//!
//! What the AEAD authenticates besides the ciphertext: the body binds the format, the id, the name,
//! the revision, the schema version and the image length; each slot binds its kind, id, dates and,
//! for the password slot, every KDF parameter. The slots are not part of the body's data, so
//! changing one needs no re-encryption; a changed byte anywhere else makes the open fail. What no
//! tag covers: a slot's `label` (a name for the user to read) and the order of the slots.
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

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::crypto::{
    self, open_bytes, random_hex, seal_bytes, KdfParams, Sealed, SecretKey, VaultError, NONCE_LEN,
};

/// The first bytes of every vault file.
pub static MAGIC: [u8; 8] = *b"AZVAULT\0";
/// The `format` of the header.
pub const FORMAT: &str = "azvault";
/// The container version this build writes and reads.
pub const VERSION: u32 = 1;
/// The vault file's suffix.
pub const SUFFIX: &str = ".azvault";
/// The cipher of the body and the slots.
pub const CIPHER: &str = "xchacha20poly1305";
/// The tag of XChaCha20-Poly1305.
pub const TAG_LEN: u64 = 16;
/// The id of the one password slot.
pub const PASSWORD_SLOT: &str = "password";
/// How a slot's associated data is built: this build's.
pub const BINDING: &str = "azvault-1";
/// How the password slot of the earlier JSON vault file was bound (carried over by the upgrade).
pub const LEGACY_BINDING: &str = "azkeys-1";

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

/// One way to open the vault: the data key sealed under another key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slot {
    pub kind: SlotKind,
    /// [`PASSWORD_SLOT`], or 16 random hex characters for a device.
    pub id: String,
    /// How the associated data is built ([`BINDING`] or [`LEGACY_BINDING`]).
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

    /// Whether the master password's Argon2id cost is below what this build gives a new vault
    /// (an older or a weaker file): the unlock screen can offer a stronger one.
    #[must_use]
    pub fn kdf_is_weak(&self) -> bool {
        self.password_kdf().is_some_and(|k| {
            k.memory_kib < KdfParams::DEFAULT_MEMORY_KIB
                || k.iterations < KdfParams::DEFAULT_ITERATIONS
        })
    }

    fn body_aad(&self, name: &str) -> Vec<u8> {
        format!(
            "{FORMAT}/{VERSION}/body/{}/{name}/{}/{}/{}/{}",
            self.id, self.revision.n, self.revision.id, self.schema, self.image_len
        )
        .into_bytes()
    }
}

/// The associated data of a slot: what binds it to its vault, its kind and its dates.
fn slot_aad(vault_id: &str, slot: &Slot) -> Result<Vec<u8>, VaultError> {
    if slot.binding == LEGACY_BINDING {
        return match (&slot.kind, &slot.kdf) {
            (SlotKind::Password, Some(kdf)) => Ok(kdf.key_aad(vault_id)),
            _ => Err(VaultError::Corrupt(
                "a slot of the earlier kind that is no password slot".to_string(),
            )),
        };
    }
    if slot.binding != BINDING {
        return Err(VaultError::Unsupported(format!(
            "a key slot bound as \"{}\"",
            slot.binding.chars().take(32).collect::<String>()
        )));
    }
    let kdf = match &slot.kdf {
        Some(k) => format!(
            "{}/{}/{}/{}/{}/{}",
            k.algorithm, k.version, k.memory_kib, k.iterations, k.parallelism, k.salt
        ),
        None => String::new(),
    };
    Ok(format!(
        "{FORMAT}/{VERSION}/slot/{}/{vault_id}/{}/{}/{}/{kdf}",
        slot.kind.name(),
        slot.id,
        slot.created,
        slot.changed
    )
    .into_bytes())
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
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

impl Container {
    /// The header and the body's place in `bytes`, with every limit checked and nothing
    /// decrypted. `Unsupported` names what this build cannot read (another format, a newer
    /// version, a size past a limit); `Corrupt` says the file is not whole.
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
        if front[..8] != MAGIC {
            return Err(if front[0] == b'{' {
                VaultError::Unsupported(
                    "this is the earlier JSON vault file (.azkv): unlock it once to upgrade it"
                        .to_string(),
                )
            } else {
                corrupt("not a vault file")
            });
        }
        let version = u16::from_le_bytes([front[8], front[9]]);
        if u32::from(version) != VERSION {
            return Err(VaultError::Unsupported(format!(
                "vault file version {version} (this AzPasswordManager reads version {VERSION}; a newer one wrote it)"
            )));
        }
        let header_len = u32::from_le_bytes([front[12], front[13], front[14], front[15]]);
        if header_len > limits.max_header {
            return Err(VaultError::Unsupported(format!(
                "the header is {header_len} bytes, more than the limit of {} bytes",
                limits.max_header
            )));
        }
        let header_end = 16usize
            .checked_add(header_len as usize)
            .ok_or_else(|| corrupt("the header length is absurd"))?;
        let body_start = header_end + 8;
        let header_bytes = bytes
            .get(16..header_end)
            .ok_or_else(|| corrupt("the file ends inside the header"))?;
        let body_len_bytes = bytes
            .get(header_end..body_start)
            .and_then(|b| <[u8; 8]>::try_from(b).ok())
            .ok_or_else(|| corrupt("the file ends inside the header"))?;
        let header: Header = serde_json::from_slice(header_bytes)
            .map_err(|e| corrupt(&format!("the header is not readable (column {})", e.column())))?;
        let body = bytes
            .get(body_start..)
            .ok_or_else(|| corrupt("the file ends inside the header"))?;
        let body_len = u64::from_le_bytes(body_len_bytes);
        if body_len != body.len() as u64 {
            return Err(corrupt("the body is cut short or has bytes after it"));
        }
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

    /// The file's bytes.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let header = serde_json::to_vec(&self.header).unwrap_or_default();
        let mut out = Vec::with_capacity(24 + header.len() + self.body.len());
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&(VERSION as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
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
        let password_key = kdf.derive(password)?;
        let aad = slot_aad(&self.header.id, slot)?;
        match crypto::open(&password_key, &slot.key, &aad) {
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
            let Ok(aad) = slot_aad(&self.header.id, slot) else {
                continue;
            };
            if let Ok(bytes) = crypto::open(device_key, &slot.key, &aad) {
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
        let nonce = azul_pim::data_uri::decode_base64(&self.header.nonce)
            .filter(|n| n.len() == NONCE_LEN)
            .ok_or_else(|| corrupt("the body's nonce is not 24 bytes of base64"))?;
        let aad = self.header.body_aad(&self.header.name);
        let image = open_bytes(data_key, &nonce, &self.body, &aad)?;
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
            cipher: CIPHER.to_string(),
            nonce: String::new(),
            image_len: image.len() as u64,
            slots: vec![slot],
        };
        let container = Container::seal_body(header, &data_key, spec.name, image, limits)?;
        Ok((container, data_key))
    }

    /// The same vault after a save: `image` sealed afresh under a new revision (a new nonce, the
    /// count up by one), the name `name`; the slots as they are.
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
        let aad = header.body_aad(name);
        let (nonce, body) = seal_bytes(data_key, image, &aad)?;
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
            key: Sealed {
                cipher: CIPHER.to_string(),
                nonce: String::new(),
                sealed: String::new(),
            },
        };
        let aad = slot_aad(&self.header.id, &slot)?;
        slot.key = crypto::seal(&device_key, data_key.as_bytes(), &aad)?;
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
        key: Sealed {
            cipher: CIPHER.to_string(),
            nonce: String::new(),
            sealed: String::new(),
        },
    };
    let password_key = match &slot.kdf {
        Some(kdf) => kdf.derive(password)?,
        None => return Err(corrupt("a password slot needs a key derivation")),
    };
    let aad = slot_aad(vault_id, &slot)?;
    slot.key = crypto::seal(&password_key, data_key.as_bytes(), &aad)?;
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
        if self.cipher != CIPHER {
            return Err(VaultError::Unsupported(format!(
                "the cipher \"{}\" is not XChaCha20-Poly1305",
                quoted(&self.cipher, 32)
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
            cipher: CIPHER.to_string(),
            nonce: String::new(),
            image_len: image.len() as u64,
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
