//! The vault file as the app uses it: bytes in, bytes out, no drive and no window. The caller reads
//! the file (through a `Drive`), calls one of these, and writes the bytes it gets back (a `Drive`
//! writes a file whole and atomically: the old file or the new one is on disk, never half).
//!
//! What a call holds is a [`FileState`]: the facts about the file as this device last saw it (the
//! header, the data key, the file's fingerprint and the digest of every item). It holds no content.
//! A save therefore starts from the file on disk, not from a copy kept open:
//!
//! 1. read the file, open it with the data key (no password, no Argon2id: a save costs the AEAD and
//!    the database, a few milliseconds);
//! 2. when the file is not the one this device read or wrote last (its fingerprint differs: another
//!    device's save came in through the sync) the two copies are merged ([`crate::merge`]) and the
//!    merged vault is handed back for the window to show;
//! 3. only the items whose digest changed are written; the image is sealed under a new revision;
//! 4. the new image is opened again and read before the file is handed back: a save that would
//!    leave a vault that does not read back fails instead of replacing a good file.
//!
//! Slots (password, devices) are the file's: a save keeps the ones on disk, so a master password
//! changed on another device is not undone by this device's save.

use std::collections::BTreeMap;

use zeroize::Zeroizing;

use crate::container::{self, Assembly, Container, DeviceKey, Header, Limits, NewVault};
use crate::crypto::{KdfParams, SecretKey, VaultError};
use crate::db::{self, VaultData, WriteStats};
use crate::engine::{MemDb, SqlEngine};
use crate::merge::{self, MergeReport};
use crate::model::Vault;
use crate::schema::{self, SCHEMA_VERSION};

/// How a vault file is opened.
pub enum Unlock<'a> {
    /// The master password (Argon2id runs).
    Password(&'a str),
    /// This device's key from the system keychain.
    Device(&'a SecretKey),
    /// The data key itself.
    DataKey(&'a SecretKey),
}

/// What a device knows about a vault file it has open. Holds the data key: never printed.
#[derive(Clone)]
pub struct FileState {
    pub id: String,
    pub name: String,
    /// The header as this device last read or wrote it.
    pub header: Header,
    pub data_key: SecretKey,
    /// [`container::fingerprint`] of the file this state came from.
    pub fingerprint: String,
    /// Item id to digest, as of the last read or write.
    pub baseline: BTreeMap<String, String>,
}

impl std::fmt::Debug for FileState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileState")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("revision", &self.header.revision.n)
            .field("items", &self.baseline.len())
            .finish()
    }
}

/// What a [`save`] gives back.
pub struct Saved {
    /// The file to write.
    pub bytes: Vec<u8>,
    pub state: FileState,
    /// The vault after a merge with a copy that changed on disk, when it changed (else `None`).
    pub merged: Option<Vault>,
    pub report: MergeReport,
    pub stats: WriteStats,
}

fn baseline_of(vault: &Vault) -> BTreeMap<String, String> {
    vault
        .items
        .iter()
        .map(|i| (i.id.clone(), db::item_digest(i)))
        .collect()
}

/// The container of `bytes`, its database and the vault in it.
fn open_database(
    container: &Container,
    key: &SecretKey,
) -> Result<(MemDb, VaultData), VaultError> {
    let image = container.open_image(key)?;
    let database = MemDb::from_image(&image)
        .map_err(|e| VaultError::Corrupt(e.to_string()))?;
    schema::version(&database)?;
    let data = db::read(&database)?;
    Ok((database, data))
}

pub(crate) fn state_of(container: &Container, key: SecretKey, bytes: &[u8], vault: &Vault) -> FileState {
    FileState {
        id: container.header.id.clone(),
        name: container.header.name.clone(),
        header: container.header.clone(),
        data_key: key,
        fingerprint: container::fingerprint(bytes),
        baseline: baseline_of(vault),
    }
}

/// What a new vault file is made from.
pub struct CreateSpec<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub password: &'a str,
    pub kdf: KdfParams,
    /// Seconds since 1970.
    pub now: u64,
}

/// Before an Argon2id run for `kdf`: the cost is inside the caps, and then the device has the
/// memory. A cost over the caps is refused with the limit named, and no memory is asked for it. A
/// device that is short is told what is needed. Nothing was derived and nothing is written.
fn before_derivation(kdf: &KdfParams, limits: &Limits) -> Result<(), VaultError> {
    kdf.check()?;
    limits.free_memory.require(kdf.memory_kib)
}

