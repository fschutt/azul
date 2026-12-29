//! What the look at a mail ([`crate::phish`]) has to know about the person, and the pass behind each Send/Receive that
//! remembers which bank accounts a sender used.
//!
//! All of it stays on this computer, in the account's own folder:
//!
//! | File | Written by | Holds |
//! |---|---|---|
//! | [`ANSWERS`] | the window | senders the person called honest, mails whose new bank account is right |
//! | [`MARKS`] | the pass | mails with a bank account that is new for their sender, which mails of each folder were read |
//! | [`crate::phish::iban::FILE`] | the pass | keyed fingerprints of senders and their accounts, no number and no address |
//!
//! A file that is there and cannot be used is left as it is, and the pass does nothing ([`crate::kept`]). An empty memory would
//! take the next account it meets for the sender's own. Marks that are lost come back: every mail is compared again.
//!
//! The key of the fingerprints is in the keyring ([`key_name`]). The pass uses the keyring of work that runs by itself: it never
//! asks the person for anything, and does nothing when the keyring is not open.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use azul_storage::{
    keyring::KeyringStore,
    lock::{HeldLock, LockDir, LockError},
};
use serde::{Deserialize, Serialize};

use crate::{
    account,
    folders::Role,
    kept::{self, Fault, Kept, Unusable},
    phish::{
        self,
        iban::{self, Accounts, Key, Memory, Named},
        Bank, Surroundings,
    },
    store::{self, DriveFolder, FolderState, IndexEntry, MailStore},
    sync,
};

/// The person's answers, in an account's folder.
pub const ANSWERS: &str = "fraud-answers.json";
/// What the pass found, in an account's folder.
pub const MARKS: &str = "fraud-marks.json";
/// The files without which no pass runs.
pub const FILES: [&str; 3] = [ANSWERS, MARKS, iban::FILE];
/// The folder of the locks in an account's folder, and how long a writer waits for another.
const LOCKS: &str = ".locks";
const LOCK_WAIT: Duration = Duration::from_secs(10);
/// How long a pass waits for the pass of another AzMail: that one reads the same mail.
const PASS_WAIT: Duration = Duration::from_secs(2);
/// The most marks that are kept.
const MOST: usize = 5_000;
/// The most mails one pass reads: the first one finds years of them.
const MOST_READ: usize = 2_000;
/// The most sent mails whose recipients are known to the look, and the most that are read for the person's own bank accounts.
const MOST_SENT: usize = 3_000;
const MOST_SENT_READ: usize = 300;
/// Mail of the time before the first pass that arrived longer ago than this teaches, in seconds: whoever changed the bank last
/// year has.
const NEW_FOR: i64 = 14 * 24 * 60 * 60;

/// What the person said.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answers {
    /// "Not Fraud": senders, lower case.
    pub honest: BTreeSet<String>,
    /// "Bank Account Is Correct": mails by their own bytes ([`identity`]).
    pub right: BTreeSet<String>,
}

impl kept::Contents for Answers {
    const FILE: &'static str = ANSWERS;
    const VERSION: u64 = 1;
}

impl Answers {
    /// Reads an account's file.
    pub fn read(root: &DriveFolder, account_id: &str) -> Kept<Answers> {
        kept::read(&MailStore::new(account::account_dir(root, account_id)))
    }

    /// Adds a sender or a mail.
    pub fn add(&mut self, answer: Answer) {
        let (list, text) = match answer {
            Answer::Honest(sender) => (&mut self.honest, sender),
            Answer::Right(mail) => (&mut self.right, mail),
        };
        if !text.is_empty() {
            list.insert(text);
        }
    }

    /// Adds one answer to an account's file: what it holds by now is read first, so nothing that another window or another
    /// AzMail wrote is lost.
    ///
    /// # Errors
    ///
    /// The file cannot be read (it is left as it is) or written, or somebody else holds it for longer than [`LOCK_WAIT`].
    pub fn save(root: &DriveFolder, account_id: &str, answer: Answer) -> Result<(), String> {
        let folder = account::account_dir(root, account_id);
        let _held = lock(&folder, ANSWERS, LOCK_WAIT).map_err(|e| e.to_string())?;
        let store = MailStore::new(folder);
        let mut answers: Answers = kept::read(&store).or_empty()?;
        answers.add(answer);
        Ok(kept::write(&store, &answers)?)
    }
}

