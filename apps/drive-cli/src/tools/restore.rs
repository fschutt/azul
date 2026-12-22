//! `azdrive restore db <engine> <backup> --to <target>`: opens a backup with the owner's secret key
//! and gives it to the restore tool of the engine.
//!
//! * The key is the owner's secret key, on the owner's machine. A backup host that holds only the
//!   public key cannot restore.
//! * The backup is checked first: every chunk opened and the trailer compared. Nothing reaches a
//!   database from an object that does not check out.
//! * Nothing is overwritten. A database or a file that is there is refused (73), unless the command
//!   is given its name in full as `--overwrite-confirm NAME`. A dump of SQL goes only into a new
//!   database or a new file.
//! * A database this command made is left as it is when the restore tool fails, and the message
//!   says so, because what a half restore leaves is the owner's to look at.

use std::fs;

use azul_storage::verbs::{stream::get_stream, verify::verify as verify_backup, Control};
use serde_json::json;

use super::{
    backup::{self, backup_to_restore, read_password, tool_missing, tool_version, WorkDir},
    engines,
    exit::{self, from_ops, Failure},
    keys, perm,
    proc::{ChildReader, ExitInfo, ProcSpec},
    restore_plan::{self, RestoreOptions, RestorePlan, Sink, Target},
    session, timefmt, Ctx,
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
fn steps_of(plan: &RestorePlan, exists: Option<bool>) -> Vec<String> {
    let mut steps = Vec::new();
    match &plan.target {
        Target::Database { exists: probe, create, .. } => {
            steps.push(argv_text(probe));
            if exists != Some(true) {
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

fn word_of(plan: &RestorePlan, target: &str) -> String {
    match &plan.target {
        Target::Database { .. } => format!("{} database {target}", plan.engine),
        Target::Path(_) => format!("{} file {target}", plan.engine),
    }
}

fn run_probe(cx: &Ctx<'_, '_>, spec: &ProcSpec, state: &str) -> Result<Vec<u8>, Failure> {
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
    let report = verify_backup(drive, &key, &secret, &Control::none()).map_err(|e| from_ops(&e, "restore db"))?;
    if !report.ok {
        if !cx.settings.json {
            for problem in &report.problems {
                let _ = writeln!(cx.io.stderr, "azdrive: restore db: {problem}");
            }
        }
        return Err(Failure::new(exit::INTEGRITY, exit::REPORTED, ""));
    }
    let made = report.meta.engine.as_str();
    let same = made == engine || (matches!(made, "mysql" | "mariadb") && matches!(engine, "mysql" | "mariadb"));
    if !same {
        return Err(Failure::usage(format!(
            "restore db {engine}: {} is a {made} backup, not a {engine} backup",
            session::shown(cx.settings, &key)
        )));
    }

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
        work_dir: work.path.clone(),
    };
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
    let tool = match &plan.probe {
        Some(probe) => tool_version(cx, probe)?,
        None => "azdrive".to_string(),
    };

    let got = match (&plan.target, &plan.sink) {
        (Target::Path(path), Sink::File) => {
            let mut part = perm::PartFile::create(path, 0o600, there)?;
            let got = get_stream(drive, &key, part.writer(), Some(&secret), false, &[], &Control::none())
                .map_err(|e| from_ops(&e, "restore db"))?;
            remove_empty(path)?;
            part.commit()?;
            got
        }
        (target_kind, Sink::Tool(spec)) => {
            if let Target::Database { create, .. } = target_kind {
                if !there {
                    run_probe(cx, create, "Nothing was restored")?;
                    created = true;
                }
            }
            let left = if created {
                format!("The {} that was made is left as it is. Look at it, then remove it", word_of(&plan, &target))
            } else {
                format!("The {} may be half restored", word_of(&plan, &target))
            };
            if let Target::Path(path) = target_kind {
                remove_empty(path)?;
            }
            feed(cx, drive, &key, &secret, spec, &left)?
        }
        (Target::Database { .. }, Sink::File) => {
            return Err(Failure::new(exit::FAILED, "bad-plan", "a database is not restored by writing a file".to_string()));
        }
    };
    let checked = integrity_check(cx, &plan, &target)?;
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
            "integrity_check": checked,
        }));
    }
    cx.note(&format!(
        "restore db: {} into {said} ({} from the backup of {} UTC by {}, with {tool})",
        session::shown(cx.settings, &report.path),
        timefmt::size(got.bytes),
        timefmt::utc(report.meta.created),
        report.meta.tool,
    ));
    if let Some(result) = checked {
        cx.note(&format!("restore db: PRAGMA integrity_check says {result}"));
    }
    Ok(())
}

