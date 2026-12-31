//! A drive whose storage is a space on Azlin servers (the protocol azlin/1).
//!
//! The apps read and write an encrypted drive ([`AutoEncrypted`]). It puts its files as sealed objects into a bucket, and beside them an
//! index with the names, whose newest state is one small object, the manifest. With S3 the storage says which manifest is the newest, and
//! everybody who has the password of the bucket may replace it.
//!
//! A space has more than one member, and it has no manifest. It has a log of signed entries, and a head that names the newest of them
//! ([`azlin_space_log`]). So this module is a bucket that keeps the objects as they are and says the rest in the words of the log:
//!
//! | the index asks its bucket for | what happens here |
//! |---|---|
//! | the manifest | the client looks at the head, and the manifest is made from the entry that it names |
//! | a new manifest in the place of the old one | an entry is signed and stored, and the head is moved to it |
//! | a pack of the index | an object of the space, compared with the sum in the signed entry |
//! | an object with a file | an object of the space |
//! | a lease, a list of what leaves | there is none: here nobody clears away |
//!
//! The manifest never leaves this device. Which state counts is decided by [`azlin_client::HeadStep`] and by nothing else.
//!
//! Example: Anna's laptop puts `contract.pdf` into the drive. The file goes up in sealed pieces, then a pack of the index with its name.
//! Then the laptop signs entry 8 with the names and the sums of that pack, and moves the head from 7 to 8. Bob's computer looks at the head,
//! checks who signed entry 8, and makes a manifest from it. For the index on his computer it is as if somebody had replaced the manifest.
//!
//! | file | what |
//! |---|---|
//! | `seal.rs` | the seal around each object, and the pieces of a long one |
//! | `objects.rs` | reads and stores objects |
//! | `entries.rs` | the entries that this device has taken or made |
//! | `packs.rs` | which packs of the index belong to an entry |
//! | `note.rs` | what this device writes down: where it stands, and what it was about to say |
//! | `log.rs` | the head: looks at it and moves it |
//! | `bucket.rs` | all of that as a bucket |
//! | `index.rs` | the index over that bucket, which takes no file whose bytes the storage has lost |
//! | `weak.rs` | a drive as somebody knows it who does not keep it open |
//!
//! # What does not work yet
//!
//! Nobody puts packs of the index together and nobody frees an object, so the log and the storage only grow. A device that is new in the
//! space reads every entry of the log once.

mod bucket;
mod entries;
mod fault;
mod index;
mod log;
mod note;
mod objects;
mod packs;
mod seal;
mod weak;

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use azlin_client::Client;
use azlin_known::Read;
use azlin_regbase::DocumentKey;
use azlin_seams::{AccountId, Epoch, SpaceId};
use azlin_space_log::{Author, Members, Position, UpTo};
use azul_crypto::kdf::blake3_derive_key;
use azul_storage::{
    crypto::{device::store_drive_key, DriveKey, Zeroizing},
    encrypted::AutoEncrypted,
    footprint::Protection,
    keyring::{KeyringError, KeyringStore},
    meta::RestoreSource,
    restore::RestoreNotice,
    DriveError,
};

pub use fault::not_done;
pub use log::{Alarm, Standing};
pub use note::Left;
pub use seal::Keys;
pub use weak::WeakDrive;

use self::{bucket::SpaceBucket, fault::not_opened, log::SpaceLog, note::Hex};

/// For which use the key of the index is derived from the first key of the space.
const INDEX_KEY: &str = "azlin 2026-12 key of the index of a drive in a space v1";

/// What the signed lists of a space say at one moment.
#[derive(Clone)]
pub struct ListsNow {
    /// The account that the space belongs to. For a guest it is not his own.
    pub account: AccountId,
    /// Who may write.
    pub members: Arc<dyn Members + Send>,
    /// How far this device has read the two lists. A new entry says it.
    pub position: Position,
    /// Who this device is in the space. For a guest it names a place in the log of his own account, and that place moves on.
    pub author: Author,
}

/// The signed lists that say who may write in a space.
pub trait Lists: Send + Sync {
    /// The lists as they are now. It is asked before every look at the head, so it reads them from the storage only when what this device
    /// has is older than some minutes.
    ///
    /// The time of the day counts too: a device that an administrator let in counts after its waiting time.
    ///
    /// # Errors
    ///
    /// They are not known. Then no head is taken and none is moved.
    fn now(&self) -> Result<ListsNow, DriveError>;
}

/// What the drive of a space is made of.
pub struct SpaceParts {
    /// The client of the storage, signed in.
    pub client: Arc<Client>,
    pub space: SpaceId,
    /// The key with which this device signs its entries.
    pub signer: Arc<DocumentKey>,
    pub lists: Arc<dyn Lists>,
    pub keys: Arc<dyn Keys>,
    /// What this device is called in the names of conflict copies ("report (conflict, Laptop).docx").
    pub device_name: String,
    /// A folder of this device for this space alone. In it are the note of where it stands, the entries that it has seen, and its copy of the
    /// index, all of it sealed. `None` keeps everything in memory, for a program that reads one file and ends.
    pub folder: Option<PathBuf>,
}

/// The drive of a space.
#[derive(Clone)]
pub struct SpaceDrive {
    gate: Arc<AutoEncrypted>,
    log: Arc<SpaceLog>,
}

