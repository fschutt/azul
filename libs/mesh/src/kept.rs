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
    list::{better, judge, List, News, Refused, Signed, Stand, Taken, Wrong, MOST_BEFORE, MOST_BYTES},
    me::Member,
    peer::Failed,
    record::Reply,
    unhex, Id,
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
    /// Another program keeps this locked, longer than a change takes.
    Locked(PathBuf),
    /// The list that was offered, or the one in the file, is not taken.
    Refused(Refused),
}

impl fmt::Display for Trouble {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Trouble::Io(path, error) => write!(out, "{}: {error}", path.display()),
            Trouble::Locked(path) => write!(out, "{}: another program keeps it locked", path.display()),
            Trouble::Refused(refused) => refused.fmt(out),
        }
    }
}

impl std::error::Error for Trouble {}

impl From<Refused> for Trouble {
    fn from(refused: Refused) -> Trouble {
        Trouble::Refused(refused)
    }
}

/// Why a list was not changed. `E` is why the program did not want the change after all.
#[derive(Debug)]
pub enum NotChanged<E> {
    Stopped(E),
    /// These are not the keys of the owner of this network.
    NotTheOwner,
    /// There is no number after the one of the list that is here.
    NumbersUsedUp,
    Trouble(Trouble),
}

impl<E: fmt::Display> fmt::Display for NotChanged<E> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotChanged::Stopped(why) => why.fmt(out),
            NotChanged::NotTheOwner => out.write_str("these are not the keys of the owner of this network"),
            NotChanged::NumbersUsedUp => out.write_str("the numbers of the lists are used up"),
            NotChanged::Trouble(trouble) => trouble.fmt(out),
        }
    }
}

impl<E: fmt::Debug + fmt::Display> std::error::Error for NotChanged<E> {}

impl<E> From<Trouble> for NotChanged<E> {
    fn from(trouble: Trouble) -> NotChanged<E> {
        NotChanged::Trouble(trouble)
    }
}

/// Why this server does not know whether another one has a newer list.
#[derive(Debug)]
pub enum NotCompared {
    /// The question has no answer.
    Failed(Failed),
    /// The other server cannot read its own list.
    TheirsNotRead,
    /// The answer says something that this version does not know.
    Odd,
    /// The list that it gave is not taken, or the file of this server cannot be used.
    Trouble(Trouble),
}

impl fmt::Display for NotCompared {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotCompared::Failed(failed) => failed.fmt(out),
            NotCompared::TheirsNotRead => out.write_str("the other server cannot read its own list of servers"),
            NotCompared::Odd => out.write_str("the answer about the list of servers says something that this version does not know"),
            NotCompared::Trouble(trouble) => trouble.fmt(out),
        }
    }
}

impl std::error::Error for NotCompared {}

impl From<Trouble> for NotCompared {
    fn from(trouble: Trouble) -> NotCompared {
        NotCompared::Trouble(trouble)
    }
}

/// Which list holds now.
#[must_use]
#[derive(Clone, Debug, Default)]
pub enum Held {
    /// There is no file: this server is in no network.
    #[default]
    NoFile,
    List(Arc<Signed>),
    /// The file cannot be read now. The last good list holds.
    Before(Arc<Signed>, Arc<Trouble>),
    /// The file cannot be read, and there is no good list from before: nobody knows who is a member.
    NotRead(Arc<Trouble>),
}

impl Held {
    #[must_use]
    pub const fn list(&self) -> Option<&Arc<Signed>> {
        match self {
            Held::List(signed) | Held::Before(signed, _) => Some(signed),
            Held::NoFile | Held::NotRead(_) => None,
        }
    }

    /// Whether the list names the server `id`.
    pub fn member(&self, id: &Id) -> Member {
        match self {
            Held::List(signed) | Held::Before(signed, _) if signed.list().server(id).is_some() => Member::Yes,
            Held::List(_) | Held::Before(..) | Held::NoFile => Member::No,
            Held::NotRead(_) => Member::NotKnown,
        }
    }

    fn signed(&self) -> Option<&Signed> {
        self.list().map(Arc::as_ref)
    }

