//! The record that a synced folder has on a drive without a sync index ([`RECORD_FILE`]), as far as the drive itself changes it.
//!
//! The sync knows a folder by an id, so that a renamed folder is renamed on every computer, and is not deleted there and downloaded again. The record names the
//! id by the name of the folder. When a person renames the folder in the list of the drive, no sync runs. So the drive moves the entries of the record in the
//! same change ([`crate::EncryptedDrive`]). Without this the folder would have a new id under its new name.
//!
//! The sync reads and writes everything else of the record.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{checked::blake3_hex, names::RECORD_FILE};

/// The `format` of a sync index. The record has the same one.
pub const FORMAT: &str = "azcloud.sync-index";
/// The version that this code reads and writes.
pub const VERSION: u32 = 1;
/// The feature of an index with entries for folders.
pub const FOLDERS: &str = "folders";
/// The feature of an index with entries for links.
pub const LINKS: &str = "links";
/// The features that this code knows. A record with another one is of a newer version, and only that one changes it.
pub const KNOWN_FEATURES: &[&str] = &[FOLDERS, LINKS];

/// The id of a folder that no computer has named yet. Every computer makes the same one from the name of the folder.
#[must_use]
pub fn derived_folder_id(key: &str) -> String {
    let mut id = blake3_hex(format!("azcloud folder\n{key}").as_bytes());
    id.truncate(32);
    id
}

/// A record after a rename.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Renamed {
    Changed(Vec<u8>),
    /// It cannot be read, or a newer version wrote it. It stays as it is, and the next sync says so.
    NotOurs,
}

#[derive(Serialize, Deserialize)]
struct Record {
    format: String,
    version: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    features: Vec<String>,
    generation: u64,
    #[serde(default)]
    files: BTreeMap<String, Value>,
    #[serde(default)]
    deleted: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    folders: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    deleted_folders: BTreeMap<String, Value>,
    #[serde(flatten)]
    rest: BTreeMap<String, Value>,
}

#[derive(Serialize)]
struct FolderEntry {
    id: String,
    gen: u64,
    device: String,
}

/// The record of the synced folder in `above` (`""` is the whole drive, else it ends with `/`).
#[must_use]
pub fn place(above: &str) -> String {
    format!("{above}{RECORD_FILE}")
}

/// The folders that can have a record with an entry for both names of a renamed folder: the drive itself, and each folder that both are in. All names of folders end
/// with `/` here. The files of the sync itself (`.azlin/`) are in no record.
#[must_use]
pub fn above_both<'a>(from: &'a str, to: &str) -> Vec<&'a str> {
    let ends = from.match_indices('/').map(|(at, _)| at + 1).filter(|end| *end < from.len());
    let all = std::iter::once(0).chain(ends).map(|end| from.split_at(end).0);
    let is_file_of_the_sync = |name: &str| crate::names::Protected::in_bookkeeping(name);
    all.filter(|above| match (from.strip_prefix(*above), to.strip_prefix(*above)) {
        (Some(from), Some(to)) => !to.is_empty() && !is_file_of_the_sync(from) && !is_file_of_the_sync(to),
        _ => false,
    })
    .collect()
}

/// The record `bytes` after its folder `from` got the name `to`. `folders` are the folders that the drive has in `from`, and `from` itself. All names are the ones that
/// the record uses, without a `/` at the end.
#[must_use]
pub fn renamed(bytes: &[u8], from: &str, to: &str, folders: &BTreeSet<String>) -> Renamed {
    let Ok(mut record) = serde_json::from_slice::<Record>(bytes) else { return Renamed::NotOurs };
    let is_known = |feature: &String| KNOWN_FEATURES.contains(&feature.as_str());
    if record.format != FORMAT || record.version != VERSION || !record.features.iter().all(is_known) {
        return Renamed::NotOurs;
    }
    record.generation = record.generation.saturating_add(1);
    // Other computers know a folder without an entry by the id of its old name.
    for folder in folders.iter().filter(|folder| !record.folders.contains_key(*folder)).cloned().collect::<Vec<_>>() {
        let entry = FolderEntry { id: derived_folder_id(&folder), gen: record.generation, device: String::new() };
        let Ok(entry) = serde_json::to_value(entry) else { return Renamed::NotOurs };
        record.folders.insert(folder, entry);
    }
    if !record.features.iter().any(|feature| feature == FOLDERS) {
        record.features.push(FOLDERS.to_string());
    }
    // An entry that lies at the new name already is about a folder that is gone.
    for (entries, deleted) in [(&mut record.files, &mut record.deleted), (&mut record.folders, &mut record.deleted_folders)] {
        for (old, new) in with_new_names(entries, from, to) {
            if let Some(entry) = entries.remove(&old) {
                entries.insert(new, entry);
            }
        }
        // What was deleted in the folder before the rename. A computer that knows the folder by its old name still finds it there too.
        for (old, new) in with_new_names(deleted, from, to) {
            if let Some(entry) = deleted.get(&old).cloned() {
                deleted.insert(new, entry);
            }
        }
        deleted.retain(|key, _| !entries.contains_key(key));
    }
    match serde_json::to_vec_pretty(&record) {
        Ok(mut bytes) => {
            bytes.push(b'\n');
            Renamed::Changed(bytes)
        }
        Err(_) => Renamed::NotOurs,
    }
}

/// The names of `entries` in the folder `from`, and its own name, each with its new one.
fn with_new_names(entries: &BTreeMap<String, Value>, from: &str, to: &str) -> Vec<(String, String)> {
    let new = |key: &str| key.strip_prefix(from).filter(|rest| rest.is_empty() || rest.starts_with('/')).map(|rest| format!("{to}{rest}"));
    entries.keys().filter_map(|key| Some((key.clone(), new(key)?))).collect()
}

#[cfg(test)]
#[path = "folder_record_test.rs"]
mod tests;