/// The logs that lie beside a sqlite file and hold nothing: they go with the old database (our own
/// backup of a database nobody has open leaves such). A log with something in it belongs to the database
/// that was there. sqlite plays it into whatever file has the name now: the restored one would be the old
/// one again, and say it is whole.
fn leftovers(target: &std::path::Path) -> Result<Vec<std::path::PathBuf>, Failure> {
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
fn remove_empty(target: &std::path::Path) -> Result<(), Failure> {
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
    let steps = steps_of(plan, None);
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
        Sink::Tool(_) => {}
    }
    for step in steps {
        text.push_str(&format!("run        {step}\n"));
    }
    cx.print(&text)
}

/// Gives the backup to a tool on its standard input.
fn feed(
    cx: &Ctx<'_, '_>,
    drive: &dyn azul_storage::Drive,
    key: &str,
    secret: &azlin_drop::DropSecret,
    spec: &ProcSpec,
    left: &str,
) -> Result<azul_storage::verbs::stream::StreamGetReport, Failure> {
    let program = spec.program.clone();
    let mut child = cx.parts.runner.start_feeding(spec).map_err(|e| tool_missing(&program, &e))?;
    let mut stdin = child.take_stdin();
    let result = get_stream(drive, key, &mut *stdin, Some(secret), false, &[], &Control::none());
    // The input ends here, so a tool that reads to its end can end.
    drop(stdin);
    let exit_info = child.wait().map_err(|e| Failure::io(&program, &e))?;
    if !exit_info.success() {
        // A tool that ended early makes the write fail: its own words say why, the write's do not.
        return Err(restore_failed(&program, &exit_info, left));
    }
    result.map_err(|e| {
        let mut failure = from_ops(&e, "restore db");
        failure.message = format!("{}. {left}", failure.message);
        failure
    })
}

/// A restored sqlite file is asked whether it is whole, when `sqlite3` is installed.
fn integrity_check(cx: &Ctx<'_, '_>, plan: &RestorePlan, target: &str) -> Result<Option<String>, Failure> {
    if plan.engine != "sqlite" || cx.parts.runner.find("sqlite3").is_none() {
        return Ok(None);
    }
    let spec = ProcSpec::new("sqlite3", &["-list", "-noheader", target, "PRAGMA integrity_check"]);
    let captured = cx.parts.runner.capture(&spec).map_err(|e| tool_missing("sqlite3", &e))?;
    let said = String::from_utf8_lossy(&captured.stdout).trim().to_string();
    if captured.exit.success() && (said == "ok" || engines::only_rows_break_rules(&said)) {
        return Ok(Some(said));
    }
    if engines::schema_is_newer(&captured.exit.stderr_tail) {
        return Ok(Some("nothing: this sqlite3 is older than the schema of the database".to_string()));
    }
    Err(Failure::new(
        exit::INTEGRITY,
        "restore-not-whole",
        format!(
            "the restored file {target} fails PRAGMA integrity_check ({}). It is left in place for you to look at",
            if said.is_empty() { captured.exit.describe() } else { said.chars().take(200).collect() }
        ),
    ))
}

#[cfg(test)]
#[path = "restore_test.rs"]
mod restore_test;
