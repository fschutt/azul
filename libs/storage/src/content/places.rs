//! What the index of a drive does for the chunks.
//!
//! The index of the chunks lies in the same tree as the files: `.azlin/chunks` holds its objects and the note with the keys, and `.azlin/lists` the chunk
//! lists of long files. So one entry of the drive changes the files and the places of their chunks together. The index of the drive knows nothing about what
//! is in these files. It hands them out ([`ChunkPlaces::look`]), and asks for the new ones on every try to write an entry ([`OnTop::on_top_of`]).

use std::collections::BTreeMap;

use azlin_content::index::EntryAt;

use crate::{encrypted::IndexChange, meta::reclaim::Released, DriveError};

/// The folder with the index of the chunks.
pub const CHUNKS: &str = ".azlin/chunks";
/// The folder with the chunk lists of long files. Each has the BLAKE3 of its bytes as its name.
pub const LISTS: &str = ".azlin/lists";

/// The files of `.azlin/chunks`, by their names in it.
pub type Files = BTreeMap<String, Vec<u8>>;

/// How new the answer has to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// What this device has seen in the last seconds is enough.
    Here,
    /// The drive is asked now.
    Fresh,
}

/// The index of the chunks in one state of the drive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    /// The name of this state. Two states with the same name have the same files, and a drive without chunks has the empty name.
    pub state: String,
    /// `None`: it is the one that the caller knows already.
    pub files: Option<Files>,
}

/// A file that an entry writes for the chunks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    /// Its path in the drive.
    pub path: String,
    /// `None`: it goes.
    pub bytes: Option<Vec<u8>>,
}

/// What an entry does for the chunks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// These files go into the entry.
    Write(Vec<Note>),
    /// Something has to be done first, for example a chunk has to be stored again. No entry is written.
    Later,
}

/// A change of the chunks that is put on top of whatever the drive has.
pub trait OnTop {
    /// The name of the state whose files need not be read again.
    fn knows(&self) -> Option<&str>;

    /// The drive is at `there`, and the entry with the number `at` comes next. When another device is faster, this is asked again with the newer state.
    ///
    /// # Errors
    ///
    /// The entry is not written, and the error goes to whoever wanted the change.
    fn on_top_of(&mut self, there: State, at: EntryAt) -> Result<Step, DriveError>;
}

/// What became of a change with chunks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Landed {
    Done {
        /// The objects that the files do not name any more.
        released: Released,
        /// The name of the state after the entry.
        state: String,
    },
    /// [`Step::Later`] was the answer, and nothing was written.
    NotYet,
}

/// The chunks' part of the index of a drive.
pub trait ChunkPlaces: Send + Sync {
    /// The index of the chunks as it is now. `known` is the name of the state that the caller has.
    ///
    /// # Errors
    ///
    /// The drive's.
    fn look(&self, known: Option<&str>, look: Look) -> Result<State, DriveError>;

    /// The chunk list with this name, as it lies in the drive now. `None`: there is none.
    ///
    /// # Errors
    ///
    /// The drive's.
    fn list(&self, name: &[u8; 32]) -> Result<Option<Vec<u8>>, DriveError>;

    /// The names of the chunk lists that lie in the drive.
    ///
    /// # Errors
    ///
    /// The drive's.
    fn lists(&self) -> Result<Vec<[u8; 32]>, DriveError>;

    /// Applies the changes of the files and what `top` makes of the chunks in one entry, all together or not at all.
    ///
    /// # Errors
    ///
    /// As [`crate::encrypted::NameIndex::apply`].
    fn apply_with(&self, changes: Vec<IndexChange>, top: &mut dyn OnTop) -> Result<Landed, DriveError>;
}

/// The path of a file of the index of the chunks.
pub(crate) fn in_chunks(name: &str) -> String {
    format!("{CHUNKS}/{name}")
}

/// The path of a chunk list.
pub(crate) fn of_list(name: &[u8; 32]) -> String {
    format!("{LISTS}/{}", crate::crypto::to_hex(name))
}
