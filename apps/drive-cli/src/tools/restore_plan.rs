//! How a database backup goes back: which tool takes the dump, how to ask whether the target is
//! there, how to make it. Everything here is pure, like [`super::engines`]: a test looks at the plan
//! without starting anything.
//!
//! The rule of every engine is that nothing is overwritten by accident. A target that is there is
//! refused unless the command was given its name in full (`--overwrite-confirm`); a restore never
//! writes to a database the user did not name with `--to`.

use std::path::{Path, PathBuf};

use super::{
    engines::{path_text, pgpass_escape, plain_name, port_text, quoted_ini, refuse, secret_file, SecretFile},
    exit::Failure,
    proc::{ProcSpec, Runner},
};

/// What the user asked for.
pub struct RestoreOptions {
    /// `postgres`, `mysql`, `mariadb`, `sqlite`, `redis`.
    pub engine: String,
    /// What the backup holds: `pgdump`, `sql`, `sqlite`, `rdb`.
    pub kind: String,
    /// A database name, or for sqlite and redis the path of the file to make.
    pub target: String,
    /// The target is there and the user typed its name in full: restore into it.
    pub overwrite: bool,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub user: Option<String>,
    /// The content of the password file, without its last line break.
    pub password: Option<zeroize::Zeroizing<String>>,
    /// A private folder for the password files of this run.
    pub work_dir: PathBuf,
}

/// Where the backup goes.
#[derive(Debug)]
pub enum Target {
    /// A database on a server. `exists` prints something when it is there; `create` makes it.
    Database { name: String, exists: ProcSpec, create: ProcSpec },
    /// A file that is there or is not.
    Path(PathBuf),
}

/// What takes the bytes.
#[derive(Debug)]
pub enum Sink {
    /// A tool that reads the dump on its standard input.
    Tool(ProcSpec),
    /// The bytes are the file.
    File,
}

/// How to run one restore.
pub struct RestorePlan {
    pub engine: String,
    pub target: Target,
    pub sink: Sink,
    pub secret_files: Vec<SecretFile>,
    /// A tool whose `--version` is asked, so the status says which one restored.
    pub probe: Option<ProcSpec>,
}

impl std::fmt::Debug for RestorePlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RestorePlan")
            .field("engine", &self.engine)
            .field("target", &self.target)
            .field("sink", &self.sink)
            .field("secret_files", &self.secret_files.iter().map(|s| &s.path).collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

/// A name of a database on a server: letters, digits, `_` and `$`, so that it can stand in a quoted
/// SQL name and in an argument without any escaping.
fn database_name(what: &str, value: &str, longest: usize) -> Result<(), Failure> {
    plain_name(what, value)?;
    let ok = value.chars().count() <= longest
        && value.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '$'))
        && !value.starts_with(|c: char| c.is_ascii_digit() || c == '$');
    if ok {
        Ok(())
    } else {
        Err(refuse(
            what,
            &format!("a database name here has letters, digits, _ and $, at most {longest}, and does not start with a digit or $"),
        ))
    }
}

fn not_a_dump(engine: &str, kind: &str, wanted: &[&str]) -> Failure {
    Failure::usage(format!(
        "restore db {engine}: this backup is a \"{kind}\" backup, and {engine} takes {}. \
To use it some other way, read it with: azdrive get BACKUP - --secret-file FILE",
        wanted.join(" or ")
    ))
}

fn connection(o: &RestoreOptions, user_flag: &str) -> Result<Vec<String>, Failure> {
    let mut args = Vec::new();
    if let Some(host) = &o.host {
        plain_name("--host", host)?;
        args.push(format!("--host={host}"));
    }
    if let Some(port) = port_text(o.port) {
        args.push(format!("--port={port}"));
    }
    if let Some(user) = &o.user {
        plain_name("--user", user)?;
        args.push(format!("{user_flag}={user}"));
    }
    Ok(args)
}

fn postgres(o: &RestoreOptions) -> Result<RestorePlan, Failure> {
    if o.kind != "pgdump" {
        return Err(not_a_dump("postgres", &o.kind, &["a pgdump backup (backup db postgres NAME)"]));
    }
    database_name("--to", &o.target, 63)?;
    let conn = connection(o, "--username")?;
    let mut secret_files = Vec::new();
    let mut env = Vec::new();
    if let Some(password) = &o.password {
        let line = format!(
            "*:*:*:{}:{}\n",
            o.user.as_deref().map_or_else(|| "*".to_string(), pgpass_escape),
            pgpass_escape(password)
        );
        let file = secret_file(&o.work_dir, "pgpass", line);
        env.push(("PGPASSFILE".to_string(), path_text(&file.path)));
        secret_files.push(file);
    }
    // The options, then the connection, then the words that are not options (createdb NAME).
    let with = |program: &str, mut args: Vec<String>, tail: &[String]| ProcSpec {
        program: program.to_string(),
        args: {
            args.extend(conn.iter().cloned());
            args.extend(tail.iter().cloned());
            args
        },
        env: env.clone(),
    };
    let exists = with(
        "psql",
        vec![
            "--no-password".to_string(),
            "--no-psqlrc".to_string(),
            "--tuples-only".to_string(),
            "--no-align".to_string(),
            "--dbname=postgres".to_string(),
            format!("--command=SELECT 1 FROM pg_database WHERE datname = '{}'", o.target),
        ],
        &[],
    );
    let create = with("createdb", vec!["--no-password".to_string()], std::slice::from_ref(&o.target));
    let mut restore = vec![
        "--no-owner".to_string(),
        "--exit-on-error".to_string(),
        "--no-password".to_string(),
        format!("--dbname={}", o.target),
    ];
    if o.overwrite {
        restore.push("--clean".to_string());
        restore.push("--if-exists".to_string());
    }
    Ok(RestorePlan {
        engine: "postgres".to_string(),
        target: Target::Database {
            name: o.target.clone(),
            exists,
            create,
        },
        sink: Sink::Tool(with("pg_restore", restore, &[])),
        secret_files,
        probe: Some(ProcSpec::new("pg_restore", &["--version"])),
    })
}

