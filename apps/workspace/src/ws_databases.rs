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
    connection::{read_pasted, Connection},
    databases::{read_secret_name, valid_site_host, Database, DbAccess, Engine, PASSWORD_NAME},
    databases_backend::{
        AuditEntry, AuditFormat, AuditSummary, AuditVerify, BindPlan, DatabasesBackend, DatabasesError, DbDelivery, DbHealth, SiteKinds, SiteNeed, SiteUse, StatementRow,
    },
    pages::{PageMode, PagesCtx},
    stalwart_plan::Secret,
    words::Words,
};

use crate::{
    screen::{self, Facts},
    ws_sign_out::Kind,
};

/// What a form says that cannot bind a page yet.
pub(crate) static CHOOSE_ACCESS: &str = "azworkspace-databases-access-choose";

/// What lies over the Databases page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DatabaseSheet {
    /// The form that adds a database: its kind, its connection and the website that uses it.
    Add,
    /// The question before a database is taken out of the list (removes its bindings too).
    Remove { id: String },
    /// Binds a database to a website, with its password when no website has it yet.
    Bind { id: String },
    /// The question before a page loses its database.
    Unbind { id: String, host: String, alias: String },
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
    /// "Disconnect" of the question.
    Unbind { id: String, host: String, alias: String },
    /// Shows the entries of the log with this result, or all.
    AuditResult(LogOf),
    /// Shows the entries of the log since then.
    AuditSince(LogSince),
    /// The kind of the database that is added.
    Kind(Engine),
    /// Selects read-only or read-write access for the website of the open form.
    Access(DbAccess),
    /// The website of the open form; empty for none yet.
    PickHost(String),
    /// Shows or hides what the program fills in by itself: the names.
    Advanced(Advanced),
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
    /// The name of the database in the list.
    Name,
    /// The server. A whole address that is pasted here fills the other fields, its password too.
    Server,
    Port,
    /// The name of the database on the server.
    Database,
    /// Who signs in there.
    User,
    /// Optional secret name referencing the credential (never the password itself).
    SecretName,
    /// Masked secret value sent via stdin to `set_secret` and wiped immediately.
    SecretValue,
    /// Relay alias (e.g. `main`) for binding.
    BindAlias,
    /// What an entry of the log has to hold to be shown: a statement, an action, a reason.
    AuditFilter,
}

/// What the forms of the databases screen hold. Never serialized.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DatabasesDrafts {
    pub(crate) name: String,
    pub(crate) connection: Connection,
    pub(crate) secret_name: String,
    pub(crate) secret_value: Secret,
    pub(crate) bind_host: String,
    pub(crate) bind_alias: String,
    pub(crate) audit_filter: String,
}

impl Default for DatabasesDrafts {
    fn default() -> DatabasesDrafts {
        DatabasesDrafts {
            name: String::new(),
            connection: Connection::default(),
            secret_name: String::new(),
            secret_value: Secret::new(""),
            bind_host: String::new(),
            bind_alias: String::new(),
            audit_filter: String::new(),
        }
    }
}

impl DatabasesDrafts {
    #[cfg(test)]
    pub(crate) fn get(&self, field: DatabaseField) -> &str {
        match field {
            DatabaseField::Name => &self.name,
            DatabaseField::Server => &self.connection.server,
            DatabaseField::Port => &self.connection.port,
            DatabaseField::Database => &self.connection.database,
            DatabaseField::User => &self.connection.user,
            DatabaseField::SecretName => &self.secret_name,
            DatabaseField::SecretValue => self.secret_value.expose(),
            DatabaseField::BindAlias => &self.bind_alias,
            DatabaseField::AuditFilter => &self.audit_filter,
        }
    }

    pub(crate) fn set(&mut self, field: DatabaseField, text: &str) {
        match field {
            DatabaseField::Name => self.name = text.to_string(),
            DatabaseField::Server => self.set_server(text),
            DatabaseField::Port => self.connection.port = text.to_string(),
            DatabaseField::Database => self.connection.database = text.to_string(),
            DatabaseField::User => self.connection.user = text.to_string(),
            DatabaseField::SecretName => self.secret_name = text.to_string(),
            DatabaseField::SecretValue => self.secret_value = Secret::new(text),
            DatabaseField::BindAlias => self.bind_alias = text.to_string(),
            DatabaseField::AuditFilter => self.audit_filter = text.to_string(),
        }
    }

