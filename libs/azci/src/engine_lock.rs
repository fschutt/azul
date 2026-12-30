//! The lock around the WebAssembly engine (Wasmer) that runs the steps of a job.
//!
//! WebAssembly is a sandbox of its own: a step sees only the folders that the engine gives it. If the engine itself has a bug and a step breaks out of
//! it, the step would run as the user of azci and could read `node.key`, `ci.toml` and the folders of all other jobs. The lock closes that second way:
//! the operating system holds the engine process to the files and connections of its own job.
//!
//! Every start of the engine has the lock: a step, the warm-up, a compile, the packing of a tool, and `node`, whose JavaScript runs in V8 beside the
//! WebAssembly sandbox. [`crate::engine::Runtime::command`] takes a [`Reach`], the list of what this start needs, for example:
//!
//! ```text
//! read:  the packages of the tools, the compiled modules that all jobs share
//! write: the work folder of the job, its own cache folder
//! net:   127.0.0.1:41873, the proxy ("door") that lets the job reach the hosts of its azci.json
//! ```
//!
//! # Linux
//!
//! azci needs no root for it and makes no namespace. The engine process gets:
//!
//! - **An empty environment.** Each variable is set here or by the caller. A token in the environment of the azci service stays there.
//! - **`PR_SET_NO_NEW_PRIVS`**, so a setuid program such as `sudo` gives it no rights, and only the open files 0, 1 and 2.
//! - **File rules (Landlock).** It reads the system libraries and what `read` lists, writes what `write` lists, and can execute two files of the disk: the
//!   engine, and the loader that the system starts in front of it. Opening `node.key` ends with `EACCES`. Each folder is opened once: azci looks where the
//!   open folder really lies, refuses one that leads to its keys ([`Kept`]), and makes the rule for that same open folder, so a link that a step puts there
//!   in between opens nothing more.
//! - **One file by name.** A job can name a file outside of its folders, for example with `--use ./tool.webc`. It gets that file only when it is a package
//!   of Wasmer, so `--use ~/.netrc` starts no engine.
//! - **A system call filter (seccomp)**, `azlin_syscalls::Who::CiEngine`. `fork`, `ptrace`, `unshare` or an `AF_PACKET` socket end with an error, and
//!   the log of the job has a line such as "the engine was refused the system call ptrace".
//! - **One start.** The filter opens `execve` for a random word that azci makes for each start and that the engine does not know
//!   (`azlin_syscalls::once_linux`). So an engine that was broken out of starts no program of the job's folder through the loader, and none that it wrote
//!   into memory. It can still load code into its own process; that code has the same lock.
//! - **Signals to itself only.** Landlock keeps them inside from Linux 6.12 on; an older kernel gets a second filter for `tgkill`.
//! - **Connections through azci.** The kernel hands each `connect` and `bind` to azci, which compares the address with `net` and makes the
//!   connection itself (`azlin_syscalls::ways`). A connection to another port of the machine ends with `EACCES`.
//!
//! All jobs share one folder of compiled modules, and the engine runs a module from there without checking it. So the engine of a job only reads that
//! folder and writes its own modules into a folder of the job ([`crate::engine_cache`]).
//!
//! The lock closes as the last step before the engine begins, after everything that a caller puts on the command ([`Start::spawn`]). A command that is
//! started without that step ends with `EPERM`.
//!
//! A kernel without Landlock refuses WASM jobs. The owner of a machine can write `engine_lock = "off"` under `[jobs]` in its `ci.toml`; the engine then
//! runs with the empty environment only, and `azci native setup --print` and the log of each job say so.
//!
//! Known gaps:
//!
//! - It can read the files below `/usr/lib` and the machine-wide files of `/proc`, such as `/proc/meminfo`.
//! - Without cgroups azci adds up the memory of a job from its processes and the files in memory that they have open ([`crate::job_memory`]). An engine that
//!   was broken out of can hide such a file: it sends the file into a socket and closes it.
//! - A step that has hosts and no door (a JavaScript action without one, a package from the registry of Wasmer) may send UDP to any address, because it
//!   asks the DNS itself: a seccomp filter sees no addresses, and Landlock has no UDP rules. A step with a door has TCP only, and one without a network
//!   has no internet sockets.
//!
//! # macOS
//!
//! `sandbox-exec` starts the engine with a profile (`engine_lock_mac.rs`) that has the same file and address rules, one program to execute, and no system
//! services by name (Mach look-ups). The calls of the kernel that it may make are a list by name too. A folder that it writes keeps its place: an engine that
//! was taken over cannot put a link there for the engine of the next step. Apple calls `sandbox-exec` deprecated and still ships it; on a Mac
//! without it WASM jobs are refused, as on Linux without Landlock.
//!
//! The engine is a program of the same user, so the profile alone keeps it from the files and the other programs of that user. It reads the libraries of
//! macOS and of Homebrew, and the names and certificates that a connection needs (`/etc/hosts`, `/etc/resolv.conf`, `/etc/ssl`). Of other folders it
//! learns only that those above its own are there. The profile keeps the environment of the other programs from it; a Mac that runs jobs of strangers
//! gives azci a user of its own besides.
//!
//! # Windows
//!
//! The tool store has no engine for Windows. One that `AZCI_WASMER` names runs with the empty environment and WITHOUT a lock; the state and the log of
//! each job say so.

