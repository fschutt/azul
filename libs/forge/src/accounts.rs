//! The accounts of one person: the index file (no secrets) and the grants (the secrets, in the
//! keyring the Azlin apps share).
//!
//! - [`Index`] is `forge/accounts.json`: the accounts, the pin rules ("this path belongs to that
//!   account"), what worked before (probes) and the default account of a host. [`IndexFile`] is
//!   the ONLY writer: it takes the file's lock, reads what the file says now, applies the change
//!   and writes it durably, readable by this user alone, so two apps changing it in turn never
//!   undo each other.
//! - [`GrantStore`] keeps what the account may use: an access token and, for an OAuth grant, a
//!   refresh token and an expiry. The entry is `forge/<account id>/grant` in `io.azlin.shared`.
//!   It is read, refreshed and written back under the entry's lock ([`KeyringStore::hold`]), so
//!   two callers near the expiry make ONE refresh and the second sees the new token.
//!
//! The id of an account is made from its host and login (`github.com:mia-k`): the same login added
//! by two doors is one account, and no random source is needed. Nothing here reads the clock or the
//! environment: the callers pass the time and the paths. Blocking: worker threads only.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use azul_storage::durable::{self, Mode};
use azul_storage::keyring::KeyringStore;
use azul_storage::lock::LockDir;
use serde::{Deserialize, Serialize};

use crate::error::ForgeError;
use crate::limits::{
    MAX_ACCOUNTS, MAX_HOST_LEN, MAX_LOGIN_LEN, MAX_ORGS, MAX_PATTERN_LEN, MAX_PINS, MAX_PROBES,
};
use crate::model::ForgeKind;
use crate::secret::Secret;
use crate::transport::valid_host;

/// The version of the file this build writes. A newer file is left alone.
pub const INDEX_VERSION: u32 = 1;

/// How long a writer waits for another's lock on the index.
const WRITE_WAIT: Duration = Duration::from_secs(10);

/// A token is renewed this long before it runs out (milliseconds).
pub const REFRESH_MARGIN_MS: i64 = 120_000;

/// What the file may carry beyond what this build knows: kept and written back.
pub type Rest = BTreeMap<String, serde_json::Value>;

/// The id of an account: `host:login`, lower case.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AccountId(pub String);

impl AccountId {
    /// The id of `login` on `host`.
    #[must_use]
    pub fn of(host: &str, login: &str) -> Self {
        AccountId(format!(
            "{}:{}",
            host.to_ascii_lowercase(),
            login.to_ascii_lowercase()
        ))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The keyring entry of this account's grant.
    #[must_use]
    pub fn grant_key(&self) -> String {
        format!("forge/{}/grant", self.0)
    }
}

/// How the account was added. Several can be true for one account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SignIn {
    /// The user's own `gh` login (the CLI door; no token here).
    GhCli,
    /// The user's own `glab` login.
    GlabCli,
    /// A token the user pasted (kept in the keyring).
    Pasted,
    /// GitHub's device flow.
    DeviceFlow,
    /// The browser sign-in with PKCE.
    Pkce,
}

impl SignIn {
    /// Whether this method leaves a grant in the keyring.
    #[must_use]
    pub const fn has_grant(self) -> bool {
        matches!(self, SignIn::Pasted | SignIn::DeviceFlow | SignIn::Pkce)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AccountState {
    #[default]
    Ok,
    /// A call was rejected: sign in again, or authorise the organisation.
    NeedsAttention,
    SignedOut,
}

/// One account on one host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub id: AccountId,
    pub forge: ForgeKind,
    pub host: String,
    /// The API root (`https://api.github.com`), when it is not the host's default.
    #[serde(default)]
    pub api_base: Option<String>,
    pub login: String,
    #[serde(default)]
    pub user_id: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub methods: Vec<SignIn>,
    /// Scopes the host reported at the last check.
    #[serde(default)]
    pub scopes: Vec<String>,
    /// UTC milliseconds the access token runs out, when it does.
    #[serde(default)]
    pub expires_at: Option<i64>,
    /// Organisations or groups (cached at sign-in).
    #[serde(default)]
    pub orgs: Vec<String>,
    #[serde(default)]
    pub state: AccountState,
    #[serde(default)]
    pub added_at: i64,
    #[serde(flatten)]
    pub rest: Rest,
}

impl Account {
    /// A new account with the id made from `host` and `login`. Logins and names, never emails.
    #[must_use]
    pub fn new(forge: ForgeKind, host: &str, login: &str, method: SignIn, now_ms: i64) -> Self {
        Account {
            id: AccountId::of(host, login),
            forge,
            host: host.to_ascii_lowercase(),
            api_base: None,
            login: login.to_string(),
            user_id: None,
            display_name: None,
            avatar_url: None,
            methods: vec![method],
            scopes: Vec::new(),
            expires_at: None,
            orgs: Vec::new(),
            state: AccountState::Ok,
            added_at: now_ms,
            rest: Rest::new(),
        }
    }

