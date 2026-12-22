//! The work of the accounts page on azul's threads, and [`DavUi`], what an app holds of it.
//!
//! Two lanes, each one job at a time: the entries' files (what the person saves is on disk in a moment,
//! whatever the network does), and the network (a search, a sync). The app's window does not close while the
//! first lane works ([`DavUi::holds_close`]); the second can stop anywhere, and what waits is sent after the
//! next start.
//!
//! The changes of the person are written in their order. One that cannot be written now (the disk is full, another
//! program holds the entries) stays the first in line and is tried again; the window goes on showing what the person
//! made. What is on disk is shown only when nothing waits, from a reading that is no older than the last change.
//!
//! The keyring: a normal start of the app does not touch it (it may ask the person for a password). The first
//! sync is one the person asks for - `Sync now`, a new account, a change saved into a server's address book or
//! calendar - and from then on the syncs go by themselves.

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::Arc,
};

use azlin_dav::{
    account::{accounts_dir, password_key, Account, AccountError, Accounts, Collection},
    client::Kind,
    discover::{discover, DiscoverError, Found, Question, SystemNames},
    http::Http,
    net::{Net, Trust},
    round::{round, Problem, Round},
    shelf::{Item, Saved, ShelfError},
    sync::Options,
    url::Url,
};
use azul::{
    callbacks::{TimerCallbackInfo, TimerCallbackReturn, WriteBackCallbackType},
    prelude::*,
    task::{Thread, ThreadId, ThreadReceiveMsg, ThreadReceiver, ThreadSender, ThreadWriteBackMsg, Timer, TimerId},
    time::{Duration, SystemTimeDiff},
};
use azul_appkit::{l10n::t_args, ui as kit};
use azul_storage::{keyring::KeyringError, time::now_unix};
use azul_storage_azul::azul_keyring::AppKeyrings;

use crate::model::{Model, Trouble};

/// How often the window looks whether a sync is due.
const TICK_MS: u64 = 1_000;
/// Seconds until a change that could not be written is tried again.
const AGAIN_SECS: u64 = 10;

/// What the app's state gives this page.
pub trait Host: Sized + 'static {
    /// What the app makes of an entry (a contact, an event), made on the worker thread.
    type Entry: Send + 'static;

    /// The page's state.
    fn dav(&mut self) -> &mut DavUi;

    /// The entries of the app that `item` is.
    fn read(account: &Account, collection: &Collection, id: &str, item: &Item) -> Vec<Self::Entry>;

    /// Every entry of the chosen collections, as they are now: they take the place of all that were shown.
    fn show(&mut self, entries: Vec<Self::Entry>);

    /// A change of the person is on disk, or is not: why.
    fn landed(&mut self, info: &mut CallbackInfo, app: &RefAny, tag: u64, saved: Result<Saved, NotSaved>);

    /// The window was to close and waited for the changes here ([`DavUi::holds_close`]); they are on disk. The app
    /// closes it, or waits for files of its own.
    fn close(&mut self, info: &mut CallbackInfo, app: &RefAny);
}

/// Why a change is not on disk: a key of the words, or the system's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotSaved {
    /// It is kept and tried again.
    Later(String),
    /// It is not made. What is on disk is shown again.
    No(String),
}

impl NotSaved {
    #[must_use]
    pub fn why(&self) -> &str {
        let (NotSaved::Later(why) | NotSaved::No(why)) = self;
        why
    }
}

impl From<ShelfError> for NotSaved {
    fn from(e: ShelfError) -> NotSaved {
        match e {
            ShelfError::Busy => NotSaved::Later(String::from("azdav-other-program")),
            ShelfError::Io(e) if e.kind() == std::io::ErrorKind::InvalidInput => NotSaved::No(String::from("azdav-too-large")),
            ShelfError::Io(e) => NotSaved::Later(e.to_string()),
            ShelfError::Missing => NotSaved::No(String::from("azdav-changed-meanwhile")),
            ShelfError::Edit(why) => NotSaved::No(why),
        }
    }
}

