//! The transport of AzCI is the default transport of the secrets library: HTTPS in the program (ureq with the TLS policy of
//! `azlin-tls`) and SQLite in turso (pure Rust). A machine reaches servers and its database files with the program alone.

pub(crate) use azlin_secrets::block_on;
pub use azlin_secrets::Builtin as Bundled;
