//! The files of a job on a Mac: they are copied into the folder of its box, and what the job changed is copied back. On APFS a copy takes no room until
//! one of the two changes.
//!
//! A link that the job made is not followed. Example: the job puts a link to `~/.ssh` in the place of its folder `out`; azci then does not read or write
//! in `~/.ssh`. And all programs of the job have ended whenever azci reads or writes its folder.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
};

use azlin_beneath::{InnerLink, Rel, WhyGit};

use crate::{fsio, own_limits::Limits};

/// The most names of files that are told one by one.
const MOST_TOLD: usize = 20;

/// Sets the bits of a file and looks at them again: macOS can say "done" and leave a bit away.
#[cfg(unix)]
pub fn set_bits(path: &Path, mode: u32) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, PermissionsExt::from_mode(mode)).map_err(|e| fsio::io_error(path, &e))?;
    let has = fs::metadata(path).map_err(|e| fsio::io_error(path, &e))?.permissions().mode() & 0o7777;
    if has == mode { Ok(()) } else { Err(format!("{}: its rights are {has:o} and not {mode:o}", path.display())) }
}

/// Whether the group of the job user gets the files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opens {
    ForGroup,
    No,
}

/// What a file or a folder gets when it is opened for the group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bits {
    person: u32,
    group: u32,
}

impl Bits {
    pub const FOLDER: Bits = Bits { person: 0o700, group: 0o070 };
    pub const FILE: Bits = Bits { person: 0o600, group: 0o060 };
    pub const PROGRAM: Bits = Bits { person: 0o700, group: 0o070 };
}

pub fn opened(path: &Path, opens: Opens, bits: Bits) -> Result<(), String> {
    let mode = match opens {
        Opens::ForGroup => bits.person | bits.group,
        Opens::No => bits.person,
    };
    #[cfg(unix)]
    set_bits(path, mode)?;
    #[cfg(not(unix))]
    // drop: a path and a number, and only unix has bits for them
    let _ = (path, mode);
    Ok(())
}

/// What a file was right after it was copied in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Seen {
    Folder,
    Link(PathBuf),
    /// The inode and the time that no program can set are in it: a file that the job wrote anew is another one, whatever it says of itself.
    File { size: u64, inode: u64, touched: (i64, i64) },
    Other,
}

#[cfg(unix)]
fn seen(path: &Path, meta: &fs::Metadata) -> Result<Seen, String> {
    use std::os::unix::fs::MetadataExt;
    Ok(if meta.is_dir() {
        Seen::Folder
    } else if meta.is_file() {
        Seen::File { size: meta.len(), inode: meta.ino(), touched: (meta.ctime(), meta.ctime_nsec()) }
    } else if meta.file_type().is_symlink() {
        Seen::Link(fs::read_link(path).map_err(|e| fsio::io_error(path, &e))?)
    } else {
        Seen::Other
    })
}

#[cfg(not(unix))]
fn seen(_: &Path, _: &fs::Metadata) -> Result<Seen, String> {
    Err("this system has no such box".to_string())
}

pub type List = BTreeMap<PathBuf, Seen>;

/// Everything below a folder, by its path there, a folder before what is in it.
pub fn all_below(top: &Path, most: u64) -> Result<List, String> {
    let mut list = List::new();
    let mut todo = vec![PathBuf::new()];
    while let Some(below) = todo.pop() {
        let at = top.join(&below);
        for entry in fs::read_dir(&at).map_err(|e| fsio::io_error(&at, &e))? {
            let entry = entry.map_err(|e| fsio::io_error(&at, &e))?;
            let (path, rel) = (entry.path(), below.join(entry.file_name()));
            let meta = fs::symlink_metadata(&path).map_err(|e| fsio::io_error(&path, &e))?;
            let what = seen(&path, &meta)?;
            if what == Seen::Folder {
                todo.push(rel.clone());
            }
            list.insert(rel, what);
            if list.len() as u64 > most {
                return Err(format!("more than {most} files"));
            }
        }
    }
    Ok(list)
}

