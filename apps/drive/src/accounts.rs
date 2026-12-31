//! The accounts on Azlin servers that this window has open.
//!
//! A drive of an account is a space, and the drives file only names it ([`DriveLocation::Space`](azul_storage::DriveLocation)). Who this
//! computer is in the account, and what opens the space, is in the folder of the account and in the keychain ([`azcloud_kit::devices`]).
//!
//! An account is open once in the whole window, however many of its spaces are drives here. It holds one set of connections, and one program
//! at a time may use its folder. So the drives of an account share it, and it closes with the last of them.
//!
//! ```text
//! <config>/azul-storage/drives.json     {"id": "space-81ab...", "location": {"kind": "space", "account": "6f0c...", "space": "81ab..."}}
//! <config>/azul-storage/accounts/1/     the account 6f0c...
//! <config>/azul-storage/accounts/2/     another one, for example of the employer
//! ```
//!
//! While an account is open, a thread of its own renews the sign-in and makes the keys that are due ([`ThisDevice::key_round`]). Example: the
//! person removes a stolen laptop. The laptop has the keys of all her drives, so this thread makes new ones at once, also for the drives that no
//! window shows. When it could not, the bar over the drive says so, and it tries again.
//!
//! Everything here but [`Accounts::keep_only`], [`Accounts::is_open`], [`Accounts::trouble`], [`Accounts::keys`] and [`Accounts::boards`] waits for
//! the disk, the keychain or the network, so a worker calls it and never the window.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{channel, RecvTimeoutError, Sender},
        Arc, Mutex, MutexGuard, PoisonError,
    },
    thread,
    time::{Duration, Instant},
};

use azcloud_kit::{
    devices::{here, AccountFolder, Fault, Here, KeyClock, KeyRound, StorageAddress, ThisDevice, WhyNow},
    space::SpaceDrive,
    state::StateDir,
    sync::session::device_name,
};
use azlin_client::{first::Way, Boards, ClientSettings, ClientVersion, Limits, NoLink, NotDone, Platform};
use azlin_contract::silent::{Network, Pace};
use azlin_seams::OsEntropy;
use azlin_wire::refuse::{Forbidden, Refusal, WhyForbidden, WhyNoAccount};
use azul_appkit::l10n::{Phrase, Text};
use azul_storage::{
    keyring::{KeyringError, KeyringStore},
    DriveError,
};

/// The folder of the accounts, beside the drives file.
const DIR: &str = "accounts";

/// How often an open account looks whether its sign-in has to be renewed. A long upload asks no question that would do it.
const LOOKS: Duration = Duration::from_secs(5 * 60);

/// Why an account, or the drive of one of its spaces, did not open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NotOpen {
    /// The keychain would have to ask the person, and this was work of the window. The drive waits for Unlock.
    NeedsUser,
    /// The person said no to the keychain.
    Refused,
    /// It can go well the next time, for example because this computer is offline. The window tries it again by itself.
    Later(Text),
    /// Trying again does not help. The person reads why.
    Stays(Text),
}

impl NotOpen {
    /// What the person reads, where there is something to read.
    pub(crate) const fn text(&self) -> Option<&Text> {
        match self {
            NotOpen::Later(text) | NotOpen::Stays(text) => Some(text),
            NotOpen::NeedsUser | NotOpen::Refused => None,
        }
    }
}

/// `key` with the reason in the words of the kit behind it.
fn because(key: &str, why: &str) -> Text {
    Text::from(Phrase::new(key).arg("why", why))
}

