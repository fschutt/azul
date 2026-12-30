//! The spool folder: where sealed messages wait for the sync side. For each piece of a message the deliver side writes
//! `<name>.ask`, the question to the storage, and `<name>.azx`, the sealed bytes. The sync side answers with `<name>.ack`,
//! what the servers of the storage have signed, or with `<name>.err`, and the deliver side removes what is done. Both sides use
//! this one type.
//!
//! The two sides run as two users, so that a hole in one of them does not open the other. Both may write in this folder.
//! Each side therefore reads the folder as one that somebody else fills. Example: the deliver side was taken over and puts a
//! link named `<name>.azx` there, which leads to the storage key of the sync side. A sync side that follows the link uploads
//! its own key. So:
//!
//! - The folder is opened once per pass, and every file in it is reached from that open folder by its name.
//! - A link is never followed, and a pipe is never waited for: both are [`SpoolError::NoFile`].
//! - A file is written as a new file under a random name, which nobody can put something at before, and then renamed. The
//!   rename replaces whatever has the final name. When that is a link, the link is gone and what it leads to is as it was.
//!
//! A second name of a file (a hard link) needs no rule here: Linux gives a user no second name of a file that they may not
//! read and write anyway (`fs.protected_hardlinks`, which systemd switches on).

use std::{
    fmt,
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
};

use azlin_cluster_map::open::MAX_SIGNED;
use azlin_drop::handover::{
    ack_file, ask_file, err_file, name_of_sealed, sealed_file, valid_name, ErrNote, MAX_RECORD_BYTES,
};
use azlin_wire::{
    head::Header,
    verbs::{DropReceipts, RequestUpload},
};
use azul_storage::{
    beneath::{BeneathError, Dir, Kind, Names, Stat},
    ids::random_seed,
};

/// The most entries of the folder that are looked at in one listing.
pub const MAX_ENTRIES: usize = 200_000;
/// The most bytes of an ack: a signed map of the storage, the receipts, and what stands around them.
pub const MAX_ACK_BYTES: u64 = MAX_SIGNED as u64 + DropReceipts::MOST + 1024;
/// The start of the name of a file that is being written.
pub static TEMP_PREFIX: &str = ".tmp-";
/// The two sides (one group) read a file, the one that wrote it writes it, nobody else sees it.
const FILE_MODE: u32 = 0o640;

/// Why a file of the spool was not read or written.
#[derive(Debug)]
pub enum SpoolError {
    /// The folder has no such file.
    Missing,
    /// The name is there, and it is no plain file: a link, a pipe, a folder.
    NoFile,
    /// The file is bigger than the caller takes.
    TooLarge,
    /// The system refused it: the disk is full, or this user may not.
    Io(io::Error),
}

impl fmt::Display for SpoolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SpoolError::Missing => f.write_str("there is no such file"),
            SpoolError::NoFile => f.write_str("it is a link, or no plain file"),
            SpoolError::TooLarge => f.write_str("the file is too large"),
            SpoolError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SpoolError {}

impl From<io::Error> for SpoolError {
    fn from(e: io::Error) -> SpoolError {
        if e.kind() == io::ErrorKind::NotFound {
            SpoolError::Missing
        } else {
            SpoolError::Io(e)
        }
    }
}

impl From<BeneathError> for SpoolError {
    fn from(e: BeneathError) -> SpoolError {
        match e {
            BeneathError::Io(e) => e.into(),
            BeneathError::ThroughLink(_) | BeneathError::CrossesMount(_) => SpoolError::NoFile,
            BeneathError::BadName(_) => SpoolError::Io(io::Error::other(e.to_string())),
        }
    }
}

/// What the spool holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    /// Sealed files.
    pub files: u64,
    /// Their bytes.
    pub bytes: u64,
    /// Acks that wait to be read.
    pub acks: u64,
    /// The listing stopped at [`MAX_ENTRIES`].
    pub capped: bool,
}

/// A sealed file, as the folder shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sealed {
    pub bytes: u64,
    /// When it was written, in seconds since 1970.
    pub at: u64,
}

/// The spool folder, open.
#[derive(Debug)]
pub struct Spool {
    dir: Dir,
}

fn seconds(stat: &Stat) -> u64 {
    stat.mtime_ns / 1_000_000_000
}

