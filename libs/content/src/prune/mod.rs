//! Cleaning up: packs that no file needs go, and packs with little in them are put together.
//!
//! Only a device of the space can do this. The storage sees sealed packs and does not know what lies in
//! them.
//!
//! # What must not happen
//!
//! A pack is deleted that a file still needs. Example: a laptop works out that no file needs pack 7, and
//! goes to sleep. Meanwhile Bob saves a file, and a chunk of it lies in pack 7 already. The laptop wakes up
//! after two weeks and deletes pack 7. Now Bob's file has a hole.
//!
//! So the order of the steps is fixed, and [`Cleaning`] knows no other:
//!
//! 1. The device reads the newest entry of the space, its index, and every version of a file that is kept
//!    ([`LiveChunks`]). When one version cannot be read, there is no cleaning.
//! 2. What is still needed of a pack is copied into a new pack, and enough servers sign that they hold it
//!    ([`Safe`](crate::index::Safe)).
//! 3. A new entry says that the old packs are out of use. The storage takes it only on top of the entry of
//!    step 1. If Bob was faster, it is refused, and the cleaning begins again with his file in it.
//! 4. Only now the old packs may be deleted. From step 3 on no device uses a chunk of them for a new file
//!    ([`Work`](crate::dedup::Work)), so it does not matter how much later that is.
//!
//! Step 4 names packs that an entry has taken out, and no others. That holds for what a broken upload has left
//! too. Such a pack is first taken out by an entry, although none ever used it. If the upload was not broken and
//! its device only slept, that device now learns that it has to store the content again.
//!
//! An Azlin storage looks once more by itself: it refuses to delete what a head, a link or a conversation
//! needs, and it can bring back what was deleted for at least 14 days. A bucket at another provider and a
//! folder do what they are told. There a pack stays for [`GRACE`] after it was taken out.
//!
//! # When it is interrupted
//!
//! There is no list of unfinished work. What was done stands in the newest index and in the storage, so any
//! device can go on:
//!
//! | interrupted after | what is left | who clears it up |
//! |---|---|---|
//! | a new pack was stored | a pack that no entry has used | any cleaning after 14 days, from the list of the storage |
//! | one of several entries | the packs that the others would have taken out | the next cleaning, from step 1 |
//! | the new entry | packs that are out of use | step 4 of the next cleaning |
//! | some of the deletions | the others | step 4 of the next cleaning |
//!
//! Two devices can clean at the same time. One of them comes second at step 3 and begins again.
//!
//! # A full account
//!
//! Putting packs together needs room for the new pack before the old ones go. So the packs that no file
//! needs at all are taken out and deleted first. An entry needs a little room too, for the parts of the index that it
//! changes. In a space of a million chunks with many old packs these can be all 8,000 parts, 50 MB.
//!
//! So a cleaning looks how much the place takes ([`Takes`]), and cuts its work into as many entries as it needs. Each of
//! them fits, and gives more room than it takes, so the next one can be larger. The emptiest packs come first. When not
//! even the smallest piece fits, the cleaning ends without an error ([`Ended::NoRoom`]), and what was freed by then is
//! free. New files stop one pack before the end of the plan, so that this does not happen ([`Write`]).
//!
//! # The log of the space
//!
//! The entries of the log and their lists are objects beside the packs. An entry has to stay as long as one
//! version of a file that it brought is kept, or nobody could say any more who wrote that version.
//! [`old_objects`] says which may go.
//!
//! | file | what |
//! |---|---|
//! | `live.rs` | [`LiveChunks`]: what the kept versions need |
//! | `plan.rs` | [`Plan`]: which packs go, and which are put together |
//! | `clean.rs` | [`Cleaning`]: the steps in their order |
//! | `fit.rs` | how much one entry does, so that it fits |
//! | `room.rs` | [`Takes`] and [`Write`]: which writes a full account still takes |
//! | `objects.rs` | [`old_objects`]: what of the log may go |

mod clean;
mod fit;
mod live;
mod objects;
mod plan;
mod room;

#[cfg(test)]
mod clean_test;
#[cfg(test)]
mod large_test;
#[cfg(test)]
mod objects_test;
#[cfg(test)]
mod plan_test;
#[cfg(test)]
mod room_test;

pub use clean::{
    Answer, Became, Cleaning, Deleted, Ended, Judge, Listed, Place, Published, Report, SealKeys,
    Stamps, Step, StoreAnswer, WhyNotUsed, WrongAnswer, GRACE,
};
pub use live::{LiveChunks, Needs, Unclear};
pub use objects::{old_objects, InUse, NotJudged, Object, OldObjects, Stands, LOG};
pub use plan::{Job, NoCleaning, Plan, Rest, Rules, Why};
pub use room::{Room, Takes, Write, KEPT_FREE};
