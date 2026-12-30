//! The compiled code of the programs that apps run.
//!
//! The engine compiles a program at its first start, and puts the result into a file with the hash that the package says its program has. It does
//! not look whether that is true, and an app may start a package of its own making. So no two sites have a folder for this code together: what the
//! app of one puts there, another would run with its own secrets.
//!
//! - Each version of a site has a folder of its own ([`crate::engine::code_folder`]): a clean version runs nothing of the one before.
//! - A package of the tools store is compiled once for all sites, by a process of the runner with nothing of a site in it: the program says its
//!   version. A version finds a link to that file in its folder. It is on the disk and in memory once, and the walls
//!   let the apps read it only.
//! - One such process runs at a time, with the memory cap of a job: after a start of the server several runtimes are missing at once, and together
//!   they would take the memory of the apps that run already.
//! - Where that process fails, each version compiles for itself, and [`NEXT_TRY`] later a new version tries it for all again.

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Condvar, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

use azul_storage::beneath::theirs;

use crate::{
    cap::Allowance,
    child,
    engine::{self, Line},
    instance::Context,
    logs::Logs,
    mounts::{self, make_private_dir, PRIVATE},
};

/// The longest that a package may take to compile: a large one needs a minute on a small server.
const LONGEST: Duration = Duration::from_secs(600);

/// How long a package that failed is left alone. What it lacked, memory for example, may be there by then.
const NEXT_TRY: Duration = Duration::from_secs(3600);

/// How often a version that waits looks whether it is to stop.
const LOOK: Duration = Duration::from_millis(250);

/// How a package stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stand {
    /// A process compiles it now.
    Compiles,
    /// Its code is in the folder for all sites.
    ForAll,
    /// Its process failed then.
    Failed(Instant),
}

/// What a version finds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Code {
    /// The code in the folder for all sites.
    ForAll,
    /// Nothing: the version compiles for itself.
    ForNone,
    /// Nothing, and it needs none: it was told to stop meanwhile.
    Stopped,
}

/// The packages that this runner has compiled, by the line that did it.
#[derive(Debug, Default)]
pub struct Compiled {
    packages: Mutex<HashMap<Vec<String>, Stand>>,
    changed: Condvar,
}

/// The process of a package runs as long as this is there.
struct Turn<'a> {
    compiled: &'a Compiled,
    package: &'a [String],
    now: &'a dyn Fn() -> Instant,
    /// What came of it; a fault of this program is a failure like another one.
    code: Code,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut packages = self.compiled.lock();
        match self.code {
            Code::ForAll => packages.insert(self.package.to_vec(), Stand::ForAll),
            Code::ForNone => packages.insert(self.package.to_vec(), Stand::Failed((self.now)())),
            // The next version that needs it begins anew.
            Code::Stopped => packages.remove(self.package),
        };
        drop(packages);
        self.compiled.changed.notify_all();
    }
}

/// The folder with the code of the packages, in the one that `--cache` names. No app ever wrote into it.
#[must_use]
pub fn store(cache: &Path) -> PathBuf {
    cache.join("tools")
}

impl Compiled {
    fn lock(&self) -> MutexGuard<'_, HashMap<Vec<String>, Stand>> {
        self.packages.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Puts the code of the package that `line` compiles into the folder `run_dir` of a version. The first one that needs a package waits until it is
    /// compiled, and so does whoever needs the same one meanwhile, until `is_stopping` says that the version is to end. `allowance` is the one of
    /// that version: the process may hold what a job of it may.
    pub(crate) fn give(&self, ctx: &Context, line: &Line, store: &Path, run_dir: &Path, logs: &Logs, allowance: &Allowance, is_stopping: &dyn Fn() -> bool) {
        match self.once(&line.argv, &Instant::now, is_stopping, || compile(ctx, line, store, logs, allowance, is_stopping)) {
            Code::ForAll => {
                if let Err(error) = link(store, run_dir) {
                    logs.line("runner", &format!("the compiled code of the runtime cannot be linked into {}, so the app compiles it for itself: {error}", run_dir.display()));
                }
            }
            Code::ForNone | Code::Stopped => {}
        }
    }

