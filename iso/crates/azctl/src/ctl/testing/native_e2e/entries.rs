//! The log of the test's space, as one device keeps it.
//!
//! A head names the newest entry of the log, and each entry names the one before it. An entry is signed by
//! the device that made it. So a reader who gets a head also gets proof that a device of the space wrote it,
//! and the number of an entry says how often the head has moved: each move adds one.
//!
//! What an entry stands for is made from the number of a kill, its mark ([`root_of`]). In an app it would be
//! the files of the space.
//!
//! | in the folder of the device | what |
//! |---|---|
//! | `newest.json` | the entry on which the device stands, or work that nobody has confirmed yet |
//! | `log/<number>-<name>` | each entry that it has made, before it was sealed |
//!
//! Both are written before anything is sent, as an app does it. A process that was started again sends the
//! same entry again: a second signature would make another entry of the same work.

use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use azlin_client::{Base, NotDone, Ours};
use azlin_keys::{ChainSeq, Epoch, UnixTime};
use azlin_known::{bytes_of, Read, Why};
use azlin_regbase::{DeviceId, MemberId, SignerPublic, SpaceId};
use azlin_space_log::check::Next;
use azlin_space_log::{
    Author, Body, EntryRef, FilesRoot, Home, KeyChange, Kind, Members, Position, Remembered,
    Versions, Writer,
};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use serde::{Deserialize, Serialize};

use super::orders::{Head, KnownDevice};
use crate::ctl::config::write_private;

/// More than any entry of the test has, sealed: its two signatures are about 5 KB.
pub const ENTRY_MOST: u64 = 64 * 1024;

/// More than `newest.json` gets. What the client library wants to know of the last entry names the ones before it
/// too: the last 256, and of the older ones a few. As text that is about 50 KB.
const NEWEST_MOST: u64 = 256 * 1024;

/// What an entry with this mark stands for.
pub fn root_of(mark: u32) -> FilesRoot {
    let what = "azctl test native, what an entry stands for";
    FilesRoot::from_bytes(blake3::derive_key(what, &mark.to_le_bytes()))
}

/// The entry that `author` makes for `mark`, before it is signed. `next` is what the client library says that
/// it has to say about the ones before it.
///
/// # Errors
/// The clock of this computer stands before 1970.
pub fn body(space: SpaceId, next: Next, mark: u32, author: Author) -> Result<Body, String> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.map_err(|e| format!("the clock of this computer: {e}"))?;
    Ok(Body {
        space,
        number: next.number,
        before: next.before,
        root: root_of(mark),
        added: Vec::new(),
        replaced: Vec::new(),
        author,
        position: START,
        key_epoch: Epoch::FIRST,
        restore_epoch: next.restore_epoch,
        made_at: UnixTime::from_secs(now.as_secs()),
        kind: Kind::Change(Versions::None),
    })
}

/// Who may write in a space of the test does not change, so everybody has read the lists to their beginning.
const START: Position = Position {
    space_chain: ChainSeq::MIN,
    team_log: ChainSeq::MIN,
};

/// An entry as text: the value of the head that names it, in hexadecimal digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Named(pub EntryRef);

impl From<Named> for String {
    fn from(name: Named) -> String {
        hex::encode(name.0.to_head_value())
    }
}

impl TryFrom<String> for Named {
    type Error = String;

    fn try_from(text: String) -> Result<Named, String> {
        let bytes = hex::decode(&text).map_err(|e| format!("{text:?}: {e}"))?;
        let entry = EntryRef::from_head_value(&bytes);
        entry.map(Named).map_err(|e| format!("{text:?}: {e}"))
    }
}

/// What the client library wants to know of the entry on which a device stands, as text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Noted(pub Remembered);

impl From<Noted> for String {
    fn from(note: Noted) -> String {
        hex::encode(note.0.to_bytes())
    }
}

impl TryFrom<String> for Noted {
    type Error = String;

    fn try_from(text: String) -> Result<Noted, String> {
        let bytes = hex::decode(&text).map_err(|e| format!("{text:?}: {e}"))?;
        let note = Remembered::from_bytes(&bytes);
        note.map(Noted).map_err(|e| format!("{text:?}: {e}"))
    }
}

impl Named {
    /// The head that names this entry, as the test writes it down.
    pub fn head(self) -> Head {
        Head {
            number: self.0.number().get(),
            hash: hex::encode(self.0.hash().as_bytes()),
            object: self.0.object(),
        }
    }
}

/// Where a device stands in the log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stands {
    /// The storage has confirmed this entry.
    At(Noted),
    /// The device has made an entry, and nobody has confirmed that a head names it.
    Unsent(Work),
}

/// Work of a device that was not confirmed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Work {
    pub mark: u32,
    /// The entry that it comes after; none for the first one of the space.
    pub after: Option<Noted>,
    /// The entry that was made for it.
    pub made: Named,
}

impl Work {
    /// Whether the entry was made to come after the head of `base`.
    pub fn comes_after(&self, base: &Base) -> bool {
        self.after.as_ref().map(|after| after.0.entry()) == base.entry().map(Remembered::entry)
    }
}

