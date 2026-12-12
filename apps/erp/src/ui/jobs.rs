//! The database's work, on an azul `Thread` (design section 4.2): opening it, the first-run set-up,
//! a sign-in (Argon2id takes about a second), a list of rows, the counts of the sidebar. The window
//! never waits for the database: a callback starts a job, the thread answers with a [`DbReply`],
//! and the window shows what it holds when it is built next.
//!
//! One job, one thread, one answer. The thread takes the database as a shared handle
//! (`Arc<dyn ErpDb>`; the database serialises its own writes) and the jobs do not share anything
//! else. A job's answer reaches [`on_reply`] on the window's thread, which is the only place the
//! reply changes the state ([`apply`]).
//!
//! The password of a sign-in travels in the job and nowhere else: the draft is wiped when the job
//! is started, the job drops it when it ends, and what the thread logs holds no password and no hash
//! (`auth.rs`).

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use azul::{
    callbacks::WriteBackCallbackType,
    prelude::*,
    task::{Thread, ThreadId, ThreadReceiveMsg, ThreadReceiver, ThreadSender, ThreadWriteBackMsg},
};
use azul_appkit::{
    args::LanguagePref,
    l10n::{self, t, t_args, Arg},
    ui::Kit,
};
use azul_crypto::rng::OsRng;
use azul_erp_core::{ErpDb, GenericRecord, ListQuery, LocalDb};

use super::{mint, with_erp_quiet, Erp};
use crate::{
    access::{wipe, Gate, Problem},
    asset_db::{self, AssetsRead},
    auth::{self, LoginInput, LoginProblem, Opened, Passwords, SetUpInput, SetUpProblem},
    views::{
        generic::{self, Source, PAGE_ROWS},
        ViewKind,
    },
};

/// What the table page the window shows holds of the database.
#[derive(Debug, Default)]
pub struct GenericPage {
    /// The page (a path) the status is about.
    pub page: String,
    pub status: ListStatus,
}

/// Where a list is.
#[derive(Debug, Default)]
pub enum ListStatus {
    /// Nothing was asked.
    #[default]
    Idle,
    /// The job is reading.
    Loading,
    /// The rows.
    Ready(Vec<GenericRecord>),
    /// The database said no: why.
    Failed(String),
}

/// What a thread is asked to do.
pub enum DbJob {
    Open { path: PathBuf },
    SetUp { input: SetUpInput, phone: bool },
    Login { input: LoginInput, phone: bool },
    List { page: String, source: Source, query: ListQuery },
    Counts { tables: Vec<String> },
    /// The first read of the asset records: the record files of an older AzERP are moved in, the
    /// sample is put in when asked for, the records are read (`epoch` says which start it is for).
    Assets { files: Vec<(String, Vec<u8>)>, sample: bool, epoch: u64 },
}

/// What the database is like once it is open.
pub struct Ready {
    pub db: Arc<dyn ErpDb>,
    pub needs_setup: bool,
    pub company: String,
    pub language: String,
}

/// What a thread answers.
pub enum DbReply {
    Opened(Result<Ready, String>),
    SetUp(Result<Opened, SetUpProblem>, Vec<String>),
    Login(Result<Opened, LoginProblem>, Vec<String>),
    List { page: String, rows: Result<Vec<GenericRecord>, String> },
    Counts(BTreeMap<String, usize>),
    Assets { epoch: u64, result: Result<AssetsRead, String> },
}

/// The answer in the box the engine hands to [`on_reply`]; taken out once.
struct Reply(Option<DbReply>);

/// What the thread is started with.
struct Init {
    job: Option<DbJob>,
    db: Option<Arc<dyn ErpDb>>,
    all: BTreeSet<String>,
    on_done: WriteBackCallbackType,
}

// ==== The thread ====

/// Where the database file of this device is.
#[must_use]
pub fn database_path() -> PathBuf {
    azul_erp_core::device_state_dir(crate::SPEC.name).join("erp.db")
}

/// The value of a setting, "" when there is none.
fn setting(db: &dyn ErpDb, key: &str) -> String {
    auth::setting(db, key).ok().flatten().unwrap_or_default()
}

/// Opens the database file of this device (its folder made first) and says what it holds.
fn open(path: &Path) -> Result<Ready, String> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    }
    let registry = crate::erp_data::registry()?;
    let local = LocalDb::open(path, registry).map_err(|e| e.to_string())?;
    let db: Arc<dyn ErpDb> = Arc::new(local);
    let needs_setup = auth::needs_setup(db.as_ref()).map_err(|e| e.to_string())?;
    Ok(Ready {
        company: setting(db.as_ref(), "company_name"),
        language: setting(db.as_ref(), "language"),
        db,
        needs_setup,
    })
}