/// A change of the person.
#[derive(Debug, Clone)]
pub enum Change {
    /// The entry `id` is still `seen`: the first change of a step that moves it, so that nothing is made elsewhere
    /// when it cannot go from here.
    Still { id: String, seen: String },
    /// A new entry at an address that was given out before ([`DavUi::new_entry`]).
    Add { url: Url, text: String },
    /// The entry `id`, seen as `seen`, is `text` now.
    Save { id: String, seen: String, text: String },
    /// The entry `id`, seen as `seen`, is deleted.
    Delete { id: String, seen: String },
    /// The entry `id` is as it was before (`text`): Undo. `left` is what the deletion left of it, when it was one date
    /// of a series.
    Restore { id: String, text: String, left: Option<String> },
}

/// Changes of one step, done one after the other; when one is not made, the rest is not done, and what the step has
/// made before is taken back (an entry that moves to another calendar is in one of the two in the end).
#[derive(Debug, Clone)]
pub struct Step {
    /// What the app calls it, when it is told that it landed.
    pub tag: u64,
    /// Account, collection, change.
    pub changes: Vec<(String, String, Change)>,
    /// Files of the app that have to be there before the step begins (events that move from a server's calendar
    /// into one of this device).
    pub after: Vec<PathBuf>,
    /// How many of `changes` are done: the last try ended there.
    done: usize,
}

impl Step {
    #[must_use]
    pub fn new(tag: u64, changes: Vec<(String, String, Change)>, after: Vec<PathBuf>) -> Step {
        Step { tag, changes, after, done: 0 }
    }

    /// Whether it changes something in the account, in the collection when one is named.
    fn touches(&self, account: &str, collection: Option<&str>) -> bool {
        self.changes.iter().any(|(a, c, _)| a == account && collection.is_none_or(|collection| c == collection))
    }
}

enum FileJob {
    /// The first reading.
    Load,
    /// What is on disk is read again.
    Read,
    Step(Step),
    /// Drops the changes the server did not take.
    Discard { account: String },
}

enum NetJob {
    Find { search: u64, question: Question, older: Vec<String> },
    Keep { name: String, found: Box<Found>, ticked: Vec<bool>, older: Vec<String>, password: String },
    /// `by_person`: they asked for it. `may_ask`: they did something that needs it, so the keyring may be opened.
    Sync { account: String, look_around: bool, by_person: bool, may_ask: bool },
    /// `sure`: changes that wait in it are given up; else the person is asked about them.
    Choose { account: String, collection: String, chosen: bool, sure: bool },
    Remove { account: String },
    /// A new password of an account that is here.
    Password { account: String, password: String },
    /// The older encryption is allowed for a host of an account that is here.
    Allow { account: String, host: String },
}

/// What a job hands back.
enum Outcome {
    Loaded,
    Read,
    /// Some changes were not taken, or a collection changed; `Step::done` says how far it came.
    Step { step: Step, saved: Result<Saved, NotSaved> },
    Found { search: u64, result: Result<Found, DiscoverError> },
    Kept(Result<String, AccountError>),
    Synced { account: String, round: Box<Round> },
    /// The keyring is not opened yet: nothing was done.
    NotYet { account: String },
    Changed { account: String, problem: Option<Problem> },
    /// So many changes wait in the collection that the person does not want any more.
    Asks { account: String, collection: String, waiting: usize },
}

struct Done<E> {
    network: bool,
    /// [`DavUi::landings`] when the job began.
    began: u64,
    outcome: Outcome,
    accounts: Vec<Account>,
    /// For each account: what waits, what was refused.
    waiting: Vec<(String, usize, usize)>,
    entries: Option<Vec<E>>,
}

/// The accounts page of an app: what it shows, and its two lanes.
pub struct DavUi {
    pub kind: Kind,
    pub model: Model,
    accounts: Accounts,
    keyrings: AppKeyrings,
    files: VecDeque<FileJob>,
    network: VecDeque<NetJob>,
    files_busy: bool,
    network_busy: bool,
    /// `{title}` in the words of the window: the title of this device's version of an event that was changed
    /// on both sides.
    copy_title: String,
    close_wanted: bool,
    /// The first change in line could not be written: when it is tried again (Unix time).
    again: Option<u64>,
    /// The person wanted to close the window and was told that a change is not written.
    told: bool,
    /// Counts the changes that are on disk: an older reading does not show them.
    landings: u64,
    ready: bool,
}