impl From<Fault> for NotOpen {
    fn from(why: Fault) -> NotOpen {
        // First: a server that shows something false is no reason to try again, whatever else it says.
        if why.is_alarm() {
            return NotOpen::Stays(because("azdrive-account-alarm", &why.to_string()));
        }
        match why {
            Fault::Keychain(
                KeyringError::Denied | KeyringError::Closed | KeyringError::WrongPassword | KeyringError::LockedOut,
            ) => NotOpen::Refused,
            Fault::Keychain(KeyringError::Deferred | KeyringError::NotAsked) => NotOpen::NeedsUser,
            Fault::Keychain(KeyringError::Unavailable) => NotOpen::Stays(Text::key("azdrive-keyring-unavailable")),
            Fault::Drive(why) => no_drive(&why),
            Fault::NoAnswer(ref answer) => match why_no_account(answer) {
                Some(WhyNoAccount::NobodyPaid) => NotOpen::Stays(Text::key("azdrive-account-not-paid")),
                Some(WhyNoAccount::InvitationUnknown) => NotOpen::Stays(Text::key("azdrive-account-invite-unknown")),
                Some(WhyNoAccount::InvitationUsed) => NotOpen::Stays(Text::key("azdrive-account-invite-used")),
                Some(WhyNoAccount::InvitationOver) => NotOpen::Stays(Text::key("azdrive-account-invite-over")),
                Some(WhyNoAccount::SofterRules { .. }) => NotOpen::Stays(because("azdrive-account-not-open", &why.to_string())),
                // A person or a program has to do something first, for example install an update.
                None if answer.is_final() => NotOpen::Stays(because("azdrive-account-not-open", &why.to_string())),
                None => NotOpen::Later(Text::key("azdrive-account-offline")),
            },
            Fault::NoTime(_) => NotOpen::Later(Text::key("azdrive-account-offline")),
            Fault::NoSpaceKnown => NotOpen::Later(Text::key("azdrive-account-no-space")),
            Fault::InUse => NotOpen::Later(Text::key("azdrive-account-in-use")),
            Fault::Waits { until } => NotOpen::Later(match until {
                Some(until) => because("azdrive-account-waits-until", &crate::browse::format_modified(Some(until.as_secs()), &chrono::Local)),
                None => Text::key("azdrive-account-waits"),
            }),
            Fault::SignedOut(_) => NotOpen::Stays(Text::key("azdrive-account-signed-out")),
            Fault::NoAccount | Fault::HalfOpened => NotOpen::Stays(Text::key("azdrive-account-gone")),
            // Each of them is over by itself: another program changes the account at this moment, or a list came in the middle of a change.
            Fault::Busy | Fault::TooManyTries | Fault::BadList { .. } | Fault::NoPersonKey(_) => {
                NotOpen::Later(because("azdrive-account-later", &why.to_string()))
            }
            Fault::HasAccount
            | Fault::NoCredential(_)
            | Fault::BadCredential(_)
            | Fault::NotOpened(_)
            | Fault::OtherKind { .. }
            | Fault::NoRestore(_)
            | Fault::Passkey(_)
            | Fault::NoOrder(_)
            | Fault::NoHelp(_)
            | Fault::NoGroup(_)
            | Fault::NotLetIn(_)
            | Fault::NotTakenOut(_)
            | Fault::NoSpace(_)
            | Fault::Paper(_)
            | Fault::Invitation(_)
            | Fault::NoNewKey(_)
            | Fault::NoKeys(_)
            | Fault::CodeTooOld
            | Fault::OtherAccount
            | Fault::BadNote(_)
            | Fault::NotConfirmed
            | Fault::PlainSecrets(_)
            | Fault::Keychain(KeyringError::Failed(_))
            | Fault::Computer(_) => NotOpen::Stays(because("azdrive-account-not-open", &why.to_string())),
        }
    }
}

/// Why the storage takes no new account from this person, when that is what it said. It is shown to her, and nothing on this computer goes by it.
fn why_no_account(answer: &NotDone) -> Option<WhyNoAccount> {
    let refused = match answer {
        NotDone::Refused(refused) | NotDone::NoNode(NoLink::Refused(refused)) => refused,
        NotDone::NoNode(_)
        | NotDone::NoRightAnyMore
        | NotDone::Later { .. }
        | NotDone::NoAnswer(_)
        | NotDone::Unknown(_)
        | NotDone::Map(_)
        | NotDone::NoMapYet
        | NotDone::NoWord(_)
        | NotDone::Stopped
        | NotDone::Disk(_) => return None,
    };
    let Refusal::Forbidden(Forbidden { why: WhyForbidden::NewAccount { why } }) = refused.to_show() else {
        return None;
    };
    Some(*why)
}

