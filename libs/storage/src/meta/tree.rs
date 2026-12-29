//! The drive's folders as git trees: reading a path, listing a folder, and
//! applying a batch of changes so that only the trees along the changed paths
//! are written again.
//!
//! A path is `/`-separated segments, each a valid tree entry name
//! ([`is_valid_name`]). Folders are kept when they become empty, as in a
//! file manager (git itself would drop them); a folder goes away when it is
//! deleted. Huge folders are stored in hidden shards ([`super::shard`]); every
//! function here sees the folder whole.

use std::collections::BTreeMap;

use super::{
    objects::{is_valid_name, Mode, ObjectId, Objects, Tree, TreeEntry},
    shard::{self, SHARD_PREFIX},
    MetaError,
};

/// One change to the drive's tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// The file at `path` is now the blob `id`; missing folders on the way are made.
    Put { path: String, id: ObjectId },
    /// An (empty) folder at `path`; one that is there already stays as it is.
    Folder { path: String },
    /// Nothing at `path` any more: a file, or a folder with everything in it.
    Delete { path: String },
}

/// The most names in one path of a drive. A walk through the folders calls itself once for each level, every member of the drive writes folders, and a
/// program ends when it has no room for the next call. The deepest folders that people have, those of `node_modules`, have some tens of levels.
pub const LEVELS_MAX: usize = 200;

/// The segments of `path`; an error for an empty path, an invalid segment, more than [`LEVELS_MAX`] of them, or
/// one that starts like a hidden shard ([`SHARD_PREFIX`]).
pub fn segments(path: &str) -> Result<Vec<&str>, MetaError> {
    let parts: Vec<&str> = path.split('/').collect();
    if path.is_empty()
        || parts
            .iter()
            .any(|p| !is_valid_name(p) || p.starts_with(SHARD_PREFIX))
    {
        return Err(not_a_path(path));
    }
    if parts.len() > LEVELS_MAX {
        return Err(too_deep(path));
    }
    Ok(parts)
}

/// The path of the entry `name` of the folder `prefix` (`""`: the root), for a walk that goes down the folders.
///
/// # Errors
///
/// For more than [`LEVELS_MAX`] levels.
pub(super) fn below(prefix: &str, name: &str) -> Result<String, MetaError> {
    if prefix.is_empty() {
        return Ok(name.to_string());
    }
    if prefix.split('/').count() >= LEVELS_MAX {
        return Err(too_deep(prefix));
    }
    Ok(format!("{prefix}/{name}"))
}

fn too_deep(path: &str) -> MetaError {
    MetaError::Corrupt {
        key: path.to_string(),
        reason: format!("more than {LEVELS_MAX} folders in each other"),
    }
}

/// The error of a path that is no path in the drive.
fn not_a_path(path: &str) -> MetaError {
    MetaError::Corrupt {
        key: path.to_string(),
        reason: "not a valid path in the drive".to_string(),
    }
}

/// The entry at `path` under the tree `root`; `None` when there is none.
pub fn entry_at(
    objects: &Objects,
    root: &ObjectId,
    path: &str,
) -> Result<Option<TreeEntry>, MetaError> {
    let parts = segments(path)?;
    let mut folder = *root;
    for (i, part) in parts.iter().enumerate() {
        let Some(entry) = shard::lookup(objects, &folder, part)? else {
            return Ok(None);
        };
        if i + 1 == parts.len() {
            return Ok(Some(entry));
        }
        if entry.mode != Mode::Tree {
            return Ok(None);
        }
        folder = entry.id;
    }
    Ok(None)
}

/// The folder at `path` (the root for `""`); `None` when there is no folder there.
pub fn folder_at(objects: &Objects, root: &ObjectId, path: &str) -> Result<Option<Tree>, MetaError> {
    if path.is_empty() {
        return shard::read_folder(objects, root).map(Some);
    }
    match entry_at(objects, root, path)? {
        Some(entry) if entry.mode == Mode::Tree => shard::read_folder(objects, &entry.id).map(Some),
        _ => Ok(None),
    }
}

/// Every file and folder under `root`, by path (folders as `Mode::Tree`).
pub fn walk(objects: &Objects, root: &ObjectId) -> Result<BTreeMap<String, (Mode, ObjectId)>, MetaError> {
    fn visit(
        objects: &Objects,
        id: &ObjectId,
        prefix: &str,
        out: &mut BTreeMap<String, (Mode, ObjectId)>,
    ) -> Result<(), MetaError> {
        for entry in shard::read_folder(objects, id)?.entries() {
            let path = below(prefix, &entry.name)?;
            out.insert(path.clone(), (entry.mode, entry.id));
            if entry.mode == Mode::Tree {
                visit(objects, &entry.id, &path, out)?;
            }
        }
        Ok(())
    }
    let mut out = BTreeMap::new();
    visit(objects, root, "", &mut out)?;
    Ok(out)
}

/// A folder while changes are applied: loaded from its tree only when a change
/// goes into it.
enum Node {
    File(ObjectId),
    Dir(Dir),
}

