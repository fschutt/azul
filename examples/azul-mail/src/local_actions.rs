//! The folder commands of an account that has no server folders: a POP3 account's. Its Inbox is what the server
//! has; Sent, Drafts, Archive, Spam, Trash and every folder the person makes are files on this computer, and so
//! are the read and star marks. Nothing here touches the network.
//!
//! The commands are the ones of `imap_actions`, by the same names ([`ImapAction`]): a move writes the message
//! into the other folder as mail written here (a UID from `send::LOCAL_UID_FLOOR` up) and takes it out of the
//! folder it was in. Mail that is deleted from the Trash is held for 90 days under `removed/` like every message a
//! sync takes out: there is no copy on a server to fall back on.

use std::collections::BTreeSet;

use crate::{
    azlin_sync,
    folders::{safe_segment, Role},
    imap_actions::ImapAction,
    send,
    store::{self, Clocks, FolderState, IndexEntry, MailStore},
    sync::{self, FolderReport, SyncError},
};

/// The folders a POP3 account always has, besides its Inbox.
const STANDARD: [Role; 5] = [Role::Sent, Role::Drafts, Role::Archive, Role::Spam, Role::Trash];

/// The keys of the folders that stand for a task: no folder made by hand has one.
const RESERVED: [&str; 8] = ["inbox", "sent", "drafts", "archive", "spam", "trash", "all", "flagged"];

fn storage(e: std::io::Error) -> SyncError {
    SyncError::Storage(e.to_string())
}

fn refuse(why: &str) -> SyncError {
    SyncError::Protocol(why.to_string())
}

/// Makes the folder `key` when it is not there: an empty index, then its state (the state never names what the
/// index lacks). A state with UIDVALIDITY 0 is a folder made here.
fn make_folder(store: &MailStore, key: &str, display: &str) -> Result<(), SyncError> {
    if store.size_of(&store::index_key(key)).is_none() {
        store.put(&store::index_key(key), b"").map_err(storage)?;
    }
    if store.size_of(&store::state_key(key)).is_none() {
        let state = FolderState::create(display, display, 0);
        store
            .put(&store::state_key(key), state.to_json().as_bytes())
            .map_err(storage)?;
    }
    Ok(())
}

/// Makes the standard folders (Sent, Drafts, Archive, Spam, Trash) that are not there, so that the buttons that
/// file mail into them have somewhere to file it.
///
/// # Errors
///
/// A file cannot be written.
pub fn ensure_folders(store: &MailStore) -> Result<(), SyncError> {
    for role in STANDARD {
        if let (Some(key), Some(label)) = (role.key(), role.label()) {
            make_folder(store, key, label)?;
        }
    }
    Ok(())
}

/// The key and the name shown for a folder called `typed`: the key of a standard folder for its name
/// (`Archive`), else the name made safe for a file system. A name that is taken (in any case) is refused.
/// `except` is a folder that is being renamed: its own key is free.
fn new_key(store: &MailStore, typed: &str, except: Option<&str>) -> Result<(String, String), SyncError> {
    let display = typed.trim();
    if display.is_empty() {
        return Err(refuse("a folder needs a name"));
    }
    let flat = display.replace('/', ".");
    let taken: BTreeSet<String> = store
        .folders()
        .into_iter()
        .filter(|key| Some(key.as_str()) != except)
        .map(|key| key.to_lowercase())
        .collect();
    if let Some(role) = STANDARD
        .into_iter()
        .find(|role| role.label().is_some_and(|label| label.eq_ignore_ascii_case(&flat)))
    {
        let key = role.key().unwrap_or_default().to_string();
        if taken.contains(&key) {
            return Err(refuse("a folder of this name is there already"));
        }
        return Ok((key, role.label().unwrap_or_default().to_string()));
    }
    if RESERVED.iter().any(|reserved| reserved.eq_ignore_ascii_case(&flat))
        || ["all mail", "flagged"].iter().any(|name| name.eq_ignore_ascii_case(&flat))
    {
        return Err(refuse("this name is one of a folder that has a task"));
    }
    let key = safe_segment(&flat);
    if taken.contains(&key.to_lowercase()) || RESERVED.contains(&key.to_lowercase().as_str()) {
        return Err(refuse("a folder of this name is there already"));
    }
    Ok((key, display.to_string()))
}

