//! Mail that was removed on the server or in the drive and is held here ([`azlin_sync::hold`]): what
//! `removed/<folder>/<stamp>/` has, and the way back into the folder.
//!
//! [`restore`] files a held message as mail written here ([`send::file_message`]'s layout: a local
//! number, a line in the folder's index), so that an Azlin account's next Send/Receive puts it into the
//! drive again. The folder's index is written before the record lets go of the line, and the record
//! before the held file is deleted: a stop leaves the message in the folder, in the record or in both,
//! and the next press finds it in the folder and only tidies up.
//!
//! A mail deleted from the Outbox is held as its entry and its message file. It comes back as the
//! failed entry it was: nothing is sent by itself.

use std::collections::BTreeMap;

use crate::{
    azlin, azlin_sync, compose, message,
    send::{self, OutboxEntry, OUTBOX_DIR},
    store::{self, FolderState, IndexEntry, MailStore},
};

/// The most pulls the page lists, and the most messages of one it names.
pub(crate) const MAX_PULLS: usize = 50;
pub(crate) const MAX_NAMED: usize = 20;

/// A held message as the page lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Held {
    /// Its file below the pull's folder, which [`restore`] takes.
    pub(crate) file: String,
    pub(crate) from: String,
    pub(crate) subject: String,
}

/// What one Send/Receive took out of one folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pull {
    /// The local folder it was in.
    pub(crate) folder: String,
    pub(crate) stamp: String,
    /// The moment, seconds since 1970.
    pub(crate) at: i64,
    /// The first [`MAX_NAMED`] messages of `count`.
    pub(crate) mails: Vec<Held>,
    pub(crate) count: usize,
}

/// What a restore did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Restored {
    /// Back in the folder.
    pub(crate) back: u64,
    /// In the folder already.
    pub(crate) there: u64,
    /// Not on this computer: only the head of a big message was downloaded.
    pub(crate) missing: u64,
}

/// Where the holds of an account are, and where its Outbox is.
#[derive(Debug, Clone)]
pub(crate) struct Place {
    /// The account's mail folder.
    pub(crate) mail: MailStore,
    /// The account's own folder, which has the Outbox.
    pub(crate) account: MailStore,
}

/// The pulls that are held, newest first, at most [`MAX_PULLS`]. A pull whose record is empty is none.
///
/// # Errors
///
/// `removed/` cannot be listed.
pub(crate) fn list(place: &Place) -> std::io::Result<Vec<Pull>> {
    let mut found: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for key in place.mail.keys_checked(store::REMOVED_PREFIX)? {
        let mut parts = key.splitn(4, '/').skip(1);
        if let (Some(folder), Some(stamp), Some(file)) = (parts.next(), parts.next(), parts.next()) {
            found
                .entry((stamp.to_string(), folder.to_string()))
                .or_default()
                .push(file.to_string());
        }
    }
    let mut pulls = Vec::new();
    for ((stamp, folder), files) in found.into_iter().rev() {
        let Some(at) = moment(&stamp) else {
            continue;
        };
        let lines = lines_of(place, &folder, &stamp, &files);
        if lines.is_empty() {
            continue;
        }
        pulls.push(Pull {
            count: lines.len(),
            mails: lines.into_iter().take(MAX_NAMED).collect(),
            folder,
            stamp,
            at,
        });
        if pulls.len() == MAX_PULLS {
            break;
        }
    }
    Ok(pulls)
}

/// The moment a holding folder is named by; `None` for a name that is none.
fn moment(stamp: &str) -> Option<i64> {
    let secs = azlin::stamp_of(stamp).filter(|_| stamp.len() == 16)?;
    i64::try_from(secs).ok()
}

fn lines_of(place: &Place, folder: &str, stamp: &str, files: &[String]) -> Vec<Held> {
    if folder == OUTBOX_DIR {
        return files
            .iter()
            .filter(|file| file.ends_with(".json"))
            .filter_map(|file| {
                let entry = outbox_entry(place, stamp, file)?;
                Some(Held {
                    file: file.clone(),
                    from: entry.from,
                    subject: entry.subject,
                })
            })
            .collect();
    }
    read_record(place, folder, stamp)
        .unwrap_or_default()
        .into_iter()
        .map(|entry| Held {
            file: file_in(folder, &entry),
            from: entry.from,
            subject: entry.subject,
        })
        .collect()
}

