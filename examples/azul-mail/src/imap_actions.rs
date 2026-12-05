//! What the user does to the mail of an IMAP account: move it into another folder, delete it,
//! set its read and flag marks on the server. The server is written first and this computer's
//! copy after, so a command the server refuses changes nothing here. No azul types: tested
//! without a window; `lib.rs` runs it on an azul Thread.
//!
//! A message that is only on this computer (a sent copy or a draft filed here, its UID from
//! `send::LOCAL_UID_FLOOR` up) has nothing on the server to move: a move leaves it alone, a
//! delete takes it out of the folder here.

use std::collections::BTreeSet;

use crate::{
    folders::{self, LocalMailbox, Role},
    send::LOCAL_UID_FLOOR,
    store::{self, FolderState, MailStore},
    sync::{self, MailSource, SyncError, SyncOptions, SyncReport},
};

/// A change of an IMAP account's mail the window asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImapAction {
    /// The messages `uids` of the local folder `from` into the local folder `to`.
    Move {
        from: String,
        uids: Vec<u32>,
        to: String,
    },
    /// The messages `uids` of the local folder `folder`: into the Trash, or, in the Trash itself,
    /// for good.
    Delete { folder: String, uids: Vec<u32> },
    /// The marks made here in the local folder `folder`, set on the server.
    PushMarks { folder: String },
    /// Up to `count` of the messages the folder's first Send/Receive left on the server (the newest of
    /// them), downloaded. Answers how many came.
    LoadOlder { folder: String, count: usize },
    /// The local folder `folder` brought up to date with the server: the new mail, the flags, what
    /// is gone (the watch saw it change). Answers how many messages it fetched.
    Refresh { folder: String },
}

impl ImapAction {
    /// The action as scripts read it: `move inbox archive`, `delete trash`, `marks inbox`.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            ImapAction::Move { from, to, .. } => format!("move {from} {to}"),
            ImapAction::Delete { folder, .. } => format!("delete {folder}"),
            ImapAction::PushMarks { folder } => format!("marks {folder}"),
            ImapAction::Refresh { folder } => format!("refresh {folder}"),
            ImapAction::LoadOlder { folder, .. } => format!("older {folder}"),
        }
    }
}

/// Runs `action` on the server `source` is signed in to and then here; `now` is the clock of this
/// computer. Returns how many messages it moved, deleted or marked.
///
/// # Errors
///
/// The server refused a command, or there is no answer: nothing changed here then. A folder the
/// server renumbered since the last Send/Receive is an error too: its UIDs are not the ones here.
pub fn run(
    source: &mut dyn MailSource,
    store: &MailStore,
    action: &ImapAction,
    now: i64,
) -> Result<u64, SyncError> {
    let boxes = folders::local_mailboxes(&source.list()?);
    let find = |key: &str| {
        boxes
            .iter()
            .find(|mailbox| mailbox.key == key)
            .cloned()
            .ok_or_else(|| SyncError::Protocol(format!("the server has no folder {key}")))
    };
    let options = SyncOptions {
        now,
        ..SyncOptions::default()
    };
    match action {
        ImapAction::PushMarks { folder } => {
            let mailbox = find(folder)?;
            let report = sync::sync_folder(source, store, &mailbox, &options, &mut |_| true)?;
            match report.problem {
                Some(why) => Err(SyncError::Protocol(why)),
                None => Ok(report.marks_pushed),
            }
        }
        ImapAction::LoadOlder { folder, count } => {
            let mailbox = find(folder)?;
            let older = SyncOptions {
                older: Some(*count),
                ..options
            };
            let report = sync::sync_folder(source, store, &mailbox, &older, &mut |_| true)?;
            Ok(report.fetched)
        }
        ImapAction::Refresh { folder } => {
            let mailbox = find(folder)?;
            let report = sync::sync_folder(source, store, &mailbox, &options, &mut |_| true)?;
            Ok(report.fetched)
        }
        ImapAction::Move { from, uids, to } => {
            let (src, dst) = (find(from)?, find(to)?);
            let on_server = server_uids(uids);
            if on_server.is_empty() {
                return Err(SyncError::Protocol(String::from(
                    "these messages are only on this computer: the server has none to move",
                )));
            }
            open_checked(source, store, &src)?;
            source.move_messages(&on_server, &dst.server_name)?;
            drop_local(store, &src.key, &on_server)?;
            // The messages show in their new folder at once. They are on the server whatever
            // this answers: the next Send/Receive brings them.
            // collapse-ok: the move is done; a failed look at the target is the next sync's.
            let _ = sync::sync_folder(source, store, &dst, &options, &mut |_| true);
            Ok(on_server.len() as u64)
        }
        ImapAction::Delete { folder, uids } => {
            let src = find(folder)?;
            let (on_server, local_only): (Vec<u32>, Vec<u32>) =
                uids.iter().partition(|uid| **uid < LOCAL_UID_FLOOR);
            if !on_server.is_empty() {
                open_checked(source, store, &src)?;
                if src.role == Role::Trash {
                    source.delete_messages(&on_server)?;
                } else {
                    let Some(trash) = boxes.iter().find(|mailbox| mailbox.role == Role::Trash)
                    else {
                        return Err(SyncError::Protocol(String::from(
                            "the server has no Trash folder; open the Trash of the server to delete for good",
                        )));
                    };
                    source.move_messages(&on_server, &trash.server_name)?;
                    // collapse-ok: the delete is done; the Trash shows the mail at the next sync.
                    let _ = sync::sync_folder(source, store, trash, &options, &mut |_| true);
                }
                drop_local(store, &src.key, &on_server)?;
            }
            if !local_only.is_empty() {
                drop_local(store, &src.key, &local_only)?;
            }
            Ok((on_server.len() + local_only.len()) as u64)
        }
    }
}

