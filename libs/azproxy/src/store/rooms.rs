//! The folders of the networks on a server. What a server knows about a network lies in one folder that is named after the id of that network, and a server
//! works in one of them at a time.
//!
//! ```text
//! /var/lib/azproxy/                 what belongs to the server itself: its keys, the key of the owner, the numbers of the orders it took
//!   now -> networks/3f..9a.2        the folder that counts
//!   networks/
//!     local-07..c1.1/               the time before the first network
//!     3f..9a.2/                     the network 3f..9a, the second folder of this server
//!       network/NAME.txt            the signed list of its servers
//!       sites/ secrets/ files/ ...  what is known of its sites
//! ```
//!
//! Example: the server is moved from the network `main` to another one that is called `main` too. The other one has another id, so the server works in a new and
//! empty folder from then on. No version, no password and no pause of the first `main` is found there, and nobody has to remember to look at the id.
//!
//! **A folder is entered once.** Its number counts up over the whole server, so a server that comes back into a network begins with an empty folder again, and
//! the order of the numbers is the order in which the folders were in use. The folders from before stay on the disk: nothing here deletes one.

use std::{
    fmt,
    fs,
    io::ErrorKind,
    ops::Deref,
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::text::{hex, unhex};
use azul_crypto::rng::Rng;

use super::Store;
use crate::serverlist::Origin;

/// The folder of all folders of the networks, in the folder of the server.
pub static NETWORKS: &str = "networks";
/// The link to the folder that counts.
pub static NOW: &str = "now";
/// The link before it gets its name.
static NOW_PART: &str = "now.part";
/// How the name of a folder begins that belongs to no network.
static LOCAL: &str = "local-";
/// The file in a folder that the server went out of. A folder without it was made by a move that did not come to its end, and it was never in use.
static LEFT: &str = "left.txt";
static LEFT_TEXT: &str = "azproxy-left 1\n";
/// The lock that a move holds alone and that every command holds together with the others.
static LOCK: &str = "networks.lock";

/// Whose folder it is.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Whose {
    /// The one of the network with this id.
    Network(Origin),
    /// The one of a server that is in no network. The random number is told to nobody.
    NoNetwork([u8; 16]),
}

/// The name of a folder of a network. Example: `3f9a0c1122334455667788990011aabb.2`, or `local-07c1...e5.1`.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RoomName {
    whose: Whose,
    /// The how manieth folder of this server it is, from 1.
    number: u64,
}

impl RoomName {
    pub fn whose(&self) -> Whose {
        self.whose
    }

    #[must_use]
    pub fn number(&self) -> u64 {
        self.number
    }

    /// The same name for the runner of the apps, which keeps the files of each network apart as well.
    pub fn for_the_runner(self) -> azrun::network::Network {
        match &self.whose {
            Whose::Network(id) => azrun::network::Network::of(id, self.number),
            Whose::NoNetwork(id) => azrun::network::Network::of_none(id, self.number),
        }
    }

    /// Reads a name. There is one way to write each: `ab.02`, `AB.2` and `ab.2/` are none.
    #[must_use]
    pub fn parse(text: &str) -> Option<RoomName> {
        let (id, number) = text.split_once('.')?;
        let (local, digits) = id.strip_prefix(LOCAL).map_or((false, id), |digits| (true, digits));
        let id = unhex::<16>(digits)?;
        let name = RoomName { whose: if local { Whose::NoNetwork(id) } else { Whose::Network(id) }, number: number.parse().ok()? };
        (name.number > 0 && name.to_string() == text).then_some(name)
    }
}

impl fmt::Display for RoomName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.whose {
            Whose::Network(id) => write!(f, "{}.{}", hex(id), self.number),
            Whose::NoNetwork(id) => write!(f, "{LOCAL}{}.{}", hex(id), self.number),
        }
    }
}

