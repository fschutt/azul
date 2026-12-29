//! The database engines: what each dump tool is called, and how it is started. Everything here is
//! pure. [`plan`] turns the options into a program, its arguments, the files it needs and the
//! variables it reads, and a test looks at the plan without starting anything.
//!
//! Rules for every engine:
//!
//! * The tool is started. Nothing of a database is built into this program.
//! * A password is never an argument. It goes into a file of mode 0600 in a folder of mode 0700
//!   that the tool reads (`PGPASSFILE`, `--defaults-extra-file`, `--config`), or into a variable
//!   of the child only (`REDISCLI_AUTH`). The files are removed when the run ends.
//! * Names that reach a command line are checked: no leading `-`, no control character, nothing
//!   that is a URI with a password in it.

use std::path::{Path, PathBuf};

use zeroize::Zeroizing;

use super::{
    exit::{self, Failure},
    proc::{ProcSpec, Runner},
};

/// The longest name of a database, a host or a user that is accepted.
pub const NAME_CHARS_MAX: usize = 128;

/// How a sqlite database is backed up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// A consistent copy of the file made by sqlite itself (`.backup`).
    Backup,
    /// SQL text on standard output (`.dump`).
    Dump,
}

/// What the user asked for.
pub struct DbOptions {
    /// `postgres`, `mysql`, `mariadb`, `sqlite`, `mongodb`, `redis`.
    pub engine: String,
    /// The database; for sqlite the path of the file.
    pub database: Option<String>,
    pub all: bool,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub user: Option<String>,
    /// The content of the password file, without its last line break.
    pub password: Option<Zeroizing<String>>,
    pub method: Method,
    /// The arguments after `--`, handed to the dump tool as they are.
    pub extra: Vec<String>,
    /// A private folder for the files of this run.
    pub work_dir: PathBuf,
}

/// A file the tool reads, written before it starts and removed after.
pub struct SecretFile {
    pub path: PathBuf,
    pub bytes: Zeroizing<Vec<u8>>,
}

/// How to run one dump.
pub struct DumpPlan {
    pub engine: String,
    /// What the bytes are: `pgdump`, `sql`, `sqlite`, `archive`, `rdb`, or the word of a command.
    pub kind: String,
    pub spec: ProcSpec,
    pub secret_files: Vec<SecretFile>,
    /// A tool that writes a file, not standard output: the file it writes.
    pub output_file: Option<PathBuf>,
    /// Prints the version of the tool; `None` when there is nothing to ask.
    pub probe: Option<ProcSpec>,
    /// What a whole dump of the tool ends with, for a tool that ends well after a dump it broke off.
    pub ends_with: Option<&'static str>,
    /// Asked about the file the tool wrote: a whole one answers `ok` ([`super::backup`] says what
    /// becomes of another).
    pub check: Option<ProcSpec>,
}

impl std::fmt::Debug for DumpPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DumpPlan")
            .field("engine", &self.engine)
            .field("kind", &self.kind)
            .field("program", &self.spec.program)
            .field("args", &self.spec.args)
            .field("env_names", &self.spec.env.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>())
            .field("secret_files", &self.secret_files.iter().map(|s| &s.path).collect::<Vec<_>>())
            .field("output_file", &self.output_file)
            .finish_non_exhaustive()
    }
}

/// The names of the engines, with the words that mean the same.
pub static ENGINES: &[(&str, &[&str])] = &[
    ("postgres", &["postgresql", "pg"]),
    ("mysql", &[]),
    ("mariadb", &[]),
    ("sqlite", &["sqlite3"]),
    ("mongodb", &["mongo"]),
    ("redis", &[]),
];

/// The engine a word names.
#[must_use]
pub fn engine_of(word: &str) -> Option<&'static str> {
    let lower = word.to_ascii_lowercase();
    ENGINES
        .iter()
        .find(|(name, aliases)| *name == lower || aliases.contains(&lower.as_str()))
        .map(|(name, _)| *name)
}

