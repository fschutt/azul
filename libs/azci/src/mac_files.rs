//! The files of a job on a Mac: they are copied into the folder of its box, and what the job changed is copied back. On APFS a copy takes no room until
//! one of the two changes.
//!
//! A link that the job made is not followed. Example: the job puts a link to `~/.ssh` in the place of its folder `out`, or in the place of the whole folder
//! of its files; azci then does not read or write in `~/.ssh`. For that the folder is opened before the first program of the job starts ([`Foreign`]), and
//! each step goes from the open folder to one name in it. This also holds while a program of the job still runs, which can be when it runs as the person
//! (`mac_box.rs`).

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
};

use azlin_beneath::{theirs::Refused, Copying, Foreign, InnerLink, Kind, Over, Rel, Stat, Stopped, Time, Walked, WhyGit};

use crate::own_limits::Limits;

/// The most names of files that are told one by one.
const MOST_TOLD: usize = 20;

/// Sets the bits of a file and looks at them again: macOS can say "done" and leave a bit away.
#[cfg(unix)]
pub fn set_bits(path: &Path, mode: u32) -> Result<(), String> {
    use crate::fsio;
    use std::{fs, os::unix::fs::PermissionsExt};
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

    pub fn mode(self, opens: Opens) -> u32 {
        match opens {
            Opens::ForGroup => self.person | self.group,
            Opens::No => self.person,
        }
    }
}

/// Gives a file or a folder of azci its rights, where no program of a job can write. In the folder of the files it is [`opened_in`].
pub fn opened(path: &Path, opens: Opens, bits: Bits) -> Result<(), String> {
    let mode = bits.mode(opens);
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
    /// Its number on the disk and the time that no program can set are in it: a file that the job wrote anew is another one, whatever it says of itself.
    File(Stat),
    Other,
}

pub type List = BTreeMap<PathBuf, Seen>;

/// The path of an entry below the folder. It may name files of the repository: that one belongs to the job, and git runs in it only behind the locks.
pub fn rel(path: &Path) -> Result<Rel, String> {
    Rel::parse_with_git(path, WhyGit::RepositoryOfTheJob).map_err(|why| why.to_string())
}

/// Everything below a folder, by its path there, a folder before what is in it. What cannot be looked at is an error: nobody may take it for missing.
pub fn all_below(top: &Foreign, most: u64) -> Result<List, String> {
    let mut list = List::new();
    let steps = usize::try_from(most).unwrap_or(usize::MAX);
    for step in top.walk(steps, Some(WhyGit::RepositoryOfTheJob)).map_err(|why| why.to_string())? {
        match step {
            Walked::Entry(at, stat) => {
                let what = match stat.kind {
                    Kind::Dir => Seen::Folder,
                    Kind::File => Seen::File(stat),
                    Kind::Link => Seen::Link(top.link_text(&at).map_err(|why| why.to_string())?.into()),
                    Kind::Fifo | Kind::Socket | Kind::Device | Kind::Other => Seen::Other,
                };
                list.insert(at.names().collect(), what);
            }
            Walked::LeftOut(entry) => return Err(entry.to_string()),
            Walked::TooMany => return Err(format!("more than {most} files")),
        }
    }
    Ok(list)
}

/// Copies the files of the job into its folder. On APFS a copy takes no room until one of the two changes. What the job then finds there.
pub fn copied_in(from: &Foreign, to: &Foreign, opens: Opens) -> Result<List, String> {
    for (path, what) in all_below(from, u64::MAX)? {
        one_in(from, to, &path, &what, opens)?;
    }
    all_below(to, u64::MAX)
}

/// A copy keeps the time of its source: cargo and make build a file again that is newer than what they made of it.
fn copying(over: Over) -> Copying {
    Copying { over, time: Time::OfSource, folders: 0o700, most: u64::MAX }
}

/// Copies one entry in. A file or a link of its name is replaced, and a folder in the place of a file is an error.
fn one_in(from: &Foreign, to: &Foreign, path: &Path, what: &Seen, opens: Opens) -> Result<(), String> {
    let at = rel(path)?;
    let failed = |why: Stopped| why.to_string();
    let bits = match what {
        Seen::Folder => {
            from.copy_to(&at, to, &at, copying(Over::Goes)).map_err(failed)?;
            Bits::FOLDER
        }
        Seen::Link(target) => return to.link(&at, target.as_os_str(), 0o700).map_err(failed),
        Seen::File(stat) => {
            from.copy_to(&at, to, &at, copying(Over::Stays)).map_err(failed)?;
            if stat.executable() { Bits::PROGRAM } else { Bits::FILE }
        }
        // a pipe or a socket belongs to the program that made it
        Seen::Other => return Ok(()),
    };
    opened_in(to, &at, opens, bits)
}

