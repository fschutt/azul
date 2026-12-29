//! The lock around every process of the engine in the WASM lane: a step, the warm-up, a compile, the packing of a tool, and `node`, whose JavaScript
//! runs in V8 beside the WebAssembly sandbox. The sandbox is the first wall. This one stands behind it, for the day the engine has a fault: without it
//! whoever gets out is the user of azci, with its keys, its settings and the folders of all jobs.
//!
//! [`crate::engine::Runtime::command`] gives no process without a [`Reach`], so a new place that starts the engine has to say what that one needs.
//!
//! # Linux
//!
//! No right of the machine is needed for it, and no namespace is made.
//!
//! - **No new rights** (`PR_SET_NO_NEW_PRIVS`), and no file that azci has open.
//! - **The environment** begins empty. Each variable is named in this module or by the caller; the tokens and settings of the service stay outside.
//! - **Files** (Landlock): it reads the libraries of the system, the packages of its job and the shared compiled modules, and writes the folders of its
//!   job and nothing else. It starts the engine and no other program.
//! - **Calls of the system** (`azlin-syscalls`, `Who::CiEngine`, the list that azrun shares): no other process, no namespace, no unix socket but
//!   those of the network inside of a job.
//! - **Connections**: azci makes them for the engine after a look at the address (`azlin_syscalls::ways`): the door of the job, the sockets of the job,
//!   and for a job without a door the ports of the hosts that it names.
//!
//! The compiled modules of all jobs lie in one folder, and the engine runs what it finds there without a check. So no engine that runs the code of a job
//! writes there: it has a folder of its own with links into the shared one ([`crate::engine_cache`]).
//!
//! A kernel without Landlock runs no WASM job. The owner of a machine can write `engine_lock = "off"` under `[jobs]` in its `ci.toml`; then the engine
//! has the empty environment only, `azci native setup --print` shows it, and so does the log of each job.
//!
//! What stays open: before Linux 6.12 (Landlock 6) the engine can send signals to its own threads by a call that also takes those of other processes of
//! this user (`tgkill`). It reads the files below `/usr/lib` and the numbers of the machine in `/proc`. A step that has hosts and no door (a
//! JavaScript action without one, a package of the registry of Wasmer) has UDP to ask the DNS, and nobody looks where that goes: the filter does not see
//! an address, and Landlock has no rule for UDP. A job without a network has no socket for the internet at all.
//!
//! # macOS
//!
//! `sandbox-exec` puts a profile of the system over the engine (`engine_lock_mac.rs`): the same folders, the same addresses, no other program, no
//! service of the system by its name (the look-up of names is `mDNSResponder`, by its socket and for a job without a door only). There is no list of
//! system calls. The network inside of a job is held to its folder by its path. Apple calls the program deprecated and ships it; where it is gone, no
//! WASM job runs without the switch.
//!
//! What stays open: by the number of a process everybody reads the command line and the environment of the other programs of the same user, and no
//! profile closes that. So a program that got out of the engine can read a token that the person has in the environment of a program. The engine also
//! reads the libraries of macOS and of Homebrew and the names and certificates that a connection needs (`/etc/hosts`, `/etc/resolv.conf`, `/etc/ssl`).
//! Of other folders it learns only that those above its own are there.
//!
//! # Windows
//!
//! There is no engine of the tool store for Windows, and none is inside azci. One that `AZCI_WASMER` names gets the empty environment and NO lock:
//! what Windows has for it without an administrator (an AppContainer) is not built. The state and the log of each job say so.

use std::{
    io,
    path::{Path, PathBuf},
    process::{Child, Command, Output},
};

use crate::{job::Store, mesh::settings};

#[cfg(target_os = "linux")]
#[path = "engine_lock_linux.rs"]
mod system;
#[cfg(target_os = "macos")]
#[path = "engine_lock_mac.rs"]
mod system;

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
            Lock::Off => Some("the engine runs WITHOUT its lock: engine_lock = \"off\" stands in the ci.toml of this machine"),
            Lock::NotBuilt => Some("the engine runs WITHOUT a lock: AzCI has none for this system"),
        }
    }
}