/// The engines as a sentence: `postgres, mysql, ...`.
#[must_use]
pub fn engine_list() -> String {
    ENGINES.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", ")
}

pub(super) fn refuse(what: &str, why: &str) -> Failure {
    Failure::new(exit::USAGE, "bad-argument", format!("{what}: {why}"))
}

/// A name that goes into an argument: not empty, not long, no control character, no leading `-`,
/// no space, no `@` (a URI with a user and a password).
pub(super) fn plain_name(what: &str, value: &str) -> Result<(), Failure> {
    if value.is_empty() || value.chars().count() > NAME_CHARS_MAX {
        return Err(refuse(what, &format!("it is at most {NAME_CHARS_MAX} characters and not empty")));
    }
    if value.starts_with('-') {
        return Err(refuse(what, "it does not start with a dash"));
    }
    if value.chars().any(|c| c.is_control() || c.is_whitespace() || matches!(c, '@' | '\'' | '"' | '\\')) {
        return Err(refuse(what, "it holds a space, a quote, a backslash, an @ or a control character"));
    }
    Ok(())
}

/// Whether all that sqlite3's check of a file `said` is about rows that break a rule of their table (a
/// NULL where the table says NOT NULL by now): the file itself is whole.
#[must_use]
pub fn only_rows_break_rules(said: &str) -> bool {
    !said.is_empty()
        && said
            .lines()
            .all(|line| line.contains(" value in ") || line.starts_with("CHECK constraint failed in "))
}

/// Whether sqlite3's `error` about a "malformed database schema" is that it does not know the words of the
/// schema: the program of the database has a newer SQLite (a STRICT table). The file is whole, and this
/// sqlite3 cannot say so. A wrong root page or an index without its table is damage.
#[must_use]
pub fn schema_is_newer(error: &str) -> bool {
    error.contains("malformed database schema") && ["syntax error", "unknown table option"].iter().any(|why| error.contains(why))
}

/// Whether this `sqlite3 --version` has no `-safe`, which came with 3.37 (November 2021). With it the shell runs no program and
/// touches no other file, whatever stands in a dump or in a database that somebody else made.
#[must_use]
pub fn is_before_safe_mode(version: &str) -> bool {
    let mut numbers = version.split(['.', ' ']).map(str::parse::<u32>);
    matches!((numbers.next(), numbers.next()), (Some(Ok(major)), Some(Ok(minor))) if (major, minor) < (3, 37))
}

/// Whether `arg` is the short flag that carries a password for the tool of `engine`: `-pSECRET` of
/// mysqldump, `-p SECRET` of mongodump, `-a SECRET` of redis-cli (`-P` and pg_dump's `-p` are ports).
fn short_password(engine: &str, arg: &str) -> bool {
    // The short flags of the tool that take the rest of the word, or the next word, as their value.
    let with_value = match engine {
        "mysql" | "mariadb" => "hPuSTrw#",
        "mongodb" => "hudcqoj",
        "redis" => return arg == "-a" || arg == "--pass",
        _ => return false,
    };
    let Some(letters) = arg.strip_prefix('-').filter(|rest| !rest.starts_with('-')) else {
        return false;
    };
    // Several flags may share one dash: `-vpSECRET`.
    letters.chars().take_while(|c| !with_value.contains(*c)).any(|c| c == 'p')
}

/// Whether `arg` is `--password` or a beginning of it that mysql's tools take for it (`--passw=SECRET`).
fn long_password(lower: &str) -> bool {
    let name = lower.split('=').next().unwrap_or(lower);
    // A file with the password, or a command that prints it, is the right way (restic, borg).
    if matches!(name, "--password-file" | "--password-command") {
        return false;
    }
    lower.starts_with("--password") || (name.len() >= 4 && "--password".starts_with(name))
}

