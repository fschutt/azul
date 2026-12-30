//! Files that only root can change.
//!
//! A program that runs as root must not trust a path just because of its name. If somebody else can write in one folder of `/srv/app/settings`, that
//! person can put a link in the place of `settings`, and root then writes wherever the link leads. So each folder from the top down has to be a real
//! folder that belongs to root and that nobody else can write in. In such a path only root can change anything, also between two looks.
//!
//! Whatever is not like that is not read and not written: the answer is [`Why::Refused`].

use std::{
    fs::{self, DirBuilder, File, Metadata, OpenOptions, Permissions},
    io::{self, Read as _, Write as _},
    os::unix::fs::{fchown, DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _},
    path::{Path, PathBuf},
};

use azlin_known::{Read, Why};
use zeroize::Zeroizing;

use super::Account;

/// The files of a machine as one user owns them.
#[derive(Clone, Debug)]
pub struct Place {
    /// `/` on a server. A test puts a folder of its own here, and every path is then one below it.
    top: PathBuf,
    /// Who has to own the folders and files: 0 on a server.
    user: u32,
}

/// The content of a file, and who may read it.
#[derive(Clone, PartialEq, Eq)]
pub struct Content {
    pub bytes: Zeroizing<Vec<u8>>,
    pub mode: u32,
}

pub(super) fn why(error: &io::Error) -> Why {
    match error.raw_os_error() {
        // a link where a file or a folder belongs
        Some(libc::ELOOP | libc::ENOTDIR) => Why::Refused,
        _ if error.kind() == io::ErrorKind::PermissionDenied => Why::Refused,
        _ => Why::Failed(error.kind()),
    }
}

fn read<T>(result: io::Result<T>) -> Read<T> {
    match result {
        Ok(value) => Read::Known(value),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Read::NotThere,
        Err(error) => Read::NotKnown(why(&error)),
    }
}

/// The content of an open file of at most `most` bytes.
fn read_whole(file: Read<File>, most: u64) -> Read<Content> {
    file.and_then(|file| {
        // one byte more than allowed, to see whether there is more
        let mut bytes = Zeroizing::new(Vec::new());
        let taken = file.metadata().and_then(|about| {
            bytes.reserve_exact(usize::try_from(about.len().min(most).saturating_add(1)).map_err(|_| io::ErrorKind::OutOfMemory)?);
            (&file).take(most.saturating_add(1)).read_to_end(&mut bytes)?;
            Ok(about.mode() & 0o7777)
        });
        match taken {
            Ok(_) if bytes.len() as u64 > most => Read::NotKnown(Why::TooLong { most }),
            Ok(mode) => Read::Known(Content { bytes, mode }),
            Err(error) => Read::NotKnown(why(&error)),
        }
    })
}

/// Whether it belongs to one of these users, and nobody else can write in it.
fn only_of(users: &[u32], about: &Metadata) -> Result<(), Why> {
    if users.contains(&about.uid()) && about.mode() & 0o022 == 0 { Ok(()) } else { Err(Why::Refused) }
}

impl Place {
    /// The whole machine, and root owns it.
    #[must_use]
    pub fn machine() -> Place {
        Place { top: PathBuf::from("/"), user: 0 }
    }

    /// Everything below `top`, owned by `user`.
    #[must_use]
    pub fn below(top: &Path, user: u32) -> Place {
        Place { top: top.to_path_buf(), user }
    }

    #[must_use]
    pub fn user(&self) -> u32 {
        self.user
    }

    /// Where `path`, for example `/etc/ssh`, is on this machine.
    #[must_use]
    pub fn at(&self, path: &Path) -> PathBuf {
        self.top.join(path.strip_prefix("/").unwrap_or(path))
    }

    /// Whether it belongs to the owner and nobody else can write in it.
    fn ours(&self, about: &Metadata) -> Result<(), Why> {
        only_of(&[self.user], about)
    }

    /// Whether `path` is a folder that only the owner can change, with every folder above it.
    pub fn folder(&self, path: &Path) -> Read<()> {
        let mut at = self.top.clone();
        let mut names = path.strip_prefix("/").unwrap_or(path).components();
        loop {
            match read(fs::symlink_metadata(&at)) {
                Read::Known(about) if !about.is_dir() => return Read::NotKnown(Why::Refused),
                Read::Known(about) => {
                    if let Err(why) = self.ours(&about) {
                        return Read::NotKnown(why);
                    }
                }
                Read::NotThere => return Read::NotThere,
                Read::NotKnown(why) => return Read::NotKnown(why),
            }
            match names.next() {
                Some(std::path::Component::Normal(name)) => at.push(name),
                Some(_) => return Read::NotKnown(Why::Refused),
                None => return Read::Known(()),
            }
        }
    }

