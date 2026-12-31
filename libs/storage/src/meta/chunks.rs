//! The index of the chunks in the tree of the drive ([`crate::content::places`]).
//!
//! `.azlin/chunks` and `.azlin/lists` are folders like others, so they are part of every entry, and a state of the drive from last week has the index of the
//! chunks from last week. Their files are no files of the drive: no listing shows them, and no change of a file reaches them.

use super::{
    bucket::Bucket,
    index::{to_drive, MetaIndex},
    merge::{merge_trees, Conflict, Merged, Resolution},
    objects::{Mode, ObjectId, Objects},
    repo::Local,
    seal::Sealer,
    shard,
    tree::{apply, entry_at, Change},
    wal::Packs,
    MetaError,
};
use crate::{
    content::{
        join,
        places::{in_chunks, ChunkPlaces, Files, Landed, Look, Note, OnTop, State, CHUNKS, LISTS},
    },
    encrypted::IndexChange,
    meta::reclaim::Released,
    DriveError,
};

/// How deep the folders of the index of the chunks go: `packs-04/000/0f`, and one more for a later version.
const DEEPEST: usize = 4;

/// The name of the state of the chunks in the tree `root`: that of their folder. A tree without one has the empty name.
pub(super) fn state_of(objects: &Objects, root: &ObjectId) -> Result<String, MetaError> {
    Ok(apart(objects, root)?.chunks.map(|folder| folder.to_hex()).unwrap_or_default())
}

/// The files of the index of the chunks, from trees and blobs that are all on this device.
pub(super) fn files_in(objects: &Objects, folder: &ObjectId) -> Result<Files, MetaError> {
    let mut files = Files::new();
    for (name, id) in blobs_in(objects, folder)? {
        files.insert(name, objects.blob(&id)?.to_vec());
    }
    Ok(files)
}

/// The files of the index of the chunks in the tree `root`.
pub(super) fn files_at(objects: &Objects, root: &ObjectId) -> Result<Files, MetaError> {
    match apart(objects, root)?.chunks {
        Some(folder) => files_in(objects, &folder),
        None => Ok(Files::new()),
    }
}

/// The folders of a tree that hold no files of the drive.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Apart {
    chunks: Option<ObjectId>,
    lists: Option<ObjectId>,
}

fn apart(objects: &Objects, root: &ObjectId) -> Result<Apart, MetaError> {
    let folder = |path: &str| -> Result<Option<ObjectId>, MetaError> {
        let entry = entry_at(objects, root, path)?;
        Ok(entry.filter(|entry| entry.mode == Mode::Tree).map(|entry| entry.id))
    };
    Ok(Apart {
        chunks: folder(CHUNKS)?,
        lists: folder(LISTS)?,
    })
}

/// Brings two trees of a drive together that went on apart since `base`.
///
/// The files go as [`merge_trees`] says. The index of the chunks is joined as a whole ([`crate::content::join`]): almost every entry writes the same few of
/// its objects anew, and two of them side by side would be no index any more. All chunk lists stay, and the next cleaning takes away what nobody needs.
pub(super) fn merge_drives(
    objects: &mut Objects,
    base: Option<&ObjectId>,
    mine: &ObjectId,
    theirs: &ObjectId,
    device: &str,
    resolve: &mut dyn FnMut(&Conflict) -> Resolution,
) -> Result<Merged, MetaError> {
    let (ours, other) = (apart(objects, mine)?, apart(objects, theirs)?);
    let before = match base {
        Some(base) => apart(objects, base)?,
        None => Apart::default(),
    };
    // Only one of the two has changed them, so its state is the right one.
    if ours == other || ours == before || other == before {
        return merge_trees(objects, base, mine, theirs, device, resolve);
    }
    let files = |folder: Option<ObjectId>| folder.map_or_else(|| Ok(Files::new()), |folder| files_in(objects, &folder));
    let joined = join::joined(&files(before.chunks)?, &files(ours.chunks)?, &files(other.chunks)?).map_err(MetaError::Drive)?;
    let mut put = Vec::new();
    for folder in [ours.lists, other.lists].into_iter().flatten() {
        for (name, id) in blobs_in(objects, &folder)? {
            put.push(Change::Put {
                path: format!("{LISTS}/{name}"),
                id,
            });
        }
    }
    for (name, bytes) in joined {
        put.push(Change::Put {
            path: in_chunks(&name),
            id: objects.write_blob(&bytes),
        });
    }
    let away = [CHUNKS, LISTS].map(|path| Change::Delete { path: path.to_string() });
    let base = base.map(|base| apply(objects, Some(base), &away)).transpose()?;
    let mine = apply(objects, Some(mine), &away)?;
    let theirs = apply(objects, Some(theirs), &away)?;
    let merged = merge_trees(objects, base.as_ref(), &mine, &theirs, device, resolve)?;
    Ok(Merged {
        tree: apply(objects, Some(&merged.tree), &put)?,
        conflicts: merged.conflicts,
    })
}

