//! The versions of the files of a space, and how an old one comes back.
//!
//! The index of a space is a repository that keeps every state (azlin-storage's `meta`). A version
//! can come back while its retention runs (`RETENTION`: 90 days after it was replaced or deleted).
//! A restore is a new commit: the version it replaces stays in the history.

use azcloud_kit::restore::{file_versions, restore_file_version, restore_folder_as_of};
use azul_storage::{
    crypto::{DriveKey, ObjectId as DataId},
    meta::{pointer, Conflict, DriveBucket, MetaError, MetaRepo, ObjectId, RepoOptions, Resolution, RETENTION},
    DriveError,
};

use crate::{
    space::{Bucket, Ready, Space},
    util::{corrupt, invalid, missing, Result},
};

/// One version of a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    /// What [`Space::restore_version`] takes. Empty for a delete.
    pub id: String,
    /// When it was written, in seconds since 1970.
    pub at: i64,
    /// Its size. 0 for a delete.
    pub size: u64,
    /// Whether the file was deleted then.
    pub deleted: bool,
    /// The device that wrote it.
    pub device: String,
}

/// What a restore as of a time did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Restored {
    /// Files that are as they were.
    pub restored: usize,
    /// Files that were made since and are gone.
    pub removed: usize,
    /// Files whose bytes are no longer kept: they stay as they are.
    pub missing: usize,
}

/// What a member that only reads hears.
const NO_RESTORE: &str = "a viewer restores no files";

type Repo = MetaRepo<DriveBucket<Bucket>, DriveKey>;

pub(crate) fn of_meta(e: MetaError) -> DriveError {
    match e {
        MetaError::Drive(e) => e,
        MetaError::Conflict { key } => DriveError::Conflict { key },
        MetaError::Corrupt { key, reason } => DriveError::Corrupt { key, reason },
        MetaError::Unsupported(why) => DriveError::Unsupported(why),
        MetaError::Expired { key } => missing(format!("{key} (its bytes are no longer kept)")),
        // The index itself: it is not under this key, is older than it was, or lacks something. The drive
        // answered, and will answer the same the next time.
        e @ (MetaError::Sealed { .. }
        | MetaError::NoRepository
        | MetaError::Rollback { .. }
        | MetaError::MissingObject { .. }) => corrupt("the index of the space", e.to_string()),
        other => DriveError::Io(other.to_string()),
    }
}

/// Another device's change and the restore meet: both stay.
fn keep_both(_: &Conflict) -> Resolution {
    Resolution::KeepBoth
}

fn check_file(path: &str) -> Result<()> {
    if path.is_empty() || path.ends_with('/') {
        return Err(invalid(format!("\"{path}\" is a folder: a version is of a file")));
    }
    azul_storage::key::check_key(path)
}

impl Space {
    fn repo(&self, ready: &Ready) -> Result<Repo> {
        let options = RepoOptions { cache_dir: None, lazy: false, restore: self.svc.host.restore.clone() };
        MetaRepo::open_with(
            DriveBucket::new(std::sync::Arc::clone(&self.bucket)),
            ready.index_key.clone(),
            &azul_storage::ids::new_uuid(),
            &self.svc.host.device,
            &options,
        )
        .map_err(of_meta)
    }

