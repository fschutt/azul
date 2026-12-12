//! AzPasswordManager's files in the data tree, laid out as the user's S3 bucket will be:
//!
//! - `keys/vaults/<vault-uuid>.azvault` - one encrypted vault file per vault: ONE SQLite database
//!   sealed in one container (`azpasswordcore::container`). This is the file AzDrive's folder sync
//!   carries between devices; the app writes only this one file there, atomically, and never a
//!   journal, a temporary or a plaintext copy next to it;
//! - `keys/vaults/<vault-uuid>.azkv.bak` - an earlier JSON vault file after its upgrade, kept until
//!   the user deletes it (no listing takes it for a vault);
//! - `keys/backups/<vault-uuid>.azvault` - the file as it was before the last save or password
//!   change;
//! - `keys/exports/audit-<date>.txt` - an exported audit report (no secrets);
//! - `keys/settings.json` - azlin-appkit's settings file (theme, mode, AzPasswordManager's values).
//!
//! The work on them - list, create, unlock (Argon2id: about a second), save, change the master
//! password, turn a device's unlock on or off - is [`run`] on a drive, called from an azul `Thread`
//! (`jobs.rs`), never from a callback; plain Rust, tested on a temporary folder.
//!
//! The app makes no network request: the drive is the data root's folder. When AzDrive is not
//! installed nothing here changes; the file stays on this computer and can be copied by hand.

use zeroize::Zeroizing;

use azul_storage::{Drive, DriveError, Limit};
use azpasswordcore::{
    container::{Container, Limits, SUFFIX},
    crypto::{Envelope, KdfParams, VaultError, SUFFIX as LEGACY_SUFFIX},
    file::{self, CreateSpec, FileState, Unlock, UpgradeBy},
    keychain::{device_key_name, DeviceSecret},
    memory::FreeMemory,
    migrate::{self, LegacyUnlock},
};

use crate::vault::Vault;

/// AzPasswordManager's folder in the data root. The vaults users have are here: the folder keeps
/// its name whatever the app is called.
pub const APP_FOLDER: &str = "keys";
/// The folder of the vault files (a listing prefix).
pub const VAULTS: &str = "keys/vaults/";

/// The key of a vault's file.
#[must_use]
pub fn file_key(vault_id: &str) -> String {
    format!("{VAULTS}{vault_id}{SUFFIX}")
}

/// The key of an earlier JSON vault file.
#[must_use]
pub fn legacy_file_key(vault_id: &str) -> String {
    format!("{VAULTS}{vault_id}{LEGACY_SUFFIX}")
}

/// Where an earlier JSON vault file is kept after its upgrade.
#[must_use]
pub fn legacy_backup_key(vault_id: &str) -> String {
    format!("{VAULTS}{vault_id}{LEGACY_SUFFIX}.bak")
}

/// The key of a vault file's backup (the file before the last save).
#[must_use]
pub fn backup_key(vault_id: &str) -> String {
    format!("{APP_FOLDER}/backups/{vault_id}{SUFFIX}")
}

/// The OS keyring entry that holds a vault's device key on this device. It keeps the app's earlier
/// name (AzKeys): a device unlock already in a keyring is found by it.
#[must_use]
pub fn keyring_name(vault_id: &str) -> String {
    device_key_name(vault_id)
}

/// The key of an exported audit report (`date` = `YYYY-MM-DD`).
#[must_use]
pub fn audit_key(date: &str) -> String {
    format!("{APP_FOLDER}/exports/audit-{date}.txt")
}

/// What a vault file may ask of this build (a setting can raise or lower it later; see
/// `Limits::clamped`).
fn limits() -> Limits {
    Limits::standard()
}

/// What this device can spend on a key derivation, and what the person chose to spend on a new
/// master-password slot. The unlock asks the free memory before Argon2id runs: a device that is short
/// is told the need, and nothing is derived or written.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    /// The memory of a new master-password slot, in MiB, as the person chose it.
    pub cost_mib: u32,
    /// The free memory of this device, asked before an Argon2id run.
    pub free: FreeMemory,
}

impl Budget {
    /// The memory of a new slot when the person chose nothing: 512 MiB.
    pub const DEFAULT_COST_MIB: u32 = 512;

