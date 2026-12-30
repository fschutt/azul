//! What becomes of the files of an artifact: taken out of the work folder of a job, moved to the folder that keeps them, and given to a later job.
//!
//! All of this runs in the process of [`crate::file_worker`], whose lock opens the two folders of the task. The names come from a job, and a program of it
//! can still run: files are opened through open folders (`step_read`, `step_place`), and an artifact holds files and folders only.

use std::{fs, io, path::Path};

use serde::{Deserialize, Serialize};

use crate::{
    disk_names::{self, DiskNames},
    file_worker::Tell,
    fsio::io_error,
    step_place::{self, Whose},
    upload_paths::{self, Hidden, Seen},
};

/// The most bytes of one artifact.
pub(crate) const MOST_BYTES: u64 = 4 << 30;

/// What an `upload-artifact` took.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Taken {
    pub files: usize,
    /// These stayed out, see [`upload_paths::Chosen`].
    pub hidden: usize,
    pub broken: usize,
    pub system: usize,
    /// The first link to a folder out of the folder of the job, and how many there are.
    pub outside: Option<(String, usize)>,
}

/// Copies the files that `lines` take in the work folder into the folder `into`, which is new.
pub(crate) fn take(work: &Path, into: &Path, lines: &[String], hidden: Hidden, seen: Seen, tell: &mut dyn FnMut(Tell)) -> Result<Taken, String> {
    let chosen = upload_paths::choose(work, lines, hidden, seen).map_err(|why| why.text())?;
    if chosen.files.iter().map(|(file, _)| fs::metadata(file).map_or(0, |meta| meta.len())).sum::<u64>() > MOST_BYTES {
        return Err(format!("the artifact is larger than {MOST_BYTES} bytes"));
    }
    let mut room = MOST_BYTES;
    // only files come here, so there is no link to write through
    let mut names = DiskNames::of(into);
    for (file, place) in &chosen.files {
        tell(Tell::Entry);
        take_one(work, file, into, place, &mut names, &mut room).map_err(|why| format!("copying {}: {why}", file.display()))?;
    }
    let outside = chosen.outside.first().map(|link| (link.display().to_string(), chosen.outside.len()));
    Ok(Taken { files: chosen.files.len(), hidden: chosen.hidden, broken: chosen.broken, system: chosen.system, outside })
}

/// Copies one file. `from` is its real place ([`upload_paths::Chosen`]), so a link on the way there is one that came since, and it is refused.
fn take_one(work: &Path, from: &Path, into: &Path, place: &str, names: &mut DiskNames, room: &mut u64) -> Result<(), String> {
    names.check(place, disk_names::Kind::Single)?;
    let to = into.join(place);
    if let Some(folder) = to.parent() {
        fs::create_dir_all(folder).map_err(|e| io_error(folder, &e))?;
    }
    let out = || format!("{} leads out of the job's folder", from.display());
    let name = from.strip_prefix(work).map_err(|_| out())?.to_str().ok_or_else(out)?;
    crate::step_read::file(work, &name.replace('\\', "/"))?.copy_to(&to, room)?;
    names.placed(place)
}

/// Copies everything in the folder `from` into the folder `to` of the work folder, or into the work folder itself where `to` is empty. A step before this
/// one can have left a link there that names any place of this machine, so every file goes through open folders.
pub(crate) fn give(from: &Path, work: &Path, to: &str, tell: &mut dyn FnMut(Tell)) -> Result<(), String> {
    if !to.is_empty() {
        // an artifact without a file still makes its folder
        step_place::copy_below(work, to, from, Whose::Azci)?;
    }
    for (path, _) in all_in(from)? {
        tell(Tell::Entry);
        step_place::copy_below(work, &step_place::joined(to, &path), &from.join(&path), Whose::Azci)?;
    }
    Ok(())
}