    /// The name of a server, or a whole address. The words for an address that is not taken come with the button: it stays as it is until then.
    fn set_server(&mut self, text: &str) {
        match read_pasted(text) {
            Ok(pasted) => {
                self.connection = pasted.connection;
                if let Some(secret) = pasted.secret {
                    self.secret_value = secret;
                }
            }
            Err(_) => self.connection.server = text.to_string(),
        }
    }

    fn clear(&mut self) {
        *self = DatabasesDrafts::default();
    }
}

/// The access that the website of the open form gets.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum AccessDraft {
    /// What the website says that it needs.
    #[default]
    AsSaid,
    /// The person chose for the website `host`.
    Chosen { host: String, access: DbAccess },
}

/// Whether a page can be bound with what the form knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub(crate) enum Start {
    With(DbAccess),
    /// Nobody chose, and the page did not say it.
    Waits,
}

/// What the servers said about the websites and their databases.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Sites {
    #[default]
    NotAsked,
    Asked,
    Said(Vec<SiteUse>),
    /// Nobody could tell.
    NoAnswer(Words),
}

/// Whether the names that the program fills in are on show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Advanced {
    #[default]
    Hidden,
    Shown,
}

/// A website in the list of a form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SiteLine {
    pub(crate) host: String,
    /// Why this database is not for it: the line is grey.
    pub(crate) held: Option<Words>,
}

/// In-memory state of the databases screen. Never written to workspace JSON.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DatabasesUi {
    pub(crate) drafts: DatabasesDrafts,
    pub(crate) access: AccessDraft,
    pub(crate) sites: Sites,
    pub(crate) advanced: Advanced,
    /// How many questions for the websites are on their way: they change nothing, so no button waits for them.
    asking: usize,
    pub(crate) health: BTreeMap<(String, String), DbHealth>,
    pub(crate) statements: BTreeMap<String, Vec<StatementRow>>,
    pub(crate) audit: BTreeMap<String, AuditSummary>,
    pub(crate) audit_verify: BTreeMap<String, AuditVerify>,
    /// The entries of the log that are shown.
    pub(crate) audit_result: LogOf,
    pub(crate) audit_since: LogSince,
    pub(crate) exported: Option<(AuditFormat, String)>,
}

/// How many entries of the log a look reads: the filter looks at these.
pub(crate) const AUDIT_READ: usize = 1000;

/// The results the log is filtered by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum LogOf {
    #[default]
    All,
    /// What ran.
    Ran,
    /// What was refused or failed, and what this app has no word for.
    Stopped,
}

impl LogOf {
    fn holds(self, entry: &AuditEntry) -> bool {
        let ran = matches!(entry.outcome.as_str(), "allow" | "ok");
        match self {
            LogOf::All => true,
            LogOf::Ran => ran,
            LogOf::Stopped => !ran,
        }
    }
}

/// The time the log is filtered by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum LogSince {
    #[default]
    Ever,
    Hour,
    Day,
    Week,
}

impl LogSince {
    fn holds(self, entry: &AuditEntry, now: u64) -> bool {
        let ago = now.saturating_sub(entry.at);
        match self {
            LogSince::Ever => true,
            LogSince::Hour => ago <= 3_600,
            LogSince::Day => ago <= 86_400,
            LogSince::Week => ago <= 7 * 86_400,
        }
    }
}

impl DatabasesUi {
    /// The entries of the log of `host` that pass the filter, the newest first.
    pub(crate) fn audit_shown(&self, host: &str, now: u64) -> Vec<&AuditEntry> {
        let text = self.drafts.audit_filter.trim().to_lowercase();
        let holds = |field: &str| field.to_lowercase().contains(&text);
        let mut shown: Vec<&AuditEntry> = self
            .audit
            .get(host)
            .map_or(&[][..], |summary| &summary.entries)
            .iter()
            .filter(|entry| self.audit_result.holds(entry) && self.audit_since.holds(entry, now))
            .filter(|entry| text.is_empty() || holds(&entry.action) || holds(&entry.outcome) || [&entry.statement_id, &entry.reason, &entry.alias].into_iter().flatten().any(|field| holds(field)))
            .collect();
        shown.sort_by_key(|entry| std::cmp::Reverse(entry.seq));
        shown
    }

    /// The page of the open form.
    pub(crate) fn host(&self) -> String {
        self.drafts.bind_host.trim().to_ascii_lowercase()
    }

    /// What the servers said about the website `host`; none for one that they did not name.
    pub(crate) fn said_of(&self, host: &str) -> Option<&SiteUse> {
        match &self.sites {
            Sites::Said(sites) => sites.iter().find(|site| site.host.eq_ignore_ascii_case(host)),
            Sites::NotAsked | Sites::Asked | Sites::NoAnswer(_) => None,
        }
    }

