//! "Restore the drive as of Tuesday 10:00" (D42): the whole drive put back as its metadata
//! repository says it was at a time, as one new commit.
//!
//! An encrypted drive's index is a repository that keeps every state of the drive
//! (azlin-storage's `meta`), and it deletes no data object before its retention
//! ([`RETENTION`]: ninety days) is over, so every file version within the retention can come
//! back. A restore writes the drive's files as they were at the time on top of the current
//! head: files changed or deleted since come back, files made since go. Nothing in between is
//! lost - the drive as it was just before the restore stays in the history and comes back the
//! same way. A version whose bytes are gone from the bucket (the retention removed them, or they
//! were erased) is neither offered nor put back: a pointer to an object that is not there would
//! replace a good file with one that cannot be read.
//!
//! `.azlin` at the root - the drive's policy and the members' keys - is never restored: a
//! restore brings back no removed member and no old key.
//!
//! A plain (unencrypted) Azlin drive has no such history: its whole bucket goes back as the
//! drive's node kept it - every object as it was then, the objects made since gone, within the
//! node's retention (14 days) - asked of the token server ([`restore_bucket_as_of`]).

use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use azlin_contract::IdempotentScope;
use azul_storage::meta::{
    tree::walk, Bucket, Change, Commit, CommitOutcome, Conflict, MetaError, MetaRepo, Mode,
    ObjectId, Objects, Resolution, Sealer, RETENTION,
};

use crate::{
    error::CloudResult,
    shared::SharedKeyring,
    token::{TokenError, TokenServer},
};

/// The root folder no restore touches (the drive's policy and keys).
const RESERVED: &str = azul_storage::names::BOOKKEEPING;

/// What a drive-wide restore did.
#[derive(Debug)]
pub struct DriveRestore {
    /// The commit that was the drive's state at the time.
    pub state: ObjectId,
    /// Files put back (changed or deleted since).
    pub restored: usize,
    /// Files taken away (made since).
    pub removed: usize,
    /// Files that could not come back: their bytes are no longer in the bucket. They stay as
    /// they are now.
    pub missing: Vec<String>,
    /// The restore's commit; `None` when the drive was as it was then already.
    pub outcome: Option<CommitOutcome>,
}

/// The drive's state at `as_of` (seconds since 1970): the newest commit of `history` (newest
/// first, as [`MetaRepo::history`] lists it) made at or before then; `None` when the drive is
/// younger.
#[must_use]
pub fn state_at(history: &[(ObjectId, Commit)], as_of: i64) -> Option<ObjectId> {
    history
        .iter()
        .find(|(_, commit)| commit.committer.time <= as_of)
        .map(|(id, _)| *id)
}

/// Puts the whole drive of `repo` back as it was at `as_of` (seconds since 1970), as one commit
/// "Restore the drive as of <time>" (`resolve` decides what another device's concurrent change
/// meets, as for every commit). `None` when the drive is younger than `as_of`.
///
/// # Errors
///
/// When the repository cannot be read or the commit cannot be published.
pub fn restore_drive_as_of<B: Bucket, S: Sealer>(
    repo: &mut MetaRepo<B, S>,
    as_of: i64,
    resolve: &mut dyn FnMut(&Conflict) -> Resolution,
) -> Result<Option<DriveRestore>, MetaError> {
    // The newest head, and every commit of it (a lazy copy reads its packs whole).
    repo.pull()?;
    repo.fetch_all()?;
    let history = repo.history()?;
    let Some(state) = state_at(&history, as_of) else {
        return Ok(None);
    };
    let then = repo.objects().commit(&state)?.tree;
    let now = repo.root()?;
    let back = changes_back(repo.objects(), now.as_ref(), &then)?;
    // A file whose bytes are gone stays as it is: its pointer would name an object that is not
    // there (AZ-U24).
    let (changes, missing) = keep_restorable(repo, back.changes)?;
    let outcome = if changes.is_empty() {
        None
    } else {
        let message = format!("Restore the drive as of {}", crate::rfc3339(as_of));
        Some(repo.commit(&changes, &message, resolve)?)
    };
    Ok(Some(DriveRestore {
        state,
        restored: back.restored.saturating_sub(missing.len()),
        removed: back.removed,
        missing,
        outcome,
    }))
}