/// The drive could not be made although the account is open: the lists or the keys of the space did not come.
fn no_drive(why: &DriveError) -> NotOpen {
    match why {
        DriveError::Transport(_) | DriveError::Cancelled => NotOpen::Later(Text::key("azdrive-account-offline")),
        other => NotOpen::Stays(because("azdrive-account-not-open", &other.to_string())),
    }
}

/// Where the drive of a space is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SpacePlace {
    /// The number of the account.
    pub account: String,
    /// The number of the space.
    pub space: String,
}

/// The drive of a space, opened by a worker for the window.
#[derive(Clone)]
pub(crate) struct OpenSpace {
    pub drive: SpaceDrive,
    account: String,
    turn: u64,
}

/// Something that is open once, and that several threads share.
///
/// Each closing begins a new turn. What was opened in an earlier turn is over, also when a worker still hands it on.
///
/// Example: the person presses Lock while a worker opens the account, which takes two seconds. The lock begins turn 1. When the worker comes
/// back with a drive of turn 0, the window does not take it ([`Accounts::is_open`]).
struct Seat<D> {
    turn: AtomicU64,
    held: Mutex<Option<Held<D>>>,
    /// Why the account that is open does not work any more.
    trouble: Mutex<Option<NotOpen>>,
    /// How its keys stand. `None` until the first round.
    keys: Mutex<Option<KeyRound>>,
}

struct Held<D> {
    turn: u64,
    device: D,
    /// To the thread that looks after the account. Its end tells the thread to stop.
    asks: Sender<Asks>,
}

/// What the thread that looks after an account does before it is time.
enum Asks {
    /// Somebody was taken out, so all keys that he had are due.
    NewKeys,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Each of these is written in one step, so it is whole after a panic too.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a seat holds.
trait Closes: Clone + Send + 'static {
    /// Ends it. Whoever still has a clone gets errors from then on.
    fn close(self);
    /// Renews the sign-in when it is time.
    fn look(&self) -> Result<(), NotOpen>;
    /// Gives the account the next month that somebody has paid for, when it is time. The answer: when to do it again.
    fn keep_paid(&self) -> Duration;
    /// Makes the keys that are due.
    fn key_round(&self) -> KeyRound;
}

impl Closes for ThisDevice {
    fn close(self) {
        self.stop();
    }

    fn look(&self) -> Result<(), NotOpen> {
        self.ready().map_err(NotOpen::from)
    }

    fn keep_paid(&self) -> Duration {
        crate::pay_page::looks_after(self)
    }

    fn key_round(&self) -> KeyRound {
        ThisDevice::key_round(self, &device_name())
    }
}

impl<D: Closes> Seat<D> {
    fn new() -> Seat<D> {
        Seat {
            turn: AtomicU64::new(0),
            held: Mutex::new(None),
            trouble: Mutex::new(None),
            keys: Mutex::new(None),
        }
    }

    /// What was said of the account before counts no more.
    fn forgets(&self) {
        *locked(&self.trouble) = None;
        *locked(&self.keys) = None;
    }

    /// What is open, or what `make` opens now, and the turn in which it is open. One caller opens it, and the others wait for him.
    fn open(self: &Arc<Self>, make: impl FnOnce() -> Result<D, NotOpen>) -> Result<(D, u64), NotOpen> {
        let mut held = locked(&self.held);
        let turn = self.turn.load(Ordering::SeqCst);
        match held.take() {
            Some(open) if open.turn == turn => {
                let device = open.device.clone();
                *held = Some(open);
                return Ok((device, turn));
            }
            // It was closed, and the thread that ends it has not come to it yet.
            Some(over) => over.device.close(),
            None => {}
        }
        let device = make()?;
        self.forgets();
        *held = Some(Held {
            turn,
            device: device.clone(),
            asks: self.looks_after(device.clone(), turn),
        });
        Ok((device, turn))
    }

    /// Closes it. The window may call this: another thread does the work, for the servers are told.
    fn close(self: &Arc<Self>) {
        self.turn.fetch_add(1, Ordering::SeqCst);
        let seat = Arc::clone(self);
        thread::spawn(move || seat.end_what_is_over());
    }

    fn end_what_is_over(&self) {
        let mut held = locked(&self.held);
        let turn = self.turn.load(Ordering::SeqCst);
        if let Some(over) = held.take_if(|open| open.turn != turn) {
            over.device.close();
            self.forgets();
        }
    }