/// The engine whose dump tool `program` is: `backup command` may start one, too.
#[must_use]
pub fn engine_of_tool(program: &str) -> &'static str {
    match Path::new(program).file_stem().and_then(|s| s.to_str()).unwrap_or("") {
        "mysqldump" | "mariadb-dump" | "mysql" | "mariadb" | "mysqlpump" => "mysql",
        "mongodump" | "mongoexport" => "mongodb",
        "redis-cli" => "redis",
        "pg_dump" | "pg_dumpall" | "pg_basebackup" | "psql" => "postgres",
        _ => "",
    }
}

/// Whether a word of a command gives a variable of the environment a secret: `env PGPASSWORD=SECRET
/// pg_dump`. A value that is read when the job runs (`$(cat /etc/pw)`, `$PW`) and the name of a file are
/// none.
fn secret_in_a_variable(word: &str) -> bool {
    let Some((name, value)) = word.trim_start_matches(QUOTES).split_once('=') else {
        return false;
    };
    let value = value.trim_start_matches(QUOTES);
    let is_name = !name.is_empty() && name.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
    let names_a_place = ["_FILE", "_PATH", "_COMMAND", "_DIR", "_FD"].iter().any(|end| name.ends_with(end)) || value.starts_with(['/', '.']);
    let secret = name == "PASS"
        || ["PASSWORD", "PASSWD", "PASSPHRASE", "SECRET", "TOKEN"].iter().any(|part| name.contains(part))
        || ["_PWD", "_PASS", "_AUTH"].iter().any(|end| name.ends_with(end))
        // `B2_APPLICATION_KEY`, `AZURE_STORAGE_KEY`. The name of a key and a public one are none.
        || (name.ends_with("_KEY") && !["GPG_KEY", "SIGN_KEY", "PUBLIC_KEY"].iter().any(|end| name.ends_with(end)));
    is_name && secret && !names_a_place && !value.is_empty() && !value.starts_with(['$', '`'])
}

/// Whether the password in a word is read when the job runs: `-p"$MYSQL_ROOT_PASSWORD"`,
/// `--password=$(cat /etc/pw)`.
fn read_when_it_runs(word: &str) -> bool {
    let value = match word.split_once('=') {
        Some((_, value)) => value,
        None => word.split_once('p').map_or("", |(_, value)| value),
    };
    value.trim_start_matches(QUOTES).starts_with(['$', '`'])
}

/// What may stand around a word in the script of `sh -c`.
static QUOTES: [char; 5] = ['"', '\'', '(', '`', '{'];

/// The commands in the words of a command line, also those inside the script of `sh -c`, as words.
fn commands_in(words: &[String]) -> Vec<Vec<String>> {
    let mut all = vec![Vec::new()];
    for word in words {
        for (index, part) in word.split([';', '|', '&', '\n']).enumerate() {
            if index > 0 {
                all.push(Vec::new());
            }
            if let Some(last) = all.last_mut() {
                last.extend(part.split_whitespace().map(str::to_string));
            }
        }
    }
    all
}

/// The words of `backup command` for a new job must not carry a password, also not for a variable.
///
/// # Errors
///
/// A usage failure (64).
pub fn check_command(words: &[String]) -> Result<(), Failure> {
    check_extra(words.first().map_or("", |program| engine_of_tool(program)), words.get(1..).unwrap_or(&[]))?;
    for command in commands_in(words) {
        if command.iter().any(|word| secret_in_a_variable(word)) {
            return Err(password_refused());
        }
        // The dump tool may stand behind another program: `docker exec db mysqldump -pSECRET`. So may a
        // folder or a container of its name (`tar -C /var/lib/mysql -cpf -`): there the p of several
        // letters is another program's.
        for (at, word) in command.iter().enumerate() {
            let engine = engine_of_tool(word.trim_matches(QUOTES));
            if engine.is_empty() {
                continue;
            }
            let extra: Vec<String> = command
                .get(at + 1..)
                .unwrap_or(&[])
                .iter()
                .filter(|word| !read_when_it_runs(word))
                .filter(|word| at == 0 || word.starts_with("--") || word.starts_with("-p") || !short_password(engine, word) || engine == "redis")
                .cloned()
                .collect();
            check_extra(engine, &extra)?;
        }
    }
    Ok(())
}