    /// The access that the page `host` gets: what the person chose for it, else what its own file says.
    pub(crate) fn start(&self, host: &str) -> Start {
        match (&self.access, self.said_of(host).map(|site| site.need)) {
            (AccessDraft::Chosen { host: of, access }, _) if of == host => Start::With(*access),
            (_, Some(SiteNeed::Reads)) => Start::With(DbAccess::ReadOnly),
            (_, Some(SiteNeed::Writes)) => Start::With(DbAccess::ReadWrite),
            (_, Some(SiteNeed::NotSaid) | None) => Start::Waits,
        }
    }

    /// The websites for the list of a form that connects a database of the kind `engine`: the ones of the workspace, and the ones that only the
    /// servers know. `own` is the database that is there already: a website moves to it from another one, and none is taken away by the form that adds.
    pub(crate) fn lines(&self, model: &Workspace, engine: Engine, own: Option<&str>) -> Vec<SiteLine> {
        let pages = model.pages.list.iter().filter(|page| page.mode == PageMode::Proxy && valid_site_host(&page.address)).map(|page| page.address.to_ascii_lowercase());
        let there: Vec<String> = match &self.sites {
            Sites::Said(sites) => sites.iter().map(|site| site.host.to_ascii_lowercase()).filter(|host| valid_site_host(host)).collect(),
            Sites::NotAsked | Sites::Asked | Sites::NoAnswer(_) => Vec::new(),
        };
        let mut lines: Vec<SiteLine> = Vec::new();
        for host in pages.chain(there) {
            if !lines.iter().any(|line| line.host == host) {
                lines.push(SiteLine { held: self.why_not(model, engine, own, &host), host });
            }
        }
        lines
    }

    /// Why the website `host` does not get this database.
    fn why_not(&self, model: &Workspace, engine: Engine, own: Option<&str>, host: &str) -> Option<Words> {
        let app = model.pages.list.iter().find(|page| page.address.eq_ignore_ascii_case(host)).and_then(|page| page.app.as_ref()).map(|app| app.kind);
        // what is on the servers counts, and the template of the app while they say nothing
        let kinds = match self.said_of(host).map(|site| &site.kinds) {
            Some(SiteKinds::Only(kinds)) => SiteKinds::Only(kinds.clone()),
            Some(SiteKinds::NotSaid) | None => app.map_or(SiteKinds::NotSaid, |app| app.databases()),
        };
        let user = model.databases.list.iter().find(|database| database.bindings.iter().any(|binding| binding.host.eq_ignore_ascii_case(host)));
        kinds.why_not(engine, app.map_or(host, |app| app.label())).or_else(|| match (user, own) {
            (Some(other), None) => Some(Words::new("azworkspace-databases-site-has-one").arg("name", &other.name)),
            (Some(_), Some(_)) | (None, _) => None,
        })
    }

    /// Overwrites and drops any staged secret value immediately. An address that was not taken may hold a password too.
    pub(crate) fn clear_secret(&mut self) {
        self.drafts.secret_value = Secret::new("");
        if self.drafts.connection.server.contains("://") {
            self.drafts.connection.server.clear();
        }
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

impl Job {
    /// What it does, as far as a sign-out goes.
    pub(crate) const fn kind(&self) -> Kind {
        match &self.call {
            Call::Sites | Call::Check { .. } | Call::Statements { .. } | Call::AuditRead { .. } | Call::AuditVerify { .. } | Call::AuditExport { .. } => Kind::Looks,
            Call::Bind { .. } | Call::Unbind { .. } | Call::SetSecret { .. } | Call::ApproveStatement { .. } | Call::DisableStatement { .. } => Kind::Changes,
        }
    }
}

#[derive(Clone)]
enum Call {
    /// What the websites do with their databases.
    Sites,
    /// `secret` is sent first, when one was typed: the binding names it.
    Bind { id: String, plan: BindPlan, secret: Option<Secret> },
    Unbind { id: String, host: String, alias: String },
    /// The password of database `id` on every site that uses it, and each binding once more with `binds`: a site that missed a new name of the
    /// password before gets it with the next try.
    SetSecret { id: String, hosts: Vec<String>, name: String, value: Secret, binds: Vec<BindPlan> },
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
    Sites,
    Bind,
    Unbind,
    SetSecret,
    Check,
    Statements,
    ApproveStatement,
    DisableStatement,
    AuditRead,
    AuditVerify,
    AuditExport,
}

/// What the question for the websites brought.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Heard {
    Sites(Vec<SiteUse>),
    /// Nobody could tell, and why.
    Nobody(Words),
}

/// Answer returned by [`run`]. Never holds a secret value.
#[derive(Clone, Debug)]
pub(crate) struct Answer {
    pub(crate) what: What,
    pub(crate) host: String,
    pub(crate) alias: Option<String>,
    pub(crate) result: Result<(), Words>,
    pub(crate) missed: Vec<String>,
    /// The networks and servers that said nothing: a page may be there too, without the change.
    pub(crate) silent: Vec<String>,
    /// The database and the binding that at least one server took.
    pub(crate) bound: Option<(String, BindPlan)>,
    /// The database that no server of the page uses any more.
    pub(crate) unbound: Option<String>,
    /// The database and the name of its password that at least one site has now.
    pub(crate) named: Option<(String, String)>,
    /// What the servers said of the websites, when that was the question.
    pub(crate) heard: Option<Heard>,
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
            silent: Vec::new(),
            bound: None,
            unbound: None,
            named: None,
            heard: None,
            health: None,
            statements: None,
            audit: None,
            verify: None,
            export: None,
        }
    }
}

