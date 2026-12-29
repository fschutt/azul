//! What this device wrote last into the index of a space.
//!
//! The index of a space ends in one file, the manifest, and every change of a file in the space writes it again. The drive can be a folder that a sync
//! program carries from computer to computer. Example: Anna and Ben are on two trains. Anna's computer adds "letter.txt" to the space, and Ben's adds
//! "plan.txt". At home the two folders become one again, and the sync program keeps one of the two manifests, say Ben's. That one names "plan.txt" alone.
//!
//! So each device keeps a copy of the newest manifest it wrote. The next time it opens the space and another manifest lies there, it brings what its copy
//! names into that index ([`azul_storage::meta::join`]). A copy is kept until that is done, also when the program ends in the middle.

use std::sync::Arc;

use azul_storage::{
    meta::{keys, RestoreSource},
    restore::baseline,
    Drive, Precondition,
};

use crate::{
    places::{file_hash, Kept},
    util::Result,
};

/// The name of the copy of the newest manifest. The copies that wait have the hash of their bytes for a name.
const NEWEST: &str = "newest";

/// The copies that this device keeps for one space.
#[derive(Clone)]
pub(crate) struct OwnIndex {
    kept: Kept,
    space: String,
    restore: RestoreSource,
}

impl OwnIndex {
    pub(crate) fn new(kept: Kept, space: String, restore: RestoreSource) -> OwnIndex {
        OwnIndex { kept, space, restore }
    }

    /// Where they are. After the server has announced that it put the whole drive back to an older state it is another folder: what was written before that
    /// is given up together with the state that it belongs to.
    fn folder(&self) -> String {
        format!("index/{}/{}", self.space, baseline(self.restore.notice().as_ref()))
    }

    /// The newest manifest that this device wrote, or took for its own when it opened the space.
    pub(crate) fn newest(&self) -> Option<Vec<u8>> {
        self.kept.get(&format!("{}/{NEWEST}", self.folder()))
    }

    pub(crate) fn note(&self, manifest: &[u8]) -> Result<()> {
        self.kept.put(&format!("{}/{NEWEST}", self.folder()), manifest)
    }

    /// Lets the newest one wait, too: the next [`OwnIndex::note`] leaves it where it is.
    pub(crate) fn set_aside(&self) -> Result<()> {
        let Some(manifest) = self.newest() else { return Ok(()) };
        self.kept.put(&format!("{}/{}", self.folder(), file_hash(&manifest).get(..16).unwrap_or_default()), &manifest)
    }

    /// Those that wait to be brought into the index, each with the key for [`OwnIndex::settle`].
    pub(crate) fn waiting(&self) -> Vec<(String, Vec<u8>)> {
        let folder = self.folder();
        let mut all = self.kept.all_in(&folder);
        all.retain(|(at, _)| *at != format!("{folder}/{NEWEST}"));
        all
    }

    /// The index has what the copies `done` name, and `manifest` is the one that lies there now.
    pub(crate) fn settle(&self, done: &[String], manifest: &[u8]) -> Result<()> {
        self.note(manifest)?;
        done.iter().try_for_each(|at| self.kept.forget(at))
    }
}

/// The drive of a space, which keeps a copy of each manifest that this device writes.
pub(crate) struct NotedDrive {
    below: Arc<dyn Drive>,
    own: OwnIndex,
}

impl NotedDrive {
    pub(crate) fn new(below: Arc<dyn Drive>, own: OwnIndex) -> NotedDrive {
        NotedDrive { below, own }
    }
}

impl azul_storage::DriveDelegate for NotedDrive {
    fn below(&self) -> &dyn Drive {
        self.below.as_ref()
    }

    fn put_if(&self, key: &str, bytes: &[u8], condition: &Precondition) -> Result<Option<String>> {
        let version = self.below().put_if(key, bytes, condition)?;
        if key == keys::MANIFEST {
            // drop: the change is on the drive. Without the copy it is only lost when another folder comes to lie there before the space is opened again
            let _ = self.own.note(bytes);
        }
        Ok(version)
    }
}

azul_storage::delegate_drive!(NotedDrive);

#[cfg(test)]
#[path = "own_index_test.rs"]
mod own_index_test;
