//! The seam between the databases screen and the SQL relay managed by `azproxy`.
//!
//! [`DatabasesBackend`] is what the window asks of a site's relay: bind a database URL and secret
//! reference, rotate/set a secret over stdin (never argv or environment), check database health,
//! list/approve/disable SQL statements, and read/verify/export the hash-chained audit log.
//!
//! The real implementation calls `azproxy::cli::run` in-process (`apps/workspace/src/ws_databases_real.rs`);
//! [`crate::databases_backend_fake`] provides the in-memory stand-in for `--sample` mode and tests.
//! All CLI argument builders live here so the app, tests, and docs share a single contract.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{
    databases::{DbAccess, Engine},
    stalwart_plan::Secret,
    words::Words,
};

/// Default number of audit log entries fetched in one read.
pub const DEFAULT_AUDIT_LIMIT: usize = 50;

/// Why a call to the SQL relay backend did not succeed. Words are shown to the user; raw backend
/// messages are kept for logs and never shown directly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DatabasesError {
    /// This build has no real backend for the call.
    NotBuilt(&'static str),
    /// No machine answered (exit 75).
    Unreachable,
    /// The backend refused for a reason with its own words.
    Refused(Words),
    /// Anything else; the text is for the log only.
    Failed(String),
}

impl DatabasesError {
    /// What the program said, for the activity list.
    #[must_use]
    pub fn log_text(&self) -> Option<&str> {
        match self {
            DatabasesError::Failed(text) => Some(text),
            _ => None,
        }
    }

    /// The localized words for the user.
    #[must_use]
    pub fn words(&self) -> Words {
        match self {
            DatabasesError::NotBuilt(what) => Words::new("azworkspace-databases-backend-not-built").arg("what", what),
            DatabasesError::Unreachable => Words::new("azworkspace-databases-backend-unreachable"),
            DatabasesError::Refused(words) => words.clone(),
            DatabasesError::Failed(_) => Words::new("azworkspace-databases-backend-failed"),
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

/// Which proxies took a relay binding change and which missed it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[must_use]
pub struct DbDelivery {
    pub done: Vec<String>,
    pub missed: Vec<String>,
    /// The networks and single servers that said nothing: nobody knows whether they have the website.
    pub silent: Vec<String>,
}

impl DbDelivery {
    /// Every target took the change.
    #[must_use]
    pub fn complete(&self) -> bool {
        self.missed.is_empty()
    }
}

/// What a site does with its database, as its own `azproxy.json` says it. Of two servers the greater word is what suits both.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SiteNeed {
    /// It only reads.
    Reads,
    /// Its file does not say it.
    NotSaid,
    Writes,
}

impl SiteNeed {
    /// From the word that `azproxy site list --json` has for a site (`services.database`). A site without a part that uses a database, a word
    /// that is not known here and a proxy that does not say it yet are all not said.
    #[must_use]
    pub fn of_word(word: Option<&str>) -> SiteNeed {
        match word {
            Some("reads") => SiteNeed::Reads,
            Some("writes") => SiteNeed::Writes,
            Some(_) | None => SiteNeed::NotSaid,
        }
    }
}

/// The kinds of database that a site can use, as its own `azproxy.json` says it (`site.databases`), or the one of its template.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SiteKinds {
    /// Nobody told: each kind may be right, and the servers refuse a wrong one.
    NotSaid,
    /// These; none for a site that uses no database.
    Only(Vec<Engine>),
}

impl SiteKinds {
    /// From the words of `services.databases` in `azproxy site list --json`; `None` for a proxy that does not say it.
    #[must_use]
    pub fn of_words(words: Option<&[&str]>) -> SiteKinds {
        words.map_or(SiteKinds::NotSaid, |words| SiteKinds::Only(words.iter().filter_map(|word| Engine::of_scheme(word)).collect()))
    }

