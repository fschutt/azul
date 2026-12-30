//! Files below an opened folder, reached without following a link.
//!
//! A program that works in a folder where somebody else can write must not trust the paths in it. Example: a CI job leaves the link
//! `reports -> ~/Library/LaunchAgents` in its folder. A copy with `std::fs` to `reports/new.plist` then writes a file into the folder of the
//! person who started the job. Here a folder is opened once, and every step goes from the open folder to one name in it. A name that is a link
//! ends the step.
//!
//! - [`Foreign`] is an open folder that somebody else can write in, and [`Rel`] is a checked path below it. A `Foreign` gives no path back, so
//!   a call of `std::fs` on it does not compile. New code uses these two.
//! - [`Root`] and [`Dir`] are the walks of a folder that a person syncs. Which name may be made there is asked of the key ([`keys`]).
//! - [`Ways`] asks the disk whether a folder has the name of the key, or only opens for it.
//! - [`theirs::Folder`] is the layer below `Foreign`, for a service that works with bytes as names.
//! - [`win`] and [`name`] hold what Windows does differently, as values that are tested on every system.

/// What a probe of this computer could not answer, and the posture of the check that asked.
pub mod cap;
/// What a key says of itself before it becomes a path below a [`Root`].
pub mod keys;
/// What one name of a path may be on each system.
pub mod name;
mod root;
/// The name of a file in a shared folder, for whoever writes one and whoever reads one.
pub mod shared;
/// Whether a folder has the name that a key gives it: a disk can open one folder for two names.
mod ways;
/// What std does not tell on Windows; the numbers in it are tested on every system.
pub mod win;

#[cfg(any(unix, windows))]
mod foreign;
/// The text of a link that stays in its folder.
#[cfg(any(unix, windows))]
mod link;
#[cfg(any(unix, windows))]
mod rel;
/// The two ways out of a [`Foreign`], for the crates that start a program in it.
#[cfg(any(unix, windows))]
pub mod start;
#[cfg(windows)]
mod sys_windows;
/// The folder of a program that is not trusted, step by step from the open folder.
#[cfg(any(unix, windows))]
pub mod theirs;

#[cfg(any(unix, windows))]
pub use foreign::{Copied, Copying, Foreign, LeftOut, Modes, NotWalked, Over, Stopped, Time, Walk, Walked, Who};
#[cfg(any(unix, windows))]
pub use link::{InnerLink, NoInnerLink, WhyOut, LONGEST_LINK};
#[cfg(any(unix, windows))]
pub use rel::{NoRel, Rel, WhyGit, WhyNot, MOST_NAMES};
pub use root::*;
pub use shared::{BadName, Meaning, NameRead, SharedName, WhyNever};
pub use ways::{OtherName, Reached, There, Ways};
#[cfg(any(unix, windows))]
pub use theirs::Cleared;

#[cfg(all(test, unix))]
mod root_test;