/// Moves the files of an artifact into the folder `name` of `into`, which is there. `into` can lie in the checkout, and a link there is refused: `site` can
/// lead to a folder of the person. The answer is how many files of a `.git` stayed out of a checkout.
pub(crate) fn move_into(from: &Path, into: &Path, name: &str, whose: Whose, tell: &mut dyn FnMut(Tell)) -> Result<usize, String> {
    let mut of_git = 0;
    for (path, kind) in all_in(from)? {
        tell(Tell::Entry);
        let (source, place) = (from.join(&path), step_place::joined(name, &path));
        match kind {
            Kind::File if whose == Whose::Person && step_place::names_git(&path) => of_git += 1,
            Kind::Folder if whose == Whose::Person && step_place::names_git(&path) => {}
            Kind::Folder => step_place::copy_below(into, &place, &source, whose)?,
            Kind::File => step_place::place_below(into, &place, &source, whose)?,
        }
    }
    Ok(of_git)
}

/// A file that goes out of a folder of a run to a place that the person named.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Handed {
    /// The path in the folder it comes from.
    pub from: String,
    /// The path in the other one, for example `build/app/index.html`.
    pub to: String,
    /// What the list of the run says of its bytes, `sha384:<hex>`.
    pub digest: String,
}

/// Copies each of `files` when it is the file that the job made, and reads the copy again: what a full or a broken disk kept is not taken for the file. Each
/// one that is in its place is told by its name. The names are those of a job, and `to` can be a checkout with links in it.
pub(crate) fn hand_over(from: &Path, to: &Path, files: &[String], tell: &mut dyn FnMut(Tell)) -> Result<(), String> {
    let digest_of = |root: &Path, path: &str| crate::replicate::sha384_of_reader(crate::step_read::file(root, path)?.bytes());
    let mut names = DiskNames::of(to);
    for file in files {
        tell(Tell::Entry);
        let file: Handed = serde_json::from_str(file).map_err(|e| e.to_string())?;
        let failed = |why: String| format!("{}: {why}", file.to);
        names.check(&file.to, disk_names::Kind::Single)?;
        if digest_of(from, &file.from).map_err(failed)? != file.digest {
            return Err(failed("the file is not the one the job made (its digest differs)".to_string()));
        }
        step_place::copy_below(to, &file.to, &from.join(&file.from), Whose::Person).map_err(failed)?;
        if digest_of(to, &file.to).map_err(failed)? != file.digest {
            return Err(failed("the copy differs from the file".to_string()));
        }
        names.placed(&file.to)?;
        tell(Tell::Name(file.to));
    }
    Ok(())
}

/// What an artifact holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Folder,
    File,
}

/// Everything in a folder, each folder before what is in it. What cannot be read ends the list with an error: an artifact with a file missing is worse than
/// none. So does a link, a pipe or a device.
pub(crate) fn all_in(root: &Path) -> Result<Vec<(String, Kind)>, String> {
    let mut found = Vec::new();
    let mut folders = vec![String::new()];
    while let Some(folder) = folders.pop() {
        let at = root.join(&folder);
        let failed = |e: io::Error| io_error(&at, &e);
        for entry in fs::read_dir(&at).map_err(failed)? {
            let entry = entry.map_err(failed)?;
            let name = entry.file_name();
            let name = name.to_str().ok_or_else(|| format!("{}: the name has bytes outside UTF-8", entry.path().display()))?;
            let path = step_place::joined(&folder, name);
            let kind = entry.file_type().map_err(failed)?;
            if kind.is_dir() {
                folders.push(path.clone());
                found.push((path, Kind::Folder));
            } else if kind.is_file() {
                found.push((path, Kind::File));
            } else {
                let what = if kind.is_symlink() { "a link" } else { "no file and no folder" };
                return Err(format!("{path} is {what}: an artifact holds files and folders only"));
            }
        }
    }
    found.sort_unstable_by(|(one, _), (other, _)| one.cmp(other));
    Ok(found)
}

#[cfg(test)]
#[path = "artifact_files_test.rs"]
mod tests;
