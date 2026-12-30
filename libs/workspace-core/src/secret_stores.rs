//! The stores of secrets, as the window sees them: the seam to the shared library `azlin-secrets`.
//!
//! A store keeps the VALUES of secrets (a Turso database, a vault, or the local file of the
//! machine). The window never keeps a value itself and never keeps a token or a root key: those
//! live in the system keyring behind the library. This file holds the types that cross the seam
//! and the two traits:
//!
//! - [`SecretStores`]: the stores, the active one, the secrets in a store. The library is the one
//!   that refuses (the active store cannot be deleted, a Turso account token is not accepted, a
//!   name or a size is over a cap, an edit is made against an old version). Its refusals come
//!   back as [`StoreError`], whose kinds are the library's, and [`StoreError::words`] turns them
//!   into words. The window does not check these again; it shows what the library says.
//! - [`UserCheck`]: the question to the person at this computer (Touch ID, the system's password
//!   dialog) before a value is shown. The library does not know it, so the window asks it.
//!
//! [`crate::secret_stores_fake`] has the stand-ins of both for the tests and the sample run. The
//! adapter to the real library is a second implementation of the same traits and holds no rule.
//!
//! A [`StoreError`] never carries a raw error text that is shown: the words say what happened and
//! what to do, and a text the library gave for a failure it has no kind for is kept for the log.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::words::{Outcome, Words};

/// A text that is overwritten with zeros when it is dropped: a token, a value. The type of the seam.
pub use zeroize::Zeroizing;

/// What a store is. The names are the ones of `~/.azlin/ci/stores.json`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StoreKind {
    /// A Turso (libSQL) database, reached with a database token.
    Libsql,
    /// A vault, reached with a token.
    Vault,
    /// A local SQLite file of this computer: the default.
    Azlin,
}

/// The kinds, in the order the form lists them.
pub static STORE_KINDS: [StoreKind; 3] = [StoreKind::Libsql, StoreKind::Vault, StoreKind::Azlin];

impl StoreKind {
    /// The word of `stores.json` and of the ids of the screens.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            StoreKind::Libsql => "libsql",
            StoreKind::Vault => "vault",
            StoreKind::Azlin => "azlin",
        }
    }

    /// The name of the kind, as a localization key.
    #[must_use]
    pub fn label(self) -> Words {
        Words::new(match self {
            StoreKind::Libsql => "azworkspace-store-kind-libsql",
            StoreKind::Vault => "azworkspace-store-kind-vault",
            StoreKind::Azlin => "azworkspace-store-kind-azlin",
        })
    }

    /// Whether a store of this kind is reached with a token. A local file is not.
    #[must_use]
    pub const fn needs_token(self) -> bool {
        !matches!(self, StoreKind::Azlin)
    }
}

/// One line of the list of stores. Never a secret: the token and the key are in the keyring under
/// `keyring_id`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreEntry {
    /// The name the user gave it ("team-turso").
    pub name: String,
    pub kind: StoreKind,
    /// A `libsql://` address, a vault address, or the path of a local file.
    pub address: String,
    /// The name of its items in the keyring.
    pub keyring_id: String,
}

/// Where a secret applies. A job takes the value of the narrowest scope that fits it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScopeKind {
    /// The whole organization.
    Org,
    /// One repository.
    Repo,
    /// One environment (staging, production).
    Env,
    /// One runner.
    Runner,
}

/// The scopes, the broadest first: the order of the picker. The narrowest wins.
pub static SCOPE_KINDS: [ScopeKind; 4] = [ScopeKind::Org, ScopeKind::Repo, ScopeKind::Env, ScopeKind::Runner];

impl ScopeKind {
    /// The word of the ids of the screens.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            ScopeKind::Org => "org",
            ScopeKind::Repo => "repo",
            ScopeKind::Env => "env",
            ScopeKind::Runner => "runner",
        }
    }

    /// The name of the scope, as a localization key.
    #[must_use]
    pub fn label(self) -> Words {
        Words::new(match self {
            ScopeKind::Org => "azworkspace-kept-scope-org",
            ScopeKind::Repo => "azworkspace-kept-scope-repo",
            ScopeKind::Env => "azworkspace-kept-scope-env",
            ScopeKind::Runner => "azworkspace-kept-scope-runner",
        })
    }

    /// Whether a scope of this kind names something (a repository, an environment, a runner).
    #[must_use]
    pub const fn needs_target(self) -> bool {
        !matches!(self, ScopeKind::Org)
    }
}

/// A scope with what it names.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Scope {
    pub kind: ScopeKind,
    /// The repository, the environment or the runner. Empty for the organization.
    pub target: String,
}

