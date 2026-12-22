//! The folder the local environment keeps its state in, and the one way it is removed (ARCH28
//! RF26 step 5, AR4-3 step 5; REVIEW28 C2-21, X-AR4-22).
//!
//! `state_dir()` answered `.` when no folder could be found (no `HOME`, no checkout), and `dev
//! down --wipe` ended with `remove_dir_all` of whatever that was: the current directory's
//! contents went. `dev up` removed `sqld`, `nodes` and three more relative to it, and `test
//! kernel` its `kernel-test`. Now a folder is found ([`StateDir::locate`], an error when none is,
//! never `.`) and removed only through a [`Wipeable`], which [`StateDir::wipeable`] makes after
//! it checked that the folder is one the stack made: it holds the stack's marker or its files,
//! and it is not the current directory, the home folder, a folder that holds it, or the root.

use std::path::{Path, PathBuf};

use super::out;

/// A file `dev up` leaves in the state folder it makes: the proof that a folder is one.
pub const MARKER: &str = ".azlin-dev-state";

/// What an environment of an older build left (it wrote no marker): any one of these files names a
/// state folder. Only names that no other program writes: `config`, `nodes`, `token`, `sqld` and `lb`
/// are the names of a folder of any project, and a folder holding one of them proved nothing
/// (X-DELTA-OPS-CMD-20).
const KNOWN: [&str; 4] = ["dev.json", "plan.json", "up.json", "drives.json"];

/// The parts of a previous environment `dev up` starts clean from (its database and its nodes'
/// directories would clash with the fresh block row).
const PARTS: [&str; 5] = ["sqld", "nodes", "token", "lb", "config"];

/// Where a reader looks when no state folder can be found: a path nothing can be read from or
/// created under, never the current directory (REVIEW28 X-AR4-22).
#[must_use]
pub fn nowhere() -> PathBuf {
    if cfg!(unix) {
        PathBuf::from("/dev/null/azlin-no-state-folder")
    } else {
        std::env::temp_dir().join("azlin-no-state-folder")
    }
}

/// The folder the local environment keeps its state in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateDir(PathBuf);

impl StateDir {
    /// The state folder at `dir`, as a caller that was handed it knows it.
    #[must_use]
    pub fn at(dir: &Path) -> StateDir {
        StateDir(dir.to_path_buf())
    }

    /// The local settings' folder (the CLI: `$AZLIN_DEV_STATE`), else the checkout's
    /// `iso/dev/state`, else `~/.local/share/azlin/dev`.
    ///
    /// # Errors
    /// No folder can be found, or it is a relative one (an empty `HOME`): set `AZLIN_DEV_STATE`,
    /// or run inside the checkout, or set `HOME`.
    pub fn locate() -> anyhow::Result<StateDir> {
        let p = super::localrun::path(crate::localcfg::Tool::StateDir)?;
        if !p.is_absolute() {
            return Err(out::err(
                out::NOT_CONFIGURED,
                format!(
                    "the state folder {} is relative to wherever azctl runs: set AZLIN_DEV_STATE to a full path",
                    p.display()
                ),
            ));
        }
        Ok(StateDir(p))
    }

    /// The folder.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.0
    }

    /// The folder made, with its marker: what `dev up` does first. A folder that exists and holds
    /// something is stamped only when it is one the stack made (its marker, or a file only azctl
    /// writes): the marker is the proof a later wipe rests on, so stamping a folder of other things
    /// first made every proof after it true (`dev up` stamped, then checked its own stamp:
    /// X-DELTA-OPS-CMD-20).
    ///
    /// # Errors
    /// The folder holds other things (`refused`, nothing was changed), cannot be read, or the
    /// folder or the marker cannot be written.
    pub fn make(&self) -> anyhow::Result<()> {
        if !is_empty_or_absent(&self.0)? && !proves(&std::fs::canonicalize(&self.0)?) {
            return Err(out::err(
                out::REFUSED,
                format!(
                    "{}: it holds files that are not the local environment's (neither its marker {MARKER} nor one of {}): set AZLIN_DEV_STATE to a folder of its own or an empty one (a folder an older build made: create the file {MARKER} in it); nothing was changed",
                    self.0.display(),
                    KNOWN.join(", ")
                ),
            ));
        }
        std::fs::create_dir_all(&self.0)?;
        let marker = self.0.join(MARKER);
        // the marker is the proof that this folder may be wiped later: made only where none is
        if !super::look::entry(&marker)? {
            std::fs::write(
                marker,
                b"the local environment of azctl keeps its state here\n",
            )?;
        }
        Ok(())
    }

    /// The proof that this folder may be removed.
    ///
    /// # Errors
    /// [`check_wipeable`] refuses it; nothing was deleted.
    pub fn wipeable(&self) -> anyhow::Result<Wipeable> {
        check_wipeable(&self.0)?;
        Ok(Wipeable(self.0.clone()))
    }
}

