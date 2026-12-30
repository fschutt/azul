//! What this device writes down about a space: on which entry of the signed log it stands, which packs belong to that state, and what it
//! was about to say when the program ended.
//!
//! The note is sealed with the key of the drive, as the copy of the index beside it is. It is written before a head is moved and again
//! after it. So after a crash in between, the next look finds out whether the head was taken.

use std::path::PathBuf;

use azlin_client::{Named, Ours};
use azlin_content::PackName;
use azlin_known::{bytes_of, Read, Why};
use azlin_seams::Hash48;
use azlin_space_log::{EntryRef, FilesRoot, Pack, Remembered, Sealed};
use azlin_wire::ids::{ObjectName, RepositoryName};
use azul_storage::{crypto::DriveKey, durable, meta::Sealer, DriveError};
use serde::{Deserialize, Serialize};

const FILE: &str = "signed-log";
const CONTEXT: &[u8] = b"azlin 2026-12 note of a device about a space v1";

/// The longest note that is read. It holds one line for each pack of the index.
const LONGEST: u64 = 64 * 1024 * 1024;

/// What stands in the note.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Note {
    /// The entry on which this device stands ([`Remembered::to_bytes`]). `None`: the space had no entry.
    pub at: Option<Hex>,
    /// The state that this entry makes.
    pub state: Option<State>,
    /// An entry that this device wanted to be the head. Nobody has said yet what became of it.
    pub unsent: Option<Unsent>,
    /// When this device last left a history for another one, because the storage was set back or an entry turned out false. In seconds since
    /// 1970, and always higher than the time before; 0 is never. The files on this device are compared anew with the drive after each time,
    /// and none of them counts as deleted.
    ///
    /// The copy of the index and the sync remember which of these they know. A number that is counted up would begin again at 1 when the
    /// note is lost, and they would take that for an old one.
    pub left: u64,
    /// Why it did so the last time.
    pub why: Option<Left>,
}

/// Why a device left the history on which it stood.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Left {
    /// The operator has set the storage back to a copy, and has signed that. What only this device had is offered again.
    SetBack,
    /// The last change that this device took was made by somebody who was not allowed to write any more.
    NotAllowed,
    /// The same, and that change names an earlier one that the storage does not show. Good work of somebody else can be missing.
    NotShown {
        /// The number of the entry that is not shown.
        entry: u64,
    },
    /// Before the storage was set back, a server had shown this device something else than the others.
    OtherHistory,
    /// This device had lost its note, and a person said that it begins anew ([`super::OpenedSpace::begin_anew`]).
    BeganAnew,
}

/// A state of the files, as the signed log has it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct State {
    /// The entry that makes it ([`EntryRef::to_head_value`]).
    pub entry: Hex,
    /// The number of this entry.
    pub number: u64,
    /// The commit of the index. All zeros: there is none yet.
    pub root: Hex,
    /// When it was made, by the clock of its author.
    pub made_at: u64,
    /// The packs of the index that it needs.
    pub packs: Vec<LivePack>,
}

/// One pack of the index.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct LivePack {
    pub name: Hex,
    pub data: Sum,
    pub index: Sum,
    /// The lengths of the two before they were sealed for the space. The index compares its copies with them.
    pub pack_size: u64,
    pub idx_size: u64,
    /// The number of the entry that added it.
    pub number: u64,
}

/// The length and the sum of sealed bytes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Sum {
    pub len: u64,
    pub sum: Hex,
}

/// An entry on its way to be the head.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Unsent {
    /// The state that it makes.
    pub state: State,
    pub needs: Vec<NamedNote>,
    pub freed: Vec<NamedNote>,
}

/// An object of the storage by its name and the hash of its bytes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct NamedNote {
    pub name: String,
    pub hash: Hex,
}

/// Bytes as two letters each.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct Hex(pub String);

impl Hex {
    pub(super) fn of(bytes: &[u8]) -> Hex {
        use std::fmt::Write as _;
        let mut text = String::with_capacity(bytes.len() * 2);
        for byte in bytes {
            let _ = write!(text, "{byte:02x}");
        }
        Hex(text)
    }

    pub(super) fn bytes(&self) -> Option<Vec<u8>> {
        let text = self.0.as_bytes();
        if text.len() % 2 != 0 {
            return None;
        }
        let digit = |byte: u8| (byte as char).to_digit(16);
        text.chunks_exact(2)
            .map(|pair| Some((digit(pair[0])? * 16 + digit(pair[1])?) as u8))
            .collect()
    }

    pub(super) fn exactly<const N: usize>(&self) -> Option<[u8; N]> {
        self.bytes()?.try_into().ok()
    }
}

