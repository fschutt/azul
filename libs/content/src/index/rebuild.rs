//! A new index from the packs themselves.
//!
//! Each pack has a sealed list of its chunks at its end. So an index that is damaged can be made again: a
//! device lists the packs of the space, reads the end of each and puts the lists together.
//!
//! What is missing then is noticed. A server can leave a pack out of its list, and one bad read can do the
//! same. So [`Rebuilt`] gives its index out only when every chunk that the files need is in it.

use std::collections::BTreeSet;

use azlin_keys::SpaceId;

use super::model::{Added, ChunkIndex, NotAdded, PackState};
use crate::{
    ids::{ChunkId, PackId, PackSummary},
    pack::{pack_id, pack_name, rebuild_entries, PackError, PackHeader, SealKey},
    prune::LiveChunks,
    units::PackLen,
};

/// What the index says of a pack, from its bytes. All of them are checked: the list of the chunks, the
/// content against its hash, and the padding.
///
/// # Errors
///
/// The pack is damaged, or it is sealed with another key.
pub fn summary_of(bytes: &[u8], space: &SpaceId, key: &SealKey) -> Result<PackSummary, PackError> {
    let entries = rebuild_entries(bytes, space, key)?;
    let len = PackLen::from_len(bytes.len()).ok_or(PackError::TooLong)?;
    let name = pack_name(bytes);
    Ok(PackSummary {
        id: pack_id(&name),
        name,
        len,
        class: PackHeader::parse(bytes, len)?.class,
        entries,
    })
}

/// An index that was made again from the packs, and what could not be used for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rebuilt {
    index: ChunkIndex,
    /// The packs whose list was not read, and those that the index did not take.
    pub left_out: Vec<(PackId, WhyLeftOut)>,
}

/// Why a pack is not in the new index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhyLeftOut {
    /// Its list was not read.
    NotRead(PackError),
    /// Its list cannot be true, or an entry has taken the pack out.
    NotAdded(NotAdded),
}

/// Makes the index of a space again.
///
/// `found` has every pack that the storage lists, with its summary or the reason why there is none.
/// `remembered` is an older index of the same space, if this device has a copy of one. Only two things are taken
/// from it, which no pack says about itself: which packs were taken out, and which places are false.
///
/// It goes into the next entry, once [`Rebuilt::index`] has found it complete. That entry writes all its objects and
/// leaves none of the old ones.
#[must_use]
pub fn rebuild(
    space: SpaceId,
    found: impl IntoIterator<Item = (PackId, Result<PackSummary, PackError>)>,
    remembered: Option<&ChunkIndex>,
) -> Rebuilt {
    let mut index = ChunkIndex::of_a_new_space(space);
    let mut taken_out = Vec::new();
    let mut falsely = Vec::new();
    if let Some(old) = remembered.filter(|old| old.space == space) {
        index.at = old.at;
        index.gone.clone_from(&old.gone);
        index.forgotten = old.forgotten;
        for (id, row) in &old.packs {
            if let PackState::Retired { at } = row.state {
                taken_out.push((*id, at));
            }
        }
        falsely.extend(old.false_places());
    }
    let mut left_out = Vec::new();
    for (id, summary) in found {
        let added = match summary {
            Ok(summary) if summary.id == id => index.add(&summary).map_err(WhyLeftOut::NotAdded),
            Ok(_) => Err(WhyLeftOut::NotAdded(NotAdded::OtherName)),
            Err(why) => Err(WhyLeftOut::NotRead(why)),
        };
        match added {
            Ok(Added::New | Added::Already) => {}
            Err(why) => left_out.push((id, why)),
        }
    }
    for (id, at) in taken_out {
        if let Some(row) = index.packs.get_mut(&id) {
            row.state = PackState::Retired { at };
        }
    }
    if let Some(at) = index.at {
        index.note_false(falsely, at);
    }
    index.divide();
    Rebuilt { index, left_out }
}

impl Rebuilt {
    /// The new index, when it has every chunk that a kept version of a file needs.
    ///
    /// # Errors
    ///
    /// The chunks that no pack has. The device asks the storage again for the packs that were left out. An
    /// index with holes would make it take the files for damaged on every other device too.
    pub fn index(self, live: &LiveChunks) -> Result<ChunkIndex, BTreeSet<ChunkId>> {
        let holes = self.index.holes(live);
        if holes.is_empty() {
            Ok(self.index)
        } else {
            Err(holes)
        }
    }
}