/// One answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Honest(String),
    Right(String),
}

/// What the pass found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marks {
    /// Mails with a bank account that is new for their sender, by their own bytes.
    pub new_accounts: BTreeSet<String>,
    /// Mails whose new account need not be the sender's ([`Accounts::Beside`]).
    #[serde(default)]
    pub beside: BTreeSet<String>,
    /// When the very first pass ran, in seconds since 1970: of a folder that comes later, only what arrived before is old mail.
    /// `None`: not known, and then nothing in it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    first_pass: Option<i64>,
    #[serde(default)]
    folders: BTreeMap<String, Seen>,
}

/// What the pass knows of one folder.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Seen {
    /// The server's name for this numbering of its mail: under another one the numbers are other mails.
    numbering: u32,
    /// The highest number the server had given when the pass ran. What comes in below it later is older mail.
    up_to: u32,
    /// The numbers of the mails that were here, as the first and the last of each run. The highest one alone would not do: older
    /// mail comes in below, and what this computer files itself has numbers above all others.
    mails: Vec<(u32, u32)>,
    /// Those among them that were not looked at.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    not_looked: BTreeMap<u32, NotLooked>,
}

impl Seen {
    /// Of a folder with these mails, their numbers in order.
    fn of(state: &FolderState, mails: impl Iterator<Item = u32>) -> Seen {
        let mut seen = Seen { numbering: state.uidvalidity, up_to: state.last_uid, ..Seen::default() };
        for uid in mails {
            match seen.mails.last_mut() {
                Some((_, last)) if last.checked_add(1) == Some(uid) => *last = uid,
                Some(_) | None => seen.mails.push((uid, uid)),
            }
        }
        seen
    }

    fn had(&self, uid: u32) -> bool {
        let runs = self.mails.partition_point(|(first, _)| *first <= uid);
        runs > 0 && uid <= self.mails[runs - 1].1
    }
}

/// What a folder's state file says; that of no server when it cannot be read.
fn state_of(store: &MailStore, folder: &str) -> FolderState {
    let text = store.get(&store::state_key(folder)).ok().and_then(|bytes| String::from_utf8(bytes).ok());
    text.and_then(|text| FolderState::from_json(&text)).unwrap_or_default()
}

/// Why a mail was left out by the pass. The next one tries again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NotLooked {
    /// It is not on this computer, or the disk did not give it.
    NotHere,
    /// There were more new mails than one pass reads.
    TooMany,
    /// It was here at the very first pass, which did not get to it for one of these reasons.
    History,
    /// It was in a new folder ([`Age::OfANewFolder`]), and was left out for one of these reasons.
    NewFolder,
}

/// Whether the bank accounts of a mail were compared.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Looked {
    Yes,
    /// No pass has come to it.
    NotYet,
    LeftOut(NotLooked),
    /// The pass does not read this folder.
    OtherFolder,
}

impl kept::Contents for Marks {
    const FILE: &'static str = MARKS;
    const VERSION: u64 = 1;
}

impl Marks {
    /// Reads an account's file.
    pub fn read(root: &DriveFolder, account_id: &str) -> Kept<Marks> {
        kept::read(&MailStore::new(account::account_dir(root, account_id)))
    }

    /// Marks of a pass that read every mail of `folder`.
    #[cfg(any(test, feature = "test-hooks"))]
    pub(crate) fn of_a_read_folder(store: &MailStore, folder: &str) -> Marks {
        let seen = Seen { mails: vec![(0, u32::MAX)], ..Seen::of(&state_of(store, folder), std::iter::empty()) };
        Marks { folders: BTreeMap::from([(folder.to_string(), seen)]), ..Marks::default() }
    }

