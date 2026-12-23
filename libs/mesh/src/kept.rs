//! The signed list as a file. Two programs of one machine use it (a service, and a command that a person types), so every change goes
//! read, decide, write under one lock: without it both read number 4, both sign number 5, and one of the two changes is lost.
//!
//! The file is the truth, not what a program remembers: [`Kept::held`] looks at each question whether the file is another one, so a server that a command
//! took out is out for the running service as well.

use std::{
    fmt,
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant, SystemTime},
};

use azul_crypto::{
    sig::{SigningKeys, VerifyKeys},
    Rng,
};

use crate::{
    hex,
    list::{better, judge, List, News, Refused, Signed, Stand, Taken, MOST_BEFORE, MOST_BYTES},
    record::Answer,
    unhex,
};

/// The first word of the question which list another server holds.
pub static WORD: &str = "mesh-list";

/// How long a change waits for another one that is being made. Somebody who keeps the lock is said, and stops nobody for ever.
const WAIT: Duration = Duration::from_secs(30);

/// Why the file could not be used.
#[derive(Debug)]
pub enum Trouble {
    /// The disk, or the rights of the file.
    Io(PathBuf, io::Error),
    /// The list that was offered, or the one in the file, is not taken.
    Refused(Refused),
    /// The program did not want the change after all.
    Stopped(String),
}

impl fmt::Display for Trouble {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Trouble::Io(path, error) => write!(out, "{}: {error}", path.display()),
            Trouble::Refused(refused) => refused.fmt(out),
            Trouble::Stopped(why) => out.write_str(why),
        }
    }
}

impl std::error::Error for Trouble {}

impl From<Refused> for Trouble {
    fn from(refused: Refused) -> Trouble {
        Trouble::Refused(refused)
    }
}

/// By what a file is known to be another one: every list is written as a new file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    changed: Option<SystemTime>,
    bytes: u64,
    number: u64,
}

impl Stamp {
    fn of(about: &fs::Metadata) -> Stamp {
        #[cfg(unix)]
        let number = std::os::unix::fs::MetadataExt::ino(about);
        #[cfg(not(unix))]
        let number = 0;
        Stamp { changed: about.modified().ok(), bytes: about.len(), number }
    }
}

/// What was read last.
#[derive(Debug, Default)]
struct Last {
    stamp: Option<Stamp>,
    list: Option<Arc<Signed>>,
    trouble: Option<String>,
}

/// The file of the list of one network.
#[derive(Debug)]
pub struct Kept {
    path: PathBuf,
    network: String,
    owner: VerifyKeys,
    last: Mutex<Last>,
}

impl Kept {
    /// The list of `network` in the file `path`, in a folder that is there, belongs to the user of the service, and that nobody else can write to.
    /// `owner` is whom this machine trusts.
    #[must_use]
    pub fn new(path: &Path, network: &str, owner: VerifyKeys) -> Kept {
        Kept { path: path.to_path_buf(), network: network.to_string(), owner, last: Mutex::default() }
    }

    fn io(&self, error: io::Error) -> Trouble {
        Trouble::Io(self.path.clone(), error)
    }

    fn folder(&self) -> &Path {
        self.path.parent().filter(|folder| !folder.as_os_str().is_empty()).unwrap_or(Path::new("."))
    }

    /// The list in the file, checked again. `None` when there is no file. A file that cannot be read is trouble and never "no list": a server that
    /// took it for none would leave its network.
    ///
    /// # Errors
    ///
    /// The disk, or a file that holds no list of this owner and network.
    pub fn read(&self) -> Result<Option<Signed>, Trouble> {
        Ok(self.read_stamped()?.map(|(signed, _)| signed))
    }

    fn read_stamped(&self) -> Result<Option<(Signed, Stamp)>, Trouble> {
        let file = match File::open(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(self.io(error)),
        };
        let stamp = Stamp::of(&file.metadata().map_err(|error| self.io(error))?);
        let mut text = String::new();
        file.take(MOST_BYTES as u64 + 1).read_to_string(&mut text).map_err(|error| self.io(error))?;
        Ok(Some((judge(None, &text, &self.network, &self.owner)?.held, stamp)))
    }

