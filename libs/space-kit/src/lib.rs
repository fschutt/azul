//! Azlin space-kit: spaces with members, roles, keys, versions, links and logs, over any drive of
//! azlin-storage that writes conditionally (a folder, an S3 bucket).
//!
//! A [`Service`] is a device's connection to an account. A [`Space`] is a store of files with its own
//! key and its own members. The Sync SDK is made of it, and an app can use it as it is.
//!
//! | module | what |
//! |---|---|
//! | [`service`] | connect, join, members, lockdown, the recovery code |
//! | [`space`] | roles, the key of a space and its change when a member leaves |
//! | [`versions`] | the versions of a file, restore |
//! | [`links`] | links with a password, an audience, dates and counts |
//! | [`log`] | logs in one order, and the audit |
//! | `people`, `chain` | the signed logs that say who is a member and who has which role |
//! | `uploads` | files from members that do not read, and from visitors of a link |
//!
//! # Who can read what
//!
//! **A member that was removed** (or a device, or every other device during a lockdown). It keeps
//! what it had: every file it downloaded, and the space keys up to that moment. With those keys and
//! access to the stored bytes it can still open files and versions written before it left. It opens
//! nothing written after: the space has a new key, sealed only to those who stayed. The new key is
//! the space's only through a manager's signature, so a removed member cannot bring in a key it
//! knows. The links it made end. It may know the URLs of links that others made while it was a
//! member: they open what the link names, which it could read then, and a link that takes files takes
//! them from it too. End those links as well when that matters.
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
//! link and no key. It can delete or withhold data and can show an old state; a device that has
//! seen a newer one refuses that. It cannot add a member, a role or a key.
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

mod chain;
mod keys;
pub mod links;
pub mod log;
mod people;
pub mod service;
pub mod space;
mod uploads;
mod util;
pub mod versions;

pub use links::{Audience, LinkDesk, LinkEvent, LinkInfo, LinkSettings, Notify, SharedFile, SharedLink, Visitor};
pub use log::{Line, Log};
pub use service::{AccountInfo, Host, MemberInfo, Service, JOIN_PREFIX};
pub use space::{Role, Space, SpaceMember};
pub use uploads::UPLOAD_MAX;
pub use util::Result;
pub use versions::{Restored, Version};

#[cfg(test)]
mod tests;
