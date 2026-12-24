//! In-memory stand-in for [`crate::databases_backend::DatabasesBackend`], used by tests and
//! `--sample` mode.
//!
//! Stores site bindings, secret names (never logging secret values), health states, SQL statements
//! with approve/disable transitions, and a SHA-384 hash-chained audit log (via `azlin-crypto`) with
//! chain verification, tamper simulation, and JSON/CSV export.

use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard, PoisonError},
};

use azul_crypto::hash::{hash_role, HashRole};

use crate::{
    databases::{read_address, valid_alias, valid_secret_name, valid_site_host, DbAccess, Engine},
    databases_backend::{
        AuditEntry, AuditFormat, AuditSummary, AuditVerify, BindPlan, DatabasesBackend, DatabasesError, DbDelivery, DbHealth, SiteKinds, SiteNeed, SiteUse, StatementRow, StatementState,
    },
    secret_stores::Zeroizing,
    stalwart_plan::Secret,
    words::Words,
};

/// Genesis `prev_hash` for sequence 1 (96 zero hex chars, matching SHA-384 length).
const GENESIS_HASH: &str = "000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000";

#[derive(Clone, Debug)]
struct BindingEntry {
    engine: Engine,
    url: String,
    access: DbAccess,
    secret_name: Option<String>,
    health: DbHealth,
}

#[derive(Default)]
struct SiteWorld {
    bindings: BTreeMap<String, BindingEntry>,
    secrets: BTreeMap<String, Zeroizing<String>>,
    statements: Vec<StatementRow>,
    audit: Vec<AuditEntry>,
    next_seq: u64,
}

#[derive(Default)]
struct World {
    now: u64,
    sites: BTreeMap<String, SiteWorld>,
    /// What the files of the sites say.
    uses: BTreeMap<String, SiteUse>,
    /// The next question for the sites gets this.
    fail_uses: Option<DatabasesError>,
    fail: Option<DatabasesError>,
    calls: Vec<String>,
}

/// In-memory databases relay backend. Safe to share behind `Arc<dyn DatabasesBackend>`.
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
        reason: None,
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

impl FakeDatabases {
    /// An empty in-memory world at timestamp `now` (seconds since 1970).
    #[must_use]
    pub fn new(now: u64) -> FakeDatabases {
        FakeDatabases { world: Mutex::new(World { now, ..World::default() }) }
    }

    /// A pre-seeded sample world for `--sample` mode with one site (`wp.azlin.io`), one binding,
    /// three statements, and a valid hash-chained audit trail.
    #[must_use]
    pub fn sample(now: u64) -> FakeDatabases {
        let fake = FakeDatabases::new(now);
        let host = "wp.azlin.io";
        fake.seed_use(host, SiteNeed::Writes, SiteKinds::Only(vec![Engine::MySql]));
        fake.seed_binding(host, "main", Engine::MySql, "mysql://wp@db.example.net:3306/wp", DbAccess::ReadWrite, Some("WP_DB_PASS"));
        fake.add_statement(
            host,
            StatementRow {
                id: "stmt-1".to_string(),
                handle: "az_posts_list".to_string(),
                alias: "main".to_string(),
                kind: "select".to_string(),
                state: StatementState::Approved,
                hits: 142,
            },
        );
        fake.add_statement(
            host,
            StatementRow {
                id: "stmt-2".to_string(),
                handle: "az_comment_insert".to_string(),
                alias: "main".to_string(),
                kind: "insert".to_string(),
                state: StatementState::Pending,
                hits: 0,
            },
        );
        fake.add_statement(
            host,
            StatementRow {
                id: "stmt-3".to_string(),
                handle: "az_users_export".to_string(),
                alias: "main".to_string(),
                kind: "select".to_string(),
                state: StatementState::Disabled,
                hits: 3,
            },
        );
        let mut world = fake.world();
        if let Some(site) = world.sites.get_mut(host) {
            site.secrets.insert("WP_DB_PASS".to_string(), Zeroizing::new("sample-not-real".to_string()));
            append_audit(site, now.saturating_sub(3600), "bind", Some("main"), None, "ok");
            append_audit(site, now.saturating_sub(1800), "set_secret", None, None, "ok");
            append_audit(site, now.saturating_sub(600), "approve", Some("main"), Some("stmt-1"), "ok");
        }
        drop(world);
        fake
    }

    fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the file of `host` says about its database.
    pub fn seed_need(&self, host: &str, need: SiteNeed) {
        self.seed_use(host, need, SiteKinds::NotSaid);
    }

    /// The same, with the kinds of database that it can use.
    pub fn seed_use(&self, host: &str, need: SiteNeed, kinds: SiteKinds) {
        let host = host.to_ascii_lowercase();
        self.world().uses.insert(host.clone(), SiteUse { host, need, kinds });
    }

    /// The next question for the sites gets `error`. [`FakeDatabases::fail_next`] is for the changes.
    pub fn fail_next_look(&self, error: DatabasesError) {
        self.world().fail_uses = Some(error);
    }

    /// Seeds a binding without recording a call line.
    pub fn seed_binding(&self, host: &str, alias: &str, engine: Engine, url: &str, access: DbAccess, secret_name: Option<&str>) {
        let mut world = self.world();
        let site = world.sites.entry(host.to_ascii_lowercase()).or_default();
        site.bindings.insert(
            alias.to_string(),
            BindingEntry {
                engine,
                url: url.to_string(),
                access,
                secret_name: secret_name.map(ToString::to_string),
                health: DbHealth {
                    host: host.to_ascii_lowercase(),
                    alias: alias.to_string(),
                    ok: true,
                    engine: Some(engine.cli_name().to_string()),
                    latency_ms: Some(12),
                    message: None,
                    note: None,
                },
            },
        );
    }

    /// Overrides the clock used for new audit entries.
    pub fn set_now(&self, now: u64) {
        self.world().now = now;
    }

    /// Overrides the health report for `(host, alias)`.
    pub fn set_health(&self, host: &str, alias: &str, ok: bool, latency_ms: Option<u64>, message: Option<String>) {
        let mut world = self.world();
        let site = world.sites.entry(host.to_ascii_lowercase()).or_default();
        if let Some(entry) = site.bindings.get_mut(alias) {
            entry.health.ok = ok;
            entry.health.latency_ms = latency_ms;
            entry.health.message = message;
        } else {
            site.bindings.insert(
                alias.to_string(),
                BindingEntry {
                    engine: Engine::MySql,
                    url: String::new(),
                    access: DbAccess::ReadOnly,
                    secret_name: None,
                    health: DbHealth { host: host.to_ascii_lowercase(), alias: alias.to_string(), ok, engine: None, latency_ms, message, note: None },
                },
            );
        }
    }

    /// Adds or replaces a statement row for `host`.
    pub fn add_statement(&self, host: &str, row: StatementRow) {
        let mut world = self.world();
        let site = world.sites.entry(host.to_ascii_lowercase()).or_default();
        if let Some(existing) = site.statements.iter_mut().find(|s| s.id == row.id) {
            *existing = row;
        } else {
            site.statements.push(row);
        }
    }

    /// Simulates tampering with audit entry `seq` on `host` by altering its outcome without re-hashing.
    pub fn tamper_audit(&self, host: &str, seq: u64) {
        let mut world = self.world();
        if let Some(site) = world.sites.get_mut(&host.to_ascii_lowercase()) {
            if let Some(entry) = site.audit.iter_mut().find(|e| e.seq == seq) {
                entry.outcome = "tampered".to_string();
            }
        }
    }

    /// Causes the next call to return `error`.
    pub fn fail_next(&self, error: DatabasesError) {
        self.world().fail = Some(error);
    }

    /// Recorded call descriptions (never contains secret values).
    #[must_use]
    pub fn calls(&self) -> Vec<String> {
        self.world().calls.clone()
    }

    /// Whether a secret value has been set for `(host, name)`, without exposing its value.
    #[must_use]
    pub fn has_secret(&self, host: &str, name: &str) -> bool {
        self.world().sites.get(&host.to_ascii_lowercase()).is_some_and(|s| s.secrets.contains_key(name))
    }
}

