//! The secrets of azci and AzWorkspace, so that both do the same thing.
//!
//! One owned handle, [`Secrets`], does everything:
//!
//! * stores: [`Secrets::stores`], [`Secrets::switch`], [`Secrets::connect`] (the token is
//!   checked first), [`Secrets::check_store`], [`Secrets::delete_store`];
//! * secrets: [`Secrets::list`], [`Secrets::versions`], [`Secrets::put`],
//!   [`Secrets::rotate`], [`Secrets::get`], [`Secrets::edit`], [`Secrets::exchange`],
//!   [`Secrets::delete_secret`], and [`Secrets::for_job`].
//!
//! The list of stores is `<root>/stores.json`, usually `~/.azlin/ci/stores.json`. It never
//! holds a secret. Tokens and root keys live in the system [`Keyring`], which the app
//! hands in. Servers and the local database are reached through a [`Transport`];
//! [`Builtin`] speaks HTTPS and SQLite inside the program.
//!
//! The crate prints nothing and asks nothing: "are you sure", the check that the user is
//! present before a value is shown, and who may see what are the app's. A [`SecretsError`]
//! says what happened; the app puts it into words.
//!
//! Encryption goes through azlin-crypto. A store of kind `azlin` or `libsql` has a 256 bit
//! root key in the keyring (suite 4). Each version of a secret has a data key of its own
//! and is encrypted with it (suite 3); the data key is wrapped with the root key. Both are
//! bound to the secret's scope, name and version. A Vault server encrypts its values
//! itself.
//!
//! For a server of kind `libsql` this machine remembers the newest version of each secret that it has seen (`<root>/seen.json`), and
//! takes no older one: [`SecretsError::Older`], [`SecretsError::Gone`].
//!
//! ```no_run
//! use azlin_secrets::{MemoryKeyring, Scope, Secrets, LOCAL_STORE};
//!
//! let root = std::path::Path::new("/home/me/.azlin/ci");
//! let secrets = Secrets::open(root, Box::new(MemoryKeyring::default()))?;
//! secrets.put(LOCAL_STORE, &Scope::Org, "DEPLOY_KEY", "the value")?;
//! let (version, value) = secrets.get(LOCAL_STORE, &Scope::Org, "DEPLOY_KEY")?;
//! assert_eq!((version, value.as_str()), (1, "the value"));
//! # Ok::<(), azlin_secrets::SecretsError>(())
//! ```

mod builtin;
mod connect;
mod error;
mod keyring;
mod name;
mod seal;
mod secrets;
mod seen;
mod sql;
mod stores;
mod transport;
mod vault;

pub use builtin::{block_on, is_held, Builtin};
pub use connect::{is_account_token, Access};
pub use error::{Result, SecretsError};
pub use keyring::{Keyring, KeyringError, MemoryKeyring, KEYRING_SERVICE};
pub use name::{check_name, looks_like_value, JobScope, Scope};
pub use secrets::{SecretInfo, Secrets, VersionInfo, Versions, SECRETS_PER_JOB};
pub use stores::{Caps, StoreEntry, StoreKind, DEFAULT_KEY_ID, LOCAL_STORE};
pub use transport::{HttpRequest, HttpResponse, Transport};
pub use zeroize::Zeroizing;

/// A new folder under `target/` for one test.
#[cfg(test)]
pub(crate) fn test_folder(name: &str) -> std::path::PathBuf {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/azlin-secrets-tests")
        .join(format!("{name}-{}-{now}", std::process::id()))
}

#[cfg(test)]
#[path = "servers_test.rs"]
mod servers_test;
