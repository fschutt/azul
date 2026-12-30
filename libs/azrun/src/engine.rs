//! The command line of an app: the engine, the package of the tools store, the folders it sees and the environment it gets.
//!
//! The line has the shape of the line azci starts a guest with: `wasmer run --cranelift --offline --net=RULES --volume HOST:GUEST ... --cwd DIR
//! --env K=V ... PACKAGE --entrypoint PROGRAM -- ARGS`. The rules say which connections the guest takes and opens ([`crate::ways`]); the unit of
//! the service has no network but the loopback besides. With `--offline` the engine fetches no package that a guest names, which would be a
//! connection past the rules. A secret is never a word of the line (a command line
//! can be read by every user of the machine): it is a file under `/run/secrets` of the guest, and the variables that hold one are in a file of
//! the run folder that only the user of the runner reads and the engine takes them from (`--env-file`).
//!
//! The tool `node` runs JavaScript in the V8 of the engine and gets `--experimental-napi` for it. That code is outside of the sandbox of
//! WebAssembly: the walls of the kernel ([`crate::walls`]) are what keeps it in, so it starts on no kernel without them. `node-quickjs` runs inside the sandbox and is slower.
//!
//! [`Engine::Direct`] runs the command of `[run]` as a program of the machine itself, with no sandbox. It exists for the tests of
//! this crate and for a person who tries a plan on a machine that has no engine; `azrun serve` accepts it only with
//! `--no-sandbox-for-tests`, and the service unit never passes it.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use azlin_sdt::sitemeta_run::{MountSource, Needs, Program};
use azlin_service_parent::guest;

use crate::{
    callers::Listens,
    compiled,
    host_panic::{new_tag, TAG_ENV},
    mounts::{self, make_private_dir, MountPath},
    plan::{expand, Plan},
    users::SiteUser,
    walls::{self, Walls},
    ways,
    words::Kept,
};

/// Which engine starts an app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Engine {
    /// Wasmer: `program` is the engine, `tools` the folder with the packages of the tools store (one file for each digest of
    /// `[run].runtime`, named by the hexadecimal digits), `compiler` is `cranelift`, `llvm` or `singlepass`.
    Wasmer { program: PathBuf, tools: PathBuf, compiler: String, cache: PathBuf, kept: Kept },
    /// A program of this machine, without a sandbox.
    Direct,
}

/// What the owner of the machine says about a system without walls that hold, for example a Linux without Landlock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Landlock {
    /// No app starts there.
    Needed,
    /// Apps start all the same (`azrun serve --without-walls`): every website of the machine is his own.
    GoWithout,
}

impl Landlock {
    /// What the owner has said, out of the walls of a runner that has begun. A sandbox of a server function goes without walls only where he agreed.
    pub(crate) const fn of(kept: Kept) -> Landlock {
        match kept {
            Kept::EngineAgreed => Landlock::GoWithout,
            Kept::NotAsked | Kept::EngineOnly | Kept::Files | Kept::FilesAndPorts | Kept::Profile => Landlock::Needed,
        }
    }
}

/// A process to start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// The user of the process.
    pub user: SiteUser,
    pub argv: Vec<String>,
    /// The whole environment of the process (no variable of the runner's own is passed on).
    pub env: Vec<(String, String)>,
    pub cwd: Option<PathBuf>,
    /// The tag of a host panic of the engine ([`crate::host_panic`]), also in `env` as [`TAG_ENV`] and never a word of `argv`.
    /// `None` for a process that is not the engine.
    pub panic_tag: Option<String>,
    /// What the process may touch of the machine; `None` for a program without a sandbox.
    pub walls: Option<Walls>,
}