/// [`restore_drive_as_of`] for one folder of the drive (`folder` ends in `/`): what is outside it is
/// not touched. `None` when the drive is younger than `as_of`, and when the folder was not there then.
///
/// # Errors
///
/// `Unsupported` for a folder under `.azlin`; when the repository cannot be read or the commit cannot
/// be published.
pub fn restore_folder_as_of<B: Bucket, S: Sealer>(
    repo: &mut MetaRepo<B, S>,
    folder: &str,
    as_of: i64,
    resolve: &mut dyn FnMut(&Conflict) -> Resolution,
) -> Result<Option<DriveRestore>, MetaError> {
    if folder.starts_with(&format!("{RESERVED}/")) {
        return Err(MetaError::Unsupported(format!(
            "{folder} is the drive's policy and keys: never restored"
        )));
    }
    repo.pull()?;
    repo.fetch_all()?;
    let history = repo.history()?;
    let Some(state) = state_at(&history, as_of) else {
        return Ok(None);
    };
    // The folder and what is in it, of a whole tree.
    let name = folder.trim_end_matches('/');
    let inside = |all: BTreeMap<String, (Mode, ObjectId)>| -> BTreeMap<String, (Mode, ObjectId)> {
        all.into_iter()
            .filter(|(path, _)| path == name || path.starts_with(folder))
            .collect()
    };
    let then = inside(entries(repo.objects(), Some(&repo.objects().commit(&state)?.tree))?);
    if then.is_empty() {
        return Ok(None);
    }
    let now = inside(entries(repo.objects(), repo.root()?.as_ref())?);
    let back = changes_between(&now, &then);
    let (changes, missing) = keep_restorable(repo, back.changes)?;
    let outcome = if changes.is_empty() {
        None
    } else {
        let message = format!("Restore {folder} as of {}", crate::rfc3339(as_of));
        Some(repo.commit(&changes, &message, resolve)?)
    };
    Ok(Some(DriveRestore {
        state,
        restored: back.restored.saturating_sub(missing.len()),
        removed: back.removed,
        missing,
        outcome,
    }))
}

/// `changes` without the files whose bytes have left the bucket, and the paths of those.
#[cfg(feature = "encryption")]
fn keep_restorable<B: Bucket, S: Sealer>(
    repo: &MetaRepo<B, S>,
    changes: Vec<Change>,
) -> Result<(Vec<Change>, Vec<String>), MetaError> {
    let blobs: Vec<ObjectId> = changes
        .iter()
        .filter_map(|change| match change {
            Change::Put { id, .. } => Some(*id),
            Change::Folder { .. } | Change::Delete { .. } => None,
        })
        .collect();
    let gone: std::collections::HashSet<ObjectId> = azul_storage::meta::gone_objects(repo, &blobs)?
        .into_iter()
        .collect();
    if gone.is_empty() {
        return Ok((changes, Vec::new()));
    }
    let mut kept = Vec::new();
    let mut missing = Vec::new();
    for change in changes {
        match change {
            Change::Put { path, id } if gone.contains(&id) => missing.push(path),
            other => kept.push(other),
        }
    }
    Ok((kept, missing))
}

/// Without encrypted drives there are no pointers to judge: every change stays.
#[cfg(not(feature = "encryption"))]
fn keep_restorable<B: Bucket, S: Sealer>(
    _repo: &MetaRepo<B, S>,
    changes: Vec<Change>,
) -> Result<(Vec<Change>, Vec<String>), MetaError> {
    Ok((changes, Vec::new()))
}

/// One stored version of a file of an encrypted drive: its content object, when it became the
/// drive's (seconds since 1970) and the device that committed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileVersion {
    pub id: ObjectId,
    pub at: i64,
    pub device: String,
}

