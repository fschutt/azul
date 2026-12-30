use std::fmt;

/// What happened. No variant holds a value or a token, so an error can be shown and logged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SecretsError {
    /// No secret, or no store, of this name.
    NotFound,
    /// There is a store of this name already, or a secret whose name differs only in its
    /// case.
    Exists,
    /// This system, or this build, has no keyring.
    NoKeyring,
    /// The keyring did not hand the item over: the user said no, or would have had to be
    /// asked by a keyring that must not ask.
    KeyringDenied,
    /// A Turso account token. It manages every database, and a database refuses it.
    AccountToken,
    /// The server refused the token (or none, or a malformed one, was given).
    TokenRejected,
    /// The server gave no answer.
    Unreachable,
    /// The token of this store may read only.
    ReadOnly,
    /// The secret was changed meanwhile: its newest version now. Nothing was written.
    Conflict { current: u64 },
    /// The server shows an older version of the secret than this machine has seen: an old backup, or it hides the new one. No value is given.
    Older { known: u64, shown: u64 },
    /// The server shows no such secret, and this machine has seen one: somebody deleted it on another machine, or the server hides it.
    Gone { known: u64 },
    /// The value was saved for a repository in capital letters, by a version before the repository had one spelling. No job gets it. It can be read and
    /// deleted, and a change would go to another value than the one that was named.
    OldLetters,
    /// The active store cannot be deleted: switch first.
    ActiveStore,
    /// The built-in local store cannot be deleted or replaced.
    BuiltInStore,
    /// Not a usable name of a secret, a store or a scope's target, or a name that looks like
    /// a secret value.
    BadName,
    /// Not an `https://` or `libsql://` address (`http://` only to this machine), an
    /// address with a user or a query, or a file path that is not absolute.
    BadAddress,
    /// A value of more than `max` bytes.
    TooLarge { max: usize },
    /// More than `max` stores, secrets or secrets of one job.
    TooMany { max: usize },
    /// A key or token this store needs is not in this machine's keyring: the item's name.
    /// The key of a store with values from another machine is the usual one.
    MissingKey(String),
    /// A stored record or the list of stores cannot be read, or a value was sealed with
    /// another key.
    Damaged,
    /// Anything else, for a log.
    Other(String),
}

impl fmt::Display for SecretsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for SecretsError {}

pub type Result<T> = std::result::Result<T, SecretsError>;
