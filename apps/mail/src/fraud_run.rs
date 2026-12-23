//! What the look at a mail ([`crate::phish`]) has to know about the person, and the pass behind each Send/Receive that
//! remembers which bank accounts a sender used.
//!
//! All of it stays on this computer, in the account's own folder:
//!
//! | File | Written by | Holds |
//! |---|---|---|
//! | [`ANSWERS`] | the window | senders the person called honest, mails whose new bank account is right |
//! | [`MARKS`] | the pass | mails with a bank account that is new for their sender, how far each folder was read |
//! | [`crate::phish::iban::FILE`] | the pass | keyed fingerprints of senders and their accounts, no number and no address |
//!
//! The key of the fingerprints is in the keyring ([`key_name`]). The pass uses the keyring of work that runs by itself: it never
//! asks the person for anything, and does nothing when the keyring is not open.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use azul_storage::{keyring::KeyringStore, lock::LockDir};
use serde::{Deserialize, Serialize};

use crate::{
    account,
    folders::Role,
    phish::{
        self,
        iban::{self, Accounts, Key, Memory},
        Surroundings,
    },
    store::{DriveFolder, IndexEntry, MailStore},
    sync,
};

/// The person's answers, in an account's folder.
pub const ANSWERS: &str = "fraud-answers.json";
/// What the pass found, in an account's folder.
pub const MARKS: &str = "fraud-marks.json";
/// The folder of the locks in an account's folder, and how long a writer waits for another.
const LOCKS: &str = ".locks";
const LOCK_WAIT: Duration = Duration::from_secs(10);
/// The most marks that are kept.
const MOST: usize = 5_000;
/// The most mails one pass reads: the first one finds years of them.
const MOST_READ: usize = 2_000;
/// The most sent mails whose recipients are known to the look.
const MOST_SENT: usize = 3_000;
/// A mail that arrived longer ago than this is not marked, in seconds: whoever changed the bank last year has.
const NEW_FOR: i64 = 14 * 24 * 60 * 60;

/// What the person said.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answers {
    /// "This is not a fraud": senders, lower case.
    #[serde(default)]
    pub honest: BTreeSet<String>,
    /// "The account is right": mails by their own bytes ([`identity`]).
    #[serde(default)]
    pub right: BTreeSet<String>,
}

