//! The databases: connections to provider-hosted databases (Azlin hosts none), bound to page sites
//! through the `azproxy` SQL relay.
//!
//! Model mutations live in `azworkspace_core::databases`; relay operations go through
//! [`DatabasesBackend`] on a worker thread ([`Job`] / [`run`] / [`apply`]), matching the pattern of
//! `ws_deploy`. Secret values typed in the Add or Rotate sheets are held in a zeroizing [`Secret`],
//! passed strictly to `set_secret` over stdin, wiped from UI drafts immediately, and never persisted
//! in workspace JSON.

use std::{collections::BTreeMap, sync::Arc};

use azworkspace_core::{
    admin_model::Workspace,
    databases::{read_secret_name, valid_site_host, DbAccess},
    databases_backend::{
        AuditFormat, AuditSummary, AuditVerify, BindPlan, DatabasesBackend, DbHealth, StatementRow, DEFAULT_AUDIT_LIMIT,
    },
    pages::PagesCtx,
    stalwart_plan::Secret,
    words::Words,
};

use crate::screen::{self, Facts};

/// What lies over the Databases page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DatabaseSheet {
    /// The form that adds a database (with optional secret name and initial secret value).
    Add,
    /// The question before a database is taken out of the list (removes its bindings too).
    Remove { id: String },
    /// Binds a database to a page site (host, alias, access).
    Bind { id: String },
    /// Sets or rotates a database secret on a bound site (value sent via stdin, wiped immediately).
    RotateSecret { id: String },
    /// Lists SQL relay statements for a site, with Approve and Disable actions.
    Statements { id: String, host: String },
    /// Shows the hash-chained audit log for a site, with Verify and JSON/CSV export.
    Audit { id: String, host: String },
}

/// What the buttons of the databases screen do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DatabasesAct {
    /// Opens a sheet with its form reset.
    Sheet(DatabaseSheet),
    /// Closes the open sheet (and wipes any staged secret value).
    Back,
    /// "Add database" of the form.
    Add,
    /// "Remove database" of the confirmation sheet.
    Remove(String),
    /// Enter in a field of the open sheet.
    Enter,
    /// Submits the Bind sheet.
    Bind,
    /// Removes one site binding from a database.
    Unbind { id: String, host: String, alias: String },
    /// Selects read-only or read-write access in the Bind sheet.
    Access(DbAccess),
    /// Picks a host chip in the Bind or Rotate Secret sheet.
    PickHost(String),
    /// Submits the Rotate Secret sheet.
    RotateSecret,
    /// Checks connectivity for one `(host, alias)` binding.
    Check { id: String, host: String, alias: String },
    /// Refreshes statements for `host`.
    LoadStatements { host: String },
    /// Approves statement `statement` on `host`.
    ApproveStatement { host: String, statement: String },
    /// Disables statement `statement` on `host`.
    DisableStatement { host: String, statement: String },
    /// Refreshes the audit log for `host`.
    LoadAudit { host: String },
    /// Verifies the full audit hash chain on `host`.
    VerifyAudit { host: String },
    /// Exports the audit log of `host` in `format`.
    ExportAudit { host: String, format: AuditFormat },
}

/// The text fields of the databases screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DatabaseField {
    /// The name of the database being added.
    Name,
    /// Where it is. Never a password: the model refuses an address that holds one.
    Address,
    /// Optional secret name referencing the credential (never the password itself).
    SecretName,
    /// Masked secret value sent via stdin to `set_secret` and wiped immediately.
    SecretValue,
    /// Target page site host (e.g. `wp.azlin.io`) for binding or setting a secret.
    BindHost,
    /// Relay alias (e.g. `main`) for binding.
    BindAlias,
}

/// What the forms of the databases screen hold. Never serialized.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DatabasesDrafts {
    pub(crate) name: String,
    pub(crate) address: String,
    pub(crate) secret_name: String,
    pub(crate) secret_value: Secret,
    pub(crate) bind_host: String,
    pub(crate) bind_alias: String,
}

impl Default for DatabasesDrafts {
    fn default() -> DatabasesDrafts {
        DatabasesDrafts {
            name: String::new(),
            address: String::new(),
            secret_name: String::new(),
            secret_value: Secret::new(""),
            bind_host: String::new(),
            bind_alias: String::new(),
        }
    }
}