/// A new vault file for `vault` (its id and name are the spec's).
pub fn create(
    spec: CreateSpec<'_>,
    vault: &Vault,
    limits: &Limits,
) -> Result<(Vec<u8>, FileState), VaultError> {
    before_derivation(&spec.kdf, limits)?;
    let mut vault = vault.clone();
    vault.id = spec.id.to_string();
    vault.name = spec.name.to_string();
    db::normalize(&mut vault);
    let database = MemDb::empty().map_err(|e| VaultError::Corrupt(e.to_string()))?;
    let data = VaultData {
        vault: vault.clone(),
        ..VaultData::default()
    };
    db::create(&database, &data, spec.now)?;
    let image = Zeroizing::new(
        database
            .image()
            .map_err(|e| VaultError::Corrupt(e.to_string()))?,
    );
    let (container, key) = Container::create(
        &NewVault {
            id: spec.id,
            name: spec.name,
            password: spec.password,
            kdf: spec.kdf,
            schema: SCHEMA_VERSION,
            now: spec.now,
        },
        &image,
        limits,
    )?;
    let bytes = container.to_bytes();
    verify(&bytes, &key, &vault, limits)?;
    let state = state_of(&container, key, &bytes, &vault);
    Ok((bytes, state))
}

/// Opens the vault file `bytes`; the state and the vault in it. `WrongPassword`, `WrongKey`,
/// `Corrupt` and `Unsupported` say why not. `NotEnoughMemory` says that the device has less free
/// memory than the password slot asks for: nothing was derived, and the person can try again.
pub fn unlock(
    bytes: &[u8],
    how: Unlock<'_>,
    limits: &Limits,
) -> Result<(FileState, Vault), VaultError> {
    let container = Container::parse(bytes, limits)?;
    let key = match how {
        Unlock::Password(password) => {
            if let Some(kdf) = container.header.password_kdf() {
                before_derivation(kdf, limits)?;
            }
            container.data_key_with_password(password)?
        }
        Unlock::Device(device_key) => container.data_key_with_device(device_key)?.0,
        Unlock::DataKey(key) => key.clone(),
    };
    let (_, data) = match open_database(&container, &key) {
        Ok(opened) => opened,
        // A data key that is not this vault's: the tag does not verify.
        Err(VaultError::Corrupt(_)) if matches!(how, Unlock::DataKey(_)) => {
            return Err(VaultError::WrongKey)
        }
        Err(e) => return Err(e),
    };
    let mut vault = data.vault;
    vault.id = container.header.id.clone();
    vault.name = container.header.name.clone();
    let state = state_of(&container, key, bytes, &vault);
    Ok((state, vault))
}

/// Reads `bytes` back with `key` and checks it holds `vault`: the guard a save passes before its
/// file replaces the old one.
pub(crate) fn verify(bytes: &[u8], key: &SecretKey, vault: &Vault, limits: &Limits) -> Result<(), VaultError> {
    let container = Container::parse(bytes, limits)?;
    let (_, data) = open_database(&container, key)?;
    let same = data.vault.items.len() == vault.items.len()
        && vault
            .items
            .iter()
            .all(|i| data.vault.get(&i.id).is_some_and(|j| j == i));
    if same {
        Ok(())
    } else {
        Err(VaultError::Corrupt(
            "the saved vault does not read back as it was written; the file was not replaced"
                .to_string(),
        ))
    }
}

/// Saves `vault`. `disk` is the file as it is now (`None`: it is gone, and the header this device
/// knows makes a new one). See the module's text for what happens.
pub fn save(
    disk: Option<&[u8]>,
    state: &FileState,
    vault: &Vault,
    now: u64,
    limits: &Limits,
) -> Result<Saved, VaultError> {
    let mut vault = vault.clone();
    vault.id = state.id.clone();
    db::normalize(&mut vault);
    let (container, database, remote, changed_on_disk) = match disk {
        Some(bytes) => {
            let container = Container::parse(bytes, limits)?;
            if container.header.id != state.id {
                return Err(VaultError::Unsupported(
                    "the file at this place is another vault now".to_string(),
                ));
            }
            let (database, remote) = open_database(&container, &state.data_key).map_err(|e| match e {
                VaultError::Corrupt(_) => VaultError::Corrupt(
                    "the file on disk does not open with this device's key (damaged, or its key was \
                     renewed on another device); the vault was not saved"
                        .to_string(),
                ),
                e => e,
            })?;
            let changed = container::fingerprint(bytes) != state.fingerprint;
            (container, database, remote, changed)
        }
        None => {
            // The file is gone: start a database again from this device's header and vault.
            let database = MemDb::empty().map_err(|e| VaultError::Corrupt(e.to_string()))?;
            let empty = VaultData {
                vault: Vault {
                    id: state.id.clone(),
                    name: vault.name.clone(),
                    created: vault.created,
                    modified: vault.modified,
                    items: Vec::new(),
                },
                ..VaultData::default()
            };
            db::create(&database, &empty, now)?;
            let container = Container {
                header: state.header.clone(),
                body: Vec::new(),
            };
            (container, database, empty, false)
        }
    };
    let found = schema::version(&database)?;
    if found < SCHEMA_VERSION {
        schema::upgrade(&database, found)?;
    }

    // What this side deleted since it last read: the tombstones the other side lacks.
    let mut deleted = remote.deleted.clone();
    for id in state.baseline.keys() {
        if vault.get(id).is_none() {
            deleted.entry(id.clone()).or_insert(now);
        }
    }
    let local = VaultData {
        vault: vault.clone(),
        deleted,
        versions: remote.versions.clone(),
        settings: remote.settings.clone(),
    };
    let (data, report) = if changed_on_disk {
        merge::merge(local, remote)
    } else {
        (local, MergeReport::default())
    };
    let stats = db::write(&database, &data, now)?;
    let image = Zeroizing::new(
        database
            .image()
            .map_err(|e| VaultError::Corrupt(e.to_string()))?,
    );
    let name = data.vault.name.trim().to_string();
    let sealed = container.reseal(&state.data_key, &name, &image, SCHEMA_VERSION, now, limits)?;
    let bytes = sealed.to_bytes();
    verify(&bytes, &state.data_key, &data.vault, limits)?;
    let merged = report.changed().then(|| data.vault.clone());
    let next = state_of(&sealed, state.data_key.clone(), &bytes, &data.vault);
    Ok(Saved {
        bytes,
        state: next,
        merged,
        report,
        stats,
    })
}

