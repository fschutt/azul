//! Which files the next change of the index touches, for whoever signs that change.
//!
//! In a drive of a space a signed entry stands beside each state of the index, and it names every file that the change touched. So a program that sees an
//! empty folder because of a fault cannot take away all files without saying so. Only the index knows the files, and it knows them for certain only when
//! it is about to write. *Example.* Anna's laptop saves `a.txt`, finds that Bob has written `b.txt` in between, and makes its change anew on top of his. So
//! the index says what it touches before each try ([`HearsFiles`]), and whoever signs takes the try that names the same two states.
//!
//! The drive's own folder `.azlin` holds no files of anybody, except the record of a synced folder in `.azlin/sync`.

use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

use super::{
    bucket::Bucket,
    merge::Side,
    objects::{Mode, ObjectId, TreeEntry},
    repo::Local,
    seal::Sealer,
    shard,
    tree::below,
    wal::Packs,
    MetaError,
};

/// The folder of the drive itself, at the root.
const OWN: &str = ".azlin";

/// The only folder in it with files that a program writes by their paths.
const OF_THE_SYNC: &str = "sync";

/// A file that is not the same before and after a change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TouchedFile {
    /// Its path, with `/` between the names.
    pub path: String,
    /// The bytes of its pointer before. `None`: there was no file.
    pub was: Option<Vec<u8>>,
    /// The bytes of its pointer now. `None`: there is none any more.
    pub now: Option<Vec<u8>>,
}

/// What a change does to the files of a drive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilesOfChange {
    /// The commit before. `None`: the drive had none.
    pub before: Option<ObjectId>,
    /// The commit with the change.
    pub after: ObjectId,
    /// How many files there were before.
    pub there_were: u64,
    /// The files that are not the same, in the order of their paths. A file with a new path stands here twice, once for each path.
    pub files: Vec<TouchedFile>,
}

/// Hears which files the next change of an index touches.
pub trait HearsFiles: Send + Sync {
    /// The index is about to write this change. It may still come to nothing: another device was first, or the network is gone. Then the index
    /// tries again, and says it again.
    fn hear(&self, change: FilesOfChange);
}

/// Says it for one copy of an index.
pub(super) struct Teller {
    to: Arc<dyn HearsFiles>,
    /// How many files a folder has, with those in its folders. A change writes only the folders on its way anew, so all others are counted once.
    counted: HashMap<ObjectId, u64>,
}

/// A file that is not the same, before its pointers were read.
struct Found {
    path: String,
    was: Option<ObjectId>,
    now: Option<ObjectId>,
}

impl Teller {
    pub(super) fn new(to: Arc<dyn HearsFiles>) -> Teller {
        Teller {
            to,
            counted: HashMap::new(),
        }
    }

    /// Compares the files of two commits and says what is not the same.
    ///
    /// # Errors
    ///
    /// A folder, or the pointer of a file that the change touches, could not be read.
    pub(super) fn tell<B: Bucket, S: Sealer>(
        &mut self,
        local: &mut Local,
        packs: &Packs<'_, B, S>,
        before: Option<&ObjectId>,
        after: &ObjectId,
    ) -> Result<(), MetaError> {
        let was = before.map(|before| tree_of(local, packs, before)).transpose()?;
        let now = tree_of(local, packs, after)?;
        let mut found = Vec::new();
        let sides = (was.map(as_folder), Some(as_folder(now)));
        compare(local, packs, "", sides, &mut found)?;
        let pointers: Vec<ObjectId> = found.iter().flat_map(|file| [file.was, file.now]).flatten().collect();
        local.ensure(&pointers, packs)?;
        let read = |id: Option<ObjectId>| id.map(|id| local.objects.blob(&id).map(<[u8]>::to_vec)).transpose();
        let mut files = Vec::with_capacity(found.len());
        for file in found {
            files.push(TouchedFile {
                path: file.path,
                was: read(file.was)?,
                now: read(file.now)?,
            });
        }
        let there_were = match was {
            Some(root) => self.count(local, packs, "", &root)?,
            None => 0,
        };
        self.to.hear(FilesOfChange {
            before: before.copied(),
            after: *after,
            there_were,
            files,
        });
        Ok(())
    }

