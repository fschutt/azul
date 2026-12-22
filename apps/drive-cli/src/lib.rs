//! `azdrive`: the one program of the user's own mail server, with two sides (`azdrive deliver` and
//! `azdrive sync`, see [`app`]). This crate is the sync side and the program's entry; the deliver
//! side is the library of `azlin-deliver`.
//!
//! The sync side watches the spool folder for sealed mail files (`<name>.azx`), uploads each to the team
//! drive under `.azlin/drop/<name>` with azlin-storage (a big file in resumable parts), reads the
//! object back and compares it byte for byte with its own file, and only then writes
//! `<name>.ack`, the file that lets the deliver side delete the mail from Stalwart. It never
//! deletes a sealed file and never opens one: it holds no key.
//!
//! | module | what it holds |
//! |---|---|
//! | [`app`] | the program: `deliver`, `sync` and `version`, and which side runs |
//! | [`link`] | `/etc/azlin/drive.json`: the endpoint, the bucket, the credentials |
//! | [`transport`] | the HTTP client under the drive (ureq, rustls, no libazul) |
//! | [`upload`] | one pass: upload, read back, ack, notes, backoff |
//! | [`status`] | `sync-status.json` |
//! | [`check`] | `azdrive sync check` |
//! | [`cli`] | the commands of the sync side and their output |
//! | [`units`] | the text of the systemd unit |
//! | [`tools`] | the commands for people and scripts: `put`, `get`, `ls`, `rm`, `login`, `keygen`, the help |
//! | [`monitor`] | `azdrive monitor`: the look at the server once a minute, the ring file, the unit and the timer |
//! | `cloud` (feature `cloud`) | `azdrive cloud <verb>`: the account and the encrypted files of an Azlin drive, the verbs of the former `azcloud` |
//!
//! No global state: the clock and the opener of the drive are handed in.

pub mod app;
pub mod check;
pub mod cli;
#[cfg(feature = "cloud")]
pub mod cloud;
pub mod link;
pub mod monitor;
pub mod status;
pub mod time;
pub mod tools;
pub mod transport;
pub mod units;
pub mod upload;

#[cfg(test)]
mod app_tests;
#[cfg(test)]
mod cli_tests;
#[cfg(test)]
mod link_tests;
#[cfg(test)]
mod loopback_tests;
#[cfg(test)]
mod mem_drive_tests;
#[cfg(test)]
mod monitor_tests;
#[cfg(test)]
mod s3_stub;
#[cfg(test)]
mod testdir;
#[cfg(test)]
mod tools_backup_tests;
#[cfg(test)]
mod tools_detect_tests;
#[cfg(test)]
mod tools_engine_tests;
#[cfg(test)]
mod tools_files_tests;
#[cfg(test)]
mod tools_harness;
#[cfg(test)]
mod tools_hook_tests;
#[cfg(test)]
mod tools_snippet_tests;
#[cfg(test)]
mod tools_host_key_tests;
#[cfg(test)]
mod tools_login_tests;
#[cfg(test)]
mod tools_perm_tests;
#[cfg(test)]
mod tools_reference_tests;
#[cfg(test)]
mod tools_restore_tests;
#[cfg(test)]
mod tools_spec_tests;
#[cfg(test)]
mod transport_tests;
#[cfg(test)]
mod upload_tests;