/// What the state of this machine says about the engine.
pub fn state(lock: Result<Lock, String>) -> String {
    match lock {
        Ok(Lock::Linux { landlock }) => {
            let gap = if landlock < 6 { "; before Linux 6.12 it can send signals to other processes of this user" } else { "" };
            format!("the engine of WASM jobs is locked: Landlock {landlock}, a list of system calls, connections made by azci{gap}")
        }
        Ok(Lock::Mac) => "the engine of WASM jobs is locked: a profile of sandbox-exec, no list of system calls; it can read the command lines and environments of the other programs of this user".to_string(),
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
    pub net: Net,
    /// The folder with the unix sockets of the network inside of the job.
    pub loopback: Option<PathBuf>,
    /// The folder of the engine for this job ([`crate::engine_cache`]).
    pub cache: Option<PathBuf>,
}

/// The variables of an engine that has a folder of its own, and the folders below it that they name.
pub static OWN_FOLDERS: [(&str, &str); 3] = [("WASMER_CACHE_DIR", "cache"), ("WASMER_DIR", "dir"), ("TMPDIR", "tmp")];

impl Reach {
    /// Nothing of the machine: enough for a question to the engine itself.
    pub fn nothing(lock: Lock) -> Reach {
        Reach { lock, read: Vec::new(), write: Vec::new(), net: Net::Closed, loopback: None, cache: None }
    }

    /// Refuses a folder that would give the engine what this machine keeps from its jobs. A job names files (`--use`), so the names are not trusted.
    pub fn check(&self, kept: &[PathBuf]) -> Result<(), String> {
        for path in self.read.iter().chain(&self.write).chain(&self.loopback).chain(&self.cache) {
            let real = path.canonicalize().map_err(|e| crate::fsio::io_error(path, &e))?;
            if let Some(kept) = kept.iter().filter_map(|kept| kept.canonicalize().ok()).find(|kept| kept.starts_with(&real) || real.starts_with(kept)) {
                return Err(format!("the job may not have {}: AzCI keeps {} from its jobs", path.display(), kept.display()));
            }
        }
        Ok(())
    }
}

/// What no engine gets: the keys and lists of this node, and its settings.
pub fn kept(store: &Store, node: Option<&Path>) -> Vec<PathBuf> {
    let mut kept = vec![settings::file(store)];
    if let Some(node) = node {
        kept.extend(crate::landlock::machine_keys_beside(&node.join("node.key")));
        kept.push(node.join("sign"));
    }
    kept
}

/// An engine that is ready to start behind its lock.
#[must_use]
pub struct Start {
    command: Command,
    #[cfg(target_os = "linux")]
    watch: Option<system::Watch>,
}

/// An engine that runs. Its connections are made as long as this value lives.
pub struct Running {
    pub child: Child,
    #[cfg(target_os = "linux")]
    _ways: Option<azlin_syscalls::linux::Watching>,
}

impl Start {
    /// The process of `program` with nothing in its environment but what `reach` brings, behind the lock of `reach`.
    pub fn new(program: &Path, args: &[String], arg0: Option<&'static str>, reach: &Reach) -> Result<Start, String> {
        #[cfg(target_os = "macos")]
        let mut command = match reach.lock {
            Lock::Mac => system::command(program, args, arg0, reach)?,
            Lock::Linux { .. } | Lock::Off | Lock::NotBuilt => plain(program, args, arg0),
        };
        #[cfg(not(target_os = "macos"))]
        let mut command = plain(program, args, arg0);
        command.env_clear();
        if let Some(cache) = &reach.cache {
            command.envs(OWN_FOLDERS.iter().map(|(name, folder)| (name, cache.join(folder))));
        } else {
            // the engine looks for its folder before it answers any question, and ends when there is none: one that is there and that it cannot write
            command.env("WASMER_DIR", "/");
        }
        crate::private::like_the_user(&mut command);
        #[cfg(target_os = "linux")]
        let watch = match reach.lock {
            Lock::Linux { landlock } => Some(system::put(&mut command, program, landlock, reach)?),
            Lock::Mac | Lock::Off | Lock::NotBuilt => None,
        };
        Ok(Start {
            command,
            #[cfg(target_os = "linux")]
            watch,
        })
    }

    /// A program without a lock, for the tests of what goes on around an engine.
    #[cfg(test)]
    pub fn unlocked(command: Command) -> Start {
        Start {
            command,
            #[cfg(target_os = "linux")]
            watch: None,
        }
    }

    /// For the streams, and for the variables that the caller names.
    pub fn command(&mut self) -> &mut Command {
        &mut self.command
    }

    pub fn spawn(mut self) -> io::Result<Running> {
        #[allow(unused_mut)]
        let mut child = self.command.spawn()?;
        #[cfg(target_os = "linux")]
        let ways = match self.watch.map(|watch| watch.over(child.id())).transpose() {
            Ok(ways) => ways,
            Err(why) => {
                // drop: it is ended because nobody answers its calls, and the reason is the one that is told
                let _ = child.kill();
                let _ = child.wait();
                return Err(why);
            }
        };
        Ok(Running {
            child,
            #[cfg(target_os = "linux")]
            _ways: ways,
        })
    }

    /// Starts it, reads what it prints and waits for its end. Both streams have to be asked for, or go nowhere.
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
