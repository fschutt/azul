//! `azdrive backup detect`: what database tools, services and containers this computer has, and for
//! each engine the exact `backup db` line and the `hook install` line that would back it up.
//!
//! It changes nothing and reads little: the search path for the dump tools, `systemctl list-units`
//! for running services, `docker ps` and `podman ps` for containers, one TCP connect to the default
//! port of each engine on 127.0.0.1 (200 ms, nothing sent), and with `--scan DIR` only the first
//! bytes of the files below DIR, to find SQLite files.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

use serde_json::{json, Value};

use azul_storage::names::escaped;

use super::{
    exit::Failure,
    pasted::{self, Way},
    platform::Account,
    proc::ProcSpec,
    Ctx,
};

/// How long a port has to answer.
pub const PORT_TIMEOUT: Duration = Duration::from_millis(200);
/// The most files `--scan` looks into.
pub const SCAN_FILES_MAX: usize = 200_000;
/// How deep `--scan` goes below its folder.
pub const SCAN_DEPTH_MAX: usize = 8;
/// The most SQLite files that are listed.
pub const SCAN_FOUND_MAX: usize = 200;

/// What is known of one engine, for finding it.
struct Engine {
    name: &'static str,
    /// The dump tools on the search path.
    tools: &'static [&'static str],
    /// The names (or the beginnings of the names) of its systemd services.
    services: &'static [&'static str],
    /// The names of its images, without registry, owner and tag.
    images: &'static [&'static str],
    /// The port it listens on.
    port: Option<u16>,
    /// The line to back it up, with the word to replace in capitals.
    backup: &'static str,
    /// What the capitalised word is, when there is one.
    placeholder: Option<(&'static str, &'static str)>,
}

static ENGINES: &[Engine] = &[
    Engine {
        name: "postgres",
        tools: &["pg_dump", "pg_dumpall"],
        services: &["postgresql", "postgres"],
        images: &["postgres", "postgresql", "postgis", "timescaledb"],
        port: Some(5432),
        backup: "backup db postgres DATABASE",
        placeholder: Some(("DATABASE", "the database to back up (psql -l lists them)")),
    },
    Engine {
        name: "mysql",
        tools: &["mysqldump"],
        services: &["mysql", "mysqld"],
        images: &["mysql", "percona-server"],
        port: Some(3306),
        backup: "backup db mysql DATABASE --user USER --password-file /etc/azdrive/db.pw",
        placeholder: Some(("DATABASE", "the database to back up; USER and the password file are those of a user who may read it")),
    },
    Engine {
        name: "mariadb",
        tools: &["mariadb-dump"],
        services: &["mariadb"],
        images: &["mariadb"],
        port: Some(3306),
        backup: "backup db mariadb DATABASE --user USER --password-file /etc/azdrive/db.pw",
        placeholder: Some(("DATABASE", "the database to back up; USER and the password file are those of a user who may read it")),
    },
    Engine {
        name: "sqlite",
        tools: &["sqlite3"],
        services: &[],
        images: &[],
        port: None,
        backup: "backup db sqlite FILE",
        placeholder: Some(("FILE", "the absolute path of the database file (azdrive backup detect --scan DIR finds them)")),
    },
    Engine {
        name: "mongodb",
        tools: &["mongodump"],
        services: &["mongod", "mongodb"],
        images: &["mongo", "mongodb", "mongodb-community-server"],
        port: Some(27017),
        backup: "backup db mongodb DATABASE",
        placeholder: Some(("DATABASE", "the database to back up; leave it out for every database")),
    },
    Engine {
        name: "redis",
        tools: &["redis-cli", "valkey-cli"],
        services: &["redis", "valkey"],
        images: &["redis", "valkey", "redis-stack", "redis-stack-server"],
        port: Some(6379),
        backup: "backup db redis",
        placeholder: None,
    },
];

/// A container that runs a database image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Container {
    /// `docker` or `podman`.
    pub runtime: String,
    pub name: String,
    pub image: String,
    /// The port on this computer that the default port of the engine is published on.
    pub host_port: Option<u16>,
}