/// What one device knows of the log.
pub struct Newest {
    folder: PathBuf,
    stands: Mutex<Option<Stands>>,
}

impl Newest {
    /// Opens what the last process of this device has left in `folder`.
    ///
    /// # Errors
    /// Something is there and cannot be read. The device must not begin from nothing then.
    pub fn open(folder: &Path) -> Result<Newest, String> {
        let log = folder.join(LOG);
        std::fs::create_dir_all(&log).map_err(|e| format!("{}: {e}", log.display()))?;
        let file = folder.join(NEWEST);
        let stands = match bytes_of(&file, NEWEST_MOST) {
            Read::Known(bytes) => {
                let stands = serde_json::from_slice(&bytes);
                Some(stands.map_err(|e| format!("{}: {e}", file.display()))?)
            }
            Read::NotThere => None,
            Read::NotKnown(why) => return Err(format!("{}: {why}", file.display())),
        };
        Ok(Newest {
            folder: folder.to_path_buf(),
            stands: Mutex::new(stands),
        })
    }

    pub fn stands(&self) -> Option<Stands> {
        let stands = self.stands.lock();
        stands.unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The same as the client library asks for it.
    pub fn ours(&self) -> Read<Ours> {
        match self.stands() {
            None => Read::NotThere,
            Some(Stands::At(entry)) => Read::Known(Ours::At(entry.0)),
            Some(Stands::Unsent(work)) => Read::Known(Ours::Unsent {
                after: work.after.map(|after| after.0),
                root: root_of(work.mark),
            }),
        }
    }

    /// Writes down where the device stands, before anybody else hears of it.
    ///
    /// # Errors
    /// The disk.
    pub fn is_now(&self, stands: Stands) -> Result<(), String> {
        let text = serde_json::to_vec(&stands).map_err(|e| e.to_string())?;
        write_private(&self.folder.join(NEWEST), &text).map_err(|e| format!("{e:#}"))?;
        *self.stands.lock().unwrap_or_else(PoisonError::into_inner) = Some(stands);
        Ok(())
    }

    /// Keeps an entry that this device has made, as it was `written`.
    ///
    /// # Errors
    /// The disk.
    pub fn keep(&self, entry: Named, written: &[u8]) -> Result<(), String> {
        write_private(&self.file_of(entry), written).map_err(|e| format!("{e:#}"))
    }

    /// An entry that this device has made; [`Read::NotThere`] for one of another device.
    pub fn made(&self, entry: Named) -> Read<Vec<u8>> {
        bytes_of(&self.file_of(entry), ENTRY_MOST)
    }

    fn file_of(&self, entry: Named) -> PathBuf {
        self.folder.join(entry.0.object())
    }
}

const NEWEST: &str = "newest.json";
/// The first part of [`EntryRef::object`].
const LOG: &str = "log";

/// The devices whose entries count. In an app the signed lists of the space and of the team say who they are.
pub struct Writers(Vec<(Author, SignerPublic)>);

/// A device of the orders as the author of an entry, and its key.
///
/// # Errors
/// An id or the key cannot be read.
pub fn author_of(known: &KnownDevice) -> Result<(Author, SignerPublic), String> {
    let key = BASE64.decode(&known.public);
    let key = key.map_err(|e| format!("the public key of a device: {e}"))?;
    let key = SignerPublic::from_bytes(&key);
    let key = key.map_err(|e| format!("the public key of a device: {e:?}"))?;
    let id = |e| format!("an id of the orders: {e}");
    let author = Author {
        home: Home::Here,
        member: MemberId::from_str(&known.member).map_err(id)?,
        device: DeviceId::from_str(&known.device).map_err(id)?,
        signer: key.id(),
    };
    Ok((author, key))
}

impl Writers {
    /// # Errors
    /// As [`author_of`].
    pub fn read(known: &[KnownDevice]) -> Result<Writers, String> {
        let known = known.iter().map(author_of);
        known.collect::<Result<_, _>>().map(Writers)
    }
}

impl Members for Writers {
    fn writer(&self, author: &Author, _at: &Position) -> Read<Writer> {
        match self.0.iter().find(|(known, _)| known == author) {
            Some((_, key)) => Read::Known(Writer::May(key.clone())),
            None => Read::NotThere,
        }
    }

    fn key_changes(&self) -> Read<&[KeyChange]> {
        Read::Known(&[])
    }
}

/// What the client library is told when the storage gave no entry.
pub fn no_entry(why: &NotDone) -> Read<Vec<u8>> {
    match why {
        NotDone::Refused(_) | NotDone::NoRightAnyMore => Read::NotKnown(Why::Refused),
        NotDone::NoNode(_)
        | NotDone::Later { .. }
        | NotDone::NoAnswer(_)
        | NotDone::Unknown(_)
        | NotDone::NoMapYet
        | NotDone::Map(_)
        | NotDone::Stopped
        | NotDone::Disk(_) => Read::NotKnown(Why::NoAnswer),
    }
}

#[cfg(test)]
#[path = "entries_tests.rs"]
mod tests;
