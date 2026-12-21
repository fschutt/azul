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

use azul_crypto::ids::KeyId;

use crate::algs::{HashId, SHA384};
use crate::fold::PackSet;
use crate::limits::{Notes, MAX_SIGNATURE_BYTES};
use crate::ops::{
    hex, id_text, open, pack_file_name, parse_id_text, parse_pack_file_name, shard_of, EntityKind,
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
/// The most signature sidecars one load reads.
pub const MAX_LOAD_SIDECARS: usize = 4_000_000;
/// The most bytes one signature sidecar holds (a set of several signatures; one signature is at
/// most [`MAX_SIGNATURE_BYTES`]).
pub const MAX_SIDECAR_BYTES: usize = 4 * MAX_SIGNATURE_BYTES;
/// How many digits of the digest of a sidecar's bytes its file name carries.
pub const SIDECAR_TAG_LEN: usize = 16;
/// A sidecar file ends with this.
pub const SIDECAR_SUFFIX: &str = ".sig";
/// The most bytes one sealed pack file holds (a pack is at most 4 MiB; the envelope adds a little).
pub const MAX_SEALED_BYTES: usize = 5 * 1024 * 1024;
/// The most sealed pack files one load reads.
pub const MAX_LOAD_SEALED: usize = 2_000_000;
/// A sealed pack file ends with this.
pub const SEALED_SUFFIX: &str = ".sealed";
/// The digits of a recipient's key id in the name of a sealed pack file.
pub const SEALED_KEY_LEN: usize = 32;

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

    /// Why the last fetch brought only a part: the files did not all come, everything else did.
    fn shortfall(&mut self) -> Option<StoreError> {
        None
    }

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

    /// The kind of entity a shard of this kind holds.
    #[must_use]
    pub fn entity_kind(self) -> EntityKind {
        match self {
            ShardKind::Issues => EntityKind::Issue,
            ShardKind::Pulls => EntityKind::Pull,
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
/// The refs of the copied files start with this ([`crate::files`]; also merged by union).
pub const FILES_PREFIX: &str = "refs/azlin/files/";
/// The ref of the keys and the rules that say whose signatures count (also merged by union).
pub const POLICY_REF: &str = "refs/azlin/policy";

/// Whether `name` is a ref whose tree is a set of immutable files that two sides merge by union:
/// a shard, the identities, the policy, the state of a source. (The numbers chain is not: it
/// fast-forwards.)
#[must_use]
pub fn is_union_ref(name: &str) -> bool {
    name.starts_with(PREFIX)
        || name == IDENTITIES_REF
        || name == POLICY_REF
        || name.starts_with(SOURCES_PREFIX)
        || name.starts_with(FILES_PREFIX)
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

/// The path of a signature sidecar in a shard's tree: `<entity id>/<pack id>.<tag>.sig`. The tag
/// is the start of the digest of the file's bytes, so two different sets for one pack are two
/// files and the same set twice is one.
#[must_use]
pub fn sidecar_path(entity: &HashId, pack: &HashId, tag: &str) -> String {
    format!("{}/{}.{tag}{SIDECAR_SUFFIX}", id_text(entity), id_text(pack))
}

/// The entity id, the pack id and the tag of a path made by [`sidecar_path`]; `None` for any
/// other path.
#[must_use]
pub fn parse_sidecar_path(path: &str) -> Option<(HashId, HashId, String)> {
    let (folder, file) = path.split_once('/')?;
    let stem = file.strip_suffix(SIDECAR_SUFFIX)?;
    let (pack, tag) = stem.rsplit_once('.')?;
    let tag_ok = tag.len() == SIDECAR_TAG_LEN
        && tag.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !tag_ok {
        return None;
    }
    Some((parse_id_text(folder)?, parse_id_text(pack)?, tag.to_string()))
}

/// The tag a sidecar with these bytes carries in its name, or `None` when this build cannot
/// compute SHA-384.
fn sidecar_tag(bytes: &[u8], hasher: &dyn PackHasher) -> Option<String> {
    let digest = hasher.digest(SHA384, bytes)?;
    Some(hex(&digest).chars().take(SIDECAR_TAG_LEN).collect())
}

/// A signature file beside a pack: the binary form of one signature set (`azul_crypto::sig`)
/// made over the pack's id. It never changes; a stronger set later is another file. The store
/// keeps it and does not judge it ([`crate::signing`] does).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sidecar {
    pub kind: EntityKind,
    /// The entity the pack belongs to (the folder).
    pub entity: HashId,
    /// The pack that was signed.
    pub pack: HashId,
    /// The start of the digest of `bytes`, as written in the file name.
    pub tag: String,
    pub bytes: Vec<u8>,
}

impl Sidecar {
    /// A sidecar for `pack`, named by its bytes.
    ///
    /// # Errors
    ///
    /// [`StoreError::Limit`] when the bytes are over [`MAX_SIDECAR_BYTES`] or this build cannot
    /// compute SHA-384.
    pub fn new(
        kind: EntityKind,
        entity: HashId,
        pack: HashId,
        bytes: Vec<u8>,
        hasher: &dyn PackHasher,
    ) -> Result<Sidecar, StoreError> {
        if bytes.len() > MAX_SIDECAR_BYTES {
            return Err(StoreError::Limit(format!(
                "a signature file of {} bytes (the most is {MAX_SIDECAR_BYTES})",
                bytes.len()
            )));
        }
        let tag = sidecar_tag(&bytes, hasher)
            .ok_or_else(|| StoreError::Limit(String::from("no SHA-384 in this build")))?;
        Ok(Sidecar {
            kind,
            entity,
            pack,
            tag,
            bytes,
        })
    }

    /// Where the file is in its shard's tree.
    #[must_use]
    pub fn path(&self) -> String {
        sidecar_path(&self.entity, &self.pack, &self.tag)
    }

    /// The ref of the shard the file belongs to.
    #[must_use]
    pub fn shard_ref(&self) -> String {
        ShardKind::of(self.kind).ref_name(shard_of(&self.entity))
    }
}

/// The path of a sealed pack in a shard's tree: `<entity id>/<pack id>.<recipient key id>.sealed`.
/// The pack's own file (`.cbor`) is not there: the repository holds the envelope only.
#[must_use]
pub fn sealed_path(entity: &HashId, pack: &HashId, recipient: &KeyId) -> String {
    format!(
        "{}/{}.{}{SEALED_SUFFIX}",
        id_text(entity),
        id_text(pack),
        recipient.to_hex()
    )
}

/// The entity id, the pack id and the recipient of a path made by [`sealed_path`]; `None` for any
/// other path.
#[must_use]
pub fn parse_sealed_path(path: &str) -> Option<(HashId, HashId, KeyId)> {
    let (folder, file) = path.split_once('/')?;
    let stem = file.strip_suffix(SEALED_SUFFIX)?;
    let (pack, key) = stem.rsplit_once('.')?;
    if key.len() != SEALED_KEY_LEN || !key.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return None;
    }
    Some((parse_id_text(folder)?, parse_id_text(pack)?, KeyId::from_hex(key)?))
}

/// A pack that is kept as an envelope for one recipient ([`crate::sealed`]). The store keeps it
/// and does not open it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedFile {
    pub kind: EntityKind,
    /// The entity the pack belongs to (the folder).
    pub entity: HashId,
    /// The id of the pack inside the envelope (the hash of its plaintext).
    pub pack: HashId,
    /// The key the envelope was sealed to.
    pub recipient: KeyId,
    pub bytes: Vec<u8>,
}

impl SealedFile {
    /// Where the file is in its shard's tree.
    #[must_use]
    pub fn path(&self) -> String {
        sealed_path(&self.entity, &self.pack, &self.recipient)
    }

    /// The ref of the shard the file belongs to.
    #[must_use]
    pub fn shard_ref(&self) -> String {
        ShardKind::of(self.kind).ref_name(shard_of(&self.entity))
    }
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
    /// The signature files beside the packs, as found (not judged).
    pub sidecars: Vec<Sidecar>,
    /// The packs kept as envelopes, as found (not opened).
    pub sealed: Vec<SealedFile>,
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
        let mut groups: BTreeMap<String, Vec<(String, &[u8])>> = BTreeMap::new();
        for sealed in packs {
            let entity = entity_of(sealed);
            let name = ShardKind::of(sealed.pack.kind).ref_name(shard_of(&entity));
            groups
                .entry(name)
                .or_default()
                .push((pack_path(&entity, &sealed.id), sealed.bytes.as_slice()));
        }
        self.write_groups(groups, "packs")
    }

    /// Writes signature files into the shards of the packs they sign. A file a shard has already
    /// is not written again. A signature never touches its pack: the pack's id stays the same.
    ///
    /// # Errors
    ///
    /// As [`ShardStore::append`].
    pub fn append_sidecars(&mut self, sidecars: &[Sidecar]) -> Result<AppendReport, StoreError> {
        let mut groups: BTreeMap<String, Vec<(String, &[u8])>> = BTreeMap::new();
        for sidecar in sidecars {
            groups
                .entry(sidecar.shard_ref())
                .or_default()
                .push((sidecar.path(), sidecar.bytes.as_slice()));
        }
        self.write_groups(groups, "signatures")
    }

    /// Writes sealed packs into the shards of their entities. A pack is sealed once for each
    /// recipient; a file the shard has already is not written again.
    ///
    /// # Errors
    ///
    /// As [`ShardStore::append`].
    pub fn append_sealed(&mut self, files: &[SealedFile]) -> Result<AppendReport, StoreError> {
        let mut groups: BTreeMap<String, Vec<(String, &[u8])>> = BTreeMap::new();
        for file in files {
            if file.bytes.len() > MAX_SEALED_BYTES {
                return Err(StoreError::Limit(format!(
                    "a sealed pack of {} bytes (the most is {MAX_SEALED_BYTES})",
                    file.bytes.len()
                )));
            }
            groups
                .entry(file.shard_ref())
                .or_default()
                .push((file.path(), file.bytes.as_slice()));
        }
        self.write_groups(groups, "sealed packs")
    }

    /// Writes files into shard refs, one commit per shard; the shared part of the two appends.
    pub(crate) fn write_groups(
        &mut self,
        groups: BTreeMap<String, Vec<(String, &[u8])>>,
        what: &str,
    ) -> Result<AppendReport, StoreError> {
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
                for (path, bytes) in &files {
                    if !have.contains(path) && !add.iter().any(|(p, _)| p == path) {
                        add.push((path.clone(), bytes.to_vec()));
                    }
                }
                if add.is_empty() {
                    report.existing += files.len();
                    done = true;
                    break;
                }
                let message = format!("azlin: {} {what}", add.len());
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
                self.load_shard(hasher, *kind, &kind.ref_name(shard), None, &mut out)?;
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
            kind,
            &kind.ref_name(shard_of(entity)),
            Some(&folder),
            &mut out,
        )?;
        Ok(out)
    }

    fn load_shard(
        &self,
        hasher: &dyn PackHasher,
        kind: ShardKind,
        name: &str,
        only: Option<&str>,
        out: &mut Loaded,
    ) -> Result<(), StoreError> {
        let Some(tip) = self.repo.ref_tip(name)? else {
            return Ok(());
        };
        out.shards += 1;
        let mut wanted: Vec<(FileEntry, HashId, HashId)> = Vec::new();
        let mut signed: Vec<(FileEntry, HashId, HashId, String)> = Vec::new();
        let mut kept: Vec<(FileEntry, HashId, HashId, KeyId)> = Vec::new();
        for file in self.repo.list(&tip)? {
            if only.is_some_and(|prefix| !file.path.starts_with(prefix)) {
                continue;
            }
            match parse_pack_path(&file.path) {
                Some((entity, pack)) => wanted.push((file, entity, pack)),
                None => match parse_sidecar_path(&file.path) {
                    Some((entity, pack, tag)) => signed.push((file, entity, pack, tag)),
                    None => match parse_sealed_path(&file.path) {
                        Some((entity, pack, recipient)) => kept.push((file, entity, pack, recipient)),
                        None => out.skipped.push(Skipped {
                            path: file.path,
                            code: "store-not-a-pack",
                        }),
                    },
                },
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
        self.load_sidecars(hasher, kind, signed, out)?;
        self.load_sealed(kind, kept, out)
    }

    /// Reads the sealed pack files of one shard. A file over [`MAX_SEALED_BYTES`] is skipped with
    /// a reason; the load goes on.
    fn load_sealed(
        &self,
        kind: ShardKind,
        mut kept: Vec<(FileEntry, HashId, HashId, KeyId)>,
        out: &mut Loaded,
    ) -> Result<(), StoreError> {
        let room = MAX_LOAD_SEALED.saturating_sub(out.sealed.len());
        if kept.len() > room {
            out.notes.add(
                "sealed packs",
                MAX_LOAD_SEALED as u64,
                (out.sealed.len() + kept.len()) as u64,
            );
            kept.truncate(room);
        }
        let blobs: Vec<String> = kept.iter().map(|(f, _, _, _)| f.blob.clone()).collect();
        let bytes = self.repo.read_blobs(&blobs)?;
        for ((file, entity, pack, recipient), bytes) in kept.into_iter().zip(bytes) {
            if bytes.len() > MAX_SEALED_BYTES {
                out.skipped.push(Skipped {
                    path: file.path,
                    code: "store-sealed-too-large",
                });
                continue;
            }
            out.sealed.push(SealedFile {
                kind: kind.entity_kind(),
                entity,
                pack,
                recipient,
                bytes,
            });
        }
        Ok(())
    }

    /// Reads the signature files of one shard. A file over [`MAX_SIDECAR_BYTES`] or whose name
    /// does not match its bytes is skipped with a reason; the load goes on.
    fn load_sidecars(
        &self,
        hasher: &dyn PackHasher,
        kind: ShardKind,
        mut signed: Vec<(FileEntry, HashId, HashId, String)>,
        out: &mut Loaded,
    ) -> Result<(), StoreError> {
        let room = MAX_LOAD_SIDECARS.saturating_sub(out.sidecars.len());
        if signed.len() > room {
            out.notes.add(
                "signatures",
                MAX_LOAD_SIDECARS as u64,
                (out.sidecars.len() + signed.len()) as u64,
            );
            signed.truncate(room);
        }
        let blobs: Vec<String> = signed.iter().map(|(f, _, _, _)| f.blob.clone()).collect();
        let bytes = self.repo.read_blobs(&blobs)?;
        for ((file, entity, pack, tag), bytes) in signed.into_iter().zip(bytes) {
            if bytes.len() > MAX_SIDECAR_BYTES {
                out.skipped.push(Skipped {
                    path: file.path,
                    code: "store-sidecar-too-large",
                });
                continue;
            }
            if sidecar_tag(&bytes, hasher).is_some_and(|real| real != tag) {
                out.skipped.push(Skipped {
                    path: file.path,
                    code: "store-sidecar-name",
                });
                continue;
            }
            out.sidecars.push(Sidecar {
                kind: kind.entity_kind(),
                entity,
                pack,
                tag,
                bytes,
            });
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
            let short = self.repo.shortfall();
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
                .filter(|(name, _)| short.is_none() || !name.starts_with(FILES_PREFIX))
                .map(|(name, _)| name)
                .collect();
            if ahead.is_empty() {
                return short.map_or(Ok(total), Err);
            }
            let refused = self.repo.push(remote, &ahead)?;
            total.pushed += ahead.len() - refused.len();
            if refused.is_empty() {
                // The issues are merged and sent. The files that did not come are said.
                return short.map_or(Ok(total), Err);
            }
        }
        Err(StoreError::Busy(remote.to_string()))
    }
}

#[cfg(test)]
#[path = "store_test.rs"]
mod store_test;
