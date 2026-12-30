//! `azdrive backup verify --restore-test`: the backup goes back for real, into something that is made
//! for the test and removed after it, and what came back is counted.
//!
//! | backup | where it goes | what is counted |
//! |---|---|---|
//! | postgres, mysql, mariadb | a new database `azdrive_test_...` on the server of the flags | tables and rows, every table read |
//! | mongodb | the same; an archive of several databases becomes several | collections and documents |
//! | sqlite | a file in the state folder, `PRAGMA integrity_check` | tables and rows |
//! | redis | a server of its own, on a socket in the state folder | databases and keys |
//! | dir | a folder in the state folder | files, each compared with its SHA-256 |
//!
//! No database that was there before is written to. What the test made is removed also when it fails.
//!
//! The SQL of a dump runs with the rights of the user of the test, and everyone who has the public key
//! can seal a dump. So the test asks the server first what that user reaches, and refuses one that
//! reaches more than scratch databases, unless the backup is trusted (`--trust-backup`).

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use azlin_drop::{handover::to_hex, DropSecret};
use azul_storage::{
    verbs::{stream::Checked, Control},
    Drive,
};

use super::{
    backup::{self, read_password, tool_missing, tool_version, WorkDir},
    dir_backup, dir_restore,
    exit::{self, from_ops, Failure},
    mongo_archive, perm,
    proc::{ProcSpec, CAPTURE_MAX},
    restore,
    restore_plan::{self, Count, RestoreOptions, RestorePlan, Sink, Target},
    sql_dump::{Mode, SqlLines},
    sqlite,
    timefmt, Ctx,
};

static WHAT: &str = "backup verify";
/// Every scratch database has a name that starts like this.
pub static SCRATCH: &str = "azdrive_test_";
/// How many tables one query names, and the next one counts.
const TABLES_AT_ONCE: usize = 100;
/// How often a redis server that was just started is asked, and how long between two questions.
const ASK_TIMES: u32 = 432_000;
const ASK_EVERY: Duration = Duration::from_millis(200);
/// A server that takes no connection for this many questions did not start.
const DEAD_AFTER: u32 = 50;
/// The longest path a socket can have on every system.
const SOCKET_PATH_MAX: usize = 100;

/// Whether what came back is whole.
#[derive(Debug, Default, PartialEq, Eq)]
pub enum Judged {
    /// The tool that put it back or the check of the file found no fault.
    #[default]
    Whole,
    /// SQLite had no answer, and this is why. The file can be damaged.
    NoAnswer(String),
}

/// What came back.
#[derive(Debug, Default)]
pub struct Proof {
    /// `tables`, `collections`, `databases` or `files`.
    pub things: &'static str,
    pub count: u64,
    /// `rows`, `documents`, `keys`; empty when only the things are counted.
    pub in_them: &'static str,
    pub rows: u64,
    /// The tool that put it back, with its version.
    pub tool: String,
    /// Events, views, foreign keys and the like of a mysql dump that the scratch copy goes without.
    pub left_out: u64,
    pub judged: Judged,
}

fn failed(code: &str, text: impl std::fmt::Display) -> Failure {
    Failure::new(exit::INTEGRITY, code, format!("{WHAT}: the restore test failed: {text}"))
}