use std::{
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Output},
};

use crate::{atoms, job::Store, mesh::settings};

#[cfg(target_os = "linux")]
#[path = "engine_lock_linux.rs"]
pub(crate) mod system;
#[cfg(target_os = "macos")]
#[path = "engine_lock_mac.rs"]
pub(crate) mod system;

/// What the `ci.toml` of this machine says (`[jobs] engine_lock`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Setting {
    #[default]
    On,
    Off,
}

impl Setting {
    pub fn parse(word: &str) -> Option<Setting> {
        match word {
            "on" => Some(Setting::On),
            "off" => Some(Setting::Off),
            _ => None,
        }
    }
}

/// How an engine of this machine is held.
// no system makes all of them
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lock {
    /// Landlock of this version, the list of system calls, and azci that makes the connections.
    Linux { landlock: u32 },
    /// A profile of `sandbox-exec`.
    Mac,
    /// The owner switched it off.
    Off,
    /// azci has none for this system.
    NotBuilt,
}

/// Why no engine starts.
// no system makes all of them
#[allow(dead_code)]
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    NoLandlock,
    NoSandboxExec,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let what = match self {
            Refusal::NoLandlock => "this kernel has no Landlock (Linux 5.13 or newer has it, unless it was started without)",
            Refusal::NoSandboxExec => "this macOS has no /usr/bin/sandbox-exec",
        };
        write!(f, "WASM jobs are refused on this machine: {what}, so nothing would hold a program that breaks out of the engine. On a machine that runs only your own code you can write engine_lock = \"off\" under [jobs] in the ci.toml of AzCI")
    }
}

impl Lock {
    /// The lock of this machine for the jobs of `store`.
    pub fn of(store: &Store) -> Result<Lock, String> {
        Lock::with(settings::load(store).jobs_engine_lock.unwrap_or_default()).map_err(|why| why.to_string())
    }