/// The names and the ids of all files below `folder`.
pub(super) fn blobs_in(objects: &Objects, folder: &ObjectId) -> Result<Vec<(String, ObjectId)>, MetaError> {
    let mut found = Vec::new();
    let mut folders = vec![(String::new(), *folder, 0)];
    while let Some((path, folder, depth)) = folders.pop() {
        for entry in shard::read_folder(objects, &folder)?.entries() {
            let name = if path.is_empty() {
                entry.name.clone()
            } else {
                format!("{path}/{}", entry.name)
            };
            match entry.mode {
                Mode::File => found.push((name, entry.id)),
                Mode::Tree if depth < DEEPEST => folders.push((name, entry.id, depth + 1)),
                // Nobody writes this, so nobody reads it.
                Mode::Tree => {}
            }
        }
    }
    Ok(found)
}

/// Reads everything below the folder `path` of the tree `root` onto this device.
fn make_local<B: Bucket, S: Sealer>(local: &mut Local, root: &ObjectId, path: &str, packs: &Packs<'_, B, S>) -> Result<Option<ObjectId>, MetaError> {
    let Some(top) = local.ensure_folder(root, path, true, packs)? else {
        return Ok(None);
    };
    let mut folders = vec![(path.to_string(), 0)];
    while let Some((path, depth)) = folders.pop() {
        let Some(folder) = local.ensure_folder(root, &path, true, packs)? else { continue };
        for entry in shard::read_folder(&local.objects, &folder)?.entries() {
            if entry.mode == Mode::Tree && depth < DEEPEST {
                folders.push((format!("{path}/{}", entry.name), depth + 1));
            }
        }
    }
    Ok(Some(top))
}

/// The state of the chunks in the tree `root` of a drive. Its files are read only when it is not the state that the caller knows.
pub(super) fn state_in<B: Bucket, S: Sealer>(
    local: &mut Local,
    root: Option<&ObjectId>,
    known: Option<&str>,
    packs: &Packs<'_, B, S>,
) -> Result<State, MetaError> {
    let nothing = |known: Option<&str>| State {
        state: String::new(),
        files: (known != Some("")).then(Files::new),
    };
    let Some(root) = root else { return Ok(nothing(known)) };
    local.ensure_entry(root, CHUNKS, packs)?;
    let state = state_of(&local.objects, root)?;
    if state.is_empty() {
        return Ok(nothing(known));
    }
    if known == Some(state.as_str()) {
        return Ok(State { state, files: None });
    }
    match make_local(local, root, CHUNKS, packs)? {
        Some(folder) => Ok(State {
            state,
            files: Some(files_in(&local.objects, &folder)?),
        }),
        None => Ok(nothing(known)),
    }
}