/// `(tables, rows)` of a database that was just restored.
fn count(cx: &Ctx<'_, '_>, how: &Count) -> Result<(u64, u64), Failure> {
    let run = |spec: &ProcSpec| restore::run_probe(cx, spec, "The restored copy could not be read");
    match how {
        Count::None => Ok((0, 0)),
        Count::Print(spec) => {
            let out = String::from_utf8_lossy(&run(spec)?).to_string();
            let mut numbers = out.split_whitespace().map(str::parse::<u64>);
            match (numbers.next(), numbers.next()) {
                (Some(Ok(tables)), Some(Ok(rows))) => Ok((tables, rows)),
                _ => Err(failed("restore-not-read", format!("{} did not print two numbers", spec.program))),
            }
        }
        Count::Sql { ask, flag, tables } => {
            let query = |sql: &str| {
                let mut spec = ask.clone();
                spec.args.push(format!("{flag}{sql}"));
                run(&spec)
            };
            let (mut count, mut rows) = (0u64, 0u64);
            loop {
                let names = query(&format!("{tables} LIMIT {TABLES_AT_ONCE} OFFSET {count}"))?;
                if names.len() >= CAPTURE_MAX {
                    return Err(failed("restore-not-read", "the names of its tables are too long for this test"));
                }
                let names = String::from_utf8_lossy(&names).to_string();
                let names: Vec<&str> = names.lines().filter(|l| !l.is_empty()).collect();
                if names.is_empty() {
                    return Ok((count, rows));
                }
                if names.iter().any(|n| n.matches(['"', '`']).count() % 2 == 1) {
                    return Err(failed("restore-not-read", "a table has a line break in its name"));
                }
                let sum = names.iter().map(|n| format!("(SELECT COUNT(*) FROM {n})")).collect::<Vec<_>>().join(" + ");
                let out = String::from_utf8_lossy(&query(&format!("SELECT {sum}"))?).trim().to_string();
                rows += out.parse::<u64>().map_err(|_| failed("restore-not-read", format!("\"{}\" is no number of rows", out.escape_debug())))?;
                count += names.len() as u64;
                if names.len() < TABLES_AT_ONCE {
                    return Ok((count, rows));
                }
            }
        }
    }
}

struct Test<'a> {
    drive: &'a dyn Drive,
    /// The backup as it was a moment ago. Every read of the test goes through it.
    checked: &'a Checked,
    secret: &'a DropSecret,
}

fn options(cx: &Ctx<'_, '_>, engine: &str, kind: &str, target: &str, work: &Path) -> Result<RestoreOptions, Failure> {
    Ok(RestoreOptions {
        engine: engine.to_string(),
        kind: kind.to_string(),
        target: target.to_string(),
        overwrite: false,
        host: cx.parsed.value("host").map(str::to_string),
        port: backup::port_of(cx.parsed)?,
        user: cx.parsed.value("user").map(str::to_string),
        password: match cx.parsed.value("password-file") {
            Some(path) => Some(read_password(Path::new(path))?),
            None => None,
        },
        renames: Vec::new(),
        work_dir: work.to_path_buf(),
    })
}

/// What a restore into scratch databases made, for the count and for the way out.
#[derive(Default)]
struct Made {
    names: Vec<String>,
    /// The user may make no triggers and functions on this server.
    without_triggers: bool,
    expected: u64,
    left_out: u64,
}

fn fill(cx: &Ctx<'_, '_>, test: &Test<'_>, plan: &RestorePlan, base: &str, made: &mut Made) -> Result<(), Failure> {
    let Sink::Tool(spec) = &plan.sink else {
        return Err(Failure::new(exit::FAILED, "bad-plan", "a database is not restored by writing a file"));
    };
    let mut spec = spec.clone();
    if plan.engine == "postgres" {
        // The rights in the dump name roles that the server of the test need not have. A subscription
        // would start to copy from its source, and keep the scratch database from being dropped.
        spec.args.splice(0..0, ["--no-privileges", "--no-publications", "--no-subscriptions"].map(str::to_string));
    }
    let spec = &spec;
    let left = "The scratch database is removed";
    if !matches!(plan.engine.as_str(), "mysql" | "mariadb") {
        return restore::feed(cx, spec, WHAT, left, &mut |mut stdin| {
            test.checked.read(test.drive, &mut *stdin, test.secret, &Control::none()).map_err(|e| from_ops(&e, WHAT))
        })
        .map(|_| ());
    }
    // A dump of several databases brings its own names. Each gets a scratch name.
    restore::feed(cx, spec, WHAT, left, &mut |stdin| {
        let mut lines = SqlLines::new(stdin, Mode::Rename(base.to_string()));
        lines.without_triggers = made.without_triggers;
        let got = test.checked.read(test.drive, &mut lines, test.secret, &Control::none());
        let end = lines.finish();
        made.names.extend(lines.databases.iter().map(|(_, to)| to.clone()));
        made.expected = lines.tables;
        made.left_out = lines.left_out;
        if let Some(why) = lines.refused {
            return Err(Failure::new(exit::REFUSED, restore::DUMP_REFUSED, format!("{WHAT}: {why}")));
        }
        let got = got.map_err(|e| from_ops(&e, WHAT))?;
        end.map_err(|e| Failure::io(WHAT, &e))?;
        Ok(got)
    })
    .map(|_| ())
}

