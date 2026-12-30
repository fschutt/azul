//! `azdrive backup`: a database or a command's output, sealed on this computer to a public key and
//! uploaded as it is made.
//!
//! * `backup db <engine>` starts the dump tool of the engine (see [`super::engines`]), and reads a
//!   SQLite file itself ([`super::sqlite`]).
//! * `backup command -- <command>` starts any command and takes its standard output.
//! * `backup list`, `backup prune`, `backup verify` look after the backups of a set.
//! * `backup run <job>` runs a saved job, which is what the scheduler entries do.
//!
//! A backup is the object `<folder>/<set>/<UTC time>.<kind>.azb`. A run
//!
//! 1. pings `/start` when a monitoring URL is set, and runs the `--pre` command,
//! 2. starts the dump tool and streams its output into the sealed upload,
//! 3. leaves a record beside the backup that says which server made it, and runs the `--post` command,
//! 4. applies the keep rules to this server's own backups in the set when there are any (see
//!    [`super::server`]), but only when everything before has worked ([`super::around`]),
//! 5. writes the status file and the Prometheus textfile, and pings the result.
//!
//! A dump tool that ends with an error, or prints nothing, leaves no object and ends with code 10. A status
//! file or a ping can fail and only says so. A `--post` that fails leaves the backup where it is, and the
//! run ends as a failed one.

use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

use azlin_drop::{stream::StreamMeta, DropPublic, Entropy};
use azul_storage::{
    verbs::{
        self,
        retention::{self, Check, KeepPolicy, Own, PruneReport, Whose},
        stream::{put_stream, StreamOptions, StreamPutReport},
        verify::{verify as verify_backup, Verified},
        Control, OpsError, OpsErrorKind,
    },
    Drive,
};
use serde_json::json;
use zeroize::Zeroizing;

use super::{
    args::{self, Parsed},
    around::{self, After, AllWorked, Around, Stored},
    backup_report::{self, Kind},
    config::{self, Settings},
    dir_backup, dir_restore,
    engines::{self, DbOptions, DumpPlan, How, Method},
    exit::{self, from_ops, Failure},
    files::LS_MAX,
    keys, only_root, perm,
    platform::Account,
    proc::{ChildReader, ExitInfo, ProcSpec},
    proof::{self, Judged},
    server::{self, Server},
    session, spec, sqlite,
    started::{self, StartsFor},
    status::{self, RunRecord},
    timefmt, Ctx,
};

/// The folder of all backups on the drive.
pub static FOLDER_DEFAULT: &str = "backups";
/// The largest number a keep rule takes.
pub const KEEP_MAX: u32 = 100_000;
/// The most bytes of a password file.
pub const PASSWORD_FILE_MAX: u64 = 4096;
/// The most bytes of a job file.
pub const JOB_FILE_MAX: u64 = 64 * 1024;
/// How new a backup is that says that a copy of this server is at work.
const COPY_SEEN_SECONDS: u64 = 2 * 86_400;
/// How many seconds of a name are looked at for a free one.
const SECONDS_TRIED: u32 = 60;
/// The most sets of one ending that a restore looks at.
const OTHER_SETS_MAX: usize = 50;
/// A folder of a crashed run is removed after this many seconds.
pub const STALE_WORK_SECONDS: u64 = 86_400;

pub(super) fn warn(cx: &mut Ctx<'_, '_>, text: &str) {
    let _ = writeln!(cx.io.stderr, "azdrive: warning: {text}");
}

fn usage_number(flag: &str) -> Failure {
    Failure::usage(format!("--{flag} takes a whole number from 1 to {KEEP_MAX}"))
}

/// The keep rules of the flags.
///
/// # Errors
///
/// A usage failure (64) for a rule that is not a number from 1 to [`KEEP_MAX`].
pub fn keep_policy(parsed: &Parsed) -> Result<KeepPolicy, Failure> {
    let get = |flag: &str| -> Result<u32, Failure> {
        match parsed.value(flag) {
            None => Ok(0),
            Some(text) => text
                .parse::<u32>()
                .ok()
                .filter(|n| (1..=KEEP_MAX).contains(n))
                .ok_or_else(|| usage_number(flag)),
        }
    };
    Ok(KeepPolicy {
        last: get("keep-last")?,
        daily: get("keep-daily")?,
        weekly: get("keep-weekly")?,
        monthly: get("keep-monthly")?,
        yearly: get("keep-yearly")?,
    })
}

/// What the commands that make a backup share.
pub(super) struct Common {
    pub(super) name: &'static str,
    pub(super) set: String,
    pub(super) folder: String,
    pub(super) keep: KeepPolicy,
    pub(super) around: Around,
    /// Whether nobody else can change the files that say where the backup of a job goes. A run asks first of all.
    pub(super) files: Result<(), Failure>,
    /// The database or the folder, in words; `None` for a command.
    pub(super) source: Option<String>,
    /// Where the set is: the login and the folder. Two sets of one name in two places are two sets.
    pub(super) place: String,
    /// The set got its name from the database: another database may get the same name.
    pub(super) set_is_default: bool,
}

pub(super) fn folder_of(settings: &Settings) -> Result<String, Failure> {
    let folder = settings.folder.as_deref().unwrap_or(FOLDER_DEFAULT).trim_matches('/').to_string();
    if folder.is_empty() {
        return Err(Failure::usage("--folder is not empty"));
    }
    Ok(folder)
}

pub(super) fn common(cx: &Ctx<'_, '_>, name: &'static str, set: String) -> Result<Common, Failure> {
    if !status::valid_set(&set) {
        return Err(Failure::usage(format!(
            "\"{set}\" is not a name for a set. Use letters, digits, . _ - (at most 64, no leading dot). Give --set NAME"
        )));
    }
    let folder = folder_of(cx.settings)?;
    let settings = cx.settings;
    let platform = &cx.parts.platform;
    let where_it_goes: Vec<PathBuf> =
        [&settings.config_file, &settings.link, &settings.recipient].into_iter().flatten().map(|file| platform.logical(file)).collect();
    let files = started::check_files(platform, cx.parts.starts_for, where_it_goes.iter().map(PathBuf::as_path)).map_err(Failure::from);
    let around = Around::judge(platform, cx.parts.starts_for, cx.parsed.value("pre"), cx.parsed.value("post"));
    Ok(Common {
        name,
        place: place_of(cx.settings, &folder, &set)?,
        set,
        folder,
        keep: keep_policy(cx.parsed)?,
        around,
        files,
        source: None,
        set_is_default: false,
    })
}

/// Where a set is, in words: the login and the folder.
fn place_of(settings: &Settings, folder: &str, set: &str) -> Result<String, Failure> {
    let link = settings.link.as_ref().map(|link| link.display().to_string());
    Ok(format!("{} {}", link.unwrap_or_default(), set_base(settings, folder, set)?))
}

/// `<prefix><folder>/<set>`: where the backups of a set are.
pub(super) fn set_base(settings: &Settings, folder: &str, set: &str) -> Result<String, Failure> {
    session::remote_key(settings, &format!("{folder}/{set}"))
}

pub(super) fn tool_missing(program: &str, error: &io::Error) -> Failure {
    if error.kind() == io::ErrorKind::NotFound {
        Failure::new(
            exit::REFUSED,
            "tool-missing",
            format!("{program} is not installed or not on PATH. Install the client package of the database, or set PATH"),
        )
    } else {
        Failure::io(program, error)
    }
}

fn tool_failed(program: &str, exit_info: &ExitInfo) -> Failure {
    Failure::new(
        exit::TOOL_FAILED,
        "tool-failed",
        format!("{}. Nothing was uploaded", ChildReader::failure_message(program, exit_info)),
    )
}

fn shell_spec(command: &str, env: &[(&str, &str)]) -> ProcSpec {
    let (program, flag) = if cfg!(windows) { ("cmd", "/C") } else { ("/bin/sh", "-c") };
    ProcSpec {
        program: program.to_string(),
        args: vec![flag.to_string(), command.to_string()],
        env: env.iter().map(|(n, v)| ((*n).to_string(), (*v).to_string())).collect(),
    }
}

/// Runs a hook through the shell. Its command is never printed, only that it failed.
pub(super) fn run_hook(cx: &mut Ctx<'_, '_>, which: &str, command: &str, env: &[(&str, &str)]) -> Result<(), Failure> {
    let captured = cx
        .parts
        .runner
        .work(&shell_spec(command, env))
        .map_err(|e| tool_missing("the shell", &e))?;
    if captured.exit.success() {
        return Ok(());
    }
    let tail = captured.exit.stderr_tail.trim();
    Err(Failure::new(
        exit::TOOL_FAILED,
        "hook-failed",
        format!(
            "the {which} hook {}{}",
            captured.exit.how(),
            if tail.is_empty() { String::new() } else { format!(": {tail}") }
        ),
    ))
}