struct Dir {
    /// The tree it was read from (`None`: new).
    id: Option<ObjectId>,
    /// Its entries once read.
    entries: Option<BTreeMap<String, Node>>,
    changed: bool,
    /// Whether its tree was stored in shards (it stays so down to `SHARD_BELOW`).
    sharded: bool,
}

impl Dir {
    fn new() -> Self {
        Dir {
            id: None,
            entries: Some(BTreeMap::new()),
            changed: true,
            sharded: false,
        }
    }

    fn of(id: ObjectId) -> Self {
        Dir {
            id: Some(id),
            entries: None,
            changed: false,
            sharded: false,
        }
    }

    /// The entries, read from the tree on first use.
    fn entries(&mut self, objects: &Objects) -> Result<&mut BTreeMap<String, Node>, MetaError> {
        if self.entries.is_none() {
            let mut map = BTreeMap::new();
            if let Some(id) = &self.id {
                let (folder, sharded) = shard::read_folder_sharded(objects, id)?;
                self.sharded = sharded;
                for entry in folder.entries() {
                    let node = match entry.mode {
                        Mode::File => Node::File(entry.id),
                        Mode::Tree => Node::Dir(Dir::of(entry.id)),
                    };
                    map.insert(entry.name.clone(), node);
                }
            }
            self.entries = Some(map);
        }
        Ok(self.entries.get_or_insert_with(BTreeMap::new))
    }

    /// The folder `parts` below this one, made when missing (marking the way changed).
    fn descend(&mut self, objects: &Objects, parts: &[&str], path: &str) -> Result<&mut Dir, MetaError> {
        let mut dir = self;
        for part in parts {
            dir.changed = true;
            let entries = dir.entries(objects)?;
            let node = entries
                .entry((*part).to_string())
                .or_insert_with(|| Node::Dir(Dir::new()));
            dir = match node {
                Node::Dir(child) => child,
                Node::File(_) => {
                    return Err(MetaError::Corrupt {
                        key: path.to_string(),
                        reason: format!("a file is in the way at \"{part}\""),
                    })
                }
            };
        }
        dir.changed = true;
        Ok(dir)
    }

    /// The folder `parts` below this one when it is there (nothing is made).
    fn find(&mut self, objects: &Objects, parts: &[&str]) -> Result<Option<&mut Dir>, MetaError> {
        let mut dir = self;
        for part in parts {
            let entries = dir.entries(objects)?;
            dir = match entries.get_mut(*part) {
                Some(Node::Dir(child)) => child,
                _ => return Ok(None),
            };
        }
        Ok(Some(dir))
    }

    /// Writes the changed trees below and this one; its id.
    fn write(mut self, objects: &mut Objects) -> Result<ObjectId, MetaError> {
        if !self.changed {
            if let Some(id) = self.id {
                return Ok(id);
            }
        }
        // A folder marked changed without being read (an existing folder a
        // `Folder` change named) keeps what it holds.
        self.entries(objects)?;
        let sharded = self.sharded;
        let mut entries = Vec::new();
        for (name, node) in self.entries.unwrap_or_default() {
            let (mode, id) = match node {
                Node::File(id) => (Mode::File, id),
                Node::Dir(dir) => (Mode::Tree, dir.write(objects)?),
            };
            entries.push(TreeEntry { name, mode, id });
        }
        shard::write_folder(objects, &Tree::from_entries(entries)?, sharded)
    }
}

/// Applies `changes`, in order, to the tree `root` (`None`: an empty drive) and
/// writes the trees that changed into `objects`; the new root.
pub fn apply(
    objects: &mut Objects,
    root: Option<&ObjectId>,
    changes: &[Change],
) -> Result<ObjectId, MetaError> {
    let mut top = match root {
        Some(id) => Dir::of(*id),
        None => Dir::new(),
    };
    for change in changes {
        match change {
            Change::Put { path, id } => {
                let parts = segments(path)?;
                let Some((name, folders)) = parts.split_last() else {
                    return Err(not_a_path(path));
                };
                let dir = top.descend(objects, folders, path)?;
                let entries = dir.entries(objects)?;
                if matches!(entries.get(*name), Some(Node::Dir(_))) {
                    return Err(MetaError::Corrupt {
                        key: path.clone(),
                        reason: "a folder has this name".to_string(),
                    });
                }
                entries.insert((*name).to_string(), Node::File(*id));
            }
            Change::Folder { path } => {
                let parts = segments(path)?;
                top.descend(objects, &parts, path)?;
            }
            Change::Delete { path } => {
                let parts = segments(path)?;
                let Some((name, folders)) = parts.split_last() else {
                    return Err(not_a_path(path));
                };
                let removed = match top.find(objects, folders)? {
                    Some(dir) => dir.entries(objects)?.remove(*name).is_some(),
                    None => false,
                };
                if removed {
                    // Mark the way down changed (find did not).
                    top.descend(objects, folders, path)?;
                }
            }
        }
    }
    top.write(objects)
}