/// As [`opened`], for an entry of the folder of the job.
pub fn opened_in(top: &Foreign, at: &Rel, opens: Opens, bits: Bits) -> Result<(), String> {
    let mode = bits.mode(opens);
    #[cfg(unix)]
    top.set_rights(at, mode).map_err(|why| why.to_string())?;
    #[cfg(not(unix))]
    // drop: a folder, a name and a number, and only unix has bits for them
    let _ = (top, at, mode);
    Ok(())
}

/// The text of a link that the job made at `path`, when it stays in the folder whatever other links the job made. The rule and an example with two links
/// that only together lead out are in `libs/beneath/src/link.rs`.
fn inner_link(path: &Path, target: &Path) -> Result<InnerLink, String> {
    InnerLink::read(&rel(path)?, target).map_err(|why| why.to_string())
}

/// The most links that one path may go through, as on the disk.
const MOST_LINKS: usize = 32;

/// Where the disk ends when it follows `target` from the folder `at`. Both are paths below `top`, and the empty one is `top` itself. `None`: outside of
/// `top`, or in a circle. Each name is asked of the disk, so `DOCS` finds the link `docs` on a disk for which both are one name. A name that is not there
/// yet counts as a plain one: whoever writes to it later makes it in that place.
fn lands(top: &Foreign, at: &Path, target: &Path, links: &mut usize) -> Option<PathBuf> {
    let mut at = at.to_path_buf();
    for part in target.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if !at.pop() {
                    return None;
                }
            }
            Component::Normal(name) => {
                let next = at.join(name);
                let there = rel(&next).ok()?;
                at = match top.look(&there) {
                    Ok(stat) if stat.kind == Kind::Link => {
                        *links = links.checked_sub(1)?;
                        lands(top, &at, Path::new(&top.link_text(&there).ok()?), links)?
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
fn links_out(to: &Foreign, links: &[(&PathBuf, InnerLink)], left: &mut Vec<String>) -> Result<(), String> {
    let mut made = Vec::new();
    for (path, link) in links {
        match to.link(&rel(path)?, link.text(), 0o700) {
            Ok(()) => made.push(*path),
            Err(why) => left.push(stays(why)?),
        }
    }
    // when all of them stand: one can go through another that comes later in the list
    let out: Vec<&PathBuf> = made.into_iter().filter(|path| lands(to, Path::new(""), path, &mut MOST_LINKS.clone()).is_none()).collect();
    for path in out {
        to.remove(&rel(path)?).map_err(|why| why.to_string())?;
        left.push(format!("{}: a link whose way goes through one that leads out of the folder", path.display()));
    }
    Ok(())
}

/// Why one entry stays in the folder of the job while the others come back. `Err`: the disk is full or fails, and no other entry would come either.
fn stays(stopped: Stopped) -> Result<String, String> {
    match &stopped.why {
        // there is a link or a folder of the person in the way, or the entry is another one than a moment ago
        Refused::Another | Refused::Changed | Refused::Taken | Refused::Missing | Refused::NoName | Refused::NotPossible => Ok(stopped.to_string()),
        // the job has closed its own file
        Refused::Io(error) if error.kind() == std::io::ErrorKind::PermissionDenied => Ok(stopped.to_string()),
        Refused::Git | Refused::HeldOpen | Refused::Io(_) => Err(stopped.to_string()),
    }
}

/// Copies what the job changed back to `to`. Gives the names of what was left behind.
///
/// Each file is opened without following a link and has to be the one of the list then: a program of the job that still runs can make a file anew, and
/// not have azci copy another one.
pub fn taken_out(from: &Foreign, to: &Foreign, before: &List, limits: Limits) -> Result<Vec<String>, String> {
    let now = all_below(from, limits.files)?;
    let inside = names_inside(&now);
    let mut left = Vec::new();
    let mut room = limits.disk << 20;
    let mut links = Vec::new();
    let changed: BTreeSet<&PathBuf> = now.iter().filter(|(path, what)| before.get(*path) != Some(what)).map(|(path, _)| path).collect();
    for path in changed {
        let at = rel(path)?;
        let done = match &now[path] {
            Seen::Folder => from.copy_to(&at, to, &at, copying(Over::Goes)).map(drop),
            Seen::Link(target) => {
                match inner_link(path, target) {
                    Ok(link) => links.push((path, link)),
                    Err(why) => left.push(format!("{}: {why}", path.display())),
                }
                continue;
            }
            // the job has given a file of somebody else a name in its folder, or its own file one outside
            Seen::File(stat) if inside.get(&stat.ino).copied().unwrap_or(0) < stat.nlink => {
                left.push(format!("{}: the file has another name outside of the folder", path.display()));
                continue;
            }
            Seen::File(stat) => {
                room = room.checked_sub(stat.size).ok_or("the files are more than the job may have")?;
                from.copy_same(&at, stat, to, &at, copying(Over::Stays)).and_then(|_| own_rights(to, &at, stat))
            }
            Seen::Other => {
                left.push(format!("{}: no file, no folder and no link", path.display()));
                continue;
            }
        };
        if let Err(why) = done {
            left.push(stays(why)?);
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

/// A file that came back may be read by all, written by the person, and runs when it did in the job.
#[cfg(unix)]
fn own_rights(to: &Foreign, at: &Rel, stat: &Stat) -> Result<(), Stopped> {
    to.set_rights(at, stat.mode & 0o755 | 0o600)
}

#[cfg(not(unix))]
fn own_rights(_: &Foreign, _: &Rel, _: &Stat) -> Result<(), Stopped> {
    Ok(())
}

/// Of each file, by its number on the disk, how many names it has in the folder. The disk says how many it has in all.
fn names_inside(list: &List) -> BTreeMap<u64, u64> {
    let mut inside = BTreeMap::new();
    for what in list.values() {
        if let Seen::File(stat) = what {
            *inside.entry(stat.ino).or_insert(0) += 1;
        }
    }
    inside
}

/// What is at a place where a file of the list was.
enum There {
    Now(Stat),
    /// The name is free.
    Gone,
    /// A folder on the way is a link or a file now. Nobody goes through it.
    NoWay,
}

fn there(top: &Foreign, at: &Rel) -> Result<There, String> {
    match top.look(at) {
        Ok(stat) => Ok(There::Now(stat)),
        Err(Stopped { why: Refused::Missing, .. }) => Ok(There::Gone),
        Err(Stopped { why: Refused::Another, .. }) => Ok(There::NoWay),
        Err(why) => Err(why.to_string()),
    }
}

/// Takes away what `was` in the list. A folder goes only when it is empty by then.
fn one_away(top: &Foreign, at: &Rel, was: &Seen, now: &Stat) -> Result<(), String> {
    let goes = match (was, now.kind) {
        (Seen::Folder, Kind::Dir) => true,
        (Seen::File(_) | Seen::Link(_), kind) => kind != Kind::Dir,
        (Seen::Folder | Seen::Other, _) => false,
    };
    match goes.then(|| top.remove(at)) {
        // something else is in the folder
        None | Some(Ok(()) | Err(Stopped { why: Refused::Taken | Refused::Missing, .. })) => Ok(()),
        Some(Err(why)) => Err(why.to_string()),
    }
}

/// Takes away outside what the job took away inside. A file that the person put into a folder meanwhile stays, and so does its folder.
pub fn taken_away(from: &Foreign, to: &Foreign, before: &List) -> Result<(), String> {
    // a folder comes before what is in it, so backwards what is in it goes first
    for (path, was) in before.iter().rev() {
        let at = rel(path)?;
        match there(from, &at)? {
            There::Now(_) | There::NoWay => continue,
            There::Gone => {}
        }
        if let There::Now(now) = there(to, &at)? {
            one_away(to, &at, was, &now)?;
        }
    }
    Ok(())
}

/// Copies in what changed outside since `before`, and takes away inside what is gone there. A step that put a link in the place of a folder on the way
/// gets an error and no more files.
pub fn carried_in(from: &Foreign, to: &Foreign, before: &List, opens: Opens) -> Result<(), String> {
    let now = all_below(from, u64::MAX)?;
    for (path, was) in before.iter().rev().filter(|(path, _)| !now.contains_key(*path)) {
        let at = rel(path)?;
        match there(to, &at)? {
            There::Now(now) => one_away(to, &at, was, &now)?,
            There::Gone => {}
            There::NoWay => return Err(format!("{}: a step put something else in the place of a folder on the way to it", path.display())),
        }
    }
    for (path, what) in now.iter().filter(|(path, what)| before.get(*path) != Some(what)) {
        one_in(from, to, path, what, opens)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "mac_files_test.rs"]
mod tests;