/// The files that an entry writes for the chunks, as changes of its tree. The folders of deleted files are named in `emptied`: an empty one goes, too.
pub(super) fn changes_for<B: Bucket, S: Sealer>(
    notes: Vec<Note>,
    local: &mut Local,
    root: Option<&ObjectId>,
    emptied: &mut Vec<String>,
    packs: &Packs<'_, B, S>,
) -> Result<Vec<Change>, MetaError> {
    let mut changes = Vec::with_capacity(notes.len());
    for note in notes {
        if let Some(root) = root {
            super::index::ensure_for_change(local, root, &note.path, packs)?;
        }
        match note.bytes {
            Some(bytes) => {
                let id = local.objects.write_blob(&bytes);
                changes.push(Change::Put { path: note.path, id });
            }
            None => {
                let mut folder = note.path.as_str();
                while let Some((above, _)) = folder.rsplit_once('/') {
                    // The folder `.azlin` itself stays.
                    if !above.contains('/') {
                        break;
                    }
                    if !emptied.iter().any(|other| other == above) {
                        emptied.push(above.to_string());
                    }
                    folder = above;
                }
                changes.push(Change::Delete { path: note.path });
            }
        }
    }
    Ok(changes)
}

impl<B: Bucket, S: Sealer> ChunkPlaces for MetaIndex<B, S> {
    fn look(&self, known: Option<&str>, look: Look) -> Result<State, DriveError> {
        let mut inner = match look {
            Look::Here => self.fresh(false, false)?,
            Look::Fresh => self.fresh(true, true)?,
        };
        let repo = &mut inner.repo;
        let root = repo.root().map_err(to_drive)?;
        let packs = repo.store.packs();
        state_in(&mut repo.local, root.as_ref(), known, &packs).map_err(to_drive)
    }

    fn list(&self, name: &[u8; 32]) -> Result<Option<Vec<u8>>, DriveError> {
        let path = crate::content::places::of_list(name);
        let mut inner = self.fresh(false, false)?;
        let repo = &mut inner.repo;
        let Some(root) = repo.root().map_err(to_drive)? else {
            return Ok(None);
        };
        repo.ensure_entry(&path).map_err(to_drive)?;
        match entry_at(repo.objects(), &root, &path).map_err(to_drive)? {
            Some(entry) if entry.mode == Mode::File => Ok(Some(repo.objects().blob(&entry.id).map_err(to_drive)?.to_vec())),
            Some(_) | None => Ok(None),
        }
    }

    fn lists(&self) -> Result<Vec<[u8; 32]>, DriveError> {
        let mut inner = self.fresh(false, false)?;
        let repo = &mut inner.repo;
        let Some(folder) = repo.ensure_folder(LISTS, false).map_err(to_drive)? else {
            return Ok(Vec::new());
        };
        let folder = shard::read_folder(repo.objects(), &folder).map_err(to_drive)?;
        // A file with another name is none of ours.
        Ok(folder.entries().iter().filter_map(|entry| list_name(&entry.name)).collect())
    }

    fn apply_with(&self, changes: Vec<IndexChange>, top: &mut dyn OnTop) -> Result<Landed, DriveError> {
        let mut inner = self.lock();
        let applied = inner.repo.apply_index_with(&changes, Some(top)).map_err(to_drive)?;
        let now = inner.repo.store().now();
        inner.last_poll = Some(now);
        Ok(match applied.chunks {
            // The index keeps the history: nothing it released may be deleted now.
            Chunks::Written(state) => Landed::Done {
                released: Released::held(applied.held),
                state,
            },
            Chunks::Later => Landed::NotYet,
        })
    }
}

/// What an entry did for the chunks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Chunks {
    /// The name of their state after it.
    Written(String),
    /// Something has to be done before, and no entry was written.
    Later,
}

/// What became of a batch of changes.
pub(super) struct AppliedBatch {
    /// The data objects that the head does not name any more. The history still does.
    pub(super) held: Vec<crate::crypto::ObjectId>,
    pub(super) chunks: Chunks,
}

/// The name of a chunk list, from the name of its file. `None`: it is none of ours.
pub(super) fn list_name(name: &str) -> Option<[u8; 32]> {
    super::from_hex(name)?.try_into().ok()
}
