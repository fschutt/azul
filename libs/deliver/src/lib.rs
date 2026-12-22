//! `azlin-deliver`: the deliver side of `azdrive`, the program that runs on the user's own mail
//! server. The program is the crate `azlin-drive-cli`; this is its library, and `azdrive deliver` runs it.
//!
//! It reads new mail through Stalwart's JMAP (loopback only), seals each message to the team
//! drive's PUBLIC drop key ([`azlin_drop`]), writes the sealed file to the spool folder for the
//! sync side (`azdrive sync`), and, when the user chose so, deletes the message from Stalwart after
//! the drive has it and a read-back hash matched. The contract with the Workspace app is
//! `CONTRACT.md`.
//!
//! | module | what it holds |
//! |---|---|
//! | [`rules`] | `/etc/azlin/rules.json`: mailboxes, delete rule, delay, backlog choice, caps |
//! | [`dropfile`] | the drive's public drop key out of `/etc/azlin/drop.json` |
//! | [`jmap`] | the part of JMAP the program needs, behind a trait, and its HTTP client |
//! | [`http`] | a small HTTP/1.1 client for loopback addresses, with caps |
//! | [`journal`] | one line per step of a message, and the index rebuilt from it |
//! | [`spool`] | the hand-over folder to the sync side |
//! | [`engine`] | one pass: read acks, notice mail, seal, delete |
//! | [`status`] | `deliver-status.json` |
//! | [`check`] | `azdrive deliver check` |
//! | [`cli`] | the commands of `azdrive deliver` and their output |
//! | [`units`] | the text of the systemd unit (`azlin-deliver.service`) |
//!
//! No libazul, no threads of its own, no global state: the clock, the random source, the
//! free-space reading and the JMAP connection are handed in.

pub mod check;
pub mod cli;
pub mod disk;
pub mod engine;
pub mod http;
pub mod jmap;
pub mod journal;
pub mod dropfile;
pub mod place;
pub mod restore;
pub mod rules;
pub mod spool;
pub mod status;
pub mod time;
pub mod units;

#[cfg(test)]
mod fake_jmap;

#[cfg(test)]
mod cli_tests;
#[cfg(test)]
mod engine_tests;
#[cfg(test)]
mod http_tests;
#[cfg(test)]
mod jmap_tests;
#[cfg(test)]
mod journal_tests;
#[cfg(test)]
mod rules_tests;
#[cfg(test)]
mod spool_tests;
#[cfg(test)]
mod testdir;
#[cfg(test)]
mod time_tests;
