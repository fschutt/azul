//! The packs of files in chunks, at the end of a round that deletes.
//!
//! The round of the objects ([`super::round`]) comes first. When it was allowed to delete, this one works out which chunks the kept versions need, by the
//! same rule and the same days, and gives the rest to [`crate::content::clean`].
//!
//! Nobody judges an order to delete in a bucket or in a folder. So a pack is deleted only when a state of the drive in which it was out already was seen at
//! least 14 days ago ([`GRACE`]). Until then a device that was away for a week still finds what its files name.

use std::collections::BTreeSet;

use azlin_content::{
    index::{ChunkIndex, EntryAt, NotRead, PackIs, PackState},
    pointer::{ChunkList, Decoded},
    prune::{LiveChunks, Needs, Report, Stamps, GRACE},
};
use azlin_keys::{SpaceId, UnixTime};

use super::{agreed, analyse_since, check_clock, keys, lease, linked, seen_of, Found, Leaving, Seen, Span};
use crate::{
    content::{
        clean::{clean, Cleaned, Go, Ground, Round},
        known, lists, open_index,
        places::{self, Landed, OnTop, LISTS},
        ChunkedFile, Opened, PackShelf, KEYS,
    },
    crypto::DriveKey,
    meta::{
        bucket::Bucket,
        chunks::{self, Chunks},
        objects::{ObjectId as GitId, Objects},
        reclaim::{NotYet, ReclaimOptions, ReclaimReport, Switch, LEASE_SECS},
        repo::MetaRepo,
        seal::Sealer,
        tree::entry_at,
        wal::{LeaseGuard, MAINTENANCE},
        MetaError, Released,
    },
    time::Stopwatch,
    DriveError,
};

/// Where the packs of a drive lie, and what this device knows about them.
pub(crate) struct Packs<'a> {
    pub(crate) shelf: &'a dyn PackShelf,
    /// The folder of this device for this drive.
    pub(crate) folder: Option<&'a std::path::Path>,
    pub(crate) key: &'a DriveKey,
}

/// What a round did with the packs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PacksCleaned {
    /// How many packs were deleted, and their bytes.
    pub deleted: usize,
    pub deleted_bytes: u64,
    /// How many packs were taken out of the index. They are deleted later.
    pub taken_out: usize,
    /// How many new packs were written for what was left of old ones.
    pub written: usize,
    /// Why it did not come to its end.
    pub stopped: Option<String>,
}

impl PacksCleaned {
    pub(crate) fn stopped(why: impl std::fmt::Display) -> PacksCleaned {
        PacksCleaned {
            stopped: Some(why.to_string()),
            ..PacksCleaned::default()
        }
    }

    fn of(report: &Report) -> PacksCleaned {
        PacksCleaned {
            deleted: report.gone,
            deleted_bytes: report.gone_bytes,
            taken_out: report.taken_out,
            written: report.written,
            stopped: None,
        }
    }

    /// What the log says.
    #[must_use]
    pub fn line(&self) -> String {
        let mut line = format!(
            "packs: deleted {}, {} bytes, {} taken out, {} written",
            self.deleted, self.deleted_bytes, self.taken_out, self.written
        );
        if let Some(why) = &self.stopped {
            line.push_str(", stopped: ");
            line.push_str(why);
        }
        line
    }
}

/// Cleans the packs of a drive after a round of its objects that was allowed to delete. `None`: the drive has no file in chunks.
///
/// # Errors
///
/// The repository's or the bucket's.
pub(crate) fn round<B: Bucket, S: Sealer>(repo: &mut MetaRepo<B, S>, options: &ReclaimOptions, packs: &Packs<'_>) -> Result<Option<PacksCleaned>, MetaError> {
    repo.pull()?;
    repo.fetch_all()?;
    let Some(root) = repo.root()? else { return Ok(None) };
    if chunks::state_of(repo.objects(), &root)?.is_empty() {
        return Ok(None);
    }
    let mut report = ReclaimReport::none(options.mode);
    let Some(mut guard) = lease(repo, &mut report)? else {
        return Ok(Some(PacksCleaned::stopped(NotYet::Lease)));
    };
    let done = round_under(repo, &mut guard, options, packs);
    let released = repo.store_mut().release_lease(guard);
    let done = done?;
    released?;
    Ok(Some(match done {
        Ok(cleaned) => cleaned,
        Err(why) => PacksCleaned::stopped(why),
    }))
}