#[cfg(unix)]
fn link_to(target: &Path, at: &Path) -> Result<(), String> {
    std::os::unix::fs::symlink(target, at).map_err(|e| fsio::io_error(at, &e))
}

#[cfg(not(unix))]
fn link_to(_: &Path, at: &Path) -> Result<(), String> {
    Err(format!("{}: no links here", at.display()))
}

/// Copies the files of the job into its folder. On APFS a copy takes no room until one of the two changes. What the job then finds there.
pub fn copied_in(from: &Path, to: &Path, opens: Opens) -> Result<List, String> {
    for (rel, what) in all_below(from, u64::MAX)? {
        one_in(&from.join(&rel), &to.join(&rel), &what, opens)?;
    }
    all_below(to, u64::MAX)
}

/// Copies one entry in. `new` does not exist yet.
fn one_in(old: &Path, new: &Path, what: &Seen, opens: Opens) -> Result<(), String> {
    match what {
        Seen::Folder => {
            fs::create_dir(new).map_err(|e| fsio::io_error(new, &e))?;
            opened(new, opens, Bits::FOLDER)
        }
        Seen::Link(target) => link_to(target, new),
        Seen::File { .. } => {
            fs::copy(old, new).map_err(|e| fsio::io_error(old, &e))?;
            #[cfg(unix)]
            let runs = std::os::unix::fs::PermissionsExt::mode(&fs::metadata(new).map_err(|e| fsio::io_error(new, &e))?.permissions()) & 0o100 != 0;
            #[cfg(not(unix))]
            let runs = false;
            opened(new, opens, if runs { Bits::PROGRAM } else { Bits::FILE })
        }
        // a pipe or a socket belongs to the program that made it
        Seen::Other => Ok(()),
    }
}

/// The text of a link that the job made at `rel`, when it stays in the folder whatever other links the job made. The rule and an example with two links
/// that only together lead out are in `libs/beneath/src/link.rs`.
fn inner_link(rel: &Path, target: &Path) -> Result<InnerLink, String> {
    // it may name files of the repository: that one belongs to the job, and git runs in it only behind the locks
    let at = Rel::parse_with_git(rel, WhyGit::RepositoryOfTheJob).map_err(|why| why.to_string())?;
    InnerLink::read(&at, target).map_err(|why| why.to_string())
}

/// The most links that one path may go through, as on the disk.
const MOST_LINKS: usize = 32;

/// Where the disk ends when it follows `target` from the folder `at`, both below `top`. `None`: outside of `top`, or in a circle. Each name is asked of the
/// disk, so `DOCS` finds the link `docs` on a disk for which both are one name. A name that is not there yet counts as a plain one: whoever writes to it
/// later makes it in that place.
fn lands(top: &Path, at: &Path, target: &Path, links: &mut usize) -> Option<PathBuf> {
    let mut at = at.to_path_buf();
    for part in target.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if at == top || !at.pop() {
                    return None;
                }
            }
            Component::Normal(name) => {
                let next = at.join(name);
                at = match fs::symlink_metadata(&next) {
                    Ok(meta) if meta.file_type().is_symlink() => {
                        *links = links.checked_sub(1)?;
                        lands(top, &at, &fs::read_link(&next).ok()?, links)?
                    }
                    Ok(_) | Err(_) => next,
                };
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(at)
}

/// Makes the links that the job made, and takes those away again whose way leads out of the folder. A job alone cannot make such a link ([`inner_link`]). It
/// can name one of the person: `docs -> /Users/me/notes` stands in the checkout, and the job makes `mine -> docs/diary`.
fn links_out(to: &Path, links: &[(&PathBuf, InnerLink)], left: &mut Vec<String>) -> Result<(), String> {
    for (rel, link) in links {
        let at = to.join(rel);
        gone(&at, fs::symlink_metadata(&at).is_ok())?;
        link_to(Path::new(link.text()), &at)?;
    }
    // when all of them stand: one can go through another that comes later in the list
    let out: Vec<&PathBuf> = links.iter().map(|(rel, _)| *rel).filter(|rel| lands(to, to, rel, &mut MOST_LINKS.clone()).is_none()).collect();
    for rel in out {
        gone(&to.join(rel), true)?;
        left.push(format!("{}: a link whose way goes through one that leads out of the folder", rel.display()));
    }
    Ok(())
}

