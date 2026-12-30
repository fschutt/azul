//! The two places of a project as they are in the program: the space of a group, and a folder of this computer.
//!
//! The space lies in a folder or a bucket of one's own ([`SpaceGround::of`]), or on an Azlin storage ([`SpaceGround::on_azlin`], feature `azlin`). A
//! project is the same on both.

use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

#[cfg(feature = "azlin")]
use azlin_space_kit::azlin::{AzlinSpace, HeldUp, Part, Then};
use azlin_space_kit::{Role, Space, Written};
use azul_storage::{
    durable::{self, Mode},
    lock::{HeldLock, LockDir},
    ops, Drive, DriveError, Limit, Precondition,
};

use crate::ground::{Care, Changing, ChangingOwn, Etag, Ground, Noted, Own, Page, Put, Right, Shelf, ShelfTrouble, Trouble, When};

/// The largest file of a task. One that is larger is not read.
const FILE: Limit = Limit::new("a task", 16 * 1024 * 1024);
/// How many lines of a log are read at once.
const LINES: usize = 1_000;
/// How long a file of the folder is waited for that another process has.
const WAIT: Duration = Duration::from_secs(10);

/// What went wrong with the drive.
fn trouble(why: DriveError) -> Trouble {
    let text = why.to_string();
    match why {
        DriveError::Transport(_) | DriveError::Io(_) | DriveError::NotArrived { .. } | DriveError::Cancelled => Trouble::NotReached(text),
        DriveError::Denied { .. } | DriveError::Locked { .. } | DriveError::KeyRefused { .. } => Trouble::NoRight(text),
        DriveError::Service(service) => match service.status {
            401 | 403 => Trouble::NoRight(text),
            507 => Trouble::DriveFull(text),
            _ => Trouble::NotReached(text),
        },
        DriveError::InvalidKey { .. }
        | DriveError::NotFound { .. }
        | DriveError::InvalidRange { .. }
        | DriveError::Protocol(_)
        | DriveError::Unsupported(_)
        | DriveError::InvalidConfig(_)
        | DriveError::Conflict { .. }
        | DriveError::Corrupt { .. } => Trouble::Drive(text),
    }
}

/// The space of a group, for one exchange: what this account can do is asked when it begins.
pub struct SpaceGround<'a> {
    space: Where<'a>,
    drive: Arc<dyn Drive>,
    right: Right,
}