/// Does the job and answers.
fn run(job: DbJob, db: Option<Arc<dyn ErpDb>>, all: &BTreeSet<String>) -> DbReply {
    let now = chrono::Utc::now().naive_utc();
    match job {
        DbJob::Open { path } => DbReply::Opened(open(&path)),
        DbJob::SetUp { input, phone } => {
            let mut log = Vec::new();
            let result = match (db, Passwords::for_device(phone)) {
                (Some(db), Ok(pw)) => auth::set_up(db.as_ref(), &input, &pw, all, &mut OsRng, now, &mut log),
                (_, other) => {
                    log.push(format!("AZERP_SETUP_FAILED no database or no cost: {}", other.err().unwrap_or_default()));
                    Err(SetUpProblem::Failed)
                }
            };
            DbReply::SetUp(result, log)
        }
        DbJob::Login { input, phone } => {
            let mut log = Vec::new();
            let result = match (db, Passwords::for_device(phone)) {
                (Some(db), Ok(pw)) => auth::login(db.as_ref(), &input, &pw, all, &mut OsRng, now, &mut log),
                (_, other) => {
                    log.push(format!("AZERP_LOGIN_FAILED no database or no cost: {}", other.err().unwrap_or_default()));
                    Err(LoginProblem::Failed)
                }
            };
            DbReply::Login(result, log)
        }
        DbJob::List { page, source, query } => {
            let rows = match db {
                Some(db) => generic::list(db.as_ref(), &source, &query).map_err(|e| e.to_string()),
                None => Err(t("azerp-db-closed")),
            };
            DbReply::List { page, rows }
        }
        DbJob::Counts { tables } => {
            let mut counts = BTreeMap::new();
            if let Some(db) = db {
                for table in tables {
                    if let Ok(n) = generic::count(db.as_ref(), &table) {
                        counts.insert(table, n);
                    }
                }
            }
            DbReply::Counts(counts)
        }
        DbJob::Assets { files, sample, epoch } => {
            let result = match db {
                Some(db) => asset_db::read_assets(db.as_ref(), &files, sample),
                None => Err(t("azerp-db-closed")),
            };
            DbReply::Assets { epoch, result }
        }
    }
}

/// The stack the database engine is run on: a debug build parses a long statement on more than the
/// 2 MiB a thread gets by default (a release build needs less than 1 MiB).
const ENGINE_STACK_BYTES: usize = 64 << 20;

/// Runs `f` on a thread with the engine's stack and waits for it; the reason when the thread could not
/// be made or `f` panicked.
///
/// # Errors
///
/// A sentence, without any value `f` held.
pub(crate) fn on_engine_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    let made = std::thread::Builder::new().name(String::from("azerp_db")).stack_size(ENGINE_STACK_BYTES).spawn(f);
    match made {
        Ok(handle) => handle.join().map_err(|_| String::from("the database job stopped unexpectedly")),
        Err(e) => Err(format!("the database thread could not be made: {}", e.kind())),
    }
}

/// Which answer a job is waited for with.
enum Shape {
    Open,
    SetUp,
    Login,
    List(String),
    Counts,
    Assets(u64),
}

impl Shape {
    fn of(job: &DbJob) -> Shape {
        match job {
            DbJob::Open { .. } => Shape::Open,
            DbJob::SetUp { .. } => Shape::SetUp,
            DbJob::Login { .. } => Shape::Login,
            DbJob::List { page, .. } => Shape::List(page.clone()),
            DbJob::Counts { .. } => Shape::Counts,
            DbJob::Assets { epoch, .. } => Shape::Assets(*epoch),
        }
    }

    /// The answer of a job that could not run: the same kind of answer, saying no.
    fn failed(self, why: String) -> DbReply {
        match self {
            Shape::Open => DbReply::Opened(Err(why)),
            Shape::SetUp => DbReply::SetUp(Err(SetUpProblem::Failed), vec![format!("AZERP_SETUP_FAILED {why}")]),
            Shape::Login => DbReply::Login(Err(LoginProblem::Failed), vec![format!("AZERP_LOGIN_FAILED {why}")]),
            Shape::List(page) => DbReply::List { page, rows: Err(why) },
            Shape::Counts => DbReply::Counts(BTreeMap::new()),
            Shape::Assets(epoch) => DbReply::Assets { epoch, result: Err(why) },
        }
    }
}

