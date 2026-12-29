//! Whether root alone can change a program that a job of root starts.
//!
//! ```text
//! /home/ada/bin/azdrive        ada replaces the file, and the next backup runs hers as root
//! PATH=/home/ada/bin:/usr/bin  ada puts a pg_dump there, and the next backup runs it as root
//! ```
//!
//! So every folder on the way to the program, and the program, has to belong to root (or to the user that the job runs as) and
//! give nobody else the right to write. The way is walked from the top of the disk. A folder is judged before a name in it is
//! looked at, so nobody but root can exchange what comes after it, and a look by path is enough.

use std::{
    fmt, fs, io,
    path::{Path, PathBuf},
};

use azul_storage::names::escaped;

#[cfg(unix)]
use super::dir_scan;
use super::platform::Platform;

/// The most links on one way.
#[cfg(unix)]
const MOST_LINKS: usize = 40;

/// The user that a place belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owner {
    pub number: u32,
    /// Its name in `/etc/passwd`. A Mac keeps the names of its users somewhere else.
    pub name: Option<String>,
}

impl fmt::Display for Owner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.name {
            Some(name) => f.write_str(name),
            None => write!(f, "the user {}", self.number),
        }
    }
}

/// Why a job of root does not start what is at a path.
#[derive(Debug)]
pub enum NotRoots {
    /// It belongs to another user.
    Owner(PathBuf, Owner),
    /// Its group, or everybody, may write into it.
    Writable(PathBuf, u32),
    /// Nothing is there, so nobody can tell what will be.
    Missing(PathBuf),
    /// Nobody can tell.
    NotRead(PathBuf, io::Error),
}

impl fmt::Display for NotRoots {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotRoots::Owner(at, owner) => write!(f, "{} belongs to {owner}, who can change it", at.display()),
            NotRoots::Writable(at, mode) => write!(f, "{} can be changed by others (mode {:03o})", at.display(), mode & 0o777),
            NotRoots::Missing(at) => write!(f, "{} is not there", at.display()),
            NotRoots::NotRead(at, why) => write!(f, "{} cannot be read: {why}", at.display()),
        }
    }
}

impl NotRoots {
    /// What the person does about it.
    #[must_use]
    pub fn way_out(&self) -> String {
        match self {
            NotRoots::Owner(_, owner) => format!(
                "Run the job as {owner} with --run-as {}, or give the full path of one that belongs to root",
                owner.name.as_deref().unwrap_or("USER")
            ),
            NotRoots::Writable(at, _) => {
                format!("Take the right to write away from the others (chmod go-w {}), or give the full path of one that belongs to root", escaped(&at.to_string_lossy()))
            }
            NotRoots::Missing(_) | NotRoots::NotRead(..) => "Give the full path of one that is there and belongs to root".to_string(),
        }
    }
}

/// Where a way ends that nobody else can change.
enum End {
    /// At this place, with every link followed.
    There(PathBuf),
    /// At a name that is not there.
    Missing(PathBuf),
}

/// Whether nobody but root and the user `runs_as` can change what is at `path`, a path of this computer. A name that is not there
/// is no objection when nobody else can make it.
///
/// # Errors
///
/// [`NotRoots`] says which place on the way somebody else can change.
pub fn check(platform: &Platform, path: &Path, runs_as: Option<u32>) -> Result<(), NotRoots> {
    walk(platform, path, runs_as).map(|_| ())
}

/// As [`check`], and something has to be there: what comes to a name later is judged by nobody. The place, with every link followed.
///
/// # Errors
///
/// [`NotRoots`], with [`NotRoots::Missing`] for a name that is not there.
pub fn there(platform: &Platform, path: &Path, runs_as: Option<u32>) -> Result<PathBuf, NotRoots> {
    match walk(platform, path, runs_as)? {
        End::There(place) => Ok(place),
        End::Missing(place) => Err(NotRoots::Missing(place)),
    }
}

/// Opens the file at `path` when nobody else can change it. The opened file is judged once more, so what is read is what was judged.
///
/// # Errors
///
/// As [`there`].
pub fn open(platform: &Platform, path: &Path, runs_as: Option<u32>) -> Result<fs::File, NotRoots> {
    let place = there(platform, path, runs_as)?;
    let not_read = |why: io::Error| NotRoots::NotRead(place.clone(), why);
    let file = fs::File::open(platform.physical(&place)).map_err(not_read)?;
    judge(platform, runs_as, &place, &file.metadata().map_err(not_read)?)?;
    Ok(file)
}