fn round_under<B: Bucket, S: Sealer>(
    repo: &mut MetaRepo<B, S>,
    guard: &mut LeaseGuard,
    options: &ReclaimOptions,
    packs: &Packs<'_>,
) -> Result<Result<PacksCleaned, NotYet>, MetaError> {
    // The lease was written just now, so its date is the storage's clock.
    let device_now = repo.store().now();
    let watch = Stopwatch::start();
    let server = repo.store().bucket().modified_of(&keys::lease(MAINTENANCE)).ok().flatten();
    let now = match agreed(options.server_clock, device_now, server) {
        Ok(now) => now,
        Err(why) => return Ok(Err(why)),
    };
    let Found::Here(mut list, _) = Leaving::find(repo.store().bucket(), repo.store().sealer())? else {
        return Ok(Err(NotYet::NewerList));
    };
    let epoch = repo.restore_epoch();
    if epoch != list.epoch {
        return Ok(Err(NotYet::Restored));
    }
    if now < list.keep_until {
        return Ok(Err(NotYet::Kept { until: list.keep_until }));
    }
    let mut links = match linked(repo.store().bucket(), repo.store().sealer(), now) {
        Ok(links) => links,
        Err(why) => return Ok(Err(NotYet::unreadable("the drive's links", why))),
    };
    list.date_links(&mut links);
    let span = Span::of(options, now, &links);
    let (Some(head), Some(root)) = (repo.head(), repo.root()?) else {
        return Ok(Err(NotYet::Moved));
    };
    let Some(at) = EntryAt::new(repo.store().state().head_seq) else {
        return Ok(Err(NotYet::Moved));
    };

    let seen = seen_of(options, &list.seen);
    let kept = match analyse_since(repo.objects(), &head, now, span.keep, seen, None, &options.caps, true) {
        Ok(kept) => kept,
        Err(why) => return Ok(Err(why)),
    };
    let opened = opened_at(repo.objects(), &root, packs.shelf)?;
    let space = opened.keys.space();
    let live = match live_chunks(repo.objects(), &root, space, at, &kept.chunked) {
        Ok(live) => live,
        Err(why) => return Ok(Err(why)),
    };
    let stamps = LongOut::new(repo.objects(), &opened.index, &list.seen, now)?;
    let trusted = known::seen_by_this_device(space, packs.folder, packs.key);
    let round = Round {
        shelf: packs.shelf,
        live,
        now: UnixTime::from_secs(now),
        stamps: &stamps,
        // A link to a file in chunks opens an object of its own.
        held: BTreeSet::new(),
        trusted: &trusted,
        lists: lists_in(repo.objects(), &root)?,
    };
    let mut ground = InTheDrive {
        repo,
        guard,
        options,
        judged: (now, watch),
        epoch,
        stopped: None,
    };
    let cleaned = clean(opened.into(), round, &mut ground).map_err(MetaError::Drive)?;
    Ok(match cleaned {
        Cleaned::Done(report) => Ok(PacksCleaned::of(&report)),
        Cleaned::Stopped => Err(ground.stopped.take().unwrap_or(NotYet::Moved)),
        Cleaned::NotBegun(why) => Ok(PacksCleaned::stopped(why)),
    })
}

/// The index of the chunks in the tree `root`, all of whose objects are on this device.
fn opened_at(objects: &Objects, root: &GitId, shelf: &dyn PackShelf) -> Result<Opened, MetaError> {
    let state = chunks::state_of(objects, root)?;
    let files = chunks::files_at(objects, root)?;
    let note = files.get(KEYS).cloned();
    let keys = shelf.keys(note.as_deref()).map_err(MetaError::Drive)?;
    let index = open_index(keys.space(), &files).map_err(MetaError::Drive)?;
    Ok(Opened {
        state,
        note,
        keys: keys.into(),
        index,
    })
}

/// What the kept versions need. One that cannot be read ends it: no pack goes then.
fn live_chunks(
    objects: &Objects,
    root: &GitId,
    space: SpaceId,
    at: EntryAt,
    files: &[std::sync::Arc<ChunkedFile>],
) -> Result<LiveChunks, NotYet> {
    if files.is_empty() {
        // Every pointer of every kept version was read, and none has chunks.
        return Ok(LiveChunks::of_no_files(space, at));
    }
    LiveChunks::of(space, at, files.iter().map(|file| needs(objects, root, space, file)))
}

fn needs(objects: &Objects, root: &GitId, space: SpaceId, file: &ChunkedFile) -> Result<Needs, NotYet> {
    let list = match &file.pointer().chunks {
        ChunkList::Inline(_) => None,
        ChunkList::Object(list) => {
            let path = places::of_list(&list.name);
            let entry = entry_at(objects, root, &path).map_err(|why| NotYet::unreadable(&*path, why))?;
            let entry = entry.ok_or_else(|| NotYet::unreadable(&*path, "it is not there"))?;
            let bytes = objects.blob(&entry.id).map_err(|why| NotYet::unreadable(&*path, why))?;
            Some(lists::read(bytes, list, space, &path).map_err(|why| NotYet::unreadable(&*path, why))?)
        }
    };
    let version = Decoded::Current(Box::new(file.pointer().duplicate()));
    Needs::of(&version, list.as_deref()).map_err(|why| NotYet::unreadable(format!("version {} of a file", file.id().to_hex()), why))
}

/// The chunk lists that lie in the drive.
fn lists_in(objects: &Objects, root: &GitId) -> Result<Vec<[u8; 32]>, MetaError> {
    let Some(folder) = crate::meta::tree::folder_at(objects, root, LISTS)? else {
        return Ok(Vec::new());
    };
    Ok(folder.entries().iter().filter_map(|entry| chunks::list_name(&entry.name)).collect())
}

