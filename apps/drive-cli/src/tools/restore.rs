//! `azdrive restore db <engine> <backup> --to <target>`: opens a backup with the owner's secret key
//! and gives it to the restore tool of the engine.
//!
//! * The key is the owner's secret key, on the owner's machine. A backup host that holds only the
//!   public key cannot restore.
//! * The backup is checked first: every chunk opened and the trailer compared. Nothing reaches a
//!   database from an object that does not check out. The database gets the bytes from a second read,
//!   and the storage can answer that one with another object. So the second read goes through the
//!   [`Checked`] of the first, which lets only the same bytes pass.
//! * Nothing is overwritten. A database or a file that is there is refused (73), unless the command
//!   is given its name in full as `--overwrite-confirm NAME`. A dump of SQL goes only into a new
//!   database or a new file.
//! * The SQL of a dump runs with the rights of the database user, and everyone who has the public key can
//!   make a backup. So a user that reaches other databases is refused, unless the flag says that it is meant.
//! * A database this command made is left as it is when the restore tool fails, and the message
//!   says so, because what a half restore leaves is the owner's to look at.

use std::{fs, io::Write, path::Path, time::Duration};

use azlin_drop::DropSecret;
use azul_storage::{
    verbs::{
        stream::{Checked, Opened},
        verify::{verify as verify_backup, Verified},
        Control, OpsError, OpsErrorKind,
    },
    Drive,
};
use serde_json::json;

use super::{
    backup::{self, backup_to_restore, read_password, tool_missing, tool_version, WorkDir},
    engines,
    exit::{self, from_ops, Failure},
    keys,
    mongo_archive::{databases, Collection, HeadReader},
    perm,
    proc::{ChildReader, ExitInfo, ProcSpec},
    restore_plan::{self, RestoreOptions, RestorePlan, Sink, Target},
    session,
    sql_dump::{Mode, SqlLines},
    sqlite,
    timefmt, Ctx,
};

fn restore_failed(program: &str, exit_info: &ExitInfo, state: &str) -> Failure {
    Failure::new(
        exit::TOOL_FAILED,
        "tool-failed",
        format!("{}. {state}", ChildReader::failure_message(program, exit_info)),
    )
}

fn argv_text(spec: &ProcSpec) -> String {
    std::iter::once(spec.program.as_str())
        .chain(spec.args.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" ")
}

/// What the plan would start, for a dry run and the JSON of one.
fn steps_of(plan: &RestorePlan, exists: Option<bool>, ask: Option<ProcSpec>) -> Vec<String> {
    let mut steps = Vec::new();
    match &plan.target {
        Target::Database { exists: probe, create, .. } => {
            steps.push(argv_text(probe));
            steps.extend(ask.as_ref().map(argv_text));
            if let Some(create) = create.as_ref().filter(|_| exists != Some(true)) {
                steps.push(argv_text(create));
            }
        }
        Target::Path(_) => {}
    }
    if let Sink::Tool(spec) = &plan.sink {
        steps.push(argv_text(spec));
    }
    steps
}

/// The flag that restores as a user that reaches other databases too.
static OTHER_DATABASES: &str = "with-access-to-other-databases";

/// What the user of the plan reaches on the server beside scratch databases and `target`:
/// `the database blog and 2 more`. `None` when it is nothing, or when the backup holds no SQL.
pub(super) fn reached(cx: &Ctx<'_, '_>, plan: &RestorePlan, target: Option<&str>) -> Result<Option<String>, Failure> {
    let Some(ask) = restore_plan::reach(plan, target) else {
        return Ok(None);
    };
    let found = String::from_utf8_lossy(&run_probe(cx, &ask, "Nothing was restored")?).to_string();
    let found: Vec<&str> = found.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    Ok(found.first().map(|first| match found.len() - 1 {
        0 => (*first).to_string(),
        more => format!("{first} and {more} more"),
    }))
}