    /// Whether a token of this account is in the keyring.
    #[must_use]
    pub fn has_grant(&self) -> bool {
        self.methods.iter().any(|m| m.has_grant())
    }

    /// Whether the account is also the user's own CLI login.
    #[must_use]
    pub fn has_cli(&self) -> bool {
        self.methods
            .iter()
            .any(|m| matches!(m, SignIn::GhCli | SignIn::GlabCli))
    }

    /// Whether `org` is one of the cached organisations (case-insensitive).
    #[must_use]
    pub fn in_org(&self, org: &str) -> bool {
        self.orgs.iter().any(|o| o.eq_ignore_ascii_case(org))
    }
}

/// "Paths like this belong to that account": `github.com/acme/*`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pin {
    pub pattern: String,
    pub account: AccountId,
}

/// "This account worked for this repository", with the time (UTC milliseconds).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Probe {
    pub host: String,
    /// `owner/name`, lower case.
    pub repo: String,
    pub account: AccountId,
    pub at: i64,
}

/// The index file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Index {
    pub version: u32,
    #[serde(default)]
    pub accounts: Vec<Account>,
    #[serde(default)]
    pub pins: Vec<Pin>,
    #[serde(default)]
    pub probes: Vec<Probe>,
    /// The account a host's repositories use when nothing else decides.
    #[serde(default)]
    pub host_defaults: BTreeMap<String, AccountId>,
    #[serde(flatten)]
    pub rest: Rest,
}

impl Default for Index {
    fn default() -> Self {
        Index {
            version: INDEX_VERSION,
            accounts: Vec::new(),
            pins: Vec::new(),
            probes: Vec::new(),
            host_defaults: BTreeMap::new(),
            rest: Rest::new(),
        }
    }
}

impl Index {
    /// The account `id`.
    #[must_use]
    pub fn get(&self, id: &AccountId) -> Option<&Account> {
        self.accounts.iter().find(|a| &a.id == id)
    }

    /// The accounts of `host`, in the order they were added.
    #[must_use]
    pub fn on_host(&self, host: &str) -> Vec<&Account> {
        self.accounts
            .iter()
            .filter(|a| a.host.eq_ignore_ascii_case(host))
            .collect()
    }

    /// Adds `account`, or merges it into the one with the same id: the methods are united, the
    /// profile fields that the new one knows replace the old, the state becomes `Ok`.
    ///
    /// # Errors
    ///
    /// [`ForgeError::Limit`] past [`MAX_ACCOUNTS`], or for a host, login, or organisation list that
    /// is not plausible. The index is left as it was.
    pub fn upsert(&mut self, mut account: Account) -> Result<(), ForgeError> {
        if !valid_host(&account.host) {
            return Err(ForgeError::Limit(format!(
                "not a host name: {}",
                crate::limits::cap_text(&account.host, 60).0
            )));
        }
        if account.login.is_empty() || account.login.len() > MAX_LOGIN_LEN {
            return Err(ForgeError::Limit(format!(
                "a login is 1 to {MAX_LOGIN_LEN} bytes"
            )));
        }
        account.orgs.truncate(MAX_ORGS);
        account.id = AccountId::of(&account.host, &account.login);
        match self.accounts.iter_mut().find(|a| a.id == account.id) {
            Some(old) => {
                for method in &account.methods {
                    if !old.methods.contains(method) {
                        old.methods.push(*method);
                    }
                }
                old.forge = account.forge;
                old.login = account.login;
                old.api_base = account.api_base.or(old.api_base.take());
                old.user_id = account.user_id.or(old.user_id.take());
                old.display_name = account.display_name.or(old.display_name.take());
                old.avatar_url = account.avatar_url.or(old.avatar_url.take());
                if !account.scopes.is_empty() {
                    old.scopes = account.scopes;
                }
                old.expires_at = account.expires_at.or(old.expires_at);
                if !account.orgs.is_empty() {
                    old.orgs = account.orgs;
                }
                old.state = AccountState::Ok;
            }
            None => {
                if self.accounts.len() >= MAX_ACCOUNTS {
                    return Err(ForgeError::Limit(format!(
                        "{MAX_ACCOUNTS} accounts is the most; remove one first"
                    )));
                }
                self.accounts.push(account);
            }
        }
        Ok(())
    }

