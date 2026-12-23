//! The spam check at work on this computer: the newest mail of the Inbox and of the Junk folder is looked at once more
//! ([`crate::spam`]) and a move is suggested where the signs are clear. Nothing moves here: the person confirms each
//! suggestion on the page ([`crate::ui_spam`]), and what they decide is remembered in `spam.json` of the account.
//!
//! A message the person has already decided has the keyword `$junk` or `$notjunk` ([`crate::spam::feedback_keyword`])
//! and is not suggested again. An account with no Junk folder here gets no suggestion to move mail into it.

use crate::{
    account, fraud_run,
    phish::{self, Surroundings},
    rules::Facts,
    spam::{self, Learned, Reason, Suggestion},
    store::{DriveFolder, MailStore},
    sync,
};

/// The local key of the Inbox.
pub const INBOX: &str = "inbox";
/// The local key of the Junk folder (the folder with the role of spam).
pub const JUNK: &str = "spam";
/// The most messages of each folder that are looked at: the newest ones.
pub const MOST_PER_FOLDER: usize = 300;
/// The most suggestions one look makes.
pub const MOST_SUGGESTIONS: usize = 50;

/// One suggested move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The local folder the message is in (`inbox` or the Junk folder's key).
    pub folder: String,
    pub uid: u32,
    /// The sender's address as the check knows it (lower case): what is remembered when the person decides.
    pub address: String,
    /// The sender as the list shows it.
    pub from: String,
    pub subject: String,
    pub suggestion: Suggestion,
    pub reasons: Vec<Reason>,
}

/// What the person decided before: no file is none. A file that cannot be used says why, and nothing is suggested or
/// written over it until it is mended.
///
/// # Errors
///
/// The file cannot be read, or is no list of senders.
pub fn read_learned(root: &DriveFolder, account_id: &str) -> Result<Learned, String> {
    match MailStore::new(account::account_dir(root, account_id)).get(spam::FILE) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("not a list of senders ({e})")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Learned::default()),
        Err(e) => Err(e.to_string()),
    }
}

/// The file's contents for `learned`.
#[must_use]
pub fn learned_json(learned: &Learned) -> String {
    let mut text = serde_json::to_string_pretty(learned).unwrap_or_default();
    text.push('\n');
    text
}

/// Writes the account's list of senders (whole or not at all).
///
/// # Errors
///
/// The file cannot be written.
pub fn write_learned(root: &DriveFolder, account_id: &str, json: &str) -> Result<(), String> {
    MailStore::new(account::account_dir(root, account_id))
        .put(spam::FILE, json.as_bytes())
        .map_err(|e| e.to_string())
}

/// Looks at the newest mail of the Inbox and of the Junk folder of the account whose mail is in `store`, with what the
/// person decided before and whom they know, and says which messages to move.
///
/// # Errors
///
/// An index cannot be read, or the list of what the model took for a fraud is there and cannot be used.
pub fn scan(store: &MailStore, learned: &Learned, around: &Surroundings, server: &str) -> Result<Vec<Row>, String> {
    let has_junk = store.folders().iter().any(|f| f == JUNK);
    let mut rows = Vec::new();
    let suspects = crate::ai_run::suspects(store).or_empty()?.mails;
    for (folder, in_junk) in [(INBOX, false), (JUNK, true)] {
        if rows.len() >= MOST_SUGGESTIONS {
            break;
        }
        let index = sync::read_index(store, folder).map_err(|e| e.to_string())?;
        // The person's word on a message in this folder: "not junk" for the Inbox, "junk" for Junk.
        let decided = spam::feedback_keyword(in_junk);
        for (uid, entry) in index.iter().rev().take(MOST_PER_FOLDER) {
            if entry.flags.iter().any(|f| f.eq_ignore_ascii_case(decided)) {
                continue;
            }
            let Ok(bytes) = store.get(&entry.path) else {
                continue;
            };
            let facts = Facts::of(entry, &bytes);
            let mut look = phish::look(&bytes, around, &[]);
            look.add_model(!suspects.is_empty() && suspects.contains(&crate::vouch::identity(&bytes)));
            let check = spam::with_signs(spam::check(&facts, learned, server), &look);
            let Some(suggestion) = spam::suggest(in_junk, &check) else {
                continue;
            };
            if suggestion == Suggestion::ToJunk && !has_junk {
                continue;
            }
            rows.push(Row {
                folder: folder.to_string(),
                uid: *uid,
                address: facts.from,
                from: entry.from.clone(),
                subject: entry.subject.clone(),
                suggestion,
                reasons: check.reasons,
            });
            if rows.len() >= MOST_SUGGESTIONS {
                break;
            }
        }
    }
    Ok(rows)
}

/// What one look found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Looked {
    /// What the person decided before, or why that file cannot be used (nothing is suggested then).
    pub learned: Result<Learned, String>,
    /// The suggestions, or why the mail could not be looked at.
    pub rows: Result<Vec<Row>, String>,
}

/// The whole look for an account, on a Thread: its list of senders, then [`scan`] of its local mail.
#[must_use]
pub fn look(root: &DriveFolder, account: &account::Account, own: &[String], contacts: &[(String, String)]) -> Looked {
    let learned = read_learned(root, &account.id);
    let rows = match &learned {
        Ok(learned) => {
            let store = MailStore::new(account::mail_root(root, account));
            fraud_run::Answers::read(root, &account.id).or_empty().map_err(String::from).and_then(|answers| {
                scan(&store, learned, &fraud_run::surroundings(&store, own, contacts, &answers), if account.is_azlin() { "" } else { &account.imap.host })
            })
        }
        Err(_) => Ok(Vec::new()),
    };
    Looked { learned, rows }
}

/// The local folder a message goes to when the suggestion is followed.
#[must_use]
pub fn target_of(suggestion: Suggestion) -> &'static str {
    match suggestion {
        Suggestion::ToJunk => JUNK,
        Suggestion::ToInbox => INBOX,
    }
}

#[cfg(test)]
#[path = "spam_run_test.rs"]
mod spam_run_test;