extern "C" fn db_thread(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some((job, db, all, on_done)) = init
        .downcast_mut::<Init>()
        .and_then(|mut i| Some((i.job.take()?, i.db.clone(), i.all.clone(), i.on_done)))
    else {
        return;
    };
    let shape = Shape::of(&job);
    let reply = on_engine_stack(move || run(job, db, &all)).unwrap_or_else(|why| shape.failed(why));
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(
        on_done,
        RefAny::new(Reply(Some(reply))),
    )));
}

/// Starts `job` on a thread; its answer reaches [`on_reply`] with the app.
pub fn spawn(info: &mut CallbackInfo, app: &RefAny, db: Option<Arc<dyn ErpDb>>, all: BTreeSet<String>, job: DbJob) {
    info.add_thread(
        ThreadId::unique(),
        Thread::create(
            RefAny::new(Init { job: Some(job), db, all, on_done: on_reply }),
            app.clone(),
            db_thread,
        ),
    );
}

// ==== What the window starts ====

/// Starts the opening of the database (the window is up).
pub fn start(s: &mut Erp, info: &mut CallbackInfo, app: &RefAny) {
    // a scene brings its own database: the file of the device stays shut
    if s.db.is_some() {
        return;
    }
    s.running += 1;
    spawn(info, app, None, BTreeSet::new(), DbJob::Open { path: database_path() });
}

/// "Try again" after the database could not be opened.
pub fn retry(s: &mut Erp, info: &mut CallbackInfo, app: &RefAny) {
    s.access.gate = Gate::Opening;
    start(s, info, app);
}

/// The set-up screen's button: the texts are checked at once; if they are fine the job runs and the
/// draft's passwords are wiped.
pub fn submit_setup(s: &mut Erp, info: &mut CallbackInfo, app: &RefAny) {
    if s.access.busy {
        return;
    }
    let mut log = Vec::new();
    if let Err(problem) = auth::check_setup(&s.access.setup, &mut log) {
        s.access.problem = Some(Problem::SetUp(problem));
        return;
    }
    for line in log {
        println!("{line}");
    }
    let mut input = s.access.setup.clone();
    if input.language.is_empty() {
        input.language = default_language().to_string();
    }
    s.access.wipe_drafts();
    s.access.problem = None;
    s.access.busy = true;
    s.running += 1;
    let all = s.state.catalog.all_permissions();
    spawn(info, app, s.db.clone(), all, DbJob::SetUp { input, phone: s.phone });
}

/// The login screen's button.
pub fn submit_login(s: &mut Erp, info: &mut CallbackInfo, app: &RefAny) {
    if s.access.busy {
        return;
    }
    let input = s.access.login.clone();
    wipe(&mut s.access.login.password);
    s.access.problem = None;
    s.access.busy = true;
    s.running += 1;
    let all = s.state.catalog.all_permissions();
    spawn(info, app, s.db.clone(), all, DbJob::Login { input, phone: s.phone });
}

/// The language the set-up offers first: German on a German system, English otherwise.
#[must_use]
pub fn default_language() -> &'static str {
    if l10n::locale().starts_with("de") {
        "de"
    } else {
        "en"
    }
}

/// The window says its words in the language of the company (`en`, `de`), unless the person chose a
/// language of their own in the settings (that choice wins).
pub fn follow_language(s: &Erp, info: &mut CallbackInfo, tag: &str) {
    let mut kit = s.kit.clone();
    let own = kit.downcast_ref::<Kit>().is_some_and(|k| k.language() != LanguagePref::System);
    if !own && matches!(tag, "en" | "de") {
        info.set_locale(tag);
    }
}

/// The tables the sidebar counts for the pages the signed-in user sees: none while nobody is signed in.
#[must_use]
pub fn count_tables(s: &Erp) -> Vec<String> {
    if s.access.session.is_none() {
        return Vec::new();
    }
    let state = &s.state;
    let mut tables = BTreeSet::new();
    for (_, pages) in state.catalog.visible_groups(&state.views, s.access.permissions()) {
        for at in pages {
            let view = state
                .catalog
                .pages
                .get(at)
                .and_then(|page| page.view.as_deref())
                .and_then(|id| state.views.view(id));
            if let Some(view) = view.filter(|v| v.kind == ViewKind::Table && v.kind_of_records().is_none()) {
                tables.extend(generic::table_of(&state.catalog, view));
            }
        }
    }
    tables.into_iter().collect()
}

/// After the sign-in: the counts of the sidebar are read.
fn after_sign_in(s: &mut Erp, info: &mut CallbackInfo, app: &RefAny) {
    s.generic = GenericPage::default();
    let tables = count_tables(s);
    if let (Some(db), false) = (s.db.clone(), tables.is_empty()) {
        s.running += 1;
        spawn(info, app, Some(db), BTreeSet::new(), DbJob::Counts { tables });
    }
}