/// Copies what the job changed back to `to`. All programs of the job have ended, so the files stay the same while they are read.
/// Gives the names of what was left behind.
pub fn taken_out(from: &Path, to: &Path, before: &List, limits: Limits) -> Result<Vec<String>, String> {
    let now = all_below(from, limits.files)?;
    let names = names_of(from, &now)?;
    let mut left = Vec::new();
    let mut room = limits.disk << 20;
    let mut links = Vec::new();
    let changed: BTreeSet<&PathBuf> = now.iter().filter(|(rel, what)| before.get(*rel) != Some(what)).map(|(rel, _)| rel).collect();
    for rel in changed {
        let (new, at) = (from.join(rel), to.join(rel));
        if let Some(link) = link_on_the_way(to, rel) {
            left.push(format!("{}: {} is a link", rel.display(), link.display()));
            continue;
        }
        let there = fs::symlink_metadata(&at).ok();
        let folder_there = there.as_ref().is_some_and(fs::Metadata::is_dir);
        match &now[rel] {
            Seen::Folder if folder_there => {}
            Seen::Folder => {
                gone(&at, there.is_some())?;
                fs::create_dir(&at).map_err(|e| fsio::io_error(&at, &e))?;
            }
            Seen::Link(_) | Seen::File { .. } if folder_there => left.push(format!("{}: a folder of this name is here", rel.display())),
            Seen::Link(target) => match inner_link(rel, target) {
                Ok(link) => links.push((rel, link)),
                Err(why) => left.push(format!("{}: {why}", rel.display())),
            },
            Seen::File { inode, .. } if names.get(inode).is_some_and(|names| *names == Names::AlsoOutside) => {
                left.push(format!("{}: the file has another name outside of the folder", rel.display()));
            }
            Seen::File { size, .. } => {
                room = room.checked_sub(*size).ok_or("the files are more than the job may have")?;
                gone(&at, there.is_some())?;
                if let Err(e) = fs::copy(&new, &at) {
                    left.push(format!("{}: {e}", rel.display()));
                    continue;
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let mode = fs::symlink_metadata(&new).map_err(|e| fsio::io_error(&new, &e))?.permissions().mode() & 0o755 | 0o600;
                    fs::set_permissions(&at, fs::Permissions::from_mode(mode)).map_err(|e| fsio::io_error(&at, &e))?;
                }
            }
            Seen::Other => left.push(format!("{}: no file, no folder and no link", rel.display())),
        }
    }
    links_out(to, &links, &mut left)?;
    let more = left.len().saturating_sub(MOST_TOLD);
    left.truncate(MOST_TOLD);
    let mut told: Vec<String> = left.into_iter().map(|line| format!("not taken from the job: {line}")).collect();
    if more > 0 {
        told.push(format!("not taken from the job: {more} more"));
    }
    Ok(told)
}

fn gone(at: &Path, there: bool) -> Result<(), String> {
    if there { fs::remove_file(at).map_err(|e| fsio::io_error(at, &e)) } else { Ok(()) }
}

/// The first folder on the way to `rel` that is a link.
fn link_on_the_way(top: &Path, rel: &Path) -> Option<PathBuf> {
    let mut at = PathBuf::new();
    for part in rel.parent()?.components() {
        at.push(part);
        if fs::symlink_metadata(top.join(&at)).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Some(at);
        }
    }
    None
}

/// Where the names of a file lie.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Names {
    AllInside,
    /// The job has given a file of somebody else a name in its folder, or its own file one outside.
    AlsoOutside,
}

