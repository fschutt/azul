//! The signed list as a file. Two programs of one machine use it (a service, and a command that a person types), so every change goes
//! read, decide, write under one lock: without it both read number 4, both sign number 5, and one of the two changes is lost.
//!
//! The file is the truth, not what a program remembers: [`Kept::held`] looks at each question whether the file is another one, so a server that a command
//! took out is out for the running service as well. With one exception: what holds never goes back. A newer list that cannot be stored holds from the moment that
//! it was checked ([`Held::NotStored`]), and a file with an older one (a backup that somebody played back) changes nothing.
//!
//! A program that was not running may have missed a removal, and no file can say so. So it asks the others before it answers anybody
//! ([`crate::door::Begun`]), and [`Kept::rows`] says of each server which list it has.

use std::{
    cmp::Ordering,
    collections::BTreeMap,
    fmt,
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};

use azul_crypto::{
    sig::{SigningKeys, VerifyKeys},
    Rng,
};

use crate::{
    list::{judge, salvage, tell, Known, List, News, Refused, Signed, Stand, Taken, Told, Wrong, MOST_KNOWN_BYTES},
    me::{Member, Members},
    peer::{lock, Failed},
    record::{Reply, MOST_RECORD},
    Id, NetworkKind,
};

/// The first word of the question which list another server holds.
pub static WORD: &str = "mesh-list";
/// The most bytes of the body of its answer.
pub const MOST_ANSWER: usize = MOST_KNOWN_BYTES;

/// How long a change waits for another one that is being made. Somebody who keeps the lock is said, and stops nobody for ever.
const WAIT: Duration = Duration::from_secs(30);

/// Why the file could not be used.
#[derive(Clone, Debug)]
pub enum Trouble {
    /// The disk, or the rights of the file.
    Io(PathBuf, Arc<io::Error>),
    /// The list is in its place, and may be gone after a power cut.
    NotSafe(PathBuf, Arc<io::Error>),
    /// Another program keeps this locked, longer than a change takes.
    Locked(PathBuf),
    /// Others than the user of this folder can write to it or open it: they could put an older list there, or keep it locked.
    OpenFolder(PathBuf),
    /// The file holds an older list, or one without a removal that is known here.
    OldFile(PathBuf),
    /// The file holds another list with the number of the one that is known, which another program put there. The next change of the owner makes it good.
    OtherFile(PathBuf),
    /// The list that was offered, or the one in the file, is not taken.
    Refused(Refused),
}

impl fmt::Display for Trouble {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Trouble::Io(path, error) => write!(out, "{}: {error}", path.display()),
            Trouble::NotSafe(path, error) => write!(out, "{}: the list may be gone after a power cut: {error}", path.display()),
            Trouble::Locked(path) => write!(out, "{}: another program keeps it locked", path.display()),
            Trouble::OpenFolder(path) => write!(out, "{}: others can write to this folder or open it, and it must belong to this program alone", path.display()),
            Trouble::OldFile(path) => write!(out, "{}: an older list is in this file than the one that is known", path.display()),
            Trouble::OtherFile(path) => write!(out, "{}: another list with the same number is in this file", path.display()),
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
    /// There is no list of this network here: get it first ([`Kept::offer`]), or found the network ([`Kept::found`]).
    NoList,
    /// The network is there already, so it is not founded again.
    IsThere,
    /// The system gave no randomness.
    NoRandomness,
    /// There is no number after the one of the list that is here.
    NumbersUsedUp,
    Trouble(Trouble),
}

impl<E: fmt::Display> fmt::Display for NotChanged<E> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotChanged::Stopped(why) => why.fmt(out),
            NotChanged::NotTheOwner => out.write_str("these are not the keys of the owner of this network"),
            NotChanged::NoList => out.write_str("there is no list of this network here"),
            NotChanged::IsThere => out.write_str("this network is there already"),
            NotChanged::NoRandomness => out.write_str("the system gave no randomness"),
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

/// Whether a list that holds is in its file.
#[must_use]
#[derive(Clone, Debug)]
pub enum Stored {
    Safe,
    /// It is in the file, and the file was damaged before: what was in it is in this file now. The owner has to hear it, since a list that nobody can read
    /// any more may have had a higher number.
    InPlaceOfDamaged(PathBuf),
    /// It holds in this program, and is not in the file or may not outlive a power cut. [`Kept::question`] tries it again.
    Not(Arc<Trouble>),
}

/// What [`Kept::leave`] found.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Left {
    Now,
    /// There was no file. A service that runs may hold a list that it could not store: the mark that [`Kept::leave`] writes ends it there as well.
    Before,
}

/// What came of a list that was offered.
#[must_use]
#[derive(Clone, Debug)]
pub struct Offered {
    pub taken: Taken,
    pub stored: Stored,
}

/// What came of a change of the owner.
#[must_use]
#[derive(Clone, Debug)]
pub struct Changed {
    /// The list that holds now.
    pub known: Arc<Known>,
    pub stored: Stored,
}

/// What came of a question about the list.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Compared {
    /// What the other one had.
    pub news: News,
    pub next: Next,
}

/// What the two answers of one server came to: the first of them that changed something. When the second question failed after that, the row of that server says it
/// ([`Kept::rows`]), and the owner still hears what the first one brought.
pub(crate) fn news_of_both(first: News, second: Result<Compared, Arc<NotCompared>>) -> Result<News, Arc<NotCompared>> {
    match first {
        News::Same => second.map(|second| second.news),
        News::Newer | News::LostChange | News::NewerNotKnown | News::Conflict { .. } | News::Removal => Ok(first),
    }
}

