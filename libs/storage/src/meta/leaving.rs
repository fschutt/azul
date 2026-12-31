//! What leaves a drive for good, and when (feature `encryption`): the list, the days and the delete.
//!
//! An encrypted drive keeps every version of every file for [`RETENTION`](super::RETENTION)`.versions`
//! (ninety days). What nothing names after that is only space, and the reclaimer ([`super::reclaim`])
//! takes it out of the bucket. This module is the part of it that has a memory: one small sealed object
//! beside the index ([`keys::LEAVING`]) that the drive's devices share.
//!
//! # How the days are counted
//!
//! A commit carries the date of the device that made it, and a device's clock can be a year behind. So the
//! date alone makes nothing old. Each round writes down which state of the drive it saw and when
//! ([`Seen`]); the time is the storage's, and this device's clock has to agree with it. A change is old when
//! a state that has it was seen that long ago. A drive's first delete comes ninety days after its first round.
//!
//! # The list
//!
//! A week before a version is past its time it goes on the list ([`Leaving::listed`]). It is still there
//! and can still be restored like every version of the last ninety days; what is restored comes off the
//! list with the next round. [`keep`] holds back everything for ninety more days.
//!
//! # The delete, and who may be in its way
//!
//! The manifest is the one place where the devices of a drive agree. A round deletes in this order:
//!
//! 1. the objects are written down as [`Leaving::going`];
//! 2. the fence: the manifest goes up by one revision, and only from the revision the history was read at.
//!    If it moved, the history is read again, and what it names now is not deleted;
//! 3. the drive's links are read again; what a link opens is not deleted;
//! 4. the objects are deleted, with a look at the kill switch, the lease and the manifest between batches;
//! 5. what the storage said is deleted comes off the list, and nothing else ever does.
//!
//! Step 5 is what makes a late delete harmless. A delete can be sent and arrive much later: a proxy held it, the
//! program ended before it heard the answer, the request was sent twice. An object's id is random and new for
//! every upload, also of the same bytes, so an old delete never meets a new file. It could only meet its own
//! object, come back to life - and nothing that was ever going comes back: it stays written down until the
//! storage has said that it is gone, nobody may name it before that, and after that it is not there to be named.
//! The one that can bring it back is the storage itself, when it puts the whole drive back to an older copy: it
//! has to refuse what was signed before that.
//!
//! A device that puts an old version back ([`refuse_gone`]) reads the manifest, then this list, then looks
//! whether the object is there, and then swaps the manifest. If it read the list before step 1, its swap
//! starts from a revision that step 2 has passed, so it fails and the device looks again. If it read the
//! list after step 1, it sees that the object is going. A link ([`crate::sharing::share`]) writes down what
//! it opens first and then looks whether the drive still names it: step 3 sees the link, or the link sees
//! that the file is gone. A device may stop or sleep anywhere in between.
//!
//! A program from before this list knows nothing of it. Its commits have no mark
//! ([`super::repo::MARKED`]), and a drive that has such a commit in its last ninety days is not deleted
//! from ([`super::Hold::OlderProgram`]).
//!
//! # What the storage sees
//!
//! One object of a few kilobytes, padded to steps of 4 KiB, once a day; and which objects are deleted. Those
//! are named by random ids and deleted in the order of their ids: what they were called, and which of a day's
//! deletes belonged together, stays in the drive. The storage does see the days: what one day's changes
//! released leaves about ninety days later on one day.
//!
//! A storage that serves an older list than the one it was given can undo a [`keep`]. It could as well delete
//! the objects itself; nothing leaves before its ninety days either way.

pub(crate) mod packs;

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use super::{
    bucket::{Bucket, Version},
    keys,
    objects::{Mode, ObjectId as GitId, Objects},
    pointer,
    reclaim::{
        analyse_since, check_clock, pack_bytes_of, remove_reclaimable, restorable_by, Analysis,
        Caps, Gate, Judge, LiveObjects, Mark, NotYet, Proof, ReclaimMode, ReclaimOptions,
        ReclaimReport, ServerClock, Switch, LEASE_SECS, SKEW_SECS,
    },
    repo::MetaRepo,
    seal::Sealer,
    shard,
    tree::{entry_at, Change},
    wal::{open_json, seal_json, LeaseGuard, Looked, Packs, MAINTENANCE},
    MetaError,
};
use crate::{
    crypto::{
        share::{share_of_manifest_key, share_of_note_key, SHARES_PREFIX},
        KeyId, ObjectId,
    },
    time::Stopwatch,
};

const DAY: u64 = 86_400;

/// How long what leaves stands on the list before it is deleted (seconds): a week.
pub const LIST: u64 = 7 * DAY;

/// How long the note of a link counts that has no link beside it (seconds). The link is written right after its
/// note, but the computer may sleep in between: for longer than a version is kept the note holds what it names.
const LONE_NOTE: u64 = 100 * DAY;

/// How long an upload that no change ever named waits before it is deleted, from the first round that
/// saw it (seconds). Longer than a cut upload can be resumed ([`crate::multipart::STALE_AFTER_SECS`]).
pub const UNNAMED: u64 = 14 * DAY;

/// The version of the list this program writes.
const FORMAT: u32 = 1;

/// The states of the drive are written down at most this often (seconds).
const SEE_EVERY: u64 = 20 * 3_600;

/// How many batches ([`Caps::batch`]) of objects are going at one time. Between two lots the round looks whether
/// somebody asked to keep the rest.
const LOT_BATCHES: usize = 10;

/// The unnamed uploads the list takes.
const UNNAMED_MAX: usize = 10_000;

/// The files [`Leaves::files`] names.
pub const FILES_MAX: usize = 1_000;

/// Attempts to write the list while other devices write it too.
const WRITE_ATTEMPTS: u32 = 8;

/// Attempts to pass the fence while other devices change the drive.
const FENCE_ATTEMPTS: u32 = 8;

/// The sizes of the list and of a link's note are multiples of this.
const PAD: usize = 4_096;

/// What fills a value up to the next multiple of [`PAD`]: `value` is what is written, with an empty `pad`.
fn padding<T: Serialize>(value: &T) -> String {
    // The brackets, the name and the quotes of `pad` count too; a few bytes more or less do not matter.
    let len = serde_json::to_vec(value).map_or(0, |bytes| bytes.len()) + 9;
    "0".repeat(len.next_multiple_of(PAD) - len)
}

/// A state of the drive that a round saw, and when: by the storage's clock and this device's, which
/// agreed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    /// Seconds since 1970.
    pub at: u64,
    /// The drive's head then (a commit, hex).
    pub head: String,
}