/// What was found for one engine.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub engine: &'static str,
    pub tools: Vec<PathBuf>,
    pub services: Vec<String>,
    pub containers: Vec<Container>,
    pub port: Option<u16>,
}

impl Found {
    fn any(&self) -> bool {
        !self.tools.is_empty() || !self.services.is_empty() || !self.containers.is_empty() || self.port.is_some()
    }
}

/// Whether a unit name is the service `prefix`: the same word, or the word followed by `@`, `-`, `_` or `.`
/// (`postgresql@16-main`, `redis-server`, `mongod.service`).
fn is_service(unit: &str, prefix: &str) -> bool {
    let name = unit.strip_suffix(".service").unwrap_or(unit);
    match name.strip_prefix(prefix) {
        Some("") => true,
        Some(rest) => rest.starts_with(['@', '-', '_', '.']),
        None => false,
    }
}

/// The names of the running services in the output of `systemctl list-units`.
#[must_use]
pub fn running_services(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let unit = words.next()?;
            let rest: Vec<&str> = words.collect();
            // UNIT LOAD ACTIVE SUB DESCRIPTION: a running service says "running" as its SUB.
            (unit.ends_with(".service") && rest.get(2) == Some(&"running")).then(|| unit.trim_end_matches(".service").to_string())
        })
        .collect()
}

/// The part of an image name that names the program: `registry.example/team/postgres:16` is `postgres`.
fn image_word(image: &str) -> &str {
    let last = image.rsplit('/').next().unwrap_or(image);
    last.split([':', '@']).next().unwrap_or(last)
}

/// The host port that publishes `container_port` in the `Ports` column of `docker ps`:
/// `0.0.0.0:5433->5432/tcp, :::5433->5432/tcp`.
#[must_use]
pub fn published_port(ports: &str, container_port: u16) -> Option<u16> {
    ports.split(',').find_map(|entry| {
        let (host, rest) = entry.trim().split_once("->")?;
        let inside: u16 = rest.split('/').next()?.parse().ok()?;
        if inside != container_port {
            return None;
        }
        host.rsplit(':').next()?.parse().ok()
    })
}

fn engine_of_image(image: &str) -> Option<&'static Engine> {
    let word = image_word(image);
    ENGINES.iter().find(|e| e.images.contains(&word))
}

fn list_containers(cx: &Ctx<'_, '_>, runtime: &str, notes: &mut Vec<String>) -> Vec<Container> {
    if cx.parts.runner.find(runtime).is_none() {
        return Vec::new();
    }
    let spec = ProcSpec::new(runtime, &["ps", "--format", "{{.Names}}\t{{.Image}}\t{{.Ports}}"]);
    let Ok(captured) = cx.parts.runner.capture(&spec) else {
        return Vec::new();
    };
    if !captured.exit.success() {
        let why = captured.exit.stderr_tail.trim();
        notes.push(format!("{runtime} is installed and did not answer `{runtime} ps`{}", if why.is_empty() { String::new() } else { format!(": {why}") }));
        return Vec::new();
    }
    String::from_utf8_lossy(&captured.stdout)
        .lines()
        .filter_map(|line| {
            let mut cells = line.split('\t');
            let name = cells.next()?.trim();
            let image = cells.next()?.trim();
            let ports = cells.next().unwrap_or("");
            let engine = engine_of_image(image)?;
            Some(Container {
                runtime: runtime.to_string(),
                name: name.to_string(),
                image: image.to_string(),
                host_port: engine.port.and_then(|p| published_port(ports, p)),
            })
        })
        .collect()
}

/// A file that starts like a SQLite database.
fn is_sqlite(path: &Path) -> bool {
    let mut head = [0u8; 16];
    fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok_and(|()| &head == b"SQLite format 3\0")
}

struct Scan {
    found: Vec<PathBuf>,
    visited: usize,
    capped: bool,
}