impl Scope {
    /// The whole organization.
    #[must_use]
    pub fn org() -> Scope {
        Scope { kind: ScopeKind::Org, target: String::new() }
    }

    /// A scope of `kind` that names `target` (cleared for the organization, trimmed for the rest). A repository is in small letters, as the stores have it:
    /// `Alice/Shop` and `alice/shop` are one repository.
    #[must_use]
    pub fn of(kind: ScopeKind, target: &str) -> Scope {
        let target = match kind {
            ScopeKind::Org => String::new(),
            ScopeKind::Repo => target.trim().to_ascii_lowercase(),
            ScopeKind::Env | ScopeKind::Runner => target.trim().to_string(),
        };
        Scope { kind, target }
    }

    /// `org`, `repo:site`, `env:production`, `runner:build-1`: for ids, logs and tests.
    #[must_use]
    pub fn id(&self) -> String {
        if self.kind.needs_target() {
            format!("{}:{}", self.kind.id(), self.target)
        } else {
            self.kind.id().to_string()
        }
    }
}

/// What a token may do at a store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Access {
    ReadOnly,
    ReadWrite,
}

impl Access {
    /// The words that say it.
    #[must_use]
    pub fn label(self) -> Words {
        Words::new(match self {
            Access::ReadOnly => "azworkspace-store-access-ro",
            Access::ReadWrite => "azworkspace-store-access-rw",
        })
    }
}

/// One secret in a store, as the list shows it. Never the value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretInfo {
    pub name: String,
    pub scope: Scope,
    /// The newest version.
    pub version: u64,
    /// When the newest version was made (seconds since 1970).
    pub created_at: u64,
}

/// Which secret of which store a call is about.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SecretKey {
    pub store: String,
    pub scope: Scope,
    pub name: String,
}

/// The caps of the library: what the screens say, from here and not as numbers of their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps {
    /// Stores in the list: 32.
    pub stores: usize,
    /// Secrets in one store: 4096.
    pub secrets: usize,
    /// The name of a secret, in characters: 80.
    pub name_chars: usize,
    /// A value, in bytes: 64 KiB.
    pub value_bytes: usize,
    /// The target of a scope, in characters: 100.
    pub target_chars: usize,
}

impl Default for Caps {
    fn default() -> Caps {
        Caps { stores: 32, secrets: 4096, name_chars: 80, value_bytes: 64 * 1024, target_chars: 100 }
    }
}

/// Why a call of the library did not do what was asked. The kinds are the library's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoreError {
    /// No such store or secret.
    NotFound,
    /// A store or a secret of that name is there already (a name that differs only in case too).
    Exists,
    /// This computer has no system keyring, or it is locked.
    NoKeyring,
    /// The system keyring did not let the library read or write an item.
    KeyringDenied,
    /// An account token was given where a database token belongs. An account token with full
    /// access can delete every database of its group: it is never kept.
    AccountToken,
    /// The store did not accept the token.
    TokenRejected,
    /// The store could not be reached.
    Unreachable,
    /// The token of the store may only read.
    ReadOnly,
    /// Somebody changed the secret since the version the edit was made against.
    Conflict { current: u64 },
    /// The store shows an older version than this computer has seen: no value is given.
    Older { known: u64, shown: u64 },
    /// The store shows no such secret, and this computer has seen one.
    Gone { known: u64 },
    /// The value was saved for a repository in capital letters, and no job gets it: it can be read and deleted, and nothing else.
    OldLetters,
    /// The active store is not deleted: another one is made active first.
    ActiveStore,
    /// The store that is always there is not deleted.
    BuiltInStore,
    /// The name of a store or a secret, or the target of a scope, is not allowed.
    BadName,
    /// The address of a store is not allowed.
    BadAddress,
    /// A value, a name or a token is over its cap.
    TooLarge { max: usize },
    /// A list is full.
    TooMany { max: usize },
    /// A key or token that this store needs is not in the keyring of this computer: the name of
    /// the item. A store with secrets from another computer is the usual case.
    MissingKey(String),
    /// What the store holds is damaged.
    Damaged,
    /// This build has no secrets library yet. The stand-in without a library says it; the real
    /// adapter never does.
    NotBuilt,
    /// Anything else. The text is for the log only and is never shown.
    Other(String),
}