/// The state of the network that the server works in, or of the server without one. It exists for one id only and is made by [`Base`] alone, so a function that
/// takes a `NetworkRoom` cannot be given the folder of another network, one from before, or a path that somebody put together.
#[derive(Clone, Debug)]
pub struct NetworkRoom {
    name: RoomName,
    store: Store,
}

impl NetworkRoom {
    pub fn name(&self) -> RoomName {
        self.name
    }

    /// The id of the network, `None` for a server without one.
    #[must_use]
    pub fn network(&self) -> Option<Origin> {
        match self.name.whose {
            Whose::Network(id) => Some(id),
            Whose::NoNetwork(_) => None,
        }
    }

    #[must_use]
    pub fn store(&self) -> &Store {
        &self.store
    }
}

impl Deref for NetworkRoom {
    type Target = Store;

    fn deref(&self) -> &Store {
        &self.store
    }
}

/// A folder that the server went out of. It shows its sites to visitors as long as the network of now has none of that name, and it gives nothing to anybody else.
#[derive(Clone, Debug)]
pub struct OldRoom {
    name: RoomName,
    store: Store,
}

impl OldRoom {
    pub fn name(&self) -> RoomName {
        self.name
    }

    /// For [`super::served`], which says what a copy of before may do. Nothing else reads it.
    pub(super) fn store(&self) -> &Store {
        &self.store
    }

    /// The names of the sites that lie in it.
    #[must_use]
    pub fn site_names(&self) -> Vec<String> {
        self.store.site_names()
    }
}

/// How long a command waits for the others before it says that the server is busy. The service does not wait: it looks again a second later.
pub const PATIENCE: Duration = Duration::from_secs(60);

/// Holds the lock `file` alone, as soon as nobody else has it. A program that hangs with the lock costs whoever comes next `patience` and no more.
///
/// # Errors
///
/// A failure (75, `busy`) when it was not free in that time, and an IO failure (74).
pub(crate) fn hold_alone(file: &fs::File, path: &Path, patience: Duration) -> Result<(), Failure> {
    let until = Instant::now() + patience;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(()),
            Err(fs::TryLockError::WouldBlock) if Instant::now() < until => thread::sleep(Duration::from_millis(50)),
            Err(fs::TryLockError::WouldBlock) => {
                return Err(Failure::new(exit::TRY_LATER, "busy", format!("another azproxy command has been at work on this server for {} s or more ({} is held), and nothing was changed: run it again", patience.as_secs(), path.display())));
            }
            Err(fs::TryLockError::Error(error)) => return Err(Failure::io(&path.display().to_string(), &error)),
        }
    }
}

/// A command that is under way in a folder. As long as it is there, no move takes the server out of that folder.
#[derive(Debug)]
#[must_use]
pub struct UnderWay {
    _lock: fs::File,
}

/// One step of [`Base::enter`]. A program that is killed after any of them leaves the server in the folder from before or in the new one, never in between.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The new folder is there.
    Made,
    /// The list and the words of the owner are in it.
    Filled,
    /// All of it is on the disk.
    Synced,
    /// The folder from before says that the server went out of it.
    Marked,
    /// The link to the new folder is there, under another name.
    Linked,
    /// The new folder counts.
    Entered,
}

/// The state folder of a server, `/var/lib/azproxy`. Here lies what stays when the server goes from one network to another one.
#[derive(Clone, Debug)]
pub struct Base {
    root: PathBuf,
}