    fn count<B: Bucket, S: Sealer>(
        &mut self,
        local: &mut Local,
        packs: &Packs<'_, B, S>,
        path: &str,
        folder: &ObjectId,
    ) -> Result<u64, MetaError> {
        // In these two not every file counts, so the number does not go for a folder elsewhere that holds the same.
        let is_common = !path.is_empty() && path != OWN;
        if let Some(files) = self.counted.get(folder).filter(|_| is_common) {
            return Ok(*files);
        }
        let mut files: u64 = 0;
        for entry in entries(local, packs, Some(folder))? {
            if is_own(path, &entry.name) {
                continue;
            }
            files += match entry.mode {
                Mode::File => 1,
                Mode::Tree => self.count(local, packs, &below(path, &entry.name)?, &entry.id)?,
            };
        }
        if is_common {
            self.counted.insert(*folder, files);
        }
        Ok(files)
    }
}

/// The files at `path` and below that are not the same. Two folders with the same name of their content are not opened.
fn compare<B: Bucket, S: Sealer>(
    local: &mut Local,
    packs: &Packs<'_, B, S>,
    path: &str,
    (was, now): (Side, Side),
    found: &mut Vec<Found>,
) -> Result<(), MetaError> {
    if was == now {
        return Ok(());
    }
    let of = |side: Side, wanted: Mode| side.filter(|(mode, _)| *mode == wanted).map(|(_, id)| id);
    let files = (of(was, Mode::File), of(now, Mode::File));
    if files.0.is_some() || files.1.is_some() {
        found.push(Found {
            path: path.to_string(),
            was: files.0,
            now: files.1,
        });
    }
    let mut inside: BTreeMap<String, (Side, Side)> = BTreeMap::new();
    for entry in entries(local, packs, of(was, Mode::Tree).as_ref())? {
        inside.entry(entry.name).or_default().0 = Some((entry.mode, entry.id));
    }
    for entry in entries(local, packs, of(now, Mode::Tree).as_ref())? {
        inside.entry(entry.name).or_default().1 = Some((entry.mode, entry.id));
    }
    for (name, sides) in inside {
        if !is_own(path, &name) {
            compare(local, packs, &below(path, &name)?, sides, found)?;
        }
    }
    Ok(())
}

/// Whether the entry `name` of `folder` is the drive's own, and no file or folder of anybody.
fn is_own(folder: &str, name: &str) -> bool {
    folder == OWN && name != OF_THE_SYNC
}

const fn as_folder(id: ObjectId) -> (Mode, ObjectId) {
    (Mode::Tree, id)
}

fn tree_of<B: Bucket, S: Sealer>(
    local: &mut Local,
    packs: &Packs<'_, B, S>,
    commit: &ObjectId,
) -> Result<ObjectId, MetaError> {
    local.ensure(&[*commit], packs)?;
    Ok(local.objects.commit(commit)?.tree)
}

/// The entries of a folder, also of one that is stored in shards.
fn entries<B: Bucket, S: Sealer>(
    local: &mut Local,
    packs: &Packs<'_, B, S>,
    folder: Option<&ObjectId>,
) -> Result<Vec<TreeEntry>, MetaError> {
    let Some(folder) = folder else {
        return Ok(Vec::new());
    };
    local.ensure(&[*folder], packs)?;
    let shards = shard::shards(&local.objects.tree(folder)?);
    let shards: Vec<ObjectId> = shards.iter().map(|shard| shard.id).collect();
    local.ensure(&shards, packs)?;
    Ok(shard::read_folder(&local.objects, folder)?.entries().to_vec())
}