impl DatabasesDrafts {
    #[cfg(test)]
    pub(crate) fn get(&self, field: DatabaseField) -> &str {
        match field {
            DatabaseField::Name => &self.name,
            DatabaseField::Address => &self.address,
            DatabaseField::SecretName => &self.secret_name,
            DatabaseField::SecretValue => self.secret_value.expose(),
            DatabaseField::BindHost => &self.bind_host,
            DatabaseField::BindAlias => &self.bind_alias,
        }
    }

    pub(crate) fn set(&mut self, field: DatabaseField, text: &str) {
        match field {
            DatabaseField::Name => self.name = text.to_string(),
            DatabaseField::Address => self.address = text.to_string(),
            DatabaseField::SecretName => self.secret_name = text.to_string(),
            DatabaseField::SecretValue => self.secret_value = Secret::new(text),
            DatabaseField::BindHost => self.bind_host = text.to_string(),
            DatabaseField::BindAlias => self.bind_alias = text.to_string(),
        }
    }

    fn clear(&mut self) {
        self.name.clear();
        self.address.clear();
        self.secret_name.clear();
        self.secret_value = Secret::new("");
        self.bind_host.clear();
        self.bind_alias.clear();
    }
}

/// In-memory state of the databases screen. Never written to workspace JSON.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DatabasesUi {
    pub(crate) drafts: DatabasesDrafts,
    pub(crate) access: DbAccess,
    pub(crate) health: BTreeMap<(String, String), DbHealth>,
    pub(crate) statements: BTreeMap<String, Vec<StatementRow>>,
    pub(crate) audit: BTreeMap<String, AuditSummary>,
    pub(crate) audit_verify: BTreeMap<String, AuditVerify>,
    pub(crate) exported: Option<(AuditFormat, String)>,
}

impl DatabasesUi {
    /// Overwrites and drops any staged secret value immediately.
    pub(crate) fn clear_secret(&mut self) {
        self.drafts.secret_value = Secret::new("");
    }

    fn take_secret(&mut self) -> Option<Secret> {
        let taken = std::mem::replace(&mut self.drafts.secret_value, Secret::new(""));
        if taken.expose().is_empty() {
            None
        } else {
            Some(taken)
        }
    }
}

// ---- worker jobs ----

/// One blocking call to [`DatabasesBackend`]. Never prints or logs secret values.
#[derive(Clone)]
pub(crate) struct Job {
    backend: Arc<dyn DatabasesBackend>,
    call: Call,
}

#[derive(Clone)]
enum Call {
    Bind { plan: BindPlan },
    SetSecret { host: String, name: String, value: Secret },
    Check { host: String, alias: String },
    Statements { host: String },
    ApproveStatement { host: String, id: String },
    DisableStatement { host: String, id: String },
    AuditRead { host: String, limit: usize },
    AuditVerify { host: String },
    AuditExport { host: String, format: AuditFormat },
}

/// Which backend call completed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum What {
    Bind,
    SetSecret,
    Check,
    Statements,
    ApproveStatement,
    DisableStatement,
    AuditRead,
    AuditVerify,
    AuditExport,
}

/// Answer returned by [`run`]. Never holds a secret value.
#[derive(Clone, Debug)]
pub(crate) struct Answer {
    pub(crate) what: What,
    pub(crate) host: String,
    pub(crate) alias: Option<String>,
    pub(crate) result: Result<(), Words>,
    pub(crate) missed: Vec<String>,
    pub(crate) health: Option<DbHealth>,
    pub(crate) statements: Option<Vec<StatementRow>>,
    pub(crate) audit: Option<AuditSummary>,
    pub(crate) verify: Option<AuditVerify>,
    pub(crate) export: Option<(AuditFormat, String)>,
}

impl Answer {
    fn new(what: What, host: String, alias: Option<String>) -> Answer {
        Answer {
            what,
            host,
            alias,
            result: Ok(()),
            missed: Vec::new(),
            health: None,
            statements: None,
            audit: None,
            verify: None,
            export: None,
        }
    }
}