    /// What holds when the file cannot be read now.
    fn but(&self, trouble: Trouble) -> Held {
        let trouble = Arc::new(trouble);
        match self {
            Held::List(signed) | Held::Before(signed, _) => Held::Before(Arc::clone(signed), trouble),
            Held::NoFile | Held::NotRead(_) => Held::NotRead(trouble),
        }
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

/// What was read last, and of which file: none when it has to be read again.
#[derive(Debug, Default)]
struct Last {
    stamp: Option<Stamp>,
    held: Held,
}

fn text_of(bytes: &[u8]) -> Result<&str, Trouble> {
    std::str::from_utf8(bytes).map_err(|_| Trouble::Refused(Wrong::NotText.into()))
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
        let mut bytes = Vec::new();
        file.take(MOST_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(|error| self.io(error))?;
        if bytes.len() > MOST_BYTES {
            return Err(Trouble::Refused(Wrong::TooLong.into()));
        }
        Ok(Some((judge(None, text_of(&bytes)?, &self.network, &self.owner)?.held, stamp)))
    }

    /// The list that holds now, for every question who is a member. It costs a look at the file, and a read when somebody has changed it.
    pub fn held(&self) -> Held {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        let stamp = match fs::metadata(&self.path) {
            Ok(about) => Some(Stamp::of(&about)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                *last = Last::default();
                return Held::NoFile;
            }
            Err(error) => {
                *last = Last { stamp: None, held: last.held.but(self.io(error)) };
                return last.held.clone();
            }
        };
        if last.stamp.is_none() || last.stamp != stamp {
            *last = match self.read_stamped() {
                Ok(Some((signed, stamp))) => Last { stamp: Some(stamp), held: Held::List(Arc::new(signed)) },
                Ok(None) => Last::default(),
                // The same bytes are no better the next time.
                Err(trouble @ Trouble::Refused(_)) => Last { stamp, held: last.held.but(trouble) },
                // The disk may give them the next time.
                Err(trouble @ (Trouble::Io(..) | Trouble::Locked(_))) => Last { stamp: None, held: last.held.but(trouble) },
            };
        }
        last.held.clone()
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
                Err(TryLockError::WouldBlock) => return Err(Trouble::Locked(path)),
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
        let taken = judge(self.held().signed(), text, &self.network, &self.owner)?;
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
        format!("{WORD} {}", hex(&Stand::of(self.held().signed()).bytes())).into_bytes()
    }

    /// Answers that question of another server: the first record and the body. `None` for a question about something else.
    ///
    /// The first record is `list` with a newer list as the body, `same` when there is none here, `unread` when this server cannot read its own, and `odd` for a
    /// question that this version does not know.
    #[must_use]
    pub fn answer(&self, question: &[u8]) -> Option<(&'static str, Vec<u8>)> {
        let said = std::str::from_utf8(question).ok()?.strip_prefix(WORD)?.strip_prefix(' ')?;
        let Some(said) = unhex(said).and_then(|bytes| bytes.try_into().ok()) else { return Some(("odd", Vec::new())) };
        let held = self.held();
        if let Some(better) = better(held.signed(), Stand::read(&said)) {
            return Some(("list", better.text().as_bytes().to_vec()));
        }
        let word = match held {
            Held::NoFile | Held::List(_) => "same",
            Held::Before(..) | Held::NotRead(_) => "unread",
        };
        Some((word, Vec::new()))
    }

    /// Takes the answer to [`Kept::question`].
    ///
    /// # Errors
    ///
    /// [`NotCompared`].
    pub fn take(&self, answer: &Reply) -> Result<News, NotCompared> {
        match answer.first.as_slice() {
            b"list" => Ok(self.offer(text_of(&answer.body)?)?.news),
            b"same" => Ok(News::Same),
            b"unread" => Err(NotCompared::TheirsNotRead),
            _ => Err(NotCompared::Odd),
        }
    }

    /// Changes the list and signs it with the next serial. `change` gets the list as it is in the file at that moment, under the lock, so no
    /// other change of this machine can fall between; one of another computer of the owner can ([`News::LostChange`]), so get the newest list of the servers
    /// first. `now` is the time for people to read. Whatever `change` does to anything but the servers does not count. Without a file it is the
    /// first list of a new network: say so before, when there should be one.
    ///
    /// # Errors
    ///
    /// [`NotChanged`]; the file is as it was.
    pub fn change<E>(&self, keys: &SigningKeys, now: u64, rng: &mut dyn Rng, change: impl FnOnce(&mut List) -> Result<(), E>) -> Result<Signed, NotChanged<E>> {
        if keys.verify_keys() != self.owner {
            return Err(NotChanged::NotTheOwner);
        }
        let _lock = self.lock()?;
        let held = self.read()?.map(|signed| signed.list().clone());
        let mut list = held.clone().unwrap_or_else(|| List::new(&self.network));
        change(&mut list).map_err(NotChanged::Stopped)?;
        let serial = held.as_ref().map_or(0, |held| held.serial).checked_add(1).ok_or(NotChanged::NumbersUsedUp)?;
        let before = held.iter().flat_map(|held| std::iter::once(held.digest()).chain(held.before.iter().copied())).take(MOST_BEFORE).collect();
        let signed = Signed::sign(List { network: self.network.clone(), serial, issued: now, before, servers: list.servers }, keys, rng).map_err(Trouble::Refused)?;
        self.write(&signed)?;
        Ok(signed)
    }
}

#[cfg(test)]
#[path = "kept_test.rs"]
mod tests;