    /// This device, with the cost the person chose.
    #[must_use]
    pub fn here(cost_mib: u32) -> Budget {
        Budget {
            cost_mib,
            free: FreeMemory::reading(crate::memory::free_kib),
        }
    }

    /// No reading of the memory: what the tests that do not test memory use.
    #[must_use]
    pub fn unread() -> Budget {
        Budget {
            cost_mib: Budget::DEFAULT_COST_MIB,
            free: FreeMemory::unknown(),
        }
    }

    /// The limits of a vault file on this device.
    fn limits(&self) -> Limits {
        Limits {
            free_memory: self.free,
            ..limits()
        }
    }
}

/// The limit a vault file's bytes are read under.
fn file_limit() -> Limit {
    Limit::new("a vault file", limits().max_file)
}

/// A vault file found in the folder, not opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultFile {
    pub key: String,
    pub id: String,
    pub name: String,
    /// An earlier JSON vault file: the first unlock upgrades it.
    pub legacy: bool,
}

impl VaultFile {
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// The vault files of a listing `(key, bytes)`, by name; a file that is no vault is a problem
/// (one sentence each). A vault file that is a copy of another (the same vault id: what a sync
/// tool leaves as a "conflicted copy") is not listed; the unlock of the vault merges it. An earlier
/// JSON vault file whose vault has a container is not listed either.
#[must_use]
pub fn read_listing(files: Vec<(String, Vec<u8>)>) -> (Vec<VaultFile>, Vec<String>) {
    let mut vaults: Vec<VaultFile> = Vec::new();
    let mut legacy: Vec<VaultFile> = Vec::new();
    let mut problems = Vec::new();
    for (key, bytes) in files {
        if key.ends_with(SUFFIX) {
            match Container::peek(&bytes, &limits()) {
                Ok(header) => {
                    let found = VaultFile {
                        key,
                        id: header.id,
                        name: header.name,
                        legacy: false,
                    };
                    match vaults.iter().position(|v| v.id == found.id) {
                        // The file named after the vault is the vault; the others are copies.
                        Some(at) if found.key == file_key(&found.id) => vaults[at] = found,
                        Some(_) => {}
                        None => vaults.push(found),
                    }
                }
                Err(e) => problems.push(format!("{key}: {e}")),
            }
        } else if key.ends_with(LEGACY_SUFFIX) {
            match Envelope::parse(&bytes) {
                Ok(envelope) => legacy.push(VaultFile {
                    key,
                    id: envelope.id,
                    name: envelope.name,
                    legacy: true,
                }),
                Err(e) => problems.push(format!("{key}: {e}")),
            }
        }
    }
    for old in legacy {
        if !vaults.iter().any(|v| v.id == old.id) {
            vaults.push(old);
        }
    }
    vaults.sort_by_cached_key(|v| (azul_pim::search::fold(v.name()), v.key.clone()));
    (vaults, problems)
}

/// Something to do with the vault files. Holds secrets: never printed.
pub enum Work {
    /// Every vault file's header.
    List,
    /// A new vault file for `vault`, sealed with `password` (`kdf`: the cost and salt; `None` =
    /// the default cost and a fresh salt).
    Create {
        vault: Vault,
        password: Zeroizing<String>,
        kdf: Option<KdfParams>,
    },
    /// Open the file at `key` with the master password (an earlier JSON file is upgraded).
    Unlock {
        key: String,
        password: Zeroizing<String>,
    },
    /// Open the file at `key` with what this device's keychain holds: a device key
    /// (`azvd1.<slot>.<key>`) or, from the earlier build, the vault key itself.
    UnlockWithDevice {
        key: String,
        secret: Zeroizing<String>,
    },
    /// Write the vault, merging with a copy that changed on disk.
    Save {
        key: String,
        state: FileState,
        vault: Vault,
    },
    /// Seal the data key under a new master password.
    ChangePassword {
        key: String,
        state: FileState,
        password: Zeroizing<String>,
        kdf: Option<KdfParams>,
    },
    /// Add a slot for this device; the answer holds the secret for the keychain.
    EnableDevice {
        key: String,
        state: FileState,
        label: String,
    },
    /// Remove this device's slot (`slot_id`: what the settings remember of it).
    DisableDevice {
        key: String,
        state: FileState,
        slot_id: String,
    },
    /// Write a file that holds no secret (an audit report).
    Put { key: String, bytes: Vec<u8> },
}

/// An opened vault: its file, what this device knows of the file, the content.
pub struct Opened {
    pub key: String,
    pub file: FileState,
    pub vault: Vault,
    /// The unlock upgraded an earlier JSON file (the earlier file is kept next to it).
    pub upgraded: bool,
    /// The device unlock that opened it was the earlier build's: the vault key itself in the
    /// keychain. The window puts a device key there now.
    pub reenroll: bool,
    /// Copies of the vault a sync left next to the file, merged into it.
    pub merged_copies: usize,
    /// The unlock made the file new: a slot and the body that an earlier build had sealed are sealed as
    /// this build seals them. An older AzPasswordManager on another device cannot open the file then.
    pub renewed: bool,
    /// The unlock could not renew the file, and why. The vault is open, the file is as it was.
    pub skipped: Option<Skipped>,
    /// The device could not give the memory the person chose for a new master-password slot: the
    /// memory the slot has, in MiB. The person is told.
    pub lowered_to_mib: Option<u32>,
}

/// Why an unlock did not make the file new.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skipped {
    /// The new password slot asks for more memory than the device has free.
    Memory { need_mib: u32, free_mib: u64 },
    /// The file could not be made or written. It is as it was.
    Write,
}