/// Whether every server took a change; the ones that did not are named. Answers who said nothing.
fn all_took(delivery: DbDelivery) -> Result<Vec<String>, DatabasesError> {
    if delivery.missed.is_empty() {
        return Ok(delivery.silent);
    }
    Err(DatabasesError::Refused(Words::new("azworkspace-databases-missed").arg("servers", delivery.missed.join(", "))))
}

/// The texts of a change of a page's servers, by how it went.
struct Texts {
    all: &'static str,
    /// Somebody said nothing and may have the page too.
    silent: &'static str,
    /// Somebody did not take it.
    missed: &'static str,
    missed_and_silent: &'static str,
}

static BIND_TEXTS: Texts = Texts {
    all: "azworkspace-databases-done-bind",
    silent: "azworkspace-databases-bind-silent",
    missed: "azworkspace-databases-bind-partial",
    missed_and_silent: "azworkspace-databases-bind-partial-silent",
};

static SECRET_TEXTS: Texts = Texts {
    all: "azworkspace-databases-done-secret",
    silent: "azworkspace-databases-secret-silent",
    missed: "azworkspace-databases-secret-partial",
    missed_and_silent: "azworkspace-databases-secret-partial-silent",
};

/// The words for a change that at least one server took.
fn done_words(answer: &Answer, texts: &Texts) -> Words {
    let (missed, silent) = (answer.missed.join(", "), answer.silent.join(", "));
    let words = match (missed.is_empty(), silent.is_empty()) {
        (true, true) => Words::new(texts.all),
        (true, false) => Words::new(texts.silent).arg("silent", silent),
        (false, true) => Words::new(texts.missed).arg("missed", missed),
        (false, false) => Words::new(texts.missed_and_silent).arg("missed", missed).arg("silent", silent),
    };
    words.arg("host", &answer.host)
}

