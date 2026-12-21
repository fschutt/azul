//! The real seam of the databases screen: SQL relay operations through `azproxy::cli::run` in this
//! process, mirroring [`crate::ws_pages_real`] and [`crate::ws_connect_real`].
//!
//! Secrets passed to [`AzproxyDatabases::set_secret`] travel strictly through an in-memory `Input`
//! backed by `Zeroizing<Vec<u8>>` inside [`AzproxyConnect::run`] — never in argv, never in the
//! environment, and redacted from stderr messages. Owner keys are never created here: missing keys
//! return [`DatabasesError::Refused`] with [`NO_OWNER_KEY`]. Every call blocks; only a job runs it.

use azworkspace_core::{
    connect::NO_OWNER_KEY,
    databases::{read_address, valid_alias, valid_secret_name, valid_site_host},
    databases_backend::{
        AuditFormat, AuditSummary, AuditVerify, BindPlan, DatabasesBackend, DatabasesError, DbDelivery, DbHealth, StatementRow,
    },
    stalwart_plan::Secret,
    words::Words,
};
use serde_json::Value;

use crate::ws_connect_real::{AzproxyConnect, Ran};

/// The exit status `azproxy` returns when no server could be reached (sysexits `EX_TEMPFAIL`).
const TRY_LATER: i32 = 75;

/// Conservative cap for database URL validation inside direct backend calls.
const MAX_URL_BYTES: usize = 2048;

/// The most SQL statements read from one JSON response.
const MAX_STATEMENTS: usize = 1000;

/// The most audit entries read from one JSON response.
const MAX_AUDIT_ENTRIES: usize = 1000;

/// The most characters kept from a free-text message field in JSON output.
const MAX_TEXT_CHARS: usize = 300;

/// `azproxy` in this process, for the SQL relay of databases.
pub(crate) struct AzproxyDatabases {
    azproxy: AzproxyConnect,
}

impl AzproxyDatabases {
    /// Creates the backend using `azproxy`'s home, ssh folder, and owner keyring.
    pub(crate) fn new(azproxy: AzproxyConnect) -> AzproxyDatabases {
        AzproxyDatabases { azproxy }
    }

    fn keychain(&self) -> Result<azproxy::keychain::Keychain, DatabasesError> {
        self.azproxy.keychain().map_err(DatabasesError::Refused)
    }

    fn keychain_with_key(&self) -> Result<azproxy::keychain::Keychain, DatabasesError> {
        let failed = |why: String| Words::new("azworkspace-databases-backend-key-failed").arg("why", why);
        self.azproxy.keychain_with_key(&failed).map_err(DatabasesError::Refused)
    }
}

fn cap_text(text: &mut Option<String>) {
    if let Some(value) = text {
        if value.chars().count() > MAX_TEXT_CHARS {
            *value = value.chars().take(MAX_TEXT_CHARS).collect();
        }
    }
}

/// Maps a non-zero `azproxy` exit status into a [`DatabasesError`].
pub(crate) fn map_error(ran: &Ran) -> DatabasesError {
    if ran.status == TRY_LATER {
        return DatabasesError::Unreachable;
    }
    let lower = ran.why.to_ascii_lowercase();
    if lower.contains("no owner key") || lower.contains("owner-key") {
        return DatabasesError::Refused(Words::new(NO_OWNER_KEY));
    }
    DatabasesError::Failed(ran.why.clone())
}

/// Reads delivery info from `azproxy relay bind` output.
pub(crate) fn delivery_of(ran: &Ran, host: &str) -> Result<DbDelivery, DatabasesError> {
    if ran.status != 0 {
        return Err(map_error(ran));
    }
    let text = String::from_utf8_lossy(&ran.out);
    let missed = azproxy::networks::missed_in(&text);
    Ok(DbDelivery { done: vec![host.to_string()], missed })
}

/// Parses `azproxy relay check --site HOST --alias ALIAS --json`.
pub(crate) fn parse_health(json: &[u8]) -> Result<DbHealth, DatabasesError> {
    let mut health: DbHealth = serde_json::from_slice(json).map_err(|error| DatabasesError::Failed(format!("relay check: {error}")))?;
    cap_text(&mut health.message);
    Ok(health)
}

/// Parses `azproxy relay statements --site HOST --json` (accepts `{"statements":[...]}` or `[...]`).
pub(crate) fn parse_statements(json: &[u8]) -> Result<Vec<StatementRow>, DatabasesError> {
    let value: Value = serde_json::from_slice(json).map_err(|error| DatabasesError::Failed(format!("relay statements: {error}")))?;
    let list = match value {
        Value::Array(items) => items,
        Value::Object(mut map) => match map.remove("statements") {
            Some(Value::Array(items)) => items,
            _ => return Err(DatabasesError::Failed("relay statements: missing statements array".to_string())),
        },
        _ => return Err(DatabasesError::Failed("relay statements: expected object or array".to_string())),
    };
    let mut rows = Vec::with_capacity(list.len().min(MAX_STATEMENTS));
    for item in list.into_iter().take(MAX_STATEMENTS) {
        let row: StatementRow = serde_json::from_value(item).map_err(|error| DatabasesError::Failed(format!("relay statement row: {error}")))?;
        rows.push(row);
    }
    Ok(rows)
}