impl Seen {
    /// The commit, if it reads as one.
    pub(crate) fn commit(&self) -> Option<GitId> {
        GitId::from_hex(&self.head)
    }
}

/// An object on the list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    /// The data object's id (hex).
    pub object: String,
    /// Its bytes in the bucket.
    #[serde(default)]
    pub bytes: u64,
    /// Since when it is on the list (seconds since 1970). 0: no round has seen it there yet.
    #[serde(default)]
    pub since: u64,
}

impl Item {
    fn id(&self) -> Option<ObjectId> {
        ObjectId::from_hex(&self.object)
    }
}

/// How far the history was read for the list ([`Mark`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct ReadUpTo {
    time: u64,
    commit: String,
}

/// The list of what leaves a drive, as its devices share it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Leaving {
    #[serde(default)]
    format: u32,
    /// The restore of the drive the list was made after ([`MetaRepo::restore_epoch`]).
    #[serde(default)]
    epoch: u64,
    /// The manifest's revision at the last round.
    #[serde(default)]
    revision: u64,
    /// The states of the drive the rounds saw, oldest first.
    #[serde(default)]
    pub seen: Vec<Seen>,
    /// What every change up to here released is on the list, or gone, or named again.
    #[serde(default)]
    read: Option<ReadUpTo>,
    /// What leaves next. Nothing of it is deleted before it was here for [`LIST`].
    #[serde(default)]
    pub listed: Vec<Item>,
    /// What is being deleted: nobody may name it again. An object is here from before its first delete is sent
    /// until the storage has said that it is gone.
    #[serde(default)]
    pub going: Vec<Item>,
    /// Uploads that no change named: their writer stopped, or was refused.
    #[serde(default)]
    pub unnamed: Vec<Item>,
    /// Nothing leaves before this time (seconds since 1970): somebody asked to keep it.
    #[serde(default)]
    pub keep_until: u64,
    /// When the last round looked at the drive (seconds since 1970).
    #[serde(default)]
    looked: u64,
    /// The links without a note, and the earliest date a round saw on each. A drive that moves to another
    /// server has new dates on all its objects.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    links: BTreeMap<String, u64>,
    /// Nothing: fills the object up to a multiple of [`PAD`].
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pad: String,
}

/// What the bucket holds of a drive's list.
pub(crate) enum Found {
    /// The list (an empty one when there is none, or when it does not open with this key: the days are
    /// counted anew then, which deletes nothing sooner), and the version it was read at.
    Here(Leaving, Option<Version>),
    /// A list of a newer version of the program.
    Newer,
}

impl Found {
    /// Whether there is a list and it did not open with this key.
    fn is_sealed(list: &Leaving, version: Option<&Version>) -> bool {
        version.is_some() && list.format == 0
    }
}

impl Leaving {
    /// The list in `bucket`.
    ///
    /// # Errors
    ///
    /// The bucket's.
    pub(crate) fn find<B: Bucket + ?Sized, S: Sealer + ?Sized>(
        bucket: &B,
        sealer: &S,
    ) -> Result<Found, MetaError> {
        let Some((bytes, version)) = bucket.read(keys::LEAVING)? else {
            return Ok(Found::Here(Leaving::default(), None));
        };
        // collapse-ok: a list that does not open is an empty one: every day is counted again, and what was
        // going is found again. Nothing is deleted sooner for it.
        let value =
            open_json::<serde_json::Value, S>(sealer, keys::LEAVING, &bytes).unwrap_or_default();
        let format = value.get("format").and_then(serde_json::Value::as_u64);
        if format.is_some_and(|format| format > u64::from(FORMAT)) {
            return Ok(Found::Newer);
        }
        let list = serde_json::from_value::<Leaving>(value).unwrap_or_default();
        Ok(Found::Here(list, Some(version)))
    }