impl Answers {
    /// Reads what an account's file holds; nothing when there is none.
    ///
    /// # Errors
    ///
    /// The file is there and cannot be read.
    pub fn read(root: &DriveFolder, account_id: &str) -> Result<Answers, String> {
        read_file(&MailStore::new(account::account_dir(root, account_id)), ANSWERS)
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
        let _held = LockDir::new(folder.path().join(LOCKS)).lock_best_effort(ANSWERS, LOCK_WAIT).map_err(|e| e.to_string())?;
        let store = MailStore::new(folder);
        let mut answers: Answers = read_file(&store, ANSWERS)?;
        answers.add(answer);
        write_file(&store, ANSWERS, &answers)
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
    #[serde(default)]
    pub new_accounts: BTreeSet<String>,
    /// The highest number of a mail that was read, by folder.
    #[serde(default)]
    read_to: BTreeMap<String, u32>,
}

impl Marks {
    /// What an account's file holds; nothing when there is none or it cannot be read: a mark that is lost is found again.
    #[must_use]
    pub fn read(root: &DriveFolder, account_id: &str) -> Marks {
        read_file(&MailStore::new(account::account_dir(root, account_id)), MARKS).unwrap_or_default()
    }
}

fn read_file<T: Default + for<'a> Deserialize<'a>>(store: &MailStore, name: &str) -> Result<T, String> {
    match store.get(name) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("{name}: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(format!("{name}: {e}")),
    }
}

fn write_file<T: Serialize>(store: &MailStore, name: &str, value: &T) -> Result<(), String> {
    let text = serde_json::to_string(value).map_err(|e| e.to_string())?;
    store.put(name, text.as_bytes()).map_err(|e| format!("{name}: {e}"))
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

/// The pass behind a Send/Receive. `contacts` are the addresses of today's contacts, `None` when they were not read: then
/// nobody is forgotten.
///
/// # Errors
///
/// A list of mail cannot be read, or a file cannot be written.
pub fn after_sync(root: &DriveFolder, account_id: &str, store: &MailStore, contacts: Option<&[String]>, ring: &dyn KeyringStore, now: i64) -> Result<Passed, String> {
    let own = MailStore::new(account::account_dir(root, account_id));
    let marks_file = own.get(MARKS);
    let mut marks: Marks = marks_file.as_ref().ok().and_then(|bytes| serde_json::from_slice(bytes).ok()).unwrap_or_default();
    // a file that is there and broken is left alone, and nothing is compared with half a memory
    let mut memory = match own.get(iban::FILE) {
        Ok(bytes) => Memory::from_json(&bytes)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Memory::default(),
        Err(e) => return Err(e.to_string()),
    };
    // the first pass of all reads the history: there an old mail teaches, whatever it says. Later nothing a mail says about its
    // own age teaches a new account; that is the person's to say
    let is_first = memory.is_empty() && marks_file.is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
    let answers = Answers::read(root, account_id)?;
    let (mails, read_to) = new_mails(store, &marks.read_to)?;
    let mut found: Vec<Found> = mails
        .iter()
        .filter_map(|(_, entry)| {
            let bytes = store.get(&entry.path).ok()?;
            let (sender, accounts, says_new) = phish::accounts_of(&bytes);
            let received = phish::arrived(&bytes);
            let at = received.or_else(|| is_first.then(|| written(entry)).flatten());
            let is_old = at.is_some_and(|at| now - at >= NEW_FOR);
            (!sender.is_empty() && !accounts.is_empty()).then(|| Found { mail: identity(&bytes), sender, accounts, says_new, is_old, order: (received.is_none(), at.unwrap_or(i64::MAX)) })
        })
        .collect();
    // whose account came first says the server, not the date a mail gives itself
    found.sort_by_key(|found| found.order);
    let mut passed = Passed { read: mails.len(), marked: 0 };
    // the person's word on a mail that was marked before counts at the next pass, wherever the mail is by then
    let settled = marks.new_accounts.iter().any(|mail| answers.right.contains(mail));
    let before = (marks.clone(), memory.clone());
    if !found.is_empty() || settled || !memory.is_empty() {
        let Some(key) = key_of(ring, account_id)? else { return Ok(Passed::default()) };
        if settled {
            learn_settled(store, &answers, &mut marks, &mut memory, &key);
        }
        for Found { mail, sender, accounts, says_new, is_old, .. } in &found {
            let is_new = memory.look(&key, sender, accounts, *says_new) == Accounts::New && !answers.right.contains(mail);
            if !is_new || (is_first && *is_old) {
                memory.keep(&key, sender, accounts);
            } else if !is_old && marks.new_accounts.len() < MOST && marks.new_accounts.insert(mail.clone()) {
                passed.marked += 1;
            }
        }
        if let Some(contacts) = contacts {
            memory.follow_contacts(&key, contacts.iter().map(String::as_str));
        }
    }
    marks.read_to = read_to;
    if memory != before.1 {
        own.put(iban::FILE, memory.to_json().as_bytes()).map_err(|e| e.to_string())?;
    }
    if marks != before.0 {
        write_file(&own, MARKS, &marks)?;
    }
    Ok(passed)
}

/// Marks a mail as the pass does, for the sample mail of the scenes.
#[cfg(any(test, feature = "test-hooks"))]
pub(crate) fn mark_for_sample(root: &DriveFolder, account_id: &str, mail: &[u8]) -> Result<(), String> {
    let marks = Marks { new_accounts: BTreeSet::from([identity(mail)]), ..Marks::default() };
    write_file(&MailStore::new(account::account_dir(root, account_id)), MARKS, &marks)
}

/// The mails nobody read yet, the oldest first, and how far each folder is read then. Junk, Trash, Sent and Drafts teach nothing.
type Unread = (Vec<(String, IndexEntry)>, BTreeMap<String, u32>);

fn new_mails(store: &MailStore, read_to: &BTreeMap<String, u32>) -> Result<Unread, String> {
    let mut mails = Vec::new();
    let mut now_read = BTreeMap::new();
    for folder in store.folders().into_iter().filter(|folder| matches!(Role::of_key(folder), Role::Inbox | Role::Other | Role::Archive)) {
        let index = sync::read_index(store, &folder).map_err(|e| e.to_string())?;
        let from = read_to.get(&folder).copied().unwrap_or(0);
        // the server numbered the folder anew: from the start
        let highest = index.keys().next_back().copied().unwrap_or(0);
        let from = if highest < from { 0 } else { from };
        mails.extend(index.into_iter().filter(|(uid, _)| *uid > from).map(|(_, entry)| (folder.clone(), entry)));
        now_read.insert(folder, highest);
    }
    mails.sort_by(|a, b| a.1.date.cmp(&b.1.date));
    let start = mails.len().saturating_sub(MOST_READ);
    Ok((mails.split_off(start), now_read))
}

/// A mail that names a bank account.
struct Found {
    mail: String,
    sender: String,
    accounts: Vec<String>,
    /// Its text speaks of a new account.
    says_new: bool,
    /// It arrived more than [`NEW_FOR`] ago.
    is_old: bool,
    /// By arrival, those of which nobody knows it last.
    order: (bool, i64),
}

/// When a mail was written, by itself, in seconds since 1970.
fn written(entry: &IndexEntry) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(&entry.date).ok().map(|date| date.timestamp())
}

/// The accounts of mails the person called right go into the memory, and their marks go.
fn learn_settled(store: &MailStore, answers: &Answers, marks: &mut Marks, memory: &mut Memory, key: &Key) {
    let mut wanted: BTreeSet<String> = marks.new_accounts.intersection(&answers.right).cloned().collect();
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
                let (sender, accounts, _) = phish::accounts_of(&bytes);
                memory.keep(key, &sender, &accounts);
                marks.new_accounts.remove(&mail);
            }
        }
    }
}

/// The key of the fingerprints, made at the first use. `None` when the keyring is not open: nobody is asked for it.
fn key_of(ring: &dyn KeyringStore, account_id: &str) -> Result<Option<Key>, String> {
    let name = key_name(account_id);
    // two windows at once must not make two keys
    let Ok(_held) = ring.hold(&name) else { return Ok(None) };
    match ring.get(&name) {
        // a text that is no key: a new one, and with it a new memory of nobody
        Ok(Some(text)) if iban::key_from_text(&text).is_some() => Ok(iban::key_from_text(&text)),
        Ok(_) => {
            let key = iban::new_key()?;
            Ok(ring.set(&name, &iban::key_text(&key)).is_ok().then_some(key))
        }
        Err(_) => Ok(None),
    }
}

#[cfg(test)]
#[path = "fraud_run_test.rs"]
mod fraud_run_test;
