//! One mailbox of the user's own mail server, out of the drive and back to the server.
//!
//! The copy program on the server sends every message to the drive; a device files it there with a marker
//! that names the mailbox it came from ([`crate::azlin::box_marker_key`]). When the mailbox is lost, this
//! module finds its messages by the marker ([`list`]) and writes them as the frames `azdrive deliver
//! restore` reads ([`next_batch`]). Time, folder and flags are the ones the drive has now, so a message the
//! user moved or read since is put back that way. What is in the drive's trash is left out.
//!
//! Drops that wait in the bucket are filed first, by the caller ([`crate::mail_drive::receive_drops`]):
//! mail that arrived just before the loss is among them.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use azlin_drop::{frame::frame, DropMeta, Folder};
use azul_storage::{ops, Drive, DriveError};

use crate::azlin::{
    folder_of_key, message_id, parse_box_marker, stamp_of, states_from_keys, ANSWERED, FLAGGED, SEEN,
    MAIL_PREFIX, STATE_PREFIX,
};

/// The bytes of one batch, when no single message is longer.
pub const BATCH_BYTES: u64 = 8 * 1024 * 1024;
/// The most messages of one batch.
pub const BATCH_MESSAGES: usize = 500;

/// One message of a mailbox in the drive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
    pub key: String,
    pub size: u64,
    pub meta: DropMeta,
}

/// What the drive has of the mailboxes: the address and how many messages it holds, by address.
///
/// # Errors
///
/// The drive's.
pub fn mailboxes(drive: &dyn Drive) -> Result<BTreeMap<String, u64>, DriveError> {
    let present: BTreeSet<String> = ops::list_all(drive, MAIL_PREFIX)?
        .into_iter()
        .filter(|object| in_mailbox(&object.key))
        .filter_map(|object| message_id(&object.key).map(str::to_string))
        .collect();
    let mut counts = BTreeMap::new();
    for marker in ops::list_all(drive, STATE_PREFIX)? {
        if let Some((id, address)) = parse_box_marker(&marker.key) {
            if present.contains(id) {
                *counts.entry(address).or_insert(0) += 1;
            }
        }
    }
    Ok(counts)
}

/// Whether the message `key` belongs in a mailbox that is put back: a folder other than the trash and the
/// drafts, which the server's copy never sends.
fn in_mailbox(key: &str) -> bool {
    folder_of_key(key).is_some_and(|folder| {
        let first = folder.split('/').next().unwrap_or_default();
        !first.eq_ignore_ascii_case("Trash") && !first.eq_ignore_ascii_case("Drafts")
    })
}

/// The messages of the mailbox `address`, oldest first.
///
/// # Errors
///
/// The drive's.
pub fn list(drive: &dyn Drive, address: &str) -> Result<Vec<Kept>, DriveError> {
    let markers: Vec<String> = ops::list_all(drive, STATE_PREFIX)?
        .into_iter()
        .map(|object| object.key)
        .collect();
    let ids: BTreeSet<&str> = markers
        .iter()
        .filter_map(|key| parse_box_marker(key))
        .filter(|(_, of)| of.eq_ignore_ascii_case(address))
        .map(|(id, _)| id)
        .collect();
    let states = states_from_keys(markers.iter().map(String::as_str));
    let mut found: BTreeMap<String, Kept> = BTreeMap::new();
    for object in ops::list_all(drive, MAIL_PREFIX)? {
        let (Some(id), Some(folder)) = (message_id(&object.key), folder_of_key(&object.key)) else {
            continue;
        };
        if !ids.contains(id) || !in_mailbox(&object.key) {
            continue;
        }
        let state = states.get(id).cloned().unwrap_or_default();
        if state.deleted {
            continue;
        }
        let keywords: Vec<String> = [
            (state.seen, SEEN),
            (state.flagged, FLAGGED),
            (state.answered, ANSWERED),
        ]
        .into_iter()
        .filter(|(on, _)| *on)
        .map(|(_, flag)| format!("${flag}"))
        .collect();
        let (own, place) = match folder {
            "Inbox" => (Folder::Inbox, None),
            "Spam" => (Folder::Spam, None),
            other => (Folder::Inbox, Some(other)),
        };
        let meta = DropMeta::new(stamp_of(id).unwrap_or(0), own, &keywords).of(address, place);
        // a move that stopped half way leaves the message in two folders: it is put back once
        found.entry(id.to_string()).or_insert(Kept {
            key: object.key.clone(),
            size: object.size,
            meta,
        });
    }
    Ok(found.into_values().collect())
}

/// One batch: its bytes and how many messages it has.
pub struct Batch {
    pub bytes: Vec<u8>,
    pub messages: u64,
    /// Messages that were gone from the drive when their turn came.
    pub gone: u64,
}

/// The next messages of `left` as frames, read from the drive now: up to `max` bytes, or one longer message.
/// `None` when `left` is empty.
///
/// # Errors
///
/// The drive's. The batch is asked for again then: nothing was taken from `left`.
pub fn next_batch(
    drive: &dyn Drive,
    left: &mut VecDeque<Kept>,
    max: u64,
) -> Result<Option<Batch>, DriveError> {
    let mut batch = Batch {
        bytes: Vec::new(),
        messages: 0,
        gone: 0,
    };
    let mut taken = 0usize;
    for kept in left.iter().take(BATCH_MESSAGES) {
        if batch.messages > 0 && (batch.bytes.len() as u64).saturating_add(kept.size) > max {
            break;
        }
        taken += 1;
        match drive.get(&kept.key) {
            Ok(message) => {
                let framed = frame(&kept.meta, &message)
                    .map_err(|e| DriveError::Protocol(format!("a message: {}", e.code())))?;
                batch.bytes.extend_from_slice(&framed);
                batch.messages += 1;
            }
            Err(DriveError::NotFound { .. }) => batch.gone += 1,
            Err(e) => return Err(e),
        }
    }
    left.drain(..taken);
    Ok((taken > 0).then_some(batch))
}

#[cfg(test)]
#[path = "mail_restore_test.rs"]
mod mail_restore_test;
