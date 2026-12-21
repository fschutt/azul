//! The databases: connections to databases at a provider (Azlin hosts none) and the websites that use them through the SQL relay of
//! their servers.
//!
//! The form ([`DatabaseSheet::Add`], [`DatabaseSheet::Change`]) takes what a provider shows: an address or a whole URL, the database,
//! the user, the password and how the certificate is checked. "Save and test" puts the password on every server of the website, gives
//! the website the database, and signs in once from each server. The list changes when the servers answered, never before: a server
//! that missed the call is named on the row, and a database that no server took is not saved.
//!
//! The password is in the draft of the form and in the job, wiped with both, and never in the file of the workspace. The model is the
//! core crate's (`databases`), the seam [`DatabasesBackend`]; every call runs on a worker ([`Job`], [`run`], [`apply`]).

use std::{collections::BTreeMap, sync::Arc};

use azworkspace_core::{
    admin_model::Workspace,
    connect::Serve,
    databases::{form_of, read_ca, read_form, DbAccess, DbTls, DbTyped, Engine, SiteOn, CA_MAX, PASSWORD_SECRET},
    databases_backend::{AuditFormat, AuditSummary, AuditVerify, BindPlan, DatabasesBackend, DatabasesError, DbHealth, PerServer, StatementRow, DEFAULT_AUDIT_LIMIT},
    pages::PagesCtx,
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

use crate::screen::{self, Facts};

/// What lies over the Databases page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DatabaseSheet {
    /// The form of a new database.
    Add,
    /// The same form for one that is saved, and for the password of every website that uses it.
    Change { id: String },
    /// Another website for a database.
    Site { id: String },
    /// The question before a database leaves the list.
    Remove { id: String },
    /// The statements that visitors of a website may send.
    Statements { host: String },
    /// The log of each server of a website.
    Audit { host: String },
}

/// How the certificate of the database is checked, as the form shows it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum TlsPick {
    #[default]
    System,
    Ca,
    Plain,
}

/// What the buttons of the databases screen do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DatabasesAct {
    /// Opens a sheet with its form filled from the model.
    Sheet(DatabaseSheet),
    /// Closes the open sheet and wipes the password.
    Back,
    Engine(Engine),
    Tls(TlsPick),
    /// The website of the form; the one that is picked already is let go.
    Site(String),
    Access(DbAccess),
    /// The button of the form that is open: save, or save and test.
    Submit,
    /// Enter in a field of the open sheet.
    Enter,
    /// The website loses the database: on its servers first, then in the list.
    Disconnect { id: String, host: String },
    /// "Remove database" of the question: every website loses it first.
    Remove(String),
    /// Signs in to the database once from each server of the website.
    Check { host: String },
    LoadStatements { host: String },
    /// Switches a statement on or off.
    Statement { host: String, id: String, on: bool },
    LoadAudit { host: String },
    VerifyAudit { host: String },
    /// Copies the whole log of one server.
    ExportAudit { server: String, host: String, format: AuditFormat },
}

/// The text fields of the databases screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DatabaseField {
    Name,
    /// The host, or the whole URL of the provider.
    Address,
    Database,
    User,
    /// The password or the token: in memory until the servers have it.
    Password,
    /// The path of the file with the certificate of the authority.
    CaFile,
}

/// What the form holds. Never serialized.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DatabasesDrafts {
    pub(crate) name: String,
    pub(crate) address: String,
    pub(crate) database: String,
    pub(crate) user: String,
    pub(crate) password: Secret,
    pub(crate) ca_file: String,
}

impl Default for DatabasesDrafts {
    fn default() -> DatabasesDrafts {
        DatabasesDrafts { name: String::new(), address: String::new(), database: String::new(), user: String::new(), password: Secret::new(""), ca_file: String::new() }
    }
}

impl DatabasesDrafts {
    #[cfg(test)]
    pub(crate) fn get(&self, field: DatabaseField) -> &str {
        match field {
            DatabaseField::Name => &self.name,
            DatabaseField::Address => &self.address,
            DatabaseField::Database => &self.database,
            DatabaseField::User => &self.user,
            DatabaseField::Password => self.password.expose(),
            DatabaseField::CaFile => &self.ca_file,
        }
    }

