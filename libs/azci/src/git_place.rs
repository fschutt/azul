//! Brings the folder of a native job to the files of a commit, after another job has used it.
//!
//! What the last job left counts for nothing but time saved: a file that is not of the commit goes, one with other bytes is written anew, and one that is the
//! same stays with its time, so that a build tool does not take it for a new one. Example: a job changed `src/one` and made `src/two`. The next one finds
//! `src/one` as the commit has it, no `src/two`, and `src/three` with the time that it had.
//!
//! No setting of the last job is asked: the `.gitattributes` that say how lines end are those of the commit.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use gix::{
    index::entry::{stat, Mode, Stat},
    objs::Kind as ObjectKind,
    worktree::stack::state::attributes::Source,
};

use crate::{
    git::Trouble,
    git_checkout::{is_program, Lines},
    git_files::{self, Folders},
    git_made::{Files, New},
    git_read::disk,
    git_tree::{Limits, Tree, What},
    git_wire::{Id, KIND},
};

/// How long the files may take to be written.
const LONGEST: Duration = Duration::from_secs(1_800);
/// The largest file whose bytes are compared. A larger one is written anew when its time says that it can be another one.
const LARGEST_COMPARED: u64 = 512 << 20;

fn broken(at: &Path, why: impl ToString) -> Trouble {
    Trouble::Broken { at: at.to_path_buf(), why: why.to_string() }
}

/// Makes `dir` hold the files of `commit` and what `keeps` takes, and writes the index of the new repository. `last` is the index that azci wrote for the job
/// before and kept where no job writes. The answer names what was kept beside the files of the commit.
pub fn bring(new: &New, dir: &Path, commit: Id, last: Option<&Path>, keeps: &dyn Fn(&Path) -> bool) -> Result<Vec<PathBuf>, Trouble> {
    let reader = new.reader(Some(dir))?;
    let tree = Tree::of(&reader.objects, commit, &Limits::default()).map_err(|why| broken(dir, why))?;
    let kept = swept(dir, &tree, keeps)?;
    let known = Known::of(last, &tree);
    let mut lines = Lines::of(&reader, commit, Source::IdMapping)?;
    let mut missing = BTreeMap::new();
    for (path, what) in &tree.0 {
        let place = dir.join(path);
        let is_there = match fs::symlink_metadata(&place) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => return Err(disk(&place)(e).into()),
            Ok(meta) => match what {
                What::Module(_) => false,
                What::Link(target) if meta.is_symlink() => fs::read_link(&place).is_ok_and(|to| to.as_path() == Path::new(target)),
                // where a link is a file with the way in it
                What::Link(target) => cfg!(not(unix)) && fs::read(&place).is_ok_and(|text| text == target.as_bytes()),
                What::File(id) | What::Program(id) => {
                    let is_right = meta.is_file() && (cfg!(not(unix)) || is_program(&meta) == matches!(what, What::Program(_)));
                    is_right && (known.is_same(path, *id, &place) || {
                        let (_, size) = reader.objects.about(*id, path).map_err(|why| broken(dir, why))?;
                        size <= LARGEST_COMPARED && meta.len() <= LARGEST_COMPARED && {
                            let content = reader.objects.read(*id, ObjectKind::Blob, LARGEST_COMPARED, path).map_err(|why| broken(dir, why))?;
                            let wanted = lines.on_disk(path, content).map_err(|why| broken(&place, why))?;
                            // a file that the job closed is not readable, and is written anew
                            fs::read(&place).is_ok_and(|there| there == wanted)
                        }
                    })
                }
            },
        };
        if !is_there {
            crate::own_lane::remove_tree(&place).map_err(|why| broken(dir, why))?;
            missing.insert(path.clone(), what.clone());
        }
    }
    git_files::write_into(&reader.objects, &Tree(missing), dir, LONGEST, Folders::AreThere, &mut |path, content| lines.on_disk(path, content)).map_err(|why| broken(dir, why))?;
    new.on_commit(commit)?;
    new.list(dir, commit, Files::AreOfTheCommit)?;
    Ok(kept)
}