    /// The versions of the file `path` that can come back, and its deletes, newest first. The file
    /// need not exist now.
    ///
    /// # Errors
    ///
    /// `NotFound` for a path that never was a file here.
    pub fn versions(&self, path: &str) -> Result<Vec<Version>> {
        check_file(path)?;
        let ready = self.ready()?;
        let mut repo = self.repo(&ready)?;
        let kept = file_versions(&mut repo, path).map_err(of_meta)?;
        // The changes of the path in the order they were made, each with the object the bytes are in.
        // A delete has none.
        let today = repo.store().now();
        let mut found: Vec<(Version, Option<DataId>)> = Vec::with_capacity(kept.len());
        let mut last = None;
        for (state, commit) in repo.history().map_err(of_meta)?.iter().rev() {
            let now = repo.file_at(state, path).map_err(of_meta)?;
            if now == last {
                continue;
            }
            let (at, device) = (commit.committer.time, commit.committer.name.clone());
            match now {
                Some(id) if kept.iter().any(|version| version.id == id && version.at == at) => {
                    let bytes = repo.objects().blob(&id).map_err(of_meta)?;
                    let entry = pointer::decode(bytes).map_err(|why| corrupt(path, why))?;
                    let version = Version { id: id.to_hex(), at, size: entry.size, deleted: false, device };
                    found.push((version, entry.object.map(|object| object.id)));
                }
                None if RETENTION.offers(at, today) => {
                    found.push((Version { id: String::new(), at, size: 0, deleted: true, device }, None));
                }
                _ => {}
            }
            last = now;
        }
        if found.is_empty() {
            return Err(missing(path));
        }
        // A key change seals the key of every file again. The bytes are the same object: that is no
        // version of the file. The first time it was written counts.
        found.dedup_by(|(_, object), (_, before)| object.is_some() && object == before);
        found.reverse();
        Ok(found.into_iter().map(|(version, _)| version).collect())
    }

    /// Makes the version `id` of the file `path` the current one.
    ///
    /// # Errors
    ///
    /// `NotFound` for an id that is no version of this file, `Denied` for a member that does not
    /// write here.
    pub fn restore_version(&self, path: &str, id: &str) -> Result<()> {
        check_file(path)?;
        let ready = self.ready_to_write(NO_RESTORE)?;
        let mut repo = self.repo(&ready)?;
        // Only a version of this very file: an id of another file would put its bytes here.
        let version = file_versions(&mut repo, path)
            .map_err(of_meta)?
            .into_iter()
            .map(|version| version.id)
            .find(|version| version.to_hex() == id)
            .ok_or_else(|| missing(format!("version {id} of {path}")))?;
        self.put_back(&mut repo, path, version)
    }

    fn put_back(&self, repo: &mut Repo, path: &str, version: ObjectId) -> Result<()> {
        restore_file_version(repo, path, version, &mut keep_both).map_err(of_meta)?;
        self.forget_open();
        Ok(())
    }

    /// Puts the file `path`, or the folder `path` (ending in `/`), back as it was at `time` (seconds
    /// since 1970). In a folder, files made since go; they stay in the history.
    ///
    /// # Errors
    ///
    /// `NotFound` when there was no such file or folder then, `Denied` for a member that does not
    /// write here.
    pub fn restore_as_of(&self, path: &str, time: i64) -> Result<Restored> {
        let ready = self.ready_to_write(NO_RESTORE)?;
        let mut repo = self.repo(&ready)?;
        if path.ends_with('/') {
            azul_storage::key::check_prefix(path)?;
            let done = restore_folder_as_of(&mut repo, path, time, &mut keep_both)
                .map_err(of_meta)?
                .ok_or_else(|| missing(format!("{path} at that time")))?;
            self.forget_open();
            return Ok(Restored { restored: done.restored, removed: done.removed, missing: done.missing.len() });
        }
        check_file(path)?;
        repo.pull().and_then(|_| repo.fetch_all()).map_err(of_meta)?;
        let history = repo.history().map_err(of_meta)?;
        let then = azcloud_kit::restore::state_at(&history, time)
            .map(|state| repo.file_at(&state, path))
            .transpose()
            .map_err(of_meta)?
            .flatten()
            .ok_or_else(|| missing(format!("{path} at that time")))?;
        let now = repo.head().map(|head| repo.file_at(&head, path)).transpose().map_err(of_meta)?.flatten();
        if now == Some(then) {
            return Ok(Restored::default());
        }
        self.put_back(&mut repo, path, then)?;
        Ok(Restored { restored: 1, ..Restored::default() })
    }
}