/// The first read of the asset records, once the window is signed in, the database is open and the
/// record files are in: on its own thread, so that the window does not wait.
fn start_assets(s: &mut Erp, info: &mut CallbackInfo, app: &RefAny) {
    if let Some((db, job)) = assets_job(s) {
        spawn(info, app, Some(db), BTreeSet::new(), job);
    }
}

/// The first read, when it is due: the records are not in, no read is running, the database is open
/// and the record files are in. The read is marked as running.
fn assets_job(s: &mut Erp) -> Option<(Arc<dyn ErpDb>, DbJob)> {
    if s.state.loaded || s.assets_loading {
        return None;
    }
    let (db, files) = (s.db.clone()?, s.files.clone()?);
    s.assets_loading = true;
    s.running += 1;
    Some((db, DbJob::Assets { files, sample: s.sample, epoch: s.assets_epoch }))
}

/// Runs after every callback of the window: the table page the window shows asks for its rows when
/// it has none yet. (A page is shown by many callbacks - a row, a link, Back, a scene - and none
/// of them has to know about the database.)
pub fn after(s: &mut Erp, info: &mut CallbackInfo, app: &RefAny) {
    if s.access.gate != Gate::Open {
        return;
    }
    start_assets(s, info, app);
    let Some(view) = s.state.route().map(|r| r.view.clone()) else {
        return;
    };
    if view.kind != ViewKind::Table || view.kind_of_records().is_some() || s.state.form.is_some() {
        return;
    }
    if s.generic.page == s.state.page && !matches!(s.generic.status, ListStatus::Idle) {
        return;
    }
    let page = s.state.page.clone();
    let Some(source) = generic::source(&s.state.catalog, &view) else {
        s.generic = GenericPage { page, status: ListStatus::Failed(t("azerp-list-no-source")) };
        return;
    };
    let Some(db) = s.db.clone() else {
        s.generic = GenericPage { page, status: ListStatus::Failed(t("azerp-db-closed")) };
        return;
    };
    s.generic = GenericPage { page: page.clone(), status: ListStatus::Loading };
    s.running += 1;
    let query = ListQuery { filters: Vec::new(), sort: None, limit: PAGE_ROWS, offset: 0 };
    spawn(info, app, Some(db), BTreeSet::new(), DbJob::List { page, source, query });
}

// ==== What the window does with an answer ====

extern "C" fn on_reply(mut data: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(reply) = msg.downcast_mut::<Reply>().and_then(|mut r| r.0.take()) else {
        return Update::DoNothing;
    };
    let app = data.clone();
    with_erp_quiet(&mut data, &mut info, |s, info| apply(s, info, &app, reply))
}

/// The state after an answer.
pub fn apply(s: &mut Erp, info: &mut CallbackInfo, app: &RefAny, reply: DbReply) {
    s.running = s.running.saturating_sub(1);
    match reply {
        DbReply::Opened(Ok(_)) if s.db.is_some() => {
            // a scene brought its own database, its gate and its company, and the window was up before the scene came: the file of the
            // device does not replace them (it would also hold what an earlier run of the same device wrote)
            println!("AZERP_DB_OPEN scene");
        }
        DbReply::Opened(Ok(ready)) => {
            s.state.attach(Arc::clone(&ready.db), std::mem::take(&mut s.reset_pending));
            s.db = Some(ready.db);
            s.access.company = ready.company;
            s.access.language = ready.language;
            let needs_setup = ready.needs_setup;
            if s.access.gate == Gate::Open {
                // a scenario signed a fixture administrator in before the file was open: the counts
                after_sign_in(s, info, app);
            } else {
                s.access.gate = if needs_setup { Gate::SetUp } else { Gate::Login };
                if !needs_setup {
                    let language = s.access.language.clone();
                    follow_language(s, info, &language);
                }
            }
            println!("AZERP_DB_OPEN {}", if needs_setup { "setup" } else { "login" });
        }
        DbReply::Opened(Err(why)) => {
            println!("AZERP_DB_UNAVAILABLE {why}");
            if s.access.gate != Gate::Open {
                s.access.gate = Gate::Unavailable(why);
            }
        }
        DbReply::SetUp(result, log) => {
            log.iter().for_each(|line| println!("{line}"));
            match result {
                Ok(opened) => {
                    s.access.company = s.access.setup.company.clone();
                    s.access.language = if s.access.setup.language.is_empty() {
                        default_language().to_string()
                    } else {
                        s.access.setup.language.clone()
                    };
                    s.access.signed_in(opened);
                    after_sign_in(s, info, app);
                }
                Err(problem) => {
                    s.access.busy = false;
                    if problem == SetUpProblem::Done {
                        s.access.gate = Gate::Login;
                    }
                    s.access.problem = Some(Problem::SetUp(problem));
                }
            }
        }
        DbReply::Login(result, log) => {
            log.iter().for_each(|line| println!("{line}"));
            match result {
                Ok(opened) => {
                    s.access.signed_in(opened);
                    after_sign_in(s, info, app);
                }
                Err(problem) => {
                    s.access.busy = false;
                    s.access.problem = Some(Problem::Login(problem));
                }
            }
        }
        DbReply::List { page, rows } => {
            if s.generic.page != page {
                return;
            }
            s.generic.status = match rows {
                Ok(records) => {
                    if records.len() >= PAGE_ROWS {
                        let total = s.state.route().and_then(|r| generic::table_of(&s.state.catalog, r.view));
                        let total = total.and_then(|table| s.counts.get(&table).copied()).unwrap_or(PAGE_ROWS);
                        s.state.notice = t_args(
                            "azerp-list-capped",
                            &[("shown", Arg::from(records.len())), ("total", Arg::from(total))],
                        );
                    }
                    ListStatus::Ready(records)
                }
                Err(why) => ListStatus::Failed(why),
            };
        }
        DbReply::Counts(counts) => s.counts.extend(counts),
        DbReply::Assets { epoch, result } => assets_reply(s, epoch, result),
    }
}