fn password_refused() -> Failure {
    Failure::new(
        exit::USAGE,
        "password-on-command-line",
        "a password is never put on a command line. Give it to azdrive backup db with --password-file, or put the command into a script that only its user can read".to_string(),
    )
}

/// What a run refuses in the arguments after `--`, since the first version: a password in its plain
/// forms. A job that ran every night with another form goes on ([`check_extra`] tells them all, and the
/// run warns); a new job with one is refused.
fn check_run(extra: &[String]) -> Result<(), Failure> {
    for arg in extra {
        let lower = arg.to_ascii_lowercase();
        let uri = lower
            .split_once("://")
            .is_some_and(|(_, rest)| rest.split('/').next().unwrap_or("").split_once('@').is_some_and(|(auth, _)| auth.contains(':')));
        if lower.starts_with("--password") || lower.starts_with("--pass=") || arg == "-W" || uri {
            return Err(password_refused());
        }
        if arg.chars().any(char::is_control) {
            return Err(refuse("flags of the dump tool", "no control characters"));
        }
    }
    Ok(())
}

/// Arguments after `--` must not carry a password, in any form the tool of `engine` reads.
///
/// # Errors
///
/// A usage failure (64) that names the flag to use.
pub fn check_extra(engine: &str, extra: &[String]) -> Result<(), Failure> {
    for arg in extra {
        let lower = arg.to_ascii_lowercase();
        // In `redis://NAME@host` the name is a password.
        let uri_with_password = lower
            .split_once("://")
            .is_some_and(|(_, rest)| rest.split('/').next().unwrap_or("").rsplit_once('@').is_some_and(|(auth, _)| engine == "redis" || auth.contains(':')));
        // libpq takes `--dbname="host=db1 password=SECRET"`.
        let in_words = engine == "postgres" && lower.contains("password=");
        // pg_dump's -W asks for one, and nobody answers a job.
        let asks = engine == "postgres" && arg == "-W";
        if long_password(&lower) || asks || uri_with_password || in_words || short_password(engine, arg) {
            return Err(password_refused());
        }
        if arg.chars().any(char::is_control) {
            return Err(refuse("flags of the dump tool", "no control characters"));
        }
    }
    Ok(())
}

pub(super) fn port_text(port: Option<u16>) -> Option<String> {
    port.map(|p| p.to_string())
}

pub(super) fn secret_file(dir: &Path, name: &str, text: String) -> SecretFile {
    SecretFile {
        path: dir.join(name),
        bytes: Zeroizing::new(text.into_bytes()),
    }
}

pub(super) fn path_text(path: &Path) -> String {
    path.display().to_string()
}

pub(super) fn quoted_ini(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

pub(super) fn pgpass_escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace(':', "\\:")
}

fn base_plan(engine: &'static str, kind: &'static str, program: &str, args: Vec<String>) -> DumpPlan {
    DumpPlan {
        engine: engine.to_string(),
        kind: kind.to_string(),
        spec: ProcSpec {
            program: program.to_string(),
            args,
            env: Vec::new(),
        },
        secret_files: Vec::new(),
        output_file: None,
        probe: Some(ProcSpec::new(program, &["--version"])),
        ends_with: None,
        check: None,
    }
}