/// Which entries have taken packs out long enough ago.
///
/// It goes by a state of the drive that a round saw at least 14 days ago ([`Seen`]), with the time of the storage. A pack counts only when it was out in
/// that state already. The number of its entry alone does not say it: two computers can have written apart, and then an entry with an old number comes into
/// the drive today.
struct LongOut {
    /// When the state was seen, and the last entry that it has.
    seen: Option<(u64, EntryAt)>,
    /// Entries up to that one that have taken out a pack which was still in use then.
    not_these: BTreeSet<EntryAt>,
}

impl LongOut {
    fn new(objects: &Objects, index: &ChunkIndex, seen: &[Seen], now: u64) -> Result<LongOut, MetaError> {
        let nothing = LongOut {
            seen: None,
            not_these: BTreeSet::new(),
        };
        let long_ago = seen.iter().filter(|state| state.at.saturating_add(GRACE.as_secs()) <= now);
        let Some((time, commit)) = long_ago.max_by_key(|state| state.at).and_then(|state| Some((state.at, state.commit()?))) else {
            return Ok(nothing);
        };
        let Ok(commit) = objects.commit(&commit) else { return Ok(nothing) };
        let files = chunks::files_at(objects, &commit.tree)?;
        let before = open_index(index.space(), &files).map_err(MetaError::Drive)?;
        let Some(last) = before.at() else { return Ok(nothing) };
        let mut not_these = BTreeSet::new();
        for (pack, state) in index.packs() {
            let at = match state {
                PackState::Live => continue,
                PackState::Retired { at } => at,
            };
            match before.pack(&pack.id()) {
                PackIs::Retired { .. } | PackIs::Gone { .. } => {}
                PackIs::Live(_) | PackIs::NotListed => {
                    not_these.insert(at);
                }
            }
        }
        Ok(LongOut {
            seen: Some((time, last)),
            not_these,
        })
    }
}

impl Stamps for LongOut {
    fn stored(&self, entry: EntryAt) -> Result<UnixTime, NotRead> {
        match self.seen {
            Some((time, last)) if entry <= last && !self.not_these.contains(&entry) => Ok(UnixTime::from_secs(time)),
            Some(_) | None => Err(NotRead::NotKnown),
        }
    }
}

/// The drive during a cleaning.
struct InTheDrive<'a, B: Bucket, S: Sealer> {
    repo: &'a mut MetaRepo<B, S>,
    guard: &'a mut LeaseGuard,
    options: &'a ReclaimOptions,
    /// The time at which the history was judged, and the clock that has run since.
    judged: (u64, Stopwatch),
    epoch: u64,
    stopped: Option<NotYet>,
}

impl<B: Bucket, S: Sealer> InTheDrive<'_, B, S> {
    /// What stands against deleting now.
    fn against(&mut self) -> Result<Option<NotYet>, MetaError> {
        match Switch::read_bucket(self.repo.store().bucket()) {
            Switch::Clear => {}
            other @ (Switch::Held | Switch::Unread) => return Ok(Some(NotYet::Switch(other))),
        }
        match self.repo.store_mut().renew_lease(self.guard, LEASE_SECS) {
            Ok(()) => {}
            Err(MetaError::LeaseHeld { .. }) => return Ok(Some(NotYet::Lease)),
            Err(why) => return Err(why),
        }
        let now = self.judged.0.saturating_add(self.judged.1.secs());
        if let Err(why) = check_clock(self.repo, self.guard, now, self.options.server_clock) {
            return Ok(Some(why));
        }
        let store = self.repo.store();
        // Somebody may have asked to keep everything, or the drive may have been restored.
        Ok(match Leaving::find(store.bucket(), store.sealer())? {
            Found::Here(list, _) if list.epoch != self.epoch || self.repo.restore_epoch() != self.epoch => Some(NotYet::Restored),
            Found::Here(list, _) if now < list.keep_until => Some(NotYet::Kept { until: list.keep_until }),
            Found::Here(_, _) => None,
            Found::Newer => Some(NotYet::NewerList),
        })
    }
}

impl<B: Bucket, S: Sealer> Ground for InTheDrive<'_, B, S> {
    fn write(&mut self, top: &mut dyn OnTop) -> Result<Landed, DriveError> {
        let applied = self.repo.apply_index_with(&[], Some(top)).map_err(crate::meta::index::to_drive)?;
        Ok(match applied.chunks {
            Chunks::Written(state) => Landed::Done {
                released: Released::held(applied.held),
                state,
            },
            Chunks::Later => Landed::NotYet,
        })
    }

    fn may_delete(&mut self) -> Result<Go, DriveError> {
        match self.against().map_err(crate::meta::index::to_drive)? {
            None => Ok(Go::On),
            Some(why) => {
                self.stopped = Some(why);
                Ok(Go::Stop)
            }
        }
    }
}

#[cfg(test)]
#[path = "packs_test.rs"]
mod tests;
