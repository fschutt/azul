//! The op packs in a git repository: the shard refs, writing a pack, reading them back, and
//! merging with a remote (brief section 4.2).
//!
//! LAYOUT. One ref per shard and kind: `refs/azlin/meta/issues/<xx>` and `refs/azlin/meta/pulls/<xx>`,
//! where `xx` is the first byte of the entity id in hex. About 520 refs for a repository, not
//! thousands. The commit of a shard is only a carrier. Its TREE is a set of files
//! `<entity id>/<pack id>.cbor`; each file is a pack ([`crate::ops`]) and never changes.
//!
//! MERGE. The merge of two shard tips is the UNION of their trees: a file that is on one side is
//! added to the other. A path is a content address, so two sides never disagree about a file (if
//! they do, that is corruption and the store says so with [`StoreError::Conflict`]). Two clients
//! that push at the same time: the host refuses the second push (not a fast-forward); the second
//! fetches, makes a merge commit with both tips as parents, and pushes again ([`ShardStore::sync`]).
//!
//! The store speaks to a git repository only through [`ShardRepo`]: a handful of operations
//! (read a ref, list a tree, read blobs, write a commit with a compare-and-swap on the ref, fetch,
//! push). The implementations are the user's own `git` (plumbing commands, desktop) and, for
//! devices that have no `git`, gix (phones); the tests use the in-memory one of
//! [`crate::testkit`]. Nothing here runs a process.
//!
//! Input limits: a tree with more than [`MAX_LOAD_PACKS`] packs is read up to that many and the
//! cut is noted; a file that is not a pack, or a pack in the wrong folder, is skipped with a reason
//! and does not stop the load; a push race is retried [`MAX_ATTEMPTS`] times.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::algs::HashId;
use crate::fold::PackSet;
use crate::limits::Notes;
use crate::ops::{
    id_text, open, pack_file_name, parse_id_text, parse_pack_file_name, shard_of, EntityKind,
    OpsError, PackHasher, Sealed,
};

/// A commit, as the repository names it (lowercase hex).
pub type CommitId = String;

/// The most packs one load reads.
pub const MAX_LOAD_PACKS: usize = 2_000_000;
/// How often one write or one merge retries after the ref moved under it.
pub const MAX_ATTEMPTS: usize = 8;
/// How often one sync fetches, merges and pushes again.
pub const MAX_SYNC_ROUNDS: usize = 5;

/// A file of a tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    /// Slash-separated, from the root of the tree.
    pub path: String,
    /// The blob id, as the repository names it.
    pub blob: String,
}

/// Why the store could not do what it was asked. A typed code, never a panic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// The ref is not where the caller expected: someone else moved it. Read again and retry.
    Moved,
    /// An object the repository should have is not there.
    Missing(String),
    /// A path that holds different bytes on two sides.
    Conflict(String),
    /// The repository (git) failed; its own words, capped.
    Backend(String),
    /// A pack could not be written.
    Ops(OpsError),
    /// A race that did not end after [`MAX_ATTEMPTS`] tries.
    Busy(String),
    /// A bound of this build: the number space is used up, a list is too long.
    Limit(String),
}

