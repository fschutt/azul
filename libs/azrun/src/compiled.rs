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
//! - Where that process fails, each version compiles for itself.

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, PoisonError},
    time::{Duration, Instant},
};

use azul_storage::beneath::theirs;

use crate::{
    cap::Place,
    child,
    engine::{self, Line},
    instance::Context,
    logs::Logs,
    mounts::{self, make_private_dir, PRIVATE},
    users::SiteUser,
};

/// The longest that a package may take to compile: a large one needs a minute on a small server.
const LONGEST: Duration = Duration::from_secs(600);

/// Where the code of a package is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stand {
    /// In the folder for all sites.
    ForAll,
    /// Nowhere: each version compiles it for itself.
    ForNone,
}

/// The packages that this runner has compiled, by the line that did it.
#[derive(Debug, Default)]
pub struct Compiled {
    packages: Mutex<HashMap<Vec<String>, Arc<OnceLock<Stand>>>>,
}

/// The folder with the code of the packages, in the one that `--cache` names. No app ever wrote into it.
#[must_use]
pub fn store(cache: &Path) -> PathBuf {
    cache.join("tools")
}

impl Compiled {
    /// Puts the code of the package that `line` compiles into the folder `run_dir` of a version. The first one that needs a package waits until it is
    /// compiled, and so does whoever needs the same one meanwhile.
    pub(crate) fn give(&self, ctx: &Context, line: &Line, store: &Path, (run_dir, user): (&Path, SiteUser), logs: &Logs) {
        let package = Arc::clone(self.packages.lock().unwrap_or_else(PoisonError::into_inner).entry(line.argv.clone()).or_default());
        match package.get_or_init(|| compile(ctx, line, store, logs)) {
            Stand::ForAll => {
                if let Err(error) = link(store, run_dir, user) {
                    logs.line("runner", &format!("the compiled code of the runtime cannot be linked into {}, so the app compiles it for itself: {error}", run_dir.display()));
                }
            }
            Stand::ForNone => {}
        }
    }
}

fn compile(ctx: &Context, line: &Line, store: &Path, logs: &Logs) -> Stand {
    let began = Instant::now();
    // What the program says belongs to no site; it is told when something went wrong.
    let said = Logs::open(None, &ctx.limits);
    let ended = tmp_of(store, line.user).and_then(|()| child::spawn(line, &said, &[], ctx.limits.log_line_bytes, Place::NoCaps, &ctx.caps).map_err(|error| error.to_string())).and_then(|mut process| match process.wait_for(LONGEST, Duration::from_secs(1)) {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("{status}: {}", said.tail(3).join(" "))),
        Err(_) => Err(format!("not ready after {} seconds", LONGEST.as_secs())),
    });
    match ended {
        Ok(()) => {
            logs.line("runner", &format!("the runtime is compiled for all sites after {:.1} seconds", began.elapsed().as_secs_f32()));
            Stand::ForAll
        }
        Err(why) => {
            logs.line("runner", &format!("the runtime cannot be compiled for all sites, so each app does it for itself: {why}"));
            Stand::ForNone
        }
    }
}

/// Gives the folder to the user that compiles, with a folder for temporary files in it.
fn tmp_of(store: &Path, user: SiteUser) -> Result<(), String> {
    user.folder(store)?;
    user.put_on().and_then(|_as| make_private_dir(&store.join("tmp"))).map_err(|error| format!("{}: {error}", store.display()))
}

/// Links every file of code in `store` into the folder for compiled code of the version in `run_dir`. The app may write in that folder, so each step
/// starts from the open folder and goes through no link.
fn link(store: &Path, run_dir: &Path, user: SiteUser) -> io::Result<()> {
    let _as = user.put_on()?;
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