pub(super) fn tool_version(cx: &Ctx<'_, '_>, probe: &ProcSpec) -> Result<String, Failure> {
    let captured = cx.parts.runner.capture(probe).map_err(|e| tool_missing(&probe.program, &e))?;
    let out = String::from_utf8_lossy(&captured.stdout).to_string();
    let first = out
        .lines()
        .chain(captured.exit.stderr_tail.lines())
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let cleaned: String = first.chars().filter(|c| !c.is_control()).take(100).collect();
    Ok(if cleaned.is_empty() { probe.program.clone() } else { cleaned })
}

/// A private folder for the files of one run: the password files of the tool and the file a tool
/// writes first (sqlite, redis). It is removed when the run ends, and one that a crash left is
/// removed by the next run after a day.
pub(super) struct WorkDir {
    pub(super) path: PathBuf,
    made: bool,
}

impl WorkDir {
    pub(super) fn new(state_dir: &Path, now: u64) -> WorkDir {
        WorkDir {
            path: state_dir.join("tmp").join(format!("run-{}-{now}", std::process::id())),
            made: false,
        }
    }

    pub(super) fn make(&mut self, now: u64) -> Result<(), Failure> {
        if self.made {
            return Ok(());
        }
        if let Some(parent) = self.path.parent() {
            sweep(parent, now);
        }
        perm::make_private_dir(&self.path)?;
        self.made = true;
        Ok(())
    }
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        if self.made {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn sweep(tmp: &Path, now: u64) {
    let Ok(entries) = fs::read_dir(tmp) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("run-") {
            continue;
        }
        let age = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| now.saturating_sub(d.as_secs()));
        if age.is_some_and(|seconds| seconds > STALE_WORK_SECONDS) && entry.path().is_dir() {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// SQLite did not read the database.
fn not_read(database: &Path, why: &sqlite::Problem) -> Failure {
    Failure::new(
        exit::TOOL_FAILED,
        "database-not-read",
        format!("{}: {why}. Nothing was stored, and no older backup was removed", database.display()),
    )
}

/// What azdrive knows about the database in a backup.
enum Finding {
    /// It is whole. A dump needs no check: the dump of a damaged database fails.
    Whole,
    /// SQLite could not say. The database can be healthy (a collation of its own program, a newer SQLite) or damaged.
    NoAnswer,
    /// What is wrong with it.
    Damaged(String),
}

/// What the status of a run says when the check of the copy had no answer. A ping carries it to another
/// server, so the words of SQLite, with names out of the database, are left out.
static NOT_CHECKED: &str = "azdrive could not check its copy of the database, so the last backup that it could check is kept as well";

/// Looks at the copy of a database.
fn check_copy(cx: &mut Ctx<'_, '_>, copy: &Path) -> Finding {
    let short = |text: &str| super::plain(text.trim()).chars().take(200).collect::<String>();
    let checked = sqlite::check(copy, sqlite::Depth::Quick, &mut sqlite::Allowance::without_end());
    match checked.unwrap_or_else(|why| sqlite::Health::CannotTell(why.to_string())) {
        sqlite::Health::Whole => Finding::Whole,
        sqlite::Health::RowsBreakRules(rows) => {
            warn(cx, &format!("some rows break a rule of their table, and the database is whole: {}", short(&rows)));
            Finding::Whole
        }
        sqlite::Health::CannotTell(why) => {
            warn(cx, &format!("azdrive could not check the copy it made: {}", short(&why)));
            Finding::NoAnswer
        }
        sqlite::Health::Damaged(why) => Finding::Damaged(short(&why)),
    }
}

/// What a run learned, for the status file when it fails half way.
#[derive(Default)]
pub(super) struct Track {
    engine: String,
    kind: String,
    tool: String,
    /// What the user should change, although the backup is good.
    pub(super) warning: Option<String>,
}

impl Track {
    fn also_warns(&mut self, text: &str) {
        self.warning = Some(match self.warning.take() {
            Some(before) => format!("{before}. {text}"),
            None => text.to_string(),
        });
    }
}

struct Outcome {
    report: StreamPutReport,
    key: String,
    prune: Option<PruneReport>,
    prune_error: Option<String>,
    /// What SQLite says is wrong in the database it copied: the copy is stored, and no older backup
    /// is removed for it.
    damaged: Option<String>,
    after: After,
}

fn status_file(cx: &Ctx<'_, '_>, common: &Common) -> PathBuf {
    cx.settings.state_dir.join("status").join(format!("{}.json", common.set))
}

/// Leaves the record beside the backup at `key` that says which server made it, or that none can tell
/// ([`retention::NOBODY`]), and keeps the name of the backup on this computer. It comes after the backup,
/// so that no record speaks of a backup that another server makes. A backup without it is left alone by
/// the keep rules. A copy of a damaged database is none that a rule may count: it would remove a good one
/// for it, one day after the database is well again ([`retention::DAMAGED`]). The same holds for a backup that
/// was made without its `--pre` and `--post`. The record of a backup whose check had no answer says so: the
/// rules count it, and keep the last one that has an answer beside it ([`retention::plan_prune`]).
fn leave_record(cx: &mut Ctx<'_, '_>, drive: &dyn azul_storage::Drive, set: &str, key: &str, server: Option<&Server>, counts: Counts) {
    let (mark, check) = match (counts, server) {
        (Counts::No, _) => (retention::DAMAGED.to_string(), Check::Answered),
        (Counts::Yes(check), Some(server)) => (server.mark(), check),
        (Counts::Yes(check), None) => (retention::NOBODY.to_string(), check),
    };
    let Some(record) = retention::record_key_of(key, &mark, check) else {
        return;
    };
    let name = key.rsplit('/').next().unwrap_or(key);
    let body = json!({ "v": 1, "backup": name, "server": mark }).to_string();
    if let Err(error) = drive.put(&record, body.as_bytes()) {
        warn(cx, &format!("the backup is stored and its record is not ({error}), so the keep rules never remove it"));
        return;
    }
    match counts {
        Counts::Yes(_) => remember(cx, set, key, server),
        Counts::No => {}
    }
}

/// Whether a backup may take the place of an older one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Counts {
    Yes(Check),
    No,
}

/// Keeps the name of a backup this server made: the keep rules of a run look at no other.
pub(super) fn remember(cx: &mut Ctx<'_, '_>, set: &str, key: &str, server: Option<&Server>) {
    if !server.is_some_and(Server::keeps_names) {
        return;
    }
    if let Err(failure) = server::remember(cx.settings, set, key) {
        warn(cx, &format!("the backup is stored and its name was not kept here ({}), so the keep rules never remove it", failure.message));
    }
}

/// The keep rules after a run in which all has worked: what they removed, and what went wrong.
pub(super) fn keep_rules(
    cx: &Ctx<'_, '_>,
    common: &Common,
    drive: &dyn azul_storage::Drive,
    server: &Server,
    kind: &str,
    made: &str,
    _all: &AllWorked,
) -> (Option<PruneReport>, Option<String>) {
    let done = set_base(cx.settings, &common.folder, &common.set).and_then(|base| {
        let own = Own {
            new: Some(made.to_string()),
            ..server::own(cx, server, &common.set)
        };
        retention::prune(drive, &base, &common.keep, Whose::Run { own: &own, kind }, false, &Control::none())
            .map_err(|e| from_ops(&e, common.name))
    });
    match done {
        Ok(done) if done.failed.is_empty() => (Some(done), None),
        Ok(done) => {
            let text = format!("{} old backup(s) could not be removed", done.failed.len());
            (Some(done), Some(text))
        }
        Err(failure) => (None, Some(failure.message)),
    }
}

/// The second in the name of a backup. Two servers may share a set, and with one schedule they start in
/// the same second: then one of them would be refused after its whole dump, every night. So a server that
/// sees another one in the set draws a second of the minute that begins now, each time anew, and so does
/// one that cannot be told apart (copies of a container that start together). A second that is taken is
/// passed over.
///
/// Backups of these days with the mark of this server that were not made from its state folder are of a
/// copy of it. Nothing else shows that there is one, so it is said.
pub(super) fn free_second(
    cx: &mut Ctx<'_, '_>,
    drive: &dyn azul_storage::Drive,
    base: &str,
    set: &str,
    started: u64,
    kind: &str,
    server: Option<&Server>,
) -> u64 {
    let (mut others, mut copy) = (server.is_none(), false);
    if let Some(server) = server {
        let own = server::own(cx, server, set);
        // A credential that may not list sees nobody.
        for backup in retention::list_backups(drive, base).unwrap_or_default() {
            let by = backup.by.as_deref().filter(|by| *by != retention::DAMAGED);
            if own.holds(&backup) || (by.is_none() && !backup.disputed) {
                continue;
            }
            others = true;
            copy |= by == Some(own.mark.as_str()) && backup.created.saturating_add(COPY_SEEN_SECONDS) > started;
        }
    }
    if copy {
        let text = format!(
            "{set} has new backups with the id of this server that were not made from {}: a copy of this server is at work, or this folder was put back from an older state. The keep rules leave them alone",
            cx.settings.state_dir.display()
        );
        warn(cx, &text);
    }
    let mut drawn = [0u8; 1];
    let mut second = started;
    if others && cx.parts.entropy.fill(&mut drawn).is_ok() {
        second += u64::from(drawn[0]) % 60;
    }
    for _ in 0..SECONDS_TRIED {
        // A credential that may not look finds nothing taken: then the upload itself refuses.
        if drive.head(&retention::object_key(base, second, kind)).is_err() {
            break;
        }
        second += 1;
    }
    second
}

/// Seals what `source` gives and uploads it under a new name, then asks the drive how big the object
/// is. A credential that may only write is refused that question, and the upload counts without it.
pub(super) fn put_sealed(
    drive: &dyn Drive,
    source: &mut dyn Read,
    key: &str,
    public: &DropPublic,
    meta: StreamMeta,
    entropy: &mut dyn Entropy,
) -> Result<StreamPutReport, OpsError> {
    let mut options = StreamOptions::new(meta);
    options.create_only = true;
    options.check_size = false;
    let report = put_stream(drive, source, key, Some(public), &options, entropy, &Control::none())?;
    match drive.head(key).map_err(OpsError::from) {
        Ok(info) if info.size == report.stored => Ok(report),
        Ok(info) => Err(OpsError::new(
            OpsErrorKind::Integrity,
            format!("\"{key}\" is {} bytes on the drive and {} bytes were sent", info.size, report.stored),
        )),
        Err(e) if e.kind == OpsErrorKind::Denied => Ok(report),
        Err(e) => Err(e),
    }
}

fn pipeline(
    cx: &mut Ctx<'_, '_>,
    common: &Common,
    server: Option<&Server>,
    started: u64,
    track: &mut Track,
    build: impl FnOnce(&mut Ctx<'_, '_>, &Path) -> Result<DumpPlan, Failure>,
) -> Result<Outcome, Failure> {
    common.files.clone()?;
    around::before(cx, common)?;
    let (_, public) = keys::recipient(cx.settings)?;
    let session = session::open(cx.settings, cx.parts)?;
    let mut work = WorkDir::new(&cx.settings.state_dir, started);
    let plan = build(cx, &work.path)?;
    track.engine.clone_from(&plan.engine);
    track.kind.clone_from(&plan.kind);
    let program = match &plan.how {
        How::Program(spec) => spec.program.clone(),
        How::SqliteText { .. } | How::SqliteCopy { .. } => sqlite::name(),
    };
    track.tool = match &plan.probe {
        Some(probe) => tool_version(cx, probe)?,
        None => program.clone(),
    };
    if !plan.secret_files.is_empty() || plan.output_file.is_some() || matches!(plan.how, How::SqliteCopy { .. }) {
        work.make(started)?;
    }
    for file in &plan.secret_files {
        perm::write_file(&file.path, &file.bytes, 0o600, true)?;
    }
    let base = set_base(cx.settings, &common.folder, &common.set)?;
    let created = free_second(cx, session.handle.drive(), &base, &common.set, started, &plan.kind, server);
    let key = retention::object_key(&base, created, &plan.kind);
    let meta = StreamMeta::new(&common.set, created, &plan.engine, &plan.kind, &track.tool, &cx.parts.host);
    let mut finding = Finding::Whole;
    let put = |source: &mut dyn Read, entropy: &mut dyn Entropy| put_sealed(session.handle.drive(), source, &key, &public, meta.clone(), entropy);
    let written = |file: &Path| fs::File::open(file).map_err(|e| Failure::io(&file.display().to_string(), &e));
    let result = match &plan.how {
        How::Program(spec) => match &plan.output_file {
            Some(out) => {
                let captured = cx.parts.runner.work(spec).map_err(|e| tool_missing(&program, &e))?;
                if !captured.exit.success() {
                    return Err(tool_failed(&program, &captured.exit));
                }
                put(&mut written(out)?, &mut *cx.parts.entropy)
            }
            None => {
                let child = cx.parts.runner.start(spec).map_err(|e| tool_missing(&program, &e))?;
                let mut source = ChildReader::new(&program, child);
                let result = put(&mut source, &mut *cx.parts.entropy);
                if let Some(exit_info) = source.failure() {
                    return Err(tool_failed(&program, exit_info));
                }
                result
            }
        },
        How::SqliteText { database } => {
            sqlite::dump(database, |text| put(text, &mut *cx.parts.entropy)).map_err(|why| not_read(database, &why))?
        }
        How::SqliteCopy { database, copy } => {
            sqlite::copy(database, copy).map_err(|why| not_read(database, &why))?;
            finding = check_copy(cx, copy);
            put(&mut written(copy)?, &mut *cx.parts.entropy)
        }
    };
    let report = result.map_err(|e| from_ops(&e, common.name))?;
    if report.bytes == 0 {
        let _ = session.handle.drive().delete(&key);
        return Err(Failure::new(
            exit::TOOL_FAILED,
            "empty-dump",
            format!("{program} ended well and printed nothing. A backup of nothing is not kept"),
        ));
    }
    let counts = match (&finding, &common.around) {
        (Finding::Whole, Around::NoneGiven | Around::Allowed { .. }) => Counts::Yes(Check::Answered),
        (Finding::NoAnswer, Around::NoneGiven | Around::Allowed { .. }) => Counts::Yes(Check::NoAnswer),
        (Finding::Damaged(_), _) | (Finding::Whole | Finding::NoAnswer, Around::Refused(_)) => Counts::No,
    };
    leave_record(cx, session.handle.drive(), &common.set, &key, server, counts);
    let (stored, damaged) = match finding {
        Finding::Whole => (Stored::Whole, None),
        Finding::NoAnswer => {
            track.also_warns(NOT_CHECKED);
            (Stored::Whole, None)
        }
        Finding::Damaged(why) => (Stored::NotWhole, Some(why)),
    };
    let after = around::after(cx, common, stored, &key);
    let (prune, prune_error) = match (server, &after) {
        (Some(server), After::Worked(all)) if !common.keep.is_empty() => keep_rules(cx, common, session.handle.drive(), server, &plan.kind, &key, all),
        _ => (None, None),
    };
    Ok(Outcome {
        report,
        key,
        prune,
        prune_error,
        damaged,
        after,
    })
}

fn record_of(common: &Common, track: &Track, started: u64, finished: u64, result: &Result<Outcome, Failure>) -> RunRecord {
    let mut record = RunRecord {
        set: common.set.clone(),
        engine: track.engine.clone(),
        kind: track.kind.clone(),
        tool: track.tool.clone(),
        warning: track.warning.clone(),
        started,
        finished,
        ..RunRecord::default()
    };
    match result {
        Ok(outcome) => {
            let fault = outcome.after.fault();
            record.ok = outcome.prune_error.is_none() && outcome.damaged.is_none() && fault.is_none();
            record.key = Some(outcome.key.clone());
            record.bytes = outcome.report.bytes;
            record.stored = outcome.report.stored;
            record.sha256 = Some(outcome.report.sha256.clone());
            record.key_id = outcome.report.key_id.clone();
            record.pruned = outcome.prune.as_ref().map_or(0, |p| p.pruned.len() as u64);
            record.kept = outcome.prune.as_ref().map_or(0, |p| p.kept.len() as u64);
            if let Some((code, text)) = fault {
                record.code = Some(code.to_string());
                record.error = Some(text);
            }
            if let Some(text) = &outcome.prune_error {
                record.code = Some("retention-failed".to_string());
                record.error = Some(text.clone());
            }
            if let Some(text) = &outcome.damaged {
                record.code = Some("database-damaged".to_string());
                record.error = Some(text.clone());
            }
        }
        Err(failure) => {
            record.code = Some(failure.code.clone());
            record.error = Some(failure.message.clone());
        }
    }
    record
}

fn ping_base(cx: &mut Ctx<'_, '_>) -> Option<String> {
    let url = cx.settings.ping_url.clone()?;
    if backup_report::valid_url(&url) {
        Some(url)
    } else {
        warn(cx, "AZDRIVE_PING_URL is not an https URL, so nothing is pinged");
        None
    }
}

/// Pings the start of a run. The URL for the end of it.
pub(super) fn start_ping(cx: &mut Ctx<'_, '_>) -> Option<String> {
    let base = ping_base(cx);
    send_ping(cx, base.as_deref(), Kind::Start, "");
    base
}

fn send_ping(cx: &mut Ctx<'_, '_>, base: Option<&str>, kind: Kind, body: &str) {
    let Some(base) = base else {
        return;
    };
    let url = backup_report::url_for(base, kind);
    if let Err(message) = cx.parts.pinger.ping(&url, body) {
        let clean = backup_report::without(&message, base);
        warn(cx, &format!("the ping did not go through: {clean}"));
    }
}

pub(super) fn finish(cx: &mut Ctx<'_, '_>, record: &RunRecord, base: Option<&str>) {
    let status_dir = cx.settings.state_dir.join("status");
    let last = match status::write_status(&status_dir, record) {
        Ok(last) => last,
        Err(failure) => {
            warn(cx, &format!("the status file was not written: {}", failure.message));
            None
        }
    };
    if let Some(dir) = cx.settings.prom_dir.clone() {
        if let Err(failure) = status::write_prometheus(&dir, record, last) {
            warn(cx, &format!("the Prometheus file was not written: {}", failure.message));
        }
    }
    if record.ok {
        send_ping(cx, base, Kind::Success, record.warning.as_deref().unwrap_or(""));
    } else {
        let body = format!("{}: {}", record.set, record.code.as_deref().unwrap_or("failed"));
        send_ping(cx, base, Kind::Fail, &body);
    }
}

/// The end of a run that stored nothing: `--post` runs all the same, since it starts again what `--pre` has stopped.
pub(super) fn after_nothing(cx: &mut Ctx<'_, '_>, common: &Common) {
    // such a run starts no program at all
    if common.files.is_err() {
        return;
    }
    // drop: the run has failed already, and a failure of the command was said
    drop(around::after(cx, common, Stored::NotWhole, ""));
}

/// The config file that a job with these arguments reads. Arguments that are no backup have none: such a job ends before it reads one.
fn config_of_job(cx: &Ctx<'_, '_>, words_of_job: &[String]) -> Option<PathBuf> {
    let command = spec::find(&format!("backup {}", words_of_job.get(1)?))?;
    // the error is told by the run of the job, which reads the same arguments
    let parsed = args::parse(command, words_of_job.get(2..)?).ok()?;
    config::file_of(&parsed, &cx.settings.vars)
}

/// A job of the system whose file, or whose config file, somebody else can change is not read, so its set is not known. `azdrive hook status` shows the
/// refusal beside the job, and the monitoring gets it too.
fn job_refused(cx: &mut Ctx<'_, '_>, job: &str, why: String) -> Failure {
    let failure = Failure::new(exit::DENIED, "not-roots", why);
    let now = cx.parts.clock.now();
    let record = RunRecord {
        set: job.to_string(),
        engine: "job".to_string(),
        kind: "job".to_string(),
        tool: format!("azdrive {}", env!("CARGO_PKG_VERSION")),
        started: now,
        finished: now,
        code: Some(failure.code.clone()),
        error: Some(failure.message.clone()),
        ..RunRecord::default()
    };
    if let Err(not_written) = status::write_refusal(&cx.settings.state_dir.join("status"), &record) {
        warn(cx, &format!("the status file was not written: {}", not_written.message));
    }
    let base = ping_base(cx);
    send_ping(cx, base.as_deref(), Kind::Fail, &format!("{job}: not-roots"));
    failure
}

/// This server. One that cannot keep an id makes its backup all the same and removes none, and every run
/// says so with what to add: a backup that stops is worse than one that grows.
pub(super) fn known_server(cx: &mut Ctx<'_, '_>, common: &Common, track: &mut Track) -> Option<Server> {
    let why = match server::this(cx) {
        Ok(Some(server)) => return Some(server),
        // A set of its own name and no keep rules: nothing is missing.
        Ok(None) if !common.set_is_default && common.keep.is_empty() => return None,
        Ok(None) => format!("{} is gone before the next run", cx.settings.state_dir.display()),
        Err(failure) => failure.message,
    };
    let set = if common.set_is_default { format!("--set {} and ", common.set) } else { String::new() };
    let id = server::new_id(&mut *cx.parts.entropy).unwrap_or_else(|_| "ID".to_string());
    let text = format!("old backups are not removed: {why}. Add {set}{}={id}", server::VARIABLE);
    warn(cx, &text);
    track.warning = Some(text);
    None
}

fn run_backup(
    cx: &mut Ctx<'_, '_>,
    common: &Common,
    engine: &str,
    build: impl FnOnce(&mut Ctx<'_, '_>, &Path) -> Result<DumpPlan, Failure>,
) -> Result<(), Failure> {
    server::given_id(cx.settings)?;
    let started = cx.parts.clock.now();
    let base = start_ping(cx);
    let mut track = Track {
        engine: engine.to_string(),
        ..Track::default()
    };
    refuse_other_source(cx, common, base.as_deref())?;
    let server = known_server(cx, common, &mut track);
    let result = pipeline(cx, common, server.as_ref(), started, &mut track, build);
    let finished = cx.parts.clock.now();
    let mut record = record_of(common, &track, started, finished, &result);
    record.source.clone_from(&common.source);
    record.place = Some(common.place.clone());
    if result.is_err() {
        after_nothing(cx, common);
    }
    finish(cx, &record, base.as_deref());
    let outcome = result?;
    report_done(cx, common, &record, &outcome)
}

/// `, left 3 alone (1.2 GiB)` for the backups the rules did not look at.
fn left_text(report: &PruneReport) -> String {
    match report.left_alone.len() {
        0 => String::new(),
        n => format!(", left {n} alone ({})", timefmt::size(report.left_bytes)),
    }
}

fn report_done(cx: &mut Ctx<'_, '_>, common: &Common, record: &RunRecord, outcome: &Outcome) -> Result<(), Failure> {
    let report = &outcome.report;
    if cx.settings.json {
        cx.print_json(&json!({
            "ok": record.ok,
            "command": common.name,
            "engine": record.engine,
            "set": common.set,
            "kind": record.kind,
            "tool": record.tool,
            "key": outcome.key,
            "bytes": report.bytes,
            "stored": report.stored,
            "sha256": report.sha256,
            "key_id": report.key_id,
            "started": record.started,
            "finished": record.finished,
            "pruned": outcome.prune.as_ref().map(|p| p.pruned.iter().map(|d| d.key.clone()).collect::<Vec<_>>()),
            "kept": outcome.prune.as_ref().map(|p| p.kept.len()),
            "retention_error": outcome.prune_error,
            "command_error": outcome.after.fault().map(|(_, text)| text),
            "damaged": outcome.damaged,
            "warning": record.warning,
        }))?;
    } else {
        let id = report.key_id.as_deref().unwrap_or("");
        cx.note(&format!(
            "{} {}: {}  {} read, {} stored, sealed to key {}, {}",
            common.name,
            common.set,
            session::shown(cx.settings, &outcome.key),
            timefmt::size(report.bytes),
            timefmt::size(report.stored),
            id.get(..8).unwrap_or(id),
            timefmt::duration(record.finished.saturating_sub(record.started) as f64),
        ));
        if let Some(prune) = &outcome.prune {
            cx.note(&format!("retention: kept {}, removed {}{}", prune.kept.len(), prune.pruned.len(), left_text(prune)));
        }
    }
    if let Some(text) = &outcome.damaged {
        if !cx.settings.json {
            let _ = writeln!(
                cx.io.stderr,
                "azdrive: {}: the database is damaged ({text}). The backup is stored as {}, and no older one was removed for it",
                common.name,
                session::shown(cx.settings, &outcome.key)
            );
        }
        return Err(Failure::new(exit::FAILED, exit::REPORTED, ""));
    }
    if outcome.after.fault().is_some() {
        if !cx.settings.json {
            let _ = writeln!(
                cx.io.stderr,
                "azdrive: {}: the backup is stored as {}. A command of --pre or --post did not run or failed, so no older backup was removed",
                common.name,
                session::shown(cx.settings, &outcome.key)
            );
        }
        return Err(Failure::new(exit::FAILED, exit::REPORTED, ""));
    }
    match &outcome.prune_error {
        None => Ok(()),
        Some(text) => {
            if !cx.settings.json {
                let _ = writeln!(
                    cx.io.stderr,
                    "azdrive: {}: the backup is stored as {}. The retention failed: {text}",
                    common.name,
                    session::shown(cx.settings, &outcome.key)
                );
            }
            Err(Failure::new(exit::FAILED, exit::REPORTED, ""))
        }
    }
}

pub(super) fn read_password(path: &Path) -> Result<Zeroizing<String>, Failure> {
    let file = perm::OpenFile::open(path)?;
    file.check_private("it holds the password")?;
    let bytes = Zeroizing::new(file.read(PASSWORD_FILE_MAX)?);
    let text = Zeroizing::new(String::from_utf8(bytes.to_vec()).map_err(|_| {
        Failure::config("password-file-bad", format!("{} is not text", path.display()))
    })?);
    let trimmed = text
        .strip_suffix('\n')
        .map(|t| t.strip_suffix('\r').unwrap_or(t))
        .unwrap_or(text.as_str());
    if trimmed.is_empty() || trimmed.contains(['\n', '\r', '\0']) {
        return Err(Failure::config(
            "password-file-bad",
            format!("{} holds the password and nothing else, on one line", path.display()),
        ));
    }
    Ok(Zeroizing::new(trimmed.to_string()))
}

pub(super) fn port_of(parsed: &Parsed) -> Result<Option<u16>, Failure> {
    match parsed.value("port") {
        None => Ok(None),
        Some(text) => text
            .parse::<u16>()
            .ok()
            .filter(|p| *p != 0)
            .map(Some)
            .ok_or_else(|| Failure::usage("--port takes a port number from 1 to 65535")),
    }
}

/// What the last run of the set backed up, when that was something else.
pub(super) fn source_before(cx: &Ctx<'_, '_>, common: &Common) -> Option<String> {
    status::source_in(&status_file(cx, common), &common.place).filter(|before| common.source.as_ref() != Some(before))
}

/// Refuses a set that holds the backups of something else, when nobody gave the set its name. The
/// status and the metrics of the set are the other one's: they stay as they are.
pub(super) fn refuse_other_source(cx: &mut Ctx<'_, '_>, common: &Common, ping: Option<&str>) -> Result<(), Failure> {
    match source_before(cx, common).filter(|_| common.set_is_default) {
        None => Ok(()),
        Some(other) => {
            send_ping(cx, ping, Kind::Fail, &format!("{}: shared-set", common.set));
            Err(shared_set(common, &other))
        }
    }
}

/// The set of a backup: the one that was named, else one with the name of this server in it.
pub(super) fn set_for(cx: &mut Ctx<'_, '_>, what: &str, settled: bool) -> Result<String, Failure> {
    server::given_id(cx.settings)?;
    Ok(match cx.parsed.value("set") {
        Some(set) => set.to_string(),
        None => server::default_set(cx, what, settled),
    })
}

/// Two databases with one file name would share a set, and the keep rules of one would remove the
/// backups of the other.
fn shared_set(common: &Common, other: &str) -> Failure {
    Failure::usage(format!(
        "{}: the set {} holds the backups of {other}. Nothing was stored. Give this one a set of its own with --set NAME",
        common.name, common.set
    ))
}

/// One spelling for a path: the file's own, else without its `.` and `..`.
fn one_spelling(path: &str) -> String {
    if let Ok(real) = fs::canonicalize(path) {
        return real.display().to_string();
    }
    let whole = std::path::absolute(path).unwrap_or_else(|_| PathBuf::from(path));
    let mut out = PathBuf::new();
    for part in whole.components() {
        if part == std::path::Component::ParentDir {
            out.pop();
        } else {
            out.push(part);
        }
    }
    out.display().to_string()
}

/// Where a database is, in words: the same words however the command line spells it.
fn source_of(cx: &Ctx<'_, '_>, engine: &str, database: Option<&str>) -> String {
    let name = database.unwrap_or("every database");
    let usual = match engine {
        "sqlite" => return one_spelling(name),
        "postgres" => "5432",
        "mongodb" => "27017",
        "redis" => "6379",
        _ => "3306",
    };
    let host = match cx.parsed.value("host") {
        None | Some("localhost" | "127.0.0.1" | "::1") => "this computer",
        Some(host) => host,
    };
    match cx.parsed.value("port").filter(|port| *port != usual) {
        Some(port) => format!("{name} on {host} port {port}"),
        None => format!("{name} on {host}"),
    }
}

/// The set `what` as this server's own: it stored a good backup of `source` there before sets had the
/// name of their server in them.
fn settled(cx: &Ctx<'_, '_>, what: &str, source: &str) -> Result<bool, Failure> {
    let folder = folder_of(cx.settings)?;
    let file = cx.settings.state_dir.join("status").join(format!("{what}.json"));
    Ok(status::kept_here(&file, &place_of(cx.settings, &folder, what)?, source))
}

/// What a set is called without the name of its server: `postgres-shop`.
fn set_of(engine: &str, database: Option<&str>, all: bool) -> String {
    let part = if all {
        "all".to_string()
    } else {
        database.map_or_else(
            || "server".to_string(),
            |d| {
                Path::new(d)
                    .file_stem()
                    .map_or_else(|| d.to_string(), |s| s.to_string_lossy().to_string())
            },
        )
    };
    let clean: String = format!("{engine}-{part}")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '-' })
        .take(64)
        .collect();
    clean
}