/// Both lists of names, each name once.
fn joined(mut names: Vec<String>, more: Vec<String>) -> Vec<String> {
    for name in more {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// Runs `job`. Blocking: invoke on a worker thread.
pub(crate) fn run(job: Job) -> Answer {
    let backend = job.backend.as_ref();
    match job.call {
        Call::Sites => {
            let heard = match backend.uses() {
                Ok(sites) => Heard::Sites(sites),
                Err(err) => Heard::Nobody(err.words()),
            };
            Answer { heard: Some(heard), ..Answer::new(What::Sites, String::new(), None) }
        }
        Call::Bind { id, plan, secret } => {
            let mut answer = Answer::new(What::Bind, plan.host.clone(), Some(plan.alias.clone()));
            let sent = match (&secret, &plan.secret_name) {
                (Some(value), Some(name)) => backend.set_secret(&plan.host, name, value).and_then(all_took),
                (Some(_), None) | (None, _) => Ok(Vec::new()),
            };
            drop(secret);
            // who said nothing to the password may be back for the binding: it still has no password, or the old one
            match sent.and_then(|silent| Ok((silent, backend.bind(&plan)?))) {
                Ok((silent, delivery)) => {
                    (answer.missed, answer.silent) = (delivery.missed, joined(silent, delivery.silent));
                    answer.bound = Some((id, plan));
                }
                Err(err) => answer.result = Err(err.words()),
            }
            answer
        }
        Call::Unbind { id, host, alias } => {
            let mut answer = Answer::new(What::Unbind, host.clone(), Some(alias));
            match backend.unbind(&host) {
                // a server that missed it still has the password: the page stays on the list for another try
                Ok(delivery) if delivery.missed.is_empty() => answer.unbound = Some(id),
                Ok(delivery) => answer.missed = delivery.missed,
                Err(err) => answer.result = Err(err.words()),
            }
            answer
        }
        Call::SetSecret { id, hosts, name, value, binds } => {
            // each site is asked: one that does not answer keeps the new password from no other
            let (mut done, mut missed, mut silent, mut first) = (Vec::new(), Vec::new(), Vec::<String>::new(), None);
            for host in hosts {
                // the secret first: the binding names it
                let sent = backend.set_secret(&host, &name, &value).and_then(all_took);
                let bound = sent.and_then(|silent| match binds.iter().find(|plan| plan.host == host) {
                    Some(plan) => backend.bind(plan).and_then(all_took).map(|more| joined(silent, more)),
                    None => Ok(silent),
                });
                match bound {
                    Ok(names) => {
                        done.push(host);
                        // two sites can wait for the same network: it is named once
                        silent = joined(silent, names);
                    }
                    Err(err) => {
                        first.get_or_insert_with(|| err.words());
                        missed.push(host);
                    }
                }
            }
            drop(value);
            let mut answer = Answer::new(What::SetSecret, done.join(", "), None);
            match first.filter(|_| done.is_empty()) {
                Some(words) => answer.result = Err(words),
                None => (answer.named, answer.missed, answer.silent) = (Some((id, name)), missed, silent),
            }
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
        DatabaseSheet::Unbind { .. } => "database-unbind",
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
        DatabaseSheet::Add | DatabaseSheet::Remove { .. } | DatabaseSheet::Bind { .. } | DatabaseSheet::Unbind { .. } | DatabaseSheet::RotateSecret { .. }
    );
    if mutates {
        if let Err(words) = model.may_change_databases(&ctx(f)) {
            cmds.push(Cmd::Notice(Some(words)));
            return;
        }
    }
    st.drafts.clear();
    (st.audit_result, st.audit_since) = (LogOf::All, LogSince::Ever);
    (st.access, st.advanced) = (AccessDraft::AsSaid, Advanced::Hidden);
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
            dispatch(f, "azworkspace-busy-databases", Call::AuditRead { host: host.clone(), limit: AUDIT_READ }, cmds);
        }
        DatabaseSheet::Add | DatabaseSheet::Bind { .. } => ask_sites(st, f, cmds),
        DatabaseSheet::RotateSecret { id } if model.database(id).is_some_and(|database| database.bindings.is_empty()) => ask_sites(st, f, cmds),
        DatabaseSheet::RotateSecret { .. } | DatabaseSheet::Remove { .. } | DatabaseSheet::Unbind { .. } => {}
    }
    cmds.push(Cmd::Open(sheet));
}

/// Asks the servers for their websites and what each does with its database. What they said before stands until the answer is here.
fn ask_sites(st: &mut DatabasesUi, f: &Facts<'_>, cmds: &mut Vec<Cmd>) {
    if st.asking > 0 {
        return;
    }
    if !matches!(st.sites, Sites::Said(_)) {
        st.sites = Sites::Asked;
    }
    st.asking += 1;
    dispatch(f, "azworkspace-busy-databases", Call::Sites, cmds);
}

/// Nothing is bound yet: the servers are still asked, or the person has to choose.
fn wait(st: &DatabasesUi, cmds: &mut Vec<Cmd>) {
    cmds.push(Cmd::Notice(match &st.sites {
        Sites::Asked => None,
        Sites::NotAsked | Sites::Said(_) | Sites::NoAnswer(_) => Some(Words::new(CHOOSE_ACCESS)),
    }));
}

/// "Add database" of the form. A password that was typed or pasted goes to the servers of the website over the standard input and is wiped here
/// at once: the workspace keeps its name.
fn add(st: &mut DatabasesUi, model: &mut Workspace, f: &Facts<'_>, cmds: &mut Vec<Cmd>) {
    let (address, typed_name) = match (st.drafts.connection.address(), read_secret_name(&st.drafts.secret_name)) {
        (Ok(address), Ok(name)) => (address, name),
        (Err(words), _) | (_, Err(words)) => {
            cmds.push(Cmd::Notice(Some(words)));
            return;
        }
    };
    let has_secret_value = !st.drafts.secret_value.expose().is_empty();
    let secret_name = typed_name.or_else(|| has_secret_value.then(|| PASSWORD_NAME.to_string()));
    let bind_host = st.host();
    if !bind_host.is_empty() && !valid_site_host(&bind_host) {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-databases-bind-host-invalid"))));
        return;
    }
    // the form that adds a database takes no other one away from a page
    if let Some(other) = model.databases.list.iter().find(|db| db.bindings.iter().any(|binding| binding.host.eq_ignore_ascii_case(&bind_host))) {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-databases-page-has-one").arg("host", &bind_host).arg("name", &other.name))));
        return;
    }
    if let Some(why) = st.why_not(model, st.drafts.connection.engine, None, &bind_host).filter(|_| !bind_host.is_empty()) {
        cmds.push(Cmd::Notice(Some(why)));
        return;
    }
    let page = match st.start(&bind_host) {
        _ if bind_host.is_empty() => None,
        Start::With(access) => Some((bind_host, access)),
        Start::Waits => return wait(st, cmds),
    };
    let name = if st.drafts.name.trim().is_empty() { model.free_database_name(&st.drafts.connection.name()) } else { st.drafts.name.clone() };
    match model.add_database_with_secret(&ctx(f), &name, &address, secret_name.as_deref()) {
        Ok(added) => {
            let secret = st.take_secret();
            st.drafts.clear();
            cmds.push(Cmd::Save);
            cmds.push(Cmd::Close);
            match (page, secret) {
                (Some((host, access)), secret) => {
                    bind_to(model, f, &added.id, &host, "main", access, secret, cmds);
                }
                (None, Some(value)) => {
                    drop(value);
                    cmds.push(Cmd::Notice(Some(Words::new("azworkspace-databases-secret-needs-bind"))));
                }
                (None, None) => cmds.push(Cmd::Notice(None)),
            }
        }
        Err(words) => cmds.push(Cmd::Notice(Some(words))),
    }
}

/// What the servers of a site are told about database `db`.
fn plan_of(db: &Database, host: String, alias: String, access: DbAccess) -> BindPlan {
    BindPlan { host, alias, engine: db.engine, url: db.address.clone(), access, secret_name: db.secret_name.clone() }
}

/// Starts to bind a site to database `id`. The list has the binding when a server took it ([`apply`]). Answers whether it began.
#[allow(clippy::too_many_arguments)] // what the form holds, one by one
fn bind_to(model: &Workspace, f: &Facts<'_>, id: &str, host: &str, alias: &str, access: DbAccess, secret: Option<Secret>, cmds: &mut Vec<Cmd>) -> bool {
    // on a copy: the words for a name, an alias or a number of sites that is refused
    let mut trial = model.clone();
    let planned = trial.bind_site(&ctx(f), id, host, alias, access);
    match (planned, model.database(id)) {
        (Ok(binding), Some(db)) => {
            let plan = plan_of(db, binding.host, binding.alias, binding.access);
            cmds.push(Cmd::Notice(None));
            dispatch(f, "azworkspace-busy-databases", Call::Bind { id: id.to_string(), plan, secret }, cmds);
            true
        }
        (Err(words), _) => {
            cmds.push(Cmd::Notice(Some(words)));
            false
        }
        (Ok(_), None) => false,
    }
}

fn bind(st: &mut DatabasesUi, model: &mut Workspace, f: &Facts<'_>, id: &str, cmds: &mut Vec<Cmd>) {
    let host = st.host();
    if !valid_site_host(&host) {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-databases-choose-site"))));
        return;
    }
    let Some(database) = model.database(id) else { return };
    if let Some(why) = st.why_not(model, database.engine, Some(id), &host) {
        cmds.push(Cmd::Notice(Some(why)));
        return;
    }
    let access = match st.start(&host) {
        Start::With(access) => access,
        Start::Waits => return wait(st, cmds),
    };
    let alias = Some(st.drafts.bind_alias.trim()).filter(|alias| !alias.is_empty()).unwrap_or("main").to_string();
    let secret = st.take_secret();
    // the binding names the password, so it has its name first
    if secret.is_some() && database.secret_name.is_none() {
        if let Err(words) = model.set_database_secret_name(&ctx(f), id, Some(PASSWORD_NAME)) {
            cmds.push(Cmd::Notice(Some(words)));
            return;
        }
        cmds.push(Cmd::Save);
    }
    let typed = secret.clone();
    if bind_to(model, f, id, &host, &alias, access, secret, cmds) {
        st.drafts.clear();
        cmds.push(Cmd::Close);
    } else if let Some(typed) = typed {
        // the form stays open with what was typed
        st.drafts.secret_value = typed;
    }
}

fn rotate_secret(st: &mut DatabasesUi, model: &Workspace, f: &Facts<'_>, id: &str, cmds: &mut Vec<Cmd>) {
    if let Err(words) = model.may_change_databases(&ctx(f)) {
        cmds.push(Cmd::Notice(Some(words)));
        return;
    }
    let Some(db) = model.database(id) else { return };
    // the password changed at the provider: every site that uses the database needs the new one. The typed site is for one that none uses yet
    let hosts: Vec<String> = if db.bindings.is_empty() { vec![st.host()] } else { db.bindings.iter().map(|b| b.host.clone()).collect() };
    if !hosts.iter().all(|host| valid_site_host(host)) {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-databases-choose-site"))));
        return;
    }
    let secret_name = match read_secret_name(&st.drafts.secret_name) {
        Ok(name) => name.unwrap_or_else(|| PASSWORD_NAME.to_string()),
        Err(words) => {
            cmds.push(Cmd::Notice(Some(words)));
            return;
        }
    };
    if st.drafts.secret_value.expose().is_empty() {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-databases-secret-value-empty"))));
        return;
    }
    let named = Database { secret_name: Some(secret_name.clone()), ..db.clone() };
    let binds: Vec<BindPlan> = db.bindings.iter().map(|b| plan_of(&named, b.host.clone(), b.alias.clone(), b.access)).collect();
    let Some(value) = st.take_secret() else {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-databases-secret-value-empty"))));
        return;
    };
    st.drafts.clear();
    cmds.push(Cmd::Notice(None));
    cmds.push(Cmd::Close);
    dispatch(f, "azworkspace-busy-databases", Call::SetSecret { id: id.to_string(), hosts, name: secret_name, value, binds }, cmds);
}

fn enter(st: &mut DatabasesUi, model: &mut Workspace, f: &Facts<'_>, sheet: Option<&DatabaseSheet>, cmds: &mut Vec<Cmd>) {
    match sheet {
        Some(DatabaseSheet::Add) => add(st, model, f, cmds),
        Some(DatabaseSheet::Bind { id }) => {
            bind(st, model, f, id, cmds);
        }
        Some(DatabaseSheet::RotateSecret { id }) => {
            rotate_secret(st, model, f, id, cmds);
        }
        _ => {}
    }
}

/// Whether the press changes which page has which database, or its password, on the servers.
fn tells_servers(act: &DatabasesAct) -> bool {
    match act {
        DatabasesAct::Enter | DatabasesAct::Add | DatabasesAct::Bind | DatabasesAct::RotateSecret | DatabasesAct::Unbind { .. } => true,
        DatabasesAct::Sheet(_)
        | DatabasesAct::Back
        | DatabasesAct::Remove(_)
        | DatabasesAct::AuditResult(_)
        | DatabasesAct::AuditSince(_)
        | DatabasesAct::Kind(_)
        | DatabasesAct::Access(_)
        | DatabasesAct::PickHost(_)
        | DatabasesAct::Advanced(_)
        | DatabasesAct::Check { .. }
        | DatabasesAct::LoadStatements { .. }
        | DatabasesAct::ApproveStatement { .. }
        | DatabasesAct::DisableStatement { .. }
        | DatabasesAct::LoadAudit { .. }
        | DatabasesAct::VerifyAudit { .. }
        | DatabasesAct::ExportAudit { .. } => false,
    }
}

/// What the buttons of the databases do. `sheet` is the sheet of the databases that lies open, if one does.
pub(crate) fn update(st: &mut DatabasesUi, model: &mut Workspace, f: &Facts<'_>, sheet: Option<&DatabaseSheet>, msg: DatabasesAct) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    // one change at a time: a new password that is still going from page to page would bind a page again that was unbound meanwhile
    if f.running > st.asking && tells_servers(&msg) {
        return vec![Cmd::Notice(Some(Words::new("azworkspace-busy")))];
    }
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
                bind(st, model, f, id, &mut cmds);
            }
        }
        DatabasesAct::Unbind { id, host, alias } => {
            if let Err(words) = model.may_change_databases(&ctx(f)) {
                cmds.push(Cmd::Notice(Some(words)));
                return cmds;
            }
            cmds.push(Cmd::Notice(None));
            cmds.push(Cmd::Close);
            // the question lay open while the page was unbound already: there is nothing to tell the servers
            if model.database(&id).is_some_and(|db| db.bindings.iter().any(|bound| bound.host == host && bound.alias == alias)) {
                dispatch(f, "azworkspace-busy-databases", Call::Unbind { id, host, alias }, &mut cmds);
            }
        }
        DatabasesAct::AuditResult(result) => st.audit_result = result,
        DatabasesAct::AuditSince(since) => st.audit_since = since,
        DatabasesAct::Access(access) => st.access = AccessDraft::Chosen { host: st.host(), access },
        DatabasesAct::PickHost(host) => {
            st.drafts.bind_host = host;
            cmds.push(Cmd::Notice(None));
        }
        DatabasesAct::Advanced(shown) => st.advanced = shown,
        DatabasesAct::Kind(engine) => {
            // what a field of the other kind held is for that kind: the server and the password stay
            st.drafts.connection = Connection { server: std::mem::take(&mut st.drafts.connection.server), ..Connection::empty(engine) };
            if st.why_not(model, engine, None, &st.host()).is_some() {
                st.drafts.bind_host.clear();
            }
            cmds.push(Cmd::Notice(None));
        }
        DatabasesAct::RotateSecret => {
            if let Some(DatabaseSheet::RotateSecret { id }) = sheet {
                rotate_secret(st, model, f, id, &mut cmds);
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
            dispatch(f, "azworkspace-busy-databases", Call::AuditRead { host, limit: AUDIT_READ }, &mut cmds);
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
pub(crate) fn apply(st: &mut DatabasesUi, model: &mut Workspace, f: &Facts<'_>, answer: Answer) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    if let Some(heard) = answer.heard.clone() {
        st.asking = st.asking.saturating_sub(1);
        st.sites = match heard {
            Heard::Sites(sites) => Sites::Said(sites),
            Heard::Nobody(why) => Sites::NoAnswer(why),
        };
        return cmds;
    }
    if matches!(answer.what, What::AuditRead | What::AuditVerify) {
        // A look reads the log of one server and a check the logs of all: a good check is over with the next look, a broken log stays red
        // until a check finds it whole, also when a check gets no answer.
        if st.audit_verify.get(&answer.host).is_some_and(|verify| verify.ok) {
            st.audit_verify.remove(&answer.host);
        }
        if answer.result.is_err() {
            st.audit.remove(&answer.host);
        }
    }
    if let Some((id, plan)) = &answer.bound {
        match model.bind_site(&ctx(f), id, &plan.host, &plan.alias, plan.access) {
            Ok(_) => cmds.push(Cmd::Save),
            // it went out of the list while the servers were told: that is not "done"
            Err(_) => return vec![Cmd::Notice(Some(Words::new("azworkspace-databases-gone-meanwhile").arg("host", &answer.host)))],
        }
    }
    if let Some(id) = &answer.unbound {
        let alias = answer.alias.clone().unwrap_or_default();
        st.health.remove(&(answer.host.clone(), alias.clone()));
        // gone from the list meanwhile: that is what was asked for
        if model.unbind_site(&ctx(f), id, &answer.host, &alias).is_ok() {
            cmds.push(Cmd::Save);
        }
    }
    if let Some((id, name)) = &answer.named {
        match model.set_database_secret_name(&ctx(f), id, Some(name)) {
            Ok(_) => cmds.push(Cmd::Save),
            Err(_) => return vec![Cmd::Notice(Some(Words::new("azworkspace-databases-gone-meanwhile").arg("host", &answer.host)))],
        }
    }
    if let Err(words) = &answer.result {
        cmds.push(Cmd::Notice(Some(words.clone())));
        // one server may have taken it, although another did not: the list says how it is
        if matches!(answer.what, What::ApproveStatement | What::DisableStatement) {
            dispatch(f, "azworkspace-busy-databases", Call::Statements { host: answer.host }, &mut cmds);
        }
        return cmds;
    }
    match answer.what {
        // `heard` is what it brings
        What::Sites => {}
        What::Bind => {
            cmds.push(Cmd::Notice(Some(done_words(&answer, &BIND_TEXTS))));
        }
        What::Unbind => {
            let done = if answer.missed.is_empty() { Words::new("azworkspace-databases-done-unbind") } else { Words::new("azworkspace-databases-unbind-partial").arg("missed", answer.missed.join(", ")) };
            cmds.push(Cmd::Notice(Some(done.arg("host", &answer.host))));
        }
        What::SetSecret => {
            cmds.push(Cmd::Notice(Some(done_words(&answer, &SECRET_TEXTS))));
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
