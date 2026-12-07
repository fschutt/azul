//! Two copies of one vault become one: the entry-level merge KeePassXC does ("Merge from
//! database"), by item id and modification time, with tombstones for deletions. Pure: no database,
//! no clock, no randomness; the same two inputs give the same output on every device, whichever
//! side calls itself local.
//!
//! WHEN IT RUNS. Two devices edit the same vault file and AzDrive syncs it: one device's save
//! lands on a file that the other device saved since. The device that finds it (its copy of the
//! file's fingerprint differs from the file on disk, or the folder holds a "conflicted copy" of the
//! vault) opens the other file with the same data key, merges, and writes the result; the other
//! device finds the merged file at its next save or its next look. Nothing is asked of the user.
//!
//! THE RULES, per item id:
//! 1. in both, equal: kept;
//! 2. in both, different: the newer `modified` wins; the same `modified` is decided by the larger
//!    digest, so both devices pick the same one. The loser is kept in the item's versions (at most
//!    [`crate::db::VERSIONS_KEPT`] per item): no edit is lost, a wrong clock costs a click, not data;
//! 3. in one side only: kept, unless the other side deleted it (a tombstone) at or after the item's
//!    `modified`: an edit made after the deletion wins over the deletion, a deletion made after the
//!    last edit wins over the item (and the item goes);
//! 4. tombstones: both sides', the later time of an id; one is dropped when its item survives with
//!    a later `modified`.
//!
//! The vault's name and the dates: the side saved last decides the name; `created` is the earlier.
//! Settings: per key, the later `modified`, the same time decided by the larger value.
//!
//! What a merge cannot know: a deletion on a device that never synced the item's later edit looks
//! like a deletion after the last edit it knows; that edit comes back as a version of nothing. Wall
//! clocks are the devices' own: a device whose clock is a day late loses ties to a day, which the
//! versions make harmless.

use std::collections::BTreeMap;

use crate::db::{item_digest, EntryVersion, Setting, VaultData};
use crate::model::Item;

/// What a merge did, for a sentence in the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct MergeReport {
    /// Items only the other side had, now here.
    pub added: usize,
    /// Items the other side had newer, now here (the older copy is a version).
    pub updated: usize,
    /// Items this side had newer or equal.
    pub kept: usize,
    /// Items the other side deleted, now gone here.
    pub deleted: usize,
    /// Items that were different and decided by the rules (`added` and `kept` apart).
    pub conflicts: usize,
}

impl MergeReport {
    /// Whether the merge changed anything on this side.
    #[must_use]
    pub fn changed(&self) -> bool {
        self.added + self.updated + self.deleted > 0
    }
}

fn version_of(item: &Item) -> EntryVersion {
    EntryVersion {
        entry_id: item.id.clone(),
        modified: item.modified,
        body: serde_json::to_string(item).unwrap_or_default(),
    }
}

/// `local` and `remote` as one vault. `local` is the side whose order and name win a tie; the
/// result does not depend on which is which, except for that order.
#[must_use]
pub fn merge(local: VaultData, remote: VaultData) -> (VaultData, MergeReport) {
    let mut report = MergeReport::default();
    let mut deleted: BTreeMap<String, u64> = local.deleted.clone();
    for (id, when) in &remote.deleted {
        let at = deleted.entry(id.clone()).or_insert(*when);
        *at = (*at).max(*when);
    }
    let mut versions: Vec<EntryVersion> = local.versions.clone();
    for v in &remote.versions {
        if !versions
            .iter()
            .any(|w| w.entry_id == v.entry_id && w.modified == v.modified && w.body == v.body)
        {
            versions.push(v.clone());
        }
    }

    let remote_items: BTreeMap<&str, &Item> =
        remote.vault.items.iter().map(|i| (i.id.as_str(), i)).collect();
    let local_ids: BTreeMap<&str, &Item> =
        local.vault.items.iter().map(|i| (i.id.as_str(), i)).collect();
    let mut items: Vec<Item> = Vec::new();

    for item in &local.vault.items {
        match remote_items.get(item.id.as_str()) {
            Some(other) if **other == *item => {
                report.kept += 1;
                items.push(item.clone());
            }
            Some(other) => {
                report.conflicts += 1;
                let remote_wins = (other.modified, item_digest(other)) > (item.modified, item_digest(item));
                if remote_wins {
                    versions.push(version_of(item));
                    items.push((*other).clone());
                    report.updated += 1;
                } else {
                    versions.push(version_of(other));
                    items.push(item.clone());
                    report.kept += 1;
                }
            }
            None => match remote.deleted.get(&item.id) {
                Some(when) if *when >= item.modified => report.deleted += 1,
                _ => {
                    report.kept += 1;
                    items.push(item.clone());
                }
            },
        }
    }
    for item in &remote.vault.items {
        if local_ids.contains_key(item.id.as_str()) {
            continue;
        }
        match local.deleted.get(&item.id) {
            Some(when) if *when >= item.modified => {}
            _ => {
                report.added += 1;
                items.push(item.clone());
            }
        }
    }
    items.sort_by(|a, b| a.id.cmp(&b.id));
    // A tombstone whose item survived with a later edit is not one any more.
    for item in &items {
        if deleted.get(&item.id).is_some_and(|when| *when < item.modified) {
            deleted.remove(&item.id);
        }
    }
    // A version that is the item as it is now is not worth keeping. (A tie keeps the loser: the
    // same id and the same time, another body.)
    versions.retain(|v| {
        !items
            .iter()
            .any(|i| i.id == v.entry_id && i.modified == v.modified && version_of(i).body == v.body)
    });

    let local_newer = local.vault.modified >= remote.vault.modified;
    let (name, id) = if local_newer {
        (local.vault.name.clone(), local.vault.id.clone())
    } else {
        (remote.vault.name.clone(), remote.vault.id.clone())
    };
    let mut settings: BTreeMap<String, Setting> = local.settings.clone();
    for (key, theirs) in &remote.settings {
        match settings.get(key) {
            Some(mine) if (mine.modified, &mine.value) >= (theirs.modified, &theirs.value) => {}
            _ => {
                settings.insert(key.clone(), theirs.clone());
            }
        }
    }
    let vault = crate::model::Vault {
        id,
        name,
        items,
        created: local.vault.created.min(remote.vault.created),
        modified: local.vault.modified.max(remote.vault.modified),
    };
    (
        VaultData {
            vault,
            deleted,
            versions,
            settings,
        },
        report,
    )
}