/// `azdrive backup db <engine> [<database>]`
///
/// # Errors
///
/// A failure with the exit status of its cause: 64 for the arguments, 78 for the login and the keys,
/// 2 for a tool that is not installed, 10 for a tool that failed, and the rest of the table.
pub fn db(cx: &mut Ctx<'_, '_>) -> Result<(), Failure> {
    let (word, database) = match cx.parsed.positionals.as_slice() {
        [engine] => (engine.clone(), None),
        [engine, database] => (engine.clone(), Some(database.clone())),
        _ => {
            return Err(Failure::usage(format!(
                "backup db: name the engine ({}) and, if the engine has one, the database",
                engines::engine_list()
            )));
        }
    };
    let engine = engines::engine_of(&word).ok_or_else(|| {
        Failure::usage(format!(
            "backup db: \"{word}\" is not an engine this version knows. The engines are {}",
            engines::engine_list()
        ))
    })?;
    let all = cx.parsed.has("all");
    let method = match cx.parsed.value("method") {
        None | Some("backup") => Method::Backup,
        Some("dump") => Method::Dump,
        Some(other) => {
            return Err(Failure::usage(format!("backup db: --method takes backup or dump, not \"{other}\"")));
        }
    };
    let host = cx.parsed.value("host").map(str::to_string);
    let user = cx.parsed.value("user").map(str::to_string);
    let port = port_of(cx.parsed)?;
    let password_file = cx.parsed.value("password-file").map(PathBuf::from);
    let extra = cx.parsed.rest.clone();
    let source = source_of(cx, engine, database.as_deref());
    let set_is_default = cx.parsed.value("set").is_none();
    if set_is_default {
        keep_policy(cx.parsed)?;
    }
    let what = set_of(engine, database.as_deref(), all);
    let settled = set_is_default && settled(cx, &what, &source)?;
    let set = set_for(cx, &what, settled)?;
    let mut common = common(cx, "backup db", set)?;
    common.source = Some(source);
    common.set_is_default = set_is_default;
    run_backup(cx, &common, engine, move |cx, work_dir| {
        started::check_args(&cx.parts.platform, cx.parts.starts_for, &extra)?;
        let password = match &password_file {
            Some(path) => Some(read_password(path)?),
            None => None,
        };
        let options = DbOptions {
            engine: engine.to_string(),
            database,
            all,
            host,
            port,
            user,
            password,
            method,
            extra,
            work_dir: work_dir.to_path_buf(),
        };
        let plan = engines::plan(&options, &*cx.parts.runner)?;
        if engines::check_extra(engine, &options.extra).is_err() {
            warn(cx, "a password stands on the command line of the dump tool, where every user of this computer can read it. Use --password-file");
        }
        Ok(plan)
    })
}