    /// The kinds of the template `name`, whose file says them. No name of an app stands here.
    #[must_use]
    pub fn of_template(name: &str) -> SiteKinds {
        let said = azlin_sdt::templates::find(name).map(azlin_sdt::templates::databases);
        match said {
            Some(Ok(kinds)) => SiteKinds::of_words(Some(&kinds.iter().map(|kind| kind.word()).collect::<Vec<_>>())),
            Some(Err(_)) | None => SiteKinds::NotSaid,
        }
    }

    #[must_use]
    pub fn fits(&self, engine: Engine) -> bool {
        match self {
            SiteKinds::NotSaid => true,
            SiteKinds::Only(kinds) => kinds.contains(&engine),
        }
    }

    /// What two servers of one site say together: what suits both.
    #[must_use]
    pub fn and(self, other: SiteKinds) -> SiteKinds {
        match (self, other) {
            (SiteKinds::NotSaid, said) | (said, SiteKinds::NotSaid) => said,
            (SiteKinds::Only(mine), SiteKinds::Only(theirs)) => SiteKinds::Only(mine.into_iter().filter(|kind| theirs.contains(kind)).collect()),
        }
    }

    /// Why `what` (a site or the name of its app) cannot use a database of the kind `engine`; `None` when it can.
    #[must_use]
    pub fn why_not(&self, engine: Engine, what: &str) -> Option<Words> {
        match self {
            SiteKinds::NotSaid => None,
            SiteKinds::Only(kinds) if kinds.contains(&engine) => None,
            SiteKinds::Only(kinds) if kinds.is_empty() => Some(Words::new("azworkspace-databases-site-uses-none").arg("what", what)),
            SiteKinds::Only(kinds) => Some(Words::new("azworkspace-databases-site-needs").arg("what", what).arg("kinds", kinds.iter().map(|kind| kind.label()).collect::<Vec<_>>().join(", "))),
        }
    }
}

/// What a site that is on the servers does with a database, and which kinds it can use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SiteUse {
    pub host: String,
    pub need: SiteNeed,
    pub kinds: SiteKinds,
}

/// Plan for binding a database to a page site via `azproxy relay bind`.
///
/// `url` must never contain an embedded password or token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BindPlan {
    pub host: String,
    pub alias: String,
    pub engine: Engine,
    pub url: String,
    pub access: DbAccess,
    pub secret_name: Option<String>,
}

impl BindPlan {
    /// Arguments for `azproxy relay bind --site HOST --alias ALIAS --engine ENGINE --url URL --access ro|rw [--secret NAME]`.
    #[must_use]
    pub fn args(&self) -> Vec<String> {
        let mut out = vec![
            "relay".to_string(),
            "bind".to_string(),
            "--site".to_string(),
            self.host.clone(),
            "--alias".to_string(),
            self.alias.clone(),
            "--engine".to_string(),
            self.engine.cli_name().to_string(),
            "--url".to_string(),
            self.url.clone(),
            "--access".to_string(),
            self.access.cli_name().to_string(),
        ];
        if let Some(secret) = &self.secret_name {
            if !secret.is_empty() {
                out.push("--secret".to_string());
                out.push(secret.clone());
            }
        }
        out
    }

    /// Arguments for `azproxy relay unbind --site HOST`.
    #[must_use]
    pub fn unbind_args(host: &str) -> Vec<String> {
        vec!["relay".to_string(), "unbind".to_string(), "--site".to_string(), host.to_string()]
    }

    /// Arguments for `azproxy set --site HOST --secret NAME` (value passed on stdin, never argv/env).
    #[must_use]
    pub fn set_secret_args(host: &str, name: &str) -> Vec<String> {
        vec!["set".to_string(), "--site".to_string(), host.to_string(), "--secret".to_string(), name.to_string()]
    }

    /// Arguments for `azproxy relay check --site HOST --alias ALIAS --json`.
    #[must_use]
    pub fn check_args(host: &str, alias: &str) -> Vec<String> {
        vec!["relay".to_string(), "check".to_string(), "--site".to_string(), host.to_string(), "--alias".to_string(), alias.to_string(), "--json".to_string()]
    }

