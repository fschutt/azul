//! The folder of a site on the computer of the person who packages it, and everything that azproxy writes there.
//!
//! The person names the folder, but its files can be somebody else's: a repository that was cloned, an archive that was unpacked. It can hold
//! links. Example: a repository brings the link `.azproxy/report.txt -> /home/ann/.bashrc`. A report that is written with `fs::write` then
//! replaces the settings of Ann's shell. With `.azproxy -> /home/ann`, the build that is made anew removes `/home/ann/browser` first.
//!
//! So a [`RepoFolder`] is opened once, and each step goes from the open folder to one name in it ([`azlin_beneath`]):
//!
//! - A link in the place of a folder ends the command, and the sentence names the link.
//! - A file is written under a new name and then renamed. A link that has its name is replaced, and what the link leads to stays as it was.
//! - What is removed is removed from the open folder. A link in it goes, and what it leads to stays.

use std::{
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_beneath::{theirs::Refused, Cleared, Copying, Foreign, Kind, Modes, NoRel, Over, Rel, Stopped, Time, Who};
use azlin_sdt::text::visible_line;

/// The rights of a folder that is made here.
const FOLDERS: u32 = 0o755;
/// The most bytes that are read of a file whose text is asked for.
const MOST_TEXT: u64 = 64 * 1024 * 1024;

/// Who may read a file that is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Readers {
    /// Every user of this computer, as with the other files of the folder.
    Everybody,
    /// The person alone.
    Owner,
}

impl Readers {
    fn mode(self) -> u32 {
        match self {
            Readers::Everybody => 0o644,
            Readers::Owner => 0o600,
        }
    }
}

/// What became of a file that is only made where none is.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Made {
    New,
    /// Something has the name, and it stays.
    WasThere,
}

/// A folder of a site, open. See the module.
#[derive(Debug)]
pub struct RepoFolder {
    folder: Foreign,
    /// Its path, for a sentence. No file is opened by it.
    path: PathBuf,
}

fn rel(at: &str) -> Result<Rel, Failure> {
    Rel::parse(at).map_err(|error| no_name(&error))
}

fn no_name(error: &NoRel) -> Failure {
    Failure::new(exit::REFUSED, "folder-name", error.to_string())
}

impl RepoFolder {
    /// Opens the folder that the person named. When that is a link, it is one that they know.
    ///
    /// # Errors
    ///
    /// A failure (74) for a folder that is missing or cannot be read.
    pub fn open(path: &Path) -> Result<RepoFolder, Failure> {
        let folder = Foreign::open_chosen(path, Who::Stranger).map_err(|stopped| refused(path, stopped))?;
        Ok(RepoFolder { folder, path: path.to_path_buf() })
    }

    /// The folder `at` in this one, which is made when it is missing.
    ///
    /// # Errors
    ///
    /// A refusal (2) for a link or a file, there or on the way; (74) for the disk.
    pub fn folder(&self, at: &str) -> Result<RepoFolder, Failure> {
        let folder = self.folder.folder_made(&rel(at)?, FOLDERS).map_err(|stopped| self.refused(stopped))?;
        Ok(RepoFolder { folder, path: self.path.join(at) })
    }

    /// The path of `at`, for a sentence and for a command that the person starts later.
    #[must_use]
    pub fn path_of(&self, at: &str) -> PathBuf {
        self.path.join(at)
    }

    /// What is at `at`; `None` when nothing is. A link is a link, whatever it leads to.
    ///
    /// # Errors
    ///
    /// A refusal (2) for a link on the way; (74) for the disk.
    pub fn kind(&self, at: &str) -> Result<Option<Kind>, Failure> {
        match self.folder.look(&rel(at)?) {
            Ok(stat) => Ok(Some(stat.kind)),
            Err(Stopped { why: Refused::Missing, .. }) => Ok(None),
            Err(stopped) => Err(self.refused(stopped)),
        }
    }

    /// The bytes of the file `at`; `None` when there is none.
    ///
    /// # Errors
    ///
    /// A refusal (2) for a link or a folder of this name, and for a file of more than 64 MB; (74) for the disk.
    pub fn read(&self, at: &str) -> Result<Option<Vec<u8>>, Failure> {
        let (file, _) = match self.folder.read(&rel(at)?) {
            Ok(opened) => opened,
            Err(Stopped { why: Refused::Missing, .. }) => return Ok(None),
            Err(stopped) => return Err(self.refused(stopped)),
        };
        let mut bytes = Vec::new();
        file.take(MOST_TEXT + 1).read_to_end(&mut bytes).map_err(|error| self.failed(at, &error))?;
        if bytes.len() as u64 > MOST_TEXT {
            return Err(Failure::new(exit::REFUSED, "folder-file", format!("{} is larger than {} MB", self.shown(at), MOST_TEXT / (1024 * 1024))));
        }
        Ok(Some(bytes))
    }