impl Skipped {
    fn of(error: &VaultError) -> Skipped {
        match error {
            VaultError::NotEnoughMemory { need_kib, free_kib } => Skipped::Memory {
                need_mib: need_kib.div_ceil(1024),
                free_mib: free_kib / 1024,
            },
            _ => Skipped::Write,
        }
    }
}

/// What a [`Work`] did.
pub enum Done {
    Listed {
        vaults: Vec<VaultFile>,
        problems: Vec<String>,
    },
    Created(Opened),
    Unlocked(Opened),
    Saved {
        key: String,
        state: FileState,
        /// The vault after a merge with a file that changed on disk (`None`: nothing merged).
        merged: Option<Vault>,
    },
    PasswordChanged {
        key: String,
        state: FileState,
        /// The memory the new slot has, in MiB, when the device could not give what the person chose.
        lowered_to_mib: Option<u32>,
    },
    /// The device's slot is in the file; the keychain gets `secret` (the text of the entry).
    DeviceEnabled {
        key: String,
        state: FileState,
        slot_id: String,
        secret: Zeroizing<String>,
    },
    DeviceDisabled {
        key: String,
        state: FileState,
    },
    Put {
        key: String,
    },
    Failed(Failure),
}

/// Why a [`Work`] failed, for the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// "list", "create", "unlock", "save", "change the password", "write", "device".
    pub what: &'static str,
    /// The master password was wrong.
    pub wrong_password: bool,
    /// The device key does not open the vault.
    pub wrong_key: bool,
    /// A sentence for the user.
    pub message: String,
    /// The device has less free memory than the key derivation needs: the need and the free memory,
    /// in MiB. Nothing was changed, and the person can try again.
    pub memory: Option<(u32, u64)>,
}

impl Failure {
    fn of(what: &'static str, error: &VaultError) -> Failure {
        Failure {
            what,
            wrong_password: *error == VaultError::WrongPassword,
            wrong_key: *error == VaultError::WrongKey,
            message: error.to_string(),
            memory: match error {
                VaultError::NotEnoughMemory { need_kib, free_kib } => {
                    Some((need_kib.div_ceil(1024), free_kib / 1024))
                }
                _ => None,
            },
        }
    }

    fn io(what: &'static str, error: &DriveError) -> Failure {
        Failure {
            what,
            wrong_password: false,
            wrong_key: false,
            message: error.to_string(),
            memory: None,
        }
    }

    /// The same failure, of another piece of work.
    fn with_what(mut self, what: &'static str) -> Failure {
        self.what = what;
        self
    }
}