    pub(crate) fn set(&mut self, field: DatabaseField, text: &str) {
        match field {
            DatabaseField::Name => self.name = text.to_string(),
            DatabaseField::Address => self.address = text.to_string(),
            DatabaseField::Database => self.database = text.to_string(),
            DatabaseField::User => self.user = text.to_string(),
            DatabaseField::Password => self.password = Secret::new(text),
            DatabaseField::CaFile => self.ca_file = text.to_string(),
        }
    }
}

/// What came of a check, by the server.
pub(crate) type Healths = Vec<(String, Result<DbHealth, Words>)>;

/// The log of each server.
pub(crate) type Logs = Vec<(String, Result<AuditSummary, Words>)>;

/// The databases screen in memory. Never written to the file of the workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DatabasesUi {
    pub(crate) drafts: DatabasesDrafts,
    pub(crate) engine: Engine,
    pub(crate) tls: TlsPick,
    pub(crate) site: Option<String>,
    pub(crate) access: DbAccess,
    /// A form is open: an answer that says what is wrong goes back into it.
    pub(crate) form: bool,
    /// The last check of each website.
    pub(crate) health: BTreeMap<String, Healths>,
    pub(crate) statements: BTreeMap<String, Vec<StatementRow>>,
    pub(crate) audit: BTreeMap<String, Logs>,
    /// The last whole check of each log. It goes when the log is read again: the newer reading counts.
    pub(crate) audit_verify: BTreeMap<String, Vec<(String, Result<AuditVerify, Words>)>>,
}

impl Default for DatabasesUi {
    fn default() -> DatabasesUi {
        DatabasesUi {
            drafts: DatabasesDrafts::default(),
            engine: Engine::MySql,
            tls: TlsPick::System,
            site: None,
            access: DbAccess::ReadOnly,
            form: false,
            health: BTreeMap::new(),
            statements: BTreeMap::new(),
            audit: BTreeMap::new(),
            audit_verify: BTreeMap::new(),
        }
    }
}

impl DatabasesUi {
    /// The sheet is closed, by whatever way: the password is wiped.
    pub(crate) fn closed(&mut self) {
        self.drafts.password = Secret::new("");
        self.form = false;
    }

    fn fresh_form(&mut self) {
        self.drafts = DatabasesDrafts::default();
        self.engine = Engine::MySql;
        self.tls = TlsPick::System;
        self.site = None;
        self.access = DbAccess::ReadOnly;
    }
}

// ---- the work of a job ----

/// A database as the servers take it and as it is saved when one of them did. No password is in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    /// The saved one it changes; none: a new one.
    id: Option<String>,
    name: String,
    engine: Engine,
    address: String,
    tls: DbTls,
    /// The name of the secret on the servers.
    secret: String,
}

/// A call to the servers.
#[derive(Clone)]
enum Call {
    /// Password, database and check for each website. `password`: none keeps the one the servers have. `ca_file`: read first.
    Give { entry: Entry, sites: Vec<(SiteOn, DbAccess)>, password: Option<Secret>, ca_file: Option<String> },
    /// The websites lose the database; with `remove` it leaves the list when every server forgot it.
    Take { id: String, sites: Vec<SiteOn>, remove: bool },
    Check { site: SiteOn },
    Statements { site: SiteOn },
    Statement { site: SiteOn, id: String, on: bool },
    Audit { site: SiteOn },
    Verify { site: SiteOn },
    Export { server: String, host: String, format: AuditFormat },
}

/// One job of the databases.
#[derive(Clone)]
pub(crate) struct Job {
    backend: Arc<dyn DatabasesBackend>,
    call: Call,
}

/// What became of one website: which servers have the database, which missed it, and what the check said.
#[derive(Clone, Debug)]
pub(crate) struct Given {
    site: SiteOn,
    access: DbAccess,
    took: Vec<String>,
    missed: Vec<(String, Words)>,
    health: Healths,
}