    /// The text of the file `at`; `None` when there is none.
    ///
    /// # Errors
    ///
    /// As [`RepoFolder::read`], and a refusal (2) for a file that is no text.
    pub fn text(&self, at: &str) -> Result<Option<String>, Failure> {
        let Some(bytes) = self.read(at)? else { return Ok(None) };
        String::from_utf8(bytes).map(Some).map_err(|_| Failure::new(exit::REFUSED, "folder-file", format!("{} is no text in UTF-8", self.shown(at))))
    }

    /// Writes the file `at`, and the folders on the way that are missing. A file or a link of this name is replaced.
    ///
    /// # Errors
    ///
    /// A refusal (2) for a link on the way and for a folder of this name; (74) for the disk.
    pub fn write(&self, at: &str, bytes: &[u8], readers: Readers) -> Result<(), Failure> {
        let modes = Modes { file: readers.mode(), folders: FOLDERS };
        self.folder.write(&rel(at)?, &mut &*bytes, modes).map(drop).map_err(|stopped| self.refused(stopped))
    }

    /// Writes the file `at` when nothing has the name yet, and the folders on the way that are missing.
    ///
    /// # Errors
    ///
    /// A refusal (2) for a link on the way; (74) for the disk. Then the file is not there.
    pub fn write_new(&self, at: &str, bytes: &[u8]) -> Result<Made, Failure> {
        let place = rel(at)?;
        let mut file = match self.folder.new_file(&place, Modes { file: Readers::Everybody.mode(), folders: FOLDERS }) {
            Ok(file) => file,
            Err(Stopped { why: Refused::Taken, .. }) => return Ok(Made::WasThere),
            Err(stopped) => return Err(self.refused(stopped)),
        };
        if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
            drop(file);
            // the disk is full, for example; the error of the write is the one that is told
            let _ = self.folder.remove(&place);
            return Err(self.failed(at, &error));
        }
        Ok(Made::New)
    }

    /// Copies the file `from` of the folder `source` to `at`, with its rights.
    ///
    /// # Errors
    ///
    /// A refusal (2) for a link in one of the two folders; (74) for the disk.
    pub fn copy(&self, source: &RepoFolder, from: &str, at: &str) -> Result<(), Failure> {
        let (from, to) = (rel(from)?, rel(at)?);
        // whose fault it is stands in the sentence: the place in the source or the one here
        match source.kind_of(&from)? {
            Kind::File => {}
            Kind::Dir | Kind::Link | Kind::Fifo | Kind::Socket | Kind::Device | Kind::Other => return Err(not_plain(&source.path.join(from.to_string()))),
        }
        source.folder.copy_to(&from, &self.folder, &to, Copying { over: Over::Stays, time: Time::Now, folders: FOLDERS, most: u64::MAX }).map(drop).map_err(|stopped| self.refused(stopped))
    }

    fn kind_of(&self, at: &Rel) -> Result<Kind, Failure> {
        self.folder.look(at).map(|stat| stat.kind).map_err(|stopped| self.refused(stopped))
    }

    /// Takes away what is at `at` with everything in it. A name that is free is fine.
    ///
    /// # Errors
    ///
    /// A refusal (2) for a link on the way; (74) for the disk.
    pub fn clear(&self, at: &str) -> Result<(), Failure> {
        match self.folder.clear(&rel(at)?, usize::MAX) {
            Ok(Cleared::All) | Err(Stopped { why: Refused::Missing, .. }) => Ok(()),
            Ok(Cleared::Rest) => Err(self.failed(at, &io::ErrorKind::DirectoryNotEmpty.into())),
            Err(stopped) => Err(self.refused(stopped)),
        }
    }

    fn shown(&self, at: &str) -> String {
        visible_line(&self.path.join(at).display().to_string())
    }

    fn failed(&self, at: &str, error: &io::Error) -> Failure {
        Failure::io(&self.shown(at), error)
    }

    fn refused(&self, stopped: Stopped) -> Failure {
        refused(&self.path, stopped)
    }
}

/// The sentence for a step below `folder` that was not made.
fn refused(folder: &Path, stopped: Stopped) -> Failure {
    let place = if stopped.at.is_empty() { folder.to_path_buf() } else { folder.join(&stopped.at) };
    match stopped.why {
        Refused::Another => not_plain(&place),
        why @ (Refused::Missing | Refused::Taken | Refused::NoName | Refused::Git | Refused::NotPossible | Refused::HeldOpen | Refused::Io(_)) => Failure::io(&visible_line(&place.display().to_string()), &why.into()),
    }
}

fn not_plain(place: &Path) -> Failure {
    let place = visible_line(&place.display().to_string());
    Failure::new(exit::REFUSED, "folder-link", format!("{place} is a link, or no plain file or folder. azproxy goes through no link that came with a folder: take it away, and start again"))
}

#[cfg(all(test, unix))]
#[path = "repofolder_test.rs"]
mod tests;