/// The vault file at `key`, read under the size limit.
fn read_file(drive: &dyn Drive, key: &str) -> Result<Vec<u8>, Failure> {
    drive.get_limited(key, file_limit()).map_err(|e| match e {
        DriveError::NotFound { .. } => Failure {
            what: "read",
            wrong_password: false,
            wrong_key: false,
            message: "the vault file is gone (moved or deleted)".to_string(),
            memory: None,
        },
        other => Failure::io("read", &other),
    })
}

/// Writes `bytes` over `key`, after keeping the file that is there as the vault's backup (the last
/// good file survives a save that goes wrong).
fn put_with_backup(drive: &dyn Drive, key: &str, vault_id: &str, bytes: &[u8]) -> Result<(), DriveError> {
    let _ = drive.copy(key, &backup_key(vault_id));
    drive.put(key, bytes)
}

/// Opens `bytes` (the file at `key`) with `how`, upgrading an earlier JSON file first. The earlier
/// file is kept as `<uuid>.azkv.bak` and the new one is written beside it.
fn open_file(
    drive: &dyn Drive,
    key: &str,
    bytes: &[u8],
    how: Opening<'_>,
    now: u64,
    budget: &Budget,
) -> Result<Opened, Failure> {
    let limits = budget.limits();
    if migrate::is_legacy(bytes) {
        let legacy_how = match &how {
            Opening::Password(p) => LegacyUnlock::Password(p),
            Opening::Device(secret) => match DeviceSecret::decode_legacy(secret) {
                Some(vault_key) => return upgrade_with_key(drive, key, bytes, &vault_key, now),
                None => return Err(Failure::of("unlock", &VaultError::WrongKey)),
            },
        };
        let (new_bytes, state, vault) = migrate::upgrade(bytes, legacy_how, now, &limits)
            .map_err(|e| Failure::of("unlock", &e))?;
        return finish_upgrade(drive, key, bytes, new_bytes, state, vault, false);
    }
    let (state, vault, reenroll) = match &how {
        Opening::Password(p) => {
            let (state, vault) = file::unlock(bytes, Unlock::Password(p), &limits)
                .map_err(|e| Failure::of("unlock", &e))?;
            (state, vault, false)
        }
        Opening::Device(secret) => match DeviceSecret::decode(secret) {
            Some(device) => {
                let (state, vault) = file::unlock(bytes, Unlock::Device(&device.key), &limits)
                    .map_err(|e| Failure::of("unlock", &e))?;
                (state, vault, false)
            }
            // The earlier build kept the vault key; it is the data key of an upgraded file.
            None => match DeviceSecret::decode_legacy(secret) {
                Some(data_key) => {
                    let (state, vault) = file::unlock(bytes, Unlock::DataKey(&data_key), &limits)
                        .map_err(|e| Failure::of("unlock", &e))?;
                    (state, vault, true)
                }
                None => return Err(Failure::of("unlock", &VaultError::WrongKey)),
            },
        },
    };
    let mut state = state;
    let (rewritten, lowered_to_mib, skipped) =
        match upgrade_on_unlock(drive, key, bytes, &mut state, &how, now, budget) {
            Ok(Some(renewal)) => (Some(renewal.bytes), renewal.lowered_to_mib, None),
            Ok(None) => (None, None, None),
            Err(skipped) => (None, None, Some(skipped)),
        };
    let mut opened = Opened {
        key: key.to_string(),
        file: state,
        vault,
        upgraded: false,
        reenroll,
        merged_copies: 0,
        renewed: rewritten.is_some(),
        skipped,
        lowered_to_mib,
    };
    merge_copies(drive, rewritten.as_deref().unwrap_or(bytes), &mut opened, now);
    Ok(opened)
}

/// A file that an unlock made new.
struct Renewal {
    /// The bytes written.
    bytes: Vec<u8>,
    /// The memory of the new password slot in MiB, when the device could not give what the person chose.
    lowered_to_mib: Option<u32>,
}

