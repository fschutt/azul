//! Moving a mailbox to a new account: the mail of an old account's server is copied into the new account's, folder
//! by folder, like `imapsync` does it - and, unlike a person's drag and drop, it can be stopped and started again.
//!
//! Two sources speak: [`MailSource`] of the old account reads (IMAP or JMAP), [`MailSource`] of the new one files
//! (`append`). A message is the same message when its Message-ID is the same (without one: sender, date, subject
//! and size), and a folder gets it once: what the new folder has already, and what a run before copied, is not
//! copied again. The journal says what was copied, in a file of the new account's folder, and is written after every
//! batch, so a run that stops anywhere is picked up by the next one.
//!
//! The folders are matched by their task (Inbox, Sent, Drafts, Trash, Junk, Archive) first and by their names
//! otherwise; a folder the new account lacks is made. Flags and dates go along (`\Seen`, `\Flagged`, the date of
//! arrival). The old account keeps its mail: nothing is deleted there.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    folders::{self, LocalMailbox, Role},
    message,
    store::MailStore,
    sync::{MailSource, SyncError},
};

/// How a person moves to a new account. The default is [`Method::Pull`]; the others are behind the settings
/// (`migration_method`) and are marked beta where they are not finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Method {
    /// While the person is signed in to the old account, AzMail reads its mail and files it in the new account: no
    /// registration, nothing to set up at the old provider ([`copy_all`]).
    #[default]
    Pull,
    /// The same copy as one run over both servers' IMAP, without waiting for the person to be signed in at both ends.
    ImapCopy,
    /// A forwarding rule at Gmail, made through the Gmail API (needs a registered app).
    GmailForwarding,
    /// A forwarding rule at Outlook.com or Microsoft 365, made through Microsoft Graph (needs a registered app).
    GraphForwarding,
    /// The person sets forwarding at the old provider by hand: a link to the page, and the confirmation mail read.
    ManualForwarding,
}

impl Method {
    /// Every method, in the order the settings list them.
    pub const ALL: [Method; 5] = [
        Method::Pull,
        Method::ImapCopy,
        Method::GmailForwarding,
        Method::GraphForwarding,
        Method::ManualForwarding,
    ];

    /// The word of the setting.
    pub fn word(self) -> &'static str {
        match self {
            Method::Pull => "pull",
            Method::ImapCopy => "imap-copy",
            Method::GmailForwarding => "gmail-forwarding",
            Method::GraphForwarding => "graph-forwarding",
            Method::ManualForwarding => "manual-forwarding",
        }
    }

    /// The method a setting names; `None` for any other word (the default applies then).
    pub fn of_word(word: &str) -> Option<Method> {
        Method::ALL.into_iter().find(|m| m.word() == word.trim())
    }

    /// Whether the settings page says "beta" next to it: what is not finished. Pull and the IMAP copy are the engine
    /// of [`copy_all`]; the forwarding methods are built to the providers' documented shapes and not tried against a
    /// real account.
    pub fn beta(self) -> bool {
        true
    }

    /// The provider whose registered app the method needs, when it needs one.
    pub fn needs_app(self) -> Option<Provider> {
        match self {
            Method::GmailForwarding => Some(Provider::Google),
            Method::GraphForwarding => Some(Provider::Microsoft),
            _ => None,
        }
    }
}

/// A provider that has an OAuth app of ours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    Google,
    Microsoft,
}

/// The app IDs the person pasted into the settings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppIds {
    pub google: Option<String>,
    pub microsoft: Option<String>,
}

/// The OAuth app ID for `provider`: the workspace app's (it holds them centrally; `workspace` asks it), else the one
/// the person pasted, else none - and the method that needs it says what is missing. The interface is this one
/// function, so that it can move to the workspace app.
pub fn app_id(provider: Provider, workspace: &dyn Fn(Provider) -> Option<String>, pasted: &AppIds) -> Option<String> {
    let non_empty = |id: Option<String>| id.map(|id| id.trim().to_string()).filter(|id| !id.is_empty());
    non_empty(workspace(provider)).or_else(|| match provider {
        Provider::Google => non_empty(pasted.google.clone()),
        Provider::Microsoft => non_empty(pasted.microsoft.clone()),
    })
}

/// The journal's file in the new account's mail folder.
pub const JOURNAL_FILE: &str = "migration.json";
const JOURNAL_FORMAT: &str = "azmail.migration";
/// How many messages are read and filed together.
const BATCH: usize = 25;
/// Bytes of a batch's bodies at most (a message bigger than this goes alone).
const BATCH_BYTES: u64 = 16 << 20;

/// What was copied: by the key of the message, for each folder of the new account.
#[derive(Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Journal {
    #[serde(default)]
    format: String,
    #[serde(default)]
    pub done: BTreeMap<String, BTreeSet<String>>,
}

impl Journal {
    /// The journal in `store`; an empty one when there is none. A file that cannot be read is an error: the copy would
    /// be made again from the start, and a second copy of every message is not what a migration is.
    ///
    /// # Errors
    ///
    /// The file cannot be read.
    pub fn read(store: &MailStore) -> Result<Journal, SyncError> {
        match store.get(JOURNAL_FILE) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| {
                SyncError::Storage(format!("{JOURNAL_FILE} cannot be read ({e}); it is left as it is"))
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Journal::default()),
            Err(e) => Err(SyncError::Storage(e.to_string())),
        }
    }

    fn write(&mut self, store: &MailStore) -> Result<(), SyncError> {
        self.format = JOURNAL_FORMAT.to_string();
        let bytes = serde_json::to_vec(self).map_err(|e| SyncError::Storage(e.to_string()))?;
        store.put(JOURNAL_FILE, &bytes).map_err(|e| SyncError::Storage(e.to_string()))
    }
}