    /// Somebody was taken out on this computer. The thread that looks after the account makes the new keys, so the person does not wait for them.
    fn makes_new_keys(&self) {
        if let Some(open) = &*locked(&self.held) {
            // drop: without the thread the account is closed, and whoever opens it next makes a round
            drop(open.asks.send(Asks::NewKeys));
        }
    }

    /// Renews the sign-in, makes the keys that are due and gives the account the months that are paid, as long as it is open.
    fn looks_after(self: &Arc<Self>, device: D, turn: u64) -> Sender<Asks> {
        let (asks, asked) = channel();
        let seat = Arc::clone(self);
        thread::spawn(move || {
            let is_over = || seat.turn.load(Ordering::SeqCst) != turn;
            let mut clock = KeyClock::new(Instant::now(), &mut OsEntropy);
            let mut pays_at = Instant::now();
            loop {
                let why = match asked.recv_timeout(LOOKS.min(clock.wait(Instant::now()))) {
                    Ok(Asks::NewKeys) => WhyNow::TookOut,
                    Err(RecvTimeoutError::Timeout) => WhyNow::Clock,
                    Err(RecvTimeoutError::Disconnected) => return,
                };
                let looked = device.look();
                let is_in = looked.is_ok();
                // Whoever closes the account begins the next turn first and then clears what was said. So nothing of this turn comes after that.
                let mut trouble = locked(&seat.trouble);
                if is_over() {
                    return;
                }
                // That nobody answers is said by the work that needs an answer.
                *trouble = looked.err().filter(|why| matches!(why, NotOpen::Stays(_)));
                drop(trouble);
                // New keys for somebody who was taken out do not wait for the site that takes the money.
                if why == WhyNow::Clock {
                    if is_in && Instant::now() >= pays_at {
                        pays_at = Instant::now().checked_add(device.keep_paid()).unwrap_or(pays_at);
                    }
                    if !clock.wait(Instant::now()).is_zero() {
                        continue;
                    }
                }
                let round = device.key_round();
                clock.went(&round, Instant::now());
                let mut keys = locked(&seat.keys);
                if is_over() {
                    return;
                }
                *keys = Some(round.since(keys.take(), why));
            }
        });
        asks
    }
}

/// How a program makes the settings of a client: its folder and the way to the storage are handed to it.
type Starts = dyn Fn(PathBuf, Way) -> ClientSettings + Send + Sync;

/// The accounts of this window. A clone is the same.
#[derive(Clone)]
pub(crate) struct Accounts {
    /// The folder of all accounts. `None` in a run that keeps nothing.
    root: Option<PathBuf>,
    starts: Arc<Starts>,
    seats: Arc<Mutex<BTreeMap<String, Arc<Seat<ThisDevice>>>>>,
    /// What the clients have found out about the servers of their storages, by the number of the account ([`crate::server_watch`]).
    boards: Arc<Mutex<Boards>>,
}

impl std::fmt::Debug for Accounts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Accounts").field("root", &self.root).finish_non_exhaustive()
    }
}

impl Accounts {
    /// The accounts beside the drives file.
    pub(crate) fn beside(drives_file: Option<&Path>) -> Accounts {
        let dir = drives_file.and_then(Path::parent).filter(|dir| !dir.as_os_str().is_empty());
        Accounts {
            root: dir.map(|dir| dir.join(DIR)),
            starts: Arc::new(client_settings),
            seats: Arc::default(),
            boards: Arc::default(),
        }
    }