/// What a job answers. Never a password.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    /// The words: nothing was sent (a file that cannot be read, a server list that is not here).
    Gave(Result<(Entry, Vec<Given>), Words>),
    Took { id: String, remove: bool, sites: Vec<(String, Result<Vec<(String, Words)>, Words>)> },
    Checked { host: String, result: Result<Healths, Words> },
    Statements { host: String, result: Result<Vec<(String, Result<Vec<StatementRow>, Words>)>, Words> },
    Switched { site: SiteOn, on: bool, result: Result<Vec<(String, Words)>, Words> },
    Audit { host: String, result: Result<Logs, Words> },
    Verified { host: String, result: Result<Vec<(String, Result<AuditVerify, Words>)>, Words> },
    Exported { result: Result<String, Words> },
}

fn words_of<T>(result: Result<PerServer<T>, DatabasesError>) -> Result<Vec<(String, Result<T, Words>)>, Words> {
    result.map(|answers| answers.into_iter().map(|(server, one)| (server, one.map_err(|error| error.words()))).collect()).map_err(|error| error.words())
}

/// The servers that missed a call, with why.
fn missed_of<T>(answers: Vec<(String, Result<T, Words>)>) -> Vec<(String, Words)> {
    answers.into_iter().filter_map(|(server, one)| one.err().map(|words| (server, words))).collect()
}

/// The path of a typed file name: `~/` is the home folder.
fn expanded(path: &str) -> std::path::PathBuf {
    let path = path.trim();
    let home = || azul::file::FilePath::get_home_dir().into_option().map(|home| std::path::PathBuf::from(home.inner.as_str()));
    match path.strip_prefix("~/").and_then(|rest| home().map(|home| home.join(rest))) {
        Some(full) => full,
        None => std::path::PathBuf::from(path),
    }
}

fn read_ca_file(path: &str) -> Outcome<String> {
    use std::io::Read;
    let file = std::fs::File::open(expanded(path)).map_err(|error| Words::new("azworkspace-databases-ca-unread").arg("path", path).arg("why", error))?;
    let mut bytes = Vec::new();
    let most = u64::try_from(CA_MAX).unwrap_or(u64::MAX).saturating_add(1);
    file.take(most).read_to_end(&mut bytes).map_err(|error| Words::new("azworkspace-databases-ca-unread").arg("path", path).arg("why", error))?;
    read_ca(&bytes)
}

/// Gives one website the database: the password first, so that the relay never signs in with an old one, then the settings, then one
/// sign-in from each server.
fn give(backend: &dyn DatabasesBackend, entry: &Entry, site: SiteOn, access: DbAccess, password: Option<&Secret>) -> Result<Given, Words> {
    let mut missed: BTreeMap<String, Words> = BTreeMap::new();
    if let Some(password) = password {
        missed.extend(missed_of(words_of(backend.set_secret(&site, &entry.secret, password))?));
    }
    let plan = BindPlan { site: site.clone(), engine: entry.engine, address: entry.address.clone(), tls: entry.tls.clone(), access, secret_name: entry.secret.clone() };
    let bound = words_of(backend.bind(&plan))?;
    let servers: Vec<String> = bound.iter().map(|(server, _)| server.clone()).collect();
    for (server, words) in missed_of(bound) {
        missed.entry(server).or_insert(words);
    }
    let took: Vec<String> = servers.into_iter().filter(|server| !missed.contains_key(server)).collect();
    // no server has the settings, but one may have the password already: a new database leaves nothing behind
    if took.is_empty() && password.is_some() && entry.id.is_none() {
        let _ = backend.unbind(&site);
    }
    let health = if took.is_empty() { Vec::new() } else { words_of(backend.check(&site))? };
    Ok(Given { site, access, health: health.into_iter().filter(|(server, _)| took.contains(server)).collect(), took, missed: missed.into_iter().collect() })
}

/// Reads the certificate that the form names, and gives every website the database.
fn give_all(backend: &dyn DatabasesBackend, mut entry: Entry, sites: Vec<(SiteOn, DbAccess)>, password: Option<&Secret>, ca_file: Option<String>) -> Result<(Entry, Vec<Given>), Words> {
    if let Some(path) = ca_file {
        entry.tls = DbTls::Ca(read_ca_file(&path)?);
    }
    let given = sites.into_iter().map(|(site, access)| give(backend, &entry, site, access, password)).collect::<Result<Vec<Given>, Words>>()?;
    Ok((entry, given))
}