/// Runs `job`. Blocking: invoke on a worker thread.
pub(crate) fn run(job: Job) -> Answer {
    let backend = job.backend.as_ref();
    match job.call {
        Call::Bind { plan } => {
            let mut answer = Answer::new(What::Bind, plan.host.clone(), Some(plan.alias.clone()));
            match backend.bind(&plan) {
                Ok(delivery) => answer.missed = delivery.missed,
                Err(err) => answer.result = Err(err.words()),
            }
            answer
        }
        Call::SetSecret { host, name, value } => {
            let mut answer = Answer::new(What::SetSecret, host.clone(), None);
            if let Err(err) = backend.set_secret(&host, &name, &value) {
                answer.result = Err(err.words());
            }
            drop(value);
            answer
        }
        Call::Check { host, alias } => {
            let mut answer = Answer::new(What::Check, host.clone(), Some(alias.clone()));
            match backend.check(&host, &alias) {
                Ok(health) => answer.health = Some(health),
                Err(err) => answer.result = Err(err.words()),
            }
            answer
        }
        Call::Statements { host } => {
            let mut answer = Answer::new(What::Statements, host.clone(), None);
            match backend.statements(&host) {
                Ok(rows) => answer.statements = Some(rows),
                Err(err) => answer.result = Err(err.words()),
            }
            answer
        }
        Call::ApproveStatement { host, id } => {
            let mut answer = Answer::new(What::ApproveStatement, host.clone(), None);
            if let Err(err) = backend.approve_statement(&host, &id) {
                answer.result = Err(err.words());
            }
            answer
        }
        Call::DisableStatement { host, id } => {
            let mut answer = Answer::new(What::DisableStatement, host.clone(), None);
            if let Err(err) = backend.disable_statement(&host, &id) {
                answer.result = Err(err.words());
            }
            answer
        }
        Call::AuditRead { host, limit } => {
            let mut answer = Answer::new(What::AuditRead, host.clone(), None);
            match backend.audit_read(&host, limit) {
                Ok(summary) => answer.audit = Some(summary),
                Err(err) => answer.result = Err(err.words()),
            }
            answer
        }
        Call::AuditVerify { host } => {
            let mut answer = Answer::new(What::AuditVerify, host.clone(), None);
            match backend.audit_verify(&host) {
                Ok(verify) => answer.verify = Some(verify),
                Err(err) => answer.result = Err(err.words()),
            }
            answer
        }
        Call::AuditExport { host, format } => {
            let mut answer = Answer::new(What::AuditExport, host.clone(), None);
            match backend.audit_export(&host, format) {
                Ok(data) => answer.export = Some((format, data)),
                Err(err) => answer.result = Err(err.words()),
            }
            answer
        }
    }
}

/// What only this screen asks of its host.
#[derive(Clone)]
pub(crate) enum Out {
    Job { busy: &'static str, job: Job },
}

/// What the databases screen asks of its host.
pub(crate) type Cmd = screen::Cmd<DatabaseSheet, Out>;

/// The name a sheet of the databases has: for the state op.
pub(crate) fn name(sheet: &DatabaseSheet) -> &'static str {
    match sheet {
        DatabaseSheet::Add => "database-add",
        DatabaseSheet::Remove { .. } => "database-remove",
        DatabaseSheet::Bind { .. } => "database-bind",
        DatabaseSheet::RotateSecret { .. } => "database-rotate",
        DatabaseSheet::Statements { .. } => "database-statements",
        DatabaseSheet::Audit { .. } => "database-audit",
    }
}

fn ctx<'a>(f: &'a Facts<'_>) -> PagesCtx<'a> {
    PagesCtx { actor: f.actor, today: f.today, limits: f.limits }
}

fn dispatch(f: &Facts<'_>, busy: &'static str, call: Call, cmds: &mut Vec<Cmd>) {
    let job = Job { backend: f.backends.databases.clone(), call };
    cmds.push(Cmd::Out(Out::Job { busy, job }));
}