    /// Whether the pass compared the mail `uid` of `folder` of the account whose mail is in `store`.
    pub fn looked(&self, store: &MailStore, folder: &str, uid: u32) -> Looked {
        if !is_read(folder) {
            return Looked::OtherFolder;
        }
        let seen = self.folders.get(folder).filter(|seen| seen.had(uid));
        match seen.filter(|seen| seen.numbering == state_of(store, folder).uidvalidity) {
            Some(seen) => seen.not_looked.get(&uid).map_or(Looked::Yes, |why| Looked::LeftOut(*why)),
            None => Looked::NotYet,
        }
    }
}

/// A mail by its own bytes: the same after it was moved.
#[must_use]
pub fn identity(bytes: &[u8]) -> String {
    crate::vouch::identity(bytes)
}

/// The keyring's name of the key of an account's fingerprints.
#[must_use]
pub fn key_name(account_id: &str) -> String {
    let password = account::keyring_key(account_id);
    format!("{}/bank-accounts", password.strip_suffix("/imap").unwrap_or(&password))
}

/// Who the person knows: their contacts, and whom they wrote to (the newest mails of Sent), beside the listed companies.
#[must_use]
pub fn surroundings(store: &MailStore, own: &[String], contacts: &[(String, String)], answers: &Answers) -> Surroundings {
    let mut around = Surroundings::new();
    for address in own {
        around.add_own(address);
    }
    for (name, address) in contacts {
        around.add_person(name, address);
    }
    for folder in store.folders().into_iter().filter(|folder| Role::of_key(folder) == Role::Sent) {
        let Ok(index) = sync::read_index(store, &folder) else { continue };
        for entry in index.values().rev().take(MOST_SENT) {
            for line in azul_pim::mail_address::split_address_line(&entry.to) {
                let to = azul_pim::mail_address::parse_mailbox(&line);
                around.add_person(&to.name, &to.address);
            }
        }
    }
    around.honest.clone_from(&answers.honest);
    around
}

/// What the pass did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Passed {
    pub read: usize,
    pub marked: usize,
}

/// How the pass behind a Send/Receive ended.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pass {
    Done(Passed),
    /// No mail was compared, nothing is written, and the next pass reads the same mail.
    NotRun(NotRun),
}

/// Why no mail was compared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotRun {
    /// The keyring did not give the key without asking the person: why.
    KeyringClosed(String),
    /// Accounts are remembered, and the key they were written with is not in the keyring. A new key would know none of them.
    KeyLost,
    /// Another AzMail compares the mail of this account now.
    Another,
    /// A list of mail cannot be read, one of the files is there and cannot be used, or one cannot be written: the sentence.
    Failed(String),
}

impl std::fmt::Display for NotRun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotRun::KeyringClosed(why) => write!(f, "the keyring did not give the key: {why}"),
            NotRun::Another => f.write_str("another AzMail looks at the mail of this account"),
            NotRun::KeyLost => f.write_str("the key of the known accounts is not in the keyring"),
            NotRun::Failed(why) => f.write_str(why),
        }
    }
}

/// How putting the list of known accounts aside ended.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Aside {
    /// The next pass makes a new one out of all the mail that is here, as the very first one did.
    Done,
    Failed(String),
}

/// Whether what stands in a file is of no use to anybody: not that of a newer AzMail, and not one the disk may give the next time.
#[must_use]
pub fn is_broken(why: &Unusable) -> bool {
    match why {
        Unusable::CannotBeRead { fault: Fault::NotJson(_) | Fault::NoVersion | Fault::Older(_) | Fault::Contents(_), .. } => true,
        Unusable::CannotBeRead { fault: Fault::Disk(_), .. } | Unusable::Newer { .. } => false,
    }
}

/// The person starts a new list. The old files keep their contents under a name with the time in it. The marks that can be read
/// stay: what is not answered yet is not the past.
pub fn put_aside(root: &DriveFolder, account_id: &str, now: i64) -> Aside {
    let folder = account::account_dir(root, account_id);
    // a pass that runs now would write the old list back
    let _held = match lock(&folder, MARKS, LOCK_WAIT) {
        Ok(held) => held,
        Err(why) => return Aside::Failed(why.to_string()),
    };
    match aside(&MailStore::new(folder), now) {
        Ok(()) => Aside::Done,
        Err(why) => Aside::Failed(why),
    }
}