/// Opens the drive of a space. This does not ask the storage for anything; the first call on the drive does.
///
/// ```no_run
/// use azul_storage::Drive;
///
/// fn save(parts: azcloud_kit::space::SpaceParts) -> Result<(), azul_storage::DriveError> {
///     let drive = azcloud_kit::space::open(parts)?;
///     drive.files().put("letters/may.txt", b"Dear Anna")
/// }
/// ```
///
/// # Errors
///
/// This device does not have the key of the space yet, or its own note about the space cannot be read.
pub fn open(parts: SpaceParts) -> Result<SpaceDrive, DriveError> {
    let id = drive_id(parts.space);
    let key = index_key(&id, parts.keys.as_ref())?;
    let held = OneKey::of(&id, &key)?;
    let folder = parts.folder.clone();
    let name = parts.device_name.clone();
    let log = Arc::new(SpaceLog::open(parts, key)?);
    let told = Arc::clone(&log);
    let restores = RestoreSource::new(move || told.asked_for_restores());
    let provider = index::SpaceIndex::new(name, folder, restores, Arc::clone(&log));
    let bucket = SpaceBucket::new(Arc::clone(&log));
    let gate = AutoEncrypted::new(Arc::new(bucket), &id, Arc::new(held), Some(Arc::new(provider)));
    Ok(SpaceDrive {
        gate: Arc::new(gate.encrypted_only()),
        log,
    })
}

impl SpaceDrive {
    /// The files: every name and every byte that goes through here is sealed before it leaves this device.
    #[must_use]
    pub const fn files(&self) -> &Arc<AutoEncrypted> {
        &self.gate
    }

    /// The name of the drive in the settings and in the folders of this device.
    #[must_use]
    pub fn id(&self) -> &str {
        self.gate.drive()
    }

    /// What a person has to hear about this space, besides the answer to a call.
    #[must_use]
    pub fn standing(&self) -> Standing {
        self.log.standing_now()
    }

    /// The notice for the sync of a folder with this drive. After it has come the sync compares every file anew, and takes none for
    /// deleted because it is missing on one side.
    #[must_use]
    pub fn restore_notice(&self) -> Option<RestoreNotice> {
        self.log.restore_notice()
    }

    /// How far this device has read and checked the log of the space. It looks at the head first.
    ///
    /// Example: Bob is taken out of "Plans", and this device makes the next key. The signed entry of that key names the last change of the files
    /// that it has read, so a change that Bob makes later with the old key counts for nobody.
    ///
    /// # Errors
    ///
    /// The storage did not answer, or it shows something that is not to be believed.
    pub fn read_up_to(&self) -> Result<UpTo, DriveError> {
        self.log.read_up_to()
    }

    /// A person has read [`Alarm::NoteLost`] and says that this device begins anew in the space. What lies on it is compared with the
    /// drive, and nothing of it is deleted.
    ///
    /// # Errors
    ///
    /// The storage or the disk did not answer.
    pub fn begin_anew(&self) -> Result<(), DriveError> {
        self.log.begin_anew()
    }
}

/// The name of the drive of a space.
#[must_use]
pub fn drive_id(space: SpaceId) -> String {
    format!("space-{}", Hex::of(space.as_bytes()).0)
}

/// The key of the names, the index and the files. It is derived from the first key of the space and stays when the space gets another one: a
/// removed member has seen the files of before anyway, and what is new is sealed with the new key of the space around it ([`seal`]).
fn index_key(id: &str, keys: &dyn Keys) -> Result<DriveKey, DriveError> {
    match keys.numbered(Epoch::FIRST) {
        Read::Known(first) => Ok(DriveKey::from_bytes(*blake3_derive_key(INDEX_KEY, first.key.expose()))),
        Read::NotThere => Err(DriveError::Denied {
            message: String::from("this device does not get the first key of the space, so it cannot open the files"),
        }),
        Read::NotKnown(why) => Err(not_opened(id, why)),
    }
}

/// A keyring with one key in it, for the encrypted drive. The key comes from the keys of the space each time, so it is written nowhere.
struct OneKey {
    entry: Mutex<Option<(String, Zeroizing<String>)>>,
}

impl OneKey {
    fn of(drive: &str, key: &DriveKey) -> Result<OneKey, DriveError> {
        let held = OneKey {
            entry: Mutex::new(None),
        };
        store_drive_key(&held, drive, key)?;
        Ok(held)
    }

    fn entry(&self) -> MutexGuard<'_, Option<(String, Zeroizing<String>)>> {
        self.entry.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl KeyringStore for OneKey {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        let entry = self.entry();
        let found = entry.as_ref().filter(|(name, _)| name == key);
        Ok(found.map(|(_, secret)| secret.to_string()))
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        let mut entry = self.entry();
        match entry.as_ref() {
            Some((name, _)) if name != key => Err(KeyringError::Failed(String::from("this keyring holds the key of one drive"))),
            Some(_) | None => {
                *entry = Some((key.to_string(), Zeroizing::new(secret.to_string())));
                Ok(())
            }
        }
    }

    fn delete(&self, _key: &str) -> Result<(), KeyringError> {
        Err(KeyringError::Failed(String::from("the key of a space cannot be taken out here")))
    }

    fn protection(&self) -> Protection {
        Protection::Memory
    }
}
