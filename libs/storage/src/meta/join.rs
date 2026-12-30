//! Two states of one drive index, each written without knowledge of the other, become one ([`join_states`]).
//!
//! Two devices that reach the same bucket take turns at the manifest, and each goes on from what the other wrote
//! ([`super::wal`]). A folder that a sync program carries between two computers is different. Example: Anna and Ben are
//! on two trains, and both work in the same space. Anna's computer adds "letter.txt" to its folder, Ben's adds
//! "plan.txt" to its own. At home the two folders become one again. Each had a manifest, and the sync program keeps one
//! of the two, say Ben's. The packs with Anna's change are in the folder, but the manifest does not name them, so
//! "letter.txt" is missing for everybody.
//!
//! That is why a device keeps a copy of the newest manifest it wrote. When another one lies in the folder, it calls
//! [`join_states`] with its copy. The two states are merged against the last state that both had:
//!
//! - a file that one side added is there afterwards, and so is a file that both added (the second one gets a name
//!   with the device's name in it, as in any other conflict of [`super::merge`]);
//! - a file that one side renamed or deleted is renamed or deleted, when the other side left it alone;
//! - a file that one side deleted and the other one changed stays, as the other one changed it.
//!
//! The result is written as a checkpoint whose number is above the numbers of both states. A device that has read either
//! of the two finds a newer state there, and reads on from the checkpoint.

use std::collections::HashSet;

use serde::de::DeserializeOwned;

use super::{
    bucket::Bucket,
    keys,
    merge::{merge_base, merge_trees, Conflict, Resolution, Side},
    objects::{Commit, ObjectId, Objects, Signature},
    pack::PackWriter,
    repo::{is_ancestor, remote_head, unpublished, MAIN},
    wal::{
        attempt_id, back_off, check_manifest, live_keys, open_json, seal_json, writable_max, Checkpoint, CheckpointRef,
        EntryKind, LogEntry, Manifest, MetaStore, PackRef, Packs, Retired, DEFAULT_ATTEMPTS, FORMAT, OBJECT_FORMAT,
    },
    MetaError, Sealer,
};
#[cfg(feature = "encryption")]
use super::{objects::Mode, pointer};
#[cfg(feature = "encryption")]
use crate::encrypted::IndexEntry;

/// What [`join_states`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Joined {
    /// The index in the bucket goes on from the state of this device.
    Follows,
    /// The index did not, and now it holds what both states had.
    Both,
    /// Objects that the state of this device needs are not in the bucket any more. Example: another device gave the drive a new
    /// key while it knew this state, and deleted what was sealed under the old key.
    Gone,
    /// Both states are older than the revision that the index had at least. The index is as it was.
    Older,
}

/// Whether `manifest`, the bytes of a manifest, is sealed under `key`.
#[must_use]
pub fn is_sealed_by<S: Sealer>(manifest: &[u8], key: &S) -> bool {
    open_json::<Manifest, S>(key, keys::MANIFEST, manifest).is_ok()
}