    /// Removes the account and everything that names it (pins, probes, host default).
    /// Returns whether it was there.
    pub fn remove(&mut self, id: &AccountId) -> bool {
        let before = self.accounts.len();
        self.accounts.retain(|a| &a.id != id);
        self.pins.retain(|p| &p.account != id);
        self.probes.retain(|p| &p.account != id);
        self.host_defaults.retain(|_, a| a != id);
        self.accounts.len() != before
    }

    /// Sets the state of an account. Returns whether it exists.
    pub fn set_state(&mut self, id: &AccountId, state: AccountState) -> bool {
        match self.accounts.iter_mut().find(|a| &a.id == id) {
            Some(account) => {
                account.state = state;
                true
            }
            None => false,
        }
    }

    /// Adds a pin (a second pin with the same pattern replaces the first).
    ///
    /// # Errors
    ///
    /// [`ForgeError::Limit`] for an empty or overlong pattern, past [`MAX_PINS`], or when the
    /// account does not exist.
    pub fn add_pin(&mut self, pattern: &str, account: &AccountId) -> Result<(), ForgeError> {
        if pattern.is_empty() || pattern.len() > MAX_PATTERN_LEN {
            return Err(ForgeError::Limit(format!(
                "a pin pattern is 1 to {MAX_PATTERN_LEN} bytes"
            )));
        }
        if self.get(account).is_none() {
            return Err(ForgeError::Limit(String::from("no such account for the pin")));
        }
        self.pins.retain(|p| p.pattern != pattern);
        if self.pins.len() >= MAX_PINS {
            return Err(ForgeError::Limit(format!("{MAX_PINS} pins is the most")));
        }
        self.pins.push(Pin {
            pattern: pattern.to_string(),
            account: account.clone(),
        });
        Ok(())
    }

    /// Removes the pins with `pattern`. Returns whether there were any.
    pub fn remove_pin(&mut self, pattern: &str) -> bool {
        let before = self.pins.len();
        self.pins.retain(|p| p.pattern != pattern);
        self.pins.len() != before
    }

    /// Remembers that `account` worked for `host`/`repo`. The oldest probe goes when there are
    /// more than [`MAX_PROBES`]; this is cache, so a cut is no error. Returns whether one went.
    pub fn record_probe(&mut self, host: &str, repo: &str, account: &AccountId, at: i64) -> bool {
        let host = host.to_ascii_lowercase();
        let repo = repo.to_ascii_lowercase();
        self.probes.retain(|p| !(p.host == host && p.repo == repo));
        self.probes.push(Probe {
            host,
            repo,
            account: account.clone(),
            at,
        });
        let mut cut = false;
        while self.probes.len() > MAX_PROBES {
            // The oldest by time; ties by position.
            let oldest = self
                .probes
                .iter()
                .enumerate()
                .min_by_key(|(_, p)| p.at)
                .map(|(i, _)| i);
            match oldest {
                Some(i) => {
                    self.probes.remove(i);
                    cut = true;
                }
                None => break,
            }
        }
        cut
    }

    /// Forgets what worked for `host`/`repo` (a 404 or 401 says it no longer does).
    pub fn forget_probe(&mut self, host: &str, repo: &str) -> bool {
        let host = host.to_ascii_lowercase();
        let repo = repo.to_ascii_lowercase();
        let before = self.probes.len();
        self.probes.retain(|p| !(p.host == host && p.repo == repo));
        self.probes.len() != before
    }

    /// The account that worked for `host`/`repo` before, if it still exists.
    #[must_use]
    pub fn probe_of(&self, host: &str, repo: &str) -> Option<&Account> {
        let host = host.to_ascii_lowercase();
        let repo = repo.to_ascii_lowercase();
        let probe = self
            .probes
            .iter()
            .find(|p| p.host == host && p.repo == repo)?;
        self.get(&probe.account)
    }