    /// Writes the list over the version `known` it was read at (none: there was no list). `Ok(false)`:
    /// another device was first, and nothing was written.
    ///
    /// # Errors
    ///
    /// The bucket's. The write may have landed then.
    fn write<B: Bucket + ?Sized, S: Sealer + ?Sized>(
        &mut self,
        bucket: &B,
        sealer: &S,
        known: &mut Option<Version>,
    ) -> Result<bool, MetaError> {
        self.format = FORMAT;
        self.pad.clear();
        self.pad = padding(self);
        let sealed = seal_json(sealer, keys::LEAVING, self)?;
        let written = match known.as_deref() {
            Some(known) => bucket.replace(keys::LEAVING, &sealed, known),
            None => bucket.create(keys::LEAVING, &sealed),
        };
        match written {
            Ok(version) => {
                // A bucket that does not say the new version is asked for it.
                *known = match version {
                    Some(version) => Some(version),
                    None => bucket.read(keys::LEAVING)?.map(|(_, version)| version),
                };
                Ok(true)
            }
            Err(MetaError::Conflict { .. } | MetaError::Raced { .. }) => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Changes the list in `bucket` with `change`, again when another device was first. `change` says
    /// whether there is anything to write.
    ///
    /// # Errors
    ///
    /// `Unsupported` for a list of a newer version, `Contended` when others kept being first, the bucket's.
    pub(crate) fn update<B: Bucket + ?Sized, S: Sealer + ?Sized>(
        bucket: &B,
        sealer: &S,
        change: &mut dyn FnMut(&mut Leaving) -> bool,
    ) -> Result<(), MetaError> {
        for _ in 0..WRITE_ATTEMPTS {
            let Found::Here(mut list, mut version) = Leaving::find(bucket, sealer)? else {
                return Err(MetaError::Unsupported(NotYet::NewerList.to_string()));
            };
            if Found::is_sealed(&list, version.as_ref()) {
                // A device that missed a change of the drive's key would else begin a list of its own over the
                // drive's, and say that it did what it was asked.
                return Err(MetaError::Sealed {
                    key: keys::LEAVING.to_string(),
                    reason: String::from("the list of what leaves the drive"),
                    other_key: true,
                });
            }
            if !change(&mut list) || list.write(bucket, sealer, &mut version)? {
                return Ok(());
            }
        }
        Err(MetaError::Contended {
            attempts: WRITE_ATTEMPTS,
        })
    }

    /// Forgets the days and the list. A wish to keep stays, and what is known of the links. An upload nobody
    /// named waits its whole time again: the drive that is there now may be another one than it was given up in.
    fn start_again(&mut self) {
        for item in &mut self.unnamed {
            item.since = 0;
        }
        *self = Leaving {
            keep_until: self.keep_until,
            looked: self.looked,
            links: std::mem::take(&mut self.links),
            going: std::mem::take(&mut self.going),
            unnamed: std::mem::take(&mut self.unnamed),
            ..Leaving::default()
        };
    }

    /// Gives the links without a note the earliest date a round ever saw on them, and remembers it.
    pub(crate) fn date_links(&mut self, links: &mut Linked) {
        for (id, made) in &mut links.without_note {
            if let Some(first) = self.links.get(id) {
                *made = (*made).min(*first);
            }
        }
        self.links = links.without_note.clone();
    }

    fn mark(&self) -> Option<Mark> {
        let read = self.read.as_ref()?;
        Some(Mark {
            time: read.time,
            id: GitId::from_hex(&read.commit)?,
        })
    }

    /// The drive was at `head` at `now`.
    fn see(&mut self, now: u64, head: &GitId) {
        let head = head.to_hex();
        let new = self
            .seen
            .last()
            .is_none_or(|last| last.head != head && now >= last.at.saturating_add(SEE_EVERY));
        if new {
            self.seen.push(Seen { at: now, head });
        }
    }

    /// Forgets the states that say nothing more than the one after them: those before the last state that is
    /// old anyway (`start` is where the versions that are kept begin) and that the reading has passed. The
    /// changes they had get the date of that one, which is old too.
    fn forget_old_states(&mut self, start: u64) {
        let Some(read) = self.read.as_ref() else {
            return;
        };
        let limit = start.min(read.time);
        if let Some(last) = self.seen.iter().rposition(|state| state.at < limit) {
            self.seen.drain(..last);
        }
    }

    /// When `item` leaves.
    fn leaves_at(&self, item: &Item, list: u64) -> u64 {
        item.since.saturating_add(list).max(self.keep_until)
    }

    /// Every object on its way out.
    fn going_ids(&self) -> HashSet<ObjectId> {
        self.going.iter().filter_map(Item::id).collect()
    }
}

// ==== What a link opens ====

/// What the links of a drive open.
#[derive(Debug, Default)]
pub(crate) struct Linked {
    /// The objects the notes beside the links name.
    objects: HashSet<ObjectId>,
    /// The links that have no note this program can read, and when each was made: what the drive had since then
    /// may be what it opens.
    pub(crate) without_note: BTreeMap<String, u64>,
    /// The notes that have stood alone for longer than [`LONE_NOTE`].
    alone: Vec<String>,
}

/// The note beside a link's list of files ([`crate::crypto::share::note_key`]): the objects it opens,
/// sealed with the DRIVE's key. The list itself opens with the link's key, which the drive does not keep.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct LinkNote {
    /// The data objects (hex).
    pub objects: Vec<String>,
    /// When the link ends (seconds since 1970).
    #[serde(default)]
    pub expires: Option<u64>,
    /// Nothing: fills the note up to a multiple of [`PAD`], so that its size does not count the files.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub pad: String,
}

impl LinkNote {
    /// The note as it lies in the bucket under `key`.
    ///
    /// # Errors
    ///
    /// The cipher's.
    pub(crate) fn seal<S: Sealer + ?Sized>(
        &self,
        sealer: &S,
        key: &str,
    ) -> Result<Vec<u8>, MetaError> {
        let mut note = self.clone();
        note.pad.clear();
        note.pad = padding(&note);
        seal_json(sealer, key, &note)
    }
}

/// What the links in `bucket` open at `now`.
fn linked<B: Bucket + ?Sized, S: Sealer + ?Sized>(
    bucket: &B,
    sealer: &S,
    now: u64,
) -> Result<Linked, MetaError> {
    let mut links: BTreeMap<KeyId, Option<u64>> = BTreeMap::new();
    let mut notes: BTreeMap<KeyId, (String, Option<u64>)> = BTreeMap::new();
    for listed in bucket.list_keys(SHARES_PREFIX)? {
        if let Some(id) = share_of_manifest_key(&listed.key) {
            links.insert(id, listed.modified);
        } else if let Some(id) = share_of_note_key(&listed.key) {
            notes.insert(id, (listed.key, listed.modified));
        }
    }
    let mut out = Linked::default();
    for (id, (key, modified)) in &notes {
        // The note is written before the link: one that stands alone is a link being made, or what is left
        // of one that was taken back.
        let made_now = modified.is_none_or(|at| at.saturating_add(LONE_NOTE) > now);
        if !links.contains_key(id) && !made_now {
            out.alone.push(key.clone());
            continue;
        }
        let Some((bytes, _)) = bucket.read(key)? else {
            continue;
        };
        // collapse-ok: a note that does not open is no note, and its link holds back everything the drive had
        // since it was made.
        let Ok(note) = open_json::<LinkNote, S>(sealer, key, &bytes) else {
            continue;
        };
        let ids: Option<HashSet<ObjectId>> = note
            .objects
            .iter()
            .map(|hex| ObjectId::from_hex(hex))
            .collect();
        let Some(ids) = ids else {
            continue;
        };
        links.remove(id);
        if note.expires.is_none_or(|end| end.saturating_add(DAY) > now) {
            out.objects.extend(ids);
        }
    }
    out.without_note = links
        .into_iter()
        .map(|(id, made)| (id.to_hex(), made.unwrap_or(0)))
        .collect();
    Ok(out)
}

impl Linked {
    /// When the oldest link without a note was made.
    fn since(&self) -> Option<u64> {
        self.without_note.values().copied().min()
    }
}

// ==== The round ====

/// The time both clocks say (the earlier of the two), or that they do not agree.
fn agreed(policy: ServerClock, device: u64, server: Option<u64>) -> Result<u64, NotYet> {
    match (policy, server) {
        (ServerClock::Unchecked, _) => Ok(device),
        (ServerClock::Required, Some(server)) if server.abs_diff(device) <= SKEW_SECS => {
            Ok(device.min(server))
        }
        (ServerClock::Required, _) => Err(NotYet::Clock { device, server }),
    }
}

/// The two times a round cuts the history at.
struct Span {
    /// The versions that are kept begin here.
    keep: u64,
    /// What was released before this goes on the list.
    soon: u64,
}

impl Span {
    /// `now` is the time both clocks say. A link that has no note holds back everything the drive had since
    /// a day before it was made.
    fn of(options: &ReclaimOptions, now: u64, links: &Linked) -> Span {
        let versions = options.retention.versions.as_secs();
        let linked = links.since().map(|made| made.saturating_sub(DAY));
        let and_linked = |at: u64| linked.map_or(at, |linked| at.min(linked));
        // A retention of nothing keeps no state but the head.
        let before = |secs: u64| {
            if versions == 0 {
                u64::MAX
            } else {
                now.saturating_sub(secs)
            }
        };
        Span {
            keep: and_linked(before(versions)),
            soon: and_linked(before(versions.saturating_sub(list_secs(options)))),
        }
    }
}

/// How long what leaves is on the list before.
fn list_secs(options: &ReclaimOptions) -> u64 {
    match options.proof {
        Proof::Seen => LIST,
        #[cfg(test)]
        Proof::Commits => 0,
    }
}

/// The states the days are counted by; `None`: by the dates of the commits.
fn seen_of<'a>(options: &ReclaimOptions, seen: &'a [Seen]) -> Option<&'a [Seen]> {
    match options.proof {
        Proof::Seen => Some(seen),
        #[cfg(test)]
        Proof::Commits => None,
    }
}