impl DavUi {
    /// The page of an app that shows `kind`; `data_root` is the app's data folder, `user_data` the user's.
    /// Nothing is read before [`start`].
    #[must_use]
    pub fn new(kind: Kind, user_data: Option<PathBuf>, data_root: &Path) -> DavUi {
        DavUi {
            kind,
            model: Model::default(),
            accounts: Accounts::new(accounts_dir(user_data, data_root)),
            keyrings: AppKeyrings::closed("contacts and calendars from a server"),
            files: VecDeque::new(),
            network: VecDeque::new(),
            files_busy: false,
            network_busy: false,
            copy_title: String::new(),
            close_wanted: false,
            again: None,
            told: false,
            landings: 0,
            ready: false,
        }
    }

    /// Whether the accounts were read.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        self.ready
    }

    /// The chosen collections, with their accounts.
    pub fn collections(&self) -> impl Iterator<Item = (&Account, &Collection)> {
        let kind = self.kind;
        self.model.accounts.iter().flat_map(move |a| a.chosen(kind).map(move |c| (a, c)))
    }

    /// The chosen collection `id` and its account.
    #[must_use]
    pub fn collection(&self, id: &str) -> Option<(&Account, &Collection)> {
        self.collections().find(|(_, c)| c.id == id)
    }

    /// The address and the id of a new entry in the collection `id`; `None` when it takes none.
    #[must_use]
    pub fn new_entry(&self, id: &str) -> Option<(Url, String)> {
        let (_, collection) = self.collection(id).filter(|(_, c)| c.writable && !c.gone)?;
        let name = format!("{}{}", azul_storage::ids::new_uuid(), self.kind.suffix());
        let url = collection.at()?.entry(&name);
        let id = azlin_dav::shelf::id_of(&url);
        Some((url, id))
    }

    /// Queues changes of the person ([`pump`] starts them).
    pub fn change(&mut self, step: Step) {
        self.told = false;
        self.files.push_back(FileJob::Step(step));
    }

    /// The steps that wait for their turn, in order.
    pub fn queued(&self) -> impl Iterator<Item = &Step> {
        self.files.iter().filter_map(|job| match job {
            FileJob::Step(step) => Some(step),
            _ => None,
        })
    }

    /// Whether changes of the person are still on their way to the disk.
    #[must_use]
    pub fn writes(&self) -> bool {
        self.files_busy || self.files.iter().any(|j| !matches!(j, FileJob::Load | FileJob::Read))
    }

    /// The window wants to close: `true` when it has to wait; it is closed when the changes are on disk. A
    /// sync that runs ends with the program, at whatever point it is. A change that cannot be written is tried once
    /// more; when that fails, the window stays and says so, and the next close is one ([`DavUi::close_ended`]).
    pub fn holds_close(&mut self) -> bool {
        let given_up = self.told && self.again.is_some();
        self.close_wanted = self.writes() && !given_up;
        if self.close_wanted {
            self.again = None;
        }
        self.close_wanted
    }

    /// A file job ended while the window waits to be closed: `Some(true)` closes it now, `Some(false)`: a change is not
    /// written, the window stays.
    fn close_ended(&mut self) -> Option<bool> {
        if !self.close_wanted {
            return None;
        }
        if self.again.is_some() {
            self.close_wanted = false;
            self.told = true;
            return Some(false);
        }
        if self.writes() {
            return None;
        }
        self.close_wanted = false;
        Some(true)
    }

    /// The step `step` ended: a change that is to be tried again is the first in line.
    fn step_ended(&mut self, step: &Step, saved: &Result<Saved, NotSaved>, now: u64) {
        match saved {
            Ok(_) => {
                self.landings += 1;
                self.told = false;
            }
            Err(NotSaved::Later(_)) => {
                self.files.push_front(FileJob::Step(step.clone()));
                self.again = Some(now + AGAIN_SECS);
            }
            Err(NotSaved::No(_)) => self.landings += 1,
        }
    }

    /// Whether a reading that began at `began` landings is what the window shows. An older one is made again, unless a
    /// job waits that reads anyway.
    fn is_current(&mut self, network: bool, began: u64) -> bool {
        if self.files_busy || !self.files.is_empty() {
            return false;
        }
        if network && began != self.landings {
            self.files.push_back(FileJob::Read);
            return false;
        }
        true
    }

    /// The next job of the files' lane.
    fn next_file_job(&mut self, now: u64) -> Option<FileJob> {
        if self.files_busy || self.again.is_some_and(|again| now < again) {
            return None;
        }
        self.again = None;
        let job = self.files.pop_front()?;
        self.files_busy = true;
        Some(job)
    }

    /// The next job of the network's lane. A collection that goes from this device waits for the changes on their way
    /// into it.
    fn next_network_job(&mut self) -> Option<NetJob> {
        let goes = matches!(self.network.front(), Some(NetJob::Choose { chosen: false, .. } | NetJob::Remove { .. }));
        if self.network_busy || (goes && self.writes() && self.again.is_none()) {
            return None;
        }
        let job = self.network.pop_front()?;
        self.network_busy = true;
        Some(job)
    }

    /// The changes that wait in line for the account (or one collection of it) are given up.
    fn give_up(&mut self, account: &str, collection: Option<&str>) {
        self.files.retain(|job| !matches!(job, FileJob::Step(step) if step.touches(account, collection)));
        if !self.files.iter().any(|job| matches!(job, FileJob::Step(_))) {
            self.again = None;
        }
    }

    /// Syncs the account `id` because the person asked: the server is tried now, refused changes too.
    pub fn sync_now(&mut self, id: &str) {
        self.want_sync(id, true, true);
    }

    fn want_sync(&mut self, id: &str, look_around: bool, by_person: bool) {
        let status = self.model.status(id);
        if status.running {
            return;
        }
        let may_ask = status.begins() || by_person;
        self.network.push_back(NetJob::Sync { account: id.to_string(), look_around, by_person, may_ask });
    }

    /// Starts the search with what is in the form.
    pub(crate) fn search(&mut self) {
        if let Some(form) = self.model.form.as_mut().filter(|f| !f.busy) {
            self.model.searches += 1;
            form.begins(self.model.searches);
            self.network.push_back(NetJob::Find { search: self.model.searches, question: form.question(), older: form.older_encryption.clone() });
        }
    }

    /// Keeps the account that was found, with what is ticked.
    pub(crate) fn keep(&mut self) {
        let Some(form) = self.model.form.as_mut().filter(|f| !f.busy) else { return };
        let Some((found, ticked)) = &form.found else { return };
        form.busy = true;
        self.network.push_back(NetJob::Keep {
            name: form.address.trim().to_string(),
            found: Box::new(found.clone()),
            ticked: ticked.clone(),
            older: form.older_encryption.clone(),
            password: form.password.clone(),
        });
    }

    /// The person ticks a collection, or takes the tick away: then they are asked first when changes wait in it (`sure`:
    /// they said yes).
    pub(crate) fn choose(&mut self, account: &str, collection: &str, chosen: bool, sure: bool) {
        self.model.unticking = None;
        if !chosen && sure {
            self.give_up(account, Some(collection));
        }
        let unwritten = self.files.iter().filter(|job| matches!(job, FileJob::Step(step) if step.touches(account, Some(collection)))).count();
        if !chosen && !sure && self.again.is_some() && unwritten > 0 {
            self.model.unticking = Some((account.into(), collection.into(), unwritten));
            return;
        }
        self.network.push_back(NetJob::Choose { account: account.into(), collection: collection.into(), chosen, sure });
    }

    pub(crate) fn remove(&mut self, account: &str) {
        self.give_up(account, None);
        self.network.push_back(NetJob::Remove { account: account.into() });
    }

    /// Keeps the password that was typed for an account, and syncs it.
    pub(crate) fn keep_password(&mut self) {
        if let Some(new) = self.model.password.take().filter(|new| !new.text.is_empty()) {
            self.network.push_back(NetJob::Password { account: new.account.clone(), password: new.text });
            self.want_sync(&new.account, false, true);
        }
    }

    /// Allows the older encryption of `host` for an account, and syncs it.
    pub(crate) fn allow(&mut self, account: &str, host: &str) {
        self.network.push_back(NetJob::Allow { account: account.into(), host: host.into() });
        self.want_sync(account, false, true);
    }

    pub(crate) fn discard(&mut self, account: &str) {
        self.files.push_back(FileJob::Discard { account: account.into() });
    }
}

