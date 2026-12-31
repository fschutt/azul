//! Who belongs to the team of another account, shown by the storage and checked by whoever asked
//! (planning/architecture.md section 5.12 "Guests").
//!
//! A company shares a folder with Carol, who has an account of her own. Every entry of the folder's log is
//! signed by a device, and only the log of a team says which devices belong to it. Nobody reads the team log
//! of another account. So Carol's program asks for Anna's laptop with `member_get`, and Anna's program asks
//! for Carol's phone.
//!
//! ## The two proofs
//!
//! 1. **She came.** The signed entry that brought the person in, the one with which she joined, the one that
//!    added the device, and the same for everybody who signed one of these, back to the first entry of the
//!    account. The hash of that first entry is what the invitation named. Whoever has the servers can sign
//!    heads, and he cannot sign one of these entries.
//! 2. **She is still there.** Her row under the root in the signed head of the log. The rows of those who
//!    brought her in are shown as well, so an administrator who has left cannot bring anybody in with his old
//!    key.
//!
//! Both are needed. With the head alone a hacked server adds a device that nobody has let in. With the entries
//! alone it leaves out the one that takes somebody out.
//!
//! ## What a hacked server can still do
//!
//! It can hide the newest removal for as long as it sends old heads, which are taken for 10 minutes. It can
//! hide it longer only from somebody who gets no later place from anywhere else: the next key of the space
//! names how far the log of each account goes, and [`Account::must_reach`] takes that. And it can sign a wrong
//! root. The members compute the root themselves ([`compare`]), so that is a lie with a signature under it.
//!
//! ## What a guest learns
//!
//! The numbers and keys of the people who write in the space and of those who brought them in, and which of the
//! space's groups they are in. An invitation names the groups in it, so he sees the numbers of these too. He
//! sees no name: they are sealed beside the entry, and the answer leaves them out. That somebody is not there is
//! shown by two rows of others, and these come closed, as two hashes each.
//!
//! ## The key to which something is sealed for a guest
//!
//! Anna's laptop makes the next key of the folder, and Carol has to get it. The row of Carol names the entry that brought her
//! newest key, the id of that key, and whether it is still good. The answer brings the entry, which one of her own devices has
//! signed, and the public key is taken only from there ([`Account::key_now`]). So a hacked server can hold back her newest key
//! for as long as it can hold back that she has left, and it cannot put its own key in the place of hers.
//!
//! ## The third proof: a right has ended
//!
//! A server tells Anna's laptop that it is out, and to delete everything on its disk. The laptop does nothing of that
//! kind on the word of a server. It asks for the signed entry with which Carl took it out, and for the ones that show that
//! Carl may do so ([`Reader`]). The same entries show who opened a file request, to somebody who may send files to it and
//! read nothing. What such a proof cannot show stands in `right.rs`.
//!
//! ## The parts
//!
//! - [`Account`]: what a device knows of one other account. It takes answers and says who stood how at which
//!   place, for `azlin_spaces::Writers`.
//! - [`show`]: the answer, made out of the state of a team and its entries. For the node.
//! - [`compare`]: whether a signed head has the root of the team as a member has read it.
//! - [`Reader`]: whether a right ended, and who opened a file request. For the device.
//! - [`show_out`], [`show_out_of_a_space`], [`show_request`]: the entries for it. For the node.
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

mod account;
mod by_orders;
mod entries;
mod line;
mod order;
mod own;
mod refuse;
mod right;
mod right_show;
mod right_space;
mod show;
mod show_groups;
mod take;
#[cfg(feature = "testkit")]
#[allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing)]
pub mod testkit;

pub use account::{Account, KeyNow};
pub use own::{compare, OwnRoot};
pub use refuse::{NoProof, SignedLie, WhoIsWrong};
pub use right::{Disk, Heads, Me, OrderedBy, Out, OwnList, OwnLog, Reader, What};
pub use right_show::{is_out, show_out, show_out_of_a_space, show_request, RightEntries, RowSays};
pub use right_space::{MadeBy, OutOfSpace};
pub use show::{show, NotShown, LOOK_BACK_MOST};
pub use take::{Head, Keys};