/// Refuses a user that reaches other databases than the one that is restored: whoever has the public
/// key can make a backup, and its SQL runs with the rights of this user.
fn refuse_reach(cx: &Ctx<'_, '_>, plan: &RestorePlan, target: &str) -> Result<(), Failure> {
    let Some(found) = reached(cx, plan, Some(target))? else {
        return Ok(());
    };
    let enough = if plan.engine == "postgres" {
        "a role that owns no other database (CREATE ROLE restorer LOGIN CREATEDB). \
A database that this role restored before is its own: as an administrator, run REASSIGN OWNED BY restorer TO another_role in each of them"
            .to_string()
    } else {
        // In a GRANT an underscore stands for any character.
        format!("a user with GRANT ALL ON `{}`.* alone", target.replace('_', "\\_"))
    };
    Err(Failure::new(
        exit::REFUSED,
        "user-reaches-more",
        format!(
            "restore db: this user also has {found}, and a forged backup could change or delete all of it, because its SQL runs with the rights of the user. \
Nothing was restored. Enough is {enough}. To restore as this user anyway, add --{OTHER_DATABASES}"
        ),
    ))
}

/// The collations of the server that a dump goes into. A server that does not say is asked no further: then the dump goes on as it is.
fn known_collations(cx: &Ctx<'_, '_>, plan: &RestorePlan) -> Vec<String> {
    let Some(out) = restore_plan::collations(plan).and_then(|spec| run_probe(cx, &spec, "").ok()) else { return Vec::new() };
    String::from_utf8_lossy(&out).lines().filter_map(|line| line.split('\t').next()).map(|name| name.trim().to_ascii_lowercase()).filter(|name| !name.is_empty()).take(10_000).collect()
}

fn word_of(plan: &RestorePlan, target: &str) -> String {
    match &plan.target {
        Target::Database { .. } => format!("{} database {target}", plan.engine),
        Target::Path(_) => format!("{} file {target}", plan.engine),
    }
}

pub(super) fn run_probe(cx: &Ctx<'_, '_>, spec: &ProcSpec, state: &str) -> Result<Vec<u8>, Failure> {
    let captured = cx.parts.runner.capture(spec).map_err(|e| tool_missing(&spec.program, &e))?;
    if !captured.exit.success() {
        return Err(restore_failed(&spec.program, &captured.exit, state));
    }
    Ok(captured.stdout)
}

fn exists_error(plan: &RestorePlan, target: &str) -> Failure {
    Failure::new(
        exit::CANNOT_CREATE,
        "exists",
        format!(
            "{} is there already. Nothing is overwritten. To restore into it anyway, add --overwrite-confirm {target}",
            word_of(plan, target)
        ),
    )
}

