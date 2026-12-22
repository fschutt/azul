//! The domains of the senders, looked at as mail arrives ([`crate::vouch`]).
//!
//! The pass runs behind every Send/Receive and looks at each new mail once. What it found stays in the line of the list
//! ([`crate::store::IndexEntry::vouch`]) and is never looked up later. The sender chooses the names that are looked up,
//! so a lookup must not say anything about the person: not that a mail was opened, and not that it was moved.
//! Therefore
//! - mail of the Junk folder is noted without a question; moved to the Inbox it stays what it was;
//! - a moved mail, which gets a new line in the list, is known again by its own bytes ([`Seen`]);
//! - a big mail that Send/Receive left in the drive is noted without a question too: it comes when it is opened.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{
    account,
    folders::Role,
    store::{self, DriveFolder, IndexEntry, MailStore},
    sync::{self, SyncError},
    vouch::{self, Txt, Vouch},
};

/// What was looked at in the last days, in an account's folder.
pub const FILE: &str = "sender-checks.json";
/// How old a mail may be to be looked at, in seconds: a domain changes its keys, and the first Send/Receive brings
/// years of mail.
const WINDOW: i64 = 3 * 24 * 60 * 60;
/// How long the look at a mail is remembered: longer than it could be asked for again.
const REMEMBERED: i64 = 8 * 24 * 60 * 60;
/// The most mails of a folder that one pass looks at, and the most that are remembered.
const MOST_PER_FOLDER: usize = 500;
const MOST_REMEMBERED: usize = 10_000;

/// The mails that were looked at, by their own bytes ([`vouch::identity`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    #[serde(default)]
    mails: BTreeMap<String, Look>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Look {
    /// When, in seconds since 1970.
    at: i64,
    vouch: Vouch,
}

impl Seen {
    /// Reads what an account's file holds; nothing when there is none or it cannot be read.
    #[must_use]
    pub fn read(store: &MailStore) -> Seen {
        store.get(FILE).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
    }

    /// Writes it.
    ///
    /// # Errors
    ///
    /// The file cannot be written.
    pub fn write(&self, store: &MailStore) -> std::io::Result<()> {
        store.put(FILE, serde_json::to_string(self).unwrap_or_default().as_bytes())
    }

    /// What is too old to be asked for again goes, and of too many the oldest.
    fn forget(&mut self, now: i64) {
        self.mails.retain(|_, look| (now - REMEMBERED..=now + REMEMBERED).contains(&look.at));
        if self.mails.len() > MOST_REMEMBERED {
            let mut times: Vec<i64> = self.mails.values().map(|look| look.at).collect();
            times.sort_unstable();
            let first = times[times.len() - MOST_REMEMBERED];
            self.mails.retain(|_, look| look.at >= first);
        }
    }
}

/// The pass for an account behind its Send/Receive.
///
/// # Errors
///
/// A list of mail or the file of what was looked at cannot be read or written.
pub fn after_sync(root: &DriveFolder, account: &account::Account, store: &MailStore, now: i64, dns: &mut dyn Txt) -> Result<usize, SyncError> {
    let own = MailStore::new(account::account_dir(root, &account.id));
    let mut seen = Seen::read(&own);
    let before = seen.clone();
    let server = if account.is_azlin() { "" } else { account.imap.host.as_str() };
    let looked = look(store, &mut seen, server, now, dns);
    if seen != before {
        seen.write(&own).map_err(|e| SyncError::Storage(e.to_string()))?;
    }
    let looked = looked?;
    // An Azlin account's local copy is written by one Thread at a time.
    let _cache = account.is_azlin().then(crate::azlin_sync::lock_cache);
    keep(store, &looked)
}

/// What the pass found about a mail.
struct Found {
    folder: String,
    uid: u32,
    path: String,
    vouch: Vouch,
    /// The sender for the list, when it was not certain without this result.
    from: String,
}

