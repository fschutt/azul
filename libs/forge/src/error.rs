//! Why a forge call did not give an answer: one typed error for both doors.
//!
//! The words the user reads come from the UI crate, keyed by [`ForgeError::code`]. The `Display`
//! here is for logs and failure messages: English, short, and never a secret.

use std::fmt;

/// Why the CLI door (`gh` / `glab`) is closed. Each case has its own sentence in the account row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DoorProblem {
    /// This device cannot start a program (a phone), so there is no CLI door.
    Unavailable,
    /// The program is not installed (or not on the path).
    NotInstalled,
    /// The program is older than the first version that has what we need.
    TooOld {
        /// What it said (`2.12.0`); empty when it said nothing we could read.
        found: String,
    },
    /// The program is installed and signed in nowhere for this host.
    NotSignedIn,
    /// Signed in for this host, but as another account than the one the mapping chose. The
    /// CLI serves its active account only.
    WrongAccount {
        /// The login that is active in the CLI.
        active: String,
    },
    /// The CLI's stored login is rejected (an expired token).
    LoginRejected,
    /// The program waited for input we cannot give (a prompt). It was stopped.
    WantedInput,
    /// Anything else: the program's own words, capped and scrubbed.
    Failed(String),
}

/// Why a call did not give an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForgeError {
    /// No HTTP answer at all (DNS, TLS, timeout), or a child that could not run.
    Transport(String),
    /// 401: the token is rejected or has run out.
    Unauthorized,
    /// 403 with an SSO header: the organisation needs the token authorised.
    SsoRequired {
        /// Where to authorise, when the host said.
        url: Option<String>,
        /// The organisation ids of a partial answer (`partial-results; organizations=..`).
        organisations: Vec<String>,
    },
    /// 403 / 429 because of a limit.
    RateLimited {
        /// When the limit resets (seconds since 1970), when the host said.
        reset_at: Option<i64>,
        /// How long the host asked us to wait.
        retry_after_secs: Option<u64>,
        /// A secondary (abuse) limit rather than the hourly one.
        secondary: bool,
    },
    /// 403 for another reason: a missing scope or permission.
    Forbidden {
        /// The scopes the endpoint accepts, when the host said.
        needed: Option<String>,
    },
    /// 404: no such thing, or not visible to this account.
    NotFound,
    /// Any other status.
    Status {
        status: u16,
        /// The host's own `message`, capped.
        message: String,
    },
    /// The answer is not what the API promises.
    Parse(String),
    /// A cap was hit; the sentence says which. A diagnostic, never a crash.
    Limit(String),
    /// The CLI door is closed.
    DoorClosed(DoorProblem),
    /// The keyring did not help.
    Keyring(String),
    /// A file of ours (the account index) could not be read or written, or is not ours.
    Store(String),
    /// The caller cancelled the call.
    Cancelled,
}

impl ForgeError {
    /// A stable code the UI maps to its words.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            ForgeError::Transport(_) => "transport",
            ForgeError::Unauthorized => "unauthorized",
            ForgeError::SsoRequired { .. } => "sso-required",
            ForgeError::RateLimited { .. } => "rate-limited",
            ForgeError::Forbidden { .. } => "forbidden",
            ForgeError::NotFound => "not-found",
            ForgeError::Status { .. } => "status",
            ForgeError::Parse(_) => "parse",
            ForgeError::Limit(_) => "limit",
            ForgeError::DoorClosed(DoorProblem::Unavailable) => "door-unavailable",
            ForgeError::DoorClosed(DoorProblem::NotInstalled) => "door-not-installed",
            ForgeError::DoorClosed(DoorProblem::TooOld { .. }) => "door-too-old",
            ForgeError::DoorClosed(DoorProblem::NotSignedIn) => "door-not-signed-in",
            ForgeError::DoorClosed(DoorProblem::WrongAccount { .. }) => "door-wrong-account",
            ForgeError::DoorClosed(DoorProblem::LoginRejected) => "door-login-rejected",
            ForgeError::DoorClosed(DoorProblem::WantedInput) => "door-wanted-input",
            ForgeError::DoorClosed(DoorProblem::Failed(_)) => "door-failed",
            ForgeError::Keyring(_) => "keyring",
            ForgeError::Store(_) => "store",
            ForgeError::Cancelled => "cancelled",
        }
    }

    /// Whether trying the next door of the account's order may help: the token door failed
    /// because of the token, or the CLI door is closed. A rate limit, a missing thing or a
    /// server error would answer the same through the other door.
    #[must_use]
    pub fn next_door_may_help(&self) -> bool {
        matches!(
            self,
            ForgeError::Unauthorized | ForgeError::DoorClosed(_) | ForgeError::Keyring(_)
        )
    }
}

impl fmt::Display for ForgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ForgeError::Transport(why) => write!(f, "no answer: {why}"),
            ForgeError::Unauthorized => f.write_str("the sign-in is rejected (401)"),
            ForgeError::SsoRequired { .. } => {
                f.write_str("the organisation needs this sign-in authorised (SSO)")
            }
            ForgeError::RateLimited { secondary, .. } => {
                if *secondary {
                    f.write_str("rate limited (secondary limit)")
                } else {
                    f.write_str("rate limited")
                }
            }
            ForgeError::Forbidden { needed } => match needed {
                Some(scopes) => write!(f, "forbidden (the endpoint accepts: {scopes})"),
                None => f.write_str("forbidden"),
            },
            ForgeError::NotFound => f.write_str("not found, or not visible to this account"),
            ForgeError::Status { status, message } => write!(f, "status {status}: {message}"),
            ForgeError::Parse(why) => write!(f, "unexpected answer: {why}"),
            ForgeError::Limit(why) => write!(f, "limit: {why}"),
            ForgeError::DoorClosed(problem) => write!(f, "the CLI door is closed: {problem:?}"),
            ForgeError::Keyring(why) => write!(f, "keyring: {why}"),
            ForgeError::Store(why) => write!(f, "account file: {why}"),
            ForgeError::Cancelled => f.write_str("cancelled"),
        }
    }
}

impl std::error::Error for ForgeError {}