impl Base {
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Base {
        Base { root: root.into() }
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn networks(&self) -> PathBuf {
        self.root.join(NETWORKS)
    }

    fn store(&self, name: RoomName) -> Store {
        let room = self.networks().join(name.to_string());
        Store { base: self.root.clone(), root: room.clone(), room, under_way: None }
    }

    /// Why the folder that counts is not known. Nobody may take that for a server without a network, or make a new folder because of it.
    fn unread(&self, why: &str) -> Failure {
        Failure::config("now-unread", format!("{} cannot be read: {why}. It names the folder of the network that this server is in, so nothing was changed and nothing is given to other servers", self.root.join(NOW).display()))
    }

    /// The name of the folder that counts. The link is read as a text and has to be written as this program writes it; no link in the way is followed.
    ///
    /// # Errors
    ///
    /// A config failure (78) for a link that is missing, has another form, or names a folder that is not there.
    pub fn now(&self) -> Result<RoomName, Failure> {
        let target = fs::read_link(self.root.join(NOW)).map_err(|error| match error.kind() {
            ErrorKind::NotFound if self.bridge_key_is_there() && !self.networks().exists() => self.unread("it is not there. This folder was made by an older version of azproxy, whose layout is not read any more: install the server anew"),
            ErrorKind::NotFound if !self.networks().exists() => self.unread("it is not there. azproxy keygen --root DIR makes the folder of a server"),
            _ => self.unread(&error.to_string()),
        })?;
        let name = target.to_str().and_then(|text| text.strip_prefix(NETWORKS)?.strip_prefix('/')).and_then(RoomName::parse).ok_or_else(|| self.unread(&format!("it names {}, which is no folder of a network", target.display())))?;
        for folder in [self.networks(), self.networks().join(name.to_string())] {
            let is_folder = fs::symlink_metadata(&folder).map_err(|error| self.unread(&format!("{}: {error}", folder.display())))?.is_dir();
            if !is_folder {
                return Err(self.unread(&format!("{} is not a folder", folder.display())));
            }
        }
        Ok(name)
    }

    /// The folder that counts. A server that runs opens it once, when it starts, and stays in it to its end ([`Base::still_in`]).
    ///
    /// # Errors
    ///
    /// As [`Base::now`].
    pub fn open(&self) -> Result<NetworkRoom, Failure> {
        let name = self.now()?;
        Ok(NetworkRoom { name, store: self.store(name) })
    }

    /// Fails when the server went out of `room` since it was opened. Whoever is about to give something to another server, to take something from it, or to end
    /// a command asks here first.
    ///
    /// # Errors
    ///
    /// A failure (75, `moved-meanwhile`) for a server that is in another folder now, and as [`Base::now`].
    pub fn still_in(&self, room: &NetworkRoom) -> Result<(), Failure> {
        if self.now()? == room.name {
            return Ok(());
        }
        Err(moved_meanwhile())
    }

    /// The file of the lock. Only a move makes it, since the first folder of a server comes with one: a command of another user would make a file that the server
    /// cannot open.
    fn lock_file(&self) -> Result<fs::File, Failure> {
        let path = self.root.join(LOCK);
        fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path).map_err(|error| Failure::io(&path.display().to_string(), &error))
    }

    /// Opens the folder that counts for a command. No move comes in between until the command drops the second value.
    ///
    /// # Errors
    ///
    /// As [`Base::now`], and an IO failure (74).
    pub fn open_to_change(&self) -> Result<(NetworkRoom, UnderWay), Failure> {
        // First, for its sentence: a folder without a link has no lock either.
        let _ = self.now()?;
        let path = self.root.join(LOCK);
        let lock = fs::File::open(&path).and_then(|lock| lock.lock_shared().map(|()| lock)).map_err(|error| Failure::io(&path.display().to_string(), &error))?;
        Ok((self.open()?, UnderWay { _lock: lock }))
    }