/// Parses `azproxy relay audit --site HOST --limit N --json`.
pub(crate) fn parse_audit(json: &[u8]) -> Result<AuditSummary, DatabasesError> {
    let mut summary: AuditSummary = serde_json::from_slice(json).map_err(|error| DatabasesError::Failed(format!("relay audit: {error}")))?;
    summary.entries.truncate(MAX_AUDIT_ENTRIES);
    Ok(summary)
}

/// Parses `azproxy relay audit --site HOST --verify --json`.
pub(crate) fn parse_audit_verify(json: &[u8]) -> Result<AuditVerify, DatabasesError> {
    let mut verify: AuditVerify = serde_json::from_slice(json).map_err(|error| DatabasesError::Failed(format!("relay audit verify: {error}")))?;
    cap_text(&mut verify.message);
    Ok(verify)
}

impl DatabasesBackend for AzproxyDatabases {
    fn is_sample(&self) -> bool {
        false
    }

    fn bind(&self, plan: &BindPlan) -> Result<DbDelivery, DatabasesError> {
        if !valid_site_host(&plan.host) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-bind-host-invalid")));
        }
        if !valid_alias(&plan.alias) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-alias-invalid")));
        }
        if let Some(name) = &plan.secret_name {
            if !valid_secret_name(name) {
                return Err(DatabasesError::Refused(Words::new("azworkspace-databases-secret-name-invalid")));
            }
        }
        read_address(&plan.url, MAX_URL_BYTES).map_err(DatabasesError::Refused)?;
        let ran = self.azproxy.run(self.keychain_with_key()?, &plan.args(), None);
        delivery_of(&ran, &plan.host)
    }

    fn set_secret(&self, host: &str, name: &str, value: &Secret) -> Result<(), DatabasesError> {
        if !valid_site_host(host) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-bind-host-invalid")));
        }
        if !valid_secret_name(name) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-secret-name-invalid")));
        }
        // `value` is passed strictly via in-memory stdin (`Zeroizing<Vec<u8>>`), never argv or env.
        let ran = self.azproxy.run(self.keychain_with_key()?, &BindPlan::set_secret_args(host, name), Some(value));
        if ran.status == 0 {
            Ok(())
        } else {
            Err(map_error(&ran))
        }
    }

    fn check(&self, host: &str, alias: &str) -> Result<DbHealth, DatabasesError> {
        if !valid_site_host(host) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-bind-host-invalid")));
        }
        if !valid_alias(alias) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-alias-invalid")));
        }
        let ran = self.azproxy.run(self.keychain()?, &BindPlan::check_args(host, alias), None);
        match parse_health(&ran.out) {
            Ok(health) => Ok(health),
            Err(_) if ran.status != 0 => Err(map_error(&ran)),
            Err(error) => Err(error),
        }
    }

    fn statements(&self, host: &str) -> Result<Vec<StatementRow>, DatabasesError> {
        if !valid_site_host(host) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-bind-host-invalid")));
        }
        let ran = self.azproxy.run(self.keychain()?, &BindPlan::statements_args(host), None);
        match parse_statements(&ran.out) {
            Ok(rows) => Ok(rows),
            Err(_) if ran.status != 0 => Err(map_error(&ran)),
            Err(error) => Err(error),
        }
    }

    fn approve_statement(&self, host: &str, id: &str) -> Result<(), DatabasesError> {
        if !valid_site_host(host) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-bind-host-invalid")));
        }
        let ran = self.azproxy.run(self.keychain_with_key()?, &BindPlan::approve_args(host, id), None);
        if ran.status == 0 {
            Ok(())
        } else {
            Err(map_error(&ran))
        }
    }

    fn disable_statement(&self, host: &str, id: &str) -> Result<(), DatabasesError> {
        if !valid_site_host(host) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-bind-host-invalid")));
        }
        let ran = self.azproxy.run(self.keychain_with_key()?, &BindPlan::disable_args(host, id), None);
        if ran.status == 0 {
            Ok(())
        } else {
            Err(map_error(&ran))
        }
    }

    fn audit_read(&self, host: &str, limit: usize) -> Result<AuditSummary, DatabasesError> {
        if !valid_site_host(host) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-bind-host-invalid")));
        }
        let capped = limit.min(MAX_AUDIT_ENTRIES);
        let ran = self.azproxy.run(self.keychain()?, &BindPlan::audit_args(host, capped), None);
        match parse_audit(&ran.out) {
            Ok(summary) => Ok(summary),
            Err(_) if ran.status != 0 => Err(map_error(&ran)),
            Err(error) => Err(error),
        }
    }

    fn audit_verify(&self, host: &str) -> Result<AuditVerify, DatabasesError> {
        if !valid_site_host(host) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-bind-host-invalid")));
        }
        let ran = self.azproxy.run(self.keychain()?, &BindPlan::audit_verify_args(host), None);
        match parse_audit_verify(&ran.out) {
            Ok(verify) => Ok(verify),
            Err(_) if ran.status != 0 => Err(map_error(&ran)),
            Err(error) => Err(error),
        }
    }

    fn audit_export(&self, host: &str, format: AuditFormat) -> Result<String, DatabasesError> {
        if !valid_site_host(host) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-bind-host-invalid")));
        }
        let ran = self.azproxy.run(self.keychain()?, &BindPlan::audit_export_args(host, format), None);
        if ran.status != 0 {
            return Err(map_error(&ran));
        }
        Ok(String::from_utf8_lossy(&ran.out).into_owned())
    }
}

#[cfg(test)]
#[path = "ws_databases_real_test.rs"]
mod ws_databases_real_test;