/// The variables that tell an app where its database is: the address with the port, the name of the database, the user. The password is
/// the file `/run/secrets/AZL_DB_PASSWORD`, as every secret is. `AZL_CLIENT_JS` is the path of the script of the pages.
pub static DB_HOST_ENV: &str = "AZL_DB_HOST";
pub static DB_NAME_ENV: &str = "AZL_DB_NAME";
pub static DB_USER_ENV: &str = "AZL_DB_USER";
pub static DB_PASSWORD_ENV: &str = "AZL_DB_PASSWORD";
pub static CLIENT_JS_ENV: &str = "AZL_CLIENT_JS";
/// The folders that stay between the versions, as the app sees them, with a colon between two. What lies elsewhere is of the version, and the app cannot
/// write it.
pub static KEPT_FOLDERS_ENV: &str = "AZL_KEPT_FOLDERS";
/// The usual variables of the user, and the one of a URL with him: the file of the runner for PHP gives them the name of each request.
pub static USER_NAMES: [&str; 2] = ["DB_USER", "DB_USERNAME"];
pub static URL_NAME: &str = "DATABASE_URL";

/// Whether the engine of this machine is built without the N-API (`napi-v8`): it is for ARM on Linux.
const NO_NAPI: bool = cfg!(all(target_os = "linux", target_arch = "aarch64"));

/// What this system keeps an app to, as it is when the runner starts, and a line for the log where walls do not hold. `home` is the folder of the runner.
pub(crate) fn kept_here(asked: Landlock, home: &Path) -> (Kept, Option<String>) {
    let (kept, says) = System::HERE.keeps(home);
    (agreed(kept, asked), says)
}

/// `kept` after the choice of the owner: what he agreed to do without does not stop an app.
fn agreed(kept: Kept, asked: Landlock) -> Kept {
    match (kept, asked) {
        (Kept::EngineOnly, Landlock::GoWithout) => Kept::EngineAgreed,
        (kept, Landlock::Needed | Landlock::GoWithout) => kept,
    }
}

/// The systems, by what they have for the walls of an app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum System {
    Linux,
    Mac,
    Other,
}

impl System {
    pub(crate) const HERE: System = if cfg!(target_os = "linux") {
        System::Linux
    } else if cfg!(target_os = "macos") {
        System::Mac
    } else {
        System::Other
    };

    fn keeps(self, home: &Path) -> (Kept, Option<String>) {
        match self {
            System::Linux => match Kept::of_landlock(crate::sys::landlock_version()) {
                Kept::EngineOnly => (Kept::EngineOnly, Some(self.needs().to_string())),
                kept => (kept, None),
            },
            #[cfg(target_os = "macos")]
            System::Mac => match crate::walls_mac::Looker::ours().map_err(|error| format!("azrun does not find itself: {error}")).and_then(|looker| crate::walls_mac::prove(home, &looker)) {
                Ok(()) => (Kept::Profile, None),
                Err(why) => (Kept::EngineOnly, Some(why)),
            },
            #[cfg(not(target_os = "macos"))]
            System::Mac => (Kept::EngineOnly, Some(self.needs().to_string())),
            System::Other => {
                let _ = home;
                (Kept::EngineOnly, Some(self.needs().to_string()))
            }
        }
    }

    /// Whether a variable without a secret may stand on the line of an engine (`--env PORT=20007`), where a person who looks at the server finds it. On Linux
    /// the line of a process is a file in `/proc`, which an app cannot open. On a Mac every program of the user can ask for it, unless it is behind walls that
    /// hold ([`crate::walls_mac`]).
    const fn on_the_line(self) -> bool {
        match self {
            System::Linux => true,
            System::Mac | System::Other => false,
        }
    }

    /// What is missing where the system does not keep an app to its files.
    const fn needs(self) -> &'static str {
        match self {
            System::Linux => "it has no Landlock, which keeps a website out of the files of the others. It needs Linux 5.13 or newer with Landlock switched on",
            System::Mac => "the sandbox of macOS, which keeps a website out of the files of the others, did not hold when azrun tried it at its start, and the log of azrun says how",
            System::Other => "azrun has no walls for this system, which would keep a website out of the files of the others",
        }
    }

    /// Why no app starts there.
    pub(crate) fn refusal(self) -> String {
        format!("no app starts on this server: {}. On a machine whose websites are all your own: azrun serve --without-walls", self.needs())
    }
}