    /// The folders of the networks that are on the disk, in the order in which this server made them. Names of another form are not of this program.
    fn names(&self) -> Result<Vec<RoomName>, Failure> {
        let folder = self.networks();
        let wrong = |error: &std::io::Error| Failure::io(&folder.display().to_string(), error);
        let entries = match fs::read_dir(&folder) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            entries => entries.map_err(|error| wrong(&error))?,
        };
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| wrong(&error))?;
            names.extend(entry.file_name().to_str().and_then(RoomName::parse));
        }
        names.sort_by_key(|name| name.number);
        Ok(names)
    }

    /// The folders that the server went out of, the last one first. One that a move made and never entered is not among them.
    ///
    /// # Errors
    ///
    /// As [`Base::now`], and an IO failure (74): a folder that cannot be looked at is not the same as none.
    pub fn old(&self) -> Result<Vec<OldRoom>, Failure> {
        let now = self.now()?;
        let mut old = Vec::new();
        for name in self.names()?.into_iter().rev().filter(|name| name.number < now.number) {
            let mark = self.networks().join(name.to_string()).join(LEFT);
            match fs::symlink_metadata(&mark) {
                Ok(_) => old.push(OldRoom { name, store: self.store(name) }),
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => return Err(Failure::io(&mark.display().to_string(), &error)),
            }
        }
        Ok(old)
    }

    fn bridge_key_is_there(&self) -> bool {
        fs::symlink_metadata(self.root.join(super::BRIDGE_KEY)).is_ok()
    }

    /// The first folder of a server that is new: it has no key yet, and it is in no network. The caller makes the key after it, so a beginning that was cut off
    /// is done again. A server that has its key keeps the folder it is in.
    ///
    /// # Errors
    ///
    /// As [`Base::now`] for a server that has its key, an IO failure (74), and the failure of the random source (1).
    pub fn begin(&self, rng: &mut dyn Rng) -> Result<NetworkRoom, Failure> {
        perm::make_private_dir(&self.root)?;
        if self.bridge_key_is_there() || fs::symlink_metadata(self.root.join(NOW)).is_ok() {
            return self.open();
        }
        for name in self.names()? {
            let folder = self.networks().join(name.to_string());
            let mut entries = fs::read_dir(&folder).map_err(|error| Failure::io(&folder.display().to_string(), &error))?;
            if entries.next().is_some() {
                return Err(self.unread(&format!("it is not there, and {} is not empty", folder.display())));
            }
        }
        self.enter(no_network(rng)?, PATIENCE, &|_| Ok(()))
    }

    /// Goes into a new and empty folder for `whose`. `fill` puts the signed list of the network into it. The folder counts from the moment in which the link has
    /// its new target, and that happens when all of the folder is on the disk. The folder from before stays as it is.
    ///
    /// # Errors
    ///
    /// The failure of `fill`, one of [`hold_alone`] and an IO failure (74); the server is in the folder from before then.
    pub fn enter(&self, whose: Whose, patience: Duration, fill: &dyn Fn(&Store) -> Result<(), Failure>) -> Result<NetworkRoom, Failure> {
        self.enter_by_steps(whose, patience, fill, &|_| Ok(()))
    }

    /// [`Base::enter`], which tells `reached` of every step. A test ends it there, as a kill would.
    pub(crate) fn enter_by_steps(&self, whose: Whose, patience: Duration, fill: &dyn Fn(&Store) -> Result<(), Failure>, reached: &dyn Fn(Step) -> Result<(), Failure>) -> Result<NetworkRoom, Failure> {
        let failed = |path: &Path, error: &std::io::Error| Failure::io(&path.display().to_string(), error);
        let lock = self.lock_file()?;
        hold_alone(&lock, &self.root.join(LOCK), patience)?;
        // A server that has a folder stays in the one that counts when it cannot be read: there is no move out of an unknown one.
        let before = if fs::symlink_metadata(self.root.join(NOW)).is_ok() || self.bridge_key_is_there() { Some(self.open()?) } else { None };
        // A folder that a move made and did not enter keeps its number for itself.
        let number = self.names()?.last().map_or(0, |last| last.number) + 1;
        let name = RoomName { whose, number };
        let store = self.store(name);
        perm::make_private_dir(&self.networks())?;
        fs::create_dir(store.root()).map_err(|error| failed(store.root(), &error))?;
        private(store.root())?;
        reached(Step::Made)?;
        fill(&store)?;
        reached(Step::Filled)?;
        sync_all(store.root())?;
        perm::sync_dir(&self.networks()).map_err(|error| failed(&self.networks(), &error))?;
        reached(Step::Synced)?;
        if let Some(before) = &before {
            perm::write_file(&before.root().join(LEFT), LEFT_TEXT.as_bytes(), 0o600, true)?;
        }
        reached(Step::Marked)?;
        let (part, now) = (self.root.join(NOW_PART), self.root.join(NOW));
        match fs::remove_file(&part) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(failed(&part, &error)),
            Ok(()) | Err(_) => {}
        }
        link(&format!("{NETWORKS}/{name}"), &part).map_err(|error| failed(&part, &error))?;
        reached(Step::Linked)?;
        fs::rename(&part, &now).map_err(|error| failed(&now, &error))?;
        reached(Step::Entered)?;
        perm::sync_dir(&self.root).map_err(|error| failed(&self.root, &error))?;
        Ok(NetworkRoom { name, store })
    }
}