/// `azdrive restore db <engine> <backup> --to <target>`
///
/// # Errors
///
/// A failure with the exit status of its cause: 64 for the arguments, 78 without a secret key,
/// 65 for a backup that does not check out, 73 for a target that is there, 2 for a tool that is not
/// installed, 10 for a tool that failed.
pub fn db(cx: &mut Ctx<'_, '_>) -> Result<(), Failure> {
    let (word, backup_arg) = match cx.parsed.positionals.as_slice() {
        [engine, backup] => (engine.clone(), backup.clone()),
        _ => {
            return Err(Failure::usage(format!(
                "restore db: name the engine ({}) and the backup (an object name ending in .azb, or a set for its newest). Try: azdrive restore db postgres SET --to NAME",
                engines::engine_list()
            )));
        }
    };
    let engine = engines::engine_of(&word).ok_or_else(|| {
        Failure::usage(format!("restore db: \"{word}\" is not an engine this version knows. The engines are {}", engines::engine_list()))
    })?;
    let target = cx
        .parsed
        .value("to")
        .ok_or_else(|| {
            Failure::usage("restore db: --to says where the backup goes: the name of a new database, or for sqlite and redis the path of a new file")
        })?
        .to_string();
    let confirm = cx.parsed.value("overwrite-confirm").map(str::to_string);
    if let Some(typed) = &confirm {
        if *typed != target {
            return Err(Failure::usage(format!(
                "restore db: --overwrite-confirm takes the target typed in full, \"{target}\", not \"{typed}\""
            )));
        }
    }
    let secret_path = cx.settings.secret_file.clone().ok_or_else(|| {
        Failure::config(
            "no-secret",
            "restore db opens the backup, so it needs the owner's secret key on this computer. Give --secret-file FILE",
        )
    })?;
    let secret = keys::load_secret(&secret_path)?;
    let session = session::open(cx.settings, cx.parts)?;
    let drive = session.handle.drive();
    let key = backup_to_restore(cx, drive, &backup_arg, "restore db")?;
    let (report, checked) = match verify_backup(drive, &key, &secret, &Control::none()).map_err(|e| from_ops(&e, "restore db"))? {
        Verified::Sound { report, checked } => (report, checked),
        Verified::WrongName { report } => {
            if !cx.settings.json {
                for problem in &report.problems {
                    let _ = writeln!(cx.io.stderr, "azdrive: restore db: {}", super::plain(problem));
                }
            }
            return Err(Failure::new(exit::INTEGRITY, exit::REPORTED, ""));
        }
    };
    let made = report.meta.engine.as_str();
    let same = made == engine || (matches!(made, "mysql" | "mariadb") && matches!(engine, "mysql" | "mariadb"));
    if !same {
        return Err(Failure::usage(format!(
            "restore db {engine}: {} is a {made} backup, not a {engine} backup",
            session::shown(cx.settings, &key)
        )));
    }

    let limits = sqlite_limits(cx, "restore db", engine, report.bytes)?;

    // Before anything is written: a set may have the backups of several servers.
    cx.note(&format!(
        "restore db: {} was made on {} at {} UTC",
        session::shown(cx.settings, &key),
        report.meta.host,
        timefmt::utc(report.meta.created)
    ));

    let password = match cx.parsed.value("password-file") {
        Some(path) => Some(read_password(std::path::Path::new(path))?),
        None => None,
    };
    let started = cx.parts.clock.now();
    let mut work = WorkDir::new(&cx.settings.state_dir, started);
    let mut options = RestoreOptions {
        engine: engine.to_string(),
        kind: report.meta.kind.clone(),
        target: target.clone(),
        overwrite: false,
        host: cx.parsed.value("host").map(str::to_string),
        port: backup::port_of(cx.parsed)?,
        user: cx.parsed.value("user").map(str::to_string),
        password,
        renames: Vec::new(),
        work_dir: work.path.clone(),
    };
    if engine == "mongodb" && options.kind == "archive" {
        let found = archive_head(drive, &checked, &secret, "restore db")?;
        options.renames = vec![(archive_source(&found, &target)?, target.clone())];
    }
    let mut plan = restore_plan::plan(&options, &*cx.parts.runner)?;
    if cx.parsed.has("dry-run") {
        return dry_run(cx, &plan, &key, &target, confirm.is_some());
    }
    for file in &plan.secret_files {
        work.make(started)?;
        perm::write_file(&file.path, &file.bytes, 0o600, true)?;
    }

    let mut created = false;
    let there = match &plan.target {
        Target::Path(path) => fs::symlink_metadata(path).is_ok(),
        Target::Database { exists: probe, .. } => {
            let out = run_probe(cx, probe, "Nothing was restored")?;
            !String::from_utf8_lossy(&out).trim().is_empty()
        }
    };
    if let Target::Path(path) = &plan.target {
        leftovers(path)?;
    }
    if there {
        if confirm.is_none() {
            return Err(exists_error(&plan, &target));
        }
        options.overwrite = true;
        plan = restore_plan::plan(&options, &*cx.parts.runner)?;
        for file in &plan.secret_files {
            work.make(started)?;
            perm::write_file(&file.path, &file.bytes, 0o600, true)?;
        }
    }
    if !cx.parsed.has(OTHER_DATABASES) {
        refuse_reach(cx, &plan, &target)?;
    }
    let tool = match (&plan.probe, &plan.sink) {
        (Some(probe), _) => tool_version(cx, probe)?,
        (None, Sink::Sqlite) => sqlite::name(),
        (None, Sink::File | Sink::Tool(_)) => "azdrive".to_string(),
    };

    let mut replaced = Vec::new();
    let mut health = None;
    let got = match (&plan.target, &plan.sink) {
        (Target::Path(path), Sink::File) => {
            let mut part = perm::PartFile::create(path, 0o600, there)?;
            let got = checked.read(drive, part.writer(), &secret, &Control::none()).map_err(|e| from_ops(&e, "restore db"))?;
            if plan.engine == "sqlite" {
                // Before the file gets the name: a backup can hold the copy of a damaged database, and the one that is there may be the only good one.
                let mut allowance = sqlite::Allowance::of(limits, part.path());
                let time = timefmt::stamp(report.meta.created);
                match check_file(part.path(), &mut allowance, "restore db")? {
                    sqlite::Health::Damaged(why) => {
                        let kept = part.commit_beside(&format!(".{time}.damaged"))?;
                        let left = if there { format!("{} is as it was. ", path.display()) } else { String::new() };
                        return Err(damaged("restore db", &why, &format!("{left}The restored file is {} for you to look at", kept.display())));
                    }
                    // Without an answer nobody knows whether the file is whole, so it replaces nothing.
                    sqlite::Health::CannotTell(why) if there => {
                        let kept = part.commit_beside(&format!(".{time}.unchecked"))?;
                        return Err(not_checked("restore db", &why, path, &kept));
                    }
                    answer @ (sqlite::Health::Whole | sqlite::Health::RowsBreakRules(_) | sqlite::Health::CannotTell(_)) => {
                        health = Some(in_words(answer, "restore db", "No file was made")?);
                    }
                }
            }
            remove_empty(path)?;
            part.commit()?;
            got
        }
        (Target::Path(path), Sink::Sqlite) => {
            let part = perm::PartFile::create(path, 0o600, false)?;
            let ran = run_sql(part.path(), limits, "restore db", &mut |out| checked.read(drive, out, &secret, &Control::none()))?;
            health = Some(in_words(ran.health, "restore db", "No file was made")?);
            remove_empty(path)?;
            part.commit()?;
            ran.got
        }
        (target_kind, Sink::Tool(spec)) => {
            if let Target::Database { create, .. } = target_kind {
                if !there {
                    if let Some(create) = create {
                        run_probe(cx, create, "Nothing was restored")?;
                    }
                    created = true;
                }
            }
            let left = if created {
                format!("The {} that was made is left as it is. Look at it, then remove it", word_of(&plan, &target))
            } else {
                format!("The {} may be half restored", word_of(&plan, &target))
            };
            let sql = matches!(plan.engine.as_str(), "mysql" | "mariadb");
            let known = known_collations(cx, &plan);
            let fed = feed(cx, spec, "restore db", &left, &mut |mut stdin| {
                if sql {
                    return give_sql(drive, &checked, &secret, &target, (&known, &mut replaced), stdin);
                }
                checked.read(drive, &mut *stdin, &secret, &Control::none()).map_err(|e| from_ops(&e, "restore db"))
            });
            if let (true, Err(failure), Target::Database { drop, .. }) = (created, &fed, target_kind) {
                if failure.code == NOT_IN_DUMP {
                    // This command made the database a moment ago, and nothing went into it.
                    let _ = run_probe(cx, drop, "");
                }
            }
            fed?
        }
        (Target::Database { .. }, Sink::File | Sink::Sqlite) => {
            return Err(Failure::new(exit::FAILED, "bad-plan", "a database is not restored by writing a file".to_string()));
        }
    };
    let said = word_of(&plan, &target);
    if cx.settings.json {
        return cx.print_json(&json!({
            "ok": true,
            "command": "restore db",
            "engine": plan.engine,
            "target": target,
            "backup": report.path,
            "made": report.meta.created,
            "host": report.meta.host,
            "bytes": got.bytes,
            "sha256": got.sha256,
            "tool": tool,
            "created": created,
            "overwritten": there,
            "integrity_check": health,
            "collations_replaced": replaced,
        }));
    }
    if !replaced.is_empty() {
        cx.note(&format!("restore db: this server does not know the collation {}: its tables have the unicode_ci of their character set now", replaced.join(", ")));
    }
    cx.note(&format!(
        "restore db: {} into {said} ({} from the backup of {} UTC by {}, with {tool})",
        session::shown(cx.settings, &report.path),
        timefmt::size(got.bytes),
        timefmt::utc(report.meta.created),
        report.meta.tool,
    ));
    if let Some(result) = health {
        cx.note(&format!("restore db: PRAGMA integrity_check says {result}"));
    }
    Ok(())
}