/// Opens a sheet with its form reset. Mutating sheets require server-management permission.
fn open_sheet(st: &mut DatabasesUi, model: &Workspace, f: &Facts<'_>, sheet: DatabaseSheet, cmds: &mut Vec<Cmd>) {
    let mutates = matches!(
        sheet,
        DatabaseSheet::Add | DatabaseSheet::Remove { .. } | DatabaseSheet::Bind { .. } | DatabaseSheet::RotateSecret { .. }
    );
    if mutates {
        if let Err(words) = model.may_change_databases(&ctx(f)) {
            cmds.push(Cmd::Notice(Some(words)));
            return;
        }
    }
    st.drafts.clear();
    st.access = DbAccess::ReadOnly;
    if let DatabaseSheet::RotateSecret { id } = &sheet {
        if let Some(db) = model.database(id) {
            if let Some(name) = &db.secret_name {
                st.drafts.secret_name.clone_from(name);
            }
            if let Some(binding) = db.bindings.first() {
                st.drafts.bind_host.clone_from(&binding.host);
            }
        }
    }
    cmds.push(Cmd::Unfocus);
    cmds.push(Cmd::Notice(None));
    match &sheet {
        DatabaseSheet::Statements { host, .. } => {
            dispatch(f, "azworkspace-busy-databases", Call::Statements { host: host.clone() }, cmds);
        }
        DatabaseSheet::Audit { host, .. } => {
            st.exported = None;
            dispatch(f, "azworkspace-busy-databases", Call::AuditRead { host: host.clone(), limit: DEFAULT_AUDIT_LIMIT }, cmds);
        }
        _ => {}
    }
    cmds.push(Cmd::Open(sheet));
}

/// "Add database" of the form. If a secret value was typed, it is sent via `set_secret` stdin and
/// wiped immediately (never kept in workspace JSON).
fn add(st: &mut DatabasesUi, model: &mut Workspace, f: &Facts<'_>, cmds: &mut Vec<Cmd>) {
    let secret_name = match read_secret_name(&st.drafts.secret_name) {
        Ok(name) => name,
        Err(words) => {
            cmds.push(Cmd::Notice(Some(words)));
            return;
        }
    };
    let has_secret_value = !st.drafts.secret_value.expose().is_empty();
    let bind_host = st.drafts.bind_host.trim().to_ascii_lowercase();
    if has_secret_value && secret_name.is_none() {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-databases-secret-name-empty"))));
        return;
    }
    if has_secret_value && !bind_host.is_empty() && !valid_site_host(&bind_host) {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-databases-bind-host-invalid"))));
        return;
    }
    match model.add_database_with_secret(&ctx(f), &st.drafts.name, &st.drafts.address, secret_name.as_deref()) {
        Ok(_) => {
            let secret = st.take_secret();
            st.drafts.clear();
            cmds.push(Cmd::Save);
            cmds.push(Cmd::Close);
            match (secret, secret_name) {
                (Some(value), Some(name)) if !bind_host.is_empty() => {
                    cmds.push(Cmd::Notice(None));
                    dispatch(f, "azworkspace-busy-databases", Call::SetSecret { host: bind_host, name, value }, cmds);
                }
                (Some(value), _) => {
                    drop(value);
                    cmds.push(Cmd::Notice(Some(Words::new("azworkspace-databases-secret-needs-bind"))));
                }
                _ => cmds.push(Cmd::Notice(None)),
            }
        }
        Err(words) => cmds.push(Cmd::Notice(Some(words))),
    }
}

fn bind(st: &mut DatabasesUi, model: &mut Workspace, f: &Facts<'_>, id: &str, cmds: &mut Vec<Cmd>) {
    let host = st.drafts.bind_host.trim().to_ascii_lowercase();
    let alias = st.drafts.bind_alias.trim().to_string();
    let access = st.access;
    match model.bind_site(&ctx(f), id, &host, &alias, access) {
        Ok(binding) => {
            let Some(db) = model.database(id) else { return };
            let plan = BindPlan {
                host: binding.host,
                alias: binding.alias,
                engine: db.engine,
                url: db.address.clone(),
                access: binding.access,
                secret_name: db.secret_name.clone(),
            };
            st.drafts.clear();
            cmds.push(Cmd::Notice(None));
            cmds.push(Cmd::Save);
            cmds.push(Cmd::Close);
            dispatch(f, "azworkspace-busy-databases", Call::Bind { plan }, cmds);
        }
        Err(words) => cmds.push(Cmd::Notice(Some(words))),
    }
}

