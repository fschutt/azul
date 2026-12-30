//! What this device wrote last into the index of a space.
//!
//! The index of a space ends in one file, the manifest, and every change of a file in the space writes it again. The drive can be a folder that a sync
//! program carries from computer to computer. Example: Anna and Ben are on two trains. Anna's computer adds "letter.txt" to the space, and Ben's adds
//! "plan.txt". At home the two folders become one again, and the sync program keeps one of the two manifests, say Ben's. That one names "plan.txt" alone.
//!
//! So each device keeps a copy of the newest manifest it wrote. The next time it opens the space and another manifest lies there, it brings what its copy
//! names into that index ([`azul_storage::meta::join`]). A copy is kept until that is done, also when the program ends in the middle.
//!
//! That can come too late. Example: Ben writes "plan.txt" and closes his computer. His manifest gives way to the one of Anna, and a day later her computer
//! clears away what no manifest names. Then "plan.txt" is nowhere any more, and the person has to hear that ([`LostChanges`]). It looks the same when nothing
//! is lost: Anna's computer read the change of Ben, and sealed the whole index again under a new key. The history of the index tells the two apart. For that a
//! device keeps the newest steps that it wrote into the index, too: they name its last change.

use std::sync::Arc;

use azul_storage::{
    crypto::DriveKey,
    meta::{
        keys,
        repo::MAIN,
        wal::{Checkpoint, EntryKind},
        LogEntry, Manifest, ObjectId, RestoreSource, Sealer,
    },
    restore::baseline,
    Drive, DriveError, Precondition,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::{
    places::{file_hash, Kept},
    util::Result,
};

/// The name of the copy of the newest manifest. The copies that wait have the hash of their bytes for a name.
const NEWEST: &str = "newest";
/// How many of the newest steps of the index a device keeps. Its last change is in the newest one, or behind a few that only tidied up.
const STEPS: usize = 16;

/// Changes that this device made to the files of a space, and that are not in the space ([`crate::Space::lost_changes`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LostChanges {
    /// When this device wrote the last of them, in seconds since 1970. `None` when the key of its copy is missing.
    pub at: Option<u64>,
    /// Why they are not there.
    pub why: WhyLost,
}

/// Why changes of this device are not in the space.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WhyLost {
    /// Another state of the space took the place of the one that had them, and the drive has cleared them away.
    ClearedAway,
    /// What this device wrote cannot be read any more, and nothing says whether its changes came into the space before that.
    NotKnown,
    /// The person has no right to write any more. The changes come in when the right comes back.
    MayNotWrite,
}