fn mysql_like(o: &RestoreOptions, runner: &dyn Runner) -> Result<RestorePlan, Failure> {
    let engine = if o.engine == "mariadb" { "mariadb" } else { "mysql" };
    if o.kind != "sql" {
        return Err(not_a_dump(engine, &o.kind, &["an sql backup (backup db mysql NAME)"]));
    }
    database_name("--to", &o.target, 64)?;
    let program = if engine == "mariadb" && runner.find("mariadb").is_some() { "mariadb" } else { "mysql" };
    let mut secret_files = Vec::new();
    let mut args = Vec::new();
    if let Some(password) = &o.password {
        let file = secret_file(&o.work_dir, "client.cnf", format!("[client]\npassword={}\n", quoted_ini(password)));
        // It must be the first argument for the tool to take it.
        args.push(format!("--defaults-extra-file={}", path_text(&file.path)));
        secret_files.push(file);
    }
    args.extend(connection(o, "--user")?);
    let with = |extra: Vec<String>| {
        let mut all = args.clone();
        all.extend(extra);
        ProcSpec {
            program: program.to_string(),
            args: all,
            env: Vec::new(),
        }
    };
    let exists = with(vec![
        "--batch".to_string(),
        "--skip-column-names".to_string(),
        format!("--execute=SELECT SCHEMA_NAME FROM information_schema.SCHEMATA WHERE SCHEMA_NAME = '{}'", o.target),
    ]);
    let create = with(vec![format!("--execute=CREATE DATABASE `{}`", o.target)]);
    // --one-database: the statements of a dump of every database that belong to another database
    // are skipped, so a restore into NAME never writes into the databases the dump came from.
    let restore = with(vec!["--batch".to_string(), "--one-database".to_string(), o.target.clone()]);
    Ok(RestorePlan {
        engine: engine.to_string(),
        target: Target::Database {
            name: o.target.clone(),
            exists,
            create,
        },
        sink: Sink::Tool(restore),
        secret_files,
        probe: Some(ProcSpec::new(program, &["--version"])),
    })
}

fn file_target(what: &str, target: &str) -> Result<PathBuf, Failure> {
    if target.is_empty() || target.starts_with('-') || target.chars().any(char::is_control) {
        return Err(refuse(what, "a path that does not start with a dash and holds no control character"));
    }
    let path = Path::new(target);
    if path.is_dir() || target.ends_with('/') {
        return Err(refuse(what, "that is a folder. Give the path of the file to make"));
    }
    Ok(path.to_path_buf())
}

fn sqlite(o: &RestoreOptions) -> Result<RestorePlan, Failure> {
    let path = file_target("--to (a sqlite file)", &o.target)?;
    match o.kind.as_str() {
        "sqlite" => Ok(RestorePlan {
            engine: "sqlite".to_string(),
            target: Target::Path(path),
            sink: Sink::File,
            secret_files: Vec::new(),
            probe: None,
        }),
        "sql" => {
            if o.overwrite {
                return Err(refuse(
                    "--overwrite-confirm",
                    "SQL text is restored into a new file only. Take the old file away first, or restore to another path",
                ));
            }
            Ok(RestorePlan {
                engine: "sqlite".to_string(),
                target: Target::Path(path.clone()),
                sink: Sink::Tool(ProcSpec {
                    program: "sqlite3".to_string(),
                    args: vec!["-bail".to_string(), path_text(&path)],
                    env: Vec::new(),
                }),
                secret_files: Vec::new(),
                probe: Some(ProcSpec::new("sqlite3", &["--version"])),
            })
        }
        other => Err(not_a_dump("sqlite", other, &["a sqlite backup", "an sql backup (backup db sqlite FILE --method dump)"])),
    }
}

fn redis(o: &RestoreOptions) -> Result<RestorePlan, Failure> {
    if o.kind != "rdb" {
        return Err(not_a_dump("redis", &o.kind, &["an rdb backup (backup db redis)"]));
    }
    Ok(RestorePlan {
        engine: "redis".to_string(),
        target: Target::Path(file_target("--to (the dump.rdb file to make)", &o.target)?),
        sink: Sink::File,
        secret_files: Vec::new(),
        probe: None,
    })
}

/// The plan for the options.
///
/// # Errors
///
/// A usage failure (64) for an engine without a restore in this version, a kind of backup the engine
/// does not take, a target that is not a name or a path, or a password on a command line.
pub fn plan(options: &RestoreOptions, runner: &dyn Runner) -> Result<RestorePlan, Failure> {
    match options.engine.as_str() {
        "postgres" => postgres(options),
        "mysql" | "mariadb" => mysql_like(options, runner),
        "sqlite" => sqlite(options),
        "redis" => redis(options),
        "mongodb" => Err(Failure::usage(
            "restore db mongodb is not in this version. Read the backup with `azdrive get BACKUP - --secret-file FILE | mongorestore --archive`",
        )),
        other => Err(Failure::usage(format!("restore db: \"{other}\" is not an engine this version knows"))),
    }
}