/// Sets the read and star marks made in the folder in the lines of its index, and takes them out of the marks
/// file: a mark is a flag the server has not got yet, and this account's server never has one. Returns how many
/// marks it settled.
///
/// # Errors
///
/// A file cannot be read or written; a marks file that is no marks file is left as it is.
pub fn settle_marks(store: &MailStore, folder: &str) -> Result<u64, SyncError> {
    let marks = crate::read_flags(store, folder).map_err(SyncError::Storage)?;
    if marks.read.is_empty() && marks.flagged.is_empty() {
        return Ok(0);
    }
    let mut index = sync::read_index(store, folder)?;
    let mut settled = 0u64;
    for (flag, wanted) in [("\\Seen", &marks.read), ("\\Flagged", &marks.flagged)] {
        for (uid, &want) in wanted {
            if let Some(entry) = index.get_mut(uid) {
                azlin_sync::set_flag(&mut entry.flags, flag, want);
                settled += 1;
            }
        }
    }
    let lines: Vec<IndexEntry> = index.values().cloned().collect();
    store
        .put(&store::index_key(folder), store::index_to_jsonl(&lines).as_bytes())
        .map_err(storage)?;
    // What the window marked while this ran stays a mark: only the marks that were settled are taken out.
    if let Ok(mut now) = crate::read_flags(store, folder) {
        now.read.retain(|uid, want| marks.read.get(uid) != Some(want));
        now.flagged.retain(|uid, want| marks.flagged.get(uid) != Some(want));
        store
            .put(&crate::listing::flags_key(folder), now.to_json().as_bytes())
            .map_err(storage)?;
    }
    Ok(settled)
}

