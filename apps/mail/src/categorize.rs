//! Putting the category into the message files of a folder, and changing it when the person says it is another.
//!
//! The category is a header of the message's own file (`categories.rs`: `X-Azlin-Category`). A message that arrives
//! has none: the first look decides ([`categories::resolve`]: the keyword the server holds, else the rules) and writes
//! the header into the file, so that the next look is the file's. A correction by the person writes the header again,
//! teaches the sender ([`categories::Learned`]) and says which keywords a server should have set and taken off.
//!
//! The index line of a message that was changed has its new size; nothing else of the store is touched. A message the
//! file of which cannot be read is left as it is.
//!
//! The list does not read a message's file to know its category: [`Cache`], a small file of the folder, says it by
//! UID. The pass fills it, a correction changes it, and a message that is gone leaves it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{
    account::{self, Account},
    categories::{self, Category, KeywordChange, Learned, Source},
    rules::Facts,
    store::{self, DriveFolder, FolderState, IndexEntry, MailStore},
    sync::{self, SyncError},
};

/// The file of the list cache, in the folder's own folder of the account's mail.
pub const CACHE_FILE: &str = "categories-cache.json";
const CACHE_FORMAT: &str = "azmail.categories-cache";
/// The most messages one correction changes: a longer selection is cut, and the person is told.
pub const MOST_PER_CORRECTION: usize = 500;

/// The category of each message of a folder, by UID.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cache {
    #[serde(default)]
    format: String,
    /// The folder's UIDVALIDITY when it was written: a folder the server renumbered starts again.
    #[serde(default)]
    uidvalidity: u32,
    #[serde(default)]
    pub of: BTreeMap<u32, Category>,
}

impl Cache {
    fn key(folder: &str) -> String {
        format!("{}/{CACHE_FILE}", store::folder_prefix(folder))
    }

    /// The folder's UIDVALIDITY as its state file says it; 0 when it has none.
    fn uidvalidity_of(store: &MailStore, folder: &str) -> u32 {
        store
            .get(&store::state_key(folder))
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .and_then(|text| FolderState::from_json(&text))
            .map_or(0, |state| state.uidvalidity)
    }

    /// The folder's cache. None, a file that cannot be used, or one of before the server renumbered the folder is an
    /// empty cache: the next pass fills it from the files.
    #[must_use]
    pub fn read(store: &MailStore, folder: &str) -> Cache {
        let uidvalidity = Cache::uidvalidity_of(store, folder);
        let found = store
            .get(&Cache::key(folder))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Cache>(&bytes).ok())
            .filter(|cache| cache.format == CACHE_FORMAT && cache.uidvalidity == uidvalidity);
        Cache {
            format: CACHE_FORMAT.to_string(),
            uidvalidity,
            of: found.map(|cache| cache.of).unwrap_or_default(),
        }
    }

    /// Writes the cache (whole or not at all).
    ///
    /// # Errors
    ///
    /// The file cannot be written.
    pub fn write(&self, store: &MailStore, folder: &str) -> Result<(), SyncError> {
        let bytes = serde_json::to_vec(self).map_err(|e| SyncError::Storage(e.to_string()))?;
        store.put(&Cache::key(folder), &bytes).map_err(storage)
    }
}

/// What a pass over a folder did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    /// Messages that got their header now, by UID, with the category.
    pub written: BTreeMap<u32, Category>,
    /// Messages that had one already.
    pub known: usize,
    /// Messages whose file could not be read or written, with why.
    pub failed: Vec<String>,
}

fn storage(e: std::io::Error) -> SyncError {
    SyncError::Storage(e.to_string())
}

/// Gives every message of `folder` that has no category header one: the keyword it carries, else the rules' verdict.
///
/// # Errors
///
/// The index cannot be read or written; a message that cannot be read or written is in [`Report::failed`].
pub fn categorize_folder(store: &MailStore, folder: &str, learned: &Learned) -> Result<Report, SyncError> {
    let mut index = sync::read_index(store, folder)?;
    let mut cache = Cache::read(store, folder);
    let mut report = Report::default();
    let mut changed = false;
    // A message that is gone leaves the cache.
    let cached = cache.of.len();
    cache.of.retain(|uid, _| index.contains_key(uid));
    let mut cache_changed = cache.of.len() != cached;
    for entry in index.values_mut() {
        if cache.of.contains_key(&entry.uid) {
            report.known += 1;
            continue;
        }
        let bytes = match store.get(&entry.path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                report.failed.push(format!("{}: {e}", entry.path));
                continue;
            }
        };
        if let Some(category) = categories::category_in(&bytes) {
            report.known += 1;
            cache.of.insert(entry.uid, category);
            cache_changed = true;
            continue;
        }
        let facts = Facts::of(entry, &bytes);
        let resolved = categories::resolve(&bytes, &entry.flags, &facts, learned);
        debug_assert_ne!(resolved.source, Source::Header, "a message without a header has no header source");
        let tagged = categories::with_category(&bytes, resolved.category);
        match store.put(&entry.path, &tagged) {
            Ok(()) => {
                entry.size = tagged.len() as u64;
                report.written.insert(entry.uid, resolved.category);
                cache.of.insert(entry.uid, resolved.category);
                changed = true;
                cache_changed = true;
            }
            Err(e) => report.failed.push(format!("{}: {e}", entry.path)),
        }
    }
    if changed {
        let lines: Vec<IndexEntry> = index.into_values().collect();
        store
            .put(&store::index_key(folder), store::index_to_jsonl(&lines).as_bytes())
            .map_err(storage)?;
    }
    if cache_changed {
        cache.write(store, folder)?;
    }
    Ok(report)
}

