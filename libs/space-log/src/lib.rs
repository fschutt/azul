//! The log of a space: one signed entry for each time its head moves, and the check of an entry.
//!
//! The head of a space is a small value on a server. It has no signature, so it is only a hint where to look. What a device takes from
//! it, the files, the number and who changed them, stands in the entry that the head points to. The device that moved the head made that
//! entry and signed it.
//!
//! Example: Bob leaves the team on Monday and still has the old key of the space. On Tuesday he and a server put up a head without the file
//! `contract.pdf`. The key fits, so without a signature every computer would delete the file. Here each computer asks who signed the entry
//! and whether that person may write in the space, and refuses it.
//!
//! | module | what |
//! |---|---|
//! | [`names`] | the number, the hash and the name of an entry; the value of a head |
//! | [`body`] | what an entry says: the files, the packs, the author, the entry before it |
//! | [`kind`] | what an entry is, how many files it takes away, and what it did to each file |
//! | [`mod@entry`] | the signed bytes of an entry, made and read |
//! | [`space`] | what the check has to know of a space: who may write there, its new keys, its restores |
//! | [`places`] | whether the places that an entry names are in the lists of today, and how long a device waits for them |
//! | [`mod@check`] | from the opened bytes and the head to a [`Checked`], or a refusal |
//! | [`walk`] | whether a newer entry goes on from the one that this device took last |
//! | `links` | what an entry says about the ones before it; one bad entry stops nobody else |
//! | [`over`] | how a space goes on when its newest entry is a bad one |
//! | [`difference`] | what an entry did to the files, and above which number a person is asked |
//! | [`mod@part`] | the newest entry that two histories have in common |
//! | [`versions`] | the files that an entry touched: the list that it names |
//! | [`origins`] | who wrote a version, and the table that says so for the ones from long ago |
//! | [`new_key`] | what a new key of the space names, and what a node asks before it takes the key |
//! | `testkit` | people with keys and a log in memory, for tests; only with the feature of that name |
//!
//! # What a device does with a head
//!
//! 1. It fetches the entry that the head names, opens it with the key of the space and gives the bytes to [`check()`]. The answer is a
//!    [`Taken`] with a [`Checked`] in it, a [`Refusal`], or [`Unknown`] when something could not be read. Unknown is never "nothing new".
//! 2. It asks [`goes_on`] whether the entry has the last one that this device took ([`Remembered`]) in its history.
//! 3. It compares what each new entry says that it did with what it did ([`Walk::to_compare`], [`Checked::names_the_difference`]), and asks a
//!    person when too much is gone ([`Difference::asks`]).
//! 4. It takes the files, and keeps [`Walk::remember`] for the next time.
//! 5. It reads the lists of the new entries ([`Origins::read_on`]). From then on it can say who wrote each version of a file, and it shows
//!    the red banner over a version when nobody signed for it ([`Origins::who_wrote`]).
//!
//! When the last entry that it took does not count any more, or is in no history of the new one, it asks [`part()`] for the newest entry
//! that both have. From there it goes on, and what only this device has is offered again. So a file that a false entry took away comes
//! back. For the next time it keeps [`Parting::remember`]. When entries of this device still count and nothing says why the storage does not
//! have them, it goes on from nowhere and tells the person ([`Ours::Count`], [`Ours::CountUpTo`]).
//!
//! When the newest entry is a bad one, or stands on a bad one, a device of somebody who may write makes an entry that sets the files back to the
//! last good one ([`last_good`], [`Next::over`]). One is enough for everybody. The bad ones are left out ([`Walk::left_out`]), and the person
//! gets to see them.
//!
//! With every [`Unknown`] it calls [`Waits::heard`]. So an entry that names a place which there never was stops nobody for longer than ten
//! minutes.
//!
//! A device that is new in the space, or has lost its note, reads back to the newest checkpoint once ([`LookBack`]). Without that it could
//! not say after a restore what it has in common with the storage.
//!
//! # What this cannot do
//!
//! A device that remembers nothing, for example on its first day, cannot notice that a server shows it an older entry with its own old
//! number: the entry is real, and only a newer one would prove that it is old. The device knows of a newer one as far as the signed head of
//! the space's member list says so, which is at most ten minutes old (planning/architecture.md 5.9). A device that has taken an entry
//! before refuses every older one.
//!
//! Between the moment when somebody is taken out and the new key of the space nobody can say whether an entry of his came before the removal.
//! With a hacked server Bob can add changes until the new key is made, and they count. They carry his name, the managers get to see them
//! ([`to_name`]), and the old versions of the files stay. After the new key he can add nothing.
//!
//! A guest writes with a device of his own account, and that account says in its own log which devices it has. When it takes a device out,
//! entries that this device signs under an old place of that log still count in the space, until another entry of the same account names a
//! newer place, or until the owner of the space ends the guest's right.
//!
//! A device notes which entries it has come past, and some of them it only knows from the list of a checkpoint. That those lie in the log is
//! the word of the one who made the checkpoint. He may write in the space anyway.
//!
//! The time in an entry is what the clock of its author said. Nothing is decided by it.
//!
//! There is no file, no network and no clock in this crate. It builds for wasm32.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented,
        clippy::indexing_slicing
    )
)]
#![warn(missing_docs)]

pub mod body;
pub mod check;
mod codec;
mod cuts;
pub mod difference;
pub mod entry;
mod guests;
mod history;
pub mod kind;
mod links;
mod look_back;
pub mod names;
pub mod new_key;
pub mod origins;
pub mod over;
pub mod part;
pub mod places;
pub mod space;
#[cfg(any(test, feature = "testkit"))]
pub mod testkit;
pub mod versions;
pub mod walk;

pub use body::{Author, Before, Body, FilesRoot, Flaw, Home, Pack, Position, Sealed};
pub use check::{
    check, named_body, Checked, Contradiction, Next, NotTaken, Refusal, Taken, Unknown,
    MOST_LEFT_OUT,
};
pub use difference::{
    most_at_once, to_confirm, Asks, Difference, Files, SaysYes, Touched, WithAPasskey,
};
pub use entry::{MakeError, Written, ENTRY_V2};
pub use kind::{Kind, Losses, PathHash, Row};
pub use links::LeftOut;
pub use look_back::LookBack;
pub use names::{EntryName, EntryNumber, EntryRef, LogPoint, Replaced, ShownHead, UpTo};
pub use new_key::{
    may_name, to_name, Dated, HeadMove, LookedBack, MayWrite, Moves, NameAnother, SeenLate, ToName,
    WithTheKey,
};
pub use origins::{Doubt, NewTable, NoAuthor, NoTable, NotReadOn, Origins};
pub use over::{last_good, InBetween, LastGood, WhoDecides, OTHERS_FIRST_SECS};
pub use part::{part, Deletions, Ours, Part, Parting, PassedOver};
pub use places::{EndOfList, FirstHad, Fits, Waits, WhichList};
pub use space::{KeyChange, Members, Place, ReadSoFar, Space, Writer};
pub use versions::{FileVersion, ListFault, Lists, RowList, TooManyRows, VersionId};
pub use walk::{goes_on, Entries, FilesBefore, GoesOn, Remembered, Step, ToCompare, Walk};
