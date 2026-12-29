//! Which symbolic links a folder on this computer is read and written through ([`crate::LocalDrive`]).
//!
//! The person's own links are followed wherever they lead: `~/Music` can be a link to another disk. In a folder that a drive writes into, somebody else can
//! have made the link: `Team/plans` leads to `/Users/ada/.ssh`, and Ada gives her keys away when she copies `Team/plans/` to a guest. So from inside such a
//! folder a link is followed only to a place in the same folder.

use std::{
    ffi::OsString,
    fs, io,
    path::{Component, Path, PathBuf},
    sync::{Arc, PoisonError, RwLock},
};

use crate::{
    beneath::{self, FileId},
    local::{not_found_or_io, THROUGH_LINK},
    DriveError,
};

/// Why a key is refused whose way leads out of a folder that somebody else writes into.
pub const LEADS_OUT: &str = "a link on its way leads out of the folder, and someone else can have made it";

/// The most links on one way. Linux stops at the same number.
const MOST_LINKS: usize = 40;

/// The folders of this computer that a drive writes into. A program keeps one list and gives a clone of it to each drive on a folder that it opens. When a
/// folder is synced later, the program sets the list again and all of them know it.
#[derive(Debug, Clone, Default)]
pub struct SharedFolders(Arc<RwLock<Vec<PathBuf>>>);

impl SharedFolders {
    pub fn set(&self, folders: Vec<PathBuf>) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = folders;
    }

    fn list(&self) -> Vec<PathBuf> {
        self.0.read().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

/// Which links are followed.
#[derive(Debug, Clone)]
pub enum Links {
    /// None.
    Refused,
    /// Those that lead to a place in the folder of the drive: other people and devices write into it.
    Inside,
    /// The person's own, wherever they lead. From inside one of these folders only those that stay in it.
    Own(SharedFolders),
}

/// What the last name of a key means when it is a link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Last {
    /// What the link leads to: a read, a listing.
    Followed,
    /// The link: a delete, a rename, a write that puts a file in its place.
    Itself,
}

/// Why the way to a key is not taken.
#[derive(Debug)]
pub enum NotFollowed {
    /// A link leads out of the folder that somebody else writes into.
    LeadsOut,
    /// There is a link, and none is followed here.
    Link,
    /// More than [`MOST_LINKS`] links, so probably a circle.
    TooMany,
    /// A folder or a link on the way was not read.
    Io(io::Error),
}

impl NotFollowed {
    /// As a drive says it of its key.
    #[must_use]
    pub fn into_drive(self, key: &str) -> DriveError {
        let reason = match self {
            NotFollowed::LeadsOut => LEADS_OUT,
            NotFollowed::Link => THROUGH_LINK,
            NotFollowed::TooMany => "its links lead in a circle",
            NotFollowed::Io(why) => return not_found_or_io(key, why),
        };
        DriveError::InvalidKey { key: key.to_string(), reason }
    }
}