/// Runs a job on its worker.
pub(crate) fn run(job: Job) -> Answer {
    let backend = job.backend.as_ref();
    match job.call {
        Call::Give { entry, sites, password, ca_file } => Answer::Gave(give_all(backend, entry, sites, password.as_ref(), ca_file)),
        Call::Take { id, sites, remove } => {
            let sites = sites.into_iter().map(|site| (site.host.clone(), words_of(backend.unbind(&site)).map(missed_of))).collect();
            Answer::Took { id, remove, sites }
        }
        Call::Check { site } => Answer::Checked { result: words_of(backend.check(&site)), host: site.host },
        Call::Statements { site } => Answer::Statements { result: words_of(backend.statements(&site)), host: site.host },
        Call::Statement { site, id, on } => Answer::Switched { result: words_of(backend.set_statement(&site, &id, on)).map(missed_of), site, on },
        Call::Audit { site } => Answer::Audit { result: words_of(backend.audit_read(&site, DEFAULT_AUDIT_LIMIT)), host: site.host },
        Call::Verify { site } => Answer::Verified { result: words_of(backend.audit_verify(&site)), host: site.host },
        Call::Export { server, host, format } => Answer::Exported { result: backend.audit_export(&server, &host, format).map_err(|error| error.words()) },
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
        DatabaseSheet::Change { .. } => "database-change",
        DatabaseSheet::Site { .. } => "database-site",
        DatabaseSheet::Remove { .. } => "database-remove",
        DatabaseSheet::Statements { .. } => "database-statements",
        DatabaseSheet::Audit { .. } => "database-audit",
    }
}

fn ctx<'a>(f: &'a Facts<'_>) -> PagesCtx<'a> {
    PagesCtx { actor: f.actor, today: f.today, limits: f.limits }
}

fn say(cmds: &mut Vec<Cmd>, words: Words) {
    cmds.push(Cmd::Notice(Some(words)));
}

fn dispatch(f: &Facts<'_>, busy: &'static str, call: Call, cmds: &mut Vec<Cmd>) {
    cmds.push(Cmd::Out(Out::Job { busy, job: Job { backend: f.backends.databases.clone(), call } }));
}

/// The servers to ask about a website: the ones of its page, else the ones that got the database.
pub(crate) fn servers_of(model: &Workspace, host: &str) -> Option<SiteOn> {
    model.site_on(host).or_else(|| {
        let binding = model.databases.list.iter().flat_map(|d| &d.bindings).find(|b| b.host.eq_ignore_ascii_case(host) && !b.on.is_empty())?;
        Some(SiteOn { host: binding.host.clone(), to: binding.on.clone() })
    })
}

/// The servers that have to forget the database of a website: the ones that got it, and the ones of its page.
fn servers_with(model: &Workspace, host: &str) -> SiteOn {
    let mut to: Vec<Serve> = model.databases.list.iter().flat_map(|d| &d.bindings).filter(|b| b.host.eq_ignore_ascii_case(host)).flat_map(|b| b.on.clone()).collect();
    for serve in model.site_on(host).into_iter().flat_map(|site| site.to) {
        if !to.contains(&serve) {
            to.push(serve);
        }
    }
    SiteOn { host: host.to_ascii_lowercase(), to }
}

/// Runs `call` for the servers of `host`, or says that no page is there.
fn ask(model: &Workspace, f: &Facts<'_>, host: &str, call: impl FnOnce(SiteOn) -> Call, cmds: &mut Vec<Cmd>) {
    match servers_of(model, host) {
        Some(site) => dispatch(f, "azworkspace-busy-databases", call(site), cmds),
        None => say(cmds, Words::new("azworkspace-databases-no-servers").arg("host", host)),
    }
}

