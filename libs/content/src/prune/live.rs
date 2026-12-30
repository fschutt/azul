//! What the files need.

use core::fmt;
use std::collections::BTreeSet;

use azlin_keys::SpaceId;

use crate::{
    ids::{ChunkId, ChunkRef},
    index::EntryAt,
    pointer::{ChunkList, Decoded},
};

/// The chunks that one version of a file needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Needs {
    chunks: Vec<ChunkId>,
    /// The object with the list of the chunks, when the file has too many for its pointer.
    list: Option<[u8; 32]>,
}

/// Why it is not known what a version needs. No pack is taken out then: it could be the one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unclear {
    /// A newer program wrote the version, in this form.
    Newer {
        /// The number of the form.
        form: u8,
    },
    /// The chunks of the file stand in an object of their own, and that was not read.
    ListNotRead,
    /// The list that was read has another number of chunks than the version says.
    OtherList,
}

impl fmt::Display for Unclear {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unclear::Newer { form } => write!(
                f,
                "a newer version of this program saved this file (form {form}), so it is not known what it needs"
            ),
            Unclear::ListNotRead => f.write_str("the list of the chunks of a large file was not read"),
            Unclear::OtherList => {
                f.write_str("the list of the chunks of a large file does not belong to this version")
            }
        }
    }
}

impl std::error::Error for Unclear {}

impl Needs {
    /// What a version needs: its content, its previews, its streams and what was derived from it. `list` is
    /// the opened list of a file with very many chunks.
    ///
    /// # Errors
    ///
    /// [`Unclear`].
    pub fn of(version: &Decoded, list: Option<&[ChunkRef]>) -> Result<Needs, Unclear> {
        let pointer = match version {
            Decoded::Current(pointer) => pointer,
            Decoded::Newer(form) => return Err(Unclear::Newer { form: *form }),
        };
        let mut chunks: Vec<ChunkId> = pointer.chunk_refs().map(ChunkRef::id).collect();
        let list = match (&pointer.chunks, list) {
            (ChunkList::Inline(_), _) => None,
            (ChunkList::Object(_), None) => return Err(Unclear::ListNotRead),
            (ChunkList::Object(named), Some(list)) => {
                if usize::try_from(named.count) != Ok(list.len()) {
                    return Err(Unclear::OtherList);
                }
                chunks.extend(list.iter().map(ChunkRef::id));
                Some(named.name)
            }
        };
        Ok(Needs { chunks, list })
    }

    /// The chunks.
    pub fn chunks(&self) -> impl Iterator<Item = &ChunkId> {
        self.chunks.iter()
    }
}

/// What all kept versions of a space need together, as of one entry.
///
/// It can be made only from all of them. A version that could not be read ends it:
///
/// ```
/// use azlin_content::{index::{EntryAt, NotRead}, prune::LiveChunks};
/// use azlin_keys::SpaceId;
///
/// let space = SpaceId::from_bytes([7; 16]);
/// let head = EntryAt::new(850).unwrap();
/// // The connection breaks while the versions are read.
/// let versions = [Err(NotRead::NotKnown)];
/// assert_eq!(LiveChunks::of(space, head, versions), Err(NotRead::NotKnown));
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveChunks {
    space: SpaceId,
    head: EntryAt,
    chunks: BTreeSet<ChunkId>,
    lists: BTreeSet<[u8; 32]>,
    files: Files,
}

/// Whether the space has files at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Files {
    /// One version or more is kept.
    Some,
    /// No version was handed in, and nobody has said that this is right.
    NoneSeen,
    /// The space keeps no version of any file, and the caller has said so.
    AllGone,
}

impl LiveChunks {
    /// `head` is the entry whose state was read. `versions` has every version of every file that the space
    /// keeps after this entry:
    ///
    /// - the files as they are;
    /// - the older versions and the deleted files, as long as the space keeps them;
    /// - every version under a lock, however old it is.
    ///
    /// Without a single version it is more likely that the list was not read than that a space with packs has
    /// no file. So a cleaning refuses such a set. [`LiveChunks::of_no_files`] is for the other case.
    ///
    /// # Errors
    ///
    /// The first error among the versions.
    pub fn of<E>(
        space: SpaceId,
        head: EntryAt,
        versions: impl IntoIterator<Item = Result<Needs, E>>,
    ) -> Result<LiveChunks, E> {
        let mut live = LiveChunks {
            space,
            head,
            chunks: BTreeSet::new(),
            lists: BTreeSet::new(),
            files: Files::NoneSeen,
        };
        for needs in versions {
            let needs = needs?;
            live.files = Files::Some;
            live.chunks.extend(needs.chunks);
            live.lists.extend(needs.list);
        }
        Ok(live)
    }

    /// For a space that keeps no version of any file: a person has removed them all, and the time in which
    /// they could be brought back is over. A cleaning then takes every pack out.
    #[must_use]
    pub const fn of_no_files(space: SpaceId, head: EntryAt) -> LiveChunks {
        LiveChunks {
            space,
            head,
            chunks: BTreeSet::new(),
            lists: BTreeSet::new(),
            files: Files::AllGone,
        }
    }

    /// For tests: files that need these chunks.
    #[cfg(test)]
    pub(crate) fn made_of(
        space: SpaceId,
        head: EntryAt,
        chunks: impl IntoIterator<Item = ChunkId>,
    ) -> LiveChunks {
        LiveChunks {
            space,
            head,
            chunks: chunks.into_iter().collect(),
            lists: BTreeSet::new(),
            files: Files::Some,
        }
    }

    /// Leaves out chunks that are lost for good.
    ///
    /// A cleaning refuses to begin when a file needs a chunk that no pack has, because then the index and the
    /// files may not belong together. When the device has looked everywhere and a person has heard which files
    /// are damaged, the cleaning goes on without these chunks.
    #[must_use]
    pub fn without_the_lost(mut self, lost: &BTreeSet<ChunkId>) -> LiveChunks {
        self.chunks.retain(|id| !lost.contains(id));
        self
    }

    /// The space.
    #[must_use]
    pub const fn space(&self) -> SpaceId {
        self.space
    }

    /// The entry whose state was read.
    #[must_use]
    pub const fn head(&self) -> EntryAt {
        self.head
    }

    pub(super) const fn files(&self) -> Files {
        self.files
    }

    /// Whether a kept version needs this chunk.
    #[must_use]
    pub fn has(&self, id: &ChunkId) -> bool {
        self.chunks.contains(id)
    }

    /// The chunks, in the order of their ids.
    pub fn iter(&self) -> impl Iterator<Item = &ChunkId> {
        self.chunks.iter()
    }

    /// The names of the lists that belong to files with very many chunks. They are objects of the repository
    /// and have to stay as long as the versions.
    pub fn lists(&self) -> impl Iterator<Item = &[u8; 32]> {
        self.lists.iter()
    }
}