    /// Makes `account` the default of `host`.
    ///
    /// # Errors
    ///
    /// [`ForgeError::Limit`] when the account does not exist or is of another host.
    pub fn set_host_default(&mut self, host: &str, account: &AccountId) -> Result<(), ForgeError> {
        let host = host.to_ascii_lowercase();
        let fits = self
            .get(account)
            .is_some_and(|a| a.host.eq_ignore_ascii_case(&host));
        if !fits || host.len() > MAX_HOST_LEN {
            return Err(ForgeError::Limit(String::from(
                "the default of a host must be an account on that host",
            )));
        }
        self.host_defaults.insert(host, account.clone());
        Ok(())
    }

    /// The account a host's repositories use when nothing else decides: the explicit default, else
    /// the only account on the host.
    #[must_use]
    pub fn default_for(&self, host: &str) -> Option<&Account> {
        let host = host.to_ascii_lowercase();
        if let Some(id) = self.host_defaults.get(&host) {
            if let Some(account) = self.get(id) {
                return Some(account);
            }
        }
        let mut on_host = self.on_host(&host);
        if on_host.len() == 1 {
            on_host.pop()
        } else {
            None
        }
    }
}

/// Where the account index is: in `forge/accounts.json` beside the shared config of the Azlin apps.
/// `config_var` is `$AZLIN_CONFIG`: a file whose folder is used; `off` or empty means no shared
/// config at all (`None`). Without it the folder is `<home>/.azlin`. The same rule as
/// `azul_appkit::azlin_config::config_path`, which this crate does not depend on.
#[must_use]
pub fn index_path(config_var: Option<&str>, home: Option<&Path>) -> Option<PathBuf> {
    let folder = match config_var {
        Some(value) => {
            let value = value.trim();
            if value.is_empty() || value.eq_ignore_ascii_case("off") {
                return None;
            }
            Path::new(value).parent()?.to_path_buf()
        }
        None => home?.join(".azlin"),
    };
    Some(folder.join("forge").join("accounts.json"))
}

/// The index file at one path: the only writer ([`IndexFile::edit`]).
#[derive(Debug, Clone)]
pub struct IndexFile {
    path: PathBuf,
}

impl IndexFile {
    /// The index at `path` (`forge/accounts.json` under the Azlin data root).
    #[must_use]
    pub fn at(path: impl Into<PathBuf>) -> Self {
        IndexFile { path: path.into() }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The index as the file says now; a file that is not there is an empty index.
    ///
    /// # Errors
    ///
    /// [`ForgeError::Store`] for an unreadable file, one that is not an index, or one written by a
    /// newer build (never changed by this one).
    pub fn read(&self) -> Result<Index, ForgeError> {
        let bytes = match std::fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Index::default()),
            Err(e) => return Err(ForgeError::Store(format!("cannot read: {e}"))),
        };
        let index: Index = serde_json::from_slice(&bytes)
            .map_err(|e| ForgeError::Store(format!("not an account index ({e}); left as it is")))?;
        if index.version > INDEX_VERSION {
            return Err(ForgeError::Store(format!(
                "written by a newer version ({}); left as it is",
                index.version
            )));
        }
        Ok(index)
    }

    /// Applies `change` to what the file says now and writes it, durably and for this user alone.
    /// Nothing is written when the change fails or changes nothing.
    ///
    /// # Errors
    ///
    /// The error of `change`, or [`ForgeError::Store`] for the lock, the read or the write.
    pub fn edit(
        &self,
        change: impl FnOnce(&mut Index) -> Result<(), ForgeError>,
    ) -> Result<Index, ForgeError> {
        let folder = self
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        durable::create_private_dirs(folder)
            .map_err(|e| ForgeError::Store(format!("cannot make the folder: {e}")))?;
        let name = self.path.file_name().map_or_else(
            || String::from("accounts"),
            |n| n.to_string_lossy().into_owned(),
        );
        let _held = LockDir::new(folder.join("locks"))
            .lock(&format!("doc/{name}"), WRITE_WAIT)
            .map_err(|e| ForgeError::Store(format!("the file is busy: {e}")))?;
        let mut index = self.read()?;
        let before = index.clone();
        change(&mut index)?;
        if index != before || !self.path.exists() {
            let json = serde_json::to_vec_pretty(&index)
                .map_err(|e| ForgeError::Store(format!("cannot write: {e}")))?;
            durable::replace(&self.path, &json, Mode::Private)
                .map_err(|e| ForgeError::Store(format!("cannot write: {e}")))?;
        }
        Ok(index)
    }
}