    /// The list that holds now, for every question who is a member. It costs a look at the file, and a read when somebody has changed it. While the file cannot be
    /// read, the last good list holds ([`Kept::trouble`] says why); when it was removed there is none.
    #[must_use]
    pub fn held(&self) -> Option<Arc<Signed>> {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        let stamp = match fs::metadata(&self.path) {
            Ok(about) => Stamp::of(&about),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                *last = Last::default();
                return None;
            }
            Err(error) => {
                last.trouble = Some(self.io(error).to_string());
                return last.list.clone();
            }
        };
        if last.stamp != Some(stamp) {
            match self.read_stamped() {
                Ok(read) => {
                    let (list, stamp) = read.map_or((None, None), |(signed, stamp)| (Some(Arc::new(signed)), Some(stamp)));
                    *last = Last { stamp, list, trouble: None };
                }
                Err(trouble) => (last.stamp, last.trouble) = (Some(stamp), Some(trouble.to_string())),
            }
        }
        last.list.clone()
    }

    /// Why the file could not be read when [`Kept::held`] looked last.
    #[must_use]
    pub fn trouble(&self) -> Option<String> {
        self.last.lock().unwrap_or_else(PoisonError::into_inner).trouble.clone()
    }

    /// Waits until no other program or thread changes a list of this folder. The lock ends with the returned file, also when the program is killed. It is
    /// the folder itself: a file for it would belong to whoever came first, and a person may type the command as another user than the service.
    fn lock(&self) -> Result<File, Trouble> {
        #[cfg(unix)]
        let (path, file) = (self.folder().to_path_buf(), File::open(self.folder()));
        // Windows locks no folder.
        #[cfg(not(unix))]
        let (path, file) = {
            let path = self.path.with_extension("lock");
            let file = OpenOptions::new().create(true).truncate(false).write(true).open(&path);
            (path, file)
        };
        let trouble = |error| Trouble::Io(path.clone(), error);
        let file = file.map_err(trouble)?;
        let end = Instant::now() + WAIT;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(TryLockError::WouldBlock) if Instant::now() < end => std::thread::sleep(Duration::from_millis(5)),
                Err(TryLockError::WouldBlock) => return Err(trouble(io::Error::new(io::ErrorKind::TimedOut, "another program keeps it locked"))),
                Err(TryLockError::Error(error)) => return Err(trouble(error)),
            }
        }
    }

    /// Writes the list whole or not at all. Only under [`Kept::lock`], so the name of the part is used by one at a time.
    fn write(&self, signed: &Signed) -> Result<(), Trouble> {
        let mut part = self.path.clone().into_os_string();
        part.push(".part");
        let part = PathBuf::from(part);
        let written = (|| {
            match fs::remove_file(&part) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
            let mut options = OpenOptions::new();
            // A new file and nothing else, so that no link that lies there is followed.
            options.create_new(true).write(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let mut file = options.open(&part)?;
            // A command of root writes it for the service, whose folder this is.
            #[cfg(unix)]
            {
                use std::os::unix::fs::{fchown, MetadataExt};
                let (folder, own) = (fs::metadata(self.folder())?, file.metadata()?);
                if folder.uid() != own.uid() {
                    fchown(&file, Some(folder.uid()), Some(folder.gid()))?;
                }
            }
            file.write_all(signed.text().as_bytes())?;
            file.sync_all()?;
            fs::rename(&part, &self.path)?;
            // The new name is on the disk as well: a removal must outlive a power cut.
            #[cfg(unix)]
            File::open(self.folder())?.sync_all()?;
            Ok(())
        })();
        written.map_err(|error| self.io(error))
    }

    /// Takes the list `text` that another server or the owner offers, when it is newer than the one in the file. What comes back is the list that holds then,
    /// whoever wrote it. [`News::LostChange`] and [`Refused::Conflict`] are to be said to the owner.
    ///
    /// # Errors
    ///
    /// Why it is not taken ([`judge`]), or the disk.
    pub fn offer(&self, text: &str) -> Result<Taken, Trouble> {
        // First without the lock: most are not new, and a text that is no list keeps nobody waiting.
        let taken = judge(self.held().as_deref(), text, &self.network, &self.owner)?;
        if taken.news == News::Same {
            return Ok(taken);
        }
        let _lock = self.lock()?;
        let held = self.read()?;
        let taken = judge(held.as_ref(), text, &self.network, &self.owner)?;
        if taken.news != News::Same {
            self.write(&taken.held)?;
        }
        Ok(taken)
    }

    /// The question by which another server learns which list is held here. It is put to every server now and then, and [`Kept::take`] gets the answer.
    #[must_use]
    pub fn question(&self) -> Vec<u8> {
        format!("{WORD} {}", hex(&Stand::of(self.held().as_deref()).bytes())).into_bytes()
    }

    /// Answers that question of another server: the first record and the body. `None` for a question about something else.
    #[must_use]
    pub fn answer(&self, question: &[u8]) -> Option<(&'static str, Vec<u8>)> {
        let said = std::str::from_utf8(question).ok()?.strip_prefix(WORD)?.strip_prefix(' ')?;
        let Some(said) = unhex(said).and_then(|bytes| bytes.try_into().ok()) else { return Some(("none", Vec::new())) };
        Some(better(self.held().as_deref(), Stand::read(&said)).map_or(("same", Vec::new()), |better| ("list", better.text().as_bytes().to_vec())))
    }

    /// Takes the answer to [`Kept::question`].
    ///
    /// # Errors
    ///
    /// As [`Kept::offer`].
    pub fn take(&self, answer: &Answer) -> Result<News, Trouble> {
        if answer.first != b"list" {
            return Ok(News::Same);
        }
        let text = std::str::from_utf8(&answer.body).map_err(|_| Trouble::Refused(Refused::Malformed("it is no text".to_string())))?;
        self.offer(text).map(|taken| taken.news)
    }

    /// Changes the list and signs it with the next serial. `change` gets the list as it is in the file at that moment, under the lock, so no
    /// other change of this machine can fall between; one of another computer of the owner can ([`News::LostChange`]), so get the newest list of the servers
    /// first. `now` is the time for people to read. Whatever `change` does to anything but the servers does not count. Without a file it is the
    /// first list of a new network: say so before, when there should be one.
    ///
    /// # Errors
    ///
    /// The words of `change` when it stops, a list that cannot be signed, or the disk.
    pub fn change(&self, keys: &SigningKeys, now: u64, rng: &mut dyn Rng, change: impl FnOnce(&mut List) -> Result<(), String>) -> Result<Signed, Trouble> {
        if keys.verify_keys() != self.owner {
            return Err(Trouble::Stopped("these are not the keys of the owner of this network".to_string()));
        }
        let _lock = self.lock()?;
        let held = self.read()?.map(|signed| signed.list().clone());
        let mut list = held.clone().unwrap_or_else(|| List::new(&self.network));
        change(&mut list).map_err(Trouble::Stopped)?;
        let serial = held.as_ref().map_or(0, |held| held.serial).checked_add(1).ok_or_else(|| Trouble::Stopped("the numbers of the lists are used up".to_string()))?;
        let before = held.iter().flat_map(|held| std::iter::once(held.digest()).chain(held.before.iter().copied())).take(MOST_BEFORE).collect();
        let signed = Signed::sign(List { network: self.network.clone(), serial, issued: now, before, servers: list.servers }, keys, rng)?;
        self.write(&signed)?;
        Ok(signed)
    }
}

#[cfg(test)]
#[path = "kept_test.rs"]
mod tests;