fn rotate_secret(st: &mut DatabasesUi, model: &mut Workspace, f: &Facts<'_>, id: &str, cmds: &mut Vec<Cmd>) {
    if let Err(words) = model.may_change_databases(&ctx(f)) {
        cmds.push(Cmd::Notice(Some(words)));
        return;
    }
    let host = st.drafts.bind_host.trim().to_ascii_lowercase();
    if !valid_site_host(&host) {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-databases-bind-host-invalid"))));
        return;
    }
    let secret_name = match read_secret_name(&st.drafts.secret_name) {
        Ok(Some(name)) => name,
        Ok(None) => {
            cmds.push(Cmd::Notice(Some(Words::new("azworkspace-databases-secret-name-empty"))));
            return;
        }
        Err(words) => {
            cmds.push(Cmd::Notice(Some(words)));
            return;
        }
    };
    if st.drafts.secret_value.expose().is_empty() {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-databases-secret-value-empty"))));
        return;
    }
    if let Err(words) = model.set_database_secret_name(&ctx(f), id, Some(&secret_name)) {
        cmds.push(Cmd::Notice(Some(words)));
        return;
    }
    let Some(value) = st.take_secret() else {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-databases-secret-value-empty"))));
        return;
    };
    st.drafts.clear();
    cmds.push(Cmd::Notice(None));
    cmds.push(Cmd::Save);
    cmds.push(Cmd::Close);
    dispatch(f, "azworkspace-busy-databases", Call::SetSecret { host, name: secret_name, value }, cmds);
}

fn enter(st: &mut DatabasesUi, model: &mut Workspace, f: &Facts<'_>, sheet: Option<&DatabaseSheet>, cmds: &mut Vec<Cmd>) {
    match sheet {
        Some(DatabaseSheet::Add) => add(st, model, f, cmds),
        Some(DatabaseSheet::Bind { id }) => {
            let id = id.clone();
            bind(st, model, f, &id, cmds);
        }
        Some(DatabaseSheet::RotateSecret { id }) => {
            let id = id.clone();
            rotate_secret(st, model, f, &id, cmds);
        }
        _ => {}
    }
}

/// What the buttons of the databases do. `sheet` is the sheet of the databases that lies open, if one does.
pub(crate) fn update(st: &mut DatabasesUi, model: &mut Workspace, f: &Facts<'_>, sheet: Option<&DatabaseSheet>, msg: DatabasesAct) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    match msg {
        DatabasesAct::Sheet(sheet) => open_sheet(st, model, f, sheet, &mut cmds),
        DatabasesAct::Back => {
            st.clear_secret();
            cmds.push(Cmd::Close);
        }
        DatabasesAct::Enter => enter(st, model, f, sheet, &mut cmds),
        DatabasesAct::Add => add(st, model, f, &mut cmds),
        DatabasesAct::Remove(id) => match model.remove_database(&ctx(f), &id) {
            Ok(removed) => {
                for binding in removed.bindings {
                    st.health.remove(&(binding.host, binding.alias));
                }
                st.exported = None;
                cmds.push(Cmd::Notice(None));
                cmds.push(Cmd::Save);
                cmds.push(Cmd::Close);
            }
            Err(words) => cmds.push(Cmd::Notice(Some(words))),
        },
        DatabasesAct::Bind => {
            if let Some(DatabaseSheet::Bind { id }) = sheet {
                let id = id.clone();
                bind(st, model, f, &id, &mut cmds);
            }
        }
        DatabasesAct::Unbind { id, host, alias } => match model.unbind_site(&ctx(f), &id, &host, &alias) {
            Ok(removed) => {
                st.health.remove(&(removed.host, removed.alias));
                cmds.push(Cmd::Notice(None));
                cmds.push(Cmd::Save);
            }
            Err(words) => cmds.push(Cmd::Notice(Some(words))),
        },
        DatabasesAct::Access(access) => st.access = access,
        DatabasesAct::PickHost(host) => st.drafts.bind_host = host,
        DatabasesAct::RotateSecret => {
            if let Some(DatabaseSheet::RotateSecret { id }) = sheet {
                let id = id.clone();
                rotate_secret(st, model, f, &id, &mut cmds);
            }
        }
        DatabasesAct::Check { id: _, host, alias } => {
            dispatch(f, "azworkspace-busy-databases", Call::Check { host, alias }, &mut cmds);
        }
        DatabasesAct::LoadStatements { host } => {
            dispatch(f, "azworkspace-busy-databases", Call::Statements { host }, &mut cmds);
        }
        DatabasesAct::ApproveStatement { host, statement } => {
            if let Err(words) = model.may_change_databases(&ctx(f)) {
                cmds.push(Cmd::Notice(Some(words)));
            } else {
                dispatch(f, "azworkspace-busy-databases", Call::ApproveStatement { host, id: statement }, &mut cmds);
            }
        }
        DatabasesAct::DisableStatement { host, statement } => {
            if let Err(words) = model.may_change_databases(&ctx(f)) {
                cmds.push(Cmd::Notice(Some(words)));
            } else {
                dispatch(f, "azworkspace-busy-databases", Call::DisableStatement { host, id: statement }, &mut cmds);
            }
        }
        DatabasesAct::LoadAudit { host } => {
            dispatch(f, "azworkspace-busy-databases", Call::AuditRead { host, limit: DEFAULT_AUDIT_LIMIT }, &mut cmds);
        }
        DatabasesAct::VerifyAudit { host } => {
            dispatch(f, "azworkspace-busy-databases", Call::AuditVerify { host }, &mut cmds);
        }
        DatabasesAct::ExportAudit { host, format } => {
            dispatch(f, "azworkspace-busy-databases", Call::AuditExport { host, format }, &mut cmds);
        }
    }
    cmds
}