    /// Arguments for `azproxy relay statements --site HOST --json`.
    #[must_use]
    pub fn statements_args(host: &str) -> Vec<String> {
        vec!["relay".to_string(), "statements".to_string(), "--site".to_string(), host.to_string(), "--json".to_string()]
    }

    /// Arguments for `azproxy relay approve --site HOST --id ID`.
    #[must_use]
    pub fn approve_args(host: &str, id: &str) -> Vec<String> {
        vec!["relay".to_string(), "approve".to_string(), "--site".to_string(), host.to_string(), "--id".to_string(), id.to_string()]
    }

    /// Arguments for `azproxy relay disable --site HOST --id ID`.
    #[must_use]
    pub fn disable_args(host: &str, id: &str) -> Vec<String> {
        vec!["relay".to_string(), "disable".to_string(), "--site".to_string(), host.to_string(), "--id".to_string(), id.to_string()]
    }

    /// Arguments for `azproxy relay audit --site HOST --limit N --json`.
    #[must_use]
    pub fn audit_args(host: &str, limit: usize) -> Vec<String> {
        vec![
            "relay".to_string(),
            "audit".to_string(),
            "--site".to_string(),
            host.to_string(),
            "--limit".to_string(),
            limit.to_string(),
            "--json".to_string(),
        ]
    }

    /// Arguments for `azproxy relay audit --site HOST --verify --json`.
    #[must_use]
    pub fn audit_verify_args(host: &str) -> Vec<String> {
        vec!["relay".to_string(), "audit".to_string(), "--site".to_string(), host.to_string(), "--verify".to_string(), "--json".to_string()]
    }

    /// Arguments for `azproxy relay audit --site HOST --export json|csv`.
    #[must_use]
    pub fn audit_export_args(host: &str, format: AuditFormat) -> Vec<String> {
        vec![
            "relay".to_string(),
            "audit".to_string(),
            "--site".to_string(),
            host.to_string(),
            "--export".to_string(),
            format.cli_name().to_string(),
        ]
    }
}

/// Result of `azproxy relay check --site HOST --alias ALIAS --json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DbHealth {
    pub host: String,
    pub alias: String,
    pub ok: bool,
    #[serde(default)]
    pub engine: Option<String>,
    #[serde(default)]
    pub latency_ms: Option<u64>,
    #[serde(default)]
    pub message: Option<String>,
    /// What the server says about a database that works: which part of the relay does not run with it, and why.
    #[serde(default)]
    pub note: Option<String>,
}

/// Approval state of a SQL relay statement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StatementState {
    Pending,
    Approved,
    Disabled,
    /// The list of the server leaves it out: it runs for nobody, whatever the owner says of it.
    Refused,
}

impl StatementState {
    /// Localization key for displaying this state.
    #[must_use]
    pub const fn label_key(self) -> &'static str {
        match self {
            StatementState::Pending => "azworkspace-databases-stmt-pending",
            StatementState::Approved => "azworkspace-databases-stmt-approved",
            StatementState::Disabled => "azworkspace-databases-stmt-disabled",
            StatementState::Refused => "azworkspace-databases-stmt-refused",
        }
    }
}

/// One allowlisted or pending SQL statement reported by `azproxy relay statements --json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatementRow {
    pub id: String,
    pub handle: String,
    pub alias: String,
    pub kind: String,
    pub state: StatementState,
    #[serde(default)]
    pub hits: u64,
}

/// One hash-chained audit entry reported by `azproxy relay audit --json`.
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
    /// Why it did not run.
    #[serde(default)]
    pub reason: Option<String>,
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
    /// Its value for `--export`.
    #[must_use]
    pub const fn cli_name(self) -> &'static str {
        match self {
            AuditFormat::Json => "json",
            AuditFormat::Csv => "csv",
        }
    }
}