/// What a worker thread knows.
struct Init {
    accounts: Accounts,
    keyrings: AppKeyrings,
    kind: Kind,
    job: Option<Job>,
    /// Another file job follows: that one reads.
    more: bool,
    began: u64,
    roots: Vec<String>,
    copy_title: String,
    on_done: WriteBackCallbackType,
}

enum Job {
    Files(FileJob),
    Network(NetJob),
}

fn http(roots: &[String], older: &[String]) -> Result<Arc<dyn Http>, DiscoverError> {
    let trust = Trust { roots: Some(roots.to_vec()), older_encryption: older.to_vec() };
    Net::new(&trust).map(|net| Arc::new(net) as Arc<dyn Http>).map_err(|e| DiscoverError::Dav(e.into()))
}

/// One change of a step.
fn apply(accounts: &Accounts, copy_title: &str, (account, collection, change): &(String, String, Change)) -> Result<Saved, NotSaved> {
    let gone = || NotSaved::No(String::from("azdav-not-chosen"));
    let (all, _) = accounts.load();
    let of = all.iter().find(|a| a.id == *account).and_then(|a| a.collections.iter().find(|c| c.id == *collection && c.chosen));
    let collection = of.ok_or_else(gone)?;
    let shelf = accounts.shelf(account, collection).map_err(|e| NotSaved::Later(e.to_string()))?;
    let at = collection.at().ok_or_else(gone)?;
    let title = |old: &str| copy_title.replace("{title}", old);
    let add = |url: &Url, text: &str| -> Result<Saved, NotSaved> {
        let id = azlin_dav::shelf::id_of(url);
        shelf.update(&id, |old| Ok(Some(old.unwrap_or_else(|| Item::made_here(url, text)))))?;
        Ok(Saved::Done)
    };
    match change {
        Change::Still { id, seen } => {
            let now = shelf.read(id).map_err(ShelfError::Io)?;
            let is_seen = now.as_ref().and_then(Item::text).is_some_and(|now| azlin_dav::merge::same(now, seen));
            if is_seen { Ok(Saved::Done) } else { Err(NotSaved::No(String::from("azdav-not-moved"))) }
        }
        Change::Add { url, text } => add(url, text),
        Change::Save { id, seen, text } => Ok(shelf.save(&at, id, seen, text, &title)?),
        Change::Delete { id, seen } => {
            if shelf.delete_seen(id, seen)? {
                Ok(Saved::Done)
            } else {
                Err(NotSaved::No(String::from("azdav-changed-meanwhile")))
            }
        }
        Change::Restore { id, text, left } => match left {
            // one date is back; what somebody else changed in the series since then stays
            Some(left) => Ok(shelf.save(&at, id, left, text, &title)?),
            None if shelf.undelete(id)? => Ok(Saved::Done),
            // the server heard of the deletion already: the entry is made again, under a name of its own
            None => {
                let name = format!("{}{}", azul_storage::ids::new_uuid(), collection.kind.suffix());
                add(&at.entry(&name), text)
            }
        },
    }
}

