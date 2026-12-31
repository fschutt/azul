//! Writes the files of a copy back, what people need first before the rest.
//!
//! ```text
//!   1st round, all accounts   the parts of the repositories: which folders and files there are. A few MB for each space
//!                             -> everybody sees his folders again, long before the contents are there
//!   2nd round, by accounts    the packs with the contents, the files that strangers sent, and what came through the old door
//!                             -> the spaces of an account are whole, and the group writes that down (`FilesAreBack`)
//! ```
//!
//! The first round reads the small file beside each object of the copy, because only that one has the name of the object. So how long it takes hangs
//! on the number of files and not on their size.
//!
//! Until the group has written that a space is whole, no server says of one of its files that it is not there
//! (`azlin_registry::restore::coming`). When a file could not be written back, its account stays like that: the operator runs the restore once more, or
//! says that these files are lost ([`super::ACCEPT_LOST_KEY`]).
//!
//! A file that was deleted comes back deleted, so that people can still bring it back. What was erased stays out. The group decides both with the entry
//! that writes the file, see `s3d::restore::file`.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use azlin_proto::admin_doc::{
    RestoreProgress, RestoreState, RestoredBucket, Shortfall, ShortfallKind,
};
use azlin_proto::ingest::bucket_id;
use azlin_proto::units::{ByteSize, Millis};
use azlin_regbase::{AccountId, SpaceId};
use azlin_registry::dispatch::sync::{FilesAreBack, SyncCmd, SyncReply};
use azlin_registry::dispatch::{Answer, Command};
use azlin_registry::restore::coming::still_coming;
use azlin_registry::restore::newest_of_storage;
use azlin_registry::{PageLimit, RegistryRead, StoreError};
use azlin_seams::RestoreEpoch;
use azlin_wire::ids::ObjectName;
use futures::StreamExt;

use super::newest::{index_bucket, DirNumber, NewestIndex, NewestKey, Which};
use super::{
    apply_tombstones, ms_since, read_sidecars, reconcile_bucket, restore_one, RestoreGroup,
    RestoreTarget, Restored, Sidecar, RESTORE_PAGE, RESTORE_PARALLEL,
};
use crate::s3d::meta::db::moves::GIVEN_UP;
use crate::s3d::meta::registry::order::{every_answer, request_of_the_leader};
use crate::s3d::native::names::{what_lies_at, Bucket};

/// The two rounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Round {
    /// The parts of the repositories.
    Lists,
    /// All other files.
    Contents,
}

/// In which round a file comes.
fn round_of(file: &Sidecar) -> Round {
    match what_lies_at(&file.bucket, &file.key) {
        Some(ObjectName::Repository { .. }) => Round::Lists,
        Some(ObjectName::Pack { .. } | ObjectName::Drop { .. }) | None => Round::Contents,
    }
}

/// Whether a file of the copy is written back at all. A deleted one can still be brought back when it belongs to a space; what the old door
/// deleted stays away.
pub(super) fn comes_back(file: &Sidecar) -> bool {
    match file.deleted_at {
        None => true,
        Some(since) => since > GIVEN_UP && what_lies_at(&file.bucket, &file.key).is_some(),
    }
}

/// The directory of an account in the copy.
fn directory_of(account: &AccountId) -> String {
    format!("{:016x}", bucket_id(Bucket::of(account).as_str()))
}

/// Whether the operator takes files for lost that could not be written back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Lost {
    /// Their accounts wait for the next restore.
    NotAccepted,
    /// Their accounts are whole without them.
    Accepted,
}

/// A directory of the copy: the files of one bucket.
struct Directory {
    name: String,
    number: DirNumber,
}