/// What a run did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    pub copied: u64,
    /// Messages that were there already (copied before, or the new folder has them).
    pub skipped: u64,
    /// Folders made in the new account.
    pub folders_made: Vec<String>,
    /// Messages that could not be read or filed, with why.
    pub failed: Vec<String>,
}

/// The key of a message: its Message-ID, else what tells it from another.
pub fn message_key(bytes: &[u8]) -> String {
    match message::parse_view(bytes) {
        Some(view) if !view.message_id.is_empty() => format!("id:{}", view.message_id),
        Some(view) => format!("{}|{}|{}|{}", view.from, view.date, view.subject, bytes.len()),
        None => format!("size:{}", bytes.len()),
    }
}

/// The folder of the new account that `old` goes to: the one with the same task, else the one with the same name,
/// else none (it is made).
fn target_of<'a>(old: &LocalMailbox, new: &'a [LocalMailbox]) -> Option<&'a LocalMailbox> {
    if old.role != Role::Other {
        if let Some(same) = new.iter().find(|m| m.role == old.role) {
            return Some(same);
        }
    }
    new.iter().find(|m| m.display.eq_ignore_ascii_case(&old.display))
}

/// The new account's folder name for a folder it lacks: the old one's display name, `/` the level separator.
fn name_for_new(old: &LocalMailbox, delimiter: &str) -> String {
    crate::mutf7::encode(&old.display.replace('/', delimiter))
}

/// Copies every folder of `old` into `new`. `existing` is the Message-IDs the new account's folders have by folder key
/// (from its local copy after a sync), so a message that is there is not copied. `progress` is told the folder and how
/// many messages are done; when it answers `false` the run stops cleanly with what it has.
///
/// # Errors
///
/// A server refused a command that the run cannot do without (the list of folders, the journal's file); a message that
/// cannot be copied is in [`Report::failed`] and does not stop the run.
pub fn copy_all(
    old: &mut dyn MailSource,
    new: &mut dyn MailSource,
    journal_store: &MailStore,
    existing: &BTreeMap<String, BTreeSet<String>>,
    progress: &mut dyn FnMut(&str, u64) -> bool,
) -> Result<Report, SyncError> {
    let mut journal = Journal::read(journal_store)?;
    let mut report = Report::default();
    let old_boxes = folders::local_mailboxes(&old.list()?);
    let mut new_listed = new.list()?;
    let delimiter = new_listed
        .iter()
        .find_map(|m| m.delimiter.clone())
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| String::from("/"));
    for from in &old_boxes {
        let new_boxes = folders::local_mailboxes(&new_listed);
        let (to_name, to_key) = match target_of(from, &new_boxes) {
            Some(to) => (to.server_name.clone(), to.key.clone()),
            None => {
                let name = name_for_new(from, &delimiter);
                new.create_folder(&name)?;
                new_listed = new.list()?;
                report.folders_made.push(from.display.clone());
                let made = folders::local_mailboxes(&new_listed)
                    .into_iter()
                    .find(|m| m.server_name == name)
                    .ok_or_else(|| SyncError::Protocol(format!("the new account lists no folder {:?}", from.display)))?;
                (made.server_name, made.key)
            }
        };
        let selected = old.select(&from.server_name)?;
        if selected.exists == 0 {
            continue;
        }
        let uids = old.search_from(1)?;
        let known: BTreeSet<String> = existing.get(&to_key).cloned().unwrap_or_default();
        let mut done_here: BTreeSet<String> = journal.done.get(&to_key).cloned().unwrap_or_default();
        let mut processed = 0u64;
        for chunk in uids.chunks(BATCH) {
            let metas = old.fetch_meta(chunk)?;
            let mut batch: Vec<_> = metas.into_iter().collect();
            batch.sort_by_key(|m| m.uid);
            let mut at = 0;
            while at < batch.len() {
                // A group of messages whose bodies together stay under the batch's bytes (one that is bigger goes alone).
                let mut bytes = 0u64;
                let mut end = at;
                while end < batch.len() && (end == at || bytes + batch[end].size.unwrap_or(0) <= BATCH_BYTES) {
                    bytes += batch[end].size.unwrap_or(0);
                    end += 1;
                }
                let group = &batch[at..end];
                let wanted: Vec<u32> = group.iter().map(|m| m.uid).collect();
                let bodies: BTreeMap<u32, Vec<u8>> = old.fetch_bodies(&wanted)?.into_iter().collect();
                for meta in group {
                    let Some(body) = bodies.get(&meta.uid) else {
                        report.failed.push(format!("{}: message {} could not be read", from.display, meta.uid));
                        continue;
                    };
                    let key = message_key(body);
                    if known.contains(&key) || done_here.contains(&key) {
                        report.skipped += 1;
                        continue;
                    }
                    let flags: Vec<&str> = meta
                        .flags
                        .iter()
                        .map(String::as_str)
                        .filter(|f| !f.eq_ignore_ascii_case("\\Recent") && !f.eq_ignore_ascii_case("\\Deleted"))
                        .collect();
                    match new.append(&to_name, body, &flags, meta.internal_date) {
                        Ok(()) => {
                            done_here.insert(key);
                            report.copied += 1;
                        }
                        Err(SyncError::Protocol(why)) => {
                            report.failed.push(format!("{}: message {}: {why}", from.display, meta.uid));
                        }
                        Err(other) => return Err(other),
                    }
                }
                processed += group.len() as u64;
                at = end;
                // The journal says what is copied before anything else is, and a stop is a clean end.
                journal.done.insert(to_key.clone(), done_here.clone());
                journal.write(journal_store)?;
                let continuing = progress(&from.display, processed);
                if !continuing {
                    return Ok(report);
                }
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
#[path = "migrate_test.rs"]
mod migrate_test;