impl StoreError {
    /// A stable code for the UI's words.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            StoreError::Moved => "store-moved",
            StoreError::Missing(_) => "store-missing",
            StoreError::Conflict(_) => "store-conflict",
            StoreError::Backend(_) => "store-backend",
            StoreError::Ops(_) => "store-ops",
            StoreError::Busy(_) => "store-busy",
            StoreError::Limit(_) => "store-limit",
        }
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Moved => f.write_str("the ref moved while it was being written"),
            StoreError::Missing(what) => write!(f, "the repository has no {what}"),
            StoreError::Conflict(path) => write!(f, "two sides disagree about {path}"),
            StoreError::Backend(msg) => write!(f, "git said: {msg}"),
            StoreError::Ops(e) => write!(f, "{e}"),
            StoreError::Busy(what) => write!(f, "{what} kept changing"),
            StoreError::Limit(what) => write!(f, "over a bound of this build: {what}"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<OpsError> for StoreError {
    fn from(e: OpsError) -> Self {
        StoreError::Ops(e)
    }
}

/// A git repository, as far as the store needs it.
pub trait ShardRepo {
    /// The commit a ref points at; `None` when the ref does not exist.
    ///
    /// # Errors
    ///
    /// [`StoreError::Backend`].
    fn ref_tip(&self, name: &str) -> Result<Option<CommitId>, StoreError>;

    /// The refs under `prefix` (no trailing slash needed), with their tips, sorted by name.
    ///
    /// # Errors
    ///
    /// [`StoreError::Backend`].
    fn list_refs(&self, prefix: &str) -> Result<Vec<(String, CommitId)>, StoreError>;

    /// Every file of the commit's tree, recursively.
    ///
    /// # Errors
    ///
    /// [`StoreError::Missing`] for a commit the repository does not have.
    fn list(&self, commit: &CommitId) -> Result<Vec<FileEntry>, StoreError>;

    /// The bytes of blobs, in the order asked.
    ///
    /// # Errors
    ///
    /// [`StoreError::Missing`] for a blob the repository does not have.
    fn read_blobs(&self, blobs: &[String]) -> Result<Vec<Vec<u8>>, StoreError>;

    /// Whether `ancestor` is `of` or one of its ancestors.
    ///
    /// # Errors
    ///
    /// [`StoreError::Missing`].
    fn is_ancestor(&self, ancestor: &CommitId, of: &CommitId) -> Result<bool, StoreError>;

    /// Writes a commit whose tree is the tree of `expect` (empty when `None`) plus the files `add`,
    /// whose parents are `expect` and `extra_parents`, and moves the ref `name` to it: but only if
    /// the ref still points at `expect` ([`StoreError::Moved`] otherwise). Nothing is deleted.
    ///
    /// # Errors
    ///
    /// [`StoreError::Moved`], [`StoreError::Missing`], [`StoreError::Backend`].
    fn commit_add(
        &mut self,
        name: &str,
        expect: Option<&CommitId>,
        extra_parents: &[CommitId],
        add: &[(String, Vec<u8>)],
        message: &str,
    ) -> Result<CommitId, StoreError>;

    /// Moves the ref to a commit the repository already has, if it still points at `expect`. The
    /// move need not be forward: a ref that held only unpublished work is set back to the remote's
    /// tip this way.
    ///
    /// # Errors
    ///
    /// [`StoreError::Moved`], [`StoreError::Missing`], [`StoreError::Backend`].
    fn set_ref(
        &mut self,
        name: &str,
        expect: Option<&CommitId>,
        to: &CommitId,
    ) -> Result<(), StoreError>;

    /// Fetches the `refs/azlin/*` refs of the remote `remote` and returns them, named as the LOCAL
    /// refs (`refs/azlin/meta/...`, `refs/azlin/numbers`, ...), with the remote's tips. The objects
    /// are in this repository afterwards; no local ref moves.
    ///
    /// # Errors
    ///
    /// [`StoreError::Backend`].
    fn fetch(&mut self, remote: &str) -> Result<Vec<(String, CommitId)>, StoreError>;

    /// Pushes these local refs to the remote and returns the ones it refused (not a fast-forward).
    ///
    /// # Errors
    ///
    /// [`StoreError::Backend`] when the push could not be tried at all.
    fn push(&mut self, remote: &str, refs: &[String]) -> Result<Vec<String>, StoreError>;
}

/// Issues or pull requests: each has its own 256 shards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ShardKind {
    Issues,
    Pulls,
}

impl ShardKind {
    fn dir(self) -> &'static str {
        match self {
            ShardKind::Issues => "issues",
            ShardKind::Pulls => "pulls",
        }
    }

    #[must_use]
    pub fn of(kind: EntityKind) -> ShardKind {
        match kind {
            EntityKind::Issue => ShardKind::Issues,
            EntityKind::Pull => ShardKind::Pulls,
        }
    }

    /// The ref of one shard: `refs/azlin/meta/issues/a3`.
    #[must_use]
    pub fn ref_name(self, shard: u8) -> String {
        format!("{PREFIX}{}/{shard:02x}", self.dir())
    }
}

/// All shard refs start with this.
pub const PREFIX: &str = "refs/azlin/meta/";
/// Every ref this crate keeps starts with this.
const OWN_REFS: &str = "refs/azlin/";
/// The ref of the identities (a set of immutable records, merged by union like a shard).
pub const IDENTITIES_REF: &str = "refs/azlin/identities";
/// The refs of the drain state of each source start with this (also merged by union).
pub const SOURCES_PREFIX: &str = "refs/azlin/sources/";

