//! In-memory stand-in for [`crate::databases_backend::DatabasesBackend`], used by tests and `--sample` mode.
//!
//! Every server of a website has a world of its own: the database, the password (never shown and never in a call line), the health,
//! the statements, and a SHA-384 hash-chained log that can be verified, tampered with and exported.

use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard, PoisonError},
};

use azul_crypto::hash::{hash_role, HashRole};

use crate::{
    connect::Serve,
    databases::{read_address, valid_secret_name, valid_site_host, SiteOn},
    databases_backend::{AuditEntry, AuditFormat, AuditSummary, AuditVerify, BindPlan, DatabasesBackend, DatabasesError, DbHealth, PerServer, StatementRow, StatementState},
    secret_stores::Zeroizing,
    stalwart_plan::Secret,
    words::Words,
};

/// Genesis `prev_hash` for sequence 1 (96 zero hex chars, matching SHA-384 length).
const GENESIS_HASH: &str = "000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000";

#[derive(Default)]
struct SiteWorld {
    bound: Option<BindPlan>,
    secrets: BTreeMap<String, Zeroizing<String>>,
    statements: Vec<StatementRow>,
    audit: Vec<AuditEntry>,
    next_seq: u64,
}

#[derive(Default)]
struct World {
    now: u64,
    /// By the server and the host.
    sites: BTreeMap<(String, String), SiteWorld>,
    /// The members of the networks; a network that is not here has one server with its name.
    members: BTreeMap<String, Vec<String>>,
    /// The servers that do not answer.
    silent: Vec<String>,
    /// The servers refuse the settings of a database (they took the password before).
    no_bind: bool,
    /// The password the database takes; any one while there is none.
    password: Option<Zeroizing<String>>,
    calls: Vec<String>,
}

/// In-memory servers. Safe to share behind `Arc<dyn DatabasesBackend>`.
#[derive(Default)]
pub struct FakeDatabases {
    world: Mutex<World>,
}

fn hex_lower(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 0x0f) as usize] as char);
    }
    out
}

fn entry_hash(entry: &AuditEntry) -> String {
    let mut payload = String::new();
    payload.push_str(&entry.seq.to_string());
    payload.push('\0');
    payload.push_str(&entry.at.to_string());
    payload.push('\0');
    payload.push_str(&entry.action);
    payload.push('\0');
    if let Some(alias) = &entry.alias {
        payload.push_str(alias);
    }
    payload.push('\0');
    if let Some(stmt) = &entry.statement_id {
        payload.push_str(stmt);
    }
    payload.push('\0');
    if let Some(actor) = &entry.actor {
        payload.push_str(actor);
    }
    payload.push('\0');
    payload.push_str(&entry.outcome);
    payload.push('\0');
    payload.push_str(&entry.prev_hash);
    hex_lower(&hash_role(HashRole::Id, payload.as_bytes()).bytes)
}

fn verify_chain(entries: &[AuditEntry]) -> (Option<u64>, Option<u64>, u64) {
    let mut expected_prev = GENESIS_HASH.to_string();
    let mut expected_seq = 1u64;
    let mut intact: Option<u64> = None;
    let mut checked = 0u64;
    for entry in entries {
        checked += 1;
        if entry.seq != expected_seq || entry.prev_hash != expected_prev || entry.hash != entry_hash(entry) {
            return (intact, Some(entry.seq), checked);
        }
        intact = Some(entry.seq);
        expected_prev.clone_from(&entry.hash);
        expected_seq += 1;
    }
    (intact, None, checked)
}

fn append_audit(site: &mut SiteWorld, at: u64, action: &str, alias: Option<&str>, statement_id: Option<&str>, outcome: &str) {
    let seq = site.next_seq + 1;
    site.next_seq = seq;
    let prev_hash = site.audit.last().map_or_else(|| GENESIS_HASH.to_string(), |e| e.hash.clone());
    let mut entry = AuditEntry {
        seq,
        at,
        action: action.to_string(),
        alias: alias.map(ToString::to_string),
        statement_id: statement_id.map(ToString::to_string),
        actor: Some("sample@example.org".to_string()),
        outcome: outcome.to_string(),
        prev_hash,
        hash: String::new(),
    };
    entry.hash = entry_hash(&entry);
    site.audit.push(entry);
}

