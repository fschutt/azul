//! No app outlives its runner. Three things see to it, each for what the one before cannot:
//!
//! - The system ends the process of an app when the thread of the runner that started it is gone, however it went (a crash, `kill -9`):
//!   [`crate::sys::own_group`] asks for that on Linux.
//! - What an app itself started is not covered by it, and no other system has it. So each process is written down ([`Note`]) with its number
//!   and the moment it started, and the next runner of the same home ends the groups that still stand there ([`sweep`]) before it starts
//!   anything. The moment tells a process from another one that got its number later.
//! - The service manager ends the whole control group of the service.
//!
//! One home has one runner at a time ([`claim`]), so a sweep never meets the apps of a runner that is alive.

use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};

use azul_storage::beneath::theirs;

use crate::sys;

/// The folder of the notes, in the folder of a version, where no app writes ([`crate::mounts::run_dir`]).
static NOTES: &str = "processes";
/// The notes that releases up to 0.3.2 wrote into the folders of the sites. This runner has its own elsewhere ([`crate::notes`]).
static OLD_NOTES: [&str; 2] = [".azrun-folder", ".azrun-full"];

/// The moment a process started, in ticks since the machine did; `None` when it is gone, or on a system without `/proc`.
#[must_use]
pub fn started_at(pid: u32) -> Option<u64> {
    let text = crate::room::text_of(format!("/proc/{pid}/stat")).ok()?;
    // The name of the program stands in parentheses and may hold anything; the fields are counted after the last one.
    let (_, rest) = text.rsplit_once(')')?;
    let mut fields = rest.split_whitespace();
    // A process that has ended and was not waited for is `Z`.
    if fields.next()? == "Z" {
        return None;
    }
    fields.nth(18)?.parse().ok()
}

/// A process that is written down until this is dropped.
#[derive(Debug)]
pub struct Note {
    path: PathBuf,
}

impl Note {
    /// Writes down the process `pid` in the folder of its version. A disk that takes no note is no reason to stop the app.
    #[must_use]
    pub fn write(run_dir: &Path, pid: u32) -> Option<Note> {
        let started = started_at(pid)?;
        let dir = run_dir.join(NOTES);
        fs::create_dir_all(&dir).ok()?;
        let path = dir.join(pid.to_string());
        fs::write(&path, started.to_string()).ok()?;
        Some(Note { path })
    }
}

impl Drop for Note {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Takes the home for this runner; it is free again when the file is dropped, or when the process ends in any way.
///
/// # Errors
///
/// A sentence when another runner has it, or the file cannot be made.
pub fn claim(home: &Path) -> Result<File, String> {
    let path = home.join("azrun.lock");
    let file = File::options().create(true).truncate(false).write(true).open(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    file.try_lock().map_err(|_| format!("{} is the home of another azrun that runs", home.display()))?;
    Ok(file)
}

/// Ends every process that an earlier runner of `home` wrote down and that is still there, with all it started. Returns how many.
/// The caller holds the home ([`claim`]).
#[must_use]
pub fn sweep(home: &Path) -> usize {
    let dirs = |path: &Path| fs::read_dir(path).into_iter().flatten().flatten().map(|entry| entry.path()).collect::<Vec<PathBuf>>();
    let mut ended = 0;
    for version in dirs(&home.join("apps")).iter().flat_map(|site| dirs(site)) {
        for note in dirs(&version.join(NOTES)) {
            let pid = note.file_name().and_then(|name| name.to_str()).and_then(|name| name.parse::<u32>().ok());
            let started = fs::read_to_string(&note).ok().and_then(|text| text.trim().parse::<u64>().ok());
            if let (Some(pid), Some(started)) = (pid, started) {
                // The group has the number of the process that led it. When that one is gone and its number is free, the rest of its
                // group may still be there; the system gives the number to nobody while a group has it.
                let same = match started_at(pid) {
                    Some(now) => now == started,
                    None => !sys::alive(pid),
                };
                if same && sys::group_alive(pid) {
                    sys::signal_group(pid, true);
                    ended += 1;
                }
            }
            let _ = fs::remove_file(&note);
        }
    }
    // A site that was full before the update would read `.azrun-full` in its folder and refuse every upload from then on, also with room again.
    for folder in dirs(&home.join("mounts")).iter().flat_map(|site| dirs(site)) {
        let Ok(folder) = theirs::Folder::open(&folder) else { continue };
        for name in OLD_NOTES {
            // drop: in most folders there is none; what cannot be taken away is an ordinary file of the site from now on
            let _ = folder.remove_file(name);
        }
    }
    // No preview runs now, and what one worked on is thrown away when it ends. The housekeeping deletes it.
    crate::mounts::set_aside(home, &home.join("previews"));
    // Earlier releases had the folders of the versions here, with their secrets, and an app could write all of its own.
    // drop: on most servers there is none, and one that stays is read by nobody
    let _ = fs::remove_dir_all(home.join("run"));
    ended
}

#[cfg(test)]
#[path = "leftover_test.rs"]
mod tests;