/// Refuses a user that reaches more than scratch databases.
fn check_reach(cx: &Ctx<'_, '_>, plan: &RestorePlan) -> Result<(), Failure> {
    let Some(found) = restore::reached(cx, plan, None)? else {
        return Ok(());
    };
    let make = if plan.engine == "postgres" {
        "CREATE ROLE tester LOGIN CREATEDB"
    } else {
        "GRANT ALL ON `azdrive\\_test\\_%`.* TO tester"
    };
    Err(Failure::new(
        exit::REFUSED,
        "user-reaches-more",
        format!(
            "{WHAT}: the SQL of a backup runs with the rights of the database user, and this one has {found}. Nothing was restored. \
Give the test a user of its own ({make}), or add --trust-backup if you trust the computer that made the backup"
        ),
    ))
}

fn database(cx: &mut Ctx<'_, '_>, test: &Test<'_>, engine: &str, kind: &str, base: &str, work: &mut WorkDir, now: u64) -> Result<Proof, Failure> {
    let mut o = options(cx, engine, kind, base, &work.path)?;
    let mut made = Made::default();
    if engine == "mongodb" {
        let found = restore::archive_head(test.drive, test.checked, test.secret, WHAT)?;
        let databases = mongo_archive::databases(&found);
        made.expected = mongo_archive::collections(&found, &databases);
        let one = databases.len() == 1;
        o.renames = databases
            .into_iter()
            .enumerate()
            .map(|(n, from)| (from, if one { base.to_string() } else { format!("{base}_{}", n + 1) }))
            .collect();
        if o.renames.is_empty() {
            return Err(failed("restore-empty", "the archive holds no database"));
        }
    }
    let plan = restore_plan::plan(&o, &*cx.parts.runner)?;
    let Target::Database { create, .. } = &plan.target else {
        return Err(Failure::new(exit::FAILED, "bad-plan", "a scratch database is on a server"));
    };
    work.make(now)?;
    for file in &plan.secret_files {
        perm::write_file(&file.path, &file.bytes, 0o600, true)?;
    }
    let tool = match &plan.probe {
        Some(probe) => tool_version(cx, probe)?,
        None => String::new(),
    };
    if !cx.parsed.has("trust-backup") {
        check_reach(cx, &plan)?;
        if let Some(ask) = restore_plan::guards_triggers(&plan) {
            made.without_triggers = String::from_utf8_lossy(&restore::run_probe(cx, &ask, "Nothing was restored")?).trim() == "1";
        }
    }
    if let Some(create) = create {
        restore::run_probe(cx, create, "Nothing was restored")?;
    }
    made.names.push(base.to_string());
    // From here on there is something to remove, whatever happens.
    let result = fill(cx, test, &plan, base, &mut made).and_then(|()| {
        let (mut tables, mut rows) = count(cx, &plan.count)?;
        for name in made.names.iter().skip(1) {
            o.target.clone_from(name);
            let more = count(cx, &restore_plan::plan(&o, &*cx.parts.runner)?.count)?;
            tables += more.0;
            rows += more.1;
        }
        Ok((tables, rows))
    });
    let mut left = Vec::new();
    for name in &made.names {
        o.target.clone_from(name);
        let gone = restore_plan::plan(&o, &*cx.parts.runner).and_then(|plan| match &plan.target {
            Target::Database { drop, .. } => restore::run_probe(cx, drop, "").map(|_| ()),
            Target::Path(_) => Ok(()),
        });
        if gone.is_err() {
            left.push(name.clone());
        }
    }
    if !left.is_empty() {
        let _ = writeln!(cx.io.stderr, "azdrive: warning: the scratch database {} could not be removed. Remove it by hand", left.join(", "));
    }
    let (tables, rows) = result?;
    if !left.is_empty() {
        return Err(Failure::new(exit::TOOL_FAILED, "scratch-left", format!("{WHAT}: the backup goes back, and the scratch database {} is still there", left.join(", "))));
    }
    if tables < made.expected {
        return Err(failed("restore-not-whole", format!("the backup holds {} tables and {tables} came back", made.expected)));
    }
    let mongo = engine == "mongodb";
    Ok(Proof {
        things: if mongo { "collections" } else { "tables" },
        count: tables,
        in_them: if mongo { "documents" } else { "rows" },
        rows,
        tool,
        left_out: made.left_out,
        judged: Judged::Whole,
    })
}

