//! Putting a version in place: the folders of azlin-app-release's swap, with the record of the version
//! and the app's registration.
//!
//! A version's folder holds the files of its package and three of ours: `release.json` (the
//! [`Release`] with the chain that vouches for it), `files.sha384` (every file and its hash) and
//! `version.id` (the swap's). The registration `current.json` names the program. It is written after the
//! versions changed places, and [`settle`] writes it again when the process stopped between the two.

use std::path::Path;

use azul_app_release::{
    files, package,
    swap::{self, Disk, Folders, Installed, Settled},
    Refusal, Why,
};

use super::{
    engine::refused, opened, read_json, read_small_text, write_bytes, write_json, AppPaths,
    Registration, Release, Verified, RELEASE_FILE,
};
use crate::azlin_config::Channel;

/// The record of a version's files.
const FILES_FILE: &str = files::FILE;

/// What is installed.
#[derive(Clone, Copy, Debug)]
pub struct Installing<'a> {
    pub paths: &'a AppPaths,
    /// The app's name (`AzWriter`).
    pub name: &'a str,
    /// The name a bare program gets (`AzWriter`, `AzWriter.exe`). A package names its program itself.
    pub program: &'a str,
    pub channel: Channel,
    /// Seconds since 1970.
    pub now_unix: u64,
    /// Whether a process is still there.
    pub is_running: fn(u32) -> bool,
}

fn folders(paths: &AppPaths) -> Folders {
    Folders::new(&paths.install)
}

/// The lock of an app while something of it is installed, reverted or removed.
///
/// # Errors
///
/// The text of a refusal: another one runs, or the folder cannot be written to.
pub fn lock(paths: &AppPaths) -> Result<swap::Lock, String> {
    swap::Lock::take(&paths.lock_file()).map_err(|refusal| refused(&refusal))
}

/// The lock of an app's "Update now" while it is carried out. AzWorkspace may run twice, and both see the request; when the one that
/// carries it out ends, the other one gets the lock and finds what is left of the request.
///
/// # Errors
///
/// The text of a refusal: another one is at it.
pub fn lock_request(paths: &AppPaths) -> Result<swap::Lock, String> {
    let path = paths.lock_file().with_extension("request.lock");
    swap::Lock::take(&path).map_err(|refusal| refused(&refusal))
}

/// Removes the installed versions of an app under its lock. Files that are not of a version stay.
///
/// # Errors
///
/// The text of a refusal: the app is open, for one.
pub fn remove_versions(paths: &AppPaths, _lock: &swap::Lock) -> Result<(), String> {
    swap::remove_all(&Disk, &folders(paths)).map_err(|refusal| refused(&refusal))
}

/// Installs the verified file as the app's version, keeps the one before it, and registers it. Wherever
/// this stops, a whole version is in place or comes back with [`settle`]. A version that is known not to
/// have opened is not kept: the one before it stays the version to go back to.
///
/// # Errors
///
/// The text of a refusal; the installed version is still there.
pub fn place(
    i: &Installing<'_>,
    verified: &Verified,
    release: &Release,
) -> Result<Registration, String> {
    let _lock = lock(i.paths)?;
    // Somebody else may have installed it while this one waited: put in place twice it would be the version to go back to as well.
    let current = i.paths.current();
    let is_there = release_in(&current).is_some_and(|there| {
        (&there.version, &there.digest, &there.channel)
            == (&release.version, &release.digest, &release.channel)
    });
    if is_there && !release.digest.is_empty() && check_files(&current).is_ok() {
        return register(i.paths, i.name, i.channel.name(), i.now_unix);
    }
    let at = folders(i.paths);
    // An interrupted update comes first: which version is in place, and has it opened?
    swap::settle(&Disk, &at).map_err(|refusal| refused(&refusal))?;
    let installed = match opened::did_not_open(i.paths, i.now_unix, i.is_running) {
        Some(_) => Installed::Goes,
        None => Installed::Kept,
    };
    let put = swap::put_over(&Disk, &at, installed, &mut |into| {
        let disk = |e: std::io::Error| Refusal::disk(into, &e, Why::NotWritable);
        let (entries, program) = match verified.file() {
            Some(file) => (
                package::lay_out(verified.path(), file, into)?,
                file.program.clone(),
            ),
            None => (
                lay_out_unlisted(verified, i.program, into)?,
                i.program.to_string(),
            ),
        };
        write_bytes(&into.join(FILES_FILE), files::record(&entries).as_bytes()).map_err(disk)?;
        let record = Release {
            program,
            ..release.clone()
        };
        write_json(&into.join(RELEASE_FILE), &record).map_err(disk)
    });
    put.map_err(|refusal| refused(&refusal))?;
    opened::forget(i.paths);
    register(i.paths, i.name, i.channel.name(), i.now_unix)
}