    /// Does `compile` when `package` needs it, and one at a time.
    fn once(&self, package: &[String], now: &dyn Fn() -> Instant, is_stopping: &dyn Fn() -> bool, compile: impl FnOnce() -> Code) -> Code {
        let mut packages = self.lock();
        loop {
            match packages.get(package) {
                Some(Stand::ForAll) => return Code::ForAll,
                Some(Stand::Failed(then)) if now().saturating_duration_since(*then) < NEXT_TRY => return Code::ForNone,
                Some(Stand::Failed(_) | Stand::Compiles) | None => {}
            }
            if is_stopping() {
                return Code::Stopped;
            }
            if packages.values().all(|stand| *stand != Stand::Compiles) {
                break;
            }
            packages = self.changed.wait_timeout(packages, LOOK).unwrap_or_else(PoisonError::into_inner).0;
        }
        packages.insert(package.to_vec(), Stand::Compiles);
        drop(packages);
        let mut turn = Turn { compiled: self, package, now, code: Code::ForNone };
        turn.code = compile();
        turn.code
    }
}

fn compile(ctx: &Context, line: &Line, store: &Path, logs: &Logs, allowance: &Allowance, is_stopping: &dyn Fn() -> bool) -> Code {
    let began = Instant::now();
    // What the program says belongs to no site; it is told when something went wrong.
    let said = Logs::open(None, &ctx.limits);
    let started = make_private_dir(&store.join("tmp")).and_then(|()| {
        let place = ctx.caps.job(allowance, &|refused| logs.line("runner", &format!("the runtime for all sites: {refused}")));
        child::spawn(line, &said, &[], ctx.limits.log_line_bytes, place, &ctx.caps)
    });
    let ended = match started {
        Err(error) => Err(error.to_string()),
        Ok(mut process) => {
            while began.elapsed() < LONGEST && matches!(process.try_wait(), Ok(None)) {
                if is_stopping() {
                    process.end(Duration::from_secs(1));
                    return Code::Stopped;
                }
                thread::sleep(Duration::from_millis(20));
            }
            match process.wait_for(Duration::ZERO, Duration::from_secs(1)) {
                Ok(status) if status.success() => Ok(()),
                Ok(status) => Err(format!("{}: {}", process.place().how(Some(status)), said.tail(3).join(" "))),
                Err(_) => Err(format!("not ready after {} seconds", LONGEST.as_secs())),
            }
        }
    };
    match ended {
        Ok(()) => {
            logs.line("runner", &format!("the runtime is compiled for all sites after {:.1} seconds", began.elapsed().as_secs_f32()));
            Code::ForAll
        }
        Err(why) => {
            logs.line("runner", &format!("the runtime cannot be compiled for all sites, so each app does it for itself: {why}"));
            Code::ForNone
        }
    }
}

/// Links every file of code in `store` into the folder for compiled code of the version in `run_dir`. The app may write in that folder, so each step
/// starts from the open folder and goes through no link.
fn link(store: &Path, run_dir: &Path) -> io::Result<()> {
    let own = mounts::own(run_dir);
    make_private_dir(&own)?;
    let code = theirs::Folder::open(&own)?.below_made([engine::CODE, "compiled"], PRIVATE)?;
    for kind in fs::read_dir(store.join("compiled"))? {
        let kind = kind?;
        let to = code.folder_made(kind.file_name(), PRIVATE)?;
        for file in fs::read_dir(kind.path())? {
            let file = file?.path();
            // The engine writes under another name until a file is whole.
            let Some(name) = file.file_name().filter(|_| file.extension().is_some_and(|ending| ending == "bin")) else { continue };
            to.new_link(&file, name)?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "compiled_test.rs"]
mod tests;
