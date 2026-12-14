//! The key that signs in to a server, named by a reference. A key is a file (`/home/me/.ssh/id_ed25519`), or a key that an
//! app keeps in the key store of the computer and reads into memory for one call (`store:azlin-workspace-ssh-main-3f9a`). The
//! reference is a path in the record of a proxy (`proxies/NAME`, the line `key ...`) and in the target of an ssh call, so
//! nothing that passes it on changes: a file is a path, and a key in the key store is the path `store:NAME`, which no file
//! of this program has (every key file of a record is made absolute).
//!
//! A transport that reads keys from the key store (the one of AzWorkspace) takes the name from the reference. The ssh of this
//! computer cannot: it reads a file, and says so in a sentence ([`crate::remote::describe`]).

use std::path::{Path, PathBuf};

/// What starts the reference of a key in the key store.
pub const STORE_PREFIX: &str = "store:";
/// The longest name of a key in the key store.
pub const STORE_NAME_MAX: usize = 200;

/// The reference of the key `name` of the key store.
#[must_use]
pub fn store_key(name: &str) -> PathBuf {
    PathBuf::from(format!("{STORE_PREFIX}{name}"))
}

/// The name of the key in the key store that `key` refers to; `None` for a key file.
#[must_use]
pub fn store_name(key: &Path) -> Option<&str> {
    key.to_str()?.strip_prefix(STORE_PREFIX)
}

/// Whether `name` can name a key of the key store: letters, digits, `.`, `_` and `-`, at most [`STORE_NAME_MAX`].
#[must_use]
pub fn valid_store_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= STORE_NAME_MAX && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

#[cfg(test)]
#[path = "sshkey_test.rs"]
mod tests;