/// Opens a sheet with its form filled from the model. The ones that change something need the permission for servers.
fn open_sheet(st: &mut DatabasesUi, model: &Workspace, f: &Facts<'_>, sheet: DatabaseSheet, cmds: &mut Vec<Cmd>) {
    if !matches!(sheet, DatabaseSheet::Statements { .. } | DatabaseSheet::Audit { .. }) {
        if let Err(words) = model.may_change_databases(&ctx(f)) {
            return say(cmds, words);
        }
    }
    st.fresh_form();
    cmds.push(Cmd::Unfocus);
    cmds.push(Cmd::Notice(None));
    match &sheet {
        DatabaseSheet::Add => st.form = true,
        DatabaseSheet::Site { .. } => st.form = true,
        DatabaseSheet::Change { id } => {
            let Some(db) = model.database(id) else { return };
            (st.drafts.address, st.drafts.database, st.drafts.user) = form_of(&db.address);
            st.drafts.name.clone_from(&db.name);
            st.engine = if db.engine.served() { db.engine } else { Engine::MySql };
            st.tls = match db.tls {
                DbTls::System => TlsPick::System,
                DbTls::Ca(_) => TlsPick::Ca,
                DbTls::Plain => TlsPick::Plain,
            };
            st.form = true;
        }
        DatabaseSheet::Remove { .. } => {}
        DatabaseSheet::Statements { host } => ask(model, f, host, |site| Call::Statements { site }, cmds),
        DatabaseSheet::Audit { host } => ask(model, f, host, |site| Call::Audit { site }, cmds),
    }
    cmds.push(Cmd::Open(sheet));
}

/// The certificate check of the form, and the file to read for it when one is named.
fn tls_of(st: &DatabasesUi, saved: Option<&DbTls>) -> Outcome<(DbTls, Option<String>)> {
    let file = st.drafts.ca_file.trim();
    match (st.tls, saved) {
        (TlsPick::System, _) => Ok((DbTls::System, None)),
        (TlsPick::Plain, _) => Ok((DbTls::Plain, None)),
        (TlsPick::Ca, _) if !file.is_empty() => Ok((DbTls::System, Some(file.to_string()))),
        // the certificate that is saved stays
        (TlsPick::Ca, Some(DbTls::Ca(pem))) => Ok((DbTls::Ca(pem.clone()), None)),
        (TlsPick::Ca, _) => Err(Words::new("azworkspace-databases-ca-empty")),
    }
}

/// "Save" or "Save and test" of the form of a new or a saved database.
fn submit(st: &mut DatabasesUi, model: &mut Workspace, f: &Facts<'_>, id: Option<&str>) -> Outcome<Vec<Cmd>> {
    let mut cmds = Vec::new();
    let c = ctx(f);
    model.may_change_databases(&c)?;
    let typed = DbTyped { engine: st.engine, address: &st.drafts.address, database: &st.drafts.database, user: &st.drafts.user };
    let read = read_form(&typed, f.limits.database_address_chars)?;
    let (name, engine) = model.check_database(&c, id, &st.drafts.name, &read.address)?;
    let saved = id.and_then(|id| model.database(id));
    let (tls, ca_file) = tls_of(st, saved.map(|db| &db.tls))?;
    let secret = saved.map_or(PASSWORD_SECRET, |db| db.secret()).to_string();
    // the typed password wins over the one in the URL
    let password = if st.drafts.password.expose().is_empty() { read.password.map(|password| Secret::new(&password)) } else { Some(st.drafts.password.clone()) };
    let mut sites: Vec<(SiteOn, DbAccess)> = Vec::new();
    for binding in saved.map(|db| db.bindings.as_slice()).unwrap_or_default() {
        let site = servers_of(model, &binding.host).ok_or_else(|| Words::new("azworkspace-databases-no-servers").arg("host", &binding.host))?;
        sites.push((site, binding.access));
    }
    if let Some(host) = &st.site {
        model.check_binding(&c, id, host)?;
        let site = model.site_on(host).ok_or_else(|| Words::new("azworkspace-databases-no-servers").arg("host", host))?;
        sites.push((site, st.access));
    }
    if sites.is_empty() {
        if password.is_some() {
            // nowhere to put it: the servers of a website keep it
            return Err(Words::new("azworkspace-databases-password-needs-site"));
        }
        if ca_file.is_some() {
            return Err(Words::new("azworkspace-databases-ca-needs-site"));
        }
        model.put_database(&c, id, &name, &read.address, tls)?;
        cmds.extend([Cmd::Notice(None), Cmd::Save, Cmd::Close]);
        return Ok(cmds);
    }
    if password.is_none() && (st.site.is_some() || id.is_none()) {
        return Err(Words::new("azworkspace-databases-password-empty"));
    }
    let entry = Entry { id: id.map(str::to_string), name, engine, address: read.address, tls, secret };
    cmds.push(Cmd::Notice(None));
    dispatch(f, "azworkspace-busy-databases-give", Call::Give { entry, sites, password, ca_file }, &mut cmds);
    Ok(cmds)
}