impl StoreError {
    /// The words that say what happened and what to do. Never a raw text, never a value.
    #[must_use]
    pub fn words(&self) -> Words {
        match self {
            StoreError::NotFound => Words::new("azworkspace-store-err-not-found"),
            StoreError::Exists => Words::new("azworkspace-store-err-exists"),
            StoreError::NoKeyring => Words::new("azworkspace-store-err-no-keyring"),
            StoreError::KeyringDenied => Words::new("azworkspace-store-err-keyring-denied"),
            StoreError::AccountToken => Words::new("azworkspace-store-err-account-token"),
            StoreError::TokenRejected => Words::new("azworkspace-store-err-token-rejected"),
            StoreError::Unreachable => Words::new("azworkspace-store-err-unreachable"),
            StoreError::ReadOnly => Words::new("azworkspace-store-err-read-only"),
            StoreError::Conflict { current } => Words::new("azworkspace-kept-err-conflict").arg("version", current),
            StoreError::Older { known, shown } => Words::new("azworkspace-kept-err-older").arg("known", known).arg("shown", shown),
            StoreError::Gone { known } => Words::new("azworkspace-kept-err-gone").arg("known", known),
            StoreError::OldLetters => Words::new("azworkspace-kept-err-letters"),
            StoreError::ActiveStore => Words::new("azworkspace-store-err-active"),
            StoreError::BuiltInStore => Words::new("azworkspace-store-err-built-in"),
            StoreError::BadName => Words::new("azworkspace-store-err-bad-name"),
            StoreError::BadAddress => Words::new("azworkspace-store-err-bad-address"),
            StoreError::TooLarge { max } => Words::new("azworkspace-store-err-too-large").arg("max", max),
            StoreError::TooMany { max } => Words::new("azworkspace-store-err-too-many").arg("max", max),
            StoreError::MissingKey(item) => Words::new("azworkspace-store-err-missing-key").arg("item", item),
            StoreError::Damaged => Words::new("azworkspace-store-err-damaged"),
            StoreError::NotBuilt => Words::new("azworkspace-store-err-not-built"),
            StoreError::Other(_) => Words::new("azworkspace-store-err-failed"),
        }
    }
}

impl fmt::Display for StoreError {
    /// For a log: the kind, and the text of a failure of no kind. Never a value or a token.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Other(text) => write!(f, "store error: {text}"),
            other => write!(f, "store error: {}", other.words()),
        }
    }
}

impl std::error::Error for StoreError {}

/// The stores and the secrets in them, as the library offers them. Blocking: a call may wait for
/// the keyring, the network or the user, so only a worker calls it.
///
/// Every write names the store it goes to. The library owns the state (no global): one handle is
/// made at the start and shared; the adapter keeps it behind one lock.
pub trait SecretStores: Send + Sync {
    /// The caps of the library. Cheap: no input or output and no waiting, because the window asks
    /// while it draws, and a call that waits for the keyring or the person may be running.
    fn caps(&self) -> Caps;

    /// Whether this computer has a system keyring that can hold the tokens and the keys.
    ///
    /// # Errors
    ///
    /// [`StoreError::NoKeyring`] (or [`StoreError::NotBuilt`] in a build without the library).
    fn keyring_status(&self) -> Result<(), StoreError>;

    /// The stores of `~/.azlin/ci/stores.json`. The local store is always among them.
    ///
    /// # Errors
    ///
    /// [`StoreError::Damaged`] when the file cannot be read.
    fn stores(&self) -> Result<Vec<StoreEntry>, StoreError>;

    /// The name of the active store.
    ///
    /// # Errors
    ///
    /// As [`SecretStores::stores`].
    fn active(&self) -> Result<String, StoreError>;

    /// Makes `name` the active store.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`].
    fn switch(&self, name: &str) -> Result<(), StoreError>;

    /// Connects a store: the token is tested first, and only a token that passed goes into the
    /// keyring and its entry into the list. The active store does not change. `token` is `None`
    /// for a local file, whose address is a path (empty: the default file). Says whether the
    /// token may only read or also write.
    ///
    /// # Errors
    ///
    /// [`StoreError::AccountToken`], [`StoreError::TokenRejected`], [`StoreError::Unreachable`],
    /// [`StoreError::NoKeyring`], [`StoreError::Exists`], [`StoreError::BadName`],
    /// [`StoreError::BadAddress`], [`StoreError::TooLarge`], [`StoreError::TooMany`].
    fn connect(&self, name: &str, kind: StoreKind, address: &str, token: Option<Zeroizing<String>>) -> Result<Access, StoreError>;

    /// Tests the token of a connected store again.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`], [`StoreError::TokenRejected`], [`StoreError::Unreachable`].
    fn check_store(&self, name: &str) -> Result<Access, StoreError>;