/// The person says the message `uid` of `folder` is in `category`: its header is written, the sender is taught, and
/// what to change on a server is returned (the keyword of the new category, and the old ones to take off).
///
/// # Errors
///
/// The message is not here, or its file or the index cannot be written.
pub fn set_category(
    store: &MailStore,
    folder: &str,
    uid: u32,
    category: Category,
    learned: &mut Learned,
) -> Result<KeywordChange, SyncError> {
    let mut index = sync::read_index(store, folder)?;
    let entry = index
        .get_mut(&uid)
        .ok_or_else(|| SyncError::Protocol(format!("there is no message {uid} in {folder}")))?;
    let bytes = store.get(&entry.path).map_err(storage)?;
    let old = categories::category_in(&bytes).or_else(|| Category::in_flags(&entry.flags));
    let tagged = categories::with_category(&bytes, category);
    store.put(&entry.path, &tagged).map_err(storage)?;
    entry.size = tagged.len() as u64;
    // The flags of the line follow: the old category's keyword goes, the new one comes.
    let change = categories::keyword_change(old, category);
    entry.flags.retain(|f| !change.remove.iter().any(|r| r.eq_ignore_ascii_case(f)));
    if let Some(add) = &change.add {
        if !entry.flags.iter().any(|f| f.eq_ignore_ascii_case(add)) {
            entry.flags.push(add.clone());
        }
    }
    if let Some(sender) = Facts::of(entry, &bytes).from.split_whitespace().next().filter(|s| !s.is_empty()) {
        learned.teach(sender, category);
    }
    let lines: Vec<IndexEntry> = index.into_values().collect();
    store
        .put(&store::index_key(folder), store::index_to_jsonl(&lines).as_bytes())
        .map_err(storage)?;
    let mut cache = Cache::read(store, folder);
    cache.of.insert(uid, category);
    cache.write(store, folder)?;
    Ok(change)
}

// ==== What the person decided ====

/// What the person decided about the senders' categories: no file is none. A file that cannot be used says why, and
/// nothing is changed until it is mended.
///
/// # Errors
///
/// The file cannot be read, or is no list of senders.
pub fn read_learned(root: &DriveFolder, account_id: &str) -> Result<Learned, String> {
    match MailStore::new(account::account_dir(root, account_id)).get(categories::FILE) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("not a list of senders ({e})")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Learned::default()),
        Err(e) => Err(e.to_string()),
    }
}

/// Writes the account's list of senders (whole or not at all).
///
/// # Errors
///
/// The file cannot be written.
pub fn write_learned(root: &DriveFolder, account_id: &str, learned: &Learned) -> Result<(), String> {
    let mut text = serde_json::to_string_pretty(learned).map_err(|e| e.to_string())?;
    text.push('\n');
    MailStore::new(account::account_dir(root, account_id))
        .put(categories::FILE, text.as_bytes())
        .map_err(|e| e.to_string())
}

/// What a correction did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Corrected {
    /// The messages that are in the new category now.
    pub done: Vec<u32>,
    /// Messages the selection had beyond [`MOST_PER_CORRECTION`]: they were left as they were.
    pub left_out: usize,
    /// Messages that could not be changed, with why.
    pub failed: Vec<String>,
}

/// The person puts the messages `uids` of `folder` of `account` in `category`: each message's header and line, the
/// senders' list (a sender whose mail is put in a category is that category's from now on) and the cache.
///
/// # Errors
///
/// The senders' list cannot be used or written: nothing is changed then, or what was changed is not taught.
pub fn correct(
    root: &DriveFolder,
    account: &Account,
    folder: &str,
    uids: &[u32],
    category: Category,
) -> Result<Corrected, String> {
    let mut learned = read_learned(root, &account.id)?;
    let store = MailStore::new(account::mail_root(root, account));
    let mut corrected = Corrected {
        done: Vec::new(),
        left_out: uids.len().saturating_sub(MOST_PER_CORRECTION),
        failed: Vec::new(),
    };
    for uid in uids.iter().take(MOST_PER_CORRECTION) {
        match set_category(&store, folder, *uid, category, &mut learned) {
            Ok(_) => corrected.done.push(*uid),
            Err(e) => corrected.failed.push(format!("{uid}: {e}")),
        }
    }
    write_learned(root, &account.id, &learned)?;
    Ok(corrected)
}

#[cfg(test)]
#[path = "categorize_test.rs"]
mod categorize_test;