/// Runs `edit` on the vault's database (an attachment, a setting) and seals the result under a new
/// revision. The vault's items are not touched; the state keeps its baseline.
pub fn edit_database<T>(
    disk: &[u8],
    state: &FileState,
    now: u64,
    limits: &Limits,
    edit: impl FnOnce(&dyn SqlEngine) -> Result<T, VaultError>,
) -> Result<(Vec<u8>, FileState, T), VaultError> {
    let container = Container::parse(disk, limits)?;
    let (database, _) = open_database(&container, &state.data_key)?;
    let found = schema::version(&database)?;
    if found < SCHEMA_VERSION {
        schema::upgrade(&database, found)?;
    }
    let out = edit(&database)?;
    let image = Zeroizing::new(
        database
            .image()
            .map_err(|e| VaultError::Corrupt(e.to_string()))?,
    );
    let sealed = container.reseal(
        &state.data_key,
        &container.header.name,
        &image,
        SCHEMA_VERSION,
        now,
        limits,
    )?;
    let bytes = sealed.to_bytes();
    let mut next = state.clone();
    next.header = sealed.header.clone();
    if container::fingerprint(disk) == state.fingerprint {
        next.fingerprint = container::fingerprint(&bytes);
    }
    Ok((bytes, next, out))
}

/// The state after a change of the file's header alone: the new fingerprint is only trusted when
/// the file was the one this device knew (otherwise the next save merges).
fn after_header_edit(
    disk: &[u8],
    state: &FileState,
    container: &Container,
    bytes: &[u8],
    key: SecretKey,
) -> FileState {
    let mut next = state.clone();
    next.header = container.header.clone();
    next.data_key = key;
    if container::fingerprint(disk) == state.fingerprint {
        next.fingerprint = container::fingerprint(bytes);
    }
    next
}

/// The file with a new master password. The body is copied as it is; nothing is re-encrypted.
pub fn change_password(
    disk: &[u8],
    state: &FileState,
    new_password: &str,
    kdf: KdfParams,
    now: u64,
    limits: &Limits,
) -> Result<(Vec<u8>, FileState), VaultError> {
    before_derivation(&kdf, limits)?;
    let container = Container::parse(disk, limits)?;
    // The key must open this file: a wrong one would seal a slot that opens nothing.
    container.open_image(&state.data_key)?;
    let next = container.rewrap_password(&state.data_key, new_password, kdf, now)?;
    let bytes = next.to_bytes();
    let new_state = after_header_edit(disk, state, &next, &bytes, state.data_key.clone());
    Ok((bytes, new_state))
}