impl Links {
    /// Whether the way from `root` to `key` may be taken: once it was in a folder that somebody else writes into, it has to end there. A name that is not
    /// there is no objection: whoever wants the file finds that out.
    ///
    /// This is a look before the file is opened. A program of this computer that puts a link there in between is not noticed; a drive that is
    /// [`crate::LocalDrive::contained`] goes from one open folder to the next and has no such gap.
    ///
    /// # Errors
    ///
    /// [`NotFollowed`].
    pub fn follow(&self, root: &Path, key: &str, last: Last) -> Result<(), NotFollowed> {
        let shared: Vec<Shared> = match self {
            Links::Refused | Links::Inside => Vec::new(),
            Links::Own(folders) => folders.list().iter().map(|folder| Shared::look(folder)).collect(),
        };
        let is_own = matches!(self, Links::Own(_));
        if is_own && shared.is_empty() {
            return Ok(());
        }
        let root = without_links(root);
        // a folder of the person's can be in a shared one itself
        let fence = if is_own { root.ancestors().find(|at| Shared::holds(&shared, at)).map(Path::to_path_buf) } else { Some(root.clone()) };
        let mut way = Way { at: root, fence, shared };
        // the next name is the last one of the list
        let mut open: Vec<OsString> = key.split('/').filter(|name| !name.is_empty()).map(OsString::from).rev().collect();
        let mut links = 0;
        while let Some(name) = open.pop() {
            if name == ".." {
                way.at.pop();
                continue;
            }
            let next = way.at.join(&name);
            let is_link = match fs::symlink_metadata(&next) {
                Ok(meta) => meta.file_type().is_symlink(),
                Err(why) if matches!(why.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => false,
                Err(why) => return Err(NotFollowed::Io(why)),
            };
            if !is_link {
                way.enter(next);
                continue;
            }
            if open.is_empty() && last == Last::Itself {
                break;
            }
            if matches!(self, Links::Refused) {
                return Err(NotFollowed::Link);
            }
            links += 1;
            if links > MOST_LINKS {
                return Err(NotFollowed::TooMany);
            }
            let text = fs::read_link(&next).map_err(NotFollowed::Io)?;
            open.extend(way.turn(&text)?.into_iter().rev());
        }
        match &way.fence {
            Some(fence) if !way.at.starts_with(fence) => Err(NotFollowed::LeadsOut),
            _ => Ok(()),
        }
    }
}

/// How far a way was followed.
struct Way {
    /// The place that was reached, without a link in it.
    at: PathBuf,
    /// The folder in which the way has to end.
    fence: Option<PathBuf>,
    shared: Vec<Shared>,
}

impl Way {
    fn enter(&mut self, at: PathBuf) {
        let is_nearer = self.fence.as_ref().is_none_or(|fence| at.starts_with(fence));
        if is_nearer && Shared::holds(&self.shared, &at) {
            self.fence = Some(at.clone());
        }
        self.at = at;
    }

    /// Goes to the folder where the text of a link begins, and answers the names that follow from there.
    fn turn(&mut self, text: &Path) -> Result<Vec<OsString>, NotFollowed> {
        let top: PathBuf = text.components().take_while(|part| matches!(part, Component::Prefix(_) | Component::RootDir)).collect();
        if !top.as_os_str().is_empty() {
            let top = self.at.join(top);
            // another disk or another computer. It is not even asked for: Windows signs in at `\\server\share` for a look.
            if self.fence.as_ref().is_some_and(|fence| fence.components().next() != top.components().next()) {
                return Err(NotFollowed::LeadsOut);
            }
            self.at = top;
        }
        Ok(names_of(text))
    }
}

/// The names of a way, `..` included, without the top of the disk.
fn names_of(way: &Path) -> Vec<OsString> {
    way.components()
        .filter_map(|part| match part {
            Component::Normal(name) => Some(name.to_os_string()),
            Component::ParentDir => Some(OsString::from("..")),
            Component::Prefix(_) | Component::RootDir | Component::CurDir => None,
        })
        .collect()
}

/// The folder without a link on its way; as it is when it is not there.
fn without_links(folder: &Path) -> PathBuf {
    fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf())
}

/// A folder that somebody else writes into, known by its place and by what the disk says it is: `team` and `Team` are one folder on a Mac.
struct Shared {
    path: PathBuf,
    id: FileId,
}

impl Shared {
    fn look(folder: &Path) -> Shared {
        let path = without_links(folder);
        let id = id_of(&path);
        Shared { path, id }
    }

    /// Whether `at` is one of the folders.
    fn holds(shared: &[Shared], at: &Path) -> bool {
        if shared.is_empty() {
            return false;
        }
        let id = id_of(at);
        shared.iter().any(|one| one.path == at || one.id.same(&id).is_same())
    }
}

fn id_of(at: &Path) -> FileId {
    beneath::stat_path(at).map_or(FileId::UNKNOWN, |stat| stat.id())
}

#[cfg(all(test, unix))]
#[path = "links_test.rs"]
mod tests;
