//! Azlin space-kit: spaces with members, roles, keys, versions, links and logs, over any drive of
//! azlin-storage that writes conditionally (a [`ServiceFolder`], an S3 bucket).
//!
//! A [`Service`] is a device's connection to an account. A [`Space`] is a store of files with its own
//! key and its own members. The Sync SDK is made of it, and an app can use it as it is.
//!
//! | module | what |
//! |---|---|
//! | [`service`] | connect, join, members, join codes, lockdown, the recovery code |
//! | [`codes`] | how a join code stands, who let somebody in, and the note of a second use |
//! | [`folder`] | a folder that several programs write, as the drive of an account |
//! | `guard` | the drive a member writes to: it asks before each write |
//! | [`space`] | roles, the key of a space and its change when a member leaves |
//! | [`versions`] | the versions of a file, restore |
//! | [`links`] | links with a password, an audience, dates and counts |
//! | [`log`] | logs in one order, and the audit |
//! | [`documents`] | a document several people write: permission links, its key, its log, who has it open |
//! | [`desk`] | a document's folder, served by the device it lies on to somebody with a link |
//! | [`held`] | files whose sender may not send any more: a manager decides |
//! | `people`, `chain` | the signed logs that say who is a member and who has which role |
//! | `places` | what the two have in common: numbered files, what is passed over, how a damaged log is fixed |
//! | `uploads` | files from members that do not read, and from visitors of a link |
//! | `azlin` | the logs of a space on an Azlin storage, whose members and keys the metadata group keeps (feature `azlin`) |
//!
//! # Who can read what
//!
//! **A member that was removed** (or a device, or every other device during a lockdown). It keeps
//! what it had: every file it downloaded, and the space keys up to that moment. With those keys and
//! access to the stored bytes it can still open files and versions written before it left. It opens
//! nothing written after:
//!
//! - From the moment of the removal no write begins under a key it has: the space takes no file, no log
//!   line and no link until it has a new key, sealed only to those who stayed. A file that was being
//!   written at that moment is finished under the old key.
//! - A manager's device makes that key: the one that removes, else the next one that opens the space.
//!   [`Service::remove_member`] names the spaces that wait. A space whose managers are all gone gets the
//!   owner of the account as its manager, in that call or when a device of the owner connects next.
//! - The new key is the space's only through a manager's signature, so a removed member cannot bring in
//!   a key it knows. Its own signature counts for nothing once the removal has gone over the spaces: each chain
//!   gets an entry from after it, and each log a line. In the moment before, a removed device could still add an
//!   entry to a chain where it had a say, or a line to a log that it wrote; when the
//!   program stopped there, until an owner connects again or a manager opens the space. The audit shows the entry.
//! - The links a removed member made end. Those made on a removed device are read on. They take files only
//!   when the same member replaced the device by another one, and did not say that it is stolen
//!   (`at_once` in [`Service::remove_device`]). The join codes made on it are over. A
//!   device that joined with such a code before is a device like any other: look at the list
//!   ([`Service::devices`]) and remove it, too.
//! - What it had sent when it went is kept, what it sends afterwards is not taken. A manager that removes it signs
//!   a list of the files that landed in that very moment, each with its hash (`uploads`, "When somebody goes"). In
//!   that moment, between the entry of the removal and the list, a program that asks nobody could still add a file
//!   as if it had sent it a moment before. Where there is no such list a file is held until a manager decides
//!   ([`held`]). Whoever is gone can send such files for ever, and sees none of them taken in by itself.
//!
//! What stays open to it: the names of spaces and members, also of those that come later, because the
//! key for names is one for the life of the account; how many spaces and members there are; and the URLs
//! of links that others made while it was a member. Those open what the link names, which it could read
//! then, and a link that takes files takes them from it too. End those links as well when that matters.
//!
//! What must not happen to those who stay: the only device of a member is not removed, because nobody could
//! join as that member again, and nobody goes who has the only key of a space, unless the caller says so.
//! A recovery code has every key, so make one. It ends with the rank of the owner who set it; that is refused while
//! only the code opens some space.
//!
//! **An owner** has every right in the account. There can be several ([`Service::set_rank`]), and one always stays. An owner who gives up the
//! rank keeps the roles that it has in the spaces, and the spaces that it made stay as they are.
//!
//! **Whoever has a join code** that nobody used has the keys that were in it, when it was for a further
//! device ([`Service::invite_device`]). So such a code counts as a device: when it is taken back, too old,
//! or its maker is gone, the spaces get new keys. A code lasts seven days. The device that joins says itself
//! what day it is, so a code ends for good when any device of the account connects after its last day.
//!
//! **Whoever has a recovery code** opens every space, and cancels a lockdown. When a code is replaced
//! the spaces get new keys, which the old one does not open.
//!
//! **Whoever has a link** reads the files the link names, as they were when it was made: their names
//! below the shared folder, sizes and bytes, and nothing else of the space. A password or named
//! people are part of the key: without them the URL opens nothing. Dates, counts and revoking are
//! kept by whoever hands out the bytes. They do not take back what was downloaded, and a visitor
//! who reads the stored bytes past the desk (a shared folder on disk) is not held by them. A
//! preview-only link and a watermark are obeyed by the program, not enforced.
//!
//! **The server** (or whoever reads the folder) sees sizes, times, how many spaces, members and
//! devices there are, who (by random id) has which role in which space, and the options and counters
//! of links. It sees no file name, no path, no content, no name of a space or a member, no title of a
//! link and no key. Whoever can write there can
//!
//! - delete or withhold everything. A device puts back what is gone or damaged of the list of members, of a chain and of a log, as
//!   far as it has read it. Files and the index are not put back. What lies there and does not hold stops nobody (`places`);
//! - show an old state to a device that never saw a newer one. A device that has seen more of a log, of a
//!   chain or of the list goes on with what it has seen, and refuses an older index. Nobody takes an index from before the last key change;
//! - change the counters of a link, and bring back one that only gives files out and was revoked, while its
//!   maker still shares in the space. The end of a link that takes files is signed: nobody takes it back. One
//!   that a count, a date or idle time ended can take files again. It cannot change what a link names, for whom,
//!   or until when: the key of the content is sealed for exactly those terms, so a record with others does not
//!   open with the URL. Nor can another member, who has a signature that holds.
//!
//! It cannot add a member, a device, a role, a space, a key or a link.
//!
//! **A viewer** holds the key of the space, because reading needs it. That it does not write is kept
//! by this program and, where there is one, by the server's credentials, not by the key: a member
//! who changes the program and can write to the stored bytes can write files. An uploader holds no
//! key at all.
//!
//! **The first device** of an account has no one to vouch for the service. The first connection to
//! an empty service makes the account; every later device is told the account by its join code.
//!
//! Every key and signature is of azlin-crypto's strong suite (hybrid: classical and post-quantum).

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