/// Whether there is something to say to the other server after its answer.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    Nothing,
    /// Put this question to it as well, once in a turn, and give the answer to [`Kept::take`]; what that one says next waits for the next turn, since two lists with
    /// one number never become the same. It gives what is known here to a server that does not know all of it, where whoever
    /// was taken out may still be let in; or it says that the list of that server was taken.
    Ask(Vec<u8>),
}

/// How another server stands to the list that is held here.
#[must_use]
#[derive(Clone, Debug)]
pub enum Theirs {
    /// It was not asked yet.
    NotAsked,
    Same,
    /// Whoever was taken out since its list is still let in there.
    Older { serial: u64 },
    /// It says so. Nobody has given that list here yet.
    Newer { serial: u64 },
    /// It has another list with the number of the one here, or knows of other removals. Each keeps his own list until the owner signs the next, and the removals of
    /// both count.
    Other { serial: u64 },
    HasNone,
    NotKnown(Arc<NotCompared>),
}

/// One other server of the network.
#[derive(Clone, Debug)]
pub struct Row {
    pub name: String,
    pub id: Id,
    pub theirs: Theirs,
}

/// Whether all servers have the same list.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agreement {
    /// No other server has said since the start of this program which list it has. A newer one may be there, in which somebody is taken out that is let in here.
    NotConfirmed,
    /// The list names no other server.
    Alone,
    /// Every row is [`Theirs::Same`].
    Agree,
    /// At least one row is not: [`Kept::rows`] says which one and why.
    Differ,
}

/// Why this server does not know whether another one has a newer list.
#[must_use]
#[derive(Debug)]
pub enum NotCompared {
    /// The question has no answer.
    Failed(Failed),
    /// The other server cannot read its own list.
    TheirsNotRead,
    /// The answer says something that this version does not know.
    Odd,
    /// The list that it gave is not taken.
    Refused(Refused),
    /// This program ended early while it asked.
    Ended,
}

impl fmt::Display for NotCompared {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotCompared::Failed(failed) => failed.fmt(out),
            NotCompared::TheirsNotRead => out.write_str("the other server cannot read its own list of servers"),
            NotCompared::Odd => out.write_str("the answer about the list of servers says something that this version does not know"),
            NotCompared::Refused(refused) => refused.fmt(out),
            NotCompared::Ended => out.write_str("this program ended early while it asked"),
        }
    }
}

impl std::error::Error for NotCompared {}

impl From<Refused> for NotCompared {
    fn from(refused: Refused) -> NotCompared {
        NotCompared::Refused(refused)
    }
}

/// Which list holds now.
#[must_use]
#[derive(Clone, Debug, Default)]
pub enum Held {
    /// There is no file: this server is in no network.
    #[default]
    NoFile,
    List(Arc<Known>),
    /// This list holds, and its file is not as it has to be: it cannot be stored, or not safely. It is tried again.
    NotStored(Arc<Known>, Arc<Trouble>),
    /// The file cannot be read now. This list holds, the newest that the program has checked.
    Before(Arc<Known>, Arc<Trouble>),
    /// The file cannot be read, and there is no good list from before: nobody knows who is a member.
    NotRead(Arc<Trouble>),
    /// The file holds a list of the owner for a network of this name that was founded another time than the one this program knows. Nothing says which of the two is
    /// the later one, so nobody is let in until a person acts: he starts the program again to go with the file, or takes the file away and joins again. To be said
    /// in the log and in the status.
    FoundedAgain,
}

/// One sentence for the log and the status.
impl fmt::Display for Held {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Held::NoFile => out.write_str("this server is in no network"),
            Held::List(known) => write!(out, "the list of servers has the number {}", known.stand().serial),
            Held::NotStored(known, why) => write!(out, "the list of servers with the number {} holds, and its file is not as it has to be: {why}", known.stand().serial),
            Held::Before(known, why) => write!(out, "the list of servers with the number {} holds, and its file cannot be read now: {why}", known.stand().serial),
            Held::NotRead(why) => write!(out, "no server is let in, because nobody knows who is in the network: {why}"),
            Held::FoundedAgain => out.write_str("no server is let in: the network was founded again while this program ran. Start it again, or join the network again"),
        }
    }
}

impl Held {
    #[must_use]
    pub const fn known(&self) -> Option<&Arc<Known>> {
        match self {
            Held::List(known) | Held::NotStored(known, _) | Held::Before(known, _) => Some(known),
            Held::NoFile | Held::NotRead(_) | Held::FoundedAgain => None,
        }
    }

    /// Whether the list names the server `id`.
    pub fn member(&self, id: &Id) -> Member {
        match self {
            Held::List(known) | Held::NotStored(known, _) | Held::Before(known, _) => {
                if known.list().server(id).is_some() {
                    Member::Yes
                } else {
                    Member::No
                }
            }
            Held::NoFile => Member::No,
            Held::NotRead(_) | Held::FoundedAgain => Member::NotKnown,
        }
    }

    fn as_known(&self) -> Option<&Known> {
        self.known().map(Arc::as_ref)
    }

