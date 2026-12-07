//! Putting the category into the message files of a folder, and changing it when the person says it is another.
//!
//! The category is a header of the message's own file (`categories.rs`: `X-Azlin-Category`). A message that arrives
//! has none: the first look decides ([`categories::resolve`]: the keyword the server holds, else the rules) and writes
//! the header into the file, so that the next look is the file's. A correction by the person writes the header again,
//! teaches the sender ([`categories::Learned`]) and says which keywords a server should have set and taken off.
//!
//! The index line of a message that was changed has its new size; nothing else of the store is touched. A message the
//! file of which cannot be read is left as it is.

use std::collections::BTreeMap;

use crate::{
    categories::{self, Category, KeywordChange, Learned, Source},
    rules::Facts,
    store::{self, IndexEntry, MailStore},
    sync::{self, SyncError},
};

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
    let mut report = Report::default();
    let mut changed = false;
    for entry in index.values_mut() {
        let bytes = match store.get(&entry.path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                report.failed.push(format!("{}: {e}", entry.path));
                continue;
            }
        };
        if categories::category_in(&bytes).is_some() {
            report.known += 1;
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
                changed = true;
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
    Ok(change)
}

#[cfg(test)]
#[path = "categorize_test.rs"]
mod categorize_test;