/// Where the space lies.
enum Where<'a> {
    OwnDrive(&'a Space),
    #[cfg(feature = "azlin")]
    Azlin(&'a AzlinSpace),
}

fn right(role: Role) -> Result<Right, Trouble> {
    match role {
        Role::Manager | Role::Editor => Ok(Right::Write),
        Role::Viewer => Ok(Right::Read),
        Role::Uploader => Err(Trouble::NoRight("this account only sends files to the group, and reads none".to_owned())),
    }
}

impl<'a> SpaceGround<'a> {
    /// The space, in a folder or a bucket of one's own.
    ///
    /// # Errors
    ///
    /// The drive was not reached, or this account cannot read here.
    pub fn of(space: &'a Space) -> Result<SpaceGround<'a>, Trouble> {
        let right = right(space.role().map_err(trouble)?)?;
        Ok(SpaceGround { space: Where::OwnDrive(space), drive: space.drive().map_err(trouble)?, right })
    }

    /// The space, on an Azlin storage.
    ///
    /// # Errors
    ///
    /// The storage was not reached, or this account cannot read here.
    #[cfg(feature = "azlin")]
    pub fn on_azlin(space: &'a AzlinSpace) -> Result<SpaceGround<'a>, Trouble> {
        let right = right(space.role().map_err(trouble)?)?;
        let drive = space.drive().map_err(trouble)?;
        Ok(SpaceGround { space: Where::Azlin(space), drive: Arc::clone(drive.files()) as Arc<dyn Drive>, right })
    }

    /// Adds a line, on whichever of the two the space lies.
    fn add(&self, log: &str, text: &str) -> Result<Written, DriveError> {
        match self.space {
            Where::OwnDrive(space) => Ok(space.log(log)?.add(text, None)),
            #[cfg(feature = "azlin")]
            Where::Azlin(space) => Ok(space.log(log)?.append(text)),
        }
    }
}

/// The lines of a log on an Azlin storage. A line that cannot be read yet is an error and no end: it may take twenty numbers, and a device that passed over it
/// would give the next twenty to itself that somebody else has.
#[cfg(feature = "azlin")]
fn page(part: Part) -> Result<Page, Trouble> {
    let next = match part.then {
        Then::End => None,
        Then::From(number) => Some(number),
        Then::HeldUp { number, why } => {
            let text = format!("line {number}: {why}");
            return Err(match why {
                HeldUp::KeyOnItsWay { .. } | HeldUp::NotYet(_) => Trouble::NotYet(text),
                HeldUp::KeyNeverHere { .. } => Trouble::NoRight(text),
            });
        }
    };
    let lines = part.lines.into_iter().map(|line| crate::ground::Line { number: line.number, text: line.text, mark: line.mark });
    Ok(Page { lines: lines.collect(), next })
}

impl Ground for SpaceGround<'_> {
    fn right(&self) -> Right {
        self.right
    }

    fn list(&self, below: &str) -> Result<Vec<(String, Etag)>, Trouble> {
        let files = ops::list_all_fresh(self.drive.as_ref(), below).map_err(trouble)?;
        // A drive that names no versions cannot carry a project: every file would be read every time, and no change would be safe.
        files
            .into_iter()
            .map(|file| match file.etag {
                Some(etag) => Ok((file.key, Etag(etag))),
                None => Err(Trouble::Drive(format!("it names no version of {}", file.key))),
            })
            .collect()
    }

    fn read(&self, name: &str) -> Result<Option<(Vec<u8>, Etag)>, Trouble> {
        // The version first: should somebody write in between, the bytes are newer than it says, and the file is read once more.
        let info = match self.drive.head(name) {
            Ok(info) => info,
            Err(DriveError::NotFound { .. }) => return Ok(None),
            Err(why) => return Err(trouble(why)),
        };
        let etag = info.etag.ok_or_else(|| Trouble::Drive(format!("it names no version of {name}")))?;
        match self.drive.get_limited(name, FILE) {
            Ok(bytes) => Ok(Some((bytes, Etag(etag)))),
            Err(DriveError::NotFound { .. }) => Ok(None),
            Err(why) => Err(trouble(why)),
        }
    }

    fn write(&self, name: &str, bytes: &[u8], when: &When) -> Result<Put, Trouble> {
        let condition = match when {
            When::New => Precondition::Absent,
            When::Still(etag) => Precondition::Matches(etag.0.clone()),
        };
        match self.drive.put_if(name, bytes, &condition) {
            Ok(Some(etag)) => Ok(Put::Done(Etag(etag))),
            // The drive does not say which version it is. If the file has these bytes, it is this one.
            Ok(None) => match self.read(name)? {
                Some((there, etag)) if there == bytes => Ok(Put::Done(etag)),
                Some(_) | None => Ok(Put::Theirs),
            },
            Err(DriveError::Conflict { .. }) => Ok(Put::Theirs),
            Err(why) => Err(trouble(why)),
        }
    }

    fn note(&self, log: &str, text: &str) -> Noted {
        match self.add(log, text) {
            Ok(Written::Done(_) | Written::Unnoted { .. }) => Noted::Done,
            Ok(Written::Unsure { why, .. }) => Noted::Unsure(trouble(why)),
            Ok(Written::Theirs) => Noted::Theirs,
            Ok(Written::NotReached(why) | Written::Refused(why)) | Err(why) => Noted::Not(trouble(why)),
        }
    }

    fn lines(&self, log: &str, from: u64) -> Result<Page, Trouble> {
        let space = match self.space {
            Where::OwnDrive(space) => space,
            #[cfg(feature = "azlin")]
            Where::Azlin(space) => return page(space.log(log).and_then(|log| log.read(from, LINES)).map_err(trouble)?),
        };
        let lines = space.log(log).and_then(|log| log.read(from, LINES)).map_err(trouble)?;
        let next = lines.last().filter(|_| lines.len() >= LINES).map(|line| line.number + 1);
        let lines = lines.into_iter().map(|line| crate::ground::Line { number: line.number, text: line.text, mark: line.mark });
        Ok(Page { lines: lines.collect(), next })
    }
}

/// A folder of this computer.
#[derive(Debug, Clone)]
pub struct Folder {
    root: PathBuf,
    locks: LockDir,
}

fn shelf_trouble(why: &std::io::Error) -> ShelfTrouble {
    match why.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => ShelfTrouble::Full,
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => ShelfTrouble::NoRight,
        _ => ShelfTrouble::Other(why.to_string()),
    }
}

/// `None` when there is no such file.
fn if_there<T>(answer: std::io::Result<T>) -> Result<Option<T>, ShelfTrouble> {
    match answer {
        Ok(it) => Ok(Some(it)),
        Err(why) if why.kind() == ErrorKind::NotFound => Ok(None),
        Err(why) => Err(shelf_trouble(&why)),
    }
}

/// What the file system knows of a file and gives to no copy of it: its number, and when it was written or renamed last, which no program can
/// set.
#[cfg(unix)]
fn seal(path: &Path) -> std::io::Result<String> {
    use std::os::unix::fs::MetadataExt;
    let of = std::fs::metadata(path)?;
    Ok(format!("{}.{}.{}", of.ino(), of.ctime(), of.ctime_nsec()))
}

/// Elsewhere the two times that the system tells. A program that restores a backup can set both, so some backups are not noticed there: then
/// two tasks can get one number, and the number leads to both.
#[cfg(not(unix))]
fn seal(path: &Path) -> std::io::Result<String> {
    let of = std::fs::metadata(path)?;
    let nanos = |time: std::io::Result<std::time::SystemTime>| {
        time.map(|time| time.duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_nanos()))
    };
    Ok(format!("{}.{}", nanos(of.created())?, nanos(of.modified())?))
}