    pub fn with(setting: Setting) -> Result<Lock, Refusal> {
        match setting {
            Setting::Off => Ok(Lock::Off),
            Setting::On => Lock::here(),
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn here() -> Result<Lock, Refusal> {
        system::lock()
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    fn here() -> Result<Lock, Refusal> {
        Ok(Lock::NotBuilt)
    }

    /// The line for the log of a job that runs without one.
    pub fn warning(self) -> Option<&'static str> {
        match self {
            Lock::Linux { .. } | Lock::Mac => None,
            Lock::Off => Some("the engine runs WITHOUT its lock, and so does the copying of files: engine_lock = \"off\" stands in the ci.toml of this machine"),
            Lock::NotBuilt => Some("the engine runs WITHOUT a lock, and so does the copying of files: AzCI has none for this system"),
        }
    }
}

/// What the state of this machine says about the engine.
pub fn state(lock: Result<Lock, String>) -> String {
    match lock {
        Ok(Lock::Linux { landlock }) => {
            format!("the engine of WASM jobs is locked: Landlock {landlock}, a list of system calls, connections made by azci")
        }
        Ok(Lock::Mac) => "the engine of WASM jobs is locked: a profile of sandbox-exec with a list of system calls".to_string(),
        Ok(lock @ (Lock::Off | Lock::NotBuilt)) => lock.warning().unwrap_or_default().to_string(),
        Err(why) => why,
    }
}

/// Where the engine may connect to besides the network inside of the job.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Net {
    #[default]
    Closed,
    /// The door of the job.
    Door(std::net::SocketAddr),
    /// These ports of any address, and the DNS.
    Ports(Vec<u16>),
}

/// What one process of the engine needs of this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reach {
    pub lock: Lock,
    pub read: Vec<PathBuf>,
    pub write: Vec<PathBuf>,
    /// What the job names itself, for example with `--use file:./tool.webc`: a package of Wasmer, or something in a folder of `write`.
    pub named: Vec<PathBuf>,
    /// Where none of these paths may lead.
    pub kept: Kept,
    pub net: Net,
    /// The folder with the unix sockets of the network inside of the job.
    pub loopback: Option<PathBuf>,
    /// The sockets of the services of the job, for example of its redis, by where they really lie. The engine connects to them and does nothing else there.
    pub services: Vec<PathBuf>,
    /// The folder of the engine for this job ([`crate::engine_cache`]).
    pub cache: Option<PathBuf>,
}

/// The variables of an engine that has a folder of its own, and the folders below it that they name.
pub static OWN_FOLDERS: [(&str, &str); 3] = [("WASMER_CACHE_DIR", "cache"), ("WASMER_DIR", "dir"), ("TMPDIR", "tmp")];

impl Reach {
    /// No folders and no network: enough to ask the engine for its version.
    pub fn nothing(lock: Lock) -> Reach {
        Reach { lock, read: Vec::new(), write: Vec::new(), named: Vec::new(), kept: Kept::default(), net: Net::Closed, loopback: None, services: Vec::new(), cache: None }
    }

    /// Refuses a path that leads to a kept place, before any work is done for the job. The lock looks again when it makes its rules: a step that still
    /// runs can put another folder at the path in between.
    pub fn check(&self) -> Result<(), String> {
        let bounds = self.bounds()?;
        let lies_at = |path: &Path| path.canonicalize().map_err(|e| crate::fsio::io_error(path, &e));
        let of_azci = self.read.iter().chain(&self.write).chain(&self.loopback).chain(&self.cache).map(|path| (path, By::Azci));
        for (path, by) in of_azci.chain(self.named.iter().map(|path| (path, By::TheJob))) {
            let real = lies_at(path)?;
            bounds.judge(path, &real, by, &real)?;
        }
        Ok(())
    }

    /// The places that decide about each path of this start.
    fn bounds(&self) -> Result<Bounds, String> {
        Ok(Bounds { kept: all_lie(self.kept.from_all.iter())?, jobs: all_lie(self.kept.jobs.iter())?, own: all_lie(self.write.iter().chain(&self.cache))? })
    }
}

/// Who says that the engine needs a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum By {
    Azci,
    TheJob,
}

/// The places that azci keeps from its jobs. A path is refused when it leads to such a place, into one, or to a folder above one. Example: with
/// `~/.azci/node/node.key` in the list, a job gets neither that file nor `~/.azci`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Kept {
    /// The keys and lists of this node, and its settings.
    pub from_all: Vec<PathBuf>,
    /// The folder of all jobs. A job names files in its own folders there, and in no other.
    pub jobs: Option<PathBuf>,
}