fn csv_cell(text: &str) -> String {
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

fn audit_to_csv(entries: &[AuditEntry]) -> String {
    let mut out = String::from("seq,at,action,alias,statement_id,actor,outcome,prev_hash,hash\n");
    for e in entries {
        let cells = [
            e.seq.to_string(),
            e.at.to_string(),
            csv_cell(&e.action),
            csv_cell(e.alias.as_deref().unwrap_or("")),
            csv_cell(e.statement_id.as_deref().unwrap_or("")),
            csv_cell(e.actor.as_deref().unwrap_or("")),
            csv_cell(&e.outcome),
            csv_cell(&e.prev_hash),
            csv_cell(&e.hash),
        ];
        out.push_str(&cells.join(","));
        out.push('\n');
    }
    out
}

impl World {
    fn servers(&self, to: &[Serve]) -> Vec<String> {
        to.iter()
            .flat_map(|serve| match serve {
                Serve::Proxy(name) => vec![name.clone()],
                Serve::Network(name) => self.members.get(name).cloned().unwrap_or_else(|| vec![name.clone()]),
            })
            .collect()
    }

    /// Runs `call` for every server of the website that answers.
    fn each<T>(&mut self, line: String, site: &SiteOn, mut call: impl FnMut(&mut SiteWorld, u64) -> Result<T, DatabasesError>) -> Result<PerServer<T>, DatabasesError> {
        if !valid_site_host(&site.host) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-bind-host-invalid")));
        }
        self.calls.push(line);
        let now = self.now;
        Ok(self
            .servers(&site.to)
            .into_iter()
            .map(|server| {
                let result = if self.silent.contains(&server) { Err(DatabasesError::Unreachable) } else { call(self.sites.entry((server.clone(), site.host.clone())).or_default(), now) };
                (server, result)
            })
            .collect())
    }
}

impl FakeDatabases {
    /// Servers without a website at the second `now`.
    #[must_use]
    pub fn new(now: u64) -> FakeDatabases {
        FakeDatabases { world: Mutex::new(World { now, ..World::default() }) }
    }

    /// The servers of the sample run: the two of the network `main`. Any website can get a database, and has statements and a log then.
    #[must_use]
    pub fn sample(now: u64) -> FakeDatabases {
        FakeDatabases::new(now).with_network("main", &["pages-vm-1", "pages-vm-2"])
    }

    fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The network `name` has these servers.
    #[must_use]
    pub fn with_network(self, name: &str, servers: &[&str]) -> FakeDatabases {
        self.world().members.insert(name.to_string(), servers.iter().map(ToString::to_string).collect());
        self
    }

    /// The database takes this password only.
    #[must_use]
    pub fn with_password(self, password: &str) -> FakeDatabases {
        self.world().password = Some(Zeroizing::new(password.to_string()));
        self
    }

    /// The servers take a password and refuse the settings after it.
    #[must_use]
    pub fn refusing_settings(self) -> FakeDatabases {
        self.world().no_bind = true;
        self
    }

    /// `server` does not answer (or does again).
    pub fn set_silent(&self, server: &str, silent: bool) {
        let mut world = self.world();
        world.silent.retain(|name| name != server);
        if silent {
            world.silent.push(server.to_string());
        }
    }

    /// Changes the entry `seq` of the log of `host` on `server` without its hash.
    pub fn tamper_audit(&self, server: &str, host: &str, seq: u64) {
        let mut world = self.world();
        if let Some(entry) = world.sites.get_mut(&(server.to_string(), host.to_string())).and_then(|site| site.audit.iter_mut().find(|e| e.seq == seq)) {
            entry.outcome = "tampered".to_string();
        }
    }

    /// What was called, in order. A password is never in it.
    #[must_use]
    pub fn calls(&self) -> Vec<String> {
        self.world().calls.clone()
    }

    /// The database that `server` has for `host`.
    #[must_use]
    pub fn bound(&self, server: &str, host: &str) -> Option<BindPlan> {
        self.world().sites.get(&(server.to_string(), host.to_string())).and_then(|site| site.bound.clone())
    }

    /// Whether `server` holds a password for `host`.
    #[must_use]
    pub fn has_secret(&self, server: &str, host: &str) -> bool {
        self.world().sites.get(&(server.to_string(), host.to_string())).is_some_and(|site| !site.secrets.is_empty())
    }
}

/// The statements a website has in the stand-in once it has a database.
fn sample_statements() -> Vec<StatementRow> {
    [("stmt-1", "Newest posts", "select", StatementState::Approved), ("stmt-2", "Add a comment", "insert", StatementState::Approved), ("stmt-3", "Export the users", "select", StatementState::Disabled)]
        .into_iter()
        .map(|(id, name, kind, state)| StatementRow { id: id.to_string(), name: name.to_string(), kind: kind.to_string(), state })
        .collect()
}

impl DatabasesBackend for FakeDatabases {
    fn is_sample(&self) -> bool {
        true
    }

