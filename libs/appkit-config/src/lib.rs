//! The shared config of the Azlin apps, without a window and without libazul.
//!
//! This is the part of azlin-appkit that the storage engine (azlin-cloud-kit) and the command lines
//! link. It lives in its own crate so that libazul can contain the engine: azlin-appkit depends on
//! libazul (its `azul` feature), and a crate that libazul depends on must not depend on
//! azlin-appkit. azlin-appkit re-exports each module here under its old path, so
//! `azul_appkit::anchors::..` and `azul_appkit::azlin_config::..` still name the same items.
//!
//! - `anchors`: what a build believes: the update root key, the endpoints, and the test-hooks
//!   gate.
//! - `args`: the command-line switches.
//! - `azlin_config`: the shared config file (`~/.azlin/config.json`) and its sections.
//! - `data`: the per-user data layout.
//! - `operators`: the signed card of a storage operator other than Azlin, and what is pinned of one.
//! - `phrase`: a sentence as a key and its arguments, said in the language of the user.
//! - `update`: which version text a file name can carry.

pub mod anchors;
pub mod args;
pub mod azlin_config;
pub mod data;
pub mod operators;
pub mod phrase;
pub mod update;