/// One round of a drive whose reclaimer deletes, on `repo`'s copy as it was pulled and read whole just
/// now: counts the days, brings the list up to date, asks `judge`, and with a licence deletes what is past
/// its time.
///
/// # Errors
///
/// The repository's or the bucket's; a round that stops on a decision is a report with `stopped`.
pub(crate) fn round<B: Bucket, S: Sealer>(
    repo: &mut MetaRepo<B, S>,
    options: &ReclaimOptions,
    judge: &mut Judge<'_>,
) -> Result<ReclaimReport, MetaError> {
    let mut report = ReclaimReport::none(ReclaimMode::Shadow);
    if repo.head().is_none() {
        return Ok(report);
    }
    // The lease first: one device tidies at a time, and the date of the lease is the storage's clock now.
    let Some(mut guard) = lease(repo, &mut report)? else {
        return Ok(report);
    };
    let done = round_under(repo, &mut guard, options, judge, &mut report);
    let released = repo.store_mut().release_lease(guard);
    done?;
    released?;
    Ok(report)
}

/// The maintenance lease; `None` (and the report says so) when another device holds it.
fn lease<B: Bucket, S: Sealer>(
    repo: &mut MetaRepo<B, S>,
    report: &mut ReclaimReport,
) -> Result<Option<LeaseGuard>, MetaError> {
    match repo.store_mut().acquire_lease(MAINTENANCE, LEASE_SECS) {
        Ok(guard) => Ok(Some(guard)),
        Err(MetaError::LeaseHeld { .. }) => {
            report.stopped = Some(NotYet::Lease);
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

fn round_under<B: Bucket, S: Sealer>(
    repo: &mut MetaRepo<B, S>,
    guard: &mut LeaseGuard,
    options: &ReclaimOptions,
    judge: &mut Judge<'_>,
    report: &mut ReclaimReport,
) -> Result<(), MetaError> {
    let device_now = repo.store().now();
    let started = Stopwatch::start();
    let server = repo
        .store()
        .bucket()
        .modified_of(&keys::lease(MAINTENANCE))
        .ok()
        .flatten();
    let clock = agreed(options.server_clock, device_now, server);
    let now = clock.as_ref().copied().unwrap_or(device_now);

    let found = Leaving::find(repo.store().bucket(), repo.store().sealer())?;
    let Found::Here(mut list, mut version) = found else {
        report.stopped = Some(NotYet::NewerList);
        return Ok(());
    };
    if repo.store().state().revision < list.revision {
        // Another device's round came after the copy was read: read it again. A drive that is behind its own
        // list even then was put back to an older state.
        repo.pull()?;
        repo.fetch_all()?;
    }
    let revision = repo.store().state().revision;
    let epoch = repo.restore_epoch();
    if epoch < list.epoch {
        report.stopped = Some(NotYet::Restored);
        return Ok(());
    }
    if epoch > list.epoch || revision < list.revision {
        list.start_again();
    }
    list.epoch = epoch;
    let Some(head) = repo.head() else {
        return Ok(());
    };

    let mut links = match linked(repo.store().bucket(), repo.store().sealer(), now) {
        Ok(links) => links,
        Err(e) => {
            report.stopped = Some(NotYet::unreadable("the drive's links", e));
            return Ok(());
        }
    };
    list.date_links(&mut links);
    report.link_since = links.since();
    let span = Span::of(options, now, &links);

    // What goes on the list, and what the versions that are kept name.
    let mut caps = options.caps;
    caps.objects = caps
        .objects
        .saturating_sub(list.listed.len() + list.going.len());
    let look = |list: &Leaving, start: u64, live_only: bool| {
        analyse_since(
            repo.objects(),
            &head,
            now,
            start,
            seen_of(options, &list.seen),
            list.mark().as_ref(),
            &caps,
            live_only,
        )
    };
    let mut looked = look(&list, span.soon, caps.objects == 0);
    if matches!(looked, Err(NotYet::Rewritten)) {
        list.start_again();
        list.epoch = epoch;
        looked = look(&list, span.soon, false);
    }
    let both = looked.and_then(|soon| Ok((soon, look(&list, span.keep, true)?)));
    let (mut soon, kept) = match both {
        Ok(both) => both,
        Err(why) => {
            report.stopped = Some(why);
            return Ok(());
        }
    };
    soon.revision = revision;
    soon.started = started;
    // What the restore dialog still offers, derived its own way, against the versions that are kept.
    // collapse-ok: a derivation that cannot be made is "not checked" (`None`), and a round that was not checked
    // is not clean: the failure only holds the delete back.
    soon.window_agrees = restorable_by(repo.objects(), &head, now, seen_of(options, &list.seen))
        .ok()
        .map(|offered| offered.keys().all(|id| kept.live.contains_key(id)));
    report.take(&soon);
    report.pack_bytes = pack_bytes_of(repo);
    let gate = judge(&soon, report);

    if let Err(why) = clock {
        report.stopped = Some(why);
        return Ok(());
    }
    list.bring_up_to_date(&soon, &kept, &links, now);
    list.see(now, &head);
    list.forget_old_states(span.keep);
    list.revision = revision;
    list.looked = now;
    tell(report, &list, options);
    if !list.write(repo.store().bucket(), repo.store().sealer(), &mut version)? {
        report.stopped = Some(NotYet::Moved);
        return Ok(());
    }
    for note in &links.alone {
        // collapse-ok: a note that stays holds nothing back, and the next round tries again.
        let _ = repo.store().bucket().remove(note);
    }
    if gate.is_err() {
        return Ok(());
    }

    report.mode = ReclaimMode::Delete;
    let live = LiveObjects::from_analysis(&kept);
    let mut due = list.due(&live, &links, now, list_secs(options));
    let seen = list.seen.clone();
    if !due.is_empty() {
        // The list was made day by day, by several devices. What is deleted from it is found once more, in one
        // reading of the whole history from its first commit: released by a change past its time.
        let whole = analyse_since(
            repo.objects(),
            &head,
            now,
            span.keep,
            seen_of(options, &seen),
            None,
            &Caps {
                commits: usize::MAX,
                objects: usize::MAX,
                candidate_bytes: u64::MAX,
                ..options.caps
            },
            false,
        );
        let whole = match whole {
            Ok(whole) => whole,
            Err(why) => {
                report.stopped = Some(why);
                return Ok(());
            }
        };
        let uploads: HashSet<&str> = list.unnamed.iter().map(|i| i.object.as_str()).collect();
        due.retain(|item| {
            uploads.contains(item.object.as_str())
                || item
                    .id()
                    .is_some_and(|id| whole.candidates.contains_key(&id))
        });
    }
    let still_named = |repo: &MetaRepo<B, S>, head: &GitId| {
        let kept = analyse_since(
            repo.objects(),
            head,
            now,
            span.keep,
            seen_of(options, &seen),
            None,
            &options.caps,
            true,
        )?;
        // Somebody changed the drive with an older program since the round began: it does not ask the list.
        if kept.older_programs > soon.older_programs {
            return Err(NotYet::Moved);
        }
        Ok(LiveObjects::from_analysis(&kept))
    };
    let mut delete = Delete {
        repo,
        guard,
        list: &mut list,
        version: &mut version,
        options,
        analysed: (now, started),
        epoch,
        revision,
        live,
        opened: links.objects,
        still_named: &still_named,
        report,
    };
    delete.run(&due, &gate)?;
    tell(report, &list, options);
    Ok(())
}

/// Deletes what a purge the user confirmed erases ([`super::reclaim::purge_options`]): the candidates of
/// `analysis`, without the week on the list, but in the same steps as every delete.
///
/// # Errors
///
/// The repository's or the bucket's.
pub(crate) fn purge<B: Bucket, S: Sealer>(
    repo: &mut MetaRepo<B, S>,
    options: &ReclaimOptions,
    analysis: &Analysis,
    gate: &Gate,
    still_named: &StillNamed<'_, B, S>,
    report: &mut ReclaimReport,
) -> Result<(), MetaError> {
    let Some(mut guard) = lease(repo, report)? else {
        return Ok(());
    };
    let found = Leaving::find(repo.store().bucket(), repo.store().sealer());
    let done = found.and_then(|found| {
        let Found::Here(mut list, mut version) = found else {
            report.stopped = Some(NotYet::NewerList);
            return Ok(());
        };
        let due: Vec<Item> = analysis
            .candidates
            .iter()
            .map(|(id, candidate)| Item {
                object: id.to_hex(),
                bytes: candidate.bytes,
                since: analysis.now,
            })
            .collect();
        let epoch = repo.restore_epoch();
        Delete {
            repo,
            guard: &mut guard,
            list: &mut list,
            version: &mut version,
            options,
            analysed: (analysis.now, analysis.started),
            epoch,
            revision: analysis.revision,
            live: LiveObjects::from_analysis(analysis),
            opened: HashSet::new(),
            still_named,
            report,
        }
        .run(&due, gate)
    });
    let released = repo.store_mut().release_lease(guard);
    done?;
    released
}

/// What the versions that are kept name, by the history of a head read just now.
pub(crate) type StillNamed<'a, B, S> =
    dyn Fn(&MetaRepo<B, S>, &GitId) -> Result<LiveObjects, NotYet> + 'a;

/// Says in the report what is on the list.
fn tell(report: &mut ReclaimReport, list: &Leaving, options: &ReclaimOptions) {
    let secs = list_secs(options);
    report.listed = list.listed.len();
    report.listed_bytes = list.listed.iter().map(|item| item.bytes).sum();
    report.counting_since = list.seen.first().map(|state| state.at);
    report.leaves = list
        .listed
        .iter()
        .map(|item| list.leaves_at(item, secs))
        .min();
}

impl Leaving {
    /// Takes in what a round found: `soon` the history up to a week before its end, `kept` the versions
    /// that are kept, `links` what the links open, at `now`.
    fn bring_up_to_date(&mut self, soon: &Analysis, kept: &Analysis, links: &Linked, now: u64) {
        // What is named again is off the list. The change that names it is newer than the reading: when it is
        // released again, a later round finds it again.
        let named = |item: &Item| item.id().is_none_or(|id| soon.live.contains_key(&id));
        self.listed.retain(|item| !named(item));
        let known: HashSet<String> = self
            .listed
            .iter()
            .chain(&self.going)
            .map(|item| item.object.clone())
            .collect();
        for (id, candidate) in &soon.candidates {
            let object = id.to_hex();
            if !known.contains(&object) {
                self.listed.push(Item {
                    object,
                    bytes: candidate.bytes,
                    since: now,
                });
            }
        }
        if let Some(mark) = soon.cursor {
            self.read = Some(ReadUpTo {
                time: mark.time,
                commit: mark.id.to_hex(),
            });
        }
        // An upload that is named after all is a file like every other.
        self.unnamed
            .retain(|item| item.id().is_some_and(|id| !kept.live.contains_key(&id)));
        for item in &mut self.unnamed {
            if item.since == 0 {
                item.since = now;
            }
        }
        // What a link opens starts its week anew every day, so a week is left when the link ends.
        for item in self.listed.iter_mut().chain(&mut self.unnamed) {
            if item.id().is_some_and(|id| links.objects.contains(&id)) {
                item.since = now;
            }
        }
    }

    /// What is past its time at `now`.
    fn due(&self, live: &LiveObjects, links: &Linked, now: u64, list: u64) -> Vec<Item> {
        if now < self.keep_until {
            return Vec::new();
        }
        let waited =
            |item: &Item, wait: u64| item.since > 0 && now >= item.since.saturating_add(wait);
        let mut due: Vec<Item> = self
            .listed
            .iter()
            .filter(|item| waited(item, list))
            .chain(self.unnamed.iter().filter(|item| waited(item, UNNAMED)))
            .filter(|item| {
                item.id()
                    .is_some_and(|id| !live.names(&id) && !links.objects.contains(&id))
            })
            .cloned()
            .collect();
        // By the ids alone: the order says nothing of which left the drive together, or first.
        due.sort_by(|a, b| a.object.cmp(&b.object));
        due.dedup_by(|a, b| a.object == b.object);
        due
    }
}

/// The delete, step by step (see the module).
struct Delete<'a, B: Bucket, S: Sealer> {
    repo: &'a mut MetaRepo<B, S>,
    guard: &'a mut LeaseGuard,
    list: &'a mut Leaving,
    /// The version of the list in the bucket.
    version: &'a mut Option<Version>,
    options: &'a ReclaimOptions,
    /// The time the history was judged at, and the clock that has run since.
    analysed: (u64, Stopwatch),
    /// The restore of the drive the history is of.
    epoch: u64,
    /// The manifest's revision the history was read at.
    revision: u64,
    /// What the versions that are kept name at that revision.
    live: LiveObjects,
    /// What the links open.
    opened: HashSet<ObjectId>,
    still_named: &'a StillNamed<'a, B, S>,
    report: &'a mut ReclaimReport,
}

impl<B: Bucket, S: Sealer> Delete<'_, B, S> {
    /// Deletes `due` and what an earlier round was stopped in the middle of, in lots.
    fn run(&mut self, due: &[Item], gate: &Gate) -> Result<(), MetaError> {
        let mut budget = self.options.caps.candidate_bytes;
        let mut rest = due;
        // What is going already goes with the first lot, unless something needs it after all; whatever is left of
        // it after that stays for the next round.
        let mut left_over = self
            .list
            .going
            .iter()
            .any(|item| item.id().is_some_and(|id| self.may_go(&id)));
        let most = self.options.caps.batch.max(1).saturating_mul(LOT_BATCHES);
        loop {
            // Somebody asked to keep everything since the round began (the list was read again after the lot
            // before). What a person confirmed to erase goes all the same.
            let kept = self.options.purge_after.is_none() && self.analysed.0 < self.list.keep_until;
            let mut lot: Vec<Item> = Vec::new();
            while let Some((item, more)) = rest.split_first() {
                if kept || self.list.going.len() + lot.len() >= most || budget == 0 {
                    break;
                }
                budget = budget.saturating_sub(item.bytes);
                lot.push(item.clone());
                rest = more;
            }
            if lot.is_empty() && !left_over {
                break;
            }
            left_over = false;
            let failed = self.report.failed;
            if !(self.may()? && self.write_down(&lot)? && self.fence()? && self.read_links()?) {
                break;
            }
            let went_on = self.take(gate)?;
            // What the storage does not delete now is tried again by the next round, not in a circle.
            if !went_on || self.report.failed > failed {
                break;
            }
        }
        Ok(())
    }

    /// Whether neither a version that is kept nor a link needs `id`.
    fn may_go(&self, id: &ObjectId) -> bool {
        !self.live.names(id) && !self.opened.contains(id)
    }

    fn stop(&mut self, why: NotYet) -> Result<bool, MetaError> {
        self.report.stopped = Some(why);
        Ok(false)
    }

    /// The kill switch, the lease and the clocks.
    fn may(&mut self) -> Result<bool, MetaError> {
        match Switch::read_bucket(self.repo.store().bucket()) {
            Switch::Clear => {}
            other => return self.stop(NotYet::Switch(other)),
        }
        match self.repo.store_mut().renew_lease(self.guard, LEASE_SECS) {
            Ok(()) => {}
            Err(MetaError::LeaseHeld { .. }) => return self.stop(NotYet::Lease),
            Err(e) => return Err(e),
        }
        // The lease was written just now, so its date is the storage's clock. The time the history was judged
        // at, carried on by the clock that only runs forward, has to agree with it (X-DELTA-SYNC4-4).
        let now = self.analysed.0.saturating_add(self.analysed.1.secs());
        match check_clock(self.repo, self.guard, now, self.options.server_clock) {
            Ok(()) => Ok(true),
            Err(why) => self.stop(why),
        }
    }

    /// Step 1. From here on nobody names the objects of `lot` again. The list has to be the one this round
    /// wrote: somebody may have asked to keep everything.
    fn write_down(&mut self, lot: &[Item]) -> Result<bool, MetaError> {
        if lot.is_empty() {
            return Ok(true);
        }
        let ids: HashSet<&str> = lot.iter().map(|item| item.object.as_str()).collect();
        self.list
            .listed
            .retain(|item| !ids.contains(item.object.as_str()));
        self.list
            .unnamed
            .retain(|item| !ids.contains(item.object.as_str()));
        self.list
            .going
            .retain(|item| !ids.contains(item.object.as_str()));
        self.list.going.extend(lot.iter().cloned());
        self.list.going.sort_by(|a, b| a.object.cmp(&b.object));
        let store = self.repo.store();
        if self
            .list
            .write(store.bucket(), store.sealer(), self.version)?
        {
            Ok(true)
        } else {
            self.stop(NotYet::Moved)
        }
    }

    /// Step 2. The manifest goes up by one from the revision the history was read at.
    fn fence(&mut self) -> Result<bool, MetaError> {
        for _ in 0..FENCE_ATTEMPTS {
            match self.repo.store_mut().stamp(self.guard, self.revision) {
                Ok(revision) => {
                    self.revision = revision;
                    return Ok(true);
                }
                Err(MetaError::Conflict { .. } | MetaError::OutcomeUnknown { .. }) => {
                    if !self.look_again()? {
                        return Ok(false);
                    }
                }
                Err(MetaError::LeaseHeld { .. }) => return self.stop(NotYet::Lease),
                Err(e) => return Err(e),
            }
        }
        self.stop(NotYet::Moved)
    }

    /// Reads the drive when it moved, for what it names now.
    fn look_again(&mut self) -> Result<bool, MetaError> {
        self.repo.pull()?;
        if self.repo.restore_epoch() != self.epoch {
            return self.stop(NotYet::Restored);
        }
        let revision = self.repo.store().state().revision;
        if revision == self.revision {
            return Ok(true);
        }
        self.repo.fetch_all()?;
        let Some(head) = self.repo.head() else {
            return self.stop(NotYet::unreadable("the head", "it is gone"));
        };
        match (self.still_named)(self.repo, &head) {
            Ok(live) => self.live = live,
            Err(why) => return self.stop(why),
        }
        self.revision = revision;
        Ok(true)
    }

    /// Step 3. What the links open now.
    fn read_links(&mut self) -> Result<bool, MetaError> {
        let store = self.repo.store();
        let now = self.analysed.0;
        let links = match linked(store.bucket(), store.sealer(), now) {
            Ok(links) => links,
            Err(e) => return self.stop(NotYet::unreadable("the drive's links", e)),
        };
        // A link without a note that came since the round began: the next round counts it in. (A purge erases
        // what somebody confirmed, and took every link back before.)
        let known = &self.list.links;
        if self.options.purge_after.is_none()
            && links.without_note.keys().any(|id| !known.contains_key(id))
        {
            return self.stop(NotYet::Moved);
        }
        self.opened = links.objects;
        Ok(true)
    }

    /// Steps 4 and 5, on the licence in `gate`.
    fn take(&mut self, gate: &Gate) -> Result<bool, MetaError> {
        let going: Vec<Item> = self.list.going.clone();
        let batch = self.options.caps.batch.max(1);
        let mut gone: HashSet<String> = HashSet::new();
        let mut looked = Looked::now(self.repo.store().now());
        let mut refused = false;
        let mut went_on = Ok(true);
        for (n, item) in going.iter().enumerate() {
            // A delete that was refused may be the storage putting the drive back to an older state.
            if n > 0 && (n % batch == 0 || refused || looked.is_old(self.repo.store().now())) {
                went_on = match self.may() {
                    Ok(true) => self.look_again(),
                    other => other,
                };
                if !matches!(went_on, Ok(true)) {
                    break;
                }
                looked = Looked::now(self.repo.store().now());
                refused = false;
            }
            let Some(id) = item.id().filter(|id| !self.opened.contains(id)) else {
                continue;
            };
            // A version that is kept names it: it stays, going as it is.
            let Ok(proof) = self.live.prove_unnamed(&id) else {
                continue;
            };
            match remove_reclaimable(self.repo.store().bucket(), gate, proof) {
                Ok(_) => {
                    self.report.deleted += 1;
                    self.report.deleted_bytes += item.bytes;
                    gone.insert(item.object.clone());
                }
                Err(_) => {
                    self.report.failed += 1;
                    refused = true;
                }
            }
        }
        if !gone.is_empty() {
            self.amend(&|list| list.going.retain(|item| !gone.contains(&item.object)))?;
        }
        went_on
    }

    /// Changes the list in the bucket, on top of what others wrote meanwhile.
    fn amend(&mut self, change: &dyn Fn(&mut Leaving)) -> Result<(), MetaError> {
        let store = self.repo.store();
        for _ in 0..WRITE_ATTEMPTS {
            change(self.list);
            if self
                .list
                .write(store.bucket(), store.sealer(), self.version)?
            {
                return Ok(());
            }
            let Found::Here(list, version) = Leaving::find(store.bucket(), store.sealer())? else {
                return Err(MetaError::Unsupported(NotYet::NewerList.to_string()));
            };
            *self.list = list;
            *self.version = version;
        }
        Err(MetaError::Contended {
            attempts: WRITE_ATTEMPTS,
        })
    }
}

// ==== What the other parts of the storage ask ====

/// What an attempt of [`refuse_gone`] found.
pub(crate) struct Asked {
    /// The version of the list.
    list: Option<Version>,
    /// The objects that were there and not going.
    there: HashSet<ObjectId>,
}

/// Refuses a change that names an object which is being deleted or is gone: a version put back
/// ([`MetaRepo::commit`]). `tree` is the drive as it is; what it names at the same place already is no
/// change. Asked on every attempt of a publish, after the manifest was read and before it is swapped (see the
/// module). `asked` is what the last attempt found there, and the version of the list then: a delete writes the
/// list before it begins, so while the list is the same these objects are there still, and are not looked at
/// again (a restore of thousands of files would else never land on a drive others work on).
///
/// # Errors
///
/// [`MetaError::Expired`] with the path; `Unsupported` for a list of a newer version; the bucket's.
pub(crate) fn refuse_gone<B: Bucket, S: Sealer>(
    packs: &Packs<'_, B, S>,
    objects: &Objects,
    tree: Option<&GitId>,
    changes: &[Change],
    asked: &mut Option<Asked>,
) -> Result<(), MetaError> {
    let mut named: BTreeMap<ObjectId, &str> = BTreeMap::new();
    for change in changes {
        let Change::Put { path, id } = change else {
            continue;
        };
        // What is no pointer (the policy, the members' keys) names nothing.
        let Some(object) = pointer::decode(objects.blob(id)?)
            .ok()
            .and_then(|entry| entry.bucket_object())
        else {
            continue;
        };
        let there = match tree {
            Some(tree) => entry_at(objects, tree, path)?.is_some_and(|entry| entry.id == *id),
            None => false,
        };
        if !there {
            named.insert(object, path);
        }
    }
    if named.is_empty() {
        return Ok(());
    }
    let expired = |path: &str| MetaError::Expired {
        key: path.to_string(),
    };
    // The list before the objects: an object that is there now and was not going before is deleted only
    // behind a fence this publish does not get past.
    let (going, version) = match Leaving::find(packs.bucket(), packs.sealer())? {
        Found::Here(list, version) => (list.going_ids(), version),
        Found::Newer => return Err(MetaError::Unsupported(NotYet::NewerList.to_string())),
    };
    if asked.as_ref().is_some_and(|asked| {
        asked.list == version && named.keys().all(|id| asked.there.contains(id))
    }) {
        return Ok(());
    }
    if let Some((_, path)) = named.iter().find(|(id, _)| going.contains(id)) {
        return Err(expired(path));
    }
    for (id, path) in &named {
        if !packs.bucket().exists(&id.bucket_key())? {
            return Err(expired(path));
        }
    }
    *asked = Some(Asked {
        list: version,
        there: named.into_keys().collect(),
    });
    Ok(())
}

/// Nothing leaves the drive in `bucket` for `secs` more, whatever is on the list (0: what was asked before
/// is taken back). What is being deleted at this moment still goes.
///
/// # Errors
///
/// The bucket's, or a list of a newer version.
pub(crate) fn keep<B: Bucket + ?Sized, S: Sealer + ?Sized>(
    bucket: &B,
    sealer: &S,
    now: u64,
    secs: u64,
) -> Result<(), MetaError> {
    Leaving::update(bucket, sealer, &mut |list| {
        // A device whose clock is behind counts from the last round.
        let from = now.max(list.looked);
        list.keep_until = if secs == 0 {
            0
        } else {
            from.saturating_add(secs)
        };
        true
    })
}

/// Uploads that no change named, for the rounds to delete in [`UNNAMED`] if nothing names them until then.
///
/// # Errors
///
/// The bucket's; `Unsupported` for a list of a newer version or a full one.
pub(crate) fn give_up<B: Bucket + ?Sized, S: Sealer + ?Sized>(
    bucket: &B,
    sealer: &S,
    objects: &[ObjectId],
) -> Result<(), MetaError> {
    let mut full = false;
    Leaving::update(bucket, sealer, &mut |list| {
        let known: HashSet<String> = list
            .unnamed
            .iter()
            .map(|item| item.object.clone())
            .collect();
        let new: Vec<Item> = objects
            .iter()
            .map(ObjectId::to_hex)
            .filter(|object| !known.contains(object))
            .map(|object| Item {
                object,
                bytes: 0,
                since: 0,
            })
            .collect();
        full = list.unnamed.len() + new.len() > UNNAMED_MAX;
        if full || new.is_empty() {
            return false;
        }
        list.unnamed.extend(new);
        true
    })?;
    if full {
        return Err(MetaError::Unsupported(String::from(
            "the list of unnamed uploads is full",
        )));
    }
    Ok(())
}

/// The list of a drive whose key changed, under the new key: the days that were counted count on. A list
/// that cannot be read or written starts again.
pub(crate) fn rekey<B: Bucket + ?Sized, O: Sealer + ?Sized, N: Sealer + ?Sized>(
    bucket: &B,
    old: &O,
    new: &N,
) {
    let Ok(Some((bytes, version))) = bucket.read(keys::LEAVING) else {
        return;
    };
    let Ok(mut list) = open_json::<Leaving, O>(old, keys::LEAVING, &bytes) else {
        return;
    };
    if list.format <= FORMAT {
        // collapse-ok: a list that is not written under the new key does not open, and starts again: the days
        // are counted anew, nothing goes sooner.
        let _ = list.write(bucket, new, &mut Some(version));
    }
}

// ==== What leaves, in words a person reads ====

/// A version of a file that is on the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeavingFile {
    /// Where it was.
    pub path: String,
    /// Its bytes.
    pub size: u64,
    /// The date of the change that replaced or deleted it (seconds since 1970, by the device that made it).
    pub released: i64,
    /// Whether the file was deleted; else another version took its place.
    pub deleted: bool,
    /// When it leaves the drive.
    pub leaves: u64,
}