#[cfg(feature = "azlin")]
pub mod azlin;
mod chain;
pub mod codes;
pub mod desk;
pub mod documents;
pub mod folder;
mod guard;
mod guest_lists;
pub mod held;
mod keys;
pub mod links;
pub mod log;
mod names;
mod older;
mod own_index;
mod people;
mod places;
pub mod service;
pub mod space;
mod uploads;
mod util;
pub mod versions;

pub use codes::{CodeState, SecondUse, UsedCode};
pub use desk::{Answer, Desk, FarFolder, Question, WhichKey};
pub use documents::{Document, DocumentLine, DocumentLink, DocumentLinkInfo, FrameKeys, Here, Right, Writer};
pub use folder::ServiceFolder;
pub use held::{HeldFile, Why};
pub use links::{Audience, LinkDesk, LinkEvent, LinkInfo, LinkSettings, Notify, SharedFile, SharedLink, Visitor, LINK_UPLOADS, LINK_UPLOAD_BYTES};
pub use log::{Line, Log, Written};
pub use own_index::{LostChanges, WhyLost};
pub use people::Rank;
pub use service::{AccountInfo, DeviceInfo, Host, Invitation, MemberInfo, Service, Unfinished, Work, CODE_BYTES, JOIN_PREFIX};
pub use space::{Role, Space, SpaceMember, Stamp};
pub use uploads::UPLOAD_MAX;
pub use util::Result;
pub use versions::{Restored, Version};

#[cfg(test)]
mod tests;