/// What opened the vault, for [`upgrade`].
pub enum UpgradeBy<'a> {
    /// The master password: the password slot may be made anew.
    Password(&'a str),
    /// This device's key: its own slot may be made anew.
    Device(&'a SecretKey),
}

/// The file with what an earlier build wrote made as this build writes it: the slot that was just
/// used to open the vault, and the body. `None` when there is nothing to make new. The result is
/// read back with the data key before it is handed out. The password's Argon2id runs once, for the
/// new slot; the check afterwards opens the body only.
pub fn upgrade(
    disk: &[u8],
    state: &FileState,
    by: UpgradeBy<'_>,
    kdf: KdfParams,
    now: u64,
    limits: &Limits,
) -> Result<Option<(Vec<u8>, FileState)>, VaultError> {
    let container = Container::parse(disk, limits)?;
    let next = match by {
        UpgradeBy::Password(password) => {
            if container.header.password_slot_stale() {
                before_derivation(&kdf, limits)?;
            }
            container.upgraded_by_password(&state.data_key, password, kdf, now, limits)?
        }
        UpgradeBy::Device(device_key) => {
            container.upgraded_by_device(&state.data_key, device_key, now, limits)?
        }
    };
    let Some(next) = next else {
        return Ok(None);
    };
    let bytes = next.to_bytes();
    let reread = Container::parse(&bytes, limits)?;
    if let UpgradeBy::Device(device_key) = by {
        if reread.data_key_with_device(device_key)?.0 != state.data_key {
            return Err(VaultError::WrongKey);
        }
    }
    reread.open_image(&state.data_key)?;
    let new_state = after_header_edit(disk, state, &reread, &bytes, state.data_key.clone());
    Ok(Some((bytes, new_state)))
}

/// The file with a new device slot, and the device key to keep in the keychain.
pub fn add_device(
    disk: &[u8],
    state: &FileState,
    label: &str,
    now: u64,
    limits: &Limits,
) -> Result<(Vec<u8>, FileState, DeviceKey), VaultError> {
    let container = Container::parse(disk, limits)?;
    container.open_image(&state.data_key)?;
    let (next, device) = container.add_device(&state.data_key, label, now, limits)?;
    let bytes = next.to_bytes();
    let new_state = after_header_edit(disk, state, &next, &bytes, state.data_key.clone());
    Ok((bytes, new_state, device))
}

/// The file without the device slot `slot_id`.
pub fn remove_device(
    disk: &[u8],
    state: &FileState,
    slot_id: &str,
    limits: &Limits,
) -> Result<(Vec<u8>, FileState), VaultError> {
    let container = Container::parse(disk, limits)?;
    let next = container.remove_device(slot_id);
    let bytes = next.to_bytes();
    let new_state = after_header_edit(disk, state, &next, &bytes, state.data_key.clone());
    Ok((bytes, new_state))
}

/// A new data key (every device slot goes): for a vault whose data key may have been seen.
pub fn rekey(
    disk: &[u8],
    state: &FileState,
    password: &str,
    kdf: KdfParams,
    now: u64,
    limits: &Limits,
) -> Result<(Vec<u8>, FileState), VaultError> {
    before_derivation(&kdf, limits)?;
    let container = Container::parse(disk, limits)?;
    let (next, key) = container.rekey(&state.data_key, password, kdf, now, limits)?;
    let bytes = next.to_bytes();
    let new_state = after_header_edit(disk, state, &next, &bytes, key);
    Ok((bytes, new_state))
}

/// Merges another copy of the same vault into `disk` (a "conflicted copy" a sync tool left next to
/// the file): both are opened with the data key, merged, written as one file whose slots are the
/// two files' slots merged; the merged vault and the state of the new file come back with it.
/// Meant for a moment when no edit is pending (the unlock). `Unsupported` when the copy is another
/// vault, `WrongKey` when its data key is not this one's (a copy from before a [`rekey`]: left
/// alone).
pub fn merge_copy(
    disk: &[u8],
    copy: &[u8],
    state: &FileState,
    now: u64,
    limits: &Limits,
) -> Result<(Vec<u8>, FileState, MergeReport, Vault), VaultError> {
    let main = Container::parse(disk, limits)?;
    let other = Container::parse(copy, limits)?;
    if main.header.id != other.header.id {
        return Err(VaultError::Unsupported(
            "the copy is another vault".to_string(),
        ));
    }
    let (database, local) = open_database(&main, &state.data_key)?;
    let (other_db, remote) = open_database(&other, &state.data_key).map_err(|e| match e {
        VaultError::Corrupt(_) => VaultError::WrongKey,
        e => e,
    })?;
    let (data, report) = merge::merge(local, remote);
    db::write(&database, &data, now)?;
    db::merge_attachments(&database, &other_db)?;
    let image = Zeroizing::new(
        database
            .image()
            .map_err(|e| VaultError::Corrupt(e.to_string()))?,
    );
    let slots = main.merged_slots(&other);
    let sealed = Container::assemble(
        Assembly {
            id: &main.header.id,
            name: &data.vault.name,
            created: main.header.created.min(other.header.created),
            slots,
            schema: SCHEMA_VERSION,
            now,
            revision: main
                .header
                .revision
                .n
                .max(other.header.revision.n)
                .saturating_add(1),
        },
        &state.data_key,
        &image,
        limits,
    )?;
    let bytes = sealed.to_bytes();
    verify(&bytes, &state.data_key, &data.vault, limits)?;
    // For a moment when no edit is pending (the unlock): the window shows the merged vault.
    let next = state_of(&sealed, state.data_key.clone(), &bytes, &data.vault);
    Ok((bytes, next, report, data.vault))
}
