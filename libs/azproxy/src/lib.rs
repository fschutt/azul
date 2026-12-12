//! azproxy, the mini PageProxy: the program that serves the newest verified version of a `.sdt` file as
//! plain static HTTP. See `azproxy help`, and `libs/sdt/CUT.md` for the format it reads.
//!
//! The pieces, from the bottom: `strict` (the small text files), `limits`, `config`, `place`, `store` (the state
//! folder of a proxy), `status`; `site` (a decoded version and its index), `http` and `server` (the listener);
//! `sync` (one look at the place and the rules for taking a file), `runner` and `serve` (the loop);
//! `commands` (keygen, print-unit, probe, status); `home` (what the owner's computer keeps), `connect`, and,
//! with the feature `install`, `remote` and `install` (the part that reaches a server over ssh).

#![forbid(unsafe_code)]

pub mod args;
pub mod certs;
pub mod cli;
pub mod clock;
pub mod commands;
pub mod config;
pub mod connect;
pub mod der;
pub mod drive;
pub mod help;
pub mod home;
pub mod http;
#[cfg(feature = "install")]
pub mod install;
pub mod limits;
pub mod package;
pub mod place;
pub mod random;
#[cfg(feature = "install")]
pub mod remote;
pub mod runner;
pub mod serve;
pub mod server;
pub mod site;
pub mod status;
pub mod store;
pub mod strict;
pub mod sync;
pub mod tls;
pub mod unit;

#[cfg(test)]
#[path = "fixtures_test.rs"]
mod fixtures;
#[cfg(test)]
#[path = "pki_test.rs"]
mod pki;
#[cfg(all(test, feature = "install"))]
#[path = "scripted_test.rs"]
mod scripted;