/// The files of the copy, on their way back.
pub(super) struct Files<'a, T> {
    target: &'a T,
    groups: &'a [RestoreGroup],
    index: NewestIndex,
    progress: &'a (dyn Fn(RestoreState) + Send + Sync),
    began: Instant,
    of_dirs: u64,
    pub counts: Counts,
    /// The files that could not be written back, as `file: why`.
    pub failed: Vec<String>,
    /// The directories with such a file.
    incomplete: BTreeSet<String>,
    pub shortfalls: Vec<Shortfall>,
    /// Each bucket's newest file in the copy: the moment from which its data is. The announcement of the restore names it to the people.
    newest: BTreeMap<String, i64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Counts {
    /// Directories that are done.
    dirs: u64,
    pub done: u64,
    pub total: u64,
    pub bytes: u64,
    /// Files that the storage has already, or that were erased.
    pub kept: u64,
}

impl<'a, T: RestoreTarget> Files<'a, T> {
    pub fn new(
        target: &'a T,
        groups: &'a [RestoreGroup],
        index: NewestIndex,
        progress: &'a (dyn Fn(RestoreState) + Send + Sync),
        shortfalls: Vec<Shortfall>,
    ) -> Files<'a, T> {
        Files {
            target,
            groups,
            index,
            progress,
            began: Instant::now(),
            of_dirs: 0,
            counts: Counts::default(),
            failed: Vec::new(),
            incomplete: BTreeSet::new(),
            shortfalls,
            newest: BTreeMap::new(),
        }
    }

    /// Writes all files back. `live` has the buckets in which the snapshot of a group has files, by their directory: what the copy lacks of them is
    /// told at the end of each directory.
    ///
    /// # Errors
    /// The copy did not answer, the disk of this server failed, or it leads the group no longer. A second restore goes on where this one was.
    pub async fn write(
        &mut self,
        dirs: &BTreeSet<String>,
        live: &BTreeMap<String, Vec<(usize, String)>>,
    ) -> Result<(), String> {
        self.of_dirs = dirs.len() as u64;
        let dirs: Vec<Directory> = dirs
            .iter()
            .zip(0..)
            .map(|(name, number)| Directory {
                name: name.clone(),
                number,
            })
            .collect();
        for dir in &dirs {
            let before = self.failed.len();
            let failed = &mut self.failed;
            index_bucket(self.groups, &dir.name, dir.number, &self.index, failed).await?;
            if self.failed.len() > before {
                self.incomplete.insert(dir.name.clone());
            }
            // Shown before the first file of the directory, so a reader sees the restore write (R15, R44).
            self.shows();
            self.directory(dir, Round::Lists).await?;
        }
        for dir in &dirs {
            self.directory(dir, Round::Contents).await?;
            let live = live.get(&dir.name).map_or(&[][..], Vec::as_slice);
            self.compare(live, Some(dir.number)).await?;
            self.index.forget(dir.number).await?;
            self.counts.dirs += 1;
            self.shows();
        }
        // A bucket in which the snapshots have files, and the copy has no directory for it at all.
        for (name, buckets) in live {
            if !dirs.iter().any(|dir| dir.name == *name) {
                self.compare(buckets, None).await?;
            }
        }
        Ok(())
    }

    /// The files of one directory that come in this round.
    async fn directory(&mut self, dir: &Directory, round: Round) -> Result<(), String> {
        let which = match round {
            Round::Lists => Which::All,
            Round::Contents => Which::Later,
        };
        let mut accounts: BTreeSet<AccountId> = BTreeSet::new();
        let mut after = None;
        loop {
            let index = &self.index;
            let page = index.page(dir.number, which, after, RESTORE_PAGE).await?;
            let Some(last) = page.last().map(|last| last.k) else {
                break;
            };
            if !self.target.leads().await {
                return Err(NOT_THE_LEADER.into());
            }
            let files = self.read(dir, page).await?;
            let its_accounts = files.iter().filter_map(|file| file.of.bucket.parse().ok());
            let its_accounts: BTreeSet<AccountId> = its_accounts.collect();
            let old_door = its_accounts.is_empty() && !files.is_empty();
            accounts.extend(its_accounts);
            let (now, later): (Vec<File>, Vec<File>) = files
                .into_iter()
                .partition(|file| round == Round::Contents || round_of(&file.of) == round);
            let later = later.iter().map(|file| file.k).collect();
            self.index.put_off(dir.number, later).await?;
            self.write_back(dir, now).await;
            if round == Round::Lists && old_door {
                // It has no repositories, so nobody reads the names of its other files twice.
                return self.index.put_off_after(dir.number, last).await;
            }
            after = Some(last);
        }
        if round == Round::Contents && !self.incomplete.contains(&dir.name) {
            for account in accounts {
                self.is_whole(account).await?;
            }
        }
        Ok(())
    }

    /// The files of a page that come back at all, as the snapshot of their group has them ([`super::SnapshotOf`]).
    async fn read(&mut self, dir: &Directory, page: Vec<NewestKey>) -> Result<Vec<File>, String> {
        let mut files = Vec::with_capacity(page.len());
        for (number, group) in self.groups.iter().enumerate() {
            let here = page.iter().filter(|one| one.group == number);
            let here: Vec<(i64, String)> = here.map(|one| (one.k, one.path.clone())).collect();
            if here.is_empty() {
                continue;
            }
            let (read, unread, gone) = read_sidecars(&group.dav, here).await?;
            if !unread.is_empty() {
                self.incomplete.insert(dir.name.clone());
            }
            self.failed.extend(unread);
            // Names that the copy lists and that the provider answers 404 for: files that it has no more (REVIEW28 B4-4). The lines hold the number of
            // a bucket and the hash of a key, and never the key.
            for path in gone {
                Shortfall::record(
                    &mut self.shortfalls,
                    ShortfallKind::ObjectsMissing,
                    Some(group.name.as_str()),
                    format!("{path}: listed by the copy, answered 404"),
                );
            }
            let (keys, mut sides): (Vec<i64>, Vec<Sidecar>) = read.into_iter().unzip();
            apply_tombstones(&group.snapshot, &mut sides).await?;
            for side in &sides {
                let newest = self.newest.entry(side.bucket.clone());
                let newest = newest.or_insert(side.created_at);
                *newest = (*newest).max(side.created_at);
            }
            let sides = keys.into_iter().zip(sides);
            let sides = sides.map(|(k, of)| File { k, number, of });
            files.extend(sides.filter(|file| comes_back(&file.of)));
        }
        Ok(files)
    }

    async fn write_back(&mut self, dir: &Directory, files: Vec<File>) {
        self.counts.total += files.len() as u64;
        let (target, groups) = (self.target, self.groups);
        let writes = files.into_iter().map(|file| async move {
            let done = match groups.get(file.number) {
                Some(group) => restore_one(target, &group.dav, &file.of).await,
                None => Err("its group of the copy is not in the restore".to_string()),
            };
            (file.of, done)
        });
        let mut writes = futures::stream::iter(writes).buffer_unordered(RESTORE_PARALLEL);
        while let Some((file, done)) = writes.next().await {
            match done {
                Ok(Restored::Written) => {
                    self.counts.done += 1;
                    self.counts.bytes = self.counts.bytes.saturating_add(file.size.get());
                }
                Ok(Restored::Newer) => self.counts.kept += 1,
                Err(why) => {
                    let line = format!("{}/{}: {why}", file.bucket, file.key);
                    crate::event!(log::Level::Error, "offsite_error", "restore of {line}");
                    self.failed.push(line);
                    self.incomplete.insert(dir.name.clone());
                }
            }
            let counts = &self.counts;
            if (counts.done + counts.kept + self.failed.len() as u64).is_multiple_of(100) {
                self.shows();
            }
        }
    }

    /// What the snapshots have in these buckets and the copy does not hold (REVIEW28 B4-4). `dir` is their directory, `None` when the copy has none.
    async fn compare(
        &mut self,
        buckets: &[(usize, String)],
        dir: Option<DirNumber>,
    ) -> Result<(), String> {
        for (number, bucket) in buckets {
            let Some(group) = self.groups.get(*number) else {
                continue;
            };
            let list = std::mem::take(&mut self.shortfalls);
            let index = dir.map(|dir| (&self.index, dir));
            self.shortfalls = reconcile_bucket(group, bucket, index, list).await?;
        }
        Ok(())
    }

    /// The counts as `/admin/offsite` shows them while the restore writes.
    fn shows(&self) {
        let counts = &self.counts;
        (self.progress)(RestoreState::Writing(RestoreProgress {
            dirs: counts.dirs,
            of_dirs: self.of_dirs,
            done: counts.done,
            total: counts.total,
            bytes: ByteSize::new(counts.bytes),
            kept: counts.kept,
            failed: self.failed.len() as u64,
            writing_ms: Millis::new(ms_since(self.began)),
        }));
    }

    pub fn writing_ms(&self) -> u64 {
        ms_since(self.began)
    }

    pub fn buckets(&self) -> Vec<RestoredBucket> {
        let newest = self.newest.iter();
        let bucket = |(bucket, at): (&String, &i64)| RestoredBucket {
            bucket: bucket.clone(),
            as_of: Some(*at),
        };
        newest.map(bucket).collect()
    }

    // ---- the word that a space is whole ----

    /// Says of every account that no file of it comes any more, but not of one with a file that could not be written back. The answer: how many
    /// accounts wait for the next restore because of that.
    ///
    /// # Errors
    /// The registry cannot be read, or the group does not take the word. A second restore says it again.
    pub async fn all_accounts(&self, lost: Lost) -> Result<u64, String> {
        let (mut after, mut wait) = (None, 0);
        loop {
            let page = self.target.look(move |rows| waiting(rows, after)).await?;
            let Some((last, _)) = page.last() else {
                return Ok(wait);
            };
            after = Some(*last);
            for (account, says) in page {
                let incomplete = self.incomplete.contains(&directory_of(&account));
                if says.spaces.is_empty() {
                    continue;
                }
                if incomplete && lost == Lost::NotAccepted {
                    wait += 1;
                    continue;
                }
                self.say(account, says).await?;
            }
        }
    }

    async fn is_whole(&self, account: AccountId) -> Result<(), String> {
        let says = self.target.look(move |rows| comes_for(rows, &account));
        self.say(account, says.await?).await
    }

    async fn say(&self, account: AccountId, says: Coming) -> Result<(), String> {
        let restore = says.restore;
        for space in says.spaces {
            let order = SyncCmd::FilesBack(FilesAreBack {
                account,
                space,
                restore,
            });
            let request = request_of_the_leader(&Command::Sync(order));
            let said = self.target.propose(request).await?;
            match every_answer(said).map_err(|why| why.to_string())? {
                Answer::Sync(SyncReply::FilesBack) => {}
                // The account or the space went in the meantime, so nobody asks for its files.
                other => {
                    log::info!(target: "azlin::offsite", "the files of a space are back, and the group says: {other:?}");
                }
            }
        }
        Ok(())
    }
}

const NOT_THE_LEADER: &str =
    "this server does not lead the metadata group any more: order the restore at the leader, and it goes on where this one was";

/// A file of a page.
struct File {
    /// The hash of its key, as the list of the newest versions has it.
    k: i64,
    /// The place of its group in the list of groups.
    number: usize,
    of: Sidecar,
}

/// The spaces of an account whose files are still on their way, by the newest restore.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Coming {
    restore: RestoreEpoch,
    spaces: Vec<SpaceId>,
}

fn comes_for(rows: &dyn RegistryRead, account: &AccountId) -> Result<Coming, StoreError> {
    Ok(Coming {
        restore: newest_of_storage(rows)?,
        spaces: still_coming(rows, account)?,
    })
}

/// The next accounts, each with its spaces whose files are still on their way.
fn waiting(
    rows: &dyn RegistryRead,
    after: Option<AccountId>,
) -> Result<Vec<(AccountId, Coming)>, StoreError> {
    let accounts = rows.accounts_page(after.as_ref(), PageLimit::MAX)?;
    let accounts = accounts.iter().map(|row| row.account);
    accounts
        .map(|account| Ok((account, comes_for(rows, &account)?)))
        .collect()
}

#[cfg(test)]
#[path = "files_test.rs"]
mod tests;