/// What leaves a drive next.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Leaves {
    /// The versions, the first to leave first, at most [`FILES_MAX`].
    pub files: Vec<LeavingFile>,
    /// How many versions there are.
    pub count: usize,
    /// The bytes that become free.
    pub bytes: u64,
    /// When the first of them leaves.
    pub first: Option<u64>,
    /// Somebody asked to keep everything until this time.
    pub kept_until: Option<u64>,
    /// Since when the drive's days are counted (its first round); `None`: they are not yet.
    pub counting_since: Option<u64>,
}

/// What leaves the drive of `repo` (pulled and read whole) next.
///
/// # Errors
///
/// The repository's or the bucket's; `Unsupported` for a list of a newer version.
pub(crate) fn leaves<B: Bucket, S: Sealer>(
    repo: &MetaRepo<B, S>,
    now: u64,
) -> Result<Leaves, MetaError> {
    let found = Leaving::find(repo.store().bucket(), repo.store().sealer())?;
    let Found::Here(list, _) = found else {
        return Err(MetaError::Unsupported(NotYet::NewerList.to_string()));
    };
    // What is going is gone for whoever looks: nobody can put it back.
    let when: BTreeMap<ObjectId, u64> = list
        .listed
        .iter()
        .filter_map(|item| Some((item.id()?, list.leaves_at(item, LIST))))
        .collect();
    let mut out = Leaves {
        bytes: list.listed.iter().map(|item| item.bytes).sum(),
        first: when.values().copied().min(),
        kept_until: (list.keep_until > now).then_some(list.keep_until),
        counting_since: list.seen.first().map(|state| state.at),
        ..Leaves::default()
    };
    if when.is_empty() {
        return Ok(out);
    }
    let objects = repo.objects();
    let mut said: HashSet<GitId> = HashSet::new();
    let mut next = repo.head();
    while let Some(id) = next {
        let commit = objects.commit(&id)?;
        next = commit.parents.first().copied();
        let Some(parent) = next else {
            break;
        };
        let before = objects.commit(&parent)?.tree;
        let mut each = |path: &str, blob: &GitId, deleted: bool| -> Result<(), MetaError> {
            // collapse-ok: a pointer that does not read is on no list.
            let Ok(entry) = pointer::decode(objects.blob(blob)?) else {
                return Ok(());
            };
            let Some(leaves) = entry
                .bucket_object()
                .and_then(|object| when.get(&object).copied())
            else {
                return Ok(());
            };
            if said.insert(*blob) {
                out.count += 1;
                if out.files.len() < FILES_MAX {
                    out.files.push(LeavingFile {
                        path: path.to_string(),
                        size: entry.size,
                        released: commit.committer.time,
                        deleted,
                        leaves,
                    });
                }
            }
            Ok(())
        };
        dropped_files(objects, &before, &commit.tree, &mut each)?;
    }
    out.files
        .sort_by(|a, b| (a.leaves, &a.path).cmp(&(b.leaves, &b.path)));
    Ok(out)
}

