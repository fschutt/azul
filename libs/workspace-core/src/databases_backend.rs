//! The seam between the databases screen and the SQL relays on the servers.
//!
//! [`DatabasesBackend`] is what the window asks the servers of a website: to take its database and its password, to forget them, to
//! sign in to it once, to list the statements and switch one off, and to show the hash-chained log.
//!
//! Every call goes to the servers of the website ([`SiteOn`]), never to this computer, and answers for each of them ([`PerServer`]): the
//! outer error means that nothing was sent, the inner one that this server missed the call. The real one calls
//! `azproxy::relay::remote` over SSH (`apps/workspace/src/ws_databases_real.rs`); [`crate::databases_backend_fake`] stands in for it in
//! `--sample` mode and in the tests.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{
    databases::{DbAccess, DbTls, Engine, SiteOn},
    stalwart_plan::Secret,
    words::Words,
};

/// Default number of audit log entries fetched in one read.
pub const DEFAULT_AUDIT_LIMIT: usize = 50;

/// The most characters of what a server said that are shown.
const SAID_MAX: usize = 300;

/// Why a call did not succeed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DatabasesError {
    /// This build has no real backend for the call.
    NotBuilt(&'static str),
    /// The server did not answer (exit 75).
    Unreachable,
    /// Its azproxy is older than the call: update it first.
    TooOld,
    /// The backend refused for a reason with its own words.
    Refused(Words),
    /// Anything else, as the server said it.
    Failed(String),
}

impl DatabasesError {
    /// The localized words for the user.
    #[must_use]
    pub fn words(&self) -> Words {
        match self {
            DatabasesError::NotBuilt(what) => Words::new("azworkspace-databases-backend-not-built").arg("what", what),
            DatabasesError::Unreachable => Words::new("azworkspace-databases-backend-unreachable"),
            DatabasesError::TooOld => Words::new("azworkspace-databases-backend-old"),
            DatabasesError::Refused(words) => words.clone(),
            DatabasesError::Failed(why) => Words::new("azworkspace-databases-backend-failed").arg("why", why.trim().chars().take(SAID_MAX).collect::<String>()),
        }
    }
}

impl fmt::Display for DatabasesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DatabasesError::Failed(text) => write!(f, "databases backend failed: {text}"),
            other => write!(f, "{}", other.words()),
        }
    }
}

/// What each server of a website answered, by its name.
pub type PerServer<T> = Vec<(String, Result<T, DatabasesError>)>;

/// The database of a website, as its servers take it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BindPlan {
    pub site: SiteOn,
    pub engine: Engine,
    /// Never with a password.
    pub address: String,
    pub tls: DbTls,
    pub access: DbAccess,
    /// The name of the secret that holds the password on the servers.
    pub secret_name: String,
}

/// What came of signing in to the database once, from one server.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DbHealth {
    pub ok: bool,
    pub latency_ms: Option<u64>,
    /// What the database or the network said when it did not work.
    pub message: Option<String>,
}

/// Whether the servers run a statement of a website.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatementState {
    Approved,
    Disabled,
}

impl StatementState {
    /// Localization key for displaying this state.
    #[must_use]
    pub const fn label_key(self) -> &'static str {
        match self {
            StatementState::Approved => "azworkspace-databases-stmt-approved",
            StatementState::Disabled => "azworkspace-databases-stmt-disabled",
        }
    }
}

/// One statement of a website that visitors may send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatementRow {
    pub id: String,
    /// The name its developer gave it, else its handle.
    pub name: String,
    /// `select`, `insert`, ...
    pub kind: String,
    pub state: StatementState,
}

/// One hash-chained audit entry of `azproxy relay audit --json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEntry {
    pub seq: u64,
    pub at: u64,
    pub action: String,
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(default)]
    pub statement_id: Option<String>,
    #[serde(default)]
    pub actor: Option<String>,
    pub outcome: String,
    pub prev_hash: String,
    pub hash: String,
}

/// Output of `azproxy relay audit --site HOST --limit N --json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditSummary {
    #[serde(default)]
    pub chain_intact_up_to: Option<u64>,
    #[serde(default)]
    pub broken_at: Option<u64>,
    #[serde(default)]
    pub entries: Vec<AuditEntry>,
}

/// Output of `azproxy relay audit --site HOST --verify --json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditVerify {
    pub ok: bool,
    #[serde(default)]
    pub chain_intact_up_to: Option<u64>,
    #[serde(default)]
    pub broken_at: Option<u64>,
    #[serde(default)]
    pub checked: u64,
    #[serde(default)]
    pub message: Option<String>,
}

/// Export format for `azproxy relay audit --export`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AuditFormat {
    Json,
    Csv,
}

impl AuditFormat {
    /// Its name.
    #[must_use]
    pub const fn cli_name(self) -> &'static str {
        match self {
            AuditFormat::Json => "json",
            AuditFormat::Csv => "csv",
        }
    }
}

/// The calls to the relays of the servers. Every one blocks; only a job runs it.
///
/// The outer error of each: nothing was sent, because the servers are not known here or a name is refused.
pub trait DatabasesBackend: Send + Sync {
    /// Whether this backend is the in-memory sample stand-in.
    fn is_sample(&self) -> bool;

    /// Puts the password of the database on the servers. It travels inside the SSH connection and is in no argument and no variable.
    ///
    /// # Errors
    ///
    /// Nothing was sent.
    fn set_secret(&self, site: &SiteOn, name: &str, value: &Secret) -> Result<PerServer<()>, DatabasesError>;

    /// Gives the website its database.
    ///
    /// # Errors
    ///
    /// Nothing was sent.
    fn bind(&self, plan: &BindPlan) -> Result<PerServer<()>, DatabasesError>;

    /// Takes the database away from the website: the settings, the password and the one of its app.
    ///
    /// # Errors
    ///
    /// Nothing was sent.
    fn unbind(&self, site: &SiteOn) -> Result<PerServer<()>, DatabasesError>;

    /// Signs in to the database once from each server.
    ///
    /// # Errors
    ///
    /// Nothing was sent.
    fn check(&self, site: &SiteOn) -> Result<PerServer<DbHealth>, DatabasesError>;

    /// The statements that visitors may send.
    ///
    /// # Errors
    ///
    /// Nothing was sent.
    fn statements(&self, site: &SiteOn) -> Result<PerServer<Vec<StatementRow>>, DatabasesError>;

    /// Switches the statement `id` on or off.
    ///
    /// # Errors
    ///
    /// Nothing was sent.
    fn set_statement(&self, site: &SiteOn, id: &str, on: bool) -> Result<PerServer<()>, DatabasesError>;

    /// The newest `limit` entries of the log of each server, and how far its chain holds.
    ///
    /// # Errors
    ///
    /// Nothing was sent.
    fn audit_read(&self, site: &SiteOn, limit: usize) -> Result<PerServer<AuditSummary>, DatabasesError>;

    /// Checks the whole chain of the log on each server.
    ///
    /// # Errors
    ///
    /// Nothing was sent.
    fn audit_verify(&self, site: &SiteOn) -> Result<PerServer<AuditVerify>, DatabasesError>;

    /// The whole log of one server.
    ///
    /// # Errors
    ///
    /// The server did not answer, or the log is over the cap: never a part of it.
    fn audit_export(&self, server: &str, host: &str, format: AuditFormat) -> Result<String, DatabasesError>;
}