impl Kept {
    /// The places of this machine.
    pub fn here(store: &Store) -> Result<Kept, String> {
        Kept::of(store, &crate::nodehome::node_dir()?)
    }

    pub fn of(store: &Store, node: &Path) -> Result<Kept, String> {
        let keys = crate::landlock::machine_keys_beside(&node.join("node.key")).map_err(|e| format!("AzCI keeps its keys from the jobs and cannot see which there are: {}", crate::fsio::io_error(node, &e)))?;
        Ok(Kept { from_all: [settings::file(store), node.join("sign")].into_iter().chain(keys).collect(), jobs: Some(store.root.join("jobs")) })
    }
}

/// Where a place really lies, links followed; `None` when it is not there. Every other error ends the start: a folder that azci may not enter can have a
/// key in it, and a job that comes later must not get that key because azci did not see it.
fn lies(place: &Path) -> Result<Option<PathBuf>, String> {
    match place.canonicalize() {
        Ok(real) => Ok(Some(real)),
        Err(why) if why.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(why) => Err(format!("the lock of the engine: AzCI cannot see where {} lies: {why}", place.display())),
    }
}

fn all_lie<'a>(places: impl Iterator<Item = &'a PathBuf>) -> Result<Vec<PathBuf>, String> {
    places.filter_map(|place| lies(place).transpose()).collect()
}

/// The places of a [`Reach`] that decide about its paths, by where they really lie.
struct Bounds {
    kept: Vec<PathBuf>,
    jobs: Vec<PathBuf>,
    /// The folders that the engine of this job writes.
    own: Vec<PathBuf>,
}

impl Bounds {
    /// Whether the engine may have `real`, the place where `path` leads. `open_at` opens the thing that the lock makes its rule for: on Linux the name of
    /// the open file, for example `/proc/self/fd/7`.
    ///
    /// A path of azci may lead anywhere but to a kept place. One that the job names has to lie in a folder of the job, or be a file that begins like a
    /// package of Wasmer. So `--use ~/tools/grep.webc` works, and `--use ~/.npmrc`, `--use ~/Documents` and a link to one of them end the start.
    fn judge(&self, path: &Path, real: &Path, by: By, open_at: &Path) -> Result<(), String> {
        if let Some(kept) = self.kept.iter().find(|kept| kept.starts_with(real) || real.starts_with(kept)) {
            return Err(format!("the job may not have {}: AzCI keeps {} from its jobs", path.display(), kept.display()));
        }
        if by == By::Azci || self.own.iter().any(|own| real.starts_with(own)) {
            return Ok(());
        }
        if self.jobs.iter().any(|jobs| real.starts_with(jobs)) {
            return Err(format!("the job may not have {}: it lies in the folder of another job", path.display()));
        }
        match what_is(open_at).map_err(|e| crate::fsio::io_error(path, &e))? {
            Named::Package => Ok(()),
            Named::Other => Err(format!("the job may not have {}: outside of its own folders a job can name one file, and that has to be a package of Wasmer (.webc)", path.display())),
        }
    }
}

/// What a path of a job leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Named {
    /// A plain file that begins like a package of Wasmer.
    Package,
    /// A folder, a pipe, a file with other content.
    Other,
}

pub(crate) fn what_is(at: &Path) -> io::Result<Named> {
    // before it is opened: a pipe can keep azci waiting for its other end, and some devices do something when they are opened
    if !std::fs::metadata(at)?.is_file() {
        return Ok(Named::Other);
    }
    let mut begins = Vec::new();
    File::open(at)?.take(atoms::MAGIC.len() as u64).read_to_end(&mut begins)?;
    Ok(if begins == atoms::MAGIC { Named::Package } else { Named::Other })
}

/// An engine that is ready to start behind its lock.
#[must_use]
pub struct Start {
    command: Command,
    #[cfg(target_os = "linux")]
    lock: Option<system::Held>,
}