/// Holds the lock `name` of an account's folder, for the windows of this AzMail and for other AzMails.
fn lock(folder: &DriveFolder, name: &str, wait: Duration) -> Result<HeldLock, LockError> {
    LockDir::new(folder.path().join(LOCKS)).lock_best_effort(name, wait)
}

fn aside(own: &MailStore, now: i64) -> Result<(), String> {
    let away = |file: &str| match own.move_object(file, &format!("{file}.old-{now}")) {
        Err(why) if why.kind() != std::io::ErrorKind::NotFound => Err(format!("{file}: {why}")),
        Ok(()) | Err(_) => Ok(()),
    };
    // the marks first: while they say what was read, nothing is read again, whatever happens to the list
    match kept::read::<Marks>(own) {
        Kept::NotThereYet => {}
        Kept::Read(marks) => kept::write(own, &Marks { first_pass: None, folders: BTreeMap::new(), ..marks })?,
        Kept::Unusable(why) if is_broken(&why) => away(MARKS)?,
        Kept::Unusable(why) => return Err(why.to_string()),
    }
    match kept::read::<Answers>(own) {
        Kept::Unusable(why) if is_broken(&why) => away(ANSWERS)?,
        Kept::NotThereYet | Kept::Read(_) | Kept::Unusable(_) => {}
    }
    match kept::read::<Memory>(own) {
        Kept::Unusable(why) if !is_broken(&why) => Err(why.to_string()),
        Kept::NotThereYet | Kept::Read(_) | Kept::Unusable(_) => away(iban::FILE),
    }
}

/// What a pass that ends early says of itself.
impl From<String> for NotRun {
    fn from(why: String) -> NotRun {
        NotRun::Failed(why)
    }
}

impl From<kept::Unusable> for NotRun {
    fn from(why: kept::Unusable) -> NotRun {
        NotRun::Failed(why.to_string())
    }
}

impl From<kept::NotWritten> for NotRun {
    fn from(why: kept::NotWritten) -> NotRun {
        NotRun::Failed(why.to_string())
    }
}

/// The pass behind a Send/Receive. `contacts` are the addresses of today's contacts, `None` when they were not read: then
/// nobody is forgotten.
pub fn after_sync(root: &DriveFolder, account_id: &str, store: &MailStore, contacts: Option<&[String]>, ring: &dyn KeyringStore, now: i64) -> Pass {
    match pass(root, account_id, store, contacts, ring, now) {
        Ok(passed) => Pass::Done(passed),
        Err(why) => Pass::NotRun(why),
    }
}