/// The index lines of `uids` in `folder`, with their bytes: a line whose file is not there is left out.
fn read_messages(
    store: &MailStore,
    folder: &str,
    uids: &[u32],
) -> Result<Vec<(IndexEntry, Vec<u8>)>, SyncError> {
    let index = sync::read_index(store, folder)?;
    let mut out = Vec::new();
    for uid in uids {
        let Some(entry) = index.get(uid) else {
            continue;
        };
        match store.get(&entry.path) {
            Ok(bytes) => out.push((entry.clone(), bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(storage(e)),
        }
    }
    Ok(out)
}

/// Writes the messages into the folder `to` as mail written here, with the flags they had.
fn file_into(store: &MailStore, to: &str, messages: &[(IndexEntry, Vec<u8>)], now: i64) -> Result<u64, SyncError> {
    for (entry, bytes) in messages {
        send::file_message(store.folder(), to, bytes, &entry.flags, now).map_err(storage)?;
    }
    Ok(messages.len() as u64)
}

/// Takes the messages out of `folder` and holds them for 90 days; the marks of messages that are gone go too.
fn hold_messages(store: &MailStore, folder: &str, uids: &[u32], now: i64) -> Result<(), SyncError> {
    let mut index = sync::read_index(store, folder)?;
    let leaving: Vec<IndexEntry> = uids.iter().filter_map(|uid| index.get(uid).cloned()).collect();
    if leaving.is_empty() {
        return Ok(());
    }
    // A clock that cannot date the hold stops the delete: the message stays where it is.
    let at = Clocks::of(store, None)
        .hold_time(now)
        .map_err(|refusal| SyncError::Protocol(refusal.to_string()))?;
    azlin_sync::hold(store, folder, &leaving, at, &mut index, &mut FolderReport::default())?;
    let lines: Vec<IndexEntry> = index.into_values().collect();
    store
        .put(&store::index_key(folder), store::index_to_jsonl(&lines).as_bytes())
        .map_err(storage)?;
    drop_marks(store, folder, uids)
}

fn drop_marks(store: &MailStore, folder: &str, uids: &[u32]) -> Result<(), SyncError> {
    let gone: BTreeSet<u32> = uids.iter().copied().collect();
    if let Ok(mut marks) = crate::read_flags(store, folder) {
        let before = (marks.read.len(), marks.flagged.len());
        marks.read.retain(|uid, _| !gone.contains(uid));
        marks.flagged.retain(|uid, _| !gone.contains(uid));
        if (marks.read.len(), marks.flagged.len()) != before {
            store
                .put(&crate::listing::flags_key(folder), marks.to_json().as_bytes())
                .map_err(storage)?;
        }
    }
    Ok(())
}

/// Runs `action` on this computer's files: `Ok` is how many messages or folders it changed. `Refresh` and
/// `LoadOlder` are the server's and are not run here.
///
/// # Errors
///
/// A refusal with its reason (a folder that has a task, a name that is taken, a clock that cannot date a hold)
/// or a file that cannot be written; nothing is changed by a refused command.
pub fn run(store: &MailStore, action: &ImapAction, now: i64) -> Result<u64, SyncError> {
    match action {
        ImapAction::PushMarks { folder } => settle_marks(store, folder),
        ImapAction::Refresh { .. } | ImapAction::LoadOlder { .. } => Ok(0),
        ImapAction::CreateFolder { name } => {
            let (key, display) = new_key(store, name, None)?;
            make_folder(store, &key, &display)?;
            Ok(1)
        }
        ImapAction::RenameFolder { folder, name } => {
            if Role::of_key(folder) != Role::Other {
                return Err(refuse(
                    "a folder that has a task (Inbox, Sent, Drafts, Trash, Junk, Archive) cannot be renamed",
                ));
            }
            let (key, display) = new_key(store, name, Some(folder.as_str()))?;
            // A change of case alone keeps the key: on a file system that ignores case a move onto itself
            // would be a move onto the folder's own files.
            let key = if key.eq_ignore_ascii_case(folder) { folder.clone() } else { key };
            if &key != folder {
                store
                    .move_prefix(&store::folder_prefix(folder), &store::folder_prefix(&key))
                    .map_err(storage)?;
                // The lines name their files by the folder's key.
                let mut index = sync::read_index(store, &key)?;
                let (old, new) = (store::folder_prefix(folder), store::folder_prefix(&key));
                for entry in index.values_mut() {
                    if let Some(rest) = entry.path.strip_prefix(&format!("{old}/")) {
                        entry.path = format!("{new}/{rest}");
                    }
                }
                let lines: Vec<IndexEntry> = index.into_values().collect();
                store
                    .put(&store::index_key(&key), store::index_to_jsonl(&lines).as_bytes())
                    .map_err(storage)?;
            }
            // The name shown follows.
            let mut state = match store.get(&store::state_key(&key)) {
                Ok(bytes) => String::from_utf8(bytes)
                    .ok()
                    .and_then(|text| FolderState::from_json(&text)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(storage(e)),
            }
            .unwrap_or_else(|| FolderState::create(&display, &display, 0));
            state.display = display.clone();
            state.server_name = display;
            store
                .put(&store::state_key(&key), state.to_json().as_bytes())
                .map_err(storage)?;
            Ok(1)
        }
        ImapAction::DeleteFolder { folder } => {
            if Role::of_key(folder) != Role::Other {
                return Err(refuse(
                    "a folder that has a task (Inbox, Sent, Drafts, Trash, Junk, Archive) cannot be deleted",
                ));
            }
            // The mail is held before the folder is gone: a clock that cannot date the hold stops the delete.
            let at = Clocks::of(store, None)
                .hold_time(now)
                .map_err(|refusal| SyncError::Protocol(refusal.to_string()))?;
            store
                .move_prefix(&store::folder_prefix(folder), &at.prefix(folder))
                .map_err(storage)?;
            Ok(1)
        }
        ImapAction::CopyTo { from, uids, to } => {
            settle_marks(store, from)?;
            let messages = read_messages(store, from, uids)?;
            file_into(store, to, &messages, now)
        }
        ImapAction::Move { from, uids, to } => {
            if from == to {
                return Ok(0);
            }
            settle_marks(store, from)?;
            let messages = read_messages(store, from, uids)?;
            let count = file_into(store, to, &messages, now)?;
            // The messages are in the other folder; only now do they leave this one.
            let moved: Vec<u32> = messages.iter().map(|(entry, _)| entry.uid).collect();
            take_out(store, from, &moved)?;
            Ok(count)
        }
        ImapAction::SetKeywords { folder, uids, add, remove } => {
            crate::imap_actions::set_local_keywords(store, folder, uids, add, remove)?;
            Ok(uids.len() as u64)
        }
        ImapAction::Judge { folder, uids, junk, to } => {
            let set = [crate::spam::feedback_keyword(*junk).to_string()];
            let off = [crate::spam::feedback_keyword(!*junk).to_string()];
            crate::imap_actions::set_local_keywords(store, folder, uids, &set, &off)?;
            match to {
                Some(to) => run(
                    store,
                    &ImapAction::Move {
                        from: folder.clone(),
                        uids: uids.clone(),
                        to: to.clone(),
                    },
                    now,
                ),
                None => Ok(uids.len() as u64),
            }
        }
        ImapAction::Delete { folder, uids } => {
            settle_marks(store, folder)?;
            if folder == "trash" {
                let present: Vec<u32> = sync::read_index(store, folder)?
                    .keys()
                    .copied()
                    .filter(|uid| uids.contains(uid))
                    .collect();
                hold_messages(store, folder, &present, now)?;
                return Ok(present.len() as u64);
            }
            let messages = read_messages(store, folder, uids)?;
            let count = file_into(store, "trash", &messages, now)?;
            let moved: Vec<u32> = messages.iter().map(|(entry, _)| entry.uid).collect();
            take_out(store, folder, &moved)?;
            Ok(count)
        }
    }
}

/// Takes `uids` out of `folder` after they are filed elsewhere: their files, their lines and their marks.
fn take_out(store: &MailStore, folder: &str, uids: &[u32]) -> Result<(), SyncError> {
    crate::imap_actions::drop_local(store, folder, uids)
}

#[cfg(test)]
#[path = "local_actions_test.rs"]
mod local_actions_test;