/// Whether `name` is a ref whose tree is a set of immutable files that two sides merge by union:
/// a shard, the identities, the state of a source. (The numbers chain is not: it fast-forwards.)
#[must_use]
pub fn is_union_ref(name: &str) -> bool {
    name.starts_with(PREFIX) || name == IDENTITIES_REF || name.starts_with(SOURCES_PREFIX)
}

/// The path of a pack in a shard's tree: `<entity id>/<pack id>.cbor`.
#[must_use]
pub fn pack_path(entity: &HashId, pack: &HashId) -> String {
    format!("{}/{}", id_text(entity), pack_file_name(pack))
}

/// The entity id and the pack id of a path made by [`pack_path`]; `None` for any other path.
#[must_use]
pub fn parse_pack_path(path: &str) -> Option<(HashId, HashId)> {
    let (folder, file) = path.split_once('/')?;
    Some((parse_id_text(folder)?, parse_pack_file_name(file)?))
}

/// The entity a sealed pack belongs to: the one it names, or itself when it creates it.
#[must_use]
pub fn entity_of(sealed: &Sealed) -> HashId {
    sealed
        .pack
        .entity
        .clone()
        .unwrap_or_else(|| sealed.id.clone())
}

/// What one [`ShardStore::append`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppendReport {
    /// Files written.
    pub written: usize,
    /// Files the shard had already.
    pub existing: usize,
    /// Commits made (one per shard that got something).
    pub commits: usize,
}

/// Why a file of a shard was not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub path: String,
    pub code: &'static str,
}

/// What [`ShardStore::load`] found.
#[derive(Debug, Clone, Default)]
pub struct Loaded {
    pub set: PackSet,
    /// Shards that exist.
    pub shards: usize,
    /// Packs read whose hash this build cannot compute: read and kept, not checked.
    pub unverified: usize,
    pub skipped: Vec<Skipped>,
    pub notes: Notes,
}

/// What a merge or a sync did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// Shards that were behind and moved forward.
    pub fast_forwarded: usize,
    /// Shards that had both sides and got a merge commit.
    pub merged: usize,
    /// Files that came in from the remote.
    pub files_in: usize,
    /// Rounds of fetch, merge and push.
    pub rounds: usize,
    /// Refs the remote took.
    pub pushed: usize,
}

/// The shards of one repository.
pub struct ShardStore<R> {
    pub repo: R,
}

impl<R: ShardRepo> ShardStore<R> {
    pub fn new(repo: R) -> Self {
        ShardStore { repo }
    }

    pub(crate) fn files_of(&self, tip: Option<&CommitId>) -> Result<Vec<FileEntry>, StoreError> {
        match tip {
            Some(t) => self.repo.list(t),
            None => Ok(Vec::new()),
        }
    }

    /// Writes the packs into their shards. What a shard has already is not written again; a
    /// shard that is behind a concurrent writer is read again and retried.
    ///
    /// # Errors
    ///
    /// [`StoreError::Busy`] when a shard keeps moving, or what the repository says.
    pub fn append(&mut self, packs: &[Sealed]) -> Result<AppendReport, StoreError> {
        let mut groups: BTreeMap<String, Vec<(String, &Sealed)>> = BTreeMap::new();
        for sealed in packs {
            let entity = entity_of(sealed);
            let name = ShardKind::of(sealed.pack.kind).ref_name(shard_of(&entity));
            groups
                .entry(name)
                .or_default()
                .push((pack_path(&entity, &sealed.id), sealed));
        }
        let mut report = AppendReport::default();
        for (name, files) in groups {
            let mut done = false;
            for _ in 0..MAX_ATTEMPTS {
                let tip = self.repo.ref_tip(&name)?;
                let have: BTreeSet<String> = self
                    .files_of(tip.as_ref())?
                    .into_iter()
                    .map(|f| f.path)
                    .collect();
                let mut add: Vec<(String, Vec<u8>)> = Vec::new();
                for (path, sealed) in &files {
                    if !have.contains(path) && !add.iter().any(|(p, _)| p == path) {
                        add.push((path.clone(), sealed.bytes.clone()));
                    }
                }
                if add.is_empty() {
                    report.existing += files.len();
                    done = true;
                    break;
                }
                let message = format!("azlin: {} packs", add.len());
                match self
                    .repo
                    .commit_add(&name, tip.as_ref(), &[], &add, &message)
                {
                    Ok(_) => {
                        report.existing += files.len() - add.len();
                        report.written += add.len();
                        report.commits += 1;
                        done = true;
                        break;
                    }
                    Err(StoreError::Moved) => {}
                    Err(e) => return Err(e),
                }
            }
            if !done {
                return Err(StoreError::Busy(name));
            }
        }
        Ok(report)
    }