impl Folder {
    /// The folder `root`. It is made with the first file.
    #[must_use]
    pub fn new(root: &Path) -> Folder {
        Folder { root: root.to_owned(), locks: LockDir::new(root.join("locks")) }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    /// One lock for each project: every process of this computer that changes one of its files holds it.
    fn lock(&self, name: &str) -> Result<HeldLock, ShelfTrouble> {
        let project = name.split('/').next().unwrap_or(name);
        self.locks.lock_best_effort(project, WAIT).map_err(|why| ShelfTrouble::Other(why.to_string()))
    }
}

impl Shelf for Folder {
    fn load(&self, name: &str) -> Result<Option<Vec<u8>>, ShelfTrouble> {
        if_there(std::fs::read(self.path(name)))
    }

    fn change(&self, name: &str, change: &mut Changing<'_>) -> Result<(), ShelfTrouble> {
        let _lock = self.lock(name)?;
        let (bytes, care) = change(self.load(name)?)?;
        let path = self.path(name);
        match care {
            Care::OnlyCopy => durable::replace(&path, &bytes, Mode::Private),
            Care::OnTheDrive => durable::replace_cache_private(&path, &bytes),
        }
        .map_err(|why| shelf_trouble(&why))
    }

    fn change_own(&self, name: &str, change: &mut ChangingOwn<'_>) -> Result<(), ShelfTrouble> {
        let _lock = self.lock(name)?;
        let (path, beside) = (self.path(name), self.path(&format!("{name}.seal")));
        let own = match (if_there(std::fs::read(&path))?, if_there(std::fs::read(&beside))?) {
            (None, _) => Own::Nothing,
            (Some(bytes), Some(sealed)) if sealed == seal(&path).map_err(|why| shelf_trouble(&why))?.as_bytes() => Own::Ours(bytes),
            // Also after a power cut between the two files below: numbers that were not used are lost then, and nothing else.
            (Some(bytes), Some(_) | None) => Own::Foreign(bytes),
        };
        durable::replace(&path, &change(own)?, Mode::Private).map_err(|why| shelf_trouble(&why))?;
        let sealed = seal(&path).map_err(|why| shelf_trouble(&why))?;
        durable::replace_cache_private(&beside, sealed.as_bytes()).map_err(|why| shelf_trouble(&why))
    }

    fn forget(&self, name: &str, can_go: &mut dyn FnMut(&[u8]) -> bool) -> Result<(), ShelfTrouble> {
        let _lock = self.lock(name)?;
        match self.load(name)? {
            Some(bytes) if can_go(&bytes) => if_there(std::fs::remove_file(self.path(name))).map(|_| ()),
            Some(_) | None => Ok(()),
        }
    }

    fn names(&self, below: &str) -> Result<Vec<String>, ShelfTrouble> {
        let Some(files) = if_there(std::fs::read_dir(self.path(below)))? else { return Ok(Vec::new()) };
        let mut names = Vec::new();
        for file in files {
            let file = file.map_err(|why| shelf_trouble(&why))?;
            // Other names are not of this program: a file that is just being written, or something that the system put there.
            let name = file.file_name().into_string().ok().filter(|name| name.ends_with(".json") && !name.starts_with('.'));
            names.extend(name.map(|name| format!("{below}{name}")));
        }
        names.sort();
        Ok(names)
    }
}

#[cfg(all(test, feature = "test-space"))]
#[path = "space_test.rs"]
mod tests;