    /// The folder that holds `path`. A missing one is an error here.
    fn parent(&self, path: &Path) -> Result<PathBuf, Why> {
        let parent = path.parent().ok_or(Why::Refused)?;
        match self.folder(parent) {
            Read::Known(()) => Ok(self.at(parent)),
            Read::NotThere => Err(Why::Failed(io::ErrorKind::NotFound)),
            Read::NotKnown(why) => Err(why),
        }
    }

    /// Makes the folder `path` when it is missing, and gives it this mode. The one above it has to be there.
    ///
    /// One that is there can have another mode: this program was ended between the two steps below, and the folder that a service has to enter stayed
    /// closed for it.
    ///
    /// # Errors
    ///
    /// Something else is there, or the disk refused.
    pub fn make_folder(&self, path: &Path, mode: u32) -> Result<(), Why> {
        match self.folder(path) {
            Read::Known(()) => {
                // nobody else can put a link here, because the folder above is only ours too
                let at = self.at(path);
                let is = fs::symlink_metadata(&at).map_err(|error| why(&error))?.mode() & 0o7777;
                // the bits above say to which group new files belong, and that stays
                let wanted = is & 0o7000 | mode;
                if is == wanted { Ok(()) } else { fs::set_permissions(&at, Permissions::from_mode(wanted)).map_err(|error| why(&error)) }
            }
            Read::NotKnown(why) => Err(why),
            Read::NotThere => self.new_folder(path, mode),
        }
    }

    /// As [`Place::make_folder`], for a folder that belongs to the owner of the machine and not to this program, for example `/opt`. One that is there keeps
    /// its mode: `0750` can be somebody's wish. The answer is the mode that it has.
    ///
    /// # Errors
    ///
    /// Something else is there, or the disk refused.
    pub fn find_or_make_folder(&self, path: &Path, mode: u32) -> Result<u32, Why> {
        match self.folder(path) {
            Read::Known(()) => fs::symlink_metadata(self.at(path)).map(|about| about.mode() & 0o7777).map_err(|error| why(&error)),
            Read::NotKnown(why) => Err(why),
            Read::NotThere => self.new_folder(path, mode).map(|()| mode),
        }
    }

    fn new_folder(&self, path: &Path, mode: u32) -> Result<(), Why> {
        self.parent(path)?;
        let at = self.at(path);
        DirBuilder::new().mode(0o700).create(&at).and_then(|()| fs::set_permissions(&at, Permissions::from_mode(mode))).map_err(|error| why(&error))
    }

    /// Opens a file for reading. Without waiting, because a named pipe could stand there.
    pub fn open(&self, path: &Path) -> Read<File> {
        self.open_of(path, &[self.user])
    }

    /// As [`Place::open`], for a file of one of these users. The folders above it have to be ours.
    fn open_of(&self, path: &Path, users: &[u32]) -> Read<File> {
        if let Some(parent) = path.parent() {
            match self.folder(parent) {
                Read::Known(()) => {}
                other => return other.and_then(|()| Read::NotThere),
            }
        }
        read(OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(self.at(path))).and_then(|file| match file.metadata() {
            Ok(about) if !about.is_file() => Read::NotKnown(Why::Refused),
            Ok(about) => match only_of(users, &about) {
                Ok(()) => Read::Known(file),
                Err(why) => Read::NotKnown(why),
            },
            Err(error) => Read::NotKnown(why(&error)),
        })
    }

    /// Reads a file of at most `most` bytes.
    pub fn read(&self, path: &Path, most: u64) -> Read<Content> {
        read_whole(self.open(path), most)
    }

    /// As [`Place::read`], for a file that [`Place::put_for`] gave to another account. That account can have changed it since: this says what a service
    /// goes by, and not what root wrote.
    pub fn read_for(&self, path: &Path, most: u64, owner: Account) -> Read<Content> {
        read_whole(self.open_of(path, &[self.user, owner.user]), most)
    }