/// Applies the result of a completed relay backend job into UI state.
pub(crate) fn apply(st: &mut DatabasesUi, _model: &mut Workspace, f: &Facts<'_>, answer: Answer) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    if let Err(words) = answer.result {
        cmds.push(Cmd::Notice(Some(words)));
        return cmds;
    }
    match answer.what {
        What::Bind => {
            if answer.missed.is_empty() {
                cmds.push(Cmd::Notice(Some(Words::new("azworkspace-databases-done-bind").arg("host", &answer.host))));
            } else {
                cmds.push(Cmd::Notice(Some(
                    Words::new("azworkspace-databases-bind-partial")
                        .arg("host", &answer.host)
                        .arg("missed", answer.missed.join(", ")),
                )));
            }
        }
        What::SetSecret => {
            cmds.push(Cmd::Notice(Some(Words::new("azworkspace-databases-done-secret").arg("host", &answer.host))));
        }
        What::Check => {
            if let Some(health) = answer.health {
                let key = (health.host.clone(), health.alias.clone());
                let notice = if health.ok {
                    Words::new("azworkspace-databases-check-ok").arg("alias", &health.alias)
                } else {
                    Words::new("azworkspace-databases-check-failed").arg("alias", &health.alias)
                };
                st.health.insert(key, health);
                cmds.push(Cmd::Notice(Some(notice)));
            }
        }
        What::Statements => {
            if let Some(rows) = answer.statements {
                st.statements.insert(answer.host, rows);
            }
        }
        What::ApproveStatement => {
            cmds.push(Cmd::Notice(Some(Words::new("azworkspace-databases-stmt-approved-done"))));
            dispatch(f, "azworkspace-busy-databases", Call::Statements { host: answer.host }, &mut cmds);
        }
        What::DisableStatement => {
            cmds.push(Cmd::Notice(Some(Words::new("azworkspace-databases-stmt-disabled-done"))));
            dispatch(f, "azworkspace-busy-databases", Call::Statements { host: answer.host }, &mut cmds);
        }
        What::AuditRead => {
            if let Some(summary) = answer.audit {
                st.audit.insert(answer.host, summary);
            }
        }
        What::AuditVerify => {
            if let Some(verify) = answer.verify {
                let notice = if verify.ok {
                    match verify.chain_intact_up_to {
                        Some(seq) => Words::new("azworkspace-databases-audit-intact").arg("seq", seq),
                        None => Words::new("azworkspace-databases-audit-empty"),
                    }
                } else {
                    Words::new("azworkspace-databases-audit-tampered").arg("seq", verify.broken_at.unwrap_or(0))
                };
                st.audit_verify.insert(answer.host, verify);
                cmds.push(Cmd::Notice(Some(notice)));
            }
        }
        What::AuditExport => {
            if let Some((format, data)) = answer.export {
                st.exported = Some((format, data.clone()));
                cmds.push(Cmd::Copy(data));
                cmds.push(Cmd::Notice(Some(Words::new("azworkspace-databases-audit-exported").arg("format", format.cli_name()))));
            }
        }
    }
    cmds
}

#[cfg(test)]
#[path = "ws_databases_test.rs"]
mod ws_databases_test;