/// The logs that lie beside a sqlite file and hold nothing: they go with the old database (our own
/// backup of a database nobody has open leaves such). A log with something in it belongs to the database
/// that was there. sqlite plays it into whatever file has the name now: the restored one would be the old
/// one again, and say it is whole.
fn leftovers(target: &Path) -> Result<Vec<std::path::PathBuf>, Failure> {
    let beside = |ending: &str| {
        let mut name = target.as_os_str().to_os_string();
        name.push(ending);
        std::path::PathBuf::from(name)
    };
    let mut empty = Vec::new();
    for ending in ["-wal", "-journal"] {
        let log = beside(ending);
        match fs::symlink_metadata(&log) {
            Ok(meta) if meta.is_file() && meta.len() == 0 => empty.push(log),
            Ok(_) => {
                return Err(Failure::new(
                    exit::CANNOT_CREATE,
                    "database-in-use",
                    format!(
                        "{} is there: the database {} is open, or its program was killed. Nothing was restored. Stop the program, move the file away, then run the same command again",
                        log.display(),
                        target.display()
                    ),
                ));
            }
            Err(_) => {}
        }
    }
    // The index of the log: without a log it says nothing.
    let index = beside("-shm");
    if fs::symlink_metadata(&index).is_ok_and(|meta| meta.is_file()) {
        empty.push(index);
    }
    Ok(empty)
}