/// Operations on a site's SQL relay. One handle is created at startup and shared; the real one
/// invokes `azproxy::cli::run` in-process, while [`crate::databases_backend_fake::FakeDatabases`]
/// keeps an in-memory world for tests and `--sample`.
pub trait DatabasesBackend: Send + Sync {
    /// Whether this backend is the in-memory sample stand-in.
    fn is_sample(&self) -> bool;

    /// The sites on all servers, each with what its own file says of its database. While a server is silent, no site only reads: the silent
    /// one may have a version of it that writes.
    ///
    /// # Errors
    ///
    /// [`DatabasesError::Unreachable`] when nobody answered, or [`DatabasesError::Failed`].
    fn uses(&self) -> Result<Vec<SiteUse>, DatabasesError>;

    /// Binds a database URL and optional secret name to a page site via `azproxy relay bind`.
    ///
    /// # Errors
    ///
    /// [`DatabasesError::Unreachable`], [`DatabasesError::Refused`], or [`DatabasesError::Failed`].
    fn bind(&self, plan: &BindPlan) -> Result<DbDelivery, DatabasesError>;

    /// Takes the database of `host` and its password away from the servers via `azproxy relay unbind`.
    ///
    /// # Errors
    ///
    /// [`DatabasesError::Unreachable`], [`DatabasesError::Refused`], or [`DatabasesError::Failed`].
    fn unbind(&self, host: &str) -> Result<DbDelivery, DatabasesError>;

    /// Sets or rotates a secret value on `host` via `azproxy set --site HOST --secret NAME` with
    /// the value passed strictly over stdin (zeroized in memory, never argv or environment).
    ///
    /// # Errors
    ///
    /// [`DatabasesError::Unreachable`], [`DatabasesError::Refused`], or [`DatabasesError::Failed`].
    fn set_secret(&self, host: &str, name: &str, value: &Secret) -> Result<DbDelivery, DatabasesError>;

    /// Checks connectivity for `(host, alias)`.
    ///
    /// # Errors
    ///
    /// [`DatabasesError::Unreachable`], [`DatabasesError::Refused`], or [`DatabasesError::Failed`].
    fn check(&self, host: &str, alias: &str) -> Result<DbHealth, DatabasesError>;

    /// Lists relay statements for `host`.
    ///
    /// # Errors
    ///
    /// [`DatabasesError::Unreachable`], [`DatabasesError::Refused`], or [`DatabasesError::Failed`].
    fn statements(&self, host: &str) -> Result<Vec<StatementRow>, DatabasesError>;

    /// Approves statement `id` on `host`.
    ///
    /// # Errors
    ///
    /// [`DatabasesError::Unreachable`], [`DatabasesError::Refused`], or [`DatabasesError::Failed`].
    fn approve_statement(&self, host: &str, id: &str) -> Result<(), DatabasesError>;

    /// Disables statement `id` on `host`.
    ///
    /// # Errors
    ///
    /// [`DatabasesError::Unreachable`], [`DatabasesError::Refused`], or [`DatabasesError::Failed`].
    fn disable_statement(&self, host: &str, id: &str) -> Result<(), DatabasesError>;

    /// Reads up to `limit` newest audit entries for `host`, along with chain verification status.
    ///
    /// # Errors
    ///
    /// [`DatabasesError::Unreachable`], [`DatabasesError::Refused`], or [`DatabasesError::Failed`].
    fn audit_read(&self, host: &str, limit: usize) -> Result<AuditSummary, DatabasesError>;

    /// Verifies the full hash chain of the audit log on `host`.
    ///
    /// # Errors
    ///
    /// [`DatabasesError::Unreachable`], [`DatabasesError::Refused`], or [`DatabasesError::Failed`].
    fn audit_verify(&self, host: &str) -> Result<AuditVerify, DatabasesError>;

    /// Exports the audit log of `host` in `format`.
    ///
    /// # Errors
    ///
    /// [`DatabasesError::Unreachable`], [`DatabasesError::Refused`], or [`DatabasesError::Failed`].
    fn audit_export(&self, host: &str, format: AuditFormat) -> Result<String, DatabasesError>;
}