/// The walls that a process begins behind. On a Mac whose sandbox does not hold there are none, when the owner has agreed. On Linux the filter of the calls
/// stands also without Landlock.
fn begun_behind(kept: Kept, walls: Walls) -> Option<Walls> {
    match kept {
        Kept::EngineAgreed if System::HERE == System::Mac => None,
        Kept::NotAsked | Kept::EngineOnly | Kept::EngineAgreed | Kept::Files | Kept::FilesAndPorts | Kept::Profile => Some(walls),
    }
}

/// What the system keeps the apps of this engine to.
pub(crate) fn kept(engine: &Engine) -> Kept {
    match engine {
        Engine::Direct => Kept::NotAsked,
        Engine::Wasmer { kept, .. } => *kept,
    }
}

/// Whether an app may start where the kernel keeps it like this. The engine alone does not keep an app to its files: a package of the guest can name a
/// folder of the machine, with the secrets of the other sites in it.
///
/// # Errors
///
/// What the server needs.
pub(crate) fn may_start(kept: Kept) -> Result<(), NoLine> {
    match kept {
        Kept::NotAsked | Kept::EngineAgreed | Kept::Files | Kept::FilesAndPorts | Kept::Profile => Ok(()),
        Kept::EngineOnly => Err(System::HERE.refusal().into()),
    }
}

/// The folder that an app writes its compiled code to ([`crate::compiled`]): of its version alone, so nothing that it puts there is run by the next
/// one or by another site.
pub(crate) fn code_folder(run_dir: &Path) -> PathBuf {
    mounts::own(run_dir).join(CODE)
}

/// Its name in the folder that the app may write ([`mounts::own`]).
pub(crate) static CODE: &str = "code";

/// Takes that folder away. The app may have put a file or a link in its place: a link goes, and what it leads to stays.
///
/// # Errors
///
/// The error of the file system.
pub(crate) fn clear_code(run_dir: &Path, user: SiteUser) -> io::Result<()> {
    let _as = user.put_on()?;
    let own = code_folder(run_dir);
    let gone = match fs::remove_dir_all(&own) {
        Err(error) if error.kind() == io::ErrorKind::NotADirectory => fs::remove_file(&own),
        done => done,
    };
    match gone {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

/// The first words of a line: the engine, how it compiles, its rules for connections, and what the program needs of it.
fn first_words(program: &Path, compiler: &str, rules: &str, needs: Needs) -> Result<Vec<String>, NoLine> {
    let mut argv = vec![program.display().to_string(), "run".to_string(), format!("--{compiler}"), "--offline".to_string(), format!("--net={rules}")];
    match needs {
        Needs::Nothing => {}
        Needs::Napi if NO_NAPI => return Err("the tool node needs a part that the engine has on x86-64 only: take the tool node-quickjs on this server".into()),
        Needs::Napi => argv.push("--experimental-napi".to_string()),
    }
    Ok(argv)
}

/// The line of the process that compiles the package of `plan` into the folder for all sites, and that folder: its program says its version, and
/// nothing of the site is there but the name of the program. `None` for an app that brings its program itself, and for one without an engine.
pub(crate) fn compile_line(engine: &Engine, plan: &Plan, user: SiteUser) -> Option<(Line, PathBuf)> {
    let (Engine::Wasmer { program, tools, compiler, cache, kept }, Program::Package { sha256, .. }) = (engine, &plan.run.program) else { return None };
    let name = plan.run.command.first().filter(|name| name.starts_with(|first: char| first.is_ascii_alphanumeric()) && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte)))?;
    let (store, package) = (compiled::store(cache), package_file(tools, sha256));
    let mut argv = first_words(program, compiler, &ways::rules(None, &[]), plan.run.program.needs()).ok()?;
    argv.extend([package.display().to_string(), "--entrypoint".to_string(), name.clone(), "--".to_string(), "--version".to_string()]);
    let mut env = base_env(&store);
    env.push(("WASMER_CACHE_DIR".to_string(), store.display().to_string()));
    let walls = Walls { run: vec![program.clone()], read: vec![package], write: vec![store.clone()], bind: Vec::new(), connect: Vec::new() };
    Some((Line { user, argv, env, cwd: Some(store.clone()), panic_tag: None, walls: begun_behind(*kept, walls) }, store))
}