/// "Connect" of the sheet with another website.
fn submit_site(st: &DatabasesUi, model: &Workspace, f: &Facts<'_>, id: &str) -> Outcome<Vec<Cmd>> {
    let mut cmds = Vec::new();
    let db = model.database(id).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", id))?;
    let host = st.site.as_deref().ok_or_else(|| Words::new("azworkspace-databases-site-empty"))?;
    model.check_binding(&ctx(f), Some(id), host)?;
    if st.drafts.password.expose().is_empty() {
        return Err(Words::new("azworkspace-databases-password-empty"));
    }
    let site = model.site_on(host).ok_or_else(|| Words::new("azworkspace-databases-no-servers").arg("host", host))?;
    let entry = Entry { id: Some(db.id.clone()), name: db.name.clone(), engine: db.engine, address: db.address.clone(), tls: db.tls.clone(), secret: db.secret().to_string() };
    cmds.push(Cmd::Notice(None));
    dispatch(f, "azworkspace-busy-databases-give", Call::Give { entry, sites: vec![(site, st.access)], password: Some(st.drafts.password.clone()), ca_file: None }, &mut cmds);
    Ok(cmds)
}

fn submit_sheet(st: &mut DatabasesUi, model: &mut Workspace, f: &Facts<'_>, sheet: Option<&DatabaseSheet>) -> Vec<Cmd> {
    let done = match sheet {
        Some(DatabaseSheet::Add) => submit(st, model, f, None),
        Some(DatabaseSheet::Change { id }) => submit(st, model, f, Some(id)),
        Some(DatabaseSheet::Site { id }) => submit_site(st, model, f, id),
        _ => Ok(Vec::new()),
    };
    done.unwrap_or_else(|words| vec![Cmd::Notice(Some(words))])
}

/// Asks the servers of `hosts` to forget the database `id`. A website whose servers are not known any more has nobody to ask.
fn take(model: &mut Workspace, f: &Facts<'_>, id: &str, hosts: Vec<String>, remove: bool, cmds: &mut Vec<Cmd>) {
    if let Err(words) = model.may_change_databases(&ctx(f)) {
        return say(cmds, words);
    }
    let sites: Vec<SiteOn> = hosts.iter().map(|host| servers_with(model, host)).collect();
    if sites.is_empty() {
        if screen::done(model.remove_database(&ctx(f), id), |_| Vec::new(), cmds) {
            cmds.push(Cmd::Close);
        }
        return;
    }
    dispatch(f, "azworkspace-busy-databases-take", Call::Take { id: id.to_string(), sites, remove }, cmds);
}