/// How a grant was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GrantKind {
    /// A token the user pasted. It runs out when the host says so.
    Pasted,
    /// An OAuth grant: an access token that runs out, and a refresh token.
    Oauth,
}

/// What an account may use: the secrets.
#[derive(Debug, PartialEq, Eq)]
pub struct Grant {
    pub kind: GrantKind,
    pub access: Secret,
    pub refresh: Option<Secret>,
    /// UTC milliseconds the access token runs out.
    pub expires_at: Option<i64>,
}

/// The stored shape as it is written: the texts stay in their secrets.
#[derive(Serialize)]
struct GrantOut<'a> {
    v: u32,
    kind: GrantKind,
    access: &'a str,
    refresh: Option<&'a str>,
    expires_at: Option<i64>,
}

/// The stored shape: a version, so a field can be added; nothing here prints.
#[derive(Deserialize)]
struct GrantJson {
    v: u32,
    kind: GrantKind,
    access: String,
    #[serde(default)]
    refresh: Option<String>,
    #[serde(default)]
    expires_at: Option<i64>,
}

impl Grant {
    /// A pasted token.
    #[must_use]
    pub fn pasted(token: Secret) -> Self {
        Grant {
            kind: GrantKind::Pasted,
            access: token,
            refresh: None,
            expires_at: None,
        }
    }

    fn to_json(&self) -> Result<Secret, ForgeError> {
        let write = |access: &str, refresh: Option<&str>| serde_json::to_string(&GrantOut { v: 1, kind: self.kind, access, refresh, expires_at: self.expires_at });
        let text = self.access.with(|access| match &self.refresh {
            Some(refresh) => refresh.with(|refresh| write(access, Some(refresh))),
            None => write(access, None),
        });
        text.map(Secret::new).map_err(|_| ForgeError::Keyring(String::from("the grant cannot be written")))
    }

    /// Reads a stored grant. The error never repeats the stored text.
    fn from_json(text: &str) -> Result<Grant, ForgeError> {
        let stored: GrantJson = serde_json::from_str(text)
            .map_err(|_| ForgeError::Keyring(String::from("the stored grant is not readable")))?;
        if stored.v != 1 || stored.access.is_empty() {
            return Err(ForgeError::Keyring(String::from(
                "the stored grant is not readable",
            )));
        }
        Ok(Grant {
            kind: stored.kind,
            access: Secret::new(stored.access),
            refresh: stored.refresh.filter(|r| !r.is_empty()).map(Secret::new),
            expires_at: stored.expires_at,
        })
    }

    /// Whether the access token should be renewed now ([`REFRESH_MARGIN_MS`] before it runs out).
    #[must_use]
    pub fn needs_refresh(&self, now_ms: i64) -> bool {
        self.expires_at
            .is_some_and(|at| at.saturating_sub(REFRESH_MARGIN_MS) <= now_ms)
    }

    /// Whether the access token has run out.
    #[must_use]
    pub fn is_expired(&self, now_ms: i64) -> bool {
        self.expires_at.is_some_and(|at| at <= now_ms)
    }
}

/// Makes a new grant from an old one (the OAuth refresh). The sign-in module implements it with
/// a client id; the store only calls it.
pub trait Refresher: Send + Sync {
    /// # Errors
    ///
    /// [`ForgeError::Unauthorized`] when the refresh token is rejected (sign in again).
    fn refresh(&self, grant: &Grant) -> Result<Grant, ForgeError>;

    /// The same for the account `id` (`host:login`). A refresher that needs the host (the OAuth
    /// client differs per host) overrides this; the default ignores the account.
    ///
    /// # Errors
    ///
    /// As [`Refresher::refresh`].
    fn refresh_account(&self, _id: &AccountId, grant: &Grant) -> Result<Grant, ForgeError> {
        self.refresh(grant)
    }
}

fn keyring_error(error: &azul_storage::keyring::KeyringError) -> ForgeError {
    ForgeError::Keyring(error.to_string())
}