/// The package file of a runtime: `tools/HEX`.
#[must_use]
pub fn package_file(tools: &Path, sha256: &str) -> PathBuf {
    tools.join(sha256.strip_prefix("sha256-").unwrap_or(sha256))
}

/// Whether the text of an environment value uses a secret.
fn uses_secret(text: &str) -> bool {
    text.contains("${secret:")
}

/// Why there is no line that starts an app.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum NoLine {
    /// Another try comes to the same end.
    Wrong(String),
    /// The disk did not take the file of the variables: there may be room at the next try.
    Unwritten(String),
}

impl std::fmt::Display for NoLine {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NoLine::Wrong(why) | NoLine::Unwritten(why) => out.write_str(why),
        }
    }
}

impl From<String> for NoLine {
    fn from(why: String) -> NoLine {
        NoLine::Wrong(why)
    }
}

impl From<guest::NotGiven> for NoLine {
    fn from(why: guest::NotGiven) -> NoLine {
        match why {
            guest::NotGiven::Name(_) => NoLine::Wrong(why.to_string()),
            guest::NotGiven::Unwritten(..) => NoLine::Unwritten(why.to_string()),
        }
    }
}

impl From<&str> for NoLine {
    fn from(why: &str) -> NoLine {
        NoLine::Wrong(why.to_string())
    }
}