/// A file that no list names (a test build without signatures): the bare program, with the hash it had
/// when it was checked.
fn lay_out_unlisted(
    verified: &Verified,
    program: &str,
    into: &Path,
) -> Result<Vec<files::Entry>, Refusal> {
    let path = verified.path();
    let mut source =
        std::fs::File::open(path).map_err(|e| Refusal::disk(path, &e, Why::Damaged))?;
    let entries = package::put_program(&mut source, into, program)?;
    if entries.iter().any(|e| e.sha384 != *verified.sha384()) {
        return Err(Refusal::new(
            Why::Damaged,
            format!("{} changed after it was verified", path.display()),
        ));
    }
    Ok(entries)
}

/// The version of the folder `version`, if one was laid out there.
fn release_in(version: &Path) -> Option<Release> {
    read_json(&version.join(RELEASE_FILE))
}

/// The version that a revert goes back to.
#[must_use]
pub fn previous_release(paths: &AppPaths) -> Option<Release> {
    release_in(&paths.prev())
}

/// Writes `current.json` for the version in `current/`.
fn register(
    paths: &AppPaths,
    name: &str,
    channel: &str,
    now_unix: u64,
) -> Result<Registration, String> {
    let current = paths.current();
    let release = release_in(&current).ok_or_else(|| {
        refused(&Refusal::new(
            Why::Changed,
            format!("{} has no record", current.display()),
        ))
    })?;
    let before: Registration = read_json(&paths.registration()).unwrap_or_default();
    let registration = Registration {
        name: name.to_string(),
        key: paths.key.clone(),
        version: release.version.clone(),
        binary: current
            .join(&release.program)
            .to_string_lossy()
            .into_owned(),
        channel: channel.to_string(),
        size_bytes: folder_bytes(&current),
        updated_unix: now_unix,
        launched_unix: before.launched_unix,
        managed: true,
    };
    write_json(&paths.registration(), &registration)
        .map_err(|e| format!("{}: {e}", paths.registration().display()))?;
    Ok(registration)
}

/// Goes back to the version before. That one is checked against its record first: every file has to be
/// the one that was installed. The version that is left, and the new registration.
///
/// # Errors
///
/// The text of a refusal; the installed version is still there.
pub fn revert(
    paths: &AppPaths,
    name: &str,
    now_unix: u64,
) -> Result<(String, Registration), String> {
    let _lock = lock(paths)?;
    let at = folders(paths);
    let refuse = |refusal: Refusal| refused(&refusal);
    swap::settle(&Disk, &at).map_err(refuse)?;
    if !at.prev().is_dir() {
        return Err(refused(&Refusal::new(
            Why::NoPrevious,
            format!("{name} has one version only"),
        )));
    }
    check_files(&at.prev()).map_err(refuse)?;
    let left = release_in(&at.current())
        .map(|r| r.version)
        .unwrap_or_default();
    let channel = read_json::<Registration>(&paths.registration())
        .map(|r| r.channel)
        .unwrap_or_default();
    swap::back(&Disk, &at).map_err(refuse)?;
    opened::forget(paths);
    register(paths, name, &channel, now_unix).map(|registration| (left, registration))
}

/// Whether the version in `folder` is the one that was installed there.
fn check_files(folder: &Path) -> Result<(), Refusal> {
    // A record of 3,000 files is about 700 KB.
    let record = read_small_text(&folder.join(FILES_FILE), 1 << 20)
        .ok_or_else(|| Refusal::new(Why::Changed, format!("{} has no record", folder.display())))?;
    files::check(folder, &files::read_record(&record)?)
}

/// Finishes or undoes what a process that stopped left in the app's folder, and brings the registration in
/// line. Cheap when there is nothing to do; not while somebody installs.
pub fn settle(paths: &AppPaths) {
    if !paths.install.is_dir() {
        return;
    }
    let Ok(_lock) = lock(paths) else { return };
    match swap::settle(&Disk, &folders(paths)) {
        Ok(Settled::Nothing) => {}
        Ok(Settled::Finished | Settled::Undone) => {
            eprintln!(
                "[update] {}: an update that was interrupted was put right",
                paths.key
            );
        }
        Err(refusal) => {
            eprintln!("[update] {}: {refusal}", paths.key);
            return;
        }
    }
    let Some(registration) = read_json::<Registration>(&paths.registration()) else {
        return;
    };
    let current = paths.current();
    let ours = registration.managed && Path::new(&registration.binary).starts_with(&current);
    let stale = release_in(&current).is_some_and(|r| {
        r.version != registration.version
            || current.join(&r.program) != Path::new(&registration.binary)
    });
    if ours && stale {
        let again = register(
            paths,
            &registration.name,
            &registration.channel,
            registration.updated_unix,
        );
        if let Err(why) = again {
            eprintln!("[update] {}: {why}", paths.key);
        }
    }
}

/// The bytes of every file below `folder`.
#[must_use]
pub fn folder_bytes(folder: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.metadata() {
            Ok(m) if m.is_dir() => folder_bytes(&entry.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

#[cfg(test)]
#[path = "install_test.rs"]
mod tests;