fn postgres(o: &DbOptions) -> Result<DumpPlan, Failure> {
    let mut plan;
    if o.all {
        plan = base_plan("postgres", "sql", "pg_dumpall", vec!["--no-password".to_string()]);
    } else {
        let database = o.database.as_deref().ok_or_else(|| {
            refuse("backup db postgres", "name the database, or give --all for every database")
        })?;
        plain_name("the database", database)?;
        plan = base_plan(
            "postgres",
            "pgdump",
            "pg_dump",
            vec!["--format=custom".to_string(), "--no-password".to_string()],
        );
        plan.spec.args.push(format!("--dbname={database}"));
    }
    if let Some(host) = &o.host {
        plain_name("--host", host)?;
        plan.spec.args.push(format!("--host={host}"));
    }
    if let Some(port) = port_text(o.port) {
        plan.spec.args.push(format!("--port={port}"));
    }
    if let Some(user) = &o.user {
        plain_name("--user", user)?;
        plan.spec.args.push(format!("--username={user}"));
    }
    if let Some(password) = &o.password {
        let line = format!(
            "*:*:*:{}:{}\n",
            o.user.as_deref().map_or_else(|| "*".to_string(), pgpass_escape),
            pgpass_escape(password)
        );
        let file = secret_file(&o.work_dir, "pgpass", line);
        plan.spec.env.push(("PGPASSFILE".to_string(), path_text(&file.path)));
        plan.secret_files.push(file);
    }
    plan.spec.args.extend(o.extra.iter().cloned());
    Ok(plan)
}

fn mysql_like(o: &DbOptions, runner: &dyn Runner) -> Result<DumpPlan, Failure> {
    let program = if o.engine == "mariadb" && runner.find("mariadb-dump").is_some() {
        "mariadb-dump"
    } else {
        "mysqldump"
    };
    let engine = if o.engine == "mariadb" { "mariadb" } else { "mysql" };
    let mut args = Vec::new();
    let mut secret_files = Vec::new();
    if let Some(password) = &o.password {
        let text = format!("[client]\npassword={}\n", quoted_ini(password));
        let file = secret_file(&o.work_dir, "client.cnf", text);
        // It must be the first argument for the tool to take it.
        args.push(format!("--defaults-extra-file={}", path_text(&file.path)));
        secret_files.push(file);
    }
    args.extend(
        ["--single-transaction", "--quick", "--routines", "--triggers", "--events", "--hex-blob"]
            .iter()
            .map(|a| (*a).to_string()),
    );
    if let Some(host) = &o.host {
        plain_name("--host", host)?;
        args.push(format!("--host={host}"));
    }
    if let Some(port) = port_text(o.port) {
        args.push(format!("--port={port}"));
    }
    if let Some(user) = &o.user {
        plain_name("--user", user)?;
        args.push(format!("--user={user}"));
    }
    args.extend(o.extra.iter().cloned());
    if o.all {
        args.push("--all-databases".to_string());
    } else {
        let database = o.database.as_deref().ok_or_else(|| {
            refuse(&format!("backup db {engine}"), "name the database, or give --all for every database")
        })?;
        plain_name("the database", database)?;
        args.push(database.to_string());
    }
    let mut plan = base_plan(engine, "sql", program, args);
    plan.secret_files = secret_files;
    Ok(plan)
}

fn sqlite(o: &DbOptions) -> Result<DumpPlan, Failure> {
    if o.all {
        return Err(refuse("backup db sqlite", "a sqlite database is one file. Give its path"));
    }
    if o.password.is_some() || o.host.is_some() || o.port.is_some() || o.user.is_some() {
        return Err(refuse("backup db sqlite", "a sqlite database has no host, port, user or password"));
    }
    let path = o
        .database
        .as_deref()
        .ok_or_else(|| refuse("backup db sqlite", "give the path of the database file"))?;
    if path.starts_with('-') || path.chars().any(char::is_control) {
        return Err(refuse("the database file", "it does not start with a dash and holds no control character"));
    }
    match o.method {
        Method::Dump => {
            let mut args: Vec<String> = ["-readonly", "-bail", path, ".timeout 30000", ".dump"]
                .iter()
                .map(|a| (*a).to_string())
                .collect();
            args.extend(o.extra.iter().cloned());
            let mut plan = base_plan("sqlite", "sql", "sqlite3", args);
            // A locked or a damaged database ends the text with ROLLBACK, and sqlite3 with 0. With
            // more commands after it, the text may end with anything.
            plan.ends_with = o.extra.is_empty().then_some("COMMIT;");
            Ok(plan)
        }
        Method::Backup => {
            let out = o.work_dir.join("sqlite.db");
            let text = path_text(&out);
            if text.contains('\'') || text.contains('\n') {
                return Err(refuse("the state folder", "its path holds a quote; set AZDRIVE_STATE_DIR to another folder"));
            }
            let mut args = vec![
                "-readonly".to_string(),
                "-bail".to_string(),
                path.to_string(),
                ".timeout 30000".to_string(),
                format!(".backup '{text}'"),
            ];
            args.extend(o.extra.iter().cloned());
            let mut plan = base_plan("sqlite", "sqlite", "sqlite3", args);
            // `.backup` copies the pages as they are, the damaged ones too, and ends with 0.
            // Not `-readonly`: the sqlite3 of a Mac opens no copy of a database in WAL mode so, and the
            // copy is this run's own file.
            plan.check = Some(ProcSpec::new("sqlite3", &["-list", "-noheader", &text, "PRAGMA quick_check"]));
            plan.output_file = Some(out);
            Ok(plan)
        }
    }
}