/// Right before the restored file takes the name. The look at the start is minutes old by now, so it is
/// made again: a log that has something in it since stops the restore, and nothing was touched.
fn remove_empty(target: &Path) -> Result<(), Failure> {
    for log in leftovers(target)? {
        match fs::remove_file(&log) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(Failure::io(&log.display().to_string(), &e));
            }
            _ => {}
        }
    }
    Ok(())
}

fn dry_run(cx: &mut Ctx<'_, '_>, plan: &RestorePlan, key: &str, target: &str, confirmed: bool) -> Result<(), Failure> {
    let ask = if cx.parsed.has(OTHER_DATABASES) { None } else { restore_plan::reach(plan, Some(target)) };
    let steps = steps_of(plan, None, ask);
    if cx.settings.json {
        return cx.print_json(&json!({
            "ok": true,
            "command": "restore db",
            "dry_run": true,
            "engine": plan.engine,
            "target": target,
            "backup": session::shown(cx.settings, key),
            "overwrite_confirmed": confirmed,
            "steps": steps,
        }));
    }
    let mut text = format!(
        "azdrive restore db: dry run, nothing is changed.\nbackup     {}\ninto       {}\n",
        session::shown(cx.settings, key),
        word_of(plan, target)
    );
    match &plan.sink {
        Sink::File => text.push_str(&format!("writes      the bytes of the backup to {target}\n")),
        Sink::Sqlite => text.push_str(&format!("runs       the SQL of the backup into the new file {target}, with {}\n", sqlite::name())),
        Sink::Tool(_) => {}
    }
    for step in steps {
        text.push_str(&format!("run        {step}\n"));
    }
    cx.print(&text)
}

/// The code of a dump that is not given to its tool because of what is in it.
pub(super) static DUMP_REFUSED: &str = "dump-refused";
/// The code of a dump of several databases without the one that was asked for: nothing of it went on.
static NOT_IN_DUMP: &str = "not-in-dump";

/// What writes a backup into the standard input of a tool.
type Give<'a> = &'a mut dyn FnMut(Box<dyn Write + Send>) -> Result<Opened, Failure>;

/// Starts a tool and has `give` write its standard input.
pub(super) fn feed(cx: &Ctx<'_, '_>, spec: &ProcSpec, what: &str, left: &str, give: Give<'_>) -> Result<Opened, Failure> {
    let program = spec.program.clone();
    let mut child = cx.parts.runner.start_feeding(spec).map_err(|e| tool_missing(&program, &e))?;
    // The input ends when `give` is done with it, so a tool that reads to its end can end.
    let result = give(child.take_stdin());
    let exit_info = child.wait().map_err(|e| Failure::io(&program, &e))?;
    // The storage gave something that does not check out, and the tool got a part of the backup. Its
    // words are about the missing rest, so the reason is said and not them.
    let bad_backup = result.as_ref().is_err_and(|f| f.exit == exit::INTEGRITY);
    if result.as_ref().is_err_and(|f| f.code == DUMP_REFUSED || f.code == NOT_IN_DUMP) {
        return result;
    }
    if !exit_info.success() && !bad_backup {
        // A tool that ended early makes the write fail: its own words say why, the write's do not.
        return Err(restore_failed(&program, &exit_info, left));
    }
    result.map_err(|mut failure| {
        if !failure.message.starts_with(what) {
            failure.message = format!("{what}: {}", failure.message);
        }
        failure.message = format!("{}. {left}", failure.message);
        failure
    })
}