/// Does what is left of `step`.
fn do_step(accounts: &Accounts, copy_title: &str, step: &mut Step) -> Result<Saved, NotSaved> {
    if step.after.iter().any(|path| !is_there(path)) {
        return Err(NotSaved::Later(String::from("azdav-not-moved")));
    }
    let mut saved = Saved::Done;
    while let Some(change) = step.changes.get(step.done) {
        match apply(accounts, copy_title, change) {
            Ok(this) => {
                // what is said is the first thing that is not simply done
                if saved == Saved::Done {
                    saved = this;
                }
                step.done += 1;
            }
            Err(NotSaved::No(why)) => {
                for (account, collection, change) in &step.changes[..step.done] {
                    let Change::Add { url, .. } = change else { continue };
                    let made = accounts.load().0.into_iter().find(|a| a.id == *account).and_then(|a| a.collections.into_iter().find(|c| c.id == *collection));
                    if let Some(shelf) = made.and_then(|c| accounts.shelf(account, &c).ok()) {
                        if let Err(e) = shelf.delete(&azlin_dav::shelf::id_of(url)) {
                            eprintln!("[azlin-dav] a copy could not be taken back: {e}");
                        }
                    }
                }
                return Err(NotSaved::No(why));
            }
            Err(later) => return Err(later),
        }
    }
    Ok(saved)
}