/// Runs `work` and gives its answer; a panic in it is an `Err` with a plain sentence instead, so that the
/// window always gets an answer and never waits for one that does not come. Only a build that unwinds
/// can catch it: the shipped build aborts on a panic, as every azul app does.
pub fn guarded(work: impl FnOnce() -> Result<u64, String>) -> Result<u64, String> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
        Ok(answer) => answer,
        Err(payload) => {
            let detail = payload
                .downcast_ref::<&str>()
                .map(|text| (*text).to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_default();
            eprintln!("[azmail] a command on the server stopped unexpectedly: {detail}");
            Err(String::from(
                "AzMail stopped this command unexpectedly. Run Send/Receive to see where the mail stands",
            ))
        }
    }
}

/// What the window says after a Send/Receive of an IMAP account about mail the server no longer
/// has and about changes it refused: one sentence each, none when nothing of the kind happened.
#[must_use]
pub fn imap_sentences(report: &SyncReport) -> Vec<String> {
    use azul_appkit::l10n::{t_args, Arg};
    let mut sentences = Vec::new();
    for folder in &report.folders {
        if folder.removed > 0 {
            sentences.push(t_args(
                "azmail-imap-removed-held",
                &[
                    ("count", Arg::from(folder.removed)),
                    ("folder", Arg::from(folder.display.as_str())),
                    (
                        "where",
                        Arg::from(format!("{}/{}/", store::REMOVED_PREFIX, folder.key)),
                    ),
                    ("days", Arg::from(crate::azlin_sync::HOLD_DAYS)),
                ],
            ));
        }
        if let (true, Some(why)) = (folder.kept_undated > 0, folder.clock_refused.as_deref()) {
            sentences.push(t_args(
                "azmail-imap-hold-refused",
                &[
                    ("count", Arg::from(folder.kept_undated)),
                    ("why", Arg::from(why)),
                ],
            ));
        }
        if let Some(why) = folder.problem.as_deref() {
            sentences.push(t_args(
                "azmail-imap-problem",
                &[
                    ("folder", Arg::from(folder.display.as_str())),
                    ("why", Arg::from(why)),
                ],
            ));
        }
    }
    sentences
}

/// Files the mail written here that belongs in the server's Sent folder (a sent mail's copy: its UID
/// is from `send::LOCAL_UID_FLOOR` up) on the server, and takes it out of the folder here: the
/// next sync fetches the server's copy. A copy the server could not take stays for the next
/// Send/Receive. Returns how many went. Nothing happens on a server that has no Sent folder.
///
/// # Errors
///
/// The folder here cannot be read or written; an error of the server ends the upload with what it
/// did so far.
pub fn upload_sent_copies(
    source: &mut dyn MailSource,
    store: &MailStore,
) -> Result<u64, SyncError> {
    let local: Vec<store::IndexEntry> = sync::read_index(store, Role::Sent.key().unwrap_or("sent"))?
        .into_values()
        .filter(|entry| entry.uid >= LOCAL_UID_FLOOR)
        .collect();
    if local.is_empty() {
        return Ok(0);
    }
    let boxes = folders::local_mailboxes(&source.list()?);
    let Some(sent) = boxes.iter().find(|mailbox| mailbox.role == Role::Sent) else {
        return Ok(0);
    };
    let mut sent_uids = Vec::new();
    for entry in &local {
        let bytes = store
            .get(&entry.path)
            .map_err(|e| SyncError::Storage(e.to_string()))?;
        let date = chrono::DateTime::parse_from_rfc3339(&entry.date)
            .ok()
            .map(|date| date.timestamp());
        source.append(&sent.server_name, &bytes, &["\\Seen"], date)?;
        sent_uids.push(entry.uid);
        // The copy is on the server: this one goes at once, so that a stop here never files it twice.
        drop_local(store, &sent.key, &[entry.uid])?;
    }
    Ok(sent_uids.len() as u64)
}