/// The grants in the keyring.
#[derive(Clone)]
pub struct GrantStore {
    keyring: Arc<dyn KeyringStore>,
}

impl std::fmt::Debug for GrantStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("GrantStore")
    }
}

impl GrantStore {
    #[must_use]
    pub fn new(keyring: Arc<dyn KeyringStore>) -> Self {
        GrantStore { keyring }
    }

    /// Whether the account has a grant.
    ///
    /// # Errors
    ///
    /// [`ForgeError::Keyring`].
    pub fn exists(&self, id: &AccountId) -> Result<bool, ForgeError> {
        Ok(self
            .keyring
            .get(&id.grant_key())
            .map_err(|e| keyring_error(&e))?
            .is_some())
    }

    /// The grant of `id`; `None` when there is none.
    ///
    /// # Errors
    ///
    /// [`ForgeError::Keyring`], also for a stored text that is not a grant.
    pub fn load(&self, id: &AccountId) -> Result<Option<Grant>, ForgeError> {
        match self
            .keyring
            .get(&id.grant_key())
            .map_err(|e| keyring_error(&e))?
        {
            Some(text) => Grant::from_json(&text).map(Some),
            None => Ok(None),
        }
    }

    /// Stores the grant of `id`, replacing what was there.
    ///
    /// # Errors
    ///
    /// [`ForgeError::Keyring`].
    pub fn save(&self, id: &AccountId, grant: &Grant) -> Result<(), ForgeError> {
        let key = id.grant_key();
        let _held = self.keyring.hold(&key).map_err(|e| keyring_error(&e))?;
        grant
            .to_json()?
            .with(|text| self.keyring.set(&key, text))
            .map_err(|e| keyring_error(&e))
    }

    /// Removes the grant of `id` (an account without one is no error).
    ///
    /// # Errors
    ///
    /// [`ForgeError::Keyring`].
    pub fn delete(&self, id: &AccountId) -> Result<(), ForgeError> {
        let key = id.grant_key();
        let _held = self.keyring.hold(&key).map_err(|e| keyring_error(&e))?;
        self.keyring.delete(&key).map_err(|e| keyring_error(&e))
    }

    /// The access token of `id` to use at `now_ms`. Under the entry's lock: a grant near its end is
    /// renewed by `refresher` and written back, so a second caller waiting for the lock reads the
    /// new one. A token with no expiry is returned as it is.
    ///
    /// # Errors
    ///
    /// [`ForgeError::Keyring`] when there is no grant (the next door may help),
    /// [`ForgeError::Unauthorized`] when the token has run out and cannot be renewed, or the error
    /// of the refresh.
    pub fn access_token(
        &self,
        id: &AccountId,
        now_ms: i64,
        refresher: Option<&dyn Refresher>,
    ) -> Result<Secret, ForgeError> {
        let key = id.grant_key();
        // Another program holds the entry while it renews the token. That is no missing token: the caller
        // must not turn to another door, it can ask again.
        let _held = self
            .keyring
            .hold(&key)
            .map_err(|e| ForgeError::Transport(format!("the sign-in is in use by another program: {e}")))?;
        let text = self
            .keyring
            .get(&key)
            .map_err(|e| keyring_error(&e))?
            .ok_or_else(|| ForgeError::Keyring(String::from("no token is stored for this account")))?;
        let grant = Secret::new(text).with(Grant::from_json)?;
        if !grant.needs_refresh(now_ms) {
            return Ok(grant.access);
        }
        let renewable = grant.refresh.is_some();
        match (renewable, refresher) {
            (true, Some(refresher)) => {
                let fresh = refresher.refresh_account(id, &grant)?;
                // The old refresh token is used up now. If the keyring does not take the new one, a
                // second try is the last chance to keep it; the access token works in any case.
                let text = fresh.to_json()?;
                let keep = || text.with(|text| self.keyring.set(&key, text));
                if keep().is_err() {
                    let _ = keep();
                }
                Ok(fresh.access)
            }
            _ if grant.is_expired(now_ms) => Err(ForgeError::Unauthorized),
            // Near its end, not past it, and nothing to renew it with: use it while it works.
            _ => Ok(grant.access),
        }
    }
}

#[cfg(test)]
#[path = "accounts_test.rs"]
mod accounts_test;