fn valid_kind(kind: &str) -> bool {
    !kind.is_empty()
        && kind.len() <= retention::KIND_CHARS_MAX
        && kind.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// `azdrive backup command --set NAME -- <command> [args]`
///
/// # Errors
///
/// As [`db`].
pub fn command(cx: &mut Ctx<'_, '_>) -> Result<(), Failure> {
    if !cx.parsed.positionals.is_empty() {
        return Err(Failure::usage("backup command: the command comes after --, for example: azdrive backup command --set www -- tar -c ."));
    }
    let words = cx.parsed.rest.clone();
    let Some((program, args)) = words.split_first() else {
        return Err(Failure::usage("backup command: give the command after --"));
    };
    let Some(set) = cx.parsed.value("set").map(str::to_string) else {
        return Err(Failure::usage("backup command: --set NAME is needed. It names the backups"));
    };
    let kind = cx.parsed.value("kind").unwrap_or("raw").to_string();
    if !valid_kind(&kind) {
        return Err(Failure::usage(format!(
            "backup command: --kind is lowercase letters and digits, at most {}",
            retention::KIND_CHARS_MAX
        )));
    }
    let common = common(cx, "backup command", set)?;
    let spec = ProcSpec {
        program: program.clone(),
        args: args.to_vec(),
        env: Vec::new(),
    };
    run_backup(cx, &common, "command", |cx, _| {
        started::check_command(&cx.parts.platform, cx.parts.starts_for, &words)?;
        Ok(DumpPlan {
            engine: "command".to_string(),
            kind,
            how: How::Program(spec),
            secret_files: Vec::new(),
            output_file: None,
            probe: None,
        })
    })
}

fn set_arg(cx: &Ctx<'_, '_>, what: &str) -> Result<String, Failure> {
    match cx.parsed.positionals.as_slice() {
        [set] => Ok(set.clone()),
        _ => Err(Failure::usage(format!("{what}: name the set"))),
    }
}

/// How many servers left a record in these backups. Containers that cannot be told apart are one more, and
/// a backup that several claim says that there are several.
fn servers_in(found: &[retention::Candidate]) -> usize {
    let marks: std::collections::BTreeSet<&str> =
        found.iter().filter_map(|item| item.by.as_deref()).filter(|by| *by != retention::DAMAGED).collect();
    if found.iter().any(|item| item.disputed) { marks.len().max(2) } else { marks.len() }
}

/// The names of the sets in the folder of the backups.
pub(super) fn sets_in(cx: &Ctx<'_, '_>, drive: &dyn azul_storage::Drive, what: &str) -> Result<Vec<String>, Failure> {
    let base = session::remote_key(cx.settings, &folder_of(cx.settings)?)?;
    let found = verbs::list(drive, &format!("{base}/"), false, LS_MAX).map_err(|e| from_ops(&e, what))?;
    Ok(found
        .entries
        .iter()
        .filter(|entry| entry.is_folder)
        .filter_map(|entry| entry.path.trim_end_matches('/').rsplit('/').next())
        .filter(|name| status::valid_set(name))
        .map(str::to_string)
        .collect())
}

/// `azdrive backup list <set>`
///
/// # Errors
///
/// A failure with the exit status of its cause.
pub fn list(cx: &mut Ctx<'_, '_>) -> Result<(), Failure> {
    let set = set_arg(cx, "backup list")?;
    if !status::valid_set(&set) {
        return Err(Failure::usage(format!("\"{set}\" is not a name for a set")));
    }
    let base = set_base(cx.settings, &folder_of(cx.settings)?, &set)?;
    let session = session::open(cx.settings, cx.parts)?;
    let drive = session.handle.drive();
    let mut found = retention::list_backups(drive, &base).map_err(|e| from_ops(&e, "backup list"))?;
    found.sort_by(|a, b| b.created.cmp(&a.created).then_with(|| b.key.cmp(&a.key)));
    let sizes = verbs::list(drive, &format!("{base}/"), false, LS_MAX).map_err(|e| from_ops(&e, "backup list"))?;
    let size_of = |key: &str| sizes.entries.iter().find(|e| e.path == key).map_or(0, |e| e.size);
    let several = servers_in(&found) > 1;
    let mut text = String::new();
    for item in &found {
        let kind = retention::parse_name(&item.key).map(|n| n.kind).unwrap_or_default();
        let size = size_of(&item.key);
        let shown = session::shown(cx.settings, &item.key);
        if cx.settings.json {
            let line = json!({ "key": shown, "created": item.created, "size": size, "kind": kind, "server": item.by, "disputed": item.disputed, "damaged": item.damaged, "whole": item.whole, "checked": item.check == Check::Answered });
            text.push_str(&format!("{line}\n"));
        } else {
            // The mark tells the servers apart; their names are sealed in the backups.
            let server = match &item.by {
                _ if item.damaged && item.disputed => "  one record calls it a copy of a damaged database, another does not".to_string(),
                _ if item.damaged => "  copy of a damaged database, or made without --pre and --post".to_string(),
                None if item.disputed => "  several servers".to_string(),
                Some(by) if several => format!("  server {}", by.get(..8).unwrap_or(by)),
                None if several => "  no server".to_string(),
                _ => String::new(),
            };
            let part = if item.whole { "" } else { "  lacks files, or made without --pre and --post" };
            let check = match item.check {
                Check::Answered => "",
                Check::NoAnswer => "  azdrive could not check it",
            };
            text.push_str(&format!("{:>10}  {}  {shown}{server}{part}{check}\n", timefmt::size(size), timefmt::utc(item.created)));
        }
    }
    cx.print(&text)
}

/// `azdrive backup prune <set>`
///
/// # Errors
///
/// A failure with the exit status of its cause: 64 when no keep rule is given.
pub fn prune(cx: &mut Ctx<'_, '_>) -> Result<(), Failure> {
    let set = set_arg(cx, "backup prune")?;
    if !status::valid_set(&set) {
        return Err(Failure::usage(format!("\"{set}\" is not a name for a set")));
    }
    let policy = keep_policy(cx.parsed)?;
    if policy.is_empty() {
        return Err(Failure::usage(
            "backup prune: give at least one rule: --keep-last, --keep-daily, --keep-weekly, --keep-monthly or --keep-yearly",
        ));
    }
    let dry = cx.parsed.has("dry-run");
    let base = set_base(cx.settings, &folder_of(cx.settings)?, &set)?;
    let session = session::open(cx.settings, cx.parts)?;
    let drive = session.handle.drive();
    // A run of `backup dir` on this computer keeps the prune out. Without a state folder there is none.
    let _lock = match dir_backup::lock(&cx.settings.state_dir, &set) {
        Err(failure) if failure.code == dir_backup::BUSY => return Err(failure),
        lock => lock.ok(),
    };
    let owners = server::owners(cx, &set)?;
    let everyone = cx.parsed.has("all-servers");
    let whose = if everyone { Whose::Everyone } else { Whose::These(&owners) };
    let mut report = retention::prune(drive, &base, &policy, whose, dry, &Control::none()).map_err(|e| from_ops(&e, "backup prune"))?;
    let now = cx.parts.clock.now();
    let packs = dir_backup::prune_packs(drive, &base, &dir_backup::left_by(&report), now, dry).map_err(|e| from_ops(&e, "backup prune"))?;
    report.failed.extend(packs.failed);
    if cx.settings.json {
        return cx.print_json(&json!({ "ok": report.failed.is_empty(), "command": "backup prune", "report": report, "packs_removed": packs.removed }));
    }
    let verb = if dry { "would remove" } else { "removed" };
    for decision in &report.pruned {
        cx.note(&format!("{verb} {}", session::shown(cx.settings, &decision.key)));
    }
    for key in &report.skipped_not_ours {
        cx.note(&format!("left {}: it is not a backup this program made", session::shown(cx.settings, key)));
    }
    cx.note(&format!("kept {}, {verb} {}{}", report.kept.len(), report.pruned.len(), left_text(&report)));
    if packs.removed > 0 {
        cx.note(&format!("{verb} {} object(s) with the content of files that no backup needs any more", packs.removed));
    }
    for key in &report.misdated {
        warn(cx, &format!("backup prune: left {}: it arrived on another day than its name says", session::shown(cx.settings, key)));
    }
    if !report.misdated.is_empty() {
        warn(cx, "backup prune: no rule counts these. If you did not copy them yourself, somebody else uses the key of that server: end the key in AzDrive under Backup servers");
    }
    if report.left_alone.len() > report.misdated.len() && everyone {
        cx.note("the ones left alone have the records of several servers, and nobody can say whose they are. azdrive rm takes them by name");
    } else if !report.left_alone.is_empty() && !everyone {
        let text = "the ones left alone are of other servers or say no server. --all-servers applies the rules to them too, to each server's by itself";
        if report.kept.is_empty() && report.pruned.is_empty() {
            // A prune on a schedule that does nothing: whoever reads its mail has to see that.
            warn(cx, &format!("backup prune: no backup of {set} is this server's, so none was removed{}: {text}", left_text(&report)));
        } else {
            cx.note(text);
        }
    }
    if report.without_server > 0 {
        cx.note(&format!("{} of them say no server and count as one server's: they may be of several", report.without_server));
    }
    if let Some(first) = report.failed.first() {
        return Err(Failure::new(
            exit::FAILED,
            "partial",
            format!("backup prune: {} object(s) could not be removed. The first: {}: {}", report.failed.len(), first.path, first.message),
        ));
    }
    Ok(())
}

/// The object a word names: a name ending in `.azb` is the object, anything else is a set and
/// means its newest backup.
///
/// # Errors
///
/// 64 for a word that is not a name, 66 for a set without a backup.
pub(super) fn find_backup(cx: &mut Ctx<'_, '_>, drive: &dyn azul_storage::Drive, target: &str, what: &str) -> Result<String, Failure> {
    look_up(cx, drive, target, what, false)
}

/// [`find_backup`] for a restore: it stops when the newest backup is a copy of a damaged database. An
/// older one lacks what came after it, and a script that restores reads no warning: the user names the
/// one to take.
///
/// # Errors
///
/// As [`find_backup`], and 65 when the newest is a damaged copy.
pub(super) fn backup_to_restore(cx: &mut Ctx<'_, '_>, drive: &dyn azul_storage::Drive, target: &str, what: &str) -> Result<String, Failure> {
    look_up(cx, drive, target, what, true)
}

/// The newest backups of a set.
struct Newest {
    /// Without known damage.
    good: Option<retention::Candidate>,
    /// Of those, the newest that azdrive could check.
    checked: Option<retention::Candidate>,
    /// The copy of a damaged database, or a backup made without its `--pre` and `--post`.
    damaged: Option<retention::Candidate>,
    servers: usize,
}

impl Newest {
    fn of(all: Vec<retention::Candidate>) -> Newest {
        let servers = servers_in(&all);
        let (damaged, good): (Vec<_>, Vec<_>) = all.into_iter().partition(|b| b.damaged);
        let last = |all: &mut dyn Iterator<Item = retention::Candidate>| all.max_by(|a, b| a.created.cmp(&b.created).then_with(|| a.key.cmp(&b.key)));
        Newest {
            checked: last(&mut good.iter().filter(|b| b.check == Check::Answered).cloned()),
            good: last(&mut good.into_iter()),
            damaged: last(&mut damaged.into_iter()),
            servers,
        }
    }

    /// The last good backup, for a message about a newer one that is damaged.
    fn last_good(&self, settings: &Settings) -> String {
        let named = |b: &retention::Candidate| format!("{} of {} UTC", session::shown(settings, &b.key), timefmt::utc(b.created));
        let Some(good) = &self.good else {
            return "There is no good one".to_string();
        };
        match (good.check, &self.checked) {
            (Check::Answered, _) => format!("The last good one is {}", named(good)),
            (Check::NoAnswer, Some(checked)) => {
                format!("azdrive could not check the one before it, {}. The last one that it could check is {}", named(good), named(checked))
            }
            (Check::NoAnswer, None) => format!("azdrive could not check the one before it, {}, nor any other", named(good)),
        }
    }
}

fn look_up(cx: &mut Ctx<'_, '_>, drive: &dyn azul_storage::Drive, target: &str, what: &str, restore: bool) -> Result<String, Failure> {
    if target.ends_with(".azb") {
        return session::remote_key(cx.settings, target);
    }
    if !status::valid_set(target) {
        return Err(Failure::usage(format!("\"{target}\" is not a name for a set or an object")));
    }
    let folder = folder_of(cx.settings)?;
    let settings = cx.settings;
    let newest = |set: &str| -> Result<Newest, Failure> {
        let all = retention::list_backups(drive, &set_base(settings, &folder, set)?).map_err(|e| from_ops(&e, what))?;
        Ok(Newest::of(all))
    };
    let here = newest(target)?;
    let last = here.last_good(settings);
    let Newest { good, damaged, servers, .. } = here;
    if let Some(damaged) = damaged.as_ref().filter(|d| restore && good.as_ref().is_none_or(|g| g.created < d.created)) {
        let (key, at) = (session::shown(settings, &damaged.key), timefmt::utc(damaged.created));
        // Whoever may add backups can also put a record beside a good one.
        let text = if damaged.disputed {
            format!(
                "{what}: one record of the newest backup of {target}, {key} of {at} UTC, says that it is a copy of a damaged database, or was made without its --pre and --post, and another record does not say it. azdrive backup verify --restore-test {key} shows whether it is whole. {last}. Nothing was restored: give the name of the one to take"
            )
        } else {
            format!(
                "{what}: the newest backup of {target}, {key} of {at} UTC, is a copy of a damaged database, or was made without its --pre and --post. {last}. Nothing was restored: give the name of the one to take"
            )
        };
        return Err(Failure::new(exit::INTEGRITY, "newest-damaged", text));
    }
    // A copy of a damaged database is taken when there is nothing else, or by its own name.
    if let (Some(good), Some(damaged)) = (&good, &damaged) {
        if damaged.created > good.created {
            warn(
                cx,
                &format!(
                    "{target} has a newer copy of {} UTC, of a damaged database or without its --pre and --post. {last}. This takes the one of {} UTC; to take another name it, the newer copy is {}",
                    timefmt::utc(damaged.created),
                    timefmt::utc(good.created),
                    session::shown(settings, &damaged.key)
                ),
            );
        }
    }
    let found = good.or(damaged);
    // `postgres-shop` can be an old set whose server goes on in `web1-3f9a2c-postgres-shop`, and the
    // restore of an old backup looks like that of the newest one.
    let ending = format!("-{target}");
    let mut others: Vec<(String, u64)> = Vec::new();
    for set in sets_in(cx, drive, what).unwrap_or_default().into_iter().filter(|set| set.ends_with(&ending)).take(OTHER_SETS_MAX) {
        if let Some(backup) = newest(&set)?.good {
            others.push((set, backup.created));
        }
    }
    let Some(found) = found else {
        let names: Vec<&str> = others.iter().map(|(set, _)| set.as_str()).collect();
        let more = if names.is_empty() { String::new() } else { format!(". There is: {}", names.join(", ")) };
        return Err(Failure::new(exit::NOT_FOUND, "not-found", format!("{what}: there is no backup of {target}{more}")));
    };
    if servers > 1 {
        warn(
            cx,
            &format!("{target} has the backups of {servers} servers, and the newest may be another one's. azdrive backup list {target} shows them; name the object to take another"),
        );
    }
    if let Some((set, at)) = others.iter().filter(|(_, at)| *at > found.created).max_by_key(|(_, at)| *at) {
        warn(
            cx,
            &format!("{target} ends at {} UTC, and the set {set} has a backup of {} UTC", timefmt::utc(found.created), timefmt::utc(*at)),
        );
    }
    Ok(found.key)
}

/// `azdrive backup verify <set|object>`
///
/// # Errors
///
/// A failure with the exit status of its cause: 65 when the backup does not check out, 77 for a
/// secret key that does not open it, 78 without a secret key.
pub fn verify(cx: &mut Ctx<'_, '_>) -> Result<(), Failure> {
    let target = set_arg(cx, "backup verify")?;
    let secret_path = cx.settings.secret_file.clone().ok_or_else(|| {
        Failure::config("no-secret", "backup verify opens the backup, so it needs the secret key. Give --secret-file FILE")
    })?;
    let secret = keys::load_secret(&secret_path)?;
    let session = session::open(cx.settings, cx.parts)?;
    let drive = session.handle.drive();
    let key = find_backup(cx, drive, &target, "backup verify")?;
    let (mut report, checked) = match verify_backup(drive, &key, &secret, &Control::none()).map_err(|e| from_ops(&e, "backup verify"))? {
        Verified::Sound { report, checked } => (report, Some(checked)),
        Verified::WrongName { report } => (report, None),
    };
    let mut files = None;
    // What was unreadable when a folder was backed up. The backup is sound and lacks it.
    let mut missing: Vec<String> = Vec::new();
    let mut lacks = None;
    if let Some(checked) = checked.as_ref().filter(|_| report.meta.kind == dir_backup::KIND) {
        let (opened, content) = dir_restore::verify_content(drive, checked, &secret, "backup verify")?;
        let more = content.bad_count - content.bad.len() as u64;
        report.problems.extend(content.bad);
        if more > 0 {
            report.problems.push(format!("and {more} more"));
        }
        report.ok = report.problems.is_empty();
        files = Some((content.files, content.bytes, opened.list.packs.len()));
        missing = opened.list.entries.iter().filter(|e| !e.error.is_empty()).map(|e| e.path.shown()).collect();
        lacks = dir_restore::what_is_missing(opened.list.head.commands, &missing, &[]);
    }
    let proof = match &checked {
        Some(checked) if report.ok && cx.parsed.has("restore-test") => Some(proof::run(cx, drive, checked, &secret)?),
        _ => None,
    };
    if cx.settings.json {
        let mut value = json!({ "ok": report.ok && lacks.is_none(), "command": "backup verify", "report": report });
        if lacks.is_some() {
            value["code"] = json!("incomplete");
            value["missing"] = json!(missing);
        }
        if let Some((files, bytes, packs)) = files {
            value["content"] = json!({ "files": files, "bytes": bytes, "packs": packs });
        }
        if let Some(proof) = &proof {
            let not_checked = match &proof.judged {
                Judged::Whole => None,
                Judged::NoAnswer(why) => Some(why),
            };
            value["restore_test"] = json!({ "things": proof.things, "count": proof.count, "in_them": proof.in_them, "rows": proof.rows, "tool": proof.tool, "left_out": proof.left_out, "not_checked": not_checked });
        }
        cx.print_json(&value)?;
    } else {
        cx.note(&format!(
            "backup verify {}: {} read, sha256 {}, sealed to key {}, made {} UTC by {} on {}",
            session::shown(cx.settings, &report.path),
            timefmt::size(report.bytes),
            report.sha256,
            report.key_id.get(..8).unwrap_or(&report.key_id),
            timefmt::utc(report.meta.created),
            report.meta.tool,
            report.meta.host,
        ));
        if let Some((files, bytes, packs)) = files {
            cx.note(&format!("content: {files} files, {} in {packs} pack(s), every SHA-256 compared", timefmt::size(bytes)));
        }
        if let Some(proof) = &proof {
            let rows = if proof.in_them.is_empty() { String::new() } else { format!(" with {} {}", proof.rows, proof.in_them) };
            cx.note(&format!("restore test: {} {}{rows} came back with {}, and the scratch copy is removed", proof.count, proof.things, proof.tool));
            if proof.left_out > 0 {
                cx.note(&format!("restore test: {} event(s), view(s), trigger(s) or foreign key(s) into other databases were left out of the scratch copy", proof.left_out));
            }
            match &proof.judged {
                Judged::Whole => {}
                Judged::NoAnswer(why) => {
                    warn(cx, &format!("restore test: SQLite could not say whether the database is whole: {why}. Its rows were counted, and it can be damaged all the same"));
                }
            }
        }
    }
    if report.ok {
        return match lacks {
            None => Ok(()),
            Some(_) if cx.settings.json => Err(Failure::new(exit::INCOMPLETE, exit::REPORTED, "")),
            Some(lacks) => Err(Failure::new(exit::INCOMPLETE, "incomplete", format!("backup verify: what is in the backup is sound. {lacks}"))),
        };
    }
    if !cx.settings.json {
        for problem in &report.problems {
            let _ = writeln!(cx.io.stderr, "azdrive: backup verify: {}", super::plain(problem));
        }
    }
    Err(Failure::new(exit::INTEGRITY, exit::REPORTED, ""))
}

/// The lines of a job file as arguments: one argument per line, empty lines and `#` lines left out.
///
/// # Errors
///
/// A failure (78) for a job that does not start with `backup db`, `backup dir`, `backup command`,
/// `backup prune` or `backup verify`. A job that runs a job is refused.
pub fn job_args(text: &str, path: &Path) -> Result<Vec<String>, Failure> {
    let args: Vec<String> = text
        .lines()
        .map(|line| line.trim_end_matches('\r'))
        .filter(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'))
        .map(str::to_string)
        .collect();
    let ok = args.first().map(String::as_str) == Some("backup")
        && matches!(args.get(1).map(String::as_str), Some("db" | "dir" | "command" | "prune" | "verify"));
    if !ok {
        return Err(Failure::config(
            "job-bad",
            format!("the job {} starts with backup db, backup dir, backup command, backup prune or backup verify, one argument per line", path.display()),
        ));
    }
    Ok(args)
}

/// The `PATH` of a job for which no folder of its own is left.
static PATH_OF_THE_SYSTEM: &str = "/usr/sbin:/usr/bin:/sbin:/bin";

/// Takes the folders out of the `PATH` of this run that somebody else can put a program into, and says so. An azdrive before
/// 0.5 wrote them into its units.
fn keep_to_safe_folders(cx: &mut Ctx<'_, '_>, account: Account) {
    let before = cx.parts.vars.get("PATH").cloned();
    let kept = only_root::path_for_root(&cx.parts.platform, before.as_deref(), account.own());
    for (folder, why) in &kept.left_out {
        warn(cx, &format!("no program is started from {folder}, which is in the PATH of this job: {why}"));
    }
    let path = kept.path_var.unwrap_or_else(|| PATH_OF_THE_SYSTEM.to_string());
    cx.parts.runner.keep_to(&path);
    cx.parts.vars.insert("PATH".to_string(), path);
}

/// `azdrive backup run <job>`
///
/// # Errors
///
/// A failure (66) for a job that is not there, (78) for one that is writable by others or is not a
/// job, (77) for a job of the system in a place that somebody else can change, and what the job's own
/// command ends with.
pub fn run_job(cx: &mut Ctx<'_, '_>) -> Result<(), Failure> {
    let job = set_arg(cx, "backup run")?;
    if !status::valid_set(&job) {
        return Err(Failure::usage(format!("\"{job}\" is not a name for a job")));
    }
    let user_jobs = cx.settings.config_dir.join("jobs");
    let candidates = [user_jobs.clone(), config::system_config_dir(&cx.settings.vars).join("jobs")];
    let Some(path) = candidates.iter().map(|d| d.join(format!("{job}.job"))).find(|p| p.is_file()) else {
        return Err(Failure::new(
            exit::NOT_FOUND,
            "job-missing",
            format!("backup run: there is no job file {job}.job in {}", user_jobs.display()),
        ));
    };
    let platform = cx.parts.platform.clone();
    let here = platform.logical(&path);
    let starts_for = StartsFor::of_job(&platform, &here, &config::system_config_dir(&cx.settings.vars));
    // Of a config file that somebody else can change nothing is used: it names the state folder and the address of the monitoring too.
    let own_config = cx.settings.config_file.as_ref().map(|file| platform.logical(file));
    started::check_files(&platform, starts_for, own_config.iter().map(PathBuf::as_path))?;
    let bytes = match starts_for {
        StartsFor::Person => {
            let file = config::open_file(&cx.settings.vars, &path)?;
            file.check_not_writable("it says what runs")?;
            file.read(JOB_FILE_MAX)?
        }
        StartsFor::Job(account) => {
            let file = match only_root::open(&platform, &here, account.own()) {
                Ok(file) => file,
                Err(why) => {
                    let text = format!("the job file {} is not read: {why}. {}", here.display(), why.way_out());
                    return Err(job_refused(cx, &job, text));
                }
            };
            if let Err(why) = status::remove_refusal(&cx.settings.state_dir.join("status"), &job) {
                warn(cx, &format!("the old refusal of the job stays in its status: {}", why.message));
            }
            keep_to_safe_folders(cx, account);
            perm::read_open_capped(&file, &path, JOB_FILE_MAX)?
        }
    };
    let text = String::from_utf8_lossy(&bytes).to_string();
    let mut args = job_args(&text, &path)?;
    // The flags of this run go in front of whatever the job says, right after `backup <command>`:
    // behind a `--` they would be arguments of the command the job runs.
    let mut inherited: Vec<String> = Vec::new();
    if cx.settings.json {
        inherited.push("--json".to_string());
    }
    if cx.settings.quiet {
        inherited.push("--quiet".to_string());
    }
    for flag in ["config", "link"] {
        if let Some(value) = cx.parsed.value(flag) {
            inherited.push(format!("--{flag}"));
            inherited.push(value.to_string());
        }
    }
    let at = args.len().min(2);
    args.splice(at..at, inherited);
    let config = config_of_job(cx, &args).map(|file| platform.logical(&file));
    if let Err(why) = started::check_files(&platform, starts_for, config.iter().map(PathBuf::as_path)) {
        return Err(job_refused(cx, &job, why.to_string()));
    }
    cx.parts.starts_for = starts_for;
    let code = super::run(&args, &mut *cx.parts, &mut *cx.io);
    cx.parts.starts_for = StartsFor::Person;
    if code == exit::OK {
        Ok(())
    } else {
        Err(Failure::new(code, exit::REPORTED, ""))
    }
}

#[cfg(test)]
#[path = "backup_test.rs"]
mod backup_test;