/// The note of lost changes on this device.
#[derive(Serialize, Deserialize)]
struct Noted {
    lost: LostChanges,
    /// Whether the person knows it. (Only changes that can still come in are noted on after that.)
    is_known: bool,
}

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

    fn steps(&self) -> String {
        format!("index-steps/{}/{}", self.space, baseline(self.restore.notice().as_ref()))
    }

    fn lost_folder(&self) -> String {
        format!("index-lost/{}/{}", self.space, baseline(self.restore.notice().as_ref()))
    }

    /// Keeps a step of the index that this device wrote or goes on from: `key` is its name on the drive.
    pub(crate) fn keep_step(&self, key: &str, bytes: &[u8]) -> Result<()> {
        let steps = self.steps();
        let step = format!("{steps}/{}", last_part(key));
        self.kept.put(&step, bytes)?;
        // The names begin with the number of the step.
        let mut before = self.kept.all_in(&steps);
        before.retain(|(at, _)| *at != step);
        let too_many = before.len().saturating_sub(STEPS - 1);
        before.iter().take(too_many).try_for_each(|(at, _)| self.kept.forget(at))
    }

    /// The last change of `own`, a manifest that this device wrote under `key`. `None` when none of the steps that it kept says it.
    pub(crate) fn last_change(&self, own: &Manifest, key: &DriveKey) -> Option<ObjectId> {
        for at in own.log.iter().rev() {
            let step: LogEntry = opened(key, &at.key, &self.kept.get(&format!("{}/{}", self.steps(), last_part(&at.key)))?)?;
            match step.kind {
                EntryKind::Push => {
                    if let Some(main) = step.updates.iter().find(|update| update.name == MAIN) {
                        return main.new.as_deref().and_then(ObjectId::from_hex);
                    }
                }
                EntryKind::Compact => {}
            }
        }
        let at = own.checkpoint.as_ref()?;
        let checkpoint: Checkpoint = opened(key, &at.key, &self.kept.get(&format!("{}/{}", self.steps(), last_part(&at.key)))?)?;
        checkpoint.refs.get(MAIN).and_then(|change| ObjectId::from_hex(change))
    }

    /// Notes that the changes of the copy `at` are not in the space, until the person knows it.
    pub(crate) fn lose(&self, at: &str, lost: LostChanges) -> Result<()> {
        self.put_note(&self.note_of(at), &Noted { lost, is_known: false })
    }

    fn put_note(&self, at: &str, noted: &Noted) -> Result<()> {
        self.kept.put(at, &serde_json::to_vec(noted).map_err(|e| DriveError::Io(e.to_string()))?)
    }

    /// Where it is noted that the changes of the copy `at` are not in the space.
    fn note_of(&self, at: &str) -> String {
        format!("{}/{}", self.lost_folder(), last_part(at))
    }

    pub(crate) fn is_noted(&self, at: &str) -> bool {
        self.kept.has(&self.note_of(at))
    }

    /// The changes of the copy `at` are in the space after all.
    pub(crate) fn found_again(&self, at: &str) -> Result<()> {
        self.kept.forget(&self.note_of(at))
    }

    fn noted(&self) -> Vec<(String, Noted)> {
        let all = self.kept.all_in(&self.lost_folder());
        // collapse-ok: the bytes are checked against their hash, and this library wrote them
        all.into_iter().filter_map(|(at, note)| Some((at, serde_json::from_slice(&note).ok()?))).collect()
    }

    /// What the person does not know yet, the oldest first.
    pub(crate) fn lost(&self) -> Vec<LostChanges> {
        let mut lost: Vec<LostChanges> = self.noted().into_iter().filter(|(_, noted)| !noted.is_known).map(|(_, noted)| noted.lost).collect();
        lost.sort_by_key(|lost| lost.at);
        lost
    }

    /// The person knows all of it.
    pub(crate) fn lost_is_known(&self) -> Result<()> {
        self.noted().into_iter().try_for_each(|(at, noted)| match noted.lost.why {
            WhyLost::ClearedAway | WhyLost::NotKnown => self.kept.forget(&at),
            WhyLost::MayNotWrite => self.put_note(&at, &Noted { is_known: true, ..noted }),
        })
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

/// The part of a name behind its last "/".
fn last_part(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// The value that is sealed in `sealed` under the name `at`.
pub(crate) fn opened<T: DeserializeOwned>(key: &DriveKey, at: &str, sealed: &[u8]) -> Option<T> {
    // collapse-ok: a copy of this device that does not open says nothing, and the caller tells the person that it is not known
    key.open(at.as_bytes(), sealed).ok().and_then(|plain| serde_json::from_slice(&plain).ok())
}

/// The drive of a space, which keeps a copy of each manifest that this device writes, and of the steps that lead to it.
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
        } else if key.starts_with(keys::LOG_DIR) || key.starts_with(keys::CHECKPOINT_DIR) {
            // drop: without it the person hears "not known" and not "lost" when this change goes
            let _ = self.own.keep_step(key, bytes);
        }
        Ok(version)
    }
}

azul_storage::delegate_drive!(NotedDrive);

#[cfg(test)]
#[path = "own_index_test.rs"]
mod own_index_test;