/// An engine that runs. Its connections are made as long as this value lives.
pub struct Running {
    pub child: Child,
    #[cfg(target_os = "linux")]
    _ways: Option<azlin_syscalls::linux::Watching>,
}

impl Start {
    /// The process of `program` behind the lock of `reach`. Its environment holds only the variables that `reach` brings, for example `WASMER_DIR`,
    /// and the time zone UTC.
    pub fn new(program: &Path, args: &[String], arg0: Option<&'static str>, reach: &Reach) -> Result<Start, String> {
        #[cfg(target_os = "macos")]
        let mut command = match reach.lock {
            Lock::Mac => system::command(program, args, arg0, reach)?,
            Lock::Linux { .. } | Lock::Off | Lock::NotBuilt => plain(program, args, arg0),
        };
        #[cfg(not(target_os = "macos"))]
        let mut command = plain(program, args, arg0);
        command.env_clear().envs([azlin_service_parent::GUEST_ZONE]);
        if let Some(cache) = &reach.cache {
            command.envs(OWN_FOLDERS.iter().map(|(name, folder)| (name, cache.join(folder))));
        } else {
            // the engine looks for its folder before it answers any question, and ends when there is none: one that is there and that it cannot write
            command.env("WASMER_DIR", "/");
        }
        crate::private::like_the_user(&mut command);
        #[cfg(target_os = "linux")]
        let lock = match reach.lock {
            Lock::Linux { landlock } => Some(system::ready(&mut command, program, arg0, landlock, reach)?),
            Lock::Mac | Lock::Off | Lock::NotBuilt => None,
        };
        Ok(Start {
            command,
            #[cfg(target_os = "linux")]
            lock,
        })
    }

    /// A program without a lock, for the tests of what goes on around an engine.
    #[cfg(test)]
    pub fn unlocked(command: Command) -> Start {
        Start {
            command,
            #[cfg(target_os = "linux")]
            lock: None,
        }
    }

    /// For the streams, for the variables that the caller names, and for steps before the engine begins such as [`crate::system::ends_with_us`]: they run
    /// before the lock closes. Start it with [`Start::spawn`] or [`Start::output`].
    pub fn command(&mut self) -> &mut Command {
        &mut self.command
    }

    pub fn spawn(mut self) -> io::Result<Running> {
        #[cfg(target_os = "linux")]
        if let Some(lock) = self.lock {
            let (child, ways) = lock.start(self.command)?;
            return Ok(Running { child, _ways: Some(ways) });
        }
        Ok(Running {
            child: self.command.spawn()?,
            #[cfg(target_os = "linux")]
            _ways: None,
        })
    }

    /// Starts it, reads both streams at the same time and waits for its end. Example: `wasmer --version` prints `wasmer 7.6.0`.
    pub fn output(mut self) -> io::Result<Output> {
        self.command.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
        let Running { child, .. } = &mut self.spawn()?;
        let (mut out, mut errors) = (Vec::new(), Vec::new());
        let (from_out, from_errors) = (child.stdout.take(), child.stderr.take());
        std::thread::scope(|scope| -> io::Result<()> {
            let reads = scope.spawn(|| from_errors.map_or(Ok(0), |mut from| io::Read::read_to_end(&mut from, &mut errors)));
            from_out.map_or(Ok(0), |mut from| io::Read::read_to_end(&mut from, &mut out))?;
            reads.join().map_err(|_| io::Error::other("the reader of the engine ended"))?.map(|_| ())
        })?;
        Ok(Output { status: child.wait()?, stdout: out, stderr: errors })
    }
}

fn plain(program: &Path, args: &[String], arg0: Option<&'static str>) -> Command {
    let mut command = Command::new(program);
    #[cfg(unix)]
    if let Some(arg0) = arg0 {
        std::os::unix::process::CommandExt::arg0(&mut command, arg0);
    }
    #[cfg(not(unix))]
    let _ = arg0;
    command.args(args);
    command
}

#[cfg(test)]
#[path = "engine_lock_test.rs"]
mod tests;