    /// What holds when the file cannot be read now.
    fn but(&self, trouble: Trouble) -> Held {
        let trouble = Arc::new(trouble);
        match self {
            Held::List(known) | Held::NotStored(known, _) | Held::Before(known, _) => Held::Before(Arc::clone(known), trouble),
            Held::NoFile | Held::NotRead(_) => Held::NotRead(trouble),
            Held::FoundedAgain => Held::FoundedAgain,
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

/// Whether the file was there while this program ran. When it was and is gone, somebody took it away, and this server is in the network no more.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Seen {
    #[default]
    Never,
    Once,
}

/// Who gives a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum By {
    Owner,
    /// Another server, or this program itself, which tries again to store what it knows.
    Server,
}

/// What was read last.
#[derive(Debug, Default)]
struct Last {
    /// Of which file; none when it has to be read again.
    stamp: Option<Stamp>,
    file: Seen,
    /// The mark of the last leave, as it was when this program was in no network and got a list. Another one says that somebody left after that.
    left: Option<Stamp>,
    held: Held,
    /// What this program has checked: what holds never goes back behind it.
    newest: Option<Arc<Known>>,
    made: Made,
}

impl Last {
    /// `known` holds now, and `news` is what it changed.
    fn note(&mut self, known: &Arc<Known>, news: News) {
        self.newest = Some(Arc::clone(known));
        let serial = known.stand().serial;
        self.made = match news {
            News::Same | News::Removal | News::Conflict { .. } => self.made,
            News::Newer => Made::FromTheLast,
            News::LostChange => Made::LostChange { serial },
            News::NewerNotKnown => Made::NotKnown { serial },
        };
    }
}

/// Whether the list that holds was made from the one that was here before it.
#[must_use]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Made {
    /// It was, as far as this program knows.
    #[default]
    FromTheLast,
    /// Two changes were made at the same time, and the one that was here is lost, but for its removals. The owner must hear it: he looks at his servers and makes it
    /// again. It stays until the next change.
    LostChange { serial: u64 },
    /// The one that was here is too old to say it: the owner looks at his servers.
    NotKnown { serial: u64 },
}

/// What the others said about their lists.
#[derive(Debug, Default)]
struct Others {
    said: BTreeMap<Id, Said>,
    is_confirmed: bool,
}

#[derive(Clone, Debug)]
enum Said {
    Stand(Stand),
    /// The number of its list, which is not taken.
    Number(u64),
    NotKnown(Arc<NotCompared>),
}

fn text_of(bytes: &[u8]) -> Result<&str, Refused> {
    std::str::from_utf8(bytes).map_err(|_| Wrong::NotText.into())
}

/// The file of the list of one network.
#[derive(Debug)]
pub struct Kept {
    path: PathBuf,
    kind: NetworkKind,
    network: String,
    owner: VerifyKeys,
    last: Mutex<Last>,
    others: Mutex<Others>,
}

impl Kept {
    /// The list of `network`, which is of this kind, in the file `path`, in a folder that is there and that only the user of the service can write to and others cannot open (0700 or 0750).
    /// `owner` is whom this machine trusts. Whoever takes the file away takes this server out of the network, also while a program runs.
    #[must_use]
    pub fn new(path: &Path, kind: NetworkKind, network: &str, owner: VerifyKeys) -> Kept {
        Kept { path: path.to_path_buf(), kind, network: network.to_string(), owner, last: Mutex::default(), others: Mutex::default() }
    }

    #[must_use]
    pub fn network(&self) -> &str {
        &self.network
    }

    /// Whether `network` has the server `id` as a member now.
    pub fn member(&self, network: &str, id: &Id) -> Member {
        if network == self.network { self.held().member(id) } else { Member::No }
    }

    /// Whom this server lets in, for [`crate::Me::new`]: the members of the network of this list.
    #[must_use]
    pub fn members(self: &Arc<Kept>) -> Members {
        let kept = Arc::clone(self);
        Members::new(self.kind, move |network, id| kept.member(network, id))
    }

