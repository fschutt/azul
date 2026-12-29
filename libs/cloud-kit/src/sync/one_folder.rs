//! Two folders of the drive that this disk takes for one.
//!
//! A drive can have the folders `Strasse` and `Straße`. A Mac opens one folder for both names, and a Windows computer does so for `Design` and `design`. If
//! the files of both came into that folder, the next pass would find them all under one of the names. It would take the files of the other name for deleted,
//! and delete them on the drive for everybody.
//!
//! So the folder that is here stays the one that it is, and the other one stays on the drive: no file of it is written here, and nothing of it is changed or
//! deleted on the drive. The disk says which names are one ([`Ways`]). This is asked before the plan is made, because a plan can delete.

use std::collections::{BTreeMap, BTreeSet};

use azul_storage::beneath::{OtherName, Reached, Ways};

use super::{
    local::{BaseEntry, BaseFolder},
    names,
    problems::Code,
    RemoteIndex, Scan, SyncReport,
};

/// What a pass knows of both sides before its plan.
#[derive(Clone, Copy)]
pub(super) struct Sides<'a> {
    pub(super) scan: &'a Scan,
    pub(super) base: &'a BTreeMap<String, BaseEntry>,
    pub(super) base_folders: &'a BTreeMap<String, BaseFolder>,
    pub(super) remote: &'a RemoteIndex,
}

/// The folders of the drive for whose name this disk has another folder already, in the order of their names.
pub(super) fn find(ways: &Ways<'_>, policy: &names::Policy, sides: Sides<'_>) -> Vec<OtherName> {
    let here: BTreeSet<String> = sides.scan.dirs.iter().map(|key| names::nfc(key)).collect();
    // Nothing below one of these is looked at: it is not here, or it stays on the drive with the folder that it is in.
    let mut ends: BTreeSet<&str> = BTreeSet::new();
    let mut found = Vec::new();
    let mut known: Option<Known> = None;
    for folder in folders_of(sides.remote) {
        if here.contains(&names::nfc(folder)) {
            continue;
        }
        if folder.rsplit_once('/').is_some_and(|(above, _)| ends.contains(above)) {
            ends.insert(folder);
            continue;
        }
        // A name that the rules refuse is made nowhere, and a folder that cannot be opened gets no file: both have their own line in the report.
        let Ok(admitted) = names::admit_synced(policy, folder) else {
            ends.insert(folder);
            continue;
        };
        match ways.to_folder(&admitted) {
            // a folder that the rules of this computer leave out has no entry in the scan
            Ok(Reached::There(there)) if there.missing().is_empty() => {}
            Ok(Reached::There(_)) | Err(_) => {
                ends.insert(folder);
            }
            Ok(Reached::Other(other)) => {
                if !known.get_or_insert_with(|| Known::of(sides)).was_renamed_here(&other) {
                    ends.insert(folder);
                    found.push(other);
                }
            }
        }
    }
    found
}

/// The folders of the drive, each one after the folder that it is in.
fn folders_of(remote: &RemoteIndex) -> BTreeSet<&str> {
    let of_files = remote.files.keys().flat_map(|key| key.match_indices('/').map(move |(at, _)| &key[..at]));
    of_files.chain(remote.folders.keys().map(String::as_str)).collect()
}

/// The names that the last pass knew, and those of the drive, in one Unicode form.
struct Known {
    base: BTreeSet<String>,
    remote: BTreeSet<String>,
}

impl Known {
    fn of(sides: Sides<'_>) -> Known {
        let nfc = |key: &String| names::nfc(key);
        Known {
            base: sides.base.keys().chain(sides.base_folders.keys()).map(nfc).collect(),
            remote: sides.remote.files.keys().chain(sides.remote.folders.keys()).map(nfc).collect(),
        }
    }

    /// The person gave the folder `asked` its other name `here` since the last pass: `Docs` is `docs` now. This is one folder, and its new name goes up.
    fn was_renamed_here(&self, OtherName { asked, here }: &OtherName) -> bool {
        let Some(here) = here else { return false };
        has(&self.base, asked) && !has(&self.base, here) && !has(&self.remote, here)
    }
}

/// Whether `names` has the folder, or something in it.
fn has(names: &BTreeSet<String>, folder: &str) -> bool {
    let folder = names::nfc(folder);
    names.contains(&folder) || names.range(format!("{folder}/")..).next().is_some_and(|key| is_in(&folder, key))
}

fn is_in(folder: &str, key: &str) -> bool {
    key.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/'))
}

/// Takes the folder `asked` of the drive out of the pass, on both sides, and says so for each of its files.
pub(super) fn hold(other: &OtherName, sides: Sides<'_>, frozen: &mut BTreeSet<String>, report: &mut SyncReport) {
    let OtherName { asked, here } = other;
    let why = names::one_folder(asked, here.as_deref());
    let mut has_files = false;
    for key in sides.remote.files.keys().filter(|key| is_in(asked, key)) {
        has_files = true;
        if frozen.insert(key.clone()) {
            report.tell(Code::NameCollision, key, why.clone());
        }
    }
    // a folder with no file has the line itself
    if frozen.insert(asked.clone()) && !has_files {
        report.tell(Code::NameCollision, asked, why);
    }
    let folders = sides.remote.folders.keys().chain(sides.base_folders.keys());
    frozen.extend(folders.chain(sides.base.keys()).filter(|key| *key == asked || is_in(asked, key)).cloned());
    let Some(here) = here else { return };
    // Earlier versions brought the files of both folders here. One that came from the other folder is no new file of this one, so it does not go up.
    let came_here = |key: &String| key.strip_prefix(asked.as_str()).filter(|rest| rest.starts_with('/')).map(|rest| format!("{here}{rest}"));
    let files = sides.base.iter().filter(|(_, entry)| !entry.cloud_only).filter_map(|(key, _)| came_here(key));
    let is_new = |key: &String| sides.scan.files.contains_key(key) && !sides.base.contains_key(key) && !sides.remote.files.contains_key(key);
    frozen.extend(files.filter(is_new));
    let is_new = |key: &String| sides.scan.dirs.contains(key) && !sides.base_folders.contains_key(key) && !sides.remote.folders.contains_key(key);
    frozen.extend(sides.base_folders.keys().filter_map(came_here).filter(is_new));
}

#[cfg(test)]
#[path = "one_folder_test.rs"]
mod tests;