/// What the buttons of the databases do. `sheet` is the sheet of the databases that lies open, if one does.
pub(crate) fn update(st: &mut DatabasesUi, model: &mut Workspace, f: &Facts<'_>, sheet: Option<&DatabaseSheet>, msg: DatabasesAct) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    match msg {
        DatabasesAct::Sheet(sheet) => open_sheet(st, model, f, sheet, &mut cmds),
        DatabasesAct::Back => {
            st.closed();
            cmds.push(Cmd::Close);
        }
        DatabasesAct::Engine(engine) => st.engine = engine,
        DatabasesAct::Tls(tls) => st.tls = tls,
        DatabasesAct::Site(host) => {
            let picked = st.site.as_deref() != Some(host.as_str());
            // an app with a database writes to it
            let app = model.pages.list.iter().any(|page| page.address.eq_ignore_ascii_case(&host) && page.source.as_ref().is_some_and(|source| source.needs_database));
            st.access = if picked && app { DbAccess::ReadWrite } else { DbAccess::ReadOnly };
            st.site = picked.then_some(host);
        }
        DatabasesAct::Access(access) => st.access = access,
        DatabasesAct::Submit | DatabasesAct::Enter => return submit_sheet(st, model, f, sheet),
        DatabasesAct::Disconnect { id, host } => take(model, f, &id, vec![host], false, &mut cmds),
        DatabasesAct::Remove(id) => {
            let hosts = model.database(&id).map(|db| db.bindings.iter().map(|b| b.host.clone()).collect()).unwrap_or_default();
            take(model, f, &id, hosts, true, &mut cmds);
        }
        DatabasesAct::Check { host } => ask(model, f, &host, |site| Call::Check { site }, &mut cmds),
        DatabasesAct::LoadStatements { host } => ask(model, f, &host, |site| Call::Statements { site }, &mut cmds),
        DatabasesAct::Statement { host, id, on } => match model.may_change_databases(&ctx(f)) {
            Ok(()) => ask(model, f, &host, |site| Call::Statement { site, id, on }, &mut cmds),
            Err(words) => say(&mut cmds, words),
        },
        DatabasesAct::LoadAudit { host } => ask(model, f, &host, |site| Call::Audit { site }, &mut cmds),
        DatabasesAct::VerifyAudit { host } => ask(model, f, &host, |site| Call::Verify { site }, &mut cmds),
        DatabasesAct::ExportAudit { server, host, format } => dispatch(f, "azworkspace-busy-databases", Call::Export { server, host, format }, &mut cmds),
    }
    cmds
}

/// The names of the servers, for the words.
fn names(missed: &[(String, Words)]) -> String {
    missed.iter().map(|(server, _)| server.as_str()).collect::<Vec<_>>().join(", ")
}

/// The servers that missed a call and why the first one did.
fn missed_words(key: &str, missed: &[(String, Words)]) -> Option<Words> {
    let (_, why) = missed.first()?;
    Some(Words::new(key).arg("servers", names(missed)).arg("why", crate::ws_look::say(why)))
}

/// What is still wrong after the servers got a database: a server that missed it, else a sign-in that did not work.
fn trouble(given: &[Given]) -> Option<Words> {
    let missed: Vec<(String, Words)> = given.iter().flat_map(|one| one.missed.clone()).collect();
    missed_words("azworkspace-databases-missed", &missed).or_else(|| {
        given.iter().flat_map(|one| &one.health).find_map(|(server, health)| match health {
            Ok(health) if health.ok => None,
            Ok(health) => Some(Words::new("azworkspace-databases-sign-in-failed").arg("server", server).arg("why", health.message.as_deref().unwrap_or("?"))),
            Err(words) => Some(Words::new("azworkspace-databases-sign-in-failed").arg("server", server).arg("why", crate::ws_look::say(words))),
        })
    })
}

/// The servers answered to "Save and test": the database is saved when one of them took it, and the form stays open while something is
/// wrong.
fn gave(st: &mut DatabasesUi, model: &mut Workspace, f: &Facts<'_>, entry: Entry, given: Vec<Given>, cmds: &mut Vec<Cmd>) {
    let trouble = trouble(&given);
    if given.iter().all(|one| one.took.is_empty()) {
        return say(cmds, trouble.unwrap_or_else(|| Words::new("azworkspace-databases-backend-unreachable")));
    }
    let c = ctx(f);
    let id = match model.put_database(&c, entry.id.as_deref(), &entry.name, &entry.address, entry.tls) {
        Ok(id) => id,
        Err(words) => return say(cmds, words),
    };
    for one in given {
        st.health.insert(one.site.host.clone(), one.health);
        if one.took.is_empty() && !model.database(&id).is_some_and(|db| db.bindings.iter().any(|b| b.host == one.site.host)) {
            continue;
        }
        let missed = one.missed.into_iter().map(|(server, _)| server).collect();
        if let Err(words) = model.bind_site(&c, &id, &one.site, one.access, missed) {
            say(cmds, words);
        }
    }
    cmds.push(Cmd::Save);
    match trouble {
        Some(words) => {
            // the same form, now of the saved database: the next press corrects it
            if st.form {
                st.site = None;
                cmds.push(Cmd::Open(DatabaseSheet::Change { id }));
            }
            say(cmds, words);
        }
        None => {
            if st.form {
                cmds.push(Cmd::Close);
            }
            say(cmds, Words::new("azworkspace-databases-done").arg("name", entry.name));
        }
    }
}