    /// Reads the packs of the given kinds from every shard that exists.
    ///
    /// # Errors
    ///
    /// What the repository says. A file that cannot be read as a pack is skipped (see
    /// [`Loaded::skipped`]); it does not fail the load.
    pub fn load(&self, hasher: &dyn PackHasher, kinds: &[ShardKind]) -> Result<Loaded, StoreError> {
        let mut out = Loaded::default();
        for kind in kinds {
            for shard in 0..=u8::MAX {
                self.load_shard(hasher, &kind.ref_name(shard), None, &mut out)?;
            }
        }
        Ok(out)
    }

    /// Reads the packs of one entity (only its folder of its shard).
    ///
    /// # Errors
    ///
    /// As [`ShardStore::load`].
    pub fn load_entity(
        &self,
        hasher: &dyn PackHasher,
        kind: ShardKind,
        entity: &HashId,
    ) -> Result<Loaded, StoreError> {
        let mut out = Loaded::default();
        let folder = format!("{}/", id_text(entity));
        self.load_shard(
            hasher,
            &kind.ref_name(shard_of(entity)),
            Some(&folder),
            &mut out,
        )?;
        Ok(out)
    }

    fn load_shard(
        &self,
        hasher: &dyn PackHasher,
        name: &str,
        only: Option<&str>,
        out: &mut Loaded,
    ) -> Result<(), StoreError> {
        let Some(tip) = self.repo.ref_tip(name)? else {
            return Ok(());
        };
        out.shards += 1;
        let mut wanted: Vec<(FileEntry, HashId, HashId)> = Vec::new();
        for file in self.repo.list(&tip)? {
            if only.is_some_and(|prefix| !file.path.starts_with(prefix)) {
                continue;
            }
            match parse_pack_path(&file.path) {
                Some((entity, pack)) => wanted.push((file, entity, pack)),
                None => out.skipped.push(Skipped {
                    path: file.path,
                    code: "store-not-a-pack",
                }),
            }
        }
        let room = MAX_LOAD_PACKS.saturating_sub(out.set.len());
        if wanted.len() > room {
            out.notes.add(
                "packs",
                MAX_LOAD_PACKS as u64,
                (out.set.len() + wanted.len()) as u64,
            );
            wanted.truncate(room);
        }
        let blobs: Vec<String> = wanted.iter().map(|(f, _, _)| f.blob.clone()).collect();
        let bytes = self.repo.read_blobs(&blobs)?;
        for ((file, entity, id), bytes) in wanted.into_iter().zip(bytes) {
            match open(&bytes, &id, hasher) {
                Ok(opened) => {
                    let belongs = opened
                        .sealed
                        .pack
                        .entity
                        .clone()
                        .unwrap_or_else(|| id.clone());
                    if belongs != entity {
                        out.skipped.push(Skipped {
                            path: file.path,
                            code: "store-wrong-folder",
                        });
                        continue;
                    }
                    if !opened.verified {
                        out.unverified += 1;
                    }
                    out.set.insert(id, opened.sealed.pack);
                }
                Err(e) => out.skipped.push(Skipped {
                    path: file.path,
                    code: e.code(),
                }),
            }
        }
        Ok(())
    }