/// Every version of the file `path` that can still be brought back, oldest first: each content
/// the file had, once per change (a commit that left it as it was adds none; a delete and a later
/// file of that name are two lives of the name, both listed) - those inside the retention
/// ([`RETENTION`]: a version replaced longer ago than that is not offered; the current one always
/// is) whose bytes are still in the bucket.
///
/// # Errors
///
/// When the repository cannot be read.
pub fn file_versions<B: Bucket, S: Sealer>(
    repo: &mut MetaRepo<B, S>,
    path: &str,
) -> Result<Vec<FileVersion>, MetaError> {
    repo.pull()?;
    repo.fetch_all()?;
    let history = repo.history()?;
    let today = repo.store().now();
    // Oldest first: (the version, the moment the next change replaced it).
    let mut listed: Vec<(FileVersion, Option<i64>)> = Vec::new();
    let mut last: Option<ObjectId> = None;
    for (_, commit) in history.iter().rev() {
        let now = entries(repo.objects(), Some(&commit.tree))?;
        let id = match now.get(path) {
            Some((Mode::File, id)) => Some(*id),
            _ => None,
        };
        if last != id {
            // A change: the version before it ends here.
            if let Some((_, ended)) = listed.last_mut() {
                ended.get_or_insert(commit.committer.time);
            }
        }
        if let Some(id) = id.filter(|id| last != Some(*id)) {
            listed.push((
                FileVersion {
                    id,
                    at: commit.committer.time,
                    device: commit.committer.name.clone(),
                },
                None,
            ));
        }
        last = id;
    }
    let inside: Vec<FileVersion> = listed
        .into_iter()
        .filter(|(_, ended)| ended.is_none_or(|ended| RETENTION.offers(ended, today)))
        .map(|(version, _)| version)
        .collect();
    drop_gone(repo, inside)
}

/// `versions` without those whose bytes are no longer in the bucket.
#[cfg(feature = "encryption")]
fn drop_gone<B: Bucket, S: Sealer>(
    repo: &MetaRepo<B, S>,
    versions: Vec<FileVersion>,
) -> Result<Vec<FileVersion>, MetaError> {
    let blobs: Vec<ObjectId> = versions.iter().map(|version| version.id).collect();
    let gone: std::collections::HashSet<ObjectId> = azul_storage::meta::gone_objects(repo, &blobs)?
        .into_iter()
        .collect();
    Ok(versions
        .into_iter()
        .filter(|version| !gone.contains(&version.id))
        .collect())
}

#[cfg(not(feature = "encryption"))]
fn drop_gone<B: Bucket, S: Sealer>(
    _repo: &MetaRepo<B, S>,
    versions: Vec<FileVersion>,
) -> Result<Vec<FileVersion>, MetaError> {
    Ok(versions)
}

/// Puts the version `id` of the file `path` back as the drive's (a stored version, or a file
/// deleted since), as one commit "Restore <path>"; the drive's devices bring it down with
/// their next pass. `.azlin` is never restored.
///
/// # Errors
///
/// When `path` is under `.azlin`, or the commit cannot be published.
pub fn restore_file_version<B: Bucket, S: Sealer>(
    repo: &mut MetaRepo<B, S>,
    path: &str,
    id: ObjectId,
    resolve: &mut dyn FnMut(&Conflict) -> Resolution,
) -> Result<CommitOutcome, MetaError> {
    if path == RESERVED || path.starts_with(&format!("{RESERVED}/")) {
        return Err(MetaError::Unsupported(format!(
            "{path} is the drive's policy and keys: never restored"
        )));
    }
    repo.pull()?;
    repo.fetch_all()?;
    // A version whose bytes are gone is not put back over a good file (AZ-U24).
    let (changes, missing) = keep_restorable(
        repo,
        vec![Change::Put {
            path: path.to_string(),
            id,
        }],
    )?;
    if !missing.is_empty() {
        return Err(MetaError::Expired {
            key: path.to_string(),
        });
    }
    repo.commit(&changes, &format!("Restore {path}"), resolve)
}

/// The changes that turn the drive's tree `now` (`None`: empty) into `then`.
struct Back {
    changes: Vec<Change>,
    restored: usize,
    removed: usize,
}

fn changes_back(
    objects: &Objects,
    now: Option<&ObjectId>,
    then: &ObjectId,
) -> Result<Back, MetaError> {
    Ok(changes_between(&entries(objects, now)?, &entries(objects, Some(then))?))
}