/// Gives an SQL dump of mysql to the client for one database. Of a dump of several databases only the
/// statements of that one go on. One without the database that was asked for restores nothing.
fn give_sql(
    drive: &dyn Drive,
    checked: &Checked,
    secret: &DropSecret,
    target: &str,
    (known, replaced): (&[String], &mut Vec<String>),
    stdin: Box<dyn Write + Send>,
) -> Result<Opened, Failure> {
    let mut lines = SqlLines::new(stdin, Mode::Pick(target.to_string()));
    lines.known = known.to_vec();
    let got = checked.read(drive, &mut lines, secret, &Control::none());
    let end = lines.finish();
    replaced.clone_from(&lines.replaced);
    if let Some(why) = lines.refused {
        return Err(Failure::new(exit::REFUSED, DUMP_REFUSED, format!("restore db: {why}")));
    }
    let got = got.map_err(|e| from_ops(&e, "restore db"))?;
    end.map_err(|e| Failure::io("restore db", &e))?;
    let names: Vec<&str> = lines.databases.iter().map(|(name, _)| name.as_str()).collect();
    if !names.is_empty() && !names.contains(&target) {
        let mut names = names;
        names.sort_unstable();
        names.dedup();
        names.truncate(20);
        return Err(Failure::new(
            exit::REFUSED,
            NOT_IN_DUMP,
            format!(
                "restore db: this is a dump of the databases {}, and none of them is {target}. Nothing was restored into {target}. Give one of these names with --to",
                names.join(", ")
            ),
        ));
    }
    Ok(got)
}

/// Which collections an archive of mongodump holds.
///
/// # Errors
///
/// 65 for bytes that are no such archive, and what the drive answers.
pub(super) fn archive_head(drive: &dyn Drive, checked: &Checked, secret: &DropSecret, what: &str) -> Result<Vec<Collection>, Failure> {
    let mut head = HeadReader::default();
    let read = checked.read(drive, &mut head, secret, &Control::none());
    match (head.found, read) {
        (Some(found), _) => Ok(found),
        (None, Err(e)) if !matches!(e.kind, OpsErrorKind::Usage | OpsErrorKind::Io) => Err(from_ops(&e, what)),
        (None, _) => Err(Failure::new(exit::INTEGRITY, "integrity", format!("{what}: the backup is no archive of mongodump"))),
    }
}

/// The database of the archive that goes into `target`: the only one, or the one of that name.
fn archive_source(found: &[Collection], target: &str) -> Result<String, Failure> {
    let names = databases(found);
    match names.as_slice() {
        [] => Err(Failure::new(exit::INTEGRITY, "restore-empty", "restore db mongodb: the archive holds no database")),
        [one] => Ok(one.clone()),
        many if many.iter().any(|n| n == target) => Ok(target.to_string()),
        many => Err(Failure::usage(format!(
            "restore db mongodb: the archive holds the databases {}. Give one of these names with --to",
            many.iter().take(20).cloned().collect::<Vec<_>>().join(", ")
        ))),
    }
}

/// Asks SQLite whether the new file `file` is whole.
///
/// # Errors
///
/// When the `allowance` was used up before SQLite had an answer.
pub(super) fn check_file(file: &Path, allowance: &mut sqlite::Allowance, what: &str) -> Result<sqlite::Health, Failure> {
    sqlite::check(file, sqlite::Depth::Full, allowance).map_err(|why| not_restored(what, &why))
}

/// The answer about a file that replaces no other one, for the user.
///
/// # Errors
///
/// For a damaged file. `left`: what is on the disk now.
fn in_words(health: sqlite::Health, what: &str, left: &str) -> Result<String, Failure> {
    match health {
        sqlite::Health::Whole => Ok("ok".to_string()),
        sqlite::Health::RowsBreakRules(rows) => Ok(rows),
        sqlite::Health::CannotTell(why) => Ok(format!("nothing: {why}")),
        sqlite::Health::Damaged(why) => Err(damaged(what, &why, left)),
    }
}

