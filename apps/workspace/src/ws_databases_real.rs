//! The real seam of the databases screen: `azproxy::relay::remote`, which calls the relay on every server of a website over SSH with
//! the login of its record. Nothing of a database is written on this computer, and no owner key is needed. The password travels on the
//! standard input of the SSH connection. Every call blocks: only a job makes it.

use std::{path::PathBuf, sync::Arc};

use azproxy::{
    home::Home,
    relay::{
        backend::{BackendKind, DbAddress},
        remote::{self, BindSpec, BindTls, ExportFormat, OnServer, Servers},
        store::{BrowserAccess, WritePolicy},
    },
    Failure,
};
use azworkspace_core::{
    connect::Serve,
    databases::{read_address, DbAccess, DbTls, Engine, SiteOn, MAIN},
    databases_backend::{AuditFormat, AuditSummary, AuditVerify, BindPlan, DatabasesBackend, DatabasesError, DbHealth, PerServer, StatementRow, StatementState},
    secret_stores::Zeroizing,
    ssh::SshTransport,
    stalwart_plan::Secret,
    words::Words,
};
use serde_json::Value;

use crate::ws_connect_real::AzproxyConnect;

/// The longest address that is read.
const MAX_ADDRESS_CHARS: usize = 2048;
/// The most statements of one server that are shown.
const MAX_STATEMENTS: usize = 1000;
/// The most entries of a log that are read at once.
const MAX_AUDIT_ENTRIES: usize = 1000;
/// The most characters of a text of a server.
const MAX_TEXT_CHARS: usize = 300;

/// The relays of the servers in azproxy's home.
pub(crate) struct AzproxyDatabases {
    home: Option<PathBuf>,
    ssh: Arc<dyn SshTransport>,
}

/// The words of a failure of azproxy.
pub(crate) fn error_of(failure: &Failure) -> DatabasesError {
    let words = |key: &str| DatabasesError::Refused(Words::new(key));
    match failure.code.as_str() {
        "ssh-unreachable" => DatabasesError::Unreachable,
        "server-too-old" => DatabasesError::TooOld,
        "host-key-changed" | "host-key-mismatch" => words("azworkspace-program-host-key-changed"),
        "host-key-unconfirmed" => words("azworkspace-fleet-host-key"),
        "ssh-denied" => words("azworkspace-fleet-denied"),
        _ => DatabasesError::Failed(failure.message.clone()),
    }
}

/// What the relay is told of an engine; `None` for one it does not speak.
pub(crate) fn kind_of(engine: Engine) -> Option<BackendKind> {
    match engine {
        Engine::MySql => Some(BackendKind::MySql),
        Engine::LibSql => Some(BackendKind::LibSql),
        Engine::Postgres => None,
    }
}

fn servers(serve: &Serve) -> Servers {
    match serve {
        Serve::Network(name) => Servers::Network(name.clone()),
        Serve::Proxy(name) => Servers::Proxy(name.clone()),
    }
}

fn short(text: &str) -> String {
    text.trim().chars().take(MAX_TEXT_CHARS).collect()
}

impl AzproxyDatabases {
    /// The servers that this computer knows, over the app's SSH (which holds the keys the app keeps).
    pub(crate) fn of_this_computer(ssh: Arc<dyn SshTransport>) -> AzproxyDatabases {
        AzproxyDatabases { home: AzproxyConnect::of_this_computer().home().map(|home| home.dir().to_path_buf()), ssh }
    }

    #[cfg(test)]
    pub(crate) fn at(home: PathBuf, ssh: Arc<dyn SshTransport>) -> AzproxyDatabases {
        AzproxyDatabases { home: Some(home), ssh }
    }

    fn home(&self) -> Result<Home, DatabasesError> {
        self.home.clone().map(Home::new).ok_or_else(|| DatabasesError::Refused(Words::new("azworkspace-fleet-no-home")))
    }

    /// The call for every network or server of the website. One that is not known here has a row with its name, like a server that
    /// missed the call.
    fn each<A, T>(&self, site: &SiteOn, call: impl Fn(&dyn SshTransport, &Home, &Servers) -> Result<Vec<OnServer<A>>, Failure>, read: impl Fn(A) -> Result<T, DatabasesError>) -> Result<PerServer<T>, DatabasesError> {
        let home = self.home()?;
        let mut done = Vec::new();
        for serve in &site.to {
            match call(self.ssh.as_ref(), &home, &servers(serve)) {
                Ok(answers) => done.extend(answers.into_iter().map(|one| (one.proxy, one.result.map_err(|failure| error_of(&failure)).and_then(&read)))),
                Err(failure) => done.push((serve.name().to_string(), Err(error_of(&failure)))),
            }
        }
        Ok(done)
    }
}

