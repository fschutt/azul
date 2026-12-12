//! Searching the mail kept here: `search(store, query, scope, options)`. The shared search bar calls it for
//! "this folder" and "all folders"; the words are the PIM apps' rule (every word, any case, diacritics
//! folded: `azul_pim::search`).
//!
//! The list's own filter looks at the sender, the recipients and the subject of the index lines. This looks
//! there first and, when asked, in the text of the messages too: the files are read one by one (a folder of
//! 5000 messages is some seconds, so a caller runs it on a thread and passes `cancelled`). A folder that is
//! not fully here (its first Send/Receive left older mail on the server: `FolderState::not_downloaded`) is
//! searched on the server for the rest: see [`needs_the_server`].

use azul_pim::search::{fold, Query};

use crate::{
    message,
    store::{self, FolderState, IndexEntry, MailStore},
};

/// Where to look.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    /// One folder, by its key (`inbox`, `Work.Projects`).
    Folder(String),
    /// Every synced folder of the account.
    AllFolders,
}

/// A message that matched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub folder: String,
    pub uid: u32,
}

/// How to look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// Look in the text of the messages too, not only in sender, recipients and subject.
    pub body: bool,
    /// Stop after this many hits (the newest folders' first).
    pub max_hits: usize,
    /// Do not read a message file bigger than this (a message with a big attachment: its text is in the
    /// first part; the rest is not text).
    pub max_file_bytes: usize,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            body: true,
            max_hits: 1000,
            max_file_bytes: 8 * 1024 * 1024,
        }
    }
}

/// The folders of `scope` that exist here.
fn folders_of(store: &MailStore, scope: &Scope) -> Vec<String> {
    match scope {
        Scope::Folder(key) => vec![key.clone()],
        Scope::AllFolders => store.folders(),
    }
}

fn index_of(store: &MailStore, folder: &str) -> Vec<IndexEntry> {
    store
        .get(&store::index_key(folder))
        .map(|bytes| store::index_from_jsonl(&String::from_utf8_lossy(&bytes)))
        .unwrap_or_default()
}

/// The messages of `scope` that match `query`, folder by folder in the order of `scope`, the lines of a folder
/// in the order of its index. An empty query matches nothing here (the list shows everything for it itself).
/// `cancelled` is asked between two messages: `true` ends the search with the hits so far.
pub fn search(
    store: &MailStore,
    query: &str,
    scope: &Scope,
    options: &Options,
    cancelled: &mut dyn FnMut() -> bool,
) -> Vec<Hit> {
    let query = Query::parse(query);
    let mut hits = Vec::new();
    if query.is_empty() {
        return hits;
    }
    for folder in folders_of(store, scope) {
        for entry in index_of(store, &folder) {
            if hits.len() >= options.max_hits || cancelled() {
                return hits;
            }
            let header = format!("{} {} {}", entry.from, entry.to, entry.subject);
            let found = query.matches(&header)
                || (options.body && body_matches(store, &entry, &query, options.max_file_bytes));
            if found {
                hits.push(Hit {
                    folder: folder.clone(),
                    uid: entry.uid,
                });
            }
        }
    }
    hits
}

/// Whether the text of the message of `entry` has every word of `query` (the header's words and the text's
/// together: "garden saturday" finds the message that has "garden" in its subject and "saturday" in its text).
fn body_matches(store: &MailStore, entry: &IndexEntry, query: &Query, max_bytes: usize) -> bool {
    if store.size_of(&entry.path).is_none_or(|len| len > max_bytes as u64) {
        return false;
    }
    let Ok(bytes) = store.get(&entry.path) else {
        return false;
    };
    let Some(view) = message::parse_view(&bytes) else {
        return false;
    };
    let whole = fold(&format!(
        "{} {} {} {} {}",
        entry.from, entry.to, entry.subject, view.cc, view.text
    ));
    query.matches_folded(&whole)
}

/// Whether the folder `folder` has mail the search here cannot see: its first Send/Receive left older mail
/// on the server. The search then goes to the server for the folder (`UID SEARCH TEXT`), and the hits are
/// the ones here and the ones there that are not here.
#[must_use]
pub fn needs_the_server(store: &MailStore, folder: &str) -> bool {
    store
        .get(&store::state_key(folder))
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .and_then(|text| FolderState::from_json(&text))
        .is_some_and(|state| state.not_downloaded > 0)
}

#[cfg(test)]
#[path = "search_test.rs"]
mod search_test;