    /// Forgets a store: its entry and its items in the keyring. What is kept at the remote service
    /// is not touched.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`], [`StoreError::ActiveStore`], [`StoreError::BuiltInStore`].
    fn delete_store(&self, name: &str) -> Result<(), StoreError>;

    /// The secrets of a store, the newest version of each, in every scope. No value.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`], [`StoreError::Unreachable`], [`StoreError::NoKeyring`],
    /// [`StoreError::MissingKey`].
    fn list(&self, store: &str) -> Result<Vec<SecretInfo>, StoreError>;

    /// Saves `value` as a new version of the secret (the first one when it is new). Returns the
    /// version.
    ///
    /// # Errors
    ///
    /// [`StoreError::ReadOnly`], [`StoreError::BadName`], [`StoreError::Exists`] (a name that
    /// differs only in case), [`StoreError::TooLarge`], [`StoreError::TooMany`],
    /// [`StoreError::NotFound`] (the store).
    fn put(&self, key: &SecretKey, value: &str) -> Result<u64, StoreError>;

    /// Makes a new random value and saves it as a new version; a secret that is not there is
    /// made. The value is not given back. Returns the version.
    ///
    /// # Errors
    ///
    /// [`StoreError::ReadOnly`], [`StoreError::BadName`], [`StoreError::TooMany`],
    /// [`StoreError::NotFound`] (the store).
    fn rotate(&self, key: &SecretKey) -> Result<u64, StoreError>;

    /// The newest version and its value. The caller has asked the user first ([`UserCheck`]).
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`], [`StoreError::NoKeyring`], [`StoreError::MissingKey`].
    fn get(&self, key: &SecretKey) -> Result<(u64, Zeroizing<String>), StoreError>;

    /// Saves `value` as a new version only when the newest version is still `expected`: read and
    /// write in one transaction. Returns the new version.
    ///
    /// # Errors
    ///
    /// [`StoreError::Conflict`] when the secret changed meanwhile (nothing is written),
    /// [`StoreError::ReadOnly`], [`StoreError::NotFound`], [`StoreError::TooLarge`].
    fn edit(&self, key: &SecretKey, expected: u64, value: &str) -> Result<u64, StoreError>;

    /// Deletes a secret with all its versions. It is gone: there is no trash. Returns how many
    /// versions were removed.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`], [`StoreError::ReadOnly`].
    fn delete_secret(&self, key: &SecretKey) -> Result<u64, StoreError>;
}

/// Why the question to the person was not answered with yes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckError {
    /// The person (or the fingerprint) said no.
    Denied,
    /// The person closed the question.
    Cancelled,
    /// This computer has no way to ask.
    Unavailable,
    /// It has one, and it did not work now: nobody was asked.
    NotNow,
    /// The account of the person has no password that could be typed.
    NoPassword,
    /// The computer did not check the password that was typed: its rules ask for something else.
    NotChecked,
}

impl CheckError {
    /// The words that say it.
    #[must_use]
    pub fn words(self) -> Words {
        Words::new(match self {
            CheckError::Denied => "azworkspace-kept-check-denied",
            CheckError::Cancelled => "azworkspace-kept-check-cancelled",
            CheckError::Unavailable => "azworkspace-kept-check-unavailable",
            CheckError::NotNow => "azworkspace-kept-check-not-now",
            CheckError::NoPassword => "azworkspace-kept-check-no-password",
            CheckError::NotChecked => "azworkspace-kept-check-not-checked",
        })
    }
}

/// What a value is put on the screen for: the line the system's dialog says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckFor {
    /// "Show".
    Show,
    /// The first step of "Edit".
    Edit,
}

impl CheckFor {
    /// The words of the dialog, with the name of the secret.
    #[must_use]
    pub fn words(self, name: &str) -> Words {
        Words::new(match self {
            CheckFor::Show => "azworkspace-kept-check-show",
            CheckFor::Edit => "azworkspace-kept-check-edit",
        })
        .arg("name", name)
    }
}

/// The question to the person at this computer before a value is put on the screen. Blocking:
/// the dialog waits for the person, so only a worker calls it.
pub trait UserCheck: Send + Sync {
    /// Asks. `Ok` is a yes.
    ///
    /// # Errors
    ///
    /// [`CheckError`].
    fn confirm(&self, why: &Words) -> Result<(), CheckError>;
}

/// The words of a refusal of the library, as the result a flow gives.
///
/// # Errors
///
/// The words of the error.
pub fn said<T>(result: Result<T, StoreError>) -> Outcome<T> {
    result.map_err(|e| e.words())
}