    /// Opens the lock file `path`, and makes it when it is missing.
    ///
    /// # Errors
    ///
    /// Something else is there, or the disk refused.
    pub fn lock_file(&self, path: &Path) -> Result<File, Why> {
        self.parent(path)?;
        let mut open = OpenOptions::new();
        open.read(true).write(true).create(true).truncate(false).mode(0o600).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        let file = open.open(self.at(path)).map_err(|error| why(&error))?;
        let about = file.metadata().map_err(|error| why(&error))?;
        if !about.is_file() {
            return Err(Why::Refused);
        }
        self.ours(&about).map(|()| file)
    }

    /// Opens a new file for writing and reading. One that an earlier run left at this name goes first.
    ///
    /// # Errors
    ///
    /// The folder is not only ours, or the disk refused.
    pub fn new_file(&self, path: &Path) -> Result<File, Why> {
        self.parent(path)?;
        let at = self.at(path);
        match fs::remove_file(&at) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(why(&error)),
        }
        OpenOptions::new().read(true).write(true).create_new(true).mode(0o600).open(&at).map_err(|error| why(&error))
    }

    /// Opens a new file that has no name. `path` is its name for the moment between the opening and the taking away. The file is gone when this process
    /// ends, whatever ends it.
    ///
    /// # Errors
    ///
    /// The folder is not only ours, or the disk refused.
    pub fn nameless(&self, path: &Path) -> Result<File, Why> {
        let file = self.new_file(path)?;
        self.remove(path).map(|()| file)
    }

    /// Writes a file in one step: whoever reads it sees the old content or the new one, also after a power cut.
    ///
    /// # Errors
    ///
    /// The old file is still there.
    pub fn put(&self, path: &Path, content: &Content) -> Result<(), Why> {
        self.put_with(path, content, &|_| Ok(()))
    }

    fn put_with(&self, path: &Path, content: &Content, before_it_has_its_name: &dyn Fn(&File) -> io::Result<()>) -> Result<(), Why> {
        let mut name = std::ffi::OsString::from(".");
        name.push(path.file_name().ok_or(Why::Refused)?);
        // a program that reads all files of a folder, for example all `*.conf`, passes this name over
        name.push(".azlin-new");
        let new = path.with_file_name(name);
        let mut file = self.new_file(&new)?;
        let written = file
            .write_all(&content.bytes)
            .and_then(|()| before_it_has_its_name(&file))
            .and_then(|()| file.set_permissions(Permissions::from_mode(content.mode)))
            .and_then(|()| file.sync_all())
            .map_err(|error| why(&error))
            .and_then(|()| self.rename(&new, path));
        if written.is_err() {
            // drop: the first error counts, and the next write to this name takes the rest away
            let _ = fs::remove_file(self.at(&new));
        }
        written
    }

    /// As [`Place::put`], and the file belongs to another account, for example to a service that reads its password from it. Its folder has to be ours,
    /// so that account can change what is in the file and cannot put something else in its place.
    ///
    /// # Errors
    ///
    /// The old file is still there.
    pub fn put_for(&self, path: &Path, content: &Content, owner: Account) -> Result<(), Why> {
        self.put_with(path, content, &|file| fchown(file, Some(owner.user), Some(owner.group)))
    }

    /// Gives a file another name in a folder that is only ours, and replaces the file of that name.
    ///
    /// # Errors
    ///
    /// Nothing was changed, or the change may not outlast a power cut.
    pub fn rename(&self, from: &Path, to: &Path) -> Result<(), Why> {
        self.parent(from)?;
        let folder = self.parent(to)?;
        fs::rename(self.at(from), self.at(to)).and_then(|()| File::open(folder)?.sync_all()).map_err(|error| why(&error))
    }

    /// Takes a file away. One that is not there is no error.
    ///
    /// # Errors
    ///
    /// The folder is not only ours, or the disk refused.
    pub fn remove(&self, path: &Path) -> Result<(), Why> {
        let folder = match self.parent(path) {
            Ok(folder) => folder,
            Err(Why::Failed(io::ErrorKind::NotFound)) => return Ok(()),
            Err(why) => return Err(why),
        };
        match fs::remove_file(self.at(path)) {
            Ok(()) => File::open(folder).and_then(|folder| folder.sync_all()).map_err(|error| why(&error)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(why(&error)),
        }
    }
}

#[cfg(test)]
#[path = "place_test.rs"]
mod place_test;