/// Calls `each` with the path and the pointer of every file of the tree `before` that is not the same in the
/// tree `after`, and whether nothing is at its place there. The drive's own folder is not looked into.
fn dropped_files(
    objects: &Objects,
    before: &GitId,
    after: &GitId,
    each: &mut dyn FnMut(&str, &GitId, bool) -> Result<(), MetaError>,
) -> Result<(), MetaError> {
    let mut stack: Vec<(String, GitId, Option<GitId>)> =
        vec![(String::new(), *before, Some(*after))];
    while let Some((dir, was, is)) = stack.pop() {
        if is == Some(was) {
            continue;
        }
        let now = match is {
            Some(is) => Some(shard::read_folder(objects, &is)?),
            None => None,
        };
        let now: BTreeMap<&str, (Mode, GitId)> = now
            .iter()
            .flat_map(|folder| folder.entries())
            .map(|entry| (entry.name.as_str(), (entry.mode, entry.id)))
            .collect();
        for entry in shard::read_folder(objects, &was)?.entries() {
            if dir.is_empty() && crate::names::Protected::is_bookkeeping(&entry.name) {
                continue;
            }
            let there = now.get(entry.name.as_str()).copied();
            if there == Some((entry.mode, entry.id)) {
                continue;
            }
            let path = format!("{dir}{}", entry.name);
            match entry.mode {
                Mode::File => {
                    let deleted = !matches!(there, Some((Mode::File, _)));
                    each(&path, &entry.id, deleted)?;
                }
                Mode::Tree => {
                    let same = there
                        .filter(|(mode, _)| *mode == Mode::Tree)
                        .map(|(_, id)| id);
                    stack.push((format!("{path}/"), entry.id, same));
                }
            }
        }
    }
    Ok(())
}