/// The line that starts `command` (the command of `[run]`, or of a job) for this plan. `listens` is `None` for a job. `secrets_dir` is
/// the folder with one 0400 file for each secret; `run_dir` is the folder of the running version ([`mounts::run_dir`]).
///
/// # Errors
///
/// A sentence for a placeholder that cannot be filled, a package that is not in the tools folder, a mount that is not usable, or a
/// system that gives no random bytes for the tag of the engine; [`NoLine::Unwritten`] when the disk takes no file.
pub fn line(engine: &Engine, plan: &Plan, mounts: &[MountPath], secrets_dir: &Path, run_dir: &Path, listens: Option<&Listens>, command: &[String]) -> Result<Line, NoLine> {
    let port = listens.map(|listens| listens.port);
    if command.is_empty() {
        return Err("the command is empty".into());
    }
    let mut words = Vec::new();
    for word in command {
        words.push(expand(word, &plan.host, port, &[])?);
    }
    // Plain variables go on the line as --env; the ones that hold a secret go into the file that the engine reads, with the ones that a line cannot hold.
    let mut plain: Vec<(String, String)> = Vec::new();
    let mut hidden: Vec<(String, String)> = Vec::new();
    for (name, value) in &plan.run.env {
        // A job has no port: a variable that holds the port of the server is left out of its environment.
        if port.is_none() && value.contains("${PORT}") {
            continue;
        }
        let filled = expand(value, &plan.host, port, &plan.secrets)?;
        if uses_secret(value) {
            hidden.push((name.clone(), filled));
        } else {
            plain.push((name.clone(), filled));
        }
    }
    if let Some(relay) = &plan.relay {
        let port = relay.port.ok_or("the port to the database is not open")?;
        database_names(&mut plain, &mut hidden, relay, port);
    }
    let kept: Vec<&str> = plan.run.mounts.iter().filter(|mount| matches!(mount.source, MountSource::Persist { version_scope: false, .. })).map(|mount| mount.guest.as_str()).collect();
    plain.retain(|(name, _)| name != KEPT_FOLDERS_ENV);
    hidden.retain(|(name, _)| name != KEPT_FOLDERS_ENV);
    if !kept.is_empty() {
        plain.push((KEPT_FOLDERS_ENV.to_string(), kept.join(":")));
    }
    if let Some(outside) = &plan.outside {
        crate::outside::names(&mut plain, &mut hidden, outside)?;
    }
    if crate::phpwire::has_guest_folder(engine) {
        // What is no PHP and uses OpenSSL finds the authorities here; a version that names a file of its own keeps it.
        if plan.outside.as_ref().is_some_and(|outside| outside.hosts.is_some()) && !plan.run.env.iter().any(|(name, _)| name == "SSL_CERT_FILE") {
            plain.push(("SSL_CERT_FILE".to_string(), format!("/run/secrets/{}", crate::outside::AUTHORITIES_FILE)));
        }
        words = crate::phpwire::with_prepend(crate::phpwire::tuned(words, plan, run_dir, port.is_some()), plan, secrets_dir);
    }
    match engine {
        Engine::Direct => {
            let mut env = base_env(run_dir);
            env.extend(plain);
            env.extend(hidden);
            Ok(Line { user: plan.user, argv: words, env, cwd: Some(plan.tree.clone()), panic_tag: None, walls: None })
        }
        Engine::Wasmer { program, tools, compiler, cache, kept } => {
            let mut argv = first_words(program, compiler, &ways::rules(listens, &ways::doors(plan)), plan.run.program.needs())?;
            for mount in mounts {
                argv.push("--volume".to_string());
                argv.push(format!("{}:{}", mount.host.display(), mount.guest));
            }
            argv.push("--volume".to_string());
            argv.push(format!("{}:/run/secrets", secrets_dir.display()));
            if port.is_some() && crate::phpwire::may_have_workers(plan) {
                argv.push("--volume".to_string());
                argv.push(format!("{}:{}", mounts::own(run_dir).join("sessions").display(), crate::phpwire::SESSIONS));
            }
            argv.push("--cwd".to_string());
            argv.push(plan.run.workdir.clone());
            let given = mounts::given(run_dir);
            plan.user.folder(&given).map_err(NoLine::Unwritten)?;
            if !System::HERE.on_the_line() {
                hidden.append(&mut plain);
            }
            let written = {
                let _as = plan.user.put_on().map_err(|error| NoLine::Unwritten(error.to_string()))?;
                guest::words(&plain, &hidden, &env_file(run_dir, port))
            };
            argv.extend(written?);
            match &plan.run.program {
                Program::Package { sha256, .. } => {
                    let file = package_file(tools, sha256);
                    if !file.is_file() {
                        return Err(format!("the runtime {} is not in the tools folder ({} is missing): the proxy fetches it at adopt time", sha256, file.display()).into());
                    }
                    argv.push(file.display().to_string());
                    argv.push("--entrypoint".to_string());
                    argv.push(words[0].clone());
                    argv.push("--".to_string());
                    argv.extend(words[1..].iter().cloned());
                }
                Program::Module(path) => {
                    let file = plan.tree.join(path.strip_prefix("files/").unwrap_or(path));
                    if !file.is_file() {
                        return Err(format!("the program {path} is not in the tree of the version").into());
                    }
                    argv.push(file.display().to_string());
                    argv.push("--".to_string());
                    argv.extend(words[1..].iter().cloned());
                }
            }
            let mut env = base_env(run_dir);
            let own = code_folder(run_dir);
            let made = plan.user.put_on().and_then(|_as| make_private_dir(&own));
            made.map_err(|error| NoLine::Unwritten(format!("{}: {error}", own.display())))?;
            env.push(("WASMER_CACHE_DIR".to_string(), own.display().to_string()));
            // a fresh tag for each process of the engine, in its own environment only: what the guest gets stands on the line and in the file
            let tag = new_tag()?;
            env.push((TAG_ENV.to_string(), tag.clone()));
            let mut walls = walls::of(program, tools, plan, mounts, run_dir, port);
            match &plan.run.program {
                Program::Package { .. } => walls.read.push(compiled::store(cache)),
                Program::Module(_) => {}
            }
            Ok(Line { user: plan.user, argv, env, cwd: Some(mounts::own(run_dir)), panic_tag: Some(tag), walls: begun_behind(*kept, walls) })
        }
    }
}

/// The files of [`env_file`]: the one of the server and the one of the jobs.
static ENV_FILES: [&str; 2] = ["env-server", "env-job"];

/// Takes the files with the secrets of an ended version away, and the code that it compiled; its next start makes them again.
pub fn forget(run_dir: &Path, user: SiteUser) {
    // drop: what stays here goes before the next start of this version
    let _ = clear_code(run_dir, user);
    let Ok(_as) = user.put_on() else { return };
    for name in ENV_FILES {
        // drop: a version without secrets has none of them, and one that stays is as closed as it was before
        let _ = std::fs::remove_file(mounts::given(run_dir).join(name));
    }
}