fn pass(root: &DriveFolder, account_id: &str, store: &MailStore, contacts: Option<&[String]>, ring: &dyn KeyringStore, now: i64) -> Result<Passed, NotRun> {
    let folder = account::account_dir(root, account_id);
    // from the reading of the list to its writing: two passes at once would each write what it learned over that of the other
    let _held = lock(&folder, MARKS, PASS_WAIT).map_err(|why| if why.is_busy() { NotRun::Another } else { NotRun::Failed(why.to_string()) })?;
    let own = MailStore::new(folder);
    let mut marks = Marks::read(root, account_id).or_empty()?;
    let mut memory: Memory = kept::read(&own).or_empty()?;
    let answers = Answers::read(root, account_id).or_empty()?;
    // marks that are lost while accounts are remembered: nothing says any more which mail is of the time before
    let is_lost = marks.folders.is_empty() && !memory.is_empty();
    let (mails, mut folders) = new_mails(store, &marks, is_lost)?;
    if marks.folders.is_empty() && !folders.is_empty() {
        marks.first_pass = (!is_lost).then_some(now);
    }
    let mut leave_out = |at: &Place, why: NotLooked| {
        let why = match at.age {
            Age::New => why,
            Age::Before => NotLooked::History,
            Age::OfANewFolder => NotLooked::NewFolder,
        };
        if let Some(seen) = folders.get_mut(&at.folder) {
            seen.not_looked.insert(at.uid, why);
        }
    };
    let mut read = 0;
    // there is more mail of the time before than one pass reads
    let mut has_more_history = false;
    let mut found: Vec<Found> = Vec::new();
    // the newest first: there can be more than one pass reads
    for Unread { at, entry } in mails.into_iter().rev() {
        if read == MOST_READ {
            has_more_history |= at.age != Age::New;
            leave_out(&at, NotLooked::TooMany);
            continue;
        }
        let Ok(bytes) = store.get(&entry.path) else {
            leave_out(&at, NotLooked::NotHere);
            continue;
        };
        read += 1;
        let Bank { sender, named } = phish::bank_of(&bytes);
        // the window says itself of a mail without a sender that nothing is compared
        if sender.is_empty() || named.is_empty() {
            continue;
        }
        let mail = identity(&bytes);
        let received = phish::arrived(&bytes);
        let is_history = match at.age {
            Age::New => false,
            Age::Before => true,
            // moved there out of Junk, it was never compared
            Age::OfANewFolder => received.is_some_and(|came| marks.first_pass.is_some_and(|first| came < first)),
        };
        let came = received.or_else(|| is_history.then(|| written(&entry)).flatten());
        // in the mail of the time before an old one teaches, whatever it says: but not one that waits for the person's word.
        // Later nothing a mail says about its own age teaches a new account; that is the person's to say
        let waits = marks.new_accounts.contains(&mail) || marks.beside.contains(&mail);
        let teaches = is_history && !waits && came.is_some_and(|came| now - came >= NEW_FOR);
        found.push(Found { at, mail, sender, named, teaches, order: (received.is_none(), came.unwrap_or(i64::MAX)) });
    }
    found.reverse();
    // whose account came first says the server, not the date a mail gives itself
    found.sort_by_key(|found| found.order);
    let mut passed = Passed { read, marked: 0 };
    // the person's word on a mail that was marked before counts at the next pass, wherever the mail is by then
    let settled = marks.new_accounts.iter().chain(&marks.beside).any(|mail| answers.right.contains(mail));
    let before = (marks.clone(), memory.clone());
    if !found.is_empty() || settled || !memory.is_empty() {
        let key = key_of(ring, account_id, &memory)?;
        if settled {
            learn_settled(store, &answers, &mut marks, &mut memory, &key);
        }
        // made when a mail needs it: what the person wrote themself, and a sender quotes
        let mut own_numbers: Option<BTreeSet<String>> = None;
        for Found { at, mail, sender, mut named, teaches, .. } in found {
            let mut accounts = memory.look(&key, &sender, &named);
            if matches!(accounts, Accounts::Beside | Accounts::New) && !named.quoted.is_empty() {
                let sent = own_numbers.get_or_insert_with(|| numbers_sent(store));
                named.quoted.retain(|number| !sent.contains(number));
                accounts = memory.look(&key, &sender, &named);
            }
            match accounts {
                Accounts::Nothing | Accounts::Known => {}
                // the list is new, and nobody has answered: the account of this mail is not the sender's first one
                Accounts::First if marks.new_accounts.contains(&mail) || marks.beside.contains(&mail) => {
                    memory.await_word(&key, &sender);
                }
                // the older mail may know another one
                Accounts::First if has_more_history && !teaches => leave_out(&at, NotLooked::TooMany),
                Accounts::First => match memory.room_for(&key, &sender) {
                    iban::Room::Free => {
                        memory.keep(&key, &sender, &named.shown);
                        memory.keep_beside(&key, &sender, &named);
                    }
                    // nothing is remembered, so the next one would be a first one again: the mail says that nothing was compared
                    iban::Room::Full => leave_out(&at, NotLooked::TooMany),
                },
                Accounts::Beside | Accounts::New if teaches => {
                    memory.keep(&key, &sender, &named.shown);
                    memory.keep_beside(&key, &sender, &named);
                }
                Accounts::Beside | Accounts::New if answers.right.contains(&mail) => {
                    keep_answered(&mut memory, &key, &sender, &named);
                }
                // neither is kept: a later mail that names only the new one is marked
                Accounts::Beside if marks.new_accounts.contains(&mail) || marks.beside.contains(&mail) => {}
                Accounts::New if marks.new_accounts.contains(&mail) => {}
                // no room for a mark: the mail says that nothing was compared
                Accounts::Beside if marks.beside.len() >= MOST => leave_out(&at, NotLooked::TooMany),
                Accounts::New if marks.new_accounts.len() >= MOST => leave_out(&at, NotLooked::TooMany),
                Accounts::Beside => {
                    memory.await_word(&key, &sender);
                    marks.beside.insert(mail);
                }
                Accounts::New => {
                    memory.await_word(&key, &sender);
                    marks.beside.remove(&mail);
                    marks.new_accounts.insert(mail);
                    passed.marked += 1;
                }
            }
        }
        if let Some(contacts) = contacts {
            memory.follow_contacts(&key, contacts.iter().map(String::as_str));
        }
    }
    marks.folders = folders;
    if memory != before.1 {
        kept::write(&own, &memory)?;
    }
    if marks != before.0 {
        kept::write(&own, &marks)?;
    }
    Ok(passed)
}