/// Brings `own`, the newest manifest that this device wrote, sealed under `own_key`, into the index that lies in `bucket`
/// under `key`. `device` is the name of this device: a second version of a file has it in its name. `floor` is the revision that
/// the index had at least.
///
/// The files that come from `own` still have their file keys under `own_key`
/// ([`crate::rotation::rewrap_index_with`] changes that).
///
/// # Errors
///
/// The errors of the bucket, and [`MetaError::Contended`] when other devices kept writing first. The next call can bring the
/// state of this device in then.
pub fn join_states<B: Bucket, O: Sealer, N: Sealer>(
    bucket: &B,
    (own, own_key): (&[u8], &O),
    key: &N,
    device: &str,
    floor: u64,
) -> Result<Joined, MetaError> {
    let Ok(own) = open_json::<Manifest, O>(own_key, keys::MANIFEST, own) else {
        return Ok(Joined::Gone);
    };
    if own.head_seq == 0 {
        return Ok(Joined::Follows);
    }
    for attempt in 1..=DEFAULT_ATTEMPTS {
        let Some((bytes, version)) = bucket.read(keys::MANIFEST)? else {
            return Err(MetaError::NoRepository);
        };
        let there: Manifest = open_json(key, keys::MANIFEST, &bytes)?;
        check_manifest(&there)?;
        if own.revision.max(there.revision) < floor {
            return Ok(Joined::Older);
        }
        if names_the_end_of(&there, &own) {
            return Ok(Joined::Follows);
        }
        let mut store = MetaStore::open(bucket, key, device)?;
        if store.manifest() != Some(&there) {
            continue;
        }
        let mut objects = Objects::new();
        for pack in &there.packs {
            store.fetch_pack(pack, &mut objects)?;
        }
        let published: HashSet<ObjectId> = objects.ids().copied().collect();
        let theirs = remote_head(store.state())?;
        let Some(mine) = end_of(bucket, own_key, &own)? else {
            return Ok(Joined::Gone);
        };
        add_packs_of(bucket, own_key, &own, &there, &mut objects)?;
        let found = head_of_both(&mut objects, mine, theirs, device, store.now())
            .and_then(|head| Ok((head, unpublished(&objects, &head, &published)?)));
        let (head, new) = match found {
            // The objects of the index in the bucket were all read, so this one is of this device's state.
            Err(MetaError::MissingObject { .. }) => return Ok(Joined::Gone),
            found => found?,
        };
        let is_above = there.revision >= own.revision && there.head_seq >= own.head_seq;
        if theirs == Some(head) && is_above {
            return Ok(Joined::Follows);
        }

        let seq = own.head_seq.max(there.head_seq).saturating_add(1);
        let now = store.now();
        let mut packs = there.packs.clone();
        match put_objects(&mut store, &objects, &new, seq) {
            Ok(written) => packs.extend(written),
            Err(MetaError::Raced { .. }) => {
                back_off(attempt);
                continue;
            }
            Err(e) => return Err(e),
        }
        let mut refs = store.state().refs.clone();
        refs.insert(MAIN.to_string(), head.to_hex());
        let checkpoint = Checkpoint {
            seq,
            refs,
            packs: packs.clone(),
            writer: device.to_string(),
            created_at: now,
        };
        let checkpoint_key = keys::checkpoint(seq, &attempt_id());
        match bucket.create(&checkpoint_key, &seal_json(key, &checkpoint_key, &checkpoint)?) {
            // The name has a random part: a conflict is this very write, sent again.
            Ok(_) | Err(MetaError::Conflict { .. }) => {}
            Err(MetaError::Raced { .. }) => {
                back_off(attempt);
                continue;
            }
            Err(e) => return Err(e),
        }
        let mut retired = there.retired.clone();
        let replaced = there.log.iter().map(|entry| &entry.key).chain(there.checkpoint.iter().map(|old| &old.key));
        retired.extend(replaced.map(|key| Retired { key: key.clone(), at: now }));
        let next = Manifest {
            format: FORMAT,
            object_format: OBJECT_FORMAT.to_string(),
            head_seq: seq,
            revision: own.revision.max(there.revision).saturating_add(1),
            checkpoint: Some(CheckpointRef { seq, key: checkpoint_key, created_at: now }),
            log: Vec::new(),
            packs,
            retired,
            writer: device.to_string(),
            updated_at: now,
        };
        match bucket.replace(keys::MANIFEST, &seal_json(key, keys::MANIFEST, &next)?, &version) {
            Ok(_) => return Ok(Joined::Both),
            // Another device was first, or this write landed and its answer was lost. The next round reads what lies there. What this
            // round wrote is named by no manifest then, and the sweep takes such objects away after a day.
            Err(MetaError::Conflict { .. } | MetaError::Raced { .. }) => back_off(attempt),
            Err(e) => return Err(e),
        }
    }
    Err(MetaError::Contended {
        attempts: DEFAULT_ATTEMPTS,
    })
}

