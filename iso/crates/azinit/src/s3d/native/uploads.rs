//! The uploads of this node: packs whose bytes are on the disks and that have no name yet.
//!
//! ```text
//!  pack_put ──► Open ──► pack_commit ──► Done     the answer is kept for a while: a client that did not hear it
//!                 │                               asks again and gets the same one
//!                 └────► cancel, or nobody came for a day ──► Over
//! ```
//!
//! They stand in memory only. When the node stops in the ordinary way, it gives them up; when it falls over, the
//! metadata group does that a week later. In both cases the client sends the pack again.

use std::collections::HashMap;
use std::sync::{Arc, Mutex as Lock, MutexGuard};
use std::time::Duration;

use azlin_content::{PackId, PackName};
use azlin_regbase::SpaceId;
use azlin_wire::ids::{ObjectName, UploadId};
use azlin_wire::verbs::{ObjectClass, PackCommitAnswer};
use tokio::sync::Mutex;
use tokio::time::Instant;

use super::counts::{Counted, Counts};
use super::names::Place;
use super::session::Who;
use crate::s3d::placed::BodyWritten;

/// One upload.
pub struct Upload {
    pub id: UploadId,
    pub who: Who,
    pub space: SpaceId,
    pub pack: PackId,
    /// Of which class its name will be. It got its room for that.
    pub class: ObjectClass,
    pub hash: PackName,
    /// Whoever commits or cancels it holds this until the metadata group has answered. So of two that come at the
    /// same time the second one sees what became of the first.
    pub state: Mutex<State>,
}

pub enum State {
    Open(Box<Open>),
    Done(Done),
    /// It was cancelled, or its commit was refused and the metadata group ended it.
    Over,
}

/// The bytes are on the disks.
pub struct Open {
    pub written: BodyWritten,
    /// The commit that the metadata group was asked for, when nobody knows whether it counted.
    pub asked: Option<Once>,
    since: Instant,
    /// Its place among the open uploads of the device.
    _room: Counted<Who>,
}

impl Open {
    #[must_use]
    pub fn new(written: BodyWritten, room: Counted<Who>) -> Open {
        Open {
            written,
            asked: None,
            since: Instant::now(),
            _room: room,
        }
    }
}

/// What a commit asks for. It is made once: when its answer gets lost, the same is asked again. The group then
/// says what it said the first time, and it does not judge the condition against the object that the first try
/// has put there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Once {
    pub name: ObjectName,
    pub place: Place,
    pub only_if: OnlyIf,
}

/// What has to be there for a commit to count, as the metadata group compares it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OnlyIf {
    Always,
    /// Nothing has this name.
    Nothing,
    /// The object with this mark is there.
    Mark(String),
}

/// It has its name.
#[derive(Debug, Clone)]
pub struct Done {
    pub name: ObjectName,
    pub answer: PackCommitAnswer,
    at: Instant,
}

impl Done {
    #[must_use]
    pub fn now(name: ObjectName, answer: PackCommitAnswer) -> Done {
        Done {
            name,
            answer,
            at: Instant::now(),
        }
    }
}

/// How long an upload stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keep {
    /// Without a commit.
    pub open: Duration,
    /// After its commit.
    pub done: Duration,
}

/// All uploads of the node.
pub struct Uploads {
    /// `None`: the node stops and takes no more.
    table: Lock<Option<HashMap<UploadId, Arc<Upload>>>>,
    open: Counts<Who>,
    keep: Keep,
}

impl Uploads {
    /// `per_device`: how many one device may have open.
    #[must_use]
    pub fn new(per_device: u64, keep: Keep) -> Uploads {
        Uploads {
            table: Lock::new(Some(HashMap::new())),
            open: Counts::new(per_device),
            keep,
        }
    }

    /// Room for one more upload of a device. `None`: it has as many open as it may.
    #[must_use]
    pub fn room(&self, who: &Who) -> Option<Counted<Who>> {
        self.open.one_more(who)
    }

    /// # Errors
    /// The node stops. The caller gives up what it has written, and gets it back for that.
    pub fn add(&self, upload: Upload) -> Result<(), Option<BodyWritten>> {
        match self.held().as_mut() {
            Some(table) => {
                table.insert(upload.id, Arc::new(upload));
                Ok(())
            }
            None => Err(leftover(upload.state.into_inner())),
        }
    }

    /// The upload with this id, when it belongs to `who`. Of the upload of somebody else he hears no more than of
    /// one that never was.
    #[must_use]
    pub fn find(&self, id: &UploadId, who: &Who) -> Option<Arc<Upload>> {
        let table = self.held();
        let upload = table.as_ref()?.get(id)?;
        (upload.who == *who).then(|| Arc::clone(upload))
    }

    /// Takes out what nobody comes for any more, and returns what has to be given up on the disks.
    pub fn sweep(&self) -> Vec<BodyWritten> {
        let all: Vec<Arc<Upload>> = match self.held().as_ref() {
            Some(table) => table.values().cloned().collect(),
            None => return Vec::new(),
        };
        let mut left = Vec::new();
        for upload in all {
            // somebody works on it, so it is no left-over
            let Ok(mut state) = upload.state.try_lock() else {
                continue;
            };
            let over = match &*state {
                State::Open(open) => open.since.elapsed() >= self.keep.open,
                State::Done(done) => done.at.elapsed() >= self.keep.done,
                State::Over => true,
            };
            if !over {
                continue;
            }
            left.extend(leftover(std::mem::replace(&mut *state, State::Over)));
            if let Some(table) = self.held().as_mut() {
                table.remove(&upload.id);
            }
        }
        left
    }

    /// Takes no more uploads, and returns what has to be given up of those that are here. It waits for the
    /// commits that are under way.
    pub async fn close(&self) -> Vec<BodyWritten> {
        let table = self.held().take();
        let mut left = Vec::new();
        for upload in table.unwrap_or_default().into_values() {
            let mut state = upload.state.lock().await;
            left.extend(leftover(std::mem::replace(&mut *state, State::Over)));
        }
        left
    }

    /// The table is whole after every step, so it still holds when somebody panicked beside it.
    fn held(&self) -> MutexGuard<'_, Option<HashMap<UploadId, Arc<Upload>>>> {
        self.table
            .lock()
            .unwrap_or_else(|broken| broken.into_inner())
    }
}

/// What of an upload is to be thrown away.
fn leftover(state: State) -> Option<BodyWritten> {
    match state {
        State::Open(open) => match (open.written.session, &open.asked) {
            // without a session nobody can say whether the pieces became an object
            (None, Some(_)) => None,
            // the end of a session that was committed changes nothing
            (Some(_), _) | (None, None) => Some(open.written),
        },
        State::Done(_) | State::Over => None,
    }
}

#[cfg(test)]
#[path = "uploads_test.rs"]
mod tests;