/// Keeps the accounts of a mail that the person called right: their word is about those that they can see. One that is hidden
/// in it does not ask again, and stays new where it is shown.
fn keep_answered(memory: &mut Memory, key: &iban::Key, sender: &str, named: &Named) {
    let seen: Vec<String> = named.shown.iter().chain(&named.quoted).cloned().collect();
    memory.keep(key, sender, &seen);
    memory.keep_beside(key, sender, named);
}

/// The bank accounts in the newest mails that the person sent.
fn numbers_sent(store: &MailStore) -> BTreeSet<String> {
    let mut numbers = BTreeSet::new();
    for folder in store.folders().into_iter().filter(|folder| Role::of_key(folder) == Role::Sent) {
        let Ok(index) = sync::read_index(store, &folder) else { continue };
        for entry in index.values().rev().take(MOST_SENT_READ) {
            let Ok(bytes) = store.get(&entry.path) else { continue };
            numbers.extend(phish::bank_of(&bytes).named.shown);
        }
    }
    numbers
}

/// Marks a mail as the pass does, for the sample mail of the scenes. `store` has the account's mail.
#[cfg(any(test, feature = "test-hooks"))]
pub(crate) fn mark_for_sample(root: &DriveFolder, account_id: &str, store: &MailStore, mail: &[u8]) -> Result<(), String> {
    let marks = Marks { new_accounts: BTreeSet::from([identity(mail)]), ..Marks::of_a_read_folder(store, "inbox") };
    Ok(kept::write(&MailStore::new(account::account_dir(root, account_id)), &marks)?)
}

/// Where a mail is.
struct Place {
    folder: String,
    uid: u32,
    age: Age,
}

/// Of which time a mail is that no pass read yet.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Age {
    /// It came in after the last pass.
    New,
    /// It is of the time before the first pass, or came into its folder later as older mail.
    Before,
    /// No pass has read its folder: when it arrived says which time it is of.
    OfANewFolder,
}

/// A mail that no pass read yet.
struct Unread {
    at: Place,
    entry: IndexEntry,
}

/// Whether the pass reads the mail of a folder. Junk, Trash, Sent and Drafts teach nothing.
fn is_read(folder: &str) -> bool {
    match Role::of_key(folder) {
        Role::Inbox | Role::Other | Role::Archive => true,
        Role::Sent | Role::Drafts | Role::Spam | Role::Trash | Role::All | Role::Flagged => false,
    }
}

