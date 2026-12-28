//! git's credential protocol, answered from the accounts of the forge layer.
//!
//! git runs `git-credential-azlin get|store|erase` and talks `key=value` lines on stdin and
//! stdout (VERIFIED against the git-credential documentation: the input ends at a blank line or the
//! end of the input; the answer is lines in the same form).
//!
//! - `get`: the account is chosen by [`crate::mapping::choose`], the same function the app uses.
//!   A user name in the request (`https://mia-work@github.com/...`) is an explicit choice and wins.
//!   The grant is read (and renewed) under the entry's lock; the answer is `username`, `password`
//!   and, when the token runs out, `password_expiry_utc`.
//! - `store`: ignored. The accounts are the source of truth, git's copy is not.
//! - `erase`: git says the credential was rejected. The account is marked "needs attention"; the
//!   token stays (the user decides in the app).
//!
//! It never guesses and it never raises an error git would show: when it cannot or should not
//! answer, it prints nothing, says why in one fixed sentence (no secret, no token, no URL with a
//! password) and the next helper or the prompt takes over. A password git sends in `store` or
//! `erase` is not even read into memory.

use crate::accounts::{Account, AccountId, AccountState, GrantStore, IndexFile, Refresher, SignIn};
use crate::mapping::{choose, Choice};
use crate::model::ForgeKind;
use crate::secret::Secret;

/// Most lines git sends (it sends about ten).
pub const MAX_LINES: usize = 64;
/// Most bytes of one request.
pub const MAX_BYTES: usize = 16 * 1024;

/// What git asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Get,
    Store,
    Erase,
}

impl Action {
    /// Reads the helper's first argument. Anything else is `None` and the helper does nothing.
    #[must_use]
    pub fn from_arg(arg: &str) -> Option<Action> {
        match arg {
            "get" => Some(Action::Get),
            "store" => Some(Action::Store),
            "erase" => Some(Action::Erase),
            _ => None,
        }
    }
}

/// The parts of git's request this helper uses. The password and every other key are dropped
/// while reading.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Request {
    pub protocol: Option<String>,
    pub host: Option<String>,
    pub path: Option<String>,
    pub username: Option<String>,
}

/// Why a request could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestError {
    /// More than [`MAX_LINES`] lines or [`MAX_BYTES`] bytes.
    TooLarge,
    /// A line without `=`, or with a NUL.
    Malformed,
}

/// Reads git's request: `key=value` lines up to a blank line.
///
/// # Errors
///
/// [`RequestError`] for an input past the caps or a line git would not send.
pub fn parse_request(input: &str) -> Result<Request, RequestError> {
    if input.len() > MAX_BYTES {
        return Err(RequestError::TooLarge);
    }
    let mut request = Request::default();
    let mut lines = 0usize;
    for line in input.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            break;
        }
        lines += 1;
        if lines > MAX_LINES {
            return Err(RequestError::TooLarge);
        }
        if line.contains('\0') {
            return Err(RequestError::Malformed);
        }
        let (key, value) = line.split_once('=').ok_or(RequestError::Malformed)?;
        let slot = match key {
            "protocol" => &mut request.protocol,
            "host" => &mut request.host,
            "path" => &mut request.path,
            "username" => &mut request.username,
            // The password, wwwauth[], capability[] and the rest are not read.
            _ => continue,
        };
        *slot = Some(value.to_string());
    }
    Ok(request)
}

/// Why the helper stays silent. Each has one fixed sentence ([`Silence::sentence`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Silence {
    /// Not the `get` action, or an action git does not know.
    NotAsked,
    /// The request has no host, or git asked about something other than HTTPS.
    NotHttps,
    /// No account of the forge layer is on this host.
    NoAccount,
    /// Several accounts fit; the logins.
    Ambiguous(Vec<String>),
    /// The account signs in through `gh` / `glab` and has no token of its own here.
    CliOnly(String),
    /// The account's token was rejected or has run out and cannot be renewed.
    NeedsAttention(String),
    /// The keyring did not answer (locked, or the user declined).
    KeyringClosed,
    /// The account index could not be read.
    IndexUnreadable,
    /// The request could not be read.
    BadRequest,
}

impl Silence {
    /// The sentence for stderr: no secret, no token, no password.
    #[must_use]
    pub fn sentence(&self) -> String {
        match self {
            Silence::NotAsked => String::from("azlin: nothing to do"),
            Silence::NotHttps => String::from("azlin: only https remotes are answered"),
            Silence::NoAccount => String::from("azlin: no account for this host"),
            Silence::Ambiguous(logins) => format!(
                "azlin: more than one account fits ({}); set credential.useHttpPath=true or pin one in the app",
                logins.join(", ")
            ),
            Silence::CliOnly(login) => format!(
                "azlin: {login} signs in through the gh / glab command line; use its own credential helper or add a token in the app"
            ),
            Silence::NeedsAttention(login) => {
                format!("azlin: the sign-in of {login} needs attention; open the app")
            }
            Silence::KeyringClosed => String::from("azlin: the keyring did not answer"),
            Silence::IndexUnreadable => String::from("azlin: the account list cannot be read"),
            Silence::BadRequest => String::from("azlin: the request could not be read"),
        }
    }
}