/// The folder of the network that the server with the state folder `root` is in, for a program that runs for long. It does not keep a move from happening: the
/// program looks with [`Base::still_in`] whether it is in the right folder still.
///
/// # Errors
///
/// As [`Base::now`].
pub fn open(root: &Path) -> Result<NetworkRoom, Failure> {
    let base = Base::new(absolute(root)?);
    #[cfg(test)]
    if let Some(store) = flat(base.root()) {
        return Ok(NetworkRoom::of_test(&store));
    }
    base.open()
}

/// [`Store::open`].
pub(super) fn open_to_change(root: &Path) -> Result<Store, Failure> {
    let base = Base::new(absolute(root)?);
    #[cfg(test)]
    if let Some(store) = flat(base.root()) {
        return Ok(store);
    }
    let (room, under_way) = base.open_to_change()?;
    Ok(Store { under_way: Some(Arc::new(under_way)), ..room.store })
}

fn absolute(root: &Path) -> Result<PathBuf, Failure> {
    std::path::absolute(root).map_err(|error| Failure::io(&root.display().to_string(), &error))
}

/// Whose folder a server gets that goes out of its network.
///
/// # Errors
///
/// The failure of the random source (1).
pub fn no_network(rng: &mut dyn Rng) -> Result<Whose, Failure> {
    let mut id = [0; 16];
    rng.fill(&mut id).map_err(|error| Failure::new(exit::FAILED, "entropy", format!("the system gave no randomness: {error:?}")))?;
    Ok(Whose::NoNetwork(id))
}

/// Whether `root` is the state folder of a server.
#[must_use]
pub fn is_server(root: &Path) -> bool {
    #[cfg(test)]
    if root.join("sites").is_dir() {
        return true;
    }
    Base::new(root).bridge_key_is_there() || fs::symlink_metadata(root.join(NOW)).is_ok()
}

/// Most tests are about one site and have all of a server in one folder ([`Store::new`]).
#[cfg(test)]
fn flat(root: &Path) -> Option<Store> {
    let has_rooms = [NOW, NETWORKS].iter().any(|name| fs::symlink_metadata(root.join(name)).is_ok());
    (!has_rooms).then(|| Store::new(root))
}

#[cfg(test)]
impl NetworkRoom {
    /// The one folder of a test as the folder of its network.
    pub(crate) fn of_test(store: &Store) -> NetworkRoom {
        NetworkRoom { name: store.room_name().unwrap_or(RoomName { whose: Whose::NoNetwork([0; 16]), number: 0 }), store: store.proxy() }
    }
}

/// Whether the folder of `store` is the one that counts now.
///
/// # Errors
///
/// As [`Base::now`].
pub fn counts(store: &Store) -> Result<bool, Failure> {
    match store.room_name() {
        // The one folder of a test.
        None => Ok(true),
        Some(name) => Ok(Base::new(store.base_root()).now()? == name),
    }
}