/// Of each file, whether all of its names are in the folder.
#[cfg(unix)]
fn names_of(top: &Path, list: &List) -> Result<BTreeMap<u64, Names>, String> {
    use std::os::unix::fs::MetadataExt;
    let mut inside: BTreeMap<u64, (u64, u64)> = BTreeMap::new();
    for (rel, what) in list {
        if let Seen::File { inode, .. } = what {
            let path = top.join(rel);
            let all = fs::symlink_metadata(&path).map_err(|e| fsio::io_error(&path, &e))?.nlink();
            let entry = inside.entry(*inode).or_insert((0, all));
            entry.0 += 1;
        }
    }
    Ok(inside.into_iter().map(|(inode, (found, all))| (inode, if found >= all { Names::AllInside } else { Names::AlsoOutside })).collect())
}

#[cfg(not(unix))]
fn names_of(_: &Path, _: &List) -> Result<BTreeMap<u64, Names>, String> {
    Ok(BTreeMap::new())
}

/// Takes away outside what the job took away inside. A folder goes only when it is empty by then: a file that the person put there meanwhile stays.
pub fn taken_away(from: &Path, to: &Path, before: &List) -> Result<(), String> {
    // a folder comes before what is in it, so backwards what is in it goes first
    for (rel, was) in before.iter().rev() {
        if fs::symlink_metadata(from.join(rel)).is_ok() || link_on_the_way(from, rel).is_some() || link_on_the_way(to, rel).is_some() {
            continue;
        }
        let at = to.join(rel);
        let Ok(there) = fs::symlink_metadata(&at) else { continue };
        let done = match (was, there.is_dir()) {
            (Seen::Folder, true) if fs::read_dir(&at).is_ok_and(|mut entries| entries.next().is_none()) => fs::remove_dir(&at),
            (Seen::File { .. } | Seen::Link(_), false) => fs::remove_file(&at),
            (Seen::Folder | Seen::File { .. } | Seen::Link(_) | Seen::Other, true | false) => Ok(()),
        };
        done.map_err(|e| fsio::io_error(&at, &e))?;
    }
    Ok(())
}

/// Copies in what changed outside since `before`, and takes away inside what is gone there. A step that put a link in the place of a folder on the way
/// gets an error and no more files: azci would write where the link leads.
pub fn carried_in(from: &Path, to: &Path, before: &List, opens: Opens) -> Result<(), String> {
    let now = all_below(from, u64::MAX)?;
    let way = |rel: &Path| match link_on_the_way(to, rel) {
        Some(link) => Err(format!("{}: a step put a link in the place of {}", rel.display(), link.display())),
        None => Ok(()),
    };
    for (rel, was) in before.iter().rev().filter(|(rel, _)| !now.contains_key(*rel)) {
        way(rel)?;
        let at = to.join(rel);
        let Ok(there) = fs::symlink_metadata(&at) else { continue };
        match (was, there.is_dir()) {
            // the job can have more in it
            (Seen::Folder, true) if fs::read_dir(&at).is_ok_and(|mut entries| entries.next().is_none()) => fs::remove_dir(&at).map_err(|e| fsio::io_error(&at, &e))?,
            (Seen::File { .. } | Seen::Link(_), false) => gone(&at, true)?,
            (Seen::Folder | Seen::File { .. } | Seen::Link(_) | Seen::Other, true | false) => {}
        }
    }
    for (rel, what) in now.iter().filter(|(rel, what)| before.get(*rel) != Some(what)) {
        way(rel)?;
        let at = to.join(rel);
        let there = fs::symlink_metadata(&at).ok();
        match (what, there.as_ref().is_some_and(fs::Metadata::is_dir)) {
            (Seen::Folder, true) => continue,
            (Seen::File { .. } | Seen::Link(_), true) => return Err(format!("{}: a step made a folder of this name", rel.display())),
            (Seen::Folder | Seen::File { .. } | Seen::Link(_), false) => gone(&at, there.is_some())?,
            (Seen::Other, true | false) => continue,
        }
        one_in(&from.join(rel), &at, what, opens)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "mac_files_test.rs"]
mod tests;