/// Whether changes wait in a collection; an unreadable one says so.
fn waiting_in(accounts: &Accounts, account: &str, collection: &str) -> std::io::Result<usize> {
    let all = accounts.load().0;
    let Some(c) = all.iter().find(|a| a.id == account).and_then(|a| a.collections.iter().find(|c| c.id == collection)) else { return Ok(0) };
    Ok(accounts.shelf(account, c)?.waiting()?.0)
}

/// Waits a moment for a file another thread writes.
fn is_there(path: &Path) -> bool {
    for _ in 0..100 {
        if path.exists() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    false
}

fn work_on_files(init: &Init, job: FileJob) -> Outcome {
    match job {
        FileJob::Load => Outcome::Loaded,
        FileJob::Read => Outcome::Read,
        FileJob::Step(mut step) => {
            let saved = do_step(&init.accounts, &init.copy_title, &mut step);
            Outcome::Step { step, saved }
        }
        FileJob::Discard { account } => {
            let mut problem = None;
            for a in init.accounts.load().0.iter().filter(|a| a.id == account) {
                for c in a.chosen(init.kind) {
                    let Ok(shelf) = init.accounts.shelf(&a.id, c) else { continue };
                    let Ok(loaded) = shelf.load() else { continue };
                    for (id, _) in loaded.items.iter().filter(|(_, i)| i.refused.is_some()) {
                        if let Err(e) = shelf.discard(id) {
                            problem = Some(Problem::Disk(e.to_string()));
                        }
                    }
                }
            }
            Outcome::Changed { account, problem }
        }
    }
}

fn work_on_network(init: &Init, job: NetJob) -> Outcome {
    match job {
        NetJob::Find { search, question, older } => {
            let names = SystemNames::on_network(azul::sensor::NetworkState::android_handle());
            let result = http(&init.roots, &older).and_then(|http| discover(&question, &http, &names));
            Outcome::Found { search, result }
        }
        NetJob::Keep { name, found, ticked, older, password } => {
            let wanted: Vec<Option<Url>> = found
                .collections
                .iter()
                .zip(&ticked)
                .filter(|((kind, _), ticked)| **ticked && *kind == init.kind)
                .map(|((_, about), _)| about.url.clone())
                .collect();
            let keyring = init.keyrings.user();
            let kept = init.accounts.add(&name, &found, &older, &password, keyring.as_ref(), |_, about| wanted.contains(&about.url));
            Outcome::Kept(kept.map(|a| a.id))
        }
        NetJob::Sync { account, look_around, by_person, may_ask } => {
            let keyring = if may_ask { init.keyrings.user() } else { init.keyrings.background() };
            let failed = |problem| Outcome::Synced { account: account.clone(), round: Box::new(Round { problem: Some(problem), ..Round::default() }) };
            let password = match keyring.get(&password_key(&account)) {
                Ok(Some(password)) => password,
                Ok(None) => return failed(Problem::Login),
                Err(KeyringError::Deferred) => return Outcome::NotYet { account },
                // a keyring that would have to ask is not asked by a sync that goes by itself
                Err(_) if !may_ask => return Outcome::NotYet { account },
                Err(_) => return failed(Problem::Keyring),
            };
            let older = init.accounts.load().0.into_iter().find(|a| a.id == account).map(|a| a.older_encryption).unwrap_or_default();
            let http = match http(&init.roots, &older) {
                Ok(http) => http,
                Err(e) => return failed((&e).into()),
            };
            let words = init.copy_title.clone();
            let title = move |old: &str| words.replace("{title}", old);
            let options = Options { retry_refused: by_person, copy_title: &title, stop: &|| false };
            let round = round(&init.accounts, &account, init.kind, &http, &password, look_around, &options);
            Outcome::Synced { account, round: Box::new(round) }
        }
        NetJob::Choose { account, collection, chosen, sure } => {
            if !chosen && !sure {
                match waiting_in(&init.accounts, &account, &collection) {
                    Ok(0) => {}
                    Ok(waiting) => return Outcome::Asks { account, collection, waiting },
                    Err(e) => return Outcome::Changed { account, problem: Some(Problem::Disk(e.to_string())) },
                }
            }
            let problem = init.accounts.choose(&account, &collection, chosen).err().map(|e| (&e).into());
            Outcome::Changed { account, problem }
        }
        NetJob::Password { account, password } => {
            let problem = init.keyrings.user().set(&password_key(&account), &password).err().map(|_| Problem::Keyring);
            Outcome::Changed { account, problem }
        }
        NetJob::Allow { account, host } => {
            let allowed = init.accounts.update(&account, |a| {
                if !a.older_encryption.contains(&host) {
                    a.older_encryption.push(host);
                }
            });
            Outcome::Changed { account, problem: allowed.err().map(|e| (&e).into()) }
        }
        NetJob::Remove { account } => {
            let problem = init.accounts.remove(&account, init.kind, init.keyrings.user().as_ref()).err().map(|e| (&e).into());
            Outcome::Changed { account, problem }
        }
    }
}

extern "C" fn worker<S: Host>(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some(mut init) = init.downcast_mut::<Init>() else { return };
    let Some(job) = init.job.take() else { return };
    let network = matches!(job, Job::Network(_));
    let outcome = match job {
        Job::Files(job) => work_on_files(&init, job),
        Job::Network(job) => work_on_network(&init, job),
    };
    let (accounts, problems) = init.accounts.load();
    for problem in problems {
        eprintln!("[azlin-dav] an account cannot be read: {problem}");
    }
    let read_again = match &outcome {
        _ if init.more => false,
        Outcome::Found { .. } | Outcome::NotYet { .. } | Outcome::Asks { .. } | Outcome::Step { saved: Err(NotSaved::Later(_)), .. } => false,
        Outcome::Synced { round, .. } => round.changed() || round.account.is_some(),
        _ => true,
    };
    let mut waiting = Vec::new();
    let mut entries = Vec::new();
    if read_again {
        for account in &accounts {
            let (mut wait, mut refused) = (0, 0);
            for collection in account.chosen(init.kind) {
                let Ok(loaded) = init.accounts.shelf(&account.id, collection).and_then(|s| s.load()) else { continue };
                for (id, item) in &loaded.items {
                    refused += usize::from(item.refused.is_some());
                    wait += usize::from(item.waits() && item.refused.is_none());
                    if item.text().is_some() {
                        entries.extend(S::read(account, collection, id, item));
                    }
                }
            }
            waiting.push((account.id.clone(), wait, refused));
        }
    }
    let done = Done { network, began: init.began, outcome, accounts, waiting, entries: read_again.then_some(entries) };
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(init.on_done, RefAny::new(Some(done)))));
}