    fn io(&self, error: io::Error) -> Trouble {
        Trouble::Io(self.path.clone(), Arc::new(error))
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
    pub fn read(&self) -> Result<Option<Known>, Trouble> {
        Ok(self.read_stamped(None)?.map(|(taken, _)| taken.held))
    }

    /// The list in the file, together with `newest`. An older one that says nothing new is refused.
    fn read_stamped(&self, newest: Option<&Known>) -> Result<Option<(Taken, Stamp)>, Trouble> {
        let file = match File::open(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(self.io(error)),
        };
        let stamp = Stamp::of(&file.metadata().map_err(|error| self.io(error))?);
        let mut bytes = Vec::new();
        file.take(MOST_KNOWN_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(|error| self.io(error))?;
        if bytes.len() > MOST_KNOWN_BYTES {
            return Err(Trouble::Refused(Wrong::TooLong.into()));
        }
        let text = text_of(&bytes).map_err(Trouble::Refused)?;
        Ok(Some((judge(newest, text, self.kind, &self.network, &self.owner)?, stamp)))
    }

    /// The file beside the list that says when a program of this machine left the network. It is written anew each time, and what it holds says nothing.
    fn mark(&self) -> PathBuf {
        let mut mark = self.path.clone().into_os_string();
        mark.push(".left");
        PathBuf::from(mark)
    }

    fn left(&self) -> Result<Option<Stamp>, Trouble> {
        match fs::symlink_metadata(self.mark()) {
            Ok(about) => Ok(Some(Stamp::of(&about))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(Trouble::Io(self.mark(), Arc::new(error))),
        }
    }

    /// The list that holds now, for every question who is a member. It costs a look at the file, and a read when somebody has changed it.
    pub fn held(&self) -> Held {
        let mut last = lock(&self.last);
        let stamp = match fs::metadata(&self.path) {
            Ok(about) => {
                last.file = Seen::Once;
                Some(Stamp::of(&about))
            }
            // A list that could not be stored yet is not gone with its file. It is gone when a command left the network since this program has it.
            Err(error) if error.kind() == io::ErrorKind::NotFound && last.file == Seen::Never && matches!(last.held, Held::NotStored(..)) => match self.left() {
                Ok(left) if left == last.left => return last.held.clone(),
                Ok(_) => {
                    self.is_gone(&mut last);
                    return Held::NoFile;
                }
                Err(trouble) => return last.held.but(trouble),
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                self.is_gone(&mut last);
                return Held::NoFile;
            }
            Err(error) => {
                (last.stamp, last.held) = (None, last.held.but(self.io(error)));
                return last.held.clone();
            }
        };
        if last.stamp.is_none() || last.stamp != stamp {
            let read = match self.read_stamped(last.newest.as_deref()) {
                // The list was gone, and the owner has founded the network again.
                Err(Trouble::Refused(Refused::OtherOrigin)) if matches!(last.held, Held::NoFile) => self.read_stamped(None),
                read => read,
            };
            (last.stamp, last.held) = match read {
                Ok(Some((taken, stamp))) => {
                    let lacks = self.lacks(&taken);
                    let known = Arc::new(taken.held);
                    last.note(&known, taken.news);
                    (Some(stamp), self.with_file(known, lacks, &last.held))
                }
                // Between the look and the opening.
                Ok(None) => {
                    self.is_gone(&mut last);
                    (None, Held::NoFile)
                }
                // The same bytes are no better the next time.
                Err(Trouble::Refused(Refused::OtherOrigin)) => {
                    *lock(&self.others) = Others::default();
                    (stamp, Held::FoundedAgain)
                }
                Err(Trouble::Refused(Refused::Older { .. })) => (stamp, last.newest.clone().map_or(Held::NoFile, |newest| self.with_file(newest, Err(self.old_file()), &last.held))),
                Err(trouble @ (Trouble::Refused(_) | Trouble::OpenFolder(_) | Trouble::OldFile(_) | Trouble::OtherFile(_) | Trouble::NotSafe(..))) => (stamp, last.held.but(trouble)),
                // The disk may give them the next time.
                Err(trouble @ (Trouble::Io(..) | Trouble::Locked(_))) => (None, last.held.but(trouble)),
            };
        }
        last.held.clone()
    }

    /// The file was there and is not any more. What this program has checked stays known: no answer that is still on its way brings an older list in.
    fn is_gone(&self, last: &mut Last) {
        if !matches!(last.held, Held::NoFile) {
            *lock(&self.others) = Others::default();
        }
        (last.stamp, last.file, last.held) = (None, Seen::Never, Held::NoFile);
    }

    fn old_file(&self) -> Trouble {
        Trouble::OldFile(self.path.clone())
    }

    /// Whether the file from which `taken` was read lacks something of what is known.
    fn lacks(&self, taken: &Taken) -> Result<(), Trouble> {
        match taken.news {
            News::Conflict { .. } => Err(Trouble::OtherFile(self.path.clone())),
            News::Same | News::Newer | News::LostChange | News::NewerNotKnown | News::Removal if taken.theirs != taken.held.stand() => Err(self.old_file()),
            News::Same | News::Newer | News::LostChange | News::NewerNotKnown | News::Removal => Ok(()),
        }
    }

    /// How `known` is held when the file could be read, which may lack something of it.
    fn with_file(&self, known: Arc<Known>, lacks: Result<(), Trouble>, before: &Held) -> Held {
        match (lacks, before) {
            // The first reason stays the one to say.
            (Err(_), Held::NotStored(_, why)) => Held::NotStored(known, Arc::clone(why)),
            (Err(lacks), Held::NoFile | Held::List(_) | Held::Before(..) | Held::NotRead(_) | Held::FoundedAgain) => Held::NotStored(known, Arc::new(lacks)),
            // Until it was tried again.
            (Ok(()), Held::NotStored(_, why)) if matches!(**why, Trouble::NotSafe(..)) => Held::NotStored(known, Arc::clone(why)),
            (Ok(()), _) => match self.look_at_folder() {
                Ok(()) => Held::List(known),
                Err(open) => Held::NotStored(known, Arc::new(open)),
            },
        }
    }

    /// Whether the list that holds was made from the one before, or a change of the owner was lost on the way.
    pub fn made(&self) -> Made {
        // It looks at the file first.
        drop(self.held());
        lock(&self.last).made
    }

    /// The folder belongs to the program alone: whoever can write to it could put an older list there, and whoever can open it could keep it locked.
    fn look_at_folder(&self) -> Result<(), Trouble> {
        #[cfg(unix)]
        {
            let about = fs::metadata(self.folder()).map_err(|error| Trouble::Io(self.folder().to_path_buf(), Arc::new(error)))?;
            if std::os::unix::fs::MetadataExt::mode(&about) & 0o026 != 0 {
                return Err(Trouble::OpenFolder(self.folder().to_path_buf()));
            }
        }
        Ok(())
    }

    /// Waits until no other program or thread changes a list of this folder. The lock ends with the returned file, also when the program is killed. It is
    /// the folder itself: a file for it would belong to whoever came first, and a person may type the command as another user than the service.
    fn lock(&self) -> Result<File, Trouble> {
        self.look_at_folder()?;
        self.lock_folder()
    }

    fn lock_folder(&self) -> Result<File, Trouble> {
        #[cfg(unix)]
        let (path, file) = (self.folder().to_path_buf(), File::open(self.folder()));
        // Windows locks no folder.
        #[cfg(not(unix))]
        let (path, file) = {
            let path = self.path.with_extension("lock");
            let file = OpenOptions::new().create(true).truncate(false).write(true).open(&path);
            (path, file)
        };
        let trouble = |error| Trouble::Io(path.clone(), Arc::new(error));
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
    ///
    /// # Errors
    ///
    /// [`Trouble::NotSafe`]: it is written, and may be gone after a power cut. Every other one: the file is as it was.
    fn write(&self, known: &Known) -> Result<(), Trouble> {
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
            file.write_all(known.text().as_bytes())?;
            file.sync_all()?;
            fs::rename(&part, &self.path)
        })();
        written.map_err(|error| self.io(error))?;
        self.sync()
    }

    /// The file beside the list that has the bytes of a damaged one.
    fn aside(&self) -> PathBuf {
        let mut aside = self.path.clone().into_os_string();
        aside.push(".damaged");
        PathBuf::from(aside)
    }

    /// Writes the bytes of a damaged file beside it, for a person who looks for the reason. Only under [`Kept::lock`].
    fn set_aside(&self, damaged: &[u8]) -> Result<PathBuf, Trouble> {
        let aside = self.aside();
        let copied = (|| {
            match fs::remove_file(&aside) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
            let mut options = OpenOptions::new();
            options.create_new(true).write(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            options.open(&aside)?.write_all(damaged)
        })();
        copied.map_err(|error| Trouble::Io(aside.clone(), Arc::new(error)))?;
        Ok(aside)
    }

    /// The bytes of a damaged file, and what can still be read of it.
    fn salvaged(&self) -> Result<(Vec<u8>, Option<Known>), Trouble> {
        let mut bytes = Vec::new();
        File::open(&self.path).and_then(|file| file.take(MOST_KNOWN_BYTES as u64).read_to_end(&mut bytes)).map_err(|error| self.io(error))?;
        let rest = salvage(&String::from_utf8_lossy(&bytes), self.kind, &self.network, &self.owner)?;
        Ok((bytes, rest))
    }

    /// The name of the file is on the disk as well: a removal must outlive a power cut.
    fn sync(&self) -> Result<(), Trouble> {
        #[cfg(unix)]
        File::open(self.folder()).and_then(|folder| folder.sync_all()).map_err(|error| Trouble::NotSafe(self.path.clone(), Arc::new(error)))?;
        Ok(())
    }

    /// Takes this server out of the network, here: the file goes, and no answer of another server brings it back. A program does not remove the file by itself,
    /// since a list that is just being written would come after that. The owner takes the server out of the list as well ([`Kept::change`]).
    ///
    /// # Errors
    ///
    /// [`Trouble::NotSafe`]: the file is gone, and may be there again after a power cut. Every other one: this server is still in.
    pub fn leave(&self) -> Result<Left, Trouble> {
        // Also in a folder that others can open.
        let _lock = self.lock_folder()?;
        // The mark goes first: without it a service that holds a list which it could not store would put that one into the file later.
        self.write_mark()?;
        let left = match fs::remove_file(&self.path) {
            Ok(()) => Left::Now,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Left::Before,
            Err(error) => return Err(self.io(error)),
        };
        // The names and addresses of the network go with it.
        // drop: this server is out also when that copy cannot be removed
        let _ = fs::remove_file(self.aside());
        self.is_gone(&mut lock(&self.last));
        self.sync().map(|()| left)
    }

    /// Only under the lock of the folder.
    fn write_mark(&self) -> Result<(), Trouble> {
        let mark = self.mark();
        // One byte longer than the one before: two leaves have two marks also where the clock of the files is coarse.
        let bytes = fs::symlink_metadata(&mark).map_or(0, |about| usize::try_from(about.len() % 512).unwrap_or(0)) + 1;
        let written = match fs::remove_file(&mark) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            // A new file and nothing else, so that no link that lies there is followed.
            _ => OpenOptions::new().create_new(true).write(true).open(&mark).and_then(|mut file| file.write_all(&vec![b'.'; bytes])),
        };
        written.map_err(|error| Trouble::Io(mark, Arc::new(error)))
    }

    /// Puts what holds into the file, and returns what is in there then: more, when another program has stored a newer one. `before` is what the caller saw: when
    /// that was a list and there is none now, the file was taken away while this one waited for the lock.
    ///
    /// A damaged file stays as it is when a server offers a list: the number in it was perhaps higher, and a server could bring a list of before. The owner's list
    /// takes its place, together with what can still be read of it. Example: the file has list 9, which takes out a server, and behind it list 8 with a
    /// damaged byte. The owner offers list 5 from a computer that knows no newer one. List 9 goes into the new file, and that server stays out.
    fn store(&self, held: &Known, before: &Held, by: By) -> Result<(Known, Stored), Trouble> {
        let _lock = self.lock()?;
        let is_taken_away = {
            let last = lock(&self.last);
            last.file == Seen::Once || (before.known().is_some() && matches!(last.held, Held::NoFile)) || self.left()? != last.left
        };
        let (file, damaged) = match self.read_stamped(None) {
            Ok(Some((file, _))) => (Some(file.held), None),
            Ok(None) if is_taken_away => return Err(Refused::NoNetwork.into()),
            Ok(None) => (None, None),
            Err(Trouble::Refused(Refused::Malformed(_) | Refused::NotSigned)) if by == By::Owner => {
                let (bytes, rest) = self.salvaged()?;
                (rest, Some(bytes))
            }
            Err(trouble) => return Err(trouble),
        };
        let Some(file) = file else {
            let stored = damaged.map_or(Ok(Stored::Safe), |bytes| self.set_aside(&bytes).map(Stored::InPlaceOfDamaged))?;
            self.write(held)?;
            return Ok((held.clone(), stored));
        };
        let both = match judge(Some(&file), &held.text(), self.kind, &self.network, &self.owner) {
            Ok(taken) => taken.held,
            // The file has all of it, and a newer list.
            Err(Refused::Older { .. }) => file.clone(),
            Err(refused) => return Err(refused.into()),
        };
        let stored = match damaged {
            Some(bytes) => {
                let aside = self.set_aside(&bytes)?;
                self.write(&both)?;
                Stored::InPlaceOfDamaged(aside)
            }
            None if both == file => {
                self.sync()?;
                Stored::Safe
            }
            None => {
                self.write(&both)?;
                Stored::Safe
            }
        };
        // Another list with the same number stays the newest one in the file: nobody's change is written over, and both programs say it until the owner signs the next.
        // Whoever is taken out by the one that is known here is out in the file as well.
        if both.stand().serial == held.stand().serial && both.newest().list() != held.newest().list() {
            return Err(Trouble::OtherFile(self.path.clone()));
        }
        Ok((both, stored))
    }

    /// Takes the list `text` that a person offers with a command, when it is newer than the one that holds or takes out somebody whom that one does not. It
    /// holds from this moment on, also when it cannot be stored. It takes the place of a damaged file, so a list that came from another server over a link goes to
    /// [`Kept::offer_from_server`] and never here. [`Kept::made`], [`Known::kept_out`], [`News::Conflict`] and [`Stored::InPlaceOfDamaged`] are to be said to
    /// the owner.
    ///
    /// # Errors
    ///
    /// Why it is not taken ([`judge`]); [`Refused::OtherOrigin`] for every list while [`Held::FoundedAgain`].
    pub fn offer(&self, text: &str) -> Result<Offered, Refused> {
        self.offered(text, By::Owner)
    }

    /// The same for a list that another server has sent by itself: it does not bring back a server whose file was taken away while this program runs. After a
    /// new start without a file the first list that the owner has signed is taken.
    ///
    /// # Errors
    ///
    /// As [`Kept::offer`], and [`Refused::NoNetwork`].
    pub fn offer_from_server(&self, text: &str) -> Result<Offered, Refused> {
        self.offered(text, By::Server)
    }

    fn offered(&self, text: &str, by: By) -> Result<Offered, Refused> {
        let held = self.held();
        match &held {
            Held::FoundedAgain => return Err(Refused::OtherOrigin),
            // An answer that was still on its way when the file was taken away does not bring this server back.
            Held::NoFile if by == By::Server && lock(&self.last).newest.is_some() => return Err(Refused::NoNetwork),
            Held::NoFile | Held::List(_) | Held::NotStored(..) | Held::Before(..) | Held::NotRead(_) => {}
        }
        if held.known().is_none() {
            // What comes now is a list of after the last leave.
            // drop: where the mark cannot be seen, one that is seen later counts as a new one, and this server is out
            if let Ok(left) = self.left() {
                lock(&self.last).left = left;
            }
        }
        let mut taken = judge(held.as_known(), text, self.kind, &self.network, &self.owner)?;
        if matches!(taken.news, News::Same | News::Conflict { .. }) && matches!(held, Held::List(_)) {
            return Ok(Offered { taken, stored: Stored::Safe });
        }
        let (known, stored) = match self.store(&taken.held, &held, by) {
            Ok(stored) => stored,
            // The file was replaced or taken away meanwhile: nothing of this list counts, and `held` says what does.
            Err(Trouble::Refused(refused @ (Refused::OtherOrigin | Refused::NoNetwork))) => return Err(refused),
            Err(trouble) => (taken.held.clone(), Stored::Not(Arc::new(trouble))),
        };
        let mut last = lock(&self.last);
        // Another thread has seen that meanwhile.
        match &last.held {
            Held::FoundedAgain => return Err(Refused::OtherOrigin),
            Held::NoFile if held.known().is_some() => return Err(Refused::NoNetwork),
            Held::NoFile | Held::List(_) | Held::NotStored(..) | Held::Before(..) | Held::NotRead(_) => {}
        }
        // Another thread may have got a newer one meanwhile.
        let (known, news) = match judge(last.newest.as_deref(), &known.text(), self.kind, &self.network, &self.owner) {
            Ok(now) => (Arc::new(now.held), now.news),
            // There was no list here any more, and this is one of the network that was founded again.
            Err(Refused::OtherOrigin) if matches!(held, Held::NoFile) => (Arc::new(known), News::Newer),
            Err(_) => (last.newest.clone().unwrap_or_else(|| Arc::new(known)), News::Same),
        };
        last.note(&known, news);
        last.held = match &stored {
            Stored::Safe | Stored::InPlaceOfDamaged(_) => {
                last.stamp = None;
                Held::List(Arc::clone(&known))
            }
            Stored::Not(why) => Held::NotStored(Arc::clone(&known), Arc::clone(why)),
        };
        taken.held = Known::clone(&known);
        Ok(Offered { taken, stored })
    }

    /// The question by which another server learns which list is held here, and says which one it has. It is put to every server now and then, and [`Kept::take`]
    /// gets what came of it. A list that is not stored is tried once more before.
    #[must_use]
    pub fn question(&self) -> Vec<u8> {
        match self.held() {
            Held::NotStored(known, _) | Held::Before(known, _) => {
                // drop: what came of it is in `held`
                drop(self.offered(&known.text(), By::Server));
            }
            // Somebody may have opened the folder since: it is read again, and that is said.
            Held::List(_) if self.look_at_folder().is_err() => lock(&self.last).stamp = None,
            Held::List(_) | Held::NoFile | Held::NotRead(_) | Held::FoundedAgain => {}
        }
        Kept::ask(Stand::of(self.held().as_known()))
    }

    fn ask(stand: Stand) -> Vec<u8> {
        format!("{WORD} {}", stand.text()).into_bytes()
    }

    /// The same question together with what is known here.
    fn give(known: &Known) -> Vec<u8> {
        let head = format!("{WORD} {}\n", known.stand().text());
        let text = known.text_within(MOST_RECORD - head.len());
        (head + &text).into_bytes()
    }

    fn note(&self, from: &Id, said: Said) {
        let held = self.held();
        let mut others = lock(&self.others);
        others.is_confirmed |= match &said {
            Said::Stand(stand) => *stand != Stand::NONE,
            Said::Number(_) => true,
            Said::NotKnown(_) => false,
        };
        others.said.insert(*from, said);
        others.said.retain(|id, _| held.member(id) == Member::Yes);
    }

    /// Answers that question of the server `from`, which is the one that proved itself on the link: the first record and the body. `None` for a question about
    /// something else.
    ///
    /// The first record is `list` with what is known here when the other one does not know it, `same` or `older` with the own [`Stand`], `none` when there is no
    /// list, `unread` when this server cannot read its own, and `odd` for a question that this version does not know. A list that came with the question is taken
    /// first.
    #[must_use]
    pub fn answer(&self, from: &Id, question: &[u8]) -> Option<(&'static str, Vec<u8>)> {
        let question = std::str::from_utf8(question).ok()?.strip_prefix(WORD)?.strip_prefix(' ')?;
        let (said, text) = match question.split_once('\n') {
            Some((said, text)) => (said, Some(text)),
            None => (question, None),
        };
        let Some(said) = Stand::parse(said) else { return Some(("odd", Vec::new())) };
        if let Some(text) = text {
            // drop: when it is not taken, the answer and the row of that server say how the two stand
            drop(self.offered(text, By::Server));
        }
        self.note(from, Said::Stand(said));
        let held = self.held();
        Some(match (tell(held.as_known(), said), &held) {
            (Told::List(text), _) => ("list", text.into_bytes()),
            (Told::Same, _) => ("same", said.text().into_bytes()),
            (Told::Older(own), _) => ("older", own.text().into_bytes()),
            (Told::HasNone, Held::NotRead(_) | Held::FoundedAgain) => ("unread", Vec::new()),
            (Told::HasNone, _) => ("none", Vec::new()),
        })
    }

    /// Takes what came of [`Kept::question`] or [`Next::Ask`] to the server `from`, also when nothing did: [`Kept::rows`] knows it from here.
    ///
    /// # Errors
    ///
    /// Why this server does not know which list the other one has.
    pub fn take(&self, from: &Id, answer: Result<Reply, Failed>) -> Result<Compared, Arc<NotCompared>> {
        let read = answer.map_err(NotCompared::Failed).and_then(|answer| {
            let stand = || std::str::from_utf8(&answer.body).ok().and_then(Stand::parse).map(|theirs| (News::Same, theirs)).ok_or(NotCompared::Odd);
            match answer.first.as_slice() {
                b"list" => {
                    let taken = self.offered(text_of(&answer.body)?, By::Server)?.taken;
                    Ok((taken.news, taken.theirs))
                }
                b"same" | b"older" => stand(),
                b"none" => Ok((News::Same, Stand::NONE)),
                b"unread" => Err(NotCompared::TheirsNotRead),
                _ => Err(NotCompared::Odd),
            }
        });
        match read {
            Ok((news, theirs)) => {
                self.note(from, Said::Stand(theirs));
                let next = match self.held().as_known() {
                    Some(known) if theirs != Stand::NONE && theirs != known.stand() && theirs.serial <= known.stand().serial => Next::Ask(Kept::give(known)),
                    Some(known) if !matches!(news, News::Same | News::Conflict { .. }) => Next::Ask(Kept::ask(known.stand())),
                    Some(_) | None => Next::Nothing,
                };
                Ok(Compared { news, next })
            }
            Err(why) => {
                let why = Arc::new(why);
                self.note(from, match *why {
                    NotCompared::Refused(Refused::Older { serial, .. }) => Said::Number(serial),
                    _ => Said::NotKnown(Arc::clone(&why)),
                });
                Err(why)
            }
        }
    }

    /// Every other server of the list and what it has; `own` is this server.
    #[must_use]
    pub fn rows(&self, own: &Id) -> Vec<Row> {
        let held = self.held();
        let Some(known) = held.known() else { return Vec::new() };
        let (stand, others) = (known.stand(), lock(&self.others));
        let by_number = |serial: u64| match serial.cmp(&stand.serial) {
            Ordering::Less => Theirs::Older { serial },
            Ordering::Equal => Theirs::Other { serial },
            Ordering::Greater => Theirs::Newer { serial },
        };
        let theirs = |id| match others.said.get(id) {
            None => Theirs::NotAsked,
            Some(Said::NotKnown(why)) => Theirs::NotKnown(Arc::clone(why)),
            Some(Said::Number(serial)) => by_number(*serial),
            Some(Said::Stand(theirs)) if *theirs == Stand::NONE => Theirs::HasNone,
            Some(Said::Stand(theirs)) if *theirs == stand => Theirs::Same,
            Some(Said::Stand(theirs)) => by_number(theirs.serial),
        };
        known.list().servers.iter().filter(|server| server.id != *own).map(|server| Row { name: server.name.clone(), id: server.id, theirs: theirs(&server.id) }).collect()
    }

    /// Whether all servers have the list that is held here; `own` is this server.
    pub fn agreement(&self, own: &Id) -> Agreement {
        let rows = self.rows(own);
        if rows.is_empty() && self.held().known().is_some() {
            Agreement::Alone
        } else if !lock(&self.others).is_confirmed {
            Agreement::NotConfirmed
        } else if !rows.is_empty() && rows.iter().all(|row| matches!(row.theirs, Theirs::Same)) {
            Agreement::Agree
        } else {
            Agreement::Differ
        }
    }

    /// Changes the list and signs it with the next serial. `change` gets the list as it is in the file at that moment, under the lock, so no
    /// other change of this machine can fall between; one of another computer of the owner can ([`News::LostChange`]), so get the newest list of the servers
    /// first. `now` is the time for people to read. Whatever `change` does to anything but the servers does not count.
    ///
    /// Every server that the change leaves out is taken out for ever ([`List::removed`]).
    ///
    /// # Errors
    ///
    /// [`NotChanged`]; the file is as it was.
    pub fn change<E>(&self, keys: &SigningKeys, now: u64, rng: &mut dyn Rng, change: impl FnOnce(&mut List) -> Result<(), E>) -> Result<Changed, NotChanged<E>> {
        self.sign(false, keys, now, rng, change)
    }

    /// Founds the network: the first list of a new one, into which `change` puts the first servers. A network of this name that was there before is another one, and
    /// its servers do not take this list: remove their file first.
    ///
    /// # Errors
    ///
    /// As [`Kept::change`]; [`NotChanged::IsThere`] when there is a list.
    pub fn found<E>(&self, keys: &SigningKeys, now: u64, rng: &mut dyn Rng, change: impl FnOnce(&mut List) -> Result<(), E>) -> Result<Changed, NotChanged<E>> {
        self.sign(true, keys, now, rng, change)
    }

    fn sign<E>(&self, is_first: bool, keys: &SigningKeys, now: u64, rng: &mut dyn Rng, change: impl FnOnce(&mut List) -> Result<(), E>) -> Result<Changed, NotChanged<E>> {
        if keys.verify_keys() != self.owner {
            return Err(NotChanged::NotTheOwner);
        }
        let _lock = self.lock()?;
        let (newest, is_unstored) = {
            let last = lock(&self.last);
            (last.newest.as_deref().cloned(), last.file == Seen::Never && matches!(last.held, Held::NotStored(..)) && self.left()? == last.left)
        };
        // The next one is made from the newest, also when that one could not be stored.
        let held = match self.read_stamped(newest.as_ref()) {
            Ok(Some((file, _))) => Some(file.held),
            Ok(None) if is_unstored => newest,
            Ok(None) => None,
            Err(Trouble::Refused(Refused::Older { .. })) => newest,
            Err(trouble) => return Err(trouble.into()),
        };
        let mut origin = [0u8; 16];
        let mut list = match &held {
            Some(_) if is_first => return Err(NotChanged::IsThere),
            Some(known) => known.list().clone(),
            None if !is_first => return Err(NotChanged::NoList),
            None => {
                rng.fill(&mut origin).map_err(|_| NotChanged::NoRandomness)?;
                List::new(self.kind, &self.network)
            }
        };
        change(&mut list).map_err(NotChanged::Stopped)?;
        (list.kind, list.network, list.origin) = (self.kind, self.network.clone(), origin);
        let next = List::follow(held.as_ref(), list, now).ok_or(NotChanged::NumbersUsedUp)?;
        let known = Known::alone(Signed::sign(next, keys, rng).map_err(Trouble::Refused)?);
        let stored = match self.write(&known) {
            Ok(()) => Stored::Safe,
            Err(why @ Trouble::NotSafe(..)) => Stored::Not(Arc::new(why)),
            Err(trouble) => return Err(trouble.into()),
        };
        let (known, mut last) = (Arc::new(known), lock(&self.last));
        // The owner himself says what holds, also when this is the first list of a network that is made anew.
        if held.is_none() || last.newest.as_ref().is_none_or(|newest| newest.stand().serial < known.stand().serial) {
            let now = match &stored {
                Stored::Safe | Stored::InPlaceOfDamaged(_) => Held::List(Arc::clone(&known)),
                Stored::Not(why) => Held::NotStored(Arc::clone(&known), Arc::clone(why)),
            };
            *last = Last { stamp: None, file: Seen::Once, left: last.left, held: now, newest: Some(Arc::clone(&known)), made: Made::FromTheLast };
        }
        Ok(Changed { known, stored })
    }
}

#[cfg(test)]
#[path = "kept_test.rs"]
mod tests;