/// Reads the JSON of a log.
fn read_json<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, DatabasesError> {
    serde_json::from_value(value).map_err(|error| DatabasesError::Failed(error.to_string()))
}

impl DatabasesBackend for AzproxyDatabases {
    fn is_sample(&self) -> bool {
        false
    }

    fn set_secret(&self, site: &SiteOn, name: &str, value: &Secret) -> Result<PerServer<()>, DatabasesError> {
        let bytes = Zeroizing::new(value.expose().as_bytes().to_vec());
        self.each(site, |ssh, home, to| remote::set_secret(ssh, home, to, &site.host, name, &bytes), Ok)
    }

    fn bind(&self, plan: &BindPlan) -> Result<PerServer<()>, DatabasesError> {
        let invalid = || DatabasesError::Refused(Words::new("azworkspace-databases-address-invalid"));
        read_address(&plan.address, MAX_ADDRESS_CHARS).map_err(DatabasesError::Refused)?;
        let engine = kind_of(plan.engine).ok_or_else(invalid)?;
        let spec = BindSpec {
            site: plan.site.host.clone(),
            alias: MAIN.to_string(),
            engine,
            address: DbAddress::parse(engine, &plan.address).map_err(|error| DatabasesError::Failed(error.to_string()))?,
            tls: match &plan.tls {
                DbTls::System => BindTls::System,
                DbTls::Ca(pem) => BindTls::CaPem(pem.clone()),
                DbTls::Plain => BindTls::Plaintext,
            },
            access: match plan.access {
                DbAccess::ReadOnly => WritePolicy::ReadOnly,
                DbAccess::ReadWrite => WritePolicy::Claim,
            },
            browser: BrowserAccess::Read,
            secret_name: plan.secret_name.clone(),
        };
        self.each(&plan.site, |ssh, home, to| remote::bind(ssh, home, to, &spec), Ok)
    }

    fn unbind(&self, site: &SiteOn) -> Result<PerServer<()>, DatabasesError> {
        self.each(site, |ssh, home, to| remote::unbind(ssh, home, to, &site.host), Ok)
    }

    fn check(&self, site: &SiteOn) -> Result<PerServer<DbHealth>, DatabasesError> {
        self.each(
            site,
            |ssh, home, to| remote::check(ssh, home, to, &site.host),
            |health| Ok(DbHealth { ok: health.ok, latency_ms: health.ok.then_some(health.latency_ms), message: health.message.as_deref().map(short).filter(|text| !text.is_empty()) }),
        )
    }

    fn statements(&self, site: &SiteOn) -> Result<PerServer<Vec<StatementRow>>, DatabasesError> {
        self.each(
            site,
            |ssh, home, to| remote::statements(ssh, home, to, &site.host),
            |rows| {
                Ok(rows
                    .into_iter()
                    .take(MAX_STATEMENTS)
                    .map(|row| StatementRow {
                        name: short(if row.name.is_empty() { &row.handle } else { &row.name }),
                        id: row.id,
                        kind: short(&row.kind),
                        state: if row.disabled { StatementState::Disabled } else { StatementState::Approved },
                    })
                    .collect())
            },
        )
    }

    fn set_statement(&self, site: &SiteOn, id: &str, on: bool) -> Result<PerServer<()>, DatabasesError> {
        self.each(site, |ssh, home, to| if on { remote::approve(ssh, home, to, &site.host, id) } else { remote::disable(ssh, home, to, &site.host, id) }, Ok)
    }

    fn audit_read(&self, site: &SiteOn, limit: usize) -> Result<PerServer<AuditSummary>, DatabasesError> {
        self.each(site, |ssh, home, to| remote::audit(ssh, home, to, &site.host, limit.min(MAX_AUDIT_ENTRIES)), |value| {
            let mut summary: AuditSummary = read_json(value)?;
            summary.entries.truncate(MAX_AUDIT_ENTRIES);
            Ok(summary)
        })
    }

    fn audit_verify(&self, site: &SiteOn) -> Result<PerServer<AuditVerify>, DatabasesError> {
        self.each(site, |ssh, home, to| remote::audit_verify(ssh, home, to, &site.host), read_json)
    }

    fn audit_export(&self, server: &str, host: &str, format: AuditFormat) -> Result<String, DatabasesError> {
        let format = match format {
            AuditFormat::Json => ExportFormat::Json,
            AuditFormat::Csv => ExportFormat::Csv,
        };
        let bytes = remote::audit_export(self.ssh.as_ref(), &self.home()?, server, host, format).map_err(|failure| error_of(&failure))?;
        String::from_utf8(bytes).map_err(|error| DatabasesError::Failed(error.to_string()))
    }
}

#[cfg(test)]
#[path = "ws_databases_real_test.rs"]
mod ws_databases_real_test;