/// The answer to `get`: the lines to print, or silence.
#[derive(Debug, PartialEq, Eq)]
pub enum Reply {
    Credential {
        username: String,
        password: Secret,
        /// Seconds since 1970, when the token runs out.
        expiry_utc: Option<i64>,
    },
    Silent(Silence),
}

impl Reply {
    /// What goes to stdout: `key=value` lines and a blank line, or nothing at all.
    #[must_use]
    pub fn render(&self) -> String {
        match self {
            Reply::Credential {
                username,
                password,
                expiry_utc,
            } => {
                let mut out = password.with(|password| format!("username={username}\npassword={password}\n"));
                if let Some(at) = expiry_utc {
                    out.push_str(&format!("password_expiry_utc={at}\n"));
                }
                out.push('\n');
                out
            }
            Reply::Silent(_) => String::new(),
        }
    }
}

/// The user name git is given with a token. GitHub takes any non-empty one; GitLab takes the
/// login for a personal token and `oauth2` for an OAuth token.
fn username_for(account: &Account, oauth: bool) -> String {
    match (account.forge, oauth) {
        (ForgeKind::Gitlab, true) => String::from("oauth2"),
        _ => account.login.clone(),
    }
}

/// The helper: the index, the grants and the clock the caller passes in.
pub struct Helper<'a> {
    pub index: &'a IndexFile,
    pub grants: &'a GrantStore,
    pub refresher: Option<&'a dyn Refresher>,
}

impl Helper<'_> {
    /// Answers `get`. `now_ms` is the time in UTC milliseconds.
    #[must_use]
    pub fn get(&self, request: &Request, now_ms: i64) -> Reply {
        let Some((host, path)) = target_of(request) else {
            return Reply::Silent(Silence::NotHttps);
        };
        let Ok(index) = self.index.read() else {
            return Reply::Silent(Silence::IndexUnreadable);
        };
        let id = match self.account_for(&index, request, &host, path.as_deref()) {
            Ok(id) => id,
            Err(silence) => return Reply::Silent(silence),
        };
        let Some(account) = index.get(&id) else {
            return Reply::Silent(Silence::NoAccount);
        };
        if !account.has_grant() {
            return Reply::Silent(Silence::CliOnly(account.login.clone()));
        }
        let oauth = account
            .methods
            .iter()
            .any(|m| matches!(m, SignIn::DeviceFlow | SignIn::Pkce));
        let login = account.login.clone();
        let username = username_for(account, oauth);
        match self.grants.access_token(&id, now_ms, self.refresher) {
            Ok(password) => {
                let expiry_utc = self
                    .grants
                    .load(&id)
                    .ok()
                    .flatten()
                    .and_then(|g| g.expires_at)
                    .map(|ms| ms / 1000);
                Reply::Credential {
                    username,
                    password,
                    expiry_utc,
                }
            }
            Err(crate::error::ForgeError::Unauthorized) => {
                // Rejected or run out: say so in the app's account row, and stay silent here.
                let _ = self.index.edit(|i| {
                    i.set_state(&id, AccountState::NeedsAttention);
                    Ok(())
                });
                Reply::Silent(Silence::NeedsAttention(login))
            }
            Err(_) => Reply::Silent(Silence::KeyringClosed),
        }
    }

    /// Answers `erase`: git says the credential it was given was rejected. The account is marked
    /// "needs attention"; the token is not deleted.
    pub fn erase(&self, request: &Request) {
        let Some((host, path)) = target_of(request) else {
            return;
        };
        let Ok(index) = self.index.read() else {
            return;
        };
        if let Ok(id) = self.account_for(&index, request, &host, path.as_deref()) {
            let _ = self.index.edit(|i| {
                i.set_state(&id, AccountState::NeedsAttention);
                Ok(())
            });
        }
    }

    /// The account for a request: a user name in the request first, then the mapping.
    fn account_for(
        &self,
        index: &crate::accounts::Index,
        request: &Request,
        host: &str,
        path: Option<&str>,
    ) -> Result<AccountId, Silence> {
        if let Some(login) = request.username.as_deref().filter(|u| !u.is_empty()) {
            let named = index.on_host(host).into_iter().find(|a| {
                a.login.eq_ignore_ascii_case(login) && a.state != AccountState::SignedOut
            });
            if let Some(account) = named {
                return Ok(account.id.clone());
            }
        }
        match choose(index, host, path) {
            Choice::Account { id, .. } => Ok(id),
            Choice::Ambiguous(ids) => Err(Silence::Ambiguous(
                ids.iter()
                    .filter_map(|id| index.get(id).map(|a| a.login.clone()))
                    .collect(),
            )),
            Choice::NoAccount => Err(Silence::NoAccount),
        }
    }
}

/// The host and path of a request that asks about HTTPS; `None` for anything else.
fn target_of(request: &Request) -> Option<(String, Option<String>)> {
    if request.protocol.as_deref() != Some("https") {
        return None;
    }
    let host = request.host.as_deref().filter(|h| !h.is_empty())?;
    Some((host.to_string(), request.path.clone()))
}

#[cfg(test)]
#[path = "credential_test.rs"]
mod credential_test;