impl World {
    fn start(&mut self, line: String) -> Result<(), DatabasesError> {
        self.calls.push(line);
        match self.fail.take() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

impl DatabasesBackend for FakeDatabases {
    fn is_sample(&self) -> bool {
        true
    }

    fn uses(&self) -> Result<Vec<SiteUse>, DatabasesError> {
        let mut world = self.world();
        match world.fail_uses.take() {
            Some(error) => Err(error),
            None => Ok(world.uses.values().cloned().collect()),
        }
    }

    fn bind(&self, plan: &BindPlan) -> Result<DbDelivery, DatabasesError> {
        if !valid_site_host(&plan.host) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-bind-host-invalid")));
        }
        if !valid_alias(&plan.alias) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-alias-invalid")));
        }
        if let Some(secret) = &plan.secret_name {
            if !valid_secret_name(secret) {
                return Err(DatabasesError::Refused(Words::new("azworkspace-databases-secret-name-invalid")));
            }
        }
        read_address(&plan.url, 2048).map_err(DatabasesError::Refused)?;

        let host = plan.host.to_ascii_lowercase();
        let mut world = self.world();
        let now = world.now;
        world.start(format!("bind {host} {} {} {}", plan.alias, plan.engine.cli_name(), plan.access.cli_name()))?;
        let site = world.sites.entry(host.clone()).or_default();
        site.bindings.insert(
            plan.alias.clone(),
            BindingEntry {
                engine: plan.engine,
                url: plan.url.clone(),
                access: plan.access,
                secret_name: plan.secret_name.clone(),
                health: DbHealth {
                    host: host.clone(),
                    alias: plan.alias.clone(),
                    ok: true,
                    engine: Some(plan.engine.cli_name().to_string()),
                    latency_ms: Some(15),
                    message: None,
                    note: None,
                },
            },
        );
        append_audit(site, now, "bind", Some(&plan.alias), None, "ok");
        Ok(DbDelivery { done: vec![host], missed: Vec::new(), silent: Vec::new() })
    }

    fn unbind(&self, host: &str) -> Result<DbDelivery, DatabasesError> {
        let host = host.to_ascii_lowercase();
        let mut world = self.world();
        let now = world.now;
        world.start(format!("unbind {host}"))?;
        if let Some(site) = world.sites.get_mut(&host) {
            site.bindings.clear();
            append_audit(site, now, "unbind", None, None, "ok");
        }
        Ok(DbDelivery { done: vec!["sample".to_string()], missed: Vec::new(), silent: Vec::new() })
    }