/// Puts `own`, the newest manifest that this device wrote under `key`, in the place of the manifest with the version `version`, which belongs to the drive no
/// more. The caller has to know that. Example: a sync program put the index there that another computer wrote under the key from before.
///
/// `false`, and nothing is written, when `own` is older than the revision `floor`, or something that it names is not in the bucket.
///
/// # Errors
///
/// The errors of the bucket; [`MetaError::Conflict`] when another device wrote the manifest since `version`.
pub fn put_back<B: Bucket, S: Sealer>(
    bucket: &B,
    own: &[u8],
    key: &S,
    floor: u64,
    version: &str,
) -> Result<bool, MetaError> {
    let manifest: Manifest = open_json(key, keys::MANIFEST, own)?;
    check_manifest(&manifest)?;
    if manifest.revision < floor {
        return Ok(false);
    }
    for at in live_keys(&manifest) {
        if !bucket.exists(&at)? {
            return Ok(false);
        }
    }
    bucket.replace(keys::MANIFEST, own, version).map(|_| true)
}

/// Whether the names in `there` say already that it goes on from `own`: it names the newest log entry of `own`, whose name has a random part, or the same
/// checkpoint. (An index whose log was folded into a later checkpoint says neither. Then the commits decide.)
fn names_the_end_of(there: &Manifest, own: &Manifest) -> bool {
    if there.revision < own.revision {
        return false;
    }
    match own.log.last() {
        Some(newest) => there.log.iter().any(|entry| entry.key == newest.key),
        None => own.checkpoint.is_some() && there.checkpoint == own.checkpoint,
    }
}

/// The object `at`, when it is in the bucket and opens under `key`.
fn read_own<T: DeserializeOwned, B: Bucket, S: Sealer>(bucket: &B, key: &S, at: &str) -> Result<Option<T>, MetaError> {
    // collapse-ok: an object of the own state that does not open is as good as gone, and the caller answers `Joined::Gone`
    Ok(bucket.read(at)?.and_then(|(bytes, _)| open_json(key, at, &bytes).ok()))
}

/// The commit that the state `own` ends with; `None` when the objects that say so are gone.
fn end_of<B: Bucket, S: Sealer>(bucket: &B, key: &S, own: &Manifest) -> Result<Option<ObjectId>, MetaError> {
    for at in own.log.iter().rev() {
        let Some(entry) = read_own::<LogEntry, _, _>(bucket, key, &at.key)? else {
            return Ok(None);
        };
        // (An entry of a compaction moves no branch.)
        if entry.kind == EntryKind::Push {
            if let Some(update) = entry.updates.iter().find(|update| update.name == MAIN) {
                return Ok(update.new.as_deref().and_then(ObjectId::from_hex));
            }
        }
    }
    let Some(at) = &own.checkpoint else {
        return Ok(None);
    };
    let checkpoint = read_own::<Checkpoint, _, _>(bucket, key, &at.key)?;
    Ok(checkpoint.and_then(|checkpoint| checkpoint.refs.get(MAIN).and_then(|id| ObjectId::from_hex(id))))
}