/// Looks at every mail that arrived in the last days and was not looked at yet.
fn look(store: &MailStore, seen: &mut Seen, host: &str, now: i64, dns: &mut dyn Txt) -> Result<Vec<Found>, SyncError> {
    seen.forget(now);
    let mut out = Vec::new();
    // A server's rules may put new mail into a folder of the person's own. Nobody asks about mail in Junk, Trash, Sent or
    // Drafts. The folders that ask come first: Gmail's All Mail has the mail of the Inbox once more.
    let asks = |folder: &String| matches!(Role::of_key(folder), Role::Inbox | Role::Other);
    let (first, then): (Vec<String>, Vec<String>) = store.folders().into_iter().partition(asks);
    for folder in first.into_iter().chain(then) {
        let asks = asks(&folder);
        let index = sync::read_index(store, &folder)?;
        // Every new mail is noted now, also when nobody is asked about it: what is left out today would be asked for some
        // other day, and that could be the day after it was opened.
        for (n, entry) in index.values().rev().filter(|entry| entry.vouch.is_none() && is_new(entry, now)).enumerate() {
            let found = match store.get(&entry.path) {
                Ok(bytes) => {
                    let id = vouch::identity(&bytes);
                    let found = match seen.mails.get(&id) {
                        Some(look) => look.vouch.clone(),
                        None if asks && n < MOST_PER_FOLDER && !is_ahead(entry, now) => vouch::check(&bytes, true, host, now, dns),
                        None => Vouch::Nothing,
                    };
                    seen.mails.entry(id).or_insert_with(|| Look { at: now, vouch: found.clone() });
                    let certain = entry.from.is_empty() && matches!(found, Vouch::Sent(_));
                    let from = if certain { crate::message::parse_view(&bytes).map(|view| view.settled(Some(&found)).from) } else { None };
                    (found, from.unwrap_or_default())
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Vouch::Nothing, String::new()),
                Err(_) => continue,
            };
            out.push(Found { folder: folder.clone(), uid: entry.uid, path: entry.path.clone(), vouch: found.0, from: found.1 });
        }
    }
    Ok(out)
}

/// Whether the mail is from the last days by its date, or from a day to come. The sender writes the date: a mail that was
/// passed over for it now would be asked for on that day.
fn is_new(entry: &IndexEntry, now: i64) -> bool {
    chrono::DateTime::parse_from_rfc3339(&entry.date).is_ok_and(|date| date.timestamp() >= now - WINDOW)
}

/// Whether the date is too far ahead to be true.
fn is_ahead(entry: &IndexEntry, now: i64) -> bool {
    chrono::DateTime::parse_from_rfc3339(&entry.date).is_ok_and(|date| date.timestamp() > now + WINDOW)
}

/// Writes the results into the lists, which are read again for it: the lookups took their time, and the person may have
/// moved mail meanwhile. Returns how many lines got one.
fn keep(store: &MailStore, looked: &[Found]) -> Result<usize, SyncError> {
    let mut kept = 0;
    let mut folders: Vec<&String> = looked.iter().map(|found| &found.folder).collect();
    folders.dedup();
    for folder in folders {
        let mut index = sync::read_index(store, folder)?;
        let before = kept;
        for found in looked.iter().filter(|found| found.folder == *folder) {
            if let Some(entry) = index.get_mut(&found.uid).filter(|entry| entry.path == found.path && entry.vouch.is_none()) {
                entry.vouch = Some(found.vouch.clone());
                if entry.from.is_empty() {
                    entry.from = found.from.clone();
                }
                kept += 1;
            }
        }
        if kept > before {
            let entries: Vec<IndexEntry> = index.into_values().collect();
            store
                .put(&store::index_key(folder), store::index_to_jsonl(&entries).as_bytes())
                .map_err(|e| SyncError::Storage(e.to_string()))?;
        }
    }
    Ok(kept)
}

#[cfg(test)]
#[path = "vouch_run_test.rs"]
mod vouch_run_test;