fn outbox_entry(place: &Place, stamp: &str, file: &str) -> Option<OutboxEntry> {
    let bytes = place
        .mail
        .get(&format!("{}/{file}", store::removed_prefix(OUTBOX_DIR, stamp)))
        .ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// The lines of a pull's record.
fn read_record(place: &Place, folder: &str, stamp: &str) -> std::io::Result<Vec<IndexEntry>> {
    let key = format!("{}/{}", store::removed_prefix(folder, stamp), store::INDEX_FILE);
    match place.mail.get(&key) {
        Ok(bytes) => Ok(store::index_from_jsonl(&String::from_utf8_lossy(&bytes))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

/// The file of `entry` below the pull's folder, as [`azlin_sync::hold`] places it.
fn file_in(folder: &str, entry: &IndexEntry) -> String {
    let inside = format!("{}/", store::folder_prefix(folder));
    entry
        .path
        .strip_prefix(&inside)
        .unwrap_or_else(|| entry.path.rsplit('/').next().unwrap_or(&entry.path))
        .to_string()
}

/// Puts what the pull `stamp` took out of `folder` back: all of it, or the message of the held file
/// `only`. A message the folder has already is not filed twice, so a second press does nothing.
///
/// # Errors
///
/// The record, the folder's index or its state cannot be read, or something cannot be written.
pub(crate) fn restore(
    place: &Place,
    folder: &str,
    stamp: &str,
    only: Option<&str>,
    now: i64,
) -> std::io::Result<Restored> {
    let known = !folder.is_empty() && !folder.contains('/') && moment(stamp).is_some();
    if !known {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{folder}/{stamp} is no folder of removed mail"),
        ));
    }
    let held = store::removed_prefix(folder, stamp);
    let done = if folder == OUTBOX_DIR {
        restore_outbox(place, stamp, &held, only)?
    } else {
        restore_folder(place, folder, stamp, &held, only, now)?
    };
    // collapse-ok: an empty folder that stays holds nothing, and the sweep tidies it away.
    let _ = place.mail.remove_empty_folder(&held);
    Ok(done)
}

fn restore_folder(
    place: &Place,
    folder: &str,
    stamp: &str,
    held: &str,
    only: Option<&str>,
    now: i64,
) -> std::io::Result<Restored> {
    let mail = &place.mail;
    let mut done = Restored::default();
    let record = read_record(place, folder, stamp)?;
    let index_key = store::index_key(folder);
    let mut index = match mail.get(&index_key) {
        Ok(bytes) => store::index_from_jsonl(&String::from_utf8_lossy(&bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    let state_key = store::state_key(folder);
    let state = match mail.get(&state_key) {
        Ok(bytes) => String::from_utf8(bytes)
            .ok()
            .and_then(|text| FolderState::from_json(&text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let mut next = index
        .iter()
        .map(|entry| entry.uid)
        .filter(|uid| *uid >= send::LOCAL_UID_FLOOR)
        .max()
        .map_or(send::LOCAL_UID_FLOOR, |uid| uid.saturating_add(1));
    let mut kept = Vec::new();
    let mut taken = Vec::new();
    for entry in record {
        let file = file_in(folder, &entry);
        if only.is_some_and(|only| only != file) {
            kept.push(entry);
            continue;
        }
        let source = format!("{held}/{file}");
        if index.iter().any(|line| is_same(line, &entry)) {
            done.there += 1;
            taken.push(source);
            continue;
        }
        let bytes = match mail.get(&source) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                done.missing += 1;
                kept.push(entry);
                continue;
            }
            Err(e) => return Err(e),
        };
        let arrived = chrono::DateTime::parse_from_rfc3339(&entry.date).map_or(now, |date| date.timestamp());
        let (year, month) = message::year_month(arrived);
        let path = store::message_key(folder, year, month, next);
        mail.put(&path, &bytes)?;
        index.push(IndexEntry {
            uid: next,
            path,
            flags: entry
                .flags
                .iter()
                .filter(|flag| *flag != azlin_sync::HIDDEN_FLAG)
                .cloned()
                .collect(),
            // Mail written here: the next Send/Receive of an Azlin account puts it into the drive.
            remote: String::new(),
            on_drive_since: None,
            ..entry
        });
        next = next.saturating_add(1);
        done.back += 1;
        taken.push(source);
    }
    if done.back > 0 {
        mail.put(&index_key, store::index_to_jsonl(&index).as_bytes())?;
        let mut state = state.unwrap_or_else(|| {
            let display = crate::folders::Role::of_key(folder).label().unwrap_or(folder);
            FolderState::create(display, display, 0)
        });
        state.messages = index.len() as u64;
        mail.put(&state_key, state.to_json().as_bytes())?;
    }
    if !taken.is_empty() {
        let record_key = format!("{held}/{}", store::INDEX_FILE);
        if kept.is_empty() {
            // ARCH30-4: Why::Superseded: every message of it is in its folder.
            mail.delete(&record_key)?;
        } else {
            mail.put(&record_key, store::index_to_jsonl(&kept).as_bytes())?;
        }
        for file in taken {
            // ARCH30-4: Why::Superseded: the message is in its folder.
            mail.delete(&file)?;
        }
    }
    Ok(done)
}

/// Whether two lines are the same message: by the Message-ID, else by everything else they say.
fn is_same(a: &IndexEntry, b: &IndexEntry) -> bool {
    if a.message_id.is_empty() && b.message_id.is_empty() {
        return a.date == b.date && a.size == b.size && a.subject == b.subject && compose::same_address(&a.from, &b.from);
    }
    a.message_id == b.message_id
}

fn restore_outbox(place: &Place, stamp: &str, held: &str, only: Option<&str>) -> std::io::Result<Restored> {
    let mut done = Restored::default();
    let files: Vec<String> = place
        .mail
        .keys_checked(held)?
        .into_iter()
        .filter_map(|key| key.strip_prefix(&format!("{held}/")).map(str::to_string))
        .filter(|file| file.ends_with(".json") && only.is_none_or(|only| only == file))
        .collect();
    for file in files {
        let Some(entry) = outbox_entry(place, stamp, &file) else {
            done.missing += 1;
            continue;
        };
        let message = file.replace(".json", ".eml");
        let bytes = match place.mail.get(&format!("{held}/{message}")) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                done.missing += 1;
                continue;
            }
            Err(e) => return Err(e),
        };
        let row = format!("{OUTBOX_DIR}/{}.json", entry.id);
        if place.account.size_of(&row).is_some() {
            done.there += 1;
        } else {
            // The message first: an entry without its message is a lie.
            place.account.put(&format!("{OUTBOX_DIR}/{}.eml", entry.id), &bytes)?;
            place.account.put(&row, &place.mail.get(&format!("{held}/{file}"))?)?;
            done.back += 1;
        }
        // ARCH30-4: Why::Superseded: both are in the Outbox.
        place.mail.delete(&format!("{held}/{file}"))?;
        place.mail.delete(&format!("{held}/{message}"))?;
    }
    Ok(done)
}

#[cfg(test)]
#[path = "held_test.rs"]
mod held_test;