fn write_scratch(test: &Test<'_>, path: &Path) -> Result<(), Failure> {
    let mut part = perm::PartFile::create(path, 0o600, false)?;
    test.checked.read(test.drive, part.writer(), test.secret, &Control::none()).map_err(|e| from_ops(&e, WHAT))?;
    part.commit()
}

/// What the check of the scratch copy means for the test.
///
/// # Errors
///
/// For a damaged file.
fn judged(health: sqlite::Health) -> Result<Judged, Failure> {
    match health {
        sqlite::Health::Whole | sqlite::Health::RowsBreakRules(_) => Ok(Judged::Whole),
        sqlite::Health::CannotTell(why) => Ok(Judged::NoAnswer(super::plain(why.trim()).chars().take(200).collect())),
        sqlite::Health::Damaged(why) => Err(restore::damaged(WHAT, &why, "The copy of this test is removed")),
    }
}

fn sqlite_file(cx: &Ctx<'_, '_>, test: &Test<'_>, kind: &str, limits: sqlite::Limits, work: &Path) -> Result<Proof, Failure> {
    let path = work.join("scratch.db");
    let plan = restore_plan::plan(&options(cx, "sqlite", kind, &path.display().to_string(), work)?, &*cx.parts.runner)?;
    let (mut allowance, health) = match &plan.sink {
        Sink::File => {
            write_scratch(test, &path)?;
            let mut allowance = sqlite::Allowance::of(limits, &path);
            let health = restore::check_file(&path, &mut allowance, WHAT)?;
            (allowance, health)
        }
        Sink::Sqlite => {
            perm::write_file(&path, b"", 0o600, true)?;
            let ran = restore::run_sql(&path, limits, WHAT, &mut |out| test.checked.read(test.drive, out, test.secret, &Control::none()))?;
            (ran.allowance, ran.health)
        }
        Sink::Tool(_) => return Err(Failure::new(exit::FAILED, "bad-plan", "no tool restores a sqlite file".to_string())),
    };
    let judged = judged(health)?;
    let (tables, rows) = sqlite::count(&path, &mut allowance).map_err(|why| failed("restore-not-read", why))?;
    Ok(Proof {
        things: "tables",
        count: tables,
        in_them: "rows",
        rows,
        tool: sqlite::name(),
        left_out: 0,
        judged,
    })
}