    fn set_secret(&self, host: &str, name: &str, value: &Secret) -> Result<DbDelivery, DatabasesError> {
        if !valid_site_host(host) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-bind-host-invalid")));
        }
        if !valid_secret_name(name) {
            return Err(DatabasesError::Refused(Words::new("azworkspace-databases-secret-name-invalid")));
        }
        let host = host.to_ascii_lowercase();
        let mut world = self.world();
        let now = world.now;
        world.start(format!("set_secret {host} {name}"))?;
        let site = world.sites.entry(host.clone()).or_default();
        site.secrets.insert(name.to_string(), Zeroizing::new(value.expose().to_string()));
        append_audit(site, now, "set_secret", None, None, "ok");
        Ok(DbDelivery { done: vec![host], missed: Vec::new(), silent: Vec::new() })
    }

    fn check(&self, host: &str, alias: &str) -> Result<DbHealth, DatabasesError> {
        let host = host.to_ascii_lowercase();
        let mut world = self.world();
        world.start(format!("check {host} {alias}"))?;
        let Some(entry) = world.sites.get(&host).and_then(|s| s.bindings.get(alias)) else {
            return Ok(DbHealth {
                host,
                alias: alias.to_string(),
                ok: false,
                engine: None,
                latency_ms: None,
                message: Some("binding not found".to_string()),
                note: None,
            });
        };
        Ok(entry.health.clone())
    }

    fn statements(&self, host: &str) -> Result<Vec<StatementRow>, DatabasesError> {
        let host = host.to_ascii_lowercase();
        let mut world = self.world();
        world.start(format!("statements {host}"))?;
        Ok(world.sites.get(&host).map(|s| s.statements.clone()).unwrap_or_default())
    }

    fn approve_statement(&self, host: &str, id: &str) -> Result<(), DatabasesError> {
        let host = host.to_ascii_lowercase();
        let mut world = self.world();
        let now = world.now;
        world.start(format!("approve {host} {id}"))?;
        let site = world.sites.get_mut(&host).ok_or_else(|| DatabasesError::Refused(Words::new("azworkspace-model-unknown").arg("what", &host)))?;
        let stmt = site
            .statements
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or_else(|| DatabasesError::Refused(Words::new("azworkspace-model-unknown").arg("what", id)))?;
        let alias = stmt.alias.clone();
        stmt.state = StatementState::Approved;
        append_audit(site, now, "approve", Some(&alias), Some(id), "ok");
        Ok(())
    }

    fn disable_statement(&self, host: &str, id: &str) -> Result<(), DatabasesError> {
        let host = host.to_ascii_lowercase();
        let mut world = self.world();
        let now = world.now;
        world.start(format!("disable {host} {id}"))?;
        let site = world.sites.get_mut(&host).ok_or_else(|| DatabasesError::Refused(Words::new("azworkspace-model-unknown").arg("what", &host)))?;
        let stmt = site
            .statements
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or_else(|| DatabasesError::Refused(Words::new("azworkspace-model-unknown").arg("what", id)))?;
        let alias = stmt.alias.clone();
        stmt.state = StatementState::Disabled;
        append_audit(site, now, "disable", Some(&alias), Some(id), "ok");
        Ok(())
    }

    fn audit_read(&self, host: &str, limit: usize) -> Result<AuditSummary, DatabasesError> {
        let host = host.to_ascii_lowercase();
        let mut world = self.world();
        world.start(format!("audit {host} {limit}"))?;
        let Some(site) = world.sites.get(&host) else {
            return Ok(AuditSummary::default());
        };
        let (chain_intact_up_to, broken_at, _) = verify_chain(&site.audit);
        let skip = site.audit.len().saturating_sub(limit);
        let entries = site.audit[skip..].to_vec();
        Ok(AuditSummary { chain_intact_up_to, broken_at, entries })
    }

    fn audit_verify(&self, host: &str) -> Result<AuditVerify, DatabasesError> {
        let host = host.to_ascii_lowercase();
        let mut world = self.world();
        world.start(format!("audit_verify {host}"))?;
        let Some(site) = world.sites.get(&host) else {
            return Ok(AuditVerify { ok: true, chain_intact_up_to: None, broken_at: None, checked: 0, message: None });
        };
        let (chain_intact_up_to, broken_at, checked) = verify_chain(&site.audit);
        let ok = broken_at.is_none();
        let message = broken_at.map(|seq| format!("chain broken at sequence {seq}"));
        Ok(AuditVerify { ok, chain_intact_up_to, broken_at, checked, message })
    }

    fn audit_export(&self, host: &str, format: AuditFormat) -> Result<String, DatabasesError> {
        let host = host.to_ascii_lowercase();
        let mut world = self.world();
        world.start(format!("audit_export {host} {}", format.cli_name()))?;
        let summary = match world.sites.get(&host) {
            Some(site) => {
                let (chain_intact_up_to, broken_at, _) = verify_chain(&site.audit);
                AuditSummary { chain_intact_up_to, broken_at, entries: site.audit.clone() }
            }
            None => AuditSummary::default(),
        };
        match format {
            AuditFormat::Json => serde_json::to_string_pretty(&summary).map_err(|e| DatabasesError::Failed(e.to_string())),
            AuditFormat::Csv => Ok(audit_to_csv(&summary.entries)),
        }
    }
}

#[cfg(test)]
#[path = "databases_backend_test.rs"]
mod databases_backend_test;
