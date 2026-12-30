//! How an account goes for good (planning/architecture.md section 5.17 "Deleting an account on request").
//!
//! Anna asks for her account to be deleted. For 14 days she can take that back. Then all of it goes from the servers: her files, her links,
//! her keys, her devices. This crate decides what goes and in which order, and what has to stay.
//!
//! 1. [`order`]: without the signed order in the team log no server erases an account. An unpaid account stays.
//! 2. [`propose`]: the leader of the metadata group asks the clocks once more before it begins (`azlin-timeguard`).
//! 3. [`steps`]: the work goes in small steps, each one entry of the metadata log, so the group answers others in between. After a power cut
//!    the next step goes on where the last one ended.
//! 4. [`spaces`]: a space on which a legal hold or a compliance lock lies stays until that ends. The law asks for it.
//! 5. [`journal`]: one line stays for each erased account: its number, the version of its last paper about the payment, the day. When the
//!    servers are set back to a copy from before the deletion, this line keeps the account closed until the operator signs that it goes once
//!    more. The same file has a line for each device, each person and each key that was taken out of an account, and one for the newest ways
//!    back of a person, so that a stolen phone or a lost printed code does not come back with the copy.
//!
//! The keys go first. Example: the power goes off after the first step. The names of all members are still on the disks, sealed, and the key
//! that opens them is gone.
//!
//! The entries of the team log stay. They are a chain, and other accounts hold on to its end. The names in them are sealed with that key.
//!
//! The crate reads no database and no clock. The registry is behind the trait [`Store`], and the time comes from the entry of the metadata
//! log, so every server takes the same rows away.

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

pub mod journal;
pub mod order;
pub mod parts;
pub mod propose;
pub mod spaces;
pub mod steps;
pub mod store;

pub use journal::{
    standing, Erased, Journal, JournalFault, KeyHalf, Out, SetOfWays, Standing, There, Ways, Who,
};
pub use order::{due_order, DueOrder, NotDue};
pub use parts::{LastPart, Leaves, OncePart, Part, SpacePart, Table};
pub use propose::{propose, Ask, Command, NotProposed, Proposal};
pub use spaces::{Hold, Kept, KeptWhy, LockPage, LockSeen, Mark, MarkTooLong, Next};
pub use steps::{
    begin, begin_again, go_on, EraseFault, Erasing, NotAgain, NotBegun, Rows, Stage, Went,
};
pub use store::{AccountIs, AccountNow, Left, Store, Took};

#[cfg(test)]
mod hygiene_test;
#[cfg(test)]
mod story_test;
#[cfg(test)]
mod testing;