impl Sum {
    pub(super) fn of(sealed: &Sealed) -> Sum {
        Sum {
            len: sealed.len,
            sum: Hex::of(sealed.sum.as_bytes()),
        }
    }

    pub(super) fn sealed(&self) -> Option<Sealed> {
        Some(Sealed {
            len: self.len,
            sum: Hash48::from_bytes(self.sum.exactly()?),
        })
    }
}

impl LivePack {
    /// The pack as an entry names it.
    pub(super) fn pack(&self) -> Option<Pack> {
        Some(Pack {
            name: self.name.exactly()?,
            data: self.data.sealed()?,
            index: self.index.sealed()?,
        })
    }
}

impl NamedNote {
    /// `None` for an object that is no object of a repository.
    pub(super) fn of(named: &Named) -> Option<NamedNote> {
        match &named.name {
            ObjectName::Repository { name } => Some(NamedNote {
                name: name.as_str().to_string(),
                hash: Hex::of(named.hash.as_bytes()),
            }),
            ObjectName::Pack { .. } | ObjectName::Drop { .. } => None,
        }
    }

    pub(super) fn named(&self) -> Option<Named> {
        Some(Named {
            name: ObjectName::Repository {
                name: RepositoryName::parse(&self.name).ok()?,
            },
            hash: PackName::from_bytes(self.hash.exactly()?),
        })
    }
}

impl State {
    pub(super) fn entry(&self) -> Option<EntryRef> {
        EntryRef::from_head_value(&self.entry.bytes()?).ok()
    }

    pub(super) fn root(&self) -> Option<FilesRoot> {
        Some(FilesRoot::from_bytes(self.root.exactly()?))
    }
}

impl Note {
    /// What the client asks for: what this device has.
    ///
    /// # Errors
    ///
    /// The note does not hold together. Then nobody knows what this device has, and it is not a new device.
    pub(super) fn ours(&self) -> Result<Option<Ours>, Why> {
        let after = self.at()?;
        match &self.unsent {
            None => Ok(after.map(Ours::At)),
            Some(unsent) => Ok(Some(Ours::Unsent {
                after,
                root: unsent.state.root().ok_or(Why::Unreadable)?,
            })),
        }
    }

    /// The entry on which this device stands.
    pub(super) fn at(&self) -> Result<Option<Remembered>, Why> {
        let Some(at) = &self.at else {
            return Ok(None);
        };
        let bytes = at.bytes().ok_or(Why::Unreadable)?;
        Remembered::from_bytes(&bytes).map(Some).map_err(|_| Why::Unreadable)
    }

    /// Notes that this device stands on this entry now, and that nothing is on its way.
    pub(super) fn stand_on(&mut self, entry: Option<&Remembered>, state: Option<State>) {
        self.at = entry.map(|entry| Hex::of(&entry.to_bytes()));
        self.state = state;
        self.unsent = None;
    }

    /// This device leaves the history on which it stood. `now`: seconds since 1970.
    pub(super) fn leave(&mut self, why: Left, now: u64) {
        self.left = now.max(self.left.saturating_add(1));
        self.why = Some(why);
        self.state = None;
        self.unsent = None;
    }
}

/// Where the note lies.
pub(super) struct NoteFile {
    /// `None` keeps it in memory only: the tests, and a program that reads one file and ends.
    dir: Option<PathBuf>,
    key: DriveKey,
}

impl NoteFile {
    pub(super) const fn new(dir: Option<PathBuf>, key: DriveKey) -> NoteFile {
        NoteFile { dir, key }
    }

    /// The note of this device. [`Read::NotThere`]: it was never in this space.
    pub(super) fn read(&self) -> Read<Note> {
        let Some(dir) = &self.dir else {
            return Read::NotThere;
        };
        bytes_of(&dir.join(FILE), LONGEST).and_then(|sealed| {
            let plain = self.key.open(CONTEXT, &sealed).ok();
            match plain.and_then(|plain| serde_json::from_slice(&plain).ok()) {
                Some(note) => Read::Known(note),
                None => Read::NotKnown(Why::Unreadable),
            }
        })
    }

    /// # Errors
    ///
    /// The disk did not take it. Then no head may be moved.
    pub(super) fn write(&self, note: &Note) -> Result<(), DriveError> {
        let Some(dir) = &self.dir else {
            return Ok(());
        };
        let plain = serde_json::to_vec(note).map_err(|e| DriveError::Io(e.to_string()))?;
        let sealed = self
            .key
            .seal(CONTEXT, &plain)
            .map_err(|e| DriveError::Io(e.to_string()))?;
        durable::create_private_dirs(dir)?;
        durable::replace(&dir.join(FILE), &sealed, durable::Mode::Private)?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "note_test.rs"]
mod note_test;