fn took(st: &mut DatabasesUi, model: &mut Workspace, f: &Facts<'_>, id: &str, remove: bool, sites: Vec<(String, Result<Vec<(String, Words)>, Words>)>, cmds: &mut Vec<Cmd>) {
    let mut first: Option<Words> = None;
    for (host, result) in sites {
        let missed = match result {
            Ok(missed) => missed,
            Err(words) => {
                first.get_or_insert(words);
                continue;
            }
        };
        if first.is_none() {
            first = missed_words("azworkspace-databases-still-there", &missed);
        }
        if missed.is_empty() {
            st.health.remove(&host);
            st.statements.remove(&host);
        }
        if let Err(words) = model.unbind_site(&ctx(f), id, &host, missed.into_iter().map(|(server, _)| server).collect()) {
            first.get_or_insert(words);
        }
    }
    cmds.push(Cmd::Save);
    if first.is_none() && remove {
        if let Err(words) = model.remove_database(&ctx(f), id) {
            first = Some(words);
        }
    }
    if remove {
        cmds.push(Cmd::Close);
    }
    cmds.push(Cmd::Notice(first));
}

/// Puts the answer of a job into the screen and the model.
pub(crate) fn apply(st: &mut DatabasesUi, model: &mut Workspace, f: &Facts<'_>, answer: Answer) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    match answer {
        Answer::Gave(Ok((entry, given))) => gave(st, model, f, entry, given, &mut cmds),
        Answer::Took { id, remove, sites } => took(st, model, f, &id, remove, sites, &mut cmds),
        Answer::Checked { host, result: Ok(health) } => {
            st.health.insert(host, health);
            cmds.push(Cmd::Notice(None));
        }
        Answer::Statements { host, result: Ok(answers) } => {
            // every server has the same ones; a server that did not answer is named
            let mut rows = None;
            let mut missed = Vec::new();
            for (server, answer) in answers {
                match answer {
                    Ok(list) => rows = rows.or(Some(list)),
                    Err(words) => missed.push((server, words)),
                }
            }
            if let Some(words) = missed_words("azworkspace-databases-no-answer", &missed) {
                say(&mut cmds, words);
            }
            if let Some(rows) = rows {
                st.statements.insert(host, rows);
            }
        }
        Answer::Switched { site, on, result: Ok(missed) } => {
            let done = Words::new(if on { "azworkspace-databases-stmt-approved-done" } else { "azworkspace-databases-stmt-disabled-done" });
            let words = missed_words("azworkspace-databases-missed", &missed);
            let all = words.is_none();
            say(&mut cmds, words.unwrap_or(done));
            // the list is read again only when that does not hide which server missed it
            if all {
                dispatch(f, "azworkspace-busy-databases", Call::Statements { site }, &mut cmds);
            }
        }
        Answer::Audit { host, result } => {
            st.audit_verify.remove(&host);
            match result {
                Ok(logs) => {
                    st.audit.insert(host, logs);
                }
                Err(words) => {
                    st.audit.remove(&host);
                    say(&mut cmds, words);
                }
            }
        }
        Answer::Verified { host, result: Ok(verified) } => {
            st.audit_verify.insert(host, verified);
        }
        Answer::Exported { result: Ok(text) } => {
            cmds.push(Cmd::Copy(text));
            say(&mut cmds, Words::new("azworkspace-databases-audit-exported"));
        }
        Answer::Gave(Err(words))
        | Answer::Checked { result: Err(words), .. }
        | Answer::Statements { result: Err(words), .. }
        | Answer::Switched { result: Err(words), .. }
        | Answer::Verified { result: Err(words), .. }
        | Answer::Exported { result: Err(words) } => say(&mut cmds, words),
    }
    cmds
}

#[cfg(test)]
#[path = "ws_databases_test.rs"]
mod ws_databases_test;