/// Adds the objects of `own` to `objects`, as far as they are in the bucket.
///
/// A pack can be missing without a loss. Example: Anna's computer gave the drive a new key, sealed all packs again under it, and deleted the old ones. Ben's
/// state names some of the old ones, and their objects are in the new packs, which are in `objects` already.
fn add_packs_of<B: Bucket, S: Sealer>(
    bucket: &B,
    key: &S,
    own: &Manifest,
    there: &Manifest,
    objects: &mut Objects,
) -> Result<(), MetaError> {
    let packs = Packs::new(bucket, key);
    for pack in own.packs.iter().filter(|pack| there.packs.iter().all(|held| held.name != pack.name)) {
        match packs.fetch(pack, objects) {
            Ok(_) | Err(MetaError::Corrupt { .. } | MetaError::Sealed { .. }) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// The commit that has both `mine` and `theirs` behind it. It is one of the two, or a new one that merges them.
fn head_of_both(
    objects: &mut Objects,
    mine: ObjectId,
    theirs: Option<ObjectId>,
    device: &str,
    now: u64,
) -> Result<ObjectId, MetaError> {
    let Some(theirs) = theirs else {
        return Ok(mine);
    };
    if is_ancestor(objects, &mine, &theirs)? {
        return Ok(theirs);
    }
    if is_ancestor(objects, &theirs, &mine)? {
        return Ok(mine);
    }
    let base = match merge_base(objects, &mine, &theirs)? {
        Some(base) => Some(objects.commit(&base)?.tree),
        None => None,
    };
    let (my_tree, their_tree) = (objects.commit(&mine)?.tree, objects.commit(&theirs)?.tree);
    let before = objects.clone();
    let merged = merge_trees(objects, base.as_ref(), &my_tree, &their_tree, device, &mut |conflict: &Conflict| {
        decide(&before, conflict)
    })?;
    let by = Signature {
        name: device.to_string(),
        email: device.to_string(),
        time: i64::try_from(now).unwrap_or(0),
        offset_minutes: 0,
    };
    Ok(objects.write_commit(&Commit {
        tree: merged.tree,
        parents: vec![theirs, mine],
        author: by.clone(),
        committer: by,
        // Without `super::repo::MARKED`: a commit has that mark when its program has asked the list of what leaves the drive, and this one has
        // not. The drive keeps every old version for ninety days after a commit without the mark.
        message: String::from("Merge: two devices wrote without a connection\n"),
    }))
}

/// What becomes of a path that both states changed. After a new key every file has a new pointer, because the pointer holds the file's key wrapped by the
/// key of the drive. So a file counts as changed only when something else of it differs.
fn decide(objects: &Objects, conflict: &Conflict) -> Resolution {
    let is_same = |one: Side, other: Side| is_same_file(objects, one, other);
    if is_same(conflict.mine, conflict.theirs) || is_same(conflict.mine, conflict.base) {
        Resolution::TakeTheirs
    } else if is_same(conflict.theirs, conflict.base) {
        Resolution::KeepMine
    } else {
        Resolution::KeepBoth
    }
}

/// Whether both sides have the same file at a path, or neither has one. (Without the feature `encryption` the drive has no
/// file keys, and the same file has the same pointer.)
#[cfg(not(feature = "encryption"))]
fn is_same_file(_: &Objects, one: Side, other: Side) -> bool {
    one == other
}

/// Whether both sides have the same file at a path, or neither has one.
#[cfg(feature = "encryption")]
fn is_same_file(objects: &Objects, one: Side, other: Side) -> bool {
    if one == other {
        return true;
    }
    let (Some((Mode::File, one)), Some((Mode::File, other))) = (one, other) else {
        return false;
    };
    let entry = |id: &ObjectId| -> Option<IndexEntry> {
        // collapse-ok: a file that is no pointer (the policy of the drive) is the same file only when its bytes are, and `one == other` has compared those
        objects.blob(id).ok().and_then(|bytes| pointer::decode(bytes).ok())
    };
    let (Some(mut one), Some(other)) = (entry(&one), entry(&other)) else {
        return false;
    };
    if let (Some(one), Some(other)) = (one.object.as_mut(), other.object.as_ref()) {
        one.wrapped_key = other.wrapped_key.clone();
    }
    one == other
}

/// Writes the objects `ids` into packs that every reader takes ([`writable_max`]).
fn put_objects<B: Bucket, S: Sealer>(
    store: &mut MetaStore<B, S>,
    objects: &Objects,
    ids: &[ObjectId],
    seq: u64,
) -> Result<Vec<PackRef>, MetaError> {
    // Half of what a pack may weigh: the other half is room for the names of the objects and for the seal.
    let most = writable_max() / 2;
    let mut out = Vec::new();
    let (mut writer, mut weight) = (PackWriter::new(), 0);
    for id in ids {
        let size = objects.get(id).map_or(0, |(_, body)| body.len() as u64);
        if !writer.is_empty() && weight + size > most {
            out.push(store.put_pack(&writer, seq)?);
            (writer, weight) = (PackWriter::new(), 0);
        }
        writer.add_from(objects, id)?;
        weight += size;
    }
    if !writer.is_empty() {
        out.push(store.put_pack(&writer, seq)?);
    }
    Ok(out)
}

#[cfg(test)]
#[path = "join_test.rs"]
mod join_test;