/// The answer of the first read.
fn assets_reply(s: &mut Erp, epoch: u64, result: Result<AssetsRead, String>) {
    s.assets_loading = false;
    if epoch != s.assets_epoch {
        // a first start came while the records were read: the register is the empty one
        if std::mem::take(&mut s.reset_pending) {
            s.state.empty_database();
        }
        return;
    }
    let files = s.files.take().unwrap_or_default();
    match result {
        Ok(read) => assets_in(s, read),
        Err(why) => assets_from_files(s, &files, &why),
    }
    ready(s);
}

/// The records the database holds are the book; what the first read did is said.
fn assets_in(s: &mut Erp, read: AssetsRead) {
    let AssetsRead { book, skipped, migration, sampled } = read;
    for left in &skipped {
        eprintln!("[AzERP] {} left alone: {}", left.key, left.reason);
    }
    s.state.load_book(book, skipped);
    if let Some(report) = migration.filter(|r| r.ran && (r.migrated > 0 || !r.skipped.is_empty())) {
        println!("AZERP_MIGRATED {}", report.text());
        let args = [
            ("assets", Arg::from(report.counts.assets)),
            ("categories", Arg::from(report.counts.categories)),
            ("locations", Arg::from(report.counts.locations)),
            ("maintenance", Arg::from(report.counts.maintenance)),
            ("checkouts", Arg::from(report.counts.checkouts)),
            ("skipped", Arg::from(report.skipped.len())),
        ];
        s.state.notice = t_args(if report.skipped.is_empty() { "azerp-migrated" } else { "azerp-migrated-skipped" }, &args);
        let device = format!("dev-{}", mint());
        let (key, bytes) = azul_erp_sync::migrate::marker(&report, &device, &crate::model::format_date(s.state.today));
        s.state.queue.put(key, bytes);
    }
    if let Some(counts) = sampled {
        s.state.queue_all_files();
        s.state.notice = t_args("azerp-sample-in", &[("count", Arg::from(counts.assets))]);
        println!("AZERP_SAMPLE {}", counts.total());
    }
}

/// The database could not be read: the record files are the book for this run, and the window says so.
fn assets_from_files(s: &mut Erp, files: &[(String, Vec<u8>)], why: &str) {
    println!("AZERP_ASSETS_FROM_FILES {why}");
    s.state.load(files);
    s.state.on_database = false;
    for left in &s.state.skipped {
        eprintln!("[AzERP] {} left alone: {}", left.key, left.reason);
    }
    if s.sample {
        super::states::load_sample(s);
    }
    s.state.notice = t_args("azerp-assets-from-files", &[("why", Arg::from(why))]);
}

/// The records are in: a pending import opens, and scripts are told.
fn ready(s: &mut Erp) {
    if let Some((name, text)) = s.pending_import.take() {
        super::share::open_in(s, &name, text.as_bytes());
    }
    println!("AZERP_READY {}", s.state.book.assets.len());
}

#[cfg(test)]
#[path = "jobs_test.rs"]
mod jobs_test;