/// After an unlock: makes new what an earlier build wrote in the file, so a vault from before is
/// sealed as a new one is: the slot that opened it, and the body. The password's Argon2id runs once
/// more for a new password slot, at the cost the person chose or at what the device has free
/// (`KdfParams::for_device`). The old file is kept as the backup before the new one is written, and
/// the new one is read back before it is handed out. A device that cannot give the memory, or a file
/// that cannot be written, leaves the vault open and the file as it was: the answer says why.
fn upgrade_on_unlock(
    drive: &dyn Drive,
    key: &str,
    bytes: &[u8],
    state: &mut FileState,
    how: &Opening<'_>,
    now: u64,
    budget: &Budget,
) -> Result<Option<Renewal>, Skipped> {
    if !state.header.needs_upgrade() {
        return Ok(None);
    }
    let device;
    let (by, kdf, lowered_to_mib) = match how {
        Opening::Password(p) if state.header.password_slot_stale() => {
            let cost = KdfParams::for_device(budget.cost_mib, budget.free).map_err(|e| Skipped::of(&e))?;
            let lowered = cost.lowered().then(|| cost.params.memory_kib / 1024);
            (UpgradeBy::Password(p), cost.params, lowered)
        }
        // The password slot is new already (a device slot or the body is not): no Argon2id runs.
        Opening::Password(p) => {
            let kdf = KdfParams::fresh().map_err(|e| Skipped::of(&e))?;
            (UpgradeBy::Password(p), kdf, None)
        }
        Opening::Device(secret) => {
            // The earlier build's keychain entry is no device key: nothing to make new by it.
            let Some(decoded) = DeviceSecret::decode(secret) else {
                return Ok(None);
            };
            device = decoded;
            // A device slot is made new without Argon2id: the cost is not used.
            let kdf = KdfParams::fresh().map_err(|e| Skipped::of(&e))?;
            (UpgradeBy::Device(&device.key), kdf, None)
        }
    };
    let made = file::upgrade(bytes, state, by, kdf, now, &budget.limits()).map_err(|e| Skipped::of(&e))?;
    let Some((new_bytes, new_state)) = made else {
        return Ok(None);
    };
    put_with_backup(drive, key, &state.id, &new_bytes).map_err(|_| Skipped::Write)?;
    *state = new_state;
    Ok(Some(Renewal {
        bytes: new_bytes,
        lowered_to_mib,
    }))
}