fn scan_folder(root: &Path, logical: &Path, depth: usize, scan: &mut Scan) {
    if depth > SCAN_DEPTH_MAX || scan.capped {
        return;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name();
        let shown = logical.join(&name);
        if kind.is_dir() {
            let skip = matches!(name.to_str(), Some(".git" | "node_modules" | "proc" | "sys" | "target"));
            if !skip {
                scan_folder(&entry.path(), &shown, depth + 1, scan);
            }
        } else if kind.is_file() {
            scan.visited += 1;
            if scan.visited > SCAN_FILES_MAX || scan.found.len() >= SCAN_FOUND_MAX {
                scan.capped = true;
                return;
            }
            let big_enough = entry.metadata().is_ok_and(|m| m.len() >= 512);
            if big_enough && is_sqlite(&entry.path()) {
                scan.found.push(shown);
            }
        }
        if scan.capped {
            return;
        }
    }
}

/// The name for a job: letters, digits, `-` and `_`.
fn job_word(text: &str) -> String {
    let word: String = text
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '-' })
        .collect();
    word.trim_matches('-').to_string()
}

/// The job of each sqlite file, and the `--set` it needs (empty for one whose name is its own): two
/// files of one name would share a job and a set, and only one of them would be backed up.
fn sqlite_names(files: &[PathBuf]) -> Vec<(String, String)> {
    let word = |name: Option<&std::ffi::OsStr>| job_word(name.and_then(|s| s.to_str()).unwrap_or("db"));
    let stems: Vec<String> = files.iter().map(|f| word(f.file_stem())).collect();
    let alone = |stem: &String| stems.iter().filter(|s| *s == stem).count() < 2;
    let mut taken: Vec<String> = stems.iter().filter(|s| alone(s)).map(|s| format!("sqlite-{s}")).collect();
    files
        .iter()
        .zip(&stems)
        .map(|(file, stem)| {
            if alone(stem) {
                return (format!("sqlite-{stem}"), String::new());
            }
            let folder = word(file.parent().and_then(|p| p.file_name()));
            let base: String = format!("sqlite-{folder}-{stem}").chars().take(56).collect();
            let mut name = base.clone();
            let mut n = 2;
            while taken.contains(&name) {
                name = format!("{base}-{n}");
                n += 1;
            }
            taken.push(name.clone());
            (name.clone(), format!(" --set {name}"))
        })
        .collect()
}

fn gather(cx: &Ctx<'_, '_>, notes: &mut Vec<String>) -> Vec<Found> {
    let runner = &cx.parts.runner;
    let services_text = if runner.find("systemctl").is_some() {
        runner
            .capture(&ProcSpec::new(
                "systemctl",
                &["list-units", "--type=service", "--state=running", "--no-legend", "--plain", "--no-pager"],
            ))
            .ok()
            .filter(|c| c.exit.success())
            .map(|c| String::from_utf8_lossy(&c.stdout).to_string())
            .unwrap_or_default()
    } else {
        String::new()
    };
    let running = running_services(&services_text);
    let mut containers = list_containers(cx, "docker", notes);
    containers.extend(list_containers(cx, "podman", notes));
    let mut found: Vec<Found> = ENGINES
        .iter()
        .map(|engine| Found {
            engine: engine.name,
            tools: engine.tools.iter().filter_map(|t| runner.find(t)).collect(),
            services: running
                .iter()
                .filter(|unit| engine.services.iter().any(|p| is_service(unit, p)))
                .cloned()
                .collect(),
            containers: containers
                .iter()
                .filter(|c| engine_of_image(&c.image).is_some_and(|e| e.name == engine.name))
                .cloned()
                .collect(),
            port: None,
        })
        .collect();
    // One connect per port. mysql and mariadb share 3306: it belongs to the one that has a tool, a
    // service or a container, and to mysql when neither has.
    let mut probed: Vec<(u16, bool)> = Vec::new();
    for engine in ENGINES {
        let Some(port) = engine.port else {
            continue;
        };
        if probed.iter().all(|(p, _)| *p != port) {
            probed.push((port, cx.parts.net.tcp_open("127.0.0.1", port, PORT_TIMEOUT)));
        }
    }
    for (port, open) in probed {
        if !open {
            continue;
        }
        let owners: Vec<usize> = ENGINES
            .iter()
            .enumerate()
            .filter(|(_, e)| e.port == Some(port))
            .map(|(i, _)| i)
            .collect();
        let owner = owners
            .iter()
            .copied()
            .find(|i| found.get(*i).is_some_and(|f| !f.tools.is_empty() || !f.services.is_empty() || !f.containers.is_empty()))
            .or_else(|| owners.first().copied());
        if let Some(f) = owner.and_then(|i| found.get_mut(i)) {
            f.port = Some(port);
        }
    }
    found
}