    /// Brings one local shard ref to include the remote's tip: a fast-forward when this side is
    /// behind, nothing when it is ahead, a merge commit (the union of both trees, both tips as
    /// parents) when the two have diverged. Returns `(fast-forwarded, merged, files in)`.
    fn join(&mut self, name: &str, theirs: &CommitId) -> Result<(usize, usize, usize), StoreError> {
        for _ in 0..MAX_ATTEMPTS {
            let ours = self.repo.ref_tip(name)?;
            let Some(mine) = ours.clone() else {
                match self.repo.set_ref(name, None, theirs) {
                    Ok(()) => {
                        let n = self.repo.list(theirs)?.len();
                        return Ok((1, 0, n));
                    }
                    Err(StoreError::Moved) => continue,
                    Err(e) => return Err(e),
                }
            };
            if &mine == theirs || self.repo.is_ancestor(theirs, &mine)? {
                return Ok((0, 0, 0));
            }
            if self.repo.is_ancestor(&mine, theirs)? {
                match self.repo.set_ref(name, Some(&mine), theirs) {
                    Ok(()) => {
                        let n = self
                            .repo
                            .list(theirs)?
                            .len()
                            .saturating_sub(self.repo.list(&mine)?.len());
                        return Ok((1, 0, n));
                    }
                    Err(StoreError::Moved) => continue,
                    Err(e) => return Err(e),
                }
            }
            let have: BTreeMap<String, String> = self
                .repo
                .list(&mine)?
                .into_iter()
                .map(|f| (f.path, f.blob))
                .collect();
            let mut missing: Vec<FileEntry> = Vec::new();
            for file in self.repo.list(theirs)? {
                match have.get(&file.path) {
                    None => missing.push(file),
                    Some(blob) if *blob == file.blob => {}
                    Some(_) => return Err(StoreError::Conflict(file.path)),
                }
            }
            let blobs: Vec<String> = missing.iter().map(|f| f.blob.clone()).collect();
            let bytes = self.repo.read_blobs(&blobs)?;
            let add: Vec<(String, Vec<u8>)> =
                missing.iter().map(|f| f.path.clone()).zip(bytes).collect();
            match self.repo.commit_add(
                name,
                Some(&mine),
                std::slice::from_ref(theirs),
                &add,
                "azlin: merge",
            ) {
                Ok(_) => return Ok((0, 1, add.len())),
                Err(StoreError::Moved) => {}
                Err(e) => return Err(e),
            }
        }
        Err(StoreError::Busy(name.to_string()))
    }

    /// Merges the shard tips a fetch brought in (see [`ShardRepo::fetch`]).
    ///
    /// # Errors
    ///
    /// [`StoreError::Conflict`] for a path with two different contents, [`StoreError::Busy`], or
    /// what the repository says.
    pub fn merge(&mut self, remote_tips: &[(String, CommitId)]) -> Result<SyncReport, StoreError> {
        let mut report = SyncReport::default();
        for (name, theirs) in remote_tips {
            if !is_union_ref(name) {
                continue;
            }
            let (ff, merged, files) = self.join(name, theirs)?;
            report.fast_forwarded += ff;
            report.merged += merged;
            report.files_in += files;
        }
        Ok(report)
    }

    /// Fetches the remote, merges, and pushes; if the remote refuses a push because it moved in
    /// the meantime, again (at most [`MAX_SYNC_ROUNDS`] times).
    ///
    /// # Errors
    ///
    /// [`StoreError::Busy`] when the remote keeps refusing, or what [`ShardStore::merge`] and the
    /// repository say.
    pub fn sync(&mut self, remote: &str) -> Result<SyncReport, StoreError> {
        let mut total = SyncReport::default();
        for _ in 0..MAX_SYNC_ROUNDS {
            total.rounds += 1;
            let theirs = self.repo.fetch(remote)?;
            self.follow_numbers(&theirs)?;
            let step = self.merge(&theirs)?;
            total.fast_forwarded += step.fast_forwarded;
            total.merged += step.merged;
            total.files_in += step.files_in;
            let theirs: BTreeMap<&str, &CommitId> =
                theirs.iter().map(|(n, c)| (n.as_str(), c)).collect();
            let ahead: Vec<String> = self
                .repo
                .list_refs(OWN_REFS)?
                .into_iter()
                .filter(|(name, _)| is_union_ref(name))
                .filter(|(name, tip)| theirs.get(name.as_str()).is_none_or(|t| *t != tip))
                .map(|(name, _)| name)
                .collect();
            if ahead.is_empty() {
                return Ok(total);
            }
            let refused = self.repo.push(remote, &ahead)?;
            total.pushed += ahead.len() - refused.len();
            if refused.is_empty() {
                return Ok(total);
            }
        }
        Err(StoreError::Busy(remote.to_string()))
    }
}

#[cfg(test)]
#[path = "store_test.rs"]
mod store_test;