/// How a file is opened here.
enum Opening<'a> {
    Password(&'a str),
    Device(&'a str),
}

fn upgrade_with_key(
    drive: &dyn Drive,
    key: &str,
    bytes: &[u8],
    vault_key: &azpasswordcore::crypto::SecretKey,
    now: u64,
) -> Result<Opened, Failure> {
    let (new_bytes, state, vault) =
        migrate::upgrade(bytes, LegacyUnlock::VaultKey(vault_key), now, &limits())
            .map_err(|e| Failure::of("unlock", &e))?;
    finish_upgrade(drive, key, bytes, new_bytes, state, vault, true)
}

/// Writes the container of an upgraded vault and puts the earlier file aside.
fn finish_upgrade(
    drive: &dyn Drive,
    legacy_key: &str,
    legacy_bytes: &[u8],
    new_bytes: Vec<u8>,
    state: FileState,
    vault: Vault,
    reenroll: bool,
) -> Result<Opened, Failure> {
    let new_key = file_key(&state.id);
    drive
        .put(&new_key, &new_bytes)
        .map_err(|e| Failure::io("unlock", &e))?;
    // The earlier file is kept (its backup) before it leaves the listing; a failure to keep it
    // leaves it where it is, and the listing prefers the new file anyway.
    if drive.put(&legacy_backup_key(&state.id), legacy_bytes).is_ok() {
        let _ = drive.delete(legacy_key);
    }
    Ok(Opened {
        key: new_key,
        file: state,
        vault,
        upgraded: true,
        reenroll,
        merged_copies: 0,
        renewed: false,
        skipped: None,
        lowered_to_mib: None,
    })
}

/// Merges the copies of the vault a sync left in the folder (the same vault id under another file
/// name) into the file; a merged copy moves to `keys/backups/`. A copy that cannot be merged (another
/// data key, damaged) stays where it is. Called at the unlock, when no edit is pending.
fn merge_copies(drive: &dyn Drive, main: &[u8], opened: &mut Opened, now: u64) {
    let Ok(keys) = azul_appkit::files::list_all(drive, VAULTS) else {
        return;
    };
    let mut main_bytes = main.to_vec();
    for key in keys
        .into_iter()
        .filter(|k| k.ends_with(SUFFIX) && *k != opened.key)
    {
        let Ok(copy) = drive.get_limited(&key, file_limit()) else {
            continue;
        };
        let Ok(header) = Container::peek(&copy, &limits()) else {
            continue;
        };
        if header.id != opened.file.id {
            continue;
        }
        let Ok((merged, state, _report, vault)) =
            file::merge_copy(&main_bytes, &copy, &opened.file, now, &limits())
        else {
            continue;
        };
        if drive.put(&opened.key, &merged).is_err() {
            continue;
        }
        let name = key.rsplit('/').next().unwrap_or(&key);
        let _ = drive.put(&format!("{APP_FOLDER}/backups/{name}"), &copy);
        let _ = drive.delete(&key);
        main_bytes = merged;
        opened.file = state;
        opened.vault = vault;
        opened.merged_copies += 1;
    }
}

/// Writes `vault` over the file at `key`, merged with what changed on disk.
fn save_vault(drive: &dyn Drive, key: String, state: &FileState, vault: &Vault, now: u64) -> Done {
    let disk = match drive.get_limited(&key, file_limit()) {
        Ok(bytes) => Some(bytes),
        Err(DriveError::NotFound { .. }) => None,
        Err(e) => return Done::Failed(Failure::io("save", &e)),
    };
    let saved = match file::save(disk.as_deref(), state, vault, now, &limits()) {
        Ok(saved) => saved,
        Err(e) => return Done::Failed(Failure::of("save", &e)),
    };
    match put_with_backup(drive, &key, &state.id, &saved.bytes) {
        Ok(()) => Done::Saved {
            key,
            state: saved.state,
            merged: saved.merged,
        },
        Err(e) => Done::Failed(Failure::io("save", &e)),
    }
}

/// Does `work` on `drive`, with no reading of the device's memory and the default cost of a new slot.
pub fn run(drive: &dyn Drive, work: Work) -> Done {
    run_with(drive, work, &Budget::unread())
}

/// Does `work` on `drive`. `budget` is what this device can spend on a key derivation and what the
/// person chose to spend on a new master-password slot.
pub fn run_with(drive: &dyn Drive, work: Work, budget: &Budget) -> Done {
    let now = crate::app::now();
    match work {
        Work::List => {
            let keys = match azul_appkit::files::list_all(drive, VAULTS) {
                Ok(keys) => keys,
                // No folder yet: no vault yet.
                Err(e) => match *e {
                    DriveError::NotFound { .. } => Vec::new(),
                    other => return Done::Failed(Failure::io("list", &other)),
                },
            };
            let mut files = Vec::new();
            let mut problems = Vec::new();
            for key in keys
                .into_iter()
                .filter(|k| k.ends_with(SUFFIX) || k.ends_with(LEGACY_SUFFIX))
            {
                match drive.get_limited(&key, file_limit()) {
                    Ok(bytes) => files.push((key, bytes)),
                    Err(DriveError::NotFound { .. }) => {}
                    Err(e) => problems.push(format!("{key}: {e}")),
                }
            }
            let (vaults, mut unreadable) = read_listing(files);
            problems.append(&mut unreadable);
            Done::Listed { vaults, problems }
        }
        Work::Create {
            vault,
            password,
            kdf,
        } => {
            let created = (|| -> Result<_, VaultError> {
                let (kdf, lowered) = match kdf {
                    Some(kdf) => (kdf, None),
                    None => {
                        let cost = KdfParams::for_device(budget.cost_mib, budget.free)?;
                        let lowered = cost.lowered().then(|| cost.params.memory_kib / 1024);
                        (cost.params, lowered)
                    }
                };
                let made = file::create(
                    CreateSpec {
                        id: &vault.id,
                        name: &vault.name,
                        password: &password,
                        kdf,
                        now,
                    },
                    &vault,
                    &budget.limits(),
                )?;
                Ok((made, lowered))
            })();
            let ((bytes, state), lowered_to_mib) = match created {
                Ok(made) => made,
                Err(e) => return Done::Failed(Failure::of("create", &e)),
            };
            let key = file_key(&vault.id);
            if let Err(e) = drive.put(&key, &bytes) {
                return Done::Failed(Failure::io("create", &e));
            }
            Done::Created(Opened {
                key,
                file: state,
                vault,
                upgraded: false,
                reenroll: false,
                merged_copies: 0,
                renewed: false,
                skipped: None,
                lowered_to_mib,
            })
        }
        Work::Unlock { key, password } => {
            let bytes = match read_file(drive, &key) {
                Ok(bytes) => bytes,
                Err(f) => return Done::Failed(f.with_what("unlock")),
            };
            match open_file(drive, &key, &bytes, Opening::Password(&password), now, budget) {
                Ok(opened) => Done::Unlocked(opened),
                Err(f) => Done::Failed(f),
            }
        }
        Work::UnlockWithDevice { key, secret } => {
            let bytes = match read_file(drive, &key) {
                Ok(bytes) => bytes,
                Err(f) => return Done::Failed(f.with_what("unlock")),
            };
            match open_file(drive, &key, &bytes, Opening::Device(&secret), now, budget) {
                Ok(opened) => Done::Unlocked(opened),
                Err(f) => Done::Failed(f),
            }
        }
        Work::Save {
            key,
            state,
            mut vault,
        } => {
            let done = save_vault(drive, key, &state, &vault, now);
            // The thread's copy of the content is overwritten before it is dropped.
            vault.wipe();
            done
        }
        Work::ChangePassword {
            key,
            state,
            password,
            kdf,
        } => {
            let disk = match read_file(drive, &key) {
                Ok(bytes) => bytes,
                Err(f) => return Done::Failed(f.with_what("change the password")),
            };
            let changed = (|| -> Result<_, VaultError> {
                let (kdf, lowered) = match kdf {
                    Some(kdf) => (kdf, None),
                    None => {
                        let cost = KdfParams::for_device(budget.cost_mib, budget.free)?;
                        let lowered = cost.lowered().then(|| cost.params.memory_kib / 1024);
                        (cost.params, lowered)
                    }
                };
                let changed = file::change_password(&disk, &state, &password, kdf, now, &budget.limits())?;
                Ok((changed, lowered))
            })();
            let ((bytes, next), lowered_to_mib) = match changed {
                Ok(made) => made,
                Err(e) => return Done::Failed(Failure::of("change the password", &e)),
            };
            match put_with_backup(drive, &key, &state.id, &bytes) {
                Ok(()) => Done::PasswordChanged {
                    key,
                    state: next,
                    lowered_to_mib,
                },
                Err(e) => Done::Failed(Failure::io("change the password", &e)),
            }
        }
        Work::EnableDevice { key, state, label } => {
            let disk = match read_file(drive, &key) {
                Ok(bytes) => bytes,
                Err(f) => return Done::Failed(f.with_what("device")),
            };
            let (bytes, next, device) = match file::add_device(&disk, &state, &label, now, &limits()) {
                Ok(out) => out,
                Err(e) => return Done::Failed(Failure::of("device", &e)),
            };
            match drive.put(&key, &bytes) {
                Ok(()) => Done::DeviceEnabled {
                    key,
                    state: next,
                    slot_id: device.slot_id.clone(),
                    secret: DeviceSecret::encode(&device),
                },
                Err(e) => Done::Failed(Failure::io("device", &e)),
            }
        }
        Work::DisableDevice {
            key,
            state,
            slot_id,
        } => {
            let disk = match read_file(drive, &key) {
                Ok(bytes) => bytes,
                Err(f) => return Done::Failed(f.with_what("device")),
            };
            let (bytes, next) = match file::remove_device(&disk, &state, &slot_id, &limits()) {
                Ok(out) => out,
                Err(e) => return Done::Failed(Failure::of("device", &e)),
            };
            match drive.put(&key, &bytes) {
                Ok(()) => Done::DeviceDisabled { key, state: next },
                Err(e) => Done::Failed(Failure::io("device", &e)),
            }
        }
        Work::Put { key, bytes } => match drive.put(&key, &bytes) {
            Ok(()) => Done::Put { key },
            Err(e) => Done::Failed(Failure::io("write", &e)),
        },
    }
}
