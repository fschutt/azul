//! The index of a space's chunks: which chunk lies in which pack, and which packs the files need.
//!
//! A file is cut into chunks, and the chunks lie in packs of about 4 MiB. The index says for each chunk
//! where it is, so a device knows without asking anybody that a chunk is stored already, and finds it
//! when somebody opens the file. The index belongs to the state of the files: it is stored in the
//! repository of the space, and each signed entry of the space's log leads to one state with one index.
//!
//! Example: a file of three chunks is stored in pack 7. Later two of the chunks are deleted, and a
//! cleaning copies the third one into pack 12. The file still says "pack 7", because a version of a file
//! never changes. The index says "pack 12", and what the index says counts ([`ChunkIndex::place_of`]).
//!
//! # A pack that was taken out does not come back
//!
//! A pack is in use, or it was taken out by an entry, or it is gone from the storage ([`PackState`]). It
//! never goes back to an earlier state. Whoever needs a chunk of a pack that was taken out stores the
//! chunk again, in a new pack with another name.
//!
//! The reason is a laptop that sleeps. It was about to delete pack 7, and wakes up after two weeks. If
//! somebody could have begun to use pack 7 again meanwhile, his file would now lose its content. As
//! nobody can, the old order is right however late it comes, also in a place where no server checks it.
//!
//! # An index that cannot be read
//!
//! It is an error ([`NotOpened`]) and never an empty index. With an empty one a device would upload
//! everything again and write an index over the good one that knows none of the files. A space that is
//! new gets its empty index from a call of its own, [`ChunkIndex::of_a_new_space`]. When the stored index
//! is really damaged, [`rebuild`] makes it again from the packs.
//!
//! # Two spaces
//!
//! An index belongs to one space. The id of a chunk is made with a secret key of the space, so the same
//! file has other ids in another space, and its chunks are stored there once more. If they were joined,
//! a member of one space could find out what lies in the other.
//!
//! | file | what |
//! |---|---|
//! | `model.rs` | [`ChunkIndex`] with its questions, and what an entry says about packs ([`PackChange`]) |
//! | `shard.rs` | into how many objects an index is cut, and their names |
//! | `wire.rs` | the bytes of these objects, written and read |
//! | `stored.rs` | which of them an entry has to write ([`ForEntry`]), and how much room that takes |
//! | `merge.rs` | two indexes that went on apart |
//! | `rebuild.rs` | a new index from the packs in the storage |

mod merge;
mod model;
mod rebuild;
mod shard;
mod stored;
mod wire;

#[cfg(test)]
mod merge_test;
#[cfg(test)]
mod rebuild_test;
#[cfg(test)]
pub(crate) mod samples_test;
#[cfg(test)]
mod shard_test;
#[cfg(test)]
mod stored_test;
#[cfg(test)]
mod wire_test;

pub use merge::{MergeReport, NotMerged};
pub use model::{
    Added, ChunkIndex, ChunkLoc, EntryAt, FalsePlace, NotAdded, OtherSpace, PackChange, PackInfo,
    PackIs, PackState, Safe, MOST_CHUNKS,
};
pub use rebuild::{rebuild, summary_of, Rebuilt, WhyLeftOut};
pub use shard::ShardName;
pub(crate) use stored::Bill;
pub use stored::{ForEntry, Objects};
pub use wire::{Fault, NotOpened, NotRead, NotSaved, Shards};