/// Starts the next job of each lane that has none at work.
pub fn pump<S: Host>(app: &RefAny, dav: &mut DavUi, info: &mut CallbackInfo) {
    let now = now_unix();
    let mut start = |dav: &DavUi, job: Job| {
        let init = Init {
            accounts: dav.accounts.clone(),
            keyrings: dav.keyrings.clone(),
            kind: dav.kind,
            more: matches!(job, Job::Files(_)) && !dav.files.is_empty(),
            began: dav.landings,
            job: Some(job),
            roots: kit::trusted_roots_pem(),
            copy_title: dav.copy_title.clone(),
            on_done: on_done::<S>,
        };
        info.add_thread(ThreadId::unique(), Thread::create(RefAny::new(init), app.clone(), worker::<S>));
    };
    if let Some(job) = dav.next_file_job(now) {
        start(dav, Job::Files(job));
    }
    if let Some(job) = dav.next_network_job() {
        start(dav, Job::Network(job));
    }
}

extern "C" fn on_done<S: Host>(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(done) = msg.downcast_mut::<Option<Done<S::Entry>>>().and_then(|mut d| d.take()) else {
        return Update::DoNothing;
    };
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<S>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let now = now_unix();
    let mut landed = None;
    let dav = s.dav();
    if done.network {
        dav.network_busy = false;
    } else {
        dav.files_busy = false;
    }
    dav.model.read(done.accounts);
    for (account, waiting, refused) in done.waiting {
        let status = dav.model.status(&account);
        (status.waiting, status.refused) = (waiting, refused);
    }
    match done.outcome {
        Outcome::Loaded => {
            dav.ready = true;
            if !dav.keyrings.gate().is_open() {
                dav.model.pause();
            }
        }
        Outcome::Read => {}
        Outcome::Step { step, saved } => {
            dav.step_ended(&step, &saved, now);
            for (account, _, _) in &step.changes {
                if dav.model.accounts.iter().any(|a| a.id == *account) {
                    dav.model.status(account).changed_here(now);
                }
            }
            landed = Some((step.tag, saved));
        }
        Outcome::Asks { account, collection, waiting } => dav.model.unticking = Some((account, collection, waiting)),
        Outcome::Found { search, result } => {
            if let Some(form) = dav.model.form.as_mut() {
                form.searched(search, result);
                form.asked = Some(std::time::Instant::now());
            }
        }
        Outcome::Kept(result) => match result {
            Ok(id) => {
                // not one the person opened meanwhile
                dav.model.form.take_if(|form| form.found.is_some());
                dav.want_sync(&id, false, true);
            }
            Err(e) => {
                if let Some(form) = dav.model.form.as_mut() {
                    form.busy = false;
                    form.trouble = Some(match e {
                        AccountError::Twice => Trouble::Twice,
                        AccountError::Keyring(_) => Trouble::Keyring,
                        AccountError::Io(e) => Trouble::Disk(e.to_string()),
                        e => Trouble::Strange(e.to_string()),
                    });
                }
            }
        },
        Outcome::Synced { account, round } => dav.model.status(&account).ended(&round, now),
        Outcome::NotYet { account } => {
            let status = dav.model.status(&account);
            status.running = false;
            status.paused = true;
            status.next = None;
        }
        Outcome::Changed { account, problem } => {
            if !done.network {
                dav.landings += 1;
            }
            let gone = !dav.model.accounts.iter().any(|a| a.id == account);
            if gone {
                dav.model.removing = None;
            } else {
                let status = dav.model.status(&account);
                status.problem = problem;
                if status.problem.is_none() {
                    status.chosen_here(now);
                }
            }
        }
    }
    // First what became of the change: it may bring the next one, and then this reading is not the last word.
    if let Some((tag, saved)) = landed {
        s.landed(&mut info, &handle, tag, saved);
    }
    if let Some(entries) = done.entries {
        if s.dav().is_current(done.network, done.began) {
            s.show(entries);
        }
    }
    let dav = s.dav();
    let close = if done.network { None } else { dav.close_ended() };
    pump::<S>(&handle, dav, &mut info);
    if close == Some(true) {
        s.close(&mut info, &handle);
    }
    // the editor of AzCalendar is a window of its own, and shows the calendars too
    Update::RefreshDomAllWindows
}

extern "C" fn on_tick<S: Host>(mut app: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let handle = app.clone();
    if let Some(mut s) = app.downcast_mut::<S>() {
        let dav = s.dav();
        for id in dav.model.due(now_unix()) {
            dav.want_sync(&id, false, false);
        }
        pump::<S>(&handle, dav, &mut info.callback_info);
    }
    TimerCallbackReturn::continue_unchanged()
}

/// Reads the accounts and their entries and starts the clock: called once, when the app's window is there.
pub fn start<S: Host>(app: &RefAny, dav: &mut DavUi, info: &mut CallbackInfo) {
    dav.copy_title = t_args("azdav-copy-title", &[("title", "{title}".into())]);
    dav.files.push_back(FileJob::Load);
    pump::<S>(app, dav, info);
    let timer = Timer::create(app.clone(), on_tick::<S>, info.get_system_time_fn())
        .with_interval(Duration::System(SystemTimeDiff::from_millis(TICK_MS)));
    info.add_timer(TimerId::unique(), timer);
}

#[cfg(test)]
#[path = "jobs_test.rs"]
mod jobs_test;