/// The file with the variables that the engine takes only from a file, for example those that hold a secret. The app may read it and not change it. The server
/// and a job have a file each: the variables with the port of the server are not in the one of a job.
fn env_file(run_dir: &Path, port: Option<u16>) -> PathBuf {
    mounts::given(run_dir).join(ENV_FILES[usize::from(port.is_none())])
}

/// Adds the names of the database that belong to the runner, and gives the usual ones of the version the values of the relay.
pub(crate) fn database_names(plain: &mut Vec<(String, String)>, hidden: &mut Vec<(String, String)>, relay: &crate::plan::RelayLink, port: u16) {
    // The names belong to the runner: a variable of the plan does not replace one.
    let own = [(DB_HOST_ENV, format!("127.0.0.1:{port}")), (DB_NAME_ENV, relay.database.clone()), (DB_USER_ENV, relay.user.clone())];
    plain.retain(|(name, _)| !name.starts_with("AZL_"));
    hidden.retain(|(name, _)| !name.starts_with("AZL_"));
    plain.extend(own.into_iter().chain(relay.client.clone().map(|path| (CLIENT_JS_ENV, path))).map(|(name, value)| (name.to_string(), value)));
    hidden.push((DB_PASSWORD_ENV.to_string(), relay.password.clone()));
    usual_names(plain, hidden, relay, port);
}

/// The variables with which software is told its database, where `[run.env]` of the version sets them: they get the values of the relay,
/// whatever the version says. A version that names none of them is left alone; the password comes with the secret of the proxy
/// (`${secret:DB_PASSWORD}`), which is the one of the relay for a site that has it.
fn usual_names(plain: &mut Vec<(String, String)>, hidden: &mut Vec<(String, String)>, relay: &crate::plan::RelayLink, port: u16) {
    let has_port = plain.iter().any(|(name, _)| name == "DB_PORT");
    for (name, value) in plain.iter_mut() {
        *value = match name.as_str() {
            "DB_HOST" if has_port => "127.0.0.1".to_string(),
            "DB_HOST" => format!("127.0.0.1:{port}"),
            "DB_PORT" => port.to_string(),
            "DB_NAME" | "DB_DATABASE" => relay.database.clone(),
            name if USER_NAMES.contains(&name) => relay.user.clone(),
            "DB_CONNECTION" => "mysql".to_string(),
            _ => continue,
        };
    }
    // The URL holds the password, so it is one of the hidden ones, wherever the version has it. Its options stay.
    let is_url = |(name, _): &(String, String)| name == URL_NAME;
    if let Some(old) = plain.iter().chain(hidden.iter()).find(|one| is_url(one)).map(|(_, value)| value.clone()) {
        plain.retain(|one| !is_url(one));
        hidden.retain(|one| !is_url(one));
        let options = old.split_once('?').map_or_else(String::new, |(_, options)| format!("?{options}"));
        let name: String = relay.database.bytes().map(|byte| if byte.is_ascii_alphanumeric() || b"-_".contains(&byte) { char::from(byte).to_string() } else { format!("%{byte:02X}") }).collect();
        hidden.push((URL_NAME.to_string(), format!("mysql://{}:{}@127.0.0.1:{port}/{name}{options}", relay.user, relay.password)));
    }
}

/// The environment every process gets: a path, a home and a temporary folder inside the folder that it may write, and the clock set to UTC.
fn base_env(run_dir: &Path) -> Vec<(String, String)> {
    let own = mounts::own(run_dir);
    vec![
        ("PATH".to_string(), "/usr/local/bin:/usr/bin:/bin".to_string()),
        ("HOME".to_string(), own.display().to_string()),
        ("TMPDIR".to_string(), own.join("tmp").display().to_string()),
        ("LANG".to_string(), "C.UTF-8".to_string()),
        (azlin_service_parent::GUEST_ZONE.0.to_string(), azlin_service_parent::GUEST_ZONE.1.to_string()),
    ]
}

#[cfg(test)]
#[path = "engine_test.rs"]
mod tests;