/// Removes what is not of the commit, a folder as a whole. A folder of the commit that is something else by now goes too, and so does what lies in the
/// folder of a submodule: azci fetches none.
fn swept(dir: &Path, tree: &Tree, keeps: &dyn Fn(&Path) -> bool) -> Result<Vec<PathBuf>, Trouble> {
    let folders: BTreeSet<&Path> = tree.0.keys().flat_map(|path| Path::new(path).ancestors().skip(1)).filter(|folder| !folder.as_os_str().is_empty()).collect();
    let mut kept = Vec::new();
    let mut open = vec![PathBuf::new()];
    while let Some(folder) = open.pop() {
        let place = dir.join(&folder);
        for entry in fs::read_dir(&place).map_err(disk(&place))? {
            let entry = entry.map_err(disk(&place))?;
            let path = folder.join(entry.file_name());
            if path == Path::new(".git") {
                continue;
            }
            let is_folder = entry.file_type().map_err(disk(&place))?.is_dir();
            let of_the_commit = path.to_str().and_then(|path| tree.0.get(&path.replace(std::path::MAIN_SEPARATOR, "/")));
            match of_the_commit {
                // `bring` looks into it
                Some(What::File(_) | What::Program(_) | What::Link(_)) if !is_folder => continue,
                Some(_) => {}
                None if is_folder && folders.contains(path.as_path()) => {
                    open.push(path);
                    continue;
                }
                None if keeps(&entry.path()) => {
                    kept.push(path);
                    continue;
                }
                None => {}
            }
            crate::own_lane::remove_tree(&entry.path()).map_err(|why| broken(dir, why))?;
        }
    }
    kept.sort();
    Ok(kept)
}

/// What the index of the job before says about the files: size and times at the moment when azci had written them.
struct Known(Option<gix::index::File>);

impl Known {
    fn of(last: Option<&Path>, tree: &Tree) -> Known {
        // an index that cannot be read saves no time, and each file is read
        let index = last.and_then(|last| gix::index::File::at(last, KIND, false, gix::index::decode::Options::default()).ok());
        // with other rules for the ends of lines the same file of the commit has other bytes on the disk
        let is_rule = |path: &str| path.rsplit('/').next() == Some(".gitattributes");
        let same_rules = |index: &gix::index::File| {
            let before: BTreeSet<(String, Id)> = index.entries().iter().map(|entry| (entry.path(index).to_string(), Id::of(entry.id))).filter(|(path, _)| is_rule(path)).collect();
            let now: BTreeSet<(String, Id)> = tree.0.iter().filter_map(|(path, what)| match what {
                What::File(id) | What::Program(id) if is_rule(path) => Some((path.clone(), *id)),
                _ => None,
            }).collect();
            before == now
        };
        Known(index.filter(same_rules))
    }

    /// Whether the file is the one that azci wrote for this object, and nobody has touched it since.
    fn is_same(&self, path: &str, id: Id, place: &Path) -> bool {
        let Some(index) = &self.0 else { return false };
        let Some(entry) = index.entry_by_path(path.into()) else { return false };
        let is_file = entry.mode == Mode::FILE || entry.mode == Mode::FILE_EXECUTABLE;
        // each part counts, also the time at which its rights or its name changed: a job cannot set that one
        let strict = stat::Options { trust_ctime: true, check_stat: true, use_nsec: true, use_stdev: false };
        let now = gix::index::fs::Metadata::from_path_no_follow(place).ok().and_then(|meta| Stat::from_fs(&meta).ok());
        is_file && Id::of(entry.id) == id && !entry.stat.is_racy(index.timestamp(), strict) && now.is_some_and(|now| entry.stat.matches(&now, strict))
    }
}

#[cfg(test)]
#[path = "git_place_test.rs"]
mod tests;