/// A folder that is removed at the end.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn redis(cx: &Ctx<'_, '_>, test: &Test<'_>, base: &str, work: &Path) -> Result<Proof, Failure> {
    let pair = [("redis-server", "redis-cli"), ("valkey-server", "valkey-cli")]
        .into_iter()
        .find(|(server, cli)| cx.parts.runner.find(server).is_some() && cx.parts.runner.find(cli).is_some());
    let Some((server, cli)) = pair else {
        return Err(Failure::new(
            exit::REFUSED,
            "tool-missing",
            format!("{WHAT}: a restore test of redis starts a server of its own, and redis-server or redis-cli is not on PATH"),
        ));
    };
    let mut folder = work.to_path_buf();
    let _short = if folder.join("redis.sock").as_os_str().len() > SOCKET_PATH_MAX {
        folder = std::env::temp_dir().join(base);
        perm::make_private_dir(&folder)?;
        Some(Scratch(folder.clone()))
    } else {
        None
    };
    write_scratch(test, &folder.join("dump.rdb"))?;
    let tool = tool_version(cx, &ProcSpec::new(server, &["--version"]))?;
    let text = |name: &str| folder.join(name).display().to_string();
    let (socket, log, dir) = (text("redis.sock"), text("redis.log"), folder.display().to_string());
    let spec = ProcSpec::new(
        server,
        &[
            "--port", "0", "--unixsocket", &socket, "--unixsocketperm", "700", "--dir", &dir, "--dbfilename", "dump.rdb", "--save", "", "--appendonly",
            "no", "--daemonize", "no", "--logfile", &log,
        ],
    );
    // The server ends when this is dropped.
    let running = cx.parts.runner.start(&spec).map_err(|e| tool_missing(server, &e))?;
    let ask = |words: &[&str]| -> Result<String, Failure> {
        let mut args = vec!["-s", socket.as_str()];
        args.extend_from_slice(words);
        let out = cx.parts.runner.capture(&ProcSpec::new(cli, &args)).map_err(|e| tool_missing(cli, &e))?;
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    };
    let mut up = false;
    let mut silent = 0;
    for _ in 0..ASK_TIMES {
        let answer = ask(&["PING"])?;
        if answer.trim() == "PONG" {
            up = true;
            break;
        }
        // While it reads the file it answers LOADING. No answer at all: it is not there (yet).
        silent = if answer.contains("LOADING") { 0 } else { silent + 1 };
        if silent > DEAD_AFTER {
            break;
        }
        std::thread::sleep(ASK_EVERY);
    }
    if !up {
        let said = std::fs::read_to_string(&log).unwrap_or_default();
        let last: Vec<&str> = said.lines().rev().take(3).collect();
        return Err(failed("restore-not-whole", format!("{server} does not start with the dump: {}", last.into_iter().rev().collect::<Vec<_>>().join(" / "))));
    }
    let info = ask(&["INFO", "keyspace"])?;
    drop(running);
    let keys: Vec<u64> = info
        .lines()
        .filter(|l| l.starts_with("db"))
        .filter_map(|l| l.split_once("keys=")?.1.split(',').next()?.trim().parse().ok())
        .collect();
    Ok(Proof {
        things: "databases",
        count: keys.len() as u64,
        in_them: "keys",
        rows: keys.iter().sum(),
        tool,
        left_out: 0,
        judged: Judged::Whole,
    })
}

/// Puts a backup back into something that is made for it, counts what came back, and removes it.
///
/// # Errors
///
/// 65 when the backup does not go back whole, or goes back with nothing in it; 2 for a tool that is
/// not installed; 10 for a tool that failed; 64 for a backup of a command, which only its owner can
/// put back.
pub(super) fn run(cx: &mut Ctx<'_, '_>, drive: &dyn Drive, checked: &Checked, secret: &DropSecret) -> Result<Proof, Failure> {
    let test = Test { drive, checked, secret };
    let meta = &checked.opened().meta;
    let limits = restore::sqlite_limits(cx, WHAT, &meta.engine, checked.opened().bytes)?;
    let now = cx.parts.clock.now();
    let mut random = [0u8; 4];
    cx.parts
        .entropy
        .fill(&mut random)
        .map_err(|_| Failure::new(exit::FAILED, "entropy", format!("{WHAT}: the random source of this computer did not answer")))?;
    let base = format!("{SCRATCH}{}_{}", timefmt::stamp(now).to_lowercase(), to_hex(&random));
    let mut work = WorkDir::new(&cx.settings.state_dir, now);
    let proof = match meta.engine.as_str() {
        "postgres" | "mysql" | "mariadb" | "mongodb" => database(cx, &test, &meta.engine, &meta.kind, &base, &mut work, now)?,
        "sqlite" => {
            work.make(now)?;
            sqlite_file(cx, &test, &meta.kind, limits, &work.path)?
        }
        "redis" => {
            work.make(now)?;
            redis(cx, &test, &base, &work.path)?
        }
        engine if engine == dir_backup::KIND => {
            work.make(now)?;
            let files = dir_restore::try_out(drive, checked, secret, &work.path.join("folder"), WHAT)?;
            return Ok(Proof {
                things: "files",
                count: files,
                tool: format!("azdrive {}", env!("CARGO_PKG_VERSION")),
                ..Proof::default()
            });
        }
        other => {
            return Err(Failure::usage(format!(
                "{WHAT}: a backup of \"{other}\" is the output of a command, and only you know what puts it back. Read it with azdrive get"
            )));
        }
    };
    if proof.count == 0 {
        return Err(failed("restore-empty", format!("it went back without an error, and there is not one of its {} in it. Is it the database you meant?", proof.things)));
    }
    Ok(proof)
}

#[cfg(test)]
#[path = "proof_test.rs"]
mod proof_test;