/// SQLite could not say whether the database of the backup is whole, and the file `old` was to be replaced by it. The restored file is `kept`.
fn not_checked(what: &str, why: &str, old: &Path, kept: &Path) -> Failure {
    let why: String = why.chars().take(200).collect();
    Failure::new(
        exit::INTEGRITY,
        "restore-not-checked",
        format!(
            "{what}: azdrive cannot tell whether the database of the backup is whole ({why}). {} is as it was. The restored file is {}. It can be damaged, \
             or its program has a newer SQLite than azdrive ({}). Open it with that program. If it is whole, stop the program, move the old file away and give the new one its name",
            old.display(),
            kept.display(),
            sqlite::name()
        ),
    )
}

/// The backup came back as it was made, and the database in it is damaged. `left`: what is on the disk now.
pub(super) fn damaged(what: &str, why: &str, left: &str) -> Failure {
    let why: String = why.chars().take(200).collect();
    Failure::new(
        exit::INTEGRITY,
        "restore-not-whole",
        format!("{what}: the database of the backup fails PRAGMA integrity_check ({why}). {left}"),
    )
}

/// SQLite stopped the restore, or was stopped.
fn not_restored(what: &str, why: &sqlite::Problem) -> Failure {
    let (exit, code) = match why {
        sqlite::Problem::Refused(_) => (exit::REFUSED, DUMP_REFUSED),
        sqlite::Problem::Locked
        | sqlite::Problem::CannotOpen(_)
        | sqlite::Problem::Damaged(_)
        | sqlite::Problem::RowTooLong(_)
        | sqlite::Problem::TooLarge(_)
        | sqlite::Problem::TooLong(_)
        | sqlite::Problem::DiskFull(..)
        | sqlite::Problem::NotWhole
        | sqlite::Problem::Said(_)
        | sqlite::Problem::Stopped => (exit::TOOL_FAILED, "restore-failed"),
    };
    Failure::new(exit, code, format!("{what}: {why}. No file was made"))
}

/// How large the database of an SQLite dump of `bytes` may become, and how long that may take: the flags of
/// the user, or what fits the dump.
///
/// # Errors
///
/// A usage failure (64) for a flag that is no whole number, or that is given for another engine.
pub(super) fn sqlite_limits(cx: &Ctx<'_, '_>, what: &str, engine: &str, bytes: u64) -> Result<sqlite::Limits, Failure> {
    let given = |flag: &str| -> Result<Option<u64>, Failure> {
        let Some(text) = cx.parsed.value(flag) else {
            return Ok(None);
        };
        if engine != "sqlite" {
            return Err(Failure::usage(format!("{what}: --{flag} is for sqlite. The server of {engine} has limits of its own. Remove --{flag}")));
        }
        let number = text.parse::<u32>().ok().filter(|n| *n > 0);
        number.map(|n| Some(u64::from(n))).ok_or_else(|| Failure::usage(format!("{what}: --{flag} takes a whole number from 1")))
    };
    let mut limits = sqlite::Limits::for_a_dump_of(bytes);
    if let Some(gigabytes) = given("max-size")? {
        limits.size = gigabytes << 30;
    }
    if let Some(minutes) = given("max-minutes")? {
        limits.time = Duration::from_secs(minutes * 60);
    }
    Ok(limits)
}

/// A dump that ran into a file.
pub(super) struct Ran {
    got: Opened,
    /// What the check of the file said. The caller refuses a damaged one.
    pub health: sqlite::Health,
    /// What is left of the limits, for whoever reads the file next.
    pub allowance: sqlite::Allowance,
}

/// Runs the SQL of a backup into the empty file `file`, and asks SQLite whether the file is whole. `read`
/// writes the backup to what it is given. The caller gives the file its name when all of this went well.
pub(super) fn run_sql(
    file: &Path,
    limits: sqlite::Limits,
    what: &str,
    read: &mut dyn FnMut(&mut dyn Write) -> Result<Opened, OpsError>,
) -> Result<Ran, Failure> {
    let failed = |why: sqlite::Problem| not_restored(what, &why);
    let mut restore = sqlite::Restore::into_empty(file, sqlite::Allowance::of(limits, file)).map_err(failed)?;
    let got = read(&mut restore);
    // The write that failed has made the read fail: this is the reason.
    if let Some(why) = restore.problem() {
        return Err(failed(why));
    }
    let got = got.map_err(|e| from_ops(&e, what))?;
    let mut allowance = restore.finish().map_err(failed)?;
    let health = check_file(file, &mut allowance, what)?;
    Ok(Ran { got, health, allowance })
}

#[cfg(test)]
#[path = "restore_test.rs"]
mod restore_test;