    /// The folder with the accounts. What belongs to a storage, and to none of the accounts, lies beside them under a name that is no number.
    pub(crate) fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// What there is to say about the servers. The rounds that write it wait for the network somewhere else, so this answers at once.
    pub(crate) fn boards(&self) -> MutexGuard<'_, Boards> {
        locked(&self.boards)
    }

    /// The system told whether this computer has a network. Without one no server is called silent.
    pub(crate) fn note_network(&self, connected: bool) {
        self.boards().set_network(Network::from_connected(Some(connected)));
    }

    /// From now on this account's client asks all day whether its servers are there.
    fn watched(&self, account: &str, device: ThisDevice) -> ThisDevice {
        let board = self.boards().open(account);
        device.client().watch(Pace::APP, board);
        device
    }

    pub(crate) fn starts(&self) -> &Arc<Starts> {
        &self.starts
    }

    fn seat(&self, account: &str) -> Arc<Seat<ThisDevice>> {
        let mut seats = locked(&self.seats);
        Arc::clone(seats.entry(account.to_string()).or_insert_with(|| Arc::new(Seat::new())))
    }

    /// The folders of the accounts, by their numbers.
    fn folders(&self) -> Result<Vec<(u32, StateDir)>, NotOpen> {
        let Some(root) = &self.root else {
            return Ok(Vec::new());
        };
        let entries = match fs::read_dir(root) {
            Ok(entries) => entries,
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(why) => return Err(not_readable(root, &why)),
        };
        let mut folders = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|why| not_readable(root, &why))?;
            let number = entry.file_name().to_str().and_then(|name| name.parse::<u32>().ok());
            if let Some(number) = number {
                let state = StateDir::open(&entry.path()).map_err(|why| NotOpen::from(Fault::from(why)))?;
                folders.push((number, state));
            }
        }
        folders.sort_by_key(|(number, _)| *number);
        Ok(folders)
    }

    /// The folder of `account`.
    fn folder_of(&self, account: &str, keys: &Arc<dyn KeyringStore>) -> Result<AccountFolder, NotOpen> {
        for (_, state) in self.folders()? {
            let folder = AccountFolder::of(&state).with_keys(Arc::clone(keys));
            // A folder that cannot be read does not hide the others.
            if let Ok(Here::In(found)) = here(&folder) {
                if found.address.account.to_string() == account {
                    return Ok(folder);
                }
            }
        }
        Err(NotOpen::Stays(Text::key("azdrive-account-gone")))
    }

    /// The folder for an account that is not here yet. A sign-up at the same storage that did not come to its end goes on in its own one: the
    /// servers may have that account already.
    pub(crate) fn folder_for_new(&self, storage: &StorageAddress, keys: &Arc<dyn KeyringStore>) -> Result<NewFolder, NotOpen> {
        let folders = self.folders()?;
        for (_, state) in &folders {
            let folder = AccountFolder::of(state).with_keys(Arc::clone(keys));
            if matches!(here(&folder), Ok(Here::Opening(address)) if address.storage == *storage) {
                return Ok(NewFolder { folder, path: None });
            }
        }
        let root = self.root.as_ref().ok_or_else(|| NotOpen::Stays(Text::key("azdrive-account-no-folder")))?;
        let next = folders.last().map_or(1, |(number, _)| number.saturating_add(1));
        let path = root.join(next.to_string());
        let state = StateDir::open(&path).map_err(|why| NotOpen::from(Fault::from(why)))?;
        Ok(NewFolder {
            folder: AccountFolder::of(&state).with_keys(Arc::clone(keys)),
            path: Some(path),
        })
    }

    /// The account that this computer has at `storage`, also when none of its drives is in the list any more. Of several the one that came first.
    pub(crate) fn here_at(&self, storage: &StorageAddress, keys: &Arc<dyn KeyringStore>) -> Option<String> {
        let folders = self.folders().ok()?;
        folders.iter().find_map(|(_, state)| match here(&AccountFolder::of(state).with_keys(Arc::clone(keys))) {
            Ok(Here::In(found)) if found.address.storage.root() == storage.root() => Some(found.address.account.to_string()),
            Ok(Here::In(_) | Here::Opening(_) | Here::Coming(_) | Here::LetIn(_) | Here::Back(_) | Here::Nobody) | Err(_) => None,
        })
    }

    /// The account, opened when it is not open.
    pub(crate) fn device(&self, account: &str, keys: &Arc<dyn KeyringStore>) -> Result<(ThisDevice, u64), NotOpen> {
        self.seat(account).open(|| {
            let folder = self.folder_of(account, keys)?;
            let device = ThisDevice::open(&folder, self.starts.as_ref()).map_err(NotOpen::from)?;
            Ok(self.watched(account, device))
        })
    }

    /// Takes an account that this computer has just come into. It is open already.
    pub(crate) fn take(&self, device: &ThisDevice) -> Result<(), NotOpen> {
        let account = device.address().account.to_string();
        self.seat(&account).open(|| Ok(self.watched(&account, device.clone()))).map(|_| ())
    }

    /// The drive of a space, with its account opened first.
    pub(crate) fn drive(&self, place: &SpacePlace, device_name: &str, keys: &Arc<dyn KeyringStore>) -> Result<OpenSpace, NotOpen> {
        let odd = || NotOpen::Stays(Text::key("azdrive-account-gone"));
        let space = place.space.parse().map_err(|_| odd())?;
        let (device, turn) = self.device(&place.account, keys)?;
        let folder = device.folder_of(space);
        let drive = device.drive(space, device_name, Some(folder)).map_err(|why| no_drive(&why))?;
        Ok(OpenSpace {
            drive,
            account: place.account.clone(),
            turn,
        })
    }

    /// Whether the account of this drive was not closed since the drive was opened. The window asks it.
    pub(crate) fn is_open(&self, opened: &OpenSpace) -> bool {
        self.seat(&opened.account).turn.load(Ordering::SeqCst) == opened.turn
    }

    /// Closes every account that is not in `open`. Their drives do not answer any more. The window calls it.
    pub(crate) fn keep_only(&self, open: &BTreeSet<&str>) {
        for (account, seat) in locked(&self.seats).iter() {
            if !open.contains(account.as_str()) {
                seat.close();
                self.boards().close(account);
            }
        }
    }

    /// A person or a computer was taken out of the open account `account`: its keys, and those of all its spaces, are made anew now.
    pub(crate) fn makes_new_keys(&self, account: &str) {
        self.seat(account).makes_new_keys();
    }

    /// How the keys of the open account `account` stand.
    pub(crate) fn keys(&self, account: &str) -> Option<KeyRound> {
        locked(&self.seat(account).keys).clone()
    }

    /// Why the open account `account` does not work any more: the person took this computer out on another one, for example.
    pub(crate) fn trouble(&self, account: &str) -> Option<NotOpen> {
        locked(&self.seat(account).trouble).clone()
    }
}