/// Takes the mail written here out of `folder` when the server has the same message (its
/// Message-ID) in it: a provider that files the copy of a sent mail itself (Gmail, Outlook), or a
/// copy this computer filed on the server whose local twin could not be removed. Returns how many
/// went.
///
/// # Errors
///
/// The folder here cannot be read or written.
pub fn drop_twins(store: &MailStore, folder: &str) -> Result<u64, SyncError> {
    let index = sync::read_index(store, folder)?;
    let on_server: BTreeSet<&str> = index
        .values()
        .filter(|entry| entry.uid < LOCAL_UID_FLOOR && !entry.message_id.is_empty())
        .map(|entry| entry.message_id.as_str())
        .collect();
    let twins: Vec<u32> = index
        .values()
        .filter(|entry| {
            entry.uid >= LOCAL_UID_FLOOR && on_server.contains(entry.message_id.as_str())
        })
        .map(|entry| entry.uid)
        .collect();
    if twins.is_empty() {
        return Ok(0);
    }
    drop_local(store, folder, &twins)?;
    Ok(twins.len() as u64)
}

/// The UIDs of `uids` the server has: the others are mail written here.
fn server_uids(uids: &[u32]) -> Vec<u32> {
    uids.iter()
        .copied()
        .filter(|uid| *uid < LOCAL_UID_FLOOR)
        .collect()
}

/// Opens `mailbox` for changes and checks that the server still numbers it as the last
/// Send/Receive found it: after a renumbering the UIDs here name other messages.
fn open_checked(
    source: &mut dyn MailSource,
    store: &MailStore,
    mailbox: &LocalMailbox,
) -> Result<(), SyncError> {
    let selected = source.select_rw(&mailbox.server_name)?;
    let known = match store.get(&store::state_key(&mailbox.key)) {
        Ok(bytes) => String::from_utf8(bytes)
            .ok()
            .and_then(|text| FolderState::from_json(&text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(SyncError::Storage(e.to_string())),
    };
    match known {
        Some(state) if state.uidvalidity != 0 && state.uidvalidity != selected.uidvalidity => {
            Err(SyncError::Protocol(String::from(
                "the server renumbered this folder: run Send/Receive first",
            )))
        }
        _ => Ok(()),
    }
}

/// Takes `uids` out of the folder `folder` here - their files, their lines and their marks - once
/// the server has them elsewhere (or no longer has them). Nothing is held: the copy on the server
/// is the one that counts.
fn drop_local(store: &MailStore, folder: &str, uids: &[u32]) -> Result<(), SyncError> {
    let storage = |e: std::io::Error| SyncError::Storage(e.to_string());
    let gone: BTreeSet<u32> = uids.iter().copied().collect();
    let mut index = sync::read_index(store, folder)?;
    for uid in &gone {
        if let Some(entry) = index.remove(uid) {
            match store.delete(&entry.path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(storage(e)),
            }
        }
    }
    let lines: Vec<store::IndexEntry> = index.into_values().collect();
    store
        .put(
            &store::index_key(folder),
            store::index_to_jsonl(&lines).as_bytes(),
        )
        .map_err(storage)?;
    // The marks of messages that are gone are no marks any more.
    if let Ok(mut marks) = crate::read_flags(store, folder) {
        let before = (marks.read.len(), marks.flagged.len());
        marks.read.retain(|uid, _| !gone.contains(uid));
        marks.flagged.retain(|uid, _| !gone.contains(uid));
        if (marks.read.len(), marks.flagged.len()) != before {
            store
                .put(
                    &crate::listing::flags_key(folder),
                    marks.to_json().as_bytes(),
                )
                .map_err(storage)?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "imap_actions_test.rs"]
mod imap_actions_test;