/// The mails nobody read yet, the oldest first, and what is here of each folder. `is_lost`: accounts are remembered, and nothing
/// says which mail they are from.
fn new_mails(store: &MailStore, marks: &Marks, is_lost: bool) -> Result<(Vec<Unread>, BTreeMap<String, Seen>), String> {
    let mut mails: Vec<Unread> = Vec::new();
    let mut folders = BTreeMap::new();
    for folder in store.folders().into_iter().filter(|folder| is_read(folder)) {
        let index = sync::read_index(store, &folder).map_err(|e| e.to_string())?;
        let state = state_of(store, &folder);
        let before = marks.folders.get(&folder);
        // the server numbered the folder anew: every mail again, and none of them is of the time before
        let known = before.filter(|before| before.numbering == state.uidvalidity);
        folders.insert(folder.clone(), Seen::of(&state, index.keys().copied()));
        for (uid, entry) in index {
            let age = match known {
                None if is_lost || before.is_some() => Age::New,
                None if marks.folders.is_empty() => Age::Before,
                None => Age::OfANewFolder,
                Some(known) => match known.not_looked.get(&uid) {
                    Some(NotLooked::History) => Age::Before,
                    Some(NotLooked::NewFolder) => Age::OfANewFolder,
                    Some(NotLooked::NotHere | NotLooked::TooMany) => Age::New,
                    None if known.had(uid) => continue,
                    None if uid <= known.up_to => Age::Before,
                    None => Age::New,
                },
            };
            mails.push(Unread { at: Place { folder: folder.clone(), uid, age }, entry });
        }
    }
    mails.sort_by(|a, b| a.entry.date.cmp(&b.entry.date));
    Ok((mails, folders))
}

/// A mail that names a bank account.
struct Found {
    at: Place,
    mail: String,
    sender: String,
    named: Named,
    /// Its account counts as known, whatever was known before: old mail of the time before the first pass.
    teaches: bool,
    /// By arrival, those of which nobody knows it last.
    order: (bool, i64),
}

/// When a mail was written, by itself, in seconds since 1970.
fn written(entry: &IndexEntry) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(&entry.date).ok().map(|date| date.timestamp())
}

/// The accounts of mails the person called right go into the memory, and their marks go. Also the mark of a mail that is not
/// found: it is deleted, or turns up again and is read then with its answer.
fn learn_settled(store: &MailStore, answers: &Answers, marks: &mut Marks, memory: &mut Memory, key: &Key) {
    let marked = marks.new_accounts.iter().chain(&marks.beside);
    let mut wanted: BTreeSet<String> = marked.filter(|mail| answers.right.contains(*mail)).cloned().collect();
    marks.new_accounts.retain(|mail| !wanted.contains(mail));
    marks.beside.retain(|mail| !wanted.contains(mail));
    for folder in store.folders() {
        if wanted.is_empty() {
            return;
        }
        let Ok(index) = sync::read_index(store, &folder) else { continue };
        // the answer is given to a mail that came in the last weeks
        for entry in index.values().rev().take(MOST_READ) {
            let Ok(bytes) = store.get(&entry.path) else { continue };
            let mail = identity(&bytes);
            if wanted.remove(&mail) {
                let Bank { sender, named } = phish::bank_of(&bytes);
                keep_answered(memory, key, &sender, &named);
            }
        }
    }
}

/// The key of the fingerprints, made at the first use. Nobody is asked for it. A new one is made only while nothing is
/// remembered: it would know nobody, and take the next account of each sender for their first.
fn key_of(ring: &dyn KeyringStore, account_id: &str, memory: &Memory) -> Result<Key, NotRun> {
    let name = key_name(account_id);
    let closed = |e: azul_storage::keyring::KeyringError| NotRun::KeyringClosed(e.to_string());
    // two windows at once must not make two keys
    let _held = ring.hold(&name).map_err(closed)?;
    if let Some(key) = ring.get(&name).map_err(closed)?.as_deref().and_then(iban::key_from_text) {
        return Ok(key);
    }
    if !memory.is_empty() {
        return Err(NotRun::KeyLost);
    }
    let key = iban::new_key()?;
    ring.set(&name, &iban::key_text(&key)).map_err(closed)?;
    Ok(key)
}

#[cfg(test)]
#[path = "fraud_run_test.rs"]
mod fraud_run_test;
