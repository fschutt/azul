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
    /// `postgres`, `mysql`, `mariadb`, `sqlite`, `mongodb`, `redis`.
    pub engine: String,
    /// What the backup holds: `pgdump`, `sql`, `sqlite`, `archive`, `rdb`.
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
    /// mongodb: the databases of the archive that go back, each with its new name.
    pub renames: Vec<(String, String)>,
    /// A private folder for the password files of this run.
    pub work_dir: PathBuf,
}

/// Where the backup goes.
#[derive(Debug)]
pub enum Target {
    /// A database on a server. `exists` prints something when it is there; `create` makes it (`None`
    /// where the restore tool does); `drop` takes it away, which only a restore test does.
    Database {
        name: String,
        exists: ProcSpec,
        create: Option<ProcSpec>,
        drop: Box<ProcSpec>,
    },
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

/// How to ask what else a user can reach on the server: a line for each database and each power that
/// is not a scratch copy of a restore test, nor the database `target` that a restore is for. The SQL of
/// a dump runs with the rights of that user. `None` for the engines whose backup holds no SQL that runs
/// on a server: sqlite and redis are files, and mongorestore writes to the names it is given only.
pub fn reach(plan: &RestorePlan, target: Option<&str>) -> Option<ProcSpec> {
    let Count::Sql { ask, flag, .. } = &plan.count else {
        return None;
    };
    // The name of a target is letters, digits, `_` and `$` ([`database_name`]).
    let sql = match plan.engine.as_str() {
        "postgres" => {
            let but = target.map_or_else(String::new, |name| format!(" AND datname <> '{name}'"));
            format!("{PG_REACH}{but}")
        }
        "mysql" | "mariadb" => {
            // `Shop` and `shop` are two databases, but for a server that writes all names small.
            let but = target.map_or_else(String::new, |name| {
                format!(
                    " AND IF(@@GLOBAL.lower_case_table_names = 0, CAST(SCHEMA_NAME AS BINARY) <> CAST('{name}' AS BINARY), LOWER(SCHEMA_NAME) <> LOWER('{name}'))"
                )
            });
            MYSQL_REACH.replace("{but}", &but)
        }
        _ => return None,
    };
    let mut spec = ask.clone();
    // Asked before the database is there.
    spec.args.retain(|a| !a.starts_with("--database=") && !a.starts_with("--dbname="));
    if plan.engine == "postgres" {
        spec.args.push("--dbname=postgres".to_string());
    }
    spec.args.push(format!("{flag}{sql}"));
    Some(spec)
}

/// How to ask a mysql server whether only a powerful user makes triggers and functions there: it
/// prints 1 for a server with a binary log that was not told to trust the others.
pub fn guards_triggers(plan: &RestorePlan) -> Option<ProcSpec> {
    let Count::Sql { ask, flag, .. } = &plan.count else {
        return None;
    };
    if !matches!(plan.engine.as_str(), "mysql" | "mariadb") {
        return None;
    }
    let mut spec = ask.clone();
    spec.args.retain(|a| !a.starts_with("--database="));
    spec.args.push(format!("{flag}SELECT @@GLOBAL.log_bin = 1 AND @@GLOBAL.log_bin_trust_function_creators = 0"));
    Some(spec)
}

/// How to ask a mysql server for the names of its collations, one on each line before a tab.
pub fn collations(plan: &RestorePlan) -> Option<ProcSpec> {
    let Count::Sql { ask, flag, .. } = &plan.count else {
        return None;
    };
    if !matches!(plan.engine.as_str(), "mysql" | "mariadb") {
        return None;
    }
    let mut spec = ask.clone();
    spec.args.retain(|a| !a.starts_with("--database="));
    spec.args.push(format!("{flag}SHOW COLLATION"));
    Some(spec)
}

/// How to ask a restored database what is in it.
#[derive(Clone, Debug)]
pub enum Count {
    /// A client that takes a query as its last argument, and the query for the names of the tables,
    /// quoted for the next query.
    Sql { ask: ProcSpec, flag: &'static str, tables: &'static str },
    /// A program that prints the number of tables and the number of rows.
    Print(ProcSpec),
    /// There is no way to ask.
    None,
}

/// How to run one restore.
pub struct RestorePlan {
    pub engine: String,
    pub target: Target,
    pub sink: Sink,
    pub secret_files: Vec<SecretFile>,
    /// A tool whose `--version` is asked, so the status says which one restored.
    pub probe: Option<ProcSpec>,
    pub count: Count,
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

static PG_TABLES: &str = "SELECT quote_ident(n.nspname) || '.' || quote_ident(c.relname) FROM pg_catalog.pg_class c \
JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace WHERE c.relkind = 'r' AND n.nspname <> 'information_schema' \
AND n.nspname !~ '^pg_' ORDER BY c.oid";
/// `MEMBER` counts what the user can take on with `SET ROLE` too: the SQL of a dump can say that.
static PG_REACH: &str = "SELECT 'the powers of a superuser' WHERE EXISTS (SELECT 1 FROM pg_catalog.pg_roles \
WHERE rolsuper AND pg_has_role(current_user, oid, 'MEMBER')) \
UNION ALL SELECT 'the power to make roles' WHERE EXISTS (SELECT 1 FROM pg_catalog.pg_roles \
WHERE rolcreaterole AND pg_has_role(current_user, oid, 'MEMBER')) \
UNION ALL SELECT 'the role ' || rolname FROM pg_catalog.pg_roles WHERE rolname IN ('pg_execute_server_program', \
'pg_read_server_files', 'pg_write_server_files', 'pg_signal_backend') AND pg_has_role(current_user, oid, 'MEMBER') \
UNION ALL SELECT 'the database ' || datname FROM pg_catalog.pg_database WHERE NOT datistemplate \
AND datname NOT LIKE 'azdrive\\_test\\_%' AND pg_has_role(current_user, datdba, 'MEMBER')";
/// The databases a user sees, its rights on the whole server (`FILE` writes files there, and shows no
/// database), and the roles it can take on. The roles stand in comments that only the servers read
/// that have the table: MySQL from 8.0.19, MariaDB from 10.0.5.
static MYSQL_REACH: &str = "SELECT CONCAT('the database ', SCHEMA_NAME) FROM information_schema.SCHEMATA \
WHERE LOWER(SCHEMA_NAME) NOT IN ('information_schema', 'performance_schema') AND SCHEMA_NAME NOT LIKE 'azdrive|_test|_%' ESCAPE '|'{but} \
UNION ALL SELECT CONCAT('the right ', PRIVILEGE_TYPE, ' on the whole server') FROM information_schema.USER_PRIVILEGES \
WHERE PRIVILEGE_TYPE <> 'USAGE' \
/*!80019 UNION ALL SELECT CONCAT('the role ', ROLE_NAME) FROM information_schema.APPLICABLE_ROLES */ \
/*M!100005 UNION ALL SELECT CONCAT('the role ', ROLE_NAME) FROM information_schema.APPLICABLE_ROLES */";
static MYSQL_TABLES: &str = "SELECT CONCAT('`', REPLACE(TABLE_NAME, '`', '``'), '`') FROM information_schema.TABLES \
WHERE TABLE_SCHEMA = DATABASE() AND TABLE_TYPE IN ('BASE TABLE', 'SYSTEM VERSIONED') ORDER BY TABLE_NAME";
static SQLITE_TABLES: &str = "SELECT '\"' || replace(name, '\"', '\"\"') || '\"' FROM sqlite_master \
WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name";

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
    let drop = with("dropdb", vec!["--no-password".to_string(), "--if-exists".to_string()], std::slice::from_ref(&o.target));
    let ask = with(
        "psql",
        vec![
            "--no-password".to_string(),
            "--no-psqlrc".to_string(),
            "--tuples-only".to_string(),
            "--no-align".to_string(),
            format!("--dbname={}", o.target),
        ],
        &[],
    );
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
            create: Some(create),
            drop: Box::new(drop),
        },
        sink: Sink::Tool(with("pg_restore", restore, &[])),
        secret_files,
        probe: Some(ProcSpec::new("pg_restore", &["--version"])),
        count: Count::Sql {
            ask,
            flag: "--command=",
            tables: PG_TABLES,
        },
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
    // The statement `LOAD DATA LOCAL INFILE '/home/me/backups.key' INTO TABLE t` is answered by the client: it reads the file with
    // the rights of the person who restores and sends it to the server. A dump can hold that line, and a server can ask for a file
    // in answer to any question. So every start of the client says no, whatever its version and its own settings say.
    args.push("--local-infile=0".to_string());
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
    let drop = with(vec![format!("--execute=DROP DATABASE IF EXISTS `{}`", o.target)]);
    let ask = with(vec!["--batch".to_string(), "--skip-column-names".to_string(), format!("--database={}", o.target)]);
    // --binary-mode: a line of the dump is never a command of the client. Without it `\!` in a dump
    // starts a shell on this computer. The statements of the other databases of a dump are taken out
    // by `sql_dump`: `--one-database` of the client does not work together with --binary-mode.
    // --comments: else the client takes the comments out of the routines it restores.
    let restore = with(vec!["--batch".to_string(), "--binary-mode".to_string(), "--comments".to_string(), o.target.clone()]);
    Ok(RestorePlan {
        engine: engine.to_string(),
        target: Target::Database {
            name: o.target.clone(),
            exists,
            create: Some(create),
            drop: Box::new(drop),
        },
        sink: Sink::Tool(restore),
        secret_files,
        probe: Some(ProcSpec::new(program, &["--version"])),
        count: Count::Sql {
            ask,
            flag: "--execute=",
            tables: MYSQL_TABLES,
        },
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
    let count = Count::Sql {
        // -safe here too: the file comes out of the backup, so its tables and views are the work of whoever made that.
        ask: ProcSpec::new("sqlite3", &["-readonly", "-safe", "-bail", &path_text(&path)]),
        flag: "",
        tables: SQLITE_TABLES,
    };
    match o.kind.as_str() {
        "sqlite" => Ok(RestorePlan {
            engine: "sqlite".to_string(),
            target: Target::Path(path),
            sink: Sink::File,
            secret_files: Vec::new(),
            probe: None,
            count,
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
                    // -safe: a line of the dump that is a command of the shell (`.shell`, `.open`) or
                    // attaches another file ends the restore. It needs sqlite3 3.37.
                    args: vec!["-safe".to_string(), "-bail".to_string(), path_text(&path)],
                    env: Vec::new(),
                }),
                secret_files: Vec::new(),
                probe: Some(ProcSpec::new("sqlite3", &["--version"])),
                count,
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
        count: Count::None,
    })
}

/// A name that stands in the patterns of mongorestore as it is.
fn mongo_name(what: &str, name: &str) -> Result<(), Failure> {
    let ok = !name.is_empty() && name.len() <= 63 && name.chars().all(|c| !c.is_control() && !c.is_whitespace() && !"/\\.\"$*<>:|?".contains(c));
    if ok {
        Ok(())
    } else {
        Err(refuse(what, "a name of a mongodb database is at most 63 bytes, with no space, dot, slash, quote or any of $ * < > : | ?"))
    }
}

fn percent(text: &str) -> String {
    text.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') { char::from(b).to_string() } else { format!("%{b:02X}") })
        .collect()
}

/// Where the server is, for the scripts of mongosh. It can hold the password, so it stands in a file
/// of mode 0600 and never on a command line.
fn mongo_uri(o: &RestoreOptions) -> String {
    let host = o.host.as_deref().unwrap_or("localhost");
    // An IPv6 address stands in brackets.
    let host = if host.contains(':') && !host.starts_with('[') { format!("[{host}]") } else { host.to_string() };
    let port = o.port.unwrap_or(27017);
    let login = o.user.as_deref().map_or_else(String::new, |user| match &o.password {
        Some(password) => format!("{}:{}@", percent(user), percent(password)),
        None => format!("{}@", percent(user)),
    });
    let source = if o.user.is_some() { "?authSource=admin" } else { "" };
    format!("mongodb://{login}{host}:{port}/{source}")
}

fn mongodb(o: &RestoreOptions) -> Result<RestorePlan, Failure> {
    if o.kind != "archive" {
        return Err(not_a_dump("mongodb", &o.kind, &["an archive backup (backup db mongodb NAME)"]));
    }
    mongo_name("--to", &o.target)?;
    if o.renames.is_empty() {
        return Err(refuse("restore db mongodb", "the archive holds no database"));
    }
    let mut secret_files = Vec::new();
    let mut args = vec!["--archive".to_string(), "--stopOnError".to_string()];
    args.extend(connection(o, "--username")?);
    if let Some(password) = &o.password {
        let file = secret_file(&o.work_dir, "mongo.yaml", format!("password: {}\n", quoted_ini(password)));
        args.push(format!("--config={}", path_text(&file.path)));
        secret_files.push(file);
    }
    if o.overwrite {
        args.push("--drop".to_string());
    }
    let mut names = Vec::new();
    for (from, to) in &o.renames {
        mongo_name("the name in the archive", from)?;
        mongo_name("--to", to)?;
        args.push(format!("--nsInclude={from}.*"));
        args.push(format!("--nsFrom={from}.*"));
        args.push(format!("--nsTo={to}.*"));
        names.push(serde_json::Value::from(to.as_str()));
    }
    let head = format!(
        "const c = new Mongo({});\nconst names = {};\n",
        serde_json::Value::from(mongo_uri(o)),
        serde_json::Value::from(names)
    );
    let mut script = |name: &str, body: &str| -> ProcSpec {
        let file = secret_file(&o.work_dir, name, format!("{head}{body}\n"));
        let spec = ProcSpec {
            program: "mongosh".to_string(),
            args: vec!["--nodb".to_string(), "--quiet".to_string(), "--norc".to_string(), path_text(&file.path)],
            env: Vec::new(),
        };
        secret_files.push(file);
        spec
    };
    let exists = script(
        "exists.js",
        "const there = c.getDB('admin').adminCommand({listDatabases: 1, nameOnly: true}).databases.map(d => d.name);\n\
names.filter(n => there.includes(n)).forEach(n => print(n));",
    );
    let drop = script("drop.js", "names.forEach(n => c.getDB(n).dropDatabase());");
    let count = script(
        "count.js",
        "let tables = 0, rows = 0;\n\
names.forEach(n => c.getDB(n).getCollectionInfos({type: 'collection'}).filter(i => !i.name.startsWith('system.')).forEach(i => {\n\
  tables += 1;\n  rows += c.getDB(n).getCollection(i.name).countDocuments({});\n}));\nprint(tables + ' ' + rows);",
    );
    Ok(RestorePlan {
        engine: "mongodb".to_string(),
        target: Target::Database {
            name: o.target.clone(),
            exists,
            create: None,
            drop: Box::new(drop),
        },
        sink: Sink::Tool(ProcSpec {
            program: "mongorestore".to_string(),
            args,
            env: Vec::new(),
        }),
        secret_files,
        probe: Some(ProcSpec::new("mongorestore", &["--version"])),
        count: Count::Print(count),
    })
}

/// The plan for the options.
///
/// # Errors
///
/// A usage failure (64) for an engine this version does not know, a kind of backup the engine does
/// not take, a target that is not a name or a path, or a password on a command line.
pub fn plan(options: &RestoreOptions, runner: &dyn Runner) -> Result<RestorePlan, Failure> {
    match options.engine.as_str() {
        "postgres" => postgres(options),
        "mysql" | "mariadb" => mysql_like(options, runner),
        "sqlite" => sqlite(options),
        "redis" => redis(options),
        "mongodb" => mongodb(options),
        other => Err(Failure::usage(format!("restore db: \"{other}\" is not an engine this version knows"))),
    }
}