fn mongodb(o: &DbOptions) -> Result<DumpPlan, Failure> {
    let mut args = vec!["--archive".to_string()];
    let mut secret_files = Vec::new();
    if let Some(host) = &o.host {
        plain_name("--host", host)?;
        args.push(format!("--host={host}"));
    }
    if let Some(port) = port_text(o.port) {
        args.push(format!("--port={port}"));
    }
    if let Some(user) = &o.user {
        plain_name("--user", user)?;
        args.push(format!("--username={user}"));
    }
    if let Some(password) = &o.password {
        let file = secret_file(&o.work_dir, "mongo.yaml", format!("password: {}\n", quoted_ini(password)));
        args.push(format!("--config={}", path_text(&file.path)));
        secret_files.push(file);
    }
    if !o.all {
        if let Some(database) = &o.database {
            plain_name("the database", database)?;
            args.push(format!("--db={database}"));
        }
    }
    args.extend(o.extra.iter().cloned());
    let mut plan = base_plan("mongodb", "archive", "mongodump", args);
    plan.secret_files = secret_files;
    Ok(plan)
}

fn redis(o: &DbOptions) -> Result<DumpPlan, Failure> {
    if o.all || o.database.is_some() {
        return Err(refuse("backup db redis", "redis has no database to name. The dump is the whole server"));
    }
    let out = o.work_dir.join("dump.rdb");
    let text = path_text(&out);
    let mut args = Vec::new();
    if let Some(host) = &o.host {
        plain_name("--host", host)?;
        args.push("-h".to_string());
        args.push(host.clone());
    }
    if let Some(port) = port_text(o.port) {
        args.push("-p".to_string());
        args.push(port);
    }
    if let Some(user) = &o.user {
        plain_name("--user", user)?;
        args.push("--user".to_string());
        args.push(user.clone());
    }
    args.extend(o.extra.iter().cloned());
    args.push("--rdb".to_string());
    args.push(text);
    let mut plan = base_plan("redis", "rdb", "redis-cli", args);
    if let Some(password) = &o.password {
        plan.spec.env.push(("REDISCLI_AUTH".to_string(), password.to_string()));
    }
    plan.output_file = Some(out);
    Ok(plan)
}

/// The plan for the options.
///
/// # Errors
///
/// A usage failure (64) for an engine this version does not know, a missing database, a name that
/// is not safe on a command line, or a password in the arguments after `--`.
pub fn plan(options: &DbOptions, runner: &dyn Runner) -> Result<DumpPlan, Failure> {
    check_run(&options.extra)?;
    match options.engine.as_str() {
        "postgres" => postgres(options),
        "mysql" | "mariadb" => mysql_like(options, runner),
        "sqlite" => sqlite(options),
        "mongodb" => mongodb(options),
        "redis" => redis(options),
        other => Err(Failure::usage(format!(
            "backup db: \"{other}\" is not an engine this version knows. The engines are {}",
            engine_list()
        ))),
    }
}