/// Whether the folder `canon` holds the stack's marker or one of the files only azctl writes.
#[expect(
    clippy::disallowed_methods,
    reason = "ARCH30-3 B the safe side: 'does not prove' refuses the stamp and the wipe (nothing is changed), it never permits one"
)]
fn proves(canon: &Path) -> bool {
    canon.join(MARKER).is_file() || KNOWN.iter().any(|k| canon.join(k).is_file())
}

/// Whether `dir` is not there or holds nothing. A folder that cannot be read is neither: the
/// error, never "empty".
fn is_empty_or_absent(dir: &Path) -> anyhow::Result<bool> {
    match std::fs::read_dir(dir) {
        Ok(mut entries) => match entries.next() {
            None => Ok(true),
            Some(Ok(_)) => Ok(false),
            Some(Err(e)) => Err(anyhow::anyhow!("{}: cannot be read ({e})", dir.display())),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(anyhow::anyhow!("{}: cannot be read ({e})", dir.display())),
    }
}

/// Whether `dir` is a state folder that may be removed: it holds the stack's marker or one of the
/// files only azctl writes, and it is not the root, the current directory (change out of it
/// first; a folder that holds the current directory may go), the home folder or a folder that
/// holds it.
///
/// # Errors
/// Why not (`refused`).
pub fn check_wipeable(dir: &Path) -> anyhow::Result<()> {
    let refuse = |why: &str| {
        out::err(
            out::REFUSED,
            format!("{}: {why}; nothing was deleted", dir.display()),
        )
    };
    let canon =
        std::fs::canonicalize(dir).map_err(|e| refuse(&format!("it cannot be read ({e})")))?;
    if canon.parent().is_none() {
        return Err(refuse("it is the root of the file system"));
    }
    // collapse-ok: a current directory that is gone (or unreadable) is none of the folders this
    // could be; the checks that follow still decide
    let here = std::env::current_dir()
        .ok()
        .and_then(|d| std::fs::canonicalize(d).ok());
    if here.as_deref() == Some(canon.as_path()) {
        return Err(refuse(
            "it is the current directory: change out of it, or set AZLIN_DEV_STATE to the state folder",
        ));
    }
    // collapse-ok: a home folder that is not there holds no state folder
    let home = crate::ctx::var("HOME")
        .or_else(|_| crate::ctx::var("USERPROFILE"))
        .ok()
        .filter(|h| !h.trim().is_empty())
        .and_then(|h| std::fs::canonicalize(h).ok());
    if home.as_ref().is_some_and(|h| h.starts_with(&canon)) {
        return Err(refuse("it is the home folder, or holds it"));
    }
    if proves(&canon) {
        Ok(())
    } else {
        Err(refuse(&format!(
            "it is no state folder of the local environment (it holds neither its marker {MARKER} nor one of {})",
            KNOWN.join(", ")
        )))
    }
}

/// A state folder that may be removed: made only by [`StateDir::wipeable`], so a removal of a
/// folder nobody checked cannot be written.
#[derive(Debug)]
#[must_use]
pub struct Wipeable(PathBuf);

impl Wipeable {
    /// The whole folder goes.
    ///
    /// # Errors
    /// The folder cannot be removed.
    pub fn wipe(self) -> std::io::Result<()> {
        std::fs::remove_dir_all(&self.0)
    }

    /// The parts of a previous environment go (its database, its nodes' directories, the token
    /// server's, the load balancer's and the config copies), so a start begins clean.
    pub fn wipe_previous(&self) {
        for part in PARTS {
            let _ = std::fs::remove_dir_all(self.0.join(part));
        }
    }
}

#[cfg(test)]
#[path = "statedir_tests.rs"]
mod tests;
