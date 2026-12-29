//! The `.sdt` container of Azlin Pages, version 1 of the format, in the cut of CUT.md: one writer and one
//! reader. The writer packs a folder's files into one sealed container (AzDrive's "Package as page"); the
//! reader opens it with the secret of a key slot and reads bodies by arithmetic (azproxy's `serve`).
//!
//! Every primitive (hash, key derivation, AES-256-GCM, the key slots and the signature of suite 1 and of suite 3)
//! is reached through `azlin-crypto`, in `suite.rs`, under the numbered suite of the prelude: no primitive is
//! named anywhere else, and a later suite is a new arm there. The keys this build makes are of suite 3. What version 1
//! of the format has and this cut leaves out is refused with `sdt-not-in-cut` and a sentence, never guessed; the list is
//! in CUT.md.
//!
//! The crate holds no global state and reads no environment: the limits are a value ([`Limits`]), the
//! clock is a number the caller passes, the random source is a parameter.

#![forbid(unsafe_code)]

pub mod access;
pub mod addresses;
pub mod app;
pub mod appdesc;
pub mod appdesc_write;
pub mod asks;
pub mod browser_check;
pub mod builds;
pub mod compared;
pub mod convert;
pub mod custody;
pub mod error;
pub mod fate;
pub mod filelock;
pub mod folder;
pub mod framework;
pub mod hashed;
pub mod json;
pub mod jsontree;
pub mod keys;
pub mod limits;
pub mod manifest;
pub mod meta;
pub mod network;
pub mod pack;
pub mod pack_checks;
pub mod pack_room;
pub mod pack_walk;
pub mod package;
pub mod pageroutes;
pub mod partfile;
pub mod parts;
pub mod path;
pub mod pattern;
pub mod prelude;
pub mod proxy;
mod rd;
pub mod reader;
pub mod recognise;
pub mod sdtfile;
pub mod sent;
pub mod sig;
pub mod sitefile;
pub mod sitefill;
pub mod setups;
pub mod sitekeys;
pub mod sitemeta;
pub mod sitemeta_run;
pub mod sitemeta_web;
pub mod siteschema;
pub mod source;
pub mod starters;
pub mod statements;
pub mod suite;
pub mod templates;
pub mod text;
pub mod tomlite;
pub mod tree;
pub mod treewalk;
pub mod unzip;
pub mod updates;
pub mod workflow;
pub mod writer;
pub mod zip;

/// The random source the functions of this crate take, and the one of the operating system: re-exported so that a caller needs no
/// crate of its own for it.
pub mod rng {
    pub use azul_crypto::rng::{OsRng, Rng};
}

pub use app::{App, Declared, Runtime};
pub use error::{Kind, Result, SdtError};
pub use keys::{BridgeKey, OwnerKeys};
pub use limits::Limits;
pub use manifest::{Body, Enc, FileRow, Manifest};
pub use reader::{Container, OpenOptions, Verified};
pub use source::{Content, DiskFile, FileSource, ReadAt};
pub use suite::Suite;
pub use writer::{write, Build, Input, Keys, Recipient, Written};

#[cfg(test)]
#[path = "docs_test.rs"]
mod docs;

#[cfg(test)]
#[path = "fixtures_test.rs"]
mod fixtures;

#[cfg(test)]
#[path = "vectors_test.rs"]
mod vectors;
