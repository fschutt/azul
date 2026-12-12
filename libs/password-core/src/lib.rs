//! AzPasswordManager's vault without azul types: what is kept and how, so that the unit tests need
//! no libazul and the same code can run in a headless process.
//!
//! ONE vault is ONE file, `keys/vaults/<uuid>.azvault`, and that file holds ONE SQLite database,
//! encrypted at rest:
//! - [`container`]: the file. The AZX header of `azlin-crypto` (kind, layout, suite, key id), a header
//!   anyone can read (the vault's name, the Argon2id cost, the key slots), a body sealed with
//!   XChaCha20-Poly1305 around the database image. A random data key seals the body; the master
//!   password (through Argon2id) and, per device, a key in the system keychain each seal that data
//!   key in a slot. Changing the master password rewraps one slot and copies the body. A file of an
//!   earlier build is read as it was written and made new by the first unlock.
//! - [`engine`] and [`schema`] and [`db`]: the SQLite on turso (pure Rust), in memory, and the tables
//!   (entries, folders, fields, attachments, history, versions, settings, tombstones, a schema
//!   version). The image goes in and out as bytes; no plaintext file is ever written.
//! - [`file`]: the calls the app makes (create, unlock, save, change the password, add or remove a
//!   device, merge a copy), bytes in and bytes out.
//! - [`merge`]: two copies of one vault become one, entry by entry (what a sync that ran on two
//!   devices at once needs).
//! - [`keychain`]: the device key's place and a fake of it for tests.
//! - [`memory`]: the free memory of the device, asked before an Argon2id run, so that a device that
//!   cannot give the memory is told how much is needed and nothing is changed.
//! - [`migrate`]: the earlier JSON vault file (`.azkv`) becomes a container, once.
//! - [`export`]: the CSV export.
//! - [`crypto`] and [`model`]: the keys and the items.
//!
//! No network: nothing here opens a socket, resolves a name or reads a URL.

pub mod container;
pub mod crypto;
pub mod db;
pub mod engine;
pub mod export;
pub mod file;
pub mod keychain;
pub mod memory;
pub mod merge;
pub mod migrate;
pub mod model;
pub mod schema;

#[cfg(test)]
mod container_golden_test;
#[cfg(test)]
mod container_tests;
#[cfg(test)]
mod container_v2_test;
#[cfg(test)]
mod crypto_tests;
#[cfg(test)]
mod db_tests;
#[cfg(test)]
mod export_tests;
#[cfg(test)]
mod file_tests;
#[cfg(test)]
mod hostile_tests;
#[cfg(test)]
mod keychain_tests;
#[cfg(test)]
mod memory_test;
#[cfg(test)]
mod merge_tests;
#[cfg(test)]
mod migrate_tests;
#[cfg(test)]
mod model_tests;
#[cfg(test)]
mod scenario_tests;
#[cfg(test)]
mod testkit;