fn not_readable(path: &Path, why: &std::io::Error) -> NotOpen {
    NotOpen::Stays(because("azdrive-account-not-open", &format!("{}: {why}", path.display())))
}

/// The folder for an account that this computer opens or comes into.
pub(crate) struct NewFolder {
    pub folder: AccountFolder,
    /// Set when it was made for this try.
    path: Option<PathBuf>,
}

impl NewFolder {
    /// The person stopped before there was an account. The folder goes, for it knows only the servers that were asked. When an account was
    /// begun in it, it stays: the servers may have the account.
    pub(crate) fn give_back(self) {
        if let (Some(path), Ok(Here::Nobody)) = (self.path, here(&self.folder)) {
            // drop: a folder that stays is an empty one, and the next try takes the number after it
            drop(fs::remove_dir_all(path));
        }
    }
}

/// The settings of AzDrive's clients.
fn client_settings(folder: PathBuf, way: Way) -> ClientSettings {
    ClientSettings {
        folder,
        anchors: way.anchors,
        nodes: way.nodes,
        version: version(),
        platform: platform(),
        uploads: None,
        limits: Limits::STANDARD,
        provider: Arc::new(azlin_tls::quic::quic_provider()),
    }
}

/// The version of AzDrive, as the servers hear it.
pub(crate) fn version() -> ClientVersion {
    // Cargo writes these three, and each is a number.
    let number = |text: &str| text.parse().unwrap_or(0);
    ClientVersion::new(
        number(env!("CARGO_PKG_VERSION_MAJOR")),
        number(env!("CARGO_PKG_VERSION_MINOR")),
        number(env!("CARGO_PKG_VERSION_PATCH")),
    )
}

const fn platform() -> Platform {
    if cfg!(windows) {
        Platform::Windows
    } else if cfg!(target_os = "macos") {
        Platform::Mac
    } else if cfg!(target_os = "ios") {
        Platform::Ios
    } else if cfg!(target_os = "android") {
        Platform::Android
    } else {
        Platform::Linux
    }
}

#[cfg(test)]
#[path = "accounts_test.rs"]
mod accounts_test;