/// What `hook install` asks for when root types it: a job of the system says as whom it runs.
fn run_as(account: Account) -> &'static str {
    match account {
        Account::Root => " --run-as root",
        Account::User(_) | Account::WithoutNumber => "",
    }
}

/// The lines that back an engine up.
fn lines_for(engine: &Engine, found: &Found, account: Account) -> Vec<(String, String)> {
    let mut lines = Vec::new();
    let job = engine.placeholder.map_or_else(|| engine.name.to_string(), |(word, _)| format!("{}-{word}", engine.name));
    let system_user = (engine.name == "postgres" && !found.services.is_empty()).then_some("postgres");
    lines.push(("backup".to_string(), format!("azdrive {}", engine.backup)));
    let sudo = if system_user.is_some() { "sudo " } else { "" };
    let run_as = system_user.map_or_else(|| run_as(account).to_string(), |user| format!(" --run-as {user}"));
    lines.push((
        "schedule".to_string(),
        format!("{sudo}azdrive hook install {job}{run_as} --yes -- {} --keep-daily 7 --keep-weekly 4", engine.backup),
    ));
    lines
}

fn container_line(engine: &Engine, container: &Container) -> String {
    let name = if pasted::is_plain(&container.name) { container.name.as_str() } else { "CONTAINER" };
    match container.host_port {
        Some(port) => format!("azdrive {} --host 127.0.0.1 --port {port}", engine.backup),
        None => format!(
            "no port is published. Put azdrive in a sidecar: azdrive hook print JOB --compose-sidecar -- {} --host {} --set NAME",
            engine.backup, name
        ),
    }
}

/// How the sqlite file `file` is backed up: the two commands, or the job file for a name that a shell would read (S0041).
fn sqlite_lines(file: &str, job: &str, set: &str, account: Account) -> String {
    let shown = escaped(file);
    let run_as = run_as(account);
    match pasted::way_of(file) {
        Way::Line => format!(
            "  {file}\n    azdrive backup db sqlite {file}{set}\n    azdrive hook install {job}{run_as} --yes -- backup db sqlite {file}{set} --keep-daily 7\n"
        ),
        Way::JobFile => {
            let mut text = format!("  {shown}\n    a shell reads characters of this name, so write the file <config folder>/jobs/{job}.job, one argument per line:\n");
            for word in ["backup", "db", "sqlite", file].into_iter().chain(set.split_whitespace()).chain(["--keep-daily", "7"]) {
                text.push_str(&format!("      {word}\n"));
            }
            text.push_str(&format!("    azdrive hook install {job}{run_as} --yes\n"));
            text
        }
        Way::Rename => format!("  {shown}\n    this name has characters that no backup job can hold: rename the file\n"),
    }
}