/// The owner and the right to write of one place.
#[cfg(unix)]
fn judge(platform: &Platform, runs_as: Option<u32>, at: &Path, meta: &fs::Metadata) -> Result<(), NotRoots> {
    use std::os::unix::fs::MetadataExt;

    if meta.uid() != platform.root.uid && Some(meta.uid()) != runs_as {
        let number = meta.uid();
        let name = dir_scan::accounts(&platform.physical(Path::new("/etc/passwd"))).remove(&number);
        return Err(NotRoots::Owner(at.to_path_buf(), Owner { number, name }));
    }
    let by_the_group = meta.mode() & 0o020 != 0 && platform.root.group != Some(meta.gid());
    if by_the_group || meta.mode() & 0o002 != 0 {
        return Err(NotRoots::Writable(at.to_path_buf(), meta.mode()));
    }
    Ok(())
}

/// No scheduler of Windows is written for, so no job of root is installed there.
#[cfg(not(unix))]
fn judge(_platform: &Platform, _runs_as: Option<u32>, _at: &Path, _meta: &fs::Metadata) -> Result<(), NotRoots> {
    Ok(())
}

/// Goes from the top of the disk to `path` and judges each place before it looks at a name in it.
#[cfg(unix)]
fn walk(platform: &Platform, path: &Path, runs_as: Option<u32>) -> Result<End, NotRoots> {
    use std::{ffi::OsString, path::Component};

    let judge = |at: &Path, meta: &fs::Metadata| judge(platform, runs_as, at, meta);
    let names = |path: &Path| -> Vec<OsString> {
        let parts = path.components().filter_map(|part| match part {
            Component::Normal(name) => Some(name.to_os_string()),
            Component::ParentDir => Some(OsString::from("..")),
            Component::Prefix(_) | Component::RootDir | Component::CurDir => None,
        });
        parts.collect()
    };
    let top = Path::new("/");
    let not_read = |at: &Path, why: io::Error| NotRoots::NotRead(at.to_path_buf(), why);
    let meta = fs::metadata(platform.physical(top)).map_err(|e| not_read(top, e))?;
    judge(top, &meta)?;
    let mut at = top.to_path_buf();
    // the next name is the last one of the list
    let mut open: Vec<OsString> = names(path).into_iter().rev().collect();
    let mut links = 0;
    while let Some(name) = open.pop() {
        if name == ".." {
            at.pop();
            continue;
        }
        let next = at.join(&name);
        let there = platform.physical(&next);
        let meta = match fs::symlink_metadata(&there) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(End::Missing(next)),
            Err(e) => return Err(not_read(&next, e)),
        };
        if !meta.file_type().is_symlink() {
            judge(&next, &meta)?;
            at = next;
            continue;
        }
        links += 1;
        if links > MOST_LINKS {
            return Err(not_read(&next, io::Error::other("its links lead in a circle")));
        }
        let text = fs::read_link(&there).map_err(|e| not_read(&next, e))?;
        if text.is_absolute() {
            at = top.to_path_buf();
        }
        open.extend(names(&text).into_iter().rev());
    }
    Ok(End::There(at))
}

/// No scheduler of Windows is written for, so no job of root is installed there.
#[cfg(not(unix))]
fn walk(platform: &Platform, path: &Path, _runs_as: Option<u32>) -> Result<End, NotRoots> {
    let place = path.to_path_buf();
    Ok(if platform.physical(path).exists() { End::There(place) } else { End::Missing(place) })
}

/// The folders of a `PATH` that are left for a job of root, and why the others are not.
#[derive(Debug, Default)]
pub struct Kept {
    /// `None` when no folder is left: the scheduler then has a `PATH` of its own.
    pub path_var: Option<String>,
    pub left_out: Vec<(String, NotRoots)>,
}

/// Takes the folders out of `path_var` that somebody else can put a program into.
#[must_use]
pub fn path_for_root(platform: &Platform, path_var: Option<&str>, runs_as: Option<u32>) -> Kept {
    let mut kept = Kept::default();
    let mut folders = Vec::new();
    // a folder that is not absolute is read from wherever the job stands, and no unit carries it
    for folder in path_var.unwrap_or("").split(':').filter(|folder| folder.starts_with('/')) {
        match check(platform, Path::new(folder), runs_as) {
            Ok(()) => folders.push(folder),
            Err(why) => kept.left_out.push((folder.to_string(), why)),
        }
    }
    if !folders.is_empty() {
        kept.path_var = Some(folders.join(":"));
    }
    kept
}

#[cfg(all(test, unix))]
#[path = "only_root_test.rs"]
mod only_root_test;