/// At most `max` bytes of a file, and [`SpoolError::TooLarge`] when it has more.
fn read_whole(file: File, max: u64) -> Result<Vec<u8>, SpoolError> {
    let mut bytes = Vec::new();
    file.take(max.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(SpoolError::TooLarge);
    }
    Ok(bytes)
}

impl Spool {
    /// Opens the folder at `path`. A link on the way to it is followed: the folder above belongs to root, who may have moved
    /// the spool to a larger disk.
    ///
    /// # Errors
    ///
    /// It is not there, is no folder, or this user may not read it.
    pub fn open(path: &Path) -> io::Result<Spool> {
        Dir::open_following(path).map(|dir| Spool { dir })
    }

    /// Opens the folder, and makes it before when it is not there. The install step makes it for the two sides (owner the
    /// deliver user, group `azlin`, mode 2770); a folder that is there is left as it is. One that this program makes (a test,
    /// a first start without the install step) is private to its owner and the group.
    ///
    /// # Errors
    ///
    /// The reason it cannot be made or opened.
    pub fn open_or_make(path: &Path) -> io::Result<Spool> {
        match Spool::open(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            opened => return opened,
        }
        fs::create_dir_all(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o770))?;
        }
        Spool::open(path)
    }

    /// Writes `file` whole: a new file under a random name, flushed to the disk, then renamed. The name of the new file ends in
    /// nothing that the other side or a count looks for.
    fn put(&self, file: &str, bytes: &[u8]) -> Result<(), SpoolError> {
        let temp = format!("{TEMP_PREFIX}{:016x}", random_seed());
        let mut new = self.dir.create_new(&temp, FILE_MODE)?;
        let written = new.write_all(bytes).and_then(|()| new.sync_all());
        drop(new);
        let done = written
            .map_err(SpoolError::from)
            .and_then(|()| self.dir.rename(&temp, &self.dir, file).map_err(SpoolError::from));
        if done.is_err() {
            // drop: the error that is returned is the one that counts; a temp file that stays is swept when it is a day old.
            let _ = self.dir.unlink(&temp);
            return done;
        }
        self.dir.sync();
        Ok(())
    }

    /// Removes `file`; a missing one is fine.
    fn remove(&self, file: &str) {
        // drop: what cannot be removed is in the folder at the next pass, which removes it again.
        let _ = self.dir.unlink(file);
    }

    /// The names in the folder, at most [`MAX_ENTRIES`], and whether there are more. A folder that cannot be read has none.
    fn names(&self) -> (Vec<String>, bool) {
        let (names, capped) = match self.dir.names_up_to(MAX_ENTRIES) {
            Ok(Names::All(names)) => (names, false),
            Ok(Names::First(names)) => (names, true),
            Err(_) => (Vec::new(), false),
        };
        // a name that is no text is none of ours
        (names.into_iter().filter_map(|name| name.into_string().ok()).collect(), capped)
    }

    /// Writes the question `ask` and the sealed file `name`, each whole. The sync side looks for sealed files, so the question
    /// is there first.
    ///
    /// # Errors
    ///
    /// The reason one of them cannot be written; no half file is left under a final name.
    pub fn write_sealed(&self, name: &str, ask: &[u8], bytes: &[u8]) -> Result<(), SpoolError> {
        self.put(&ask_file(name), ask)?;
        self.put(&sealed_file(name), bytes)
    }

    /// Writes the ack of `name`: the paper that proves that the storage has it.
    ///
    /// # Errors
    ///
    /// The reason it cannot be written.
    pub fn write_ack(&self, name: &str, paper: &[u8]) -> Result<(), SpoolError> {
        self.put(&ack_file(name), paper)
    }

    /// Writes a note next to a file that is not done.
    ///
    /// # Errors
    ///
    /// The reason it cannot be written.
    pub fn write_note(&self, name: &str, json: &str) -> Result<(), SpoolError> {
        self.put(&err_file(name), json.as_bytes())
    }

    /// The size and the time of the sealed file `name`; `None` when there is no such plain file.
    #[must_use]
    pub fn sealed(&self, name: &str) -> Option<Sealed> {
        let stat = self.dir.lstat(&sealed_file(name)).ok()?;
        (stat.kind == Kind::File).then(|| Sealed {
            bytes: stat.size,
            at: seconds(&stat),
        })
    }

    /// Whether the sealed file `name` is in the spool.
    #[must_use]
    pub fn has_sealed(&self, name: &str) -> bool {
        self.sealed(name).is_some()
    }

    /// Whether something has the name of the note of `name`.
    #[must_use]
    pub fn has_note(&self, name: &str) -> bool {
        self.dir.lstat(&err_file(name)).is_ok()
    }

    /// The bytes of the sealed file `name`, at most `max`.
    ///
    /// # Errors
    ///
    /// The reason it cannot be read, or that it is bigger than `max`.
    pub fn read_sealed(&self, name: &str, max: u64) -> Result<Vec<u8>, SpoolError> {
        let (file, stat) = self.dir.open_read(&sealed_file(name))?;
        if stat.size > max {
            return Err(SpoolError::TooLarge);
        }
        read_whole(file, max)
    }

    /// The question to the storage about `name`, as the deliver side made it.
    ///
    /// # Errors
    ///
    /// The reason it cannot be read, or that it is bigger than a question can be.
    pub fn read_ask(&self, name: &str) -> Result<Vec<u8>, SpoolError> {
        let (file, _) = self.dir.open_read(&ask_file(name))?;
        read_whole(file, RequestUpload::MOST)
    }

    /// The bytes of the ack of `name`, `None` when there is none.
    ///
    /// # Errors
    ///
    /// The reason it cannot be read.
    pub fn read_ack(&self, name: &str) -> Result<Option<Vec<u8>>, SpoolError> {
        match self.dir.open_read(&ack_file(name)).map_err(SpoolError::from) {
            Ok((file, _)) => read_whole(file, MAX_ACK_BYTES).map(Some),
            Err(SpoolError::Missing) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// The code of the note next to `name`, when there is one.
    #[must_use]
    pub fn note_code(&self, name: &str) -> Option<String> {
        let (file, _) = self.dir.open_read(&err_file(name)).ok()?;
        let bytes = read_whole(file, MAX_RECORD_BYTES as u64).ok()?;
        ErrNote::parse(&bytes).ok().map(|note| note.code)
    }

    /// Removes every file of `name`; what is not there is fine. The sealed file goes first: without it nothing is uploaded.
    pub fn remove_all(&self, name: &str) {
        for file in [sealed_file(name), ask_file(name), ack_file(name), err_file(name)] {
            self.remove(&file);
        }
    }

    /// Removes the ack of `name` (so the sync side uploads and checks it again).
    pub fn remove_ack(&self, name: &str) {
        self.remove(&ack_file(name));
    }

    /// Removes the note of `name`.
    pub fn remove_note(&self, name: &str) {
        self.remove(&err_file(name));
    }

    /// The names that have an ack, in the order of the names. Something else than a file that has the name of an ack counts:
    /// the deliver side cannot read it, removes it, and the sync side writes a new one.
    #[must_use]
    pub fn acked_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .names()
            .0
            .iter()
            .filter_map(|file| file.strip_suffix(".ack"))
            .filter(|name| valid_name(name))
            .map(str::to_string)
            .collect();
        names.sort();
        names
    }

    /// The names of the sealed files that have no ack, in the order of the names.
    #[must_use]
    pub fn waiting(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .names()
            .0
            .iter()
            .filter_map(|file| name_of_sealed(file))
            .filter(|name| self.dir.lstat(&ack_file(name)).is_err())
            .map(str::to_string)
            .collect();
        names.sort();
        names
    }

    /// How many seconds ago the ack of `name` was written; `None` when there is none.
    #[must_use]
    pub fn ack_age(&self, name: &str, now: u64) -> Option<u64> {
        let stat = self.dir.lstat(&ack_file(name)).ok()?;
        Some(now.saturating_sub(seconds(&stat)))
    }

    /// How much the spool holds.
    #[must_use]
    pub fn usage(&self) -> Usage {
        let (names, capped) = self.names();
        let mut usage = Usage {
            capped,
            ..Usage::default()
        };
        for file in &names {
            if name_of_sealed(file).is_some() {
                usage.files += 1;
                usage.bytes += self.dir.lstat(file).map_or(0, |stat| stat.size);
            } else if file.ends_with(".ack") {
                usage.acks += 1;
            }
        }
        usage
    }

    /// Removes the temp files that a crash left, when they are older than `older_than` seconds.
    pub fn sweep_temp(&self, now: u64, older_than: u64) {
        for file in self.names().0 {
            if !file.starts_with(TEMP_PREFIX) {
                continue;
            }
            if self.dir.lstat(&file).is_ok_and(|stat| now.saturating_sub(seconds(&stat)) > older_than) {
                self.remove(&file);
            }
        }
    }
}