    fn set_secret(&self, site: &SiteOn, name: &str, value: &Secret) -> Result<PerServer<()>, DatabasesError> {
        if !valid_secret_name(name) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-secret-name-invalid")));
        }
        self.world().each(format!("set_secret {} {name}", site.host), site, |world, now| {
            world.secrets.insert(name.to_string(), Zeroizing::new(value.expose().to_string()));
            append_audit(world, now, "set_secret", None, None, "ok");
            Ok(())
        })
    }

    fn bind(&self, plan: &BindPlan) -> Result<PerServer<()>, DatabasesError> {
        read_address(&plan.address, 2048).map_err(DatabasesError::Refused)?;
        if !plan.engine.served() {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-address-invalid")));
        }
        let refused = self.world().no_bind;
        self.world().each(format!("bind {} {} {:?}", plan.site.host, plan.address, plan.access), &plan.site, |world, now| {
            if refused {
                return Err(DatabasesError::Failed("this proxy has no such site".to_string()));
            }
            if world.bound.is_none() {
                world.statements = sample_statements();
            }
            world.bound = Some(plan.clone());
            append_audit(world, now, "bind", Some("main"), None, "ok");
            Ok(())
        })
    }

    fn unbind(&self, site: &SiteOn) -> Result<PerServer<()>, DatabasesError> {
        self.world().each(format!("unbind {}", site.host), site, |world, now| {
            world.bound = None;
            world.secrets.clear();
            append_audit(world, now, "unbind", Some("main"), None, "ok");
            Ok(())
        })
    }

    fn check(&self, site: &SiteOn) -> Result<PerServer<DbHealth>, DatabasesError> {
        let password = self.world().password.clone();
        self.world().each(format!("check {}", site.host), site, |world, _| {
            let Some(plan) = &world.bound else { return Ok(DbHealth { message: Some("this site has no database".to_string()), ..DbHealth::default() }) };
            let given = world.secrets.get(&plan.secret_name);
            let ok = match (&password, given) {
                (Some(wanted), Some(given)) => wanted == given,
                (None, Some(_)) => true,
                (_, None) => false,
            };
            Ok(if ok { DbHealth { ok, latency_ms: Some(12), message: None } } else { DbHealth { ok, latency_ms: None, message: Some("Access denied for user".to_string()) } })
        })
    }

    fn statements(&self, site: &SiteOn) -> Result<PerServer<Vec<StatementRow>>, DatabasesError> {
        self.world().each(format!("statements {}", site.host), site, |world, _| Ok(world.statements.clone()))
    }

    fn set_statement(&self, site: &SiteOn, id: &str, on: bool) -> Result<PerServer<()>, DatabasesError> {
        self.world().each(format!("statement {} {id} {}", site.host, if on { "on" } else { "off" }), site, |world, now| {
            let row = world.statements.iter_mut().find(|row| row.id == id).ok_or_else(|| DatabasesError::Refused(Words::new("azworkspace-model-unknown").arg("what", id)))?;
            row.state = if on { StatementState::Approved } else { StatementState::Disabled };
            append_audit(world, now, if on { "approve" } else { "disable" }, Some("main"), Some(id), "ok");
            Ok(())
        })
    }

    fn audit_read(&self, site: &SiteOn, limit: usize) -> Result<PerServer<AuditSummary>, DatabasesError> {
        self.world().each(format!("audit {} {limit}", site.host), site, |world, _| {
            let (chain_intact_up_to, broken_at, _) = verify_chain(&world.audit);
            let skip = world.audit.len().saturating_sub(limit);
            Ok(AuditSummary { chain_intact_up_to, broken_at, entries: world.audit.iter().skip(skip).cloned().collect() })
        })
    }

    fn audit_verify(&self, site: &SiteOn) -> Result<PerServer<AuditVerify>, DatabasesError> {
        self.world().each(format!("audit_verify {}", site.host), site, |world, _| {
            let (chain_intact_up_to, broken_at, checked) = verify_chain(&world.audit);
            Ok(AuditVerify { ok: broken_at.is_none(), chain_intact_up_to, broken_at, checked, message: None })
        })
    }

    fn audit_export(&self, server: &str, host: &str, format: AuditFormat) -> Result<String, DatabasesError> {
        let site = SiteOn { host: host.to_string(), to: vec![Serve::Proxy(server.to_string())] };
        let entries = self.world().each(format!("audit_export {server} {host} {}", format.cli_name()), &site, |world, _| Ok(world.audit.clone()))?;
        let entries = entries.into_iter().next().map_or(Err(DatabasesError::Unreachable), |(_, entries)| entries)?;
        match format {
            AuditFormat::Json => serde_json::to_string_pretty(&entries).map_err(|error| DatabasesError::Failed(error.to_string())),
            AuditFormat::Csv => Ok(audit_to_csv(&entries)),
        }
    }
}

#[cfg(test)]
#[path = "databases_backend_test.rs"]
mod databases_backend_test;