/// `azdrive backup detect [--scan DIR]`
///
/// # Errors
///
/// A failure (74) only for an output that cannot be written.
pub fn run(cx: &mut Ctx<'_, '_>) -> Result<(), Failure> {
    if !cx.parsed.positionals.is_empty() {
        return Err(Failure::usage("backup detect takes no name. Add --scan DIR to look for SQLite files below a folder"));
    }
    let mut notes = Vec::new();
    let found = gather(cx, &mut notes);
    let mut sqlite_files: Vec<PathBuf> = Vec::new();
    if let Some(dir) = cx.parsed.value("scan") {
        let logical = PathBuf::from(dir);
        let mut scan = Scan {
            found: Vec::new(),
            visited: 0,
            capped: false,
        };
        scan_folder(&cx.parts.platform.physical(&logical), &logical, 0, &mut scan);
        sqlite_files = scan.found;
        if scan.capped {
            notes.push(format!(
                "the scan of {dir} stopped after {SCAN_FILES_MAX} files or {SCAN_FOUND_MAX} databases. Scan a smaller folder"
            ));
        }
    }
    let present: Vec<&Found> = found.iter().filter(|f| f.any()).collect();
    if cx.settings.json {
        let engines: Vec<Value> = present
            .iter()
            .filter_map(|f| {
                let engine = ENGINES.iter().find(|e| e.name == f.engine)?;
                Some(json!({
                    "engine": f.engine,
                    "tools": f.tools.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
                    "services": f.services,
                    "containers": f.containers.iter().map(|c| json!({ "runtime": c.runtime, "name": c.name, "image": c.image, "host_port": c.host_port })).collect::<Vec<_>>(),
                    "port": f.port,
                    "ready": !f.tools.is_empty(),
                    "backup": format!("azdrive {}", engine.backup),
                    "lines": lines_for(engine, f, cx.parts.platform.account).into_iter().map(|(k, v)| json!({ "kind": k, "line": v })).collect::<Vec<_>>(),
                }))
            })
            .collect();
        return cx.print_json(&json!({
            "ok": true,
            "command": "backup detect",
            "engines": engines,
            "sqlite_files": sqlite_files.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
            "notes": notes,
        }));
    }
    let mut text = String::from("azdrive backup detect: what this computer has. Nothing was changed.\n");
    if present.is_empty() {
        text.push_str("\nNo database tool, service or container was found. If your database is somewhere else, give the tool and the host to azdrive backup db, or use azdrive backup command.\n");
    }
    for f in present {
        let Some(engine) = ENGINES.iter().find(|e| e.name == f.engine) else {
            continue;
        };
        text.push_str(&format!("\n{}\n", f.engine));
        if !f.tools.is_empty() {
            let names: Vec<String> = f.tools.iter().map(|p| p.display().to_string()).collect();
            text.push_str(&format!("  tools      {}\n", names.join(", ")));
        } else {
            text.push_str(&format!("  tools      none of {} is on the search path. Install the client package of {}\n", engine.tools.join(", "), engine.name));
        }
        if !f.services.is_empty() {
            text.push_str(&format!("  service    {} (running)\n", f.services.join(", ")));
        }
        if let Some(port) = f.port {
            text.push_str(&format!("  port       {port} answers on 127.0.0.1\n"));
        }
        for c in &f.containers {
            text.push_str(&format!("  container  {} {}: image {}\n", c.runtime, escaped(&c.name), escaped(&c.image)));
            text.push_str(&format!("               {}\n", container_line(engine, c)));
        }
        if !f.tools.is_empty() {
            for (kind, line) in lines_for(engine, f, cx.parts.platform.account) {
                text.push_str(&format!("  {kind:<10} {line}\n"));
            }
            if let Some((word, what)) = engine.placeholder {
                text.push_str(&format!("  where      {word} is {what}\n"));
            }
        }
    }
    if cx.parsed.has("scan") {
        text.push_str(&format!("\nSQLite files below {}\n", cx.parsed.value("scan").unwrap_or("")));
        if sqlite_files.is_empty() {
            text.push_str("  none found\n");
        }
        for (file, (job, set)) in sqlite_files.iter().zip(sqlite_names(&sqlite_files)) {
            text.push_str(&sqlite_lines(&file.to_string_lossy(), &job, &set, cx.parts.platform.account));
        }
    }
    for note in &notes {
        text.push_str(&format!("\nnote: {note}\n"));
    }
    cx.print(&text)
}

#[cfg(test)]
#[path = "detect_test.rs"]
mod detect_test;