/// The store of the server of `store` in the folder that counts now, which may be another one than when `store` was opened.
///
/// # Errors
///
/// As [`Base::now`].
pub fn again(store: &Store) -> Result<Store, Failure> {
    match store.room_name() {
        None => Ok(store.proxy()),
        Some(_) => Ok(Base::new(store.base_root()).open()?.store),
    }
}

/// The list that the server had at the end of the last time in the network `id`, when it is not in it now: the signed text of the file `network/NETWORK.txt`. It is
/// all that a network from before gives to anybody.
///
/// # Errors
///
/// As [`Base::old`], and an IO failure (74).
pub fn last_list_of(store: &Store, id: &Origin, network: &str) -> Result<Option<Vec<u8>>, Failure> {
    if store.room_name().is_none() {
        return Ok(None);
    }
    let Some(room) = Base::new(store.base_root()).old()?.into_iter().find(|room| room.name.whose == Whose::Network(*id)) else { return Ok(None) };
    let file = crate::serverlist::file(&room.store, network);
    match fs::read(&file) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Failure::io(&file.display().to_string(), &error)),
    }
}

/// Holds the server in the folder of `store` while something is written there: no move takes it out until the value is dropped. `None` for the one folder of a test.
///
/// # Errors
///
/// A failure (75, `moved-meanwhile`) when the folder is not the one that counts any more, and as [`Base::open_to_change`].
pub fn stays_in(store: &Store) -> Result<Option<UnderWay>, Failure> {
    let Some(name) = store.room_name() else { return Ok(None) };
    let base = Base::new(store.base_root());
    let (room, under_way) = base.open_to_change()?;
    if room.name == name { Ok(Some(under_way)) } else { Err(moved_meanwhile()) }
}

fn moved_meanwhile() -> Failure {
    Failure::new(exit::TRY_LATER, "moved-meanwhile", "this server was moved to another network meanwhile: run it again")
}

/// [`Base::enter`] for the server of `store`. The one folder of a test stays the same one.
///
/// # Errors
///
/// As [`Base::enter`].
pub fn enter(store: &Store, whose: Whose, patience: Duration, fill: &dyn Fn(&Store) -> Result<(), Failure>) -> Result<(), Failure> {
    match store.room_name() {
        None => fill(&store.proxy()),
        Some(_) => Base::new(store.base_root()).enter(whose, patience, fill).map(|_| ()),
    }
}

#[cfg(unix)]
fn link(target: &str, at: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, at)
}

/// A web server runs on Linux or macOS ([`crate`]). The computer of the owner has no folder of this kind.
#[cfg(not(unix))]
fn link(_target: &str, _at: &Path) -> std::io::Result<()> {
    Err(std::io::Error::new(ErrorKind::Unsupported, "a web server runs on Linux or macOS"))
}

#[cfg(unix)]
fn private(folder: &Path) -> Result<(), Failure> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(folder, fs::Permissions::from_mode(0o700)).map_err(|error| Failure::io(&folder.display().to_string(), &error))
}

#[cfg(not(unix))]
fn private(_folder: &Path) -> Result<(), Failure> {
    Ok(())
}

/// Writes everything below `folder` to the disk, and then the folder itself.
fn sync_all(folder: &Path) -> Result<(), Failure> {
    let failed = |path: &Path, error: &std::io::Error| Failure::io(&path.display().to_string(), error);
    for entry in fs::read_dir(folder).map_err(|error| failed(folder, &error))? {
        let entry = entry.map_err(|error| failed(folder, &error))?;
        let (path, kind) = (entry.path(), entry.file_type().map_err(|error| failed(&entry.path(), &error))?);
        if kind.is_dir() {
            sync_all(&path)?;
        } else if kind.is_file() {
            fs::File::open(&path).and_then(|file| file.sync_all()).map_err(|error| failed(&path, &error))?;
        }
    }
    perm::sync_dir(folder).map_err(|error| failed(folder, &error))
}

#[cfg(test)]
#[path = "rooms_test.rs"]
mod tests;