/// The changes that turn the files and folders `now` into `then`.
fn changes_between(
    now: &BTreeMap<String, (Mode, ObjectId)>,
    then: &BTreeMap<String, (Mode, ObjectId)>,
) -> Back {
    let mut changes = Vec::new();
    let mut removed = 0;
    // What is there now and was not then (or as something else): the top-most entry goes, with
    // everything in it.
    let gone: Vec<&String> = now
        .iter()
        .filter(|(path, (mode, _))| then.get(*path).is_none_or(|(was, _)| was != mode))
        .map(|(path, _)| path)
        .collect();
    for path in &gone {
        if now[*path].0 == Mode::File {
            removed += 1;
        }
        let inside_another = gone
            .iter()
            .any(|other| path.starts_with(&format!("{other}/")));
        if !inside_another {
            changes.push(Change::Delete {
                path: (*path).clone(),
            });
        }
    }
    // The folders and files of then, where they are not as they were.
    let mut puts = Vec::new();
    for (path, (mode, id)) in then {
        if now.get(path) == Some(&(*mode, *id)) {
            continue;
        }
        match mode {
            Mode::Tree if now.get(path).is_none_or(|(is, _)| *is != Mode::Tree) => {
                changes.push(Change::Folder { path: path.clone() });
            }
            Mode::Tree => {}
            Mode::File => puts.push(Change::Put {
                path: path.clone(),
                id: *id,
            }),
        }
    }
    let restored = puts.len();
    changes.extend(puts);
    Back {
        changes,
        restored,
        removed,
    }
}

/// Every file and folder of the tree `root` (`None`: none) by path, without `.azlin`.
fn entries(
    objects: &Objects,
    root: Option<&ObjectId>,
) -> Result<BTreeMap<String, (Mode, ObjectId)>, MetaError> {
    let Some(root) = root else {
        return Ok(BTreeMap::new());
    };
    let mut all = walk(objects, root)?;
    all.retain(|path, _| path != RESERVED && !path.starts_with(&format!("{RESERVED}/")));
    Ok(all)
}

/// How a plain drive's restore at the token server ended ([`restore_bucket_as_of`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BucketRestore {
    /// The drive's node put the bucket back: the objects it changed.
    Done { request: String, objects: u64 },
    /// The node did not (its word).
    Failed { request: String, error: String },
    /// Still waiting for the node when the wait was over: the request to ask about later
    /// ([`TokenServer::restore_status`]).
    Queued { request: String },
}

/// A plain Azlin drive's whole bucket back as it was at `as_of` (seconds since 1970), from its
/// node's retention: the token server queues the restore - a grant, sent under the drive's lock
/// with its newest drive token ([`SharedKeyring::with_drive_token`]) - and the drive's node
/// applies it; its progress is asked every `poll` until it is over or `wait` is. Blocks.
///
/// # Errors
///
/// When the device keeps no session of the drive or the token server refuses the restore.
pub fn restore_bucket_as_of(
    server: &TokenServer<'_>,
    shared: &SharedKeyring,
    drive_id: &str,
    as_of: i64,
    poll: Duration,
    wait: Duration,
) -> CloudResult<BucketRestore> {
    let started = Instant::now();
    let as_of = crate::rfc3339(as_of);
    // one key across the retries of this restore (crate::outbox): asked again, queued once
    let what = format!("\n{as_of}");
    let queued = shared.with_drive_token(drive_id, |token| {
        shared.outbox().send(IdempotentScope::Restore, drive_id, &what, |key| {
            server.restore(drive_id, token, "", &as_of, key)
        })
    })??;
    let request = queued["request_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    if request.is_empty() {
        return Err(TokenError::Protocol(String::from(
            "the token server queued the restore without a request id",
        ))
        .into());
    }
    loop {
        let state = shared.with_drive_token(drive_id, |token| {
            server.restore_status(drive_id, token, &request)
        })??;
        match state["status"].as_str() {
            Some("done") => {
                let objects = state["objects"].as_u64().unwrap_or(0);
                return Ok(BucketRestore::Done { request, objects });
            }
            Some("failed" | "refused") => {
                let error = state["error"]
                    .as_str()
                    .unwrap_or("the drive's node did not restore it")
                    .to_string();
                return Ok(BucketRestore::Failed { request, error });
            }
            _ => {}
        }
        if started.elapsed() >= wait {
            return Ok(BucketRestore::Queued { request });
        }
        std::thread::sleep(poll);
    }
}
