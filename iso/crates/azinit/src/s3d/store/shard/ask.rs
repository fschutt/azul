//! Whether something may be deleted now. The operator can sign two different cluster maps with the same number, by
//! mistake or because a map key was stolen. Until the owner's key says which of the two counts, a server cannot know
//! where a shard belongs, so it deletes nothing: neither the shards of deleted objects nor the old copies left after a
//! move ([`crate::s3d::map::MapState::may_delete`]).
//!
//! The disk's writer thread asks before each shard, since every removal of a shard goes through it. A caller that forgets
//! to ask is refused there. What removes whole files beside the writer (a disk's compaction, a burn-in) asks by itself.
//!
//! This holds for a server that knows of both maps. One that has seen only one of them has no reason to stop, and goes on
//! deleting by the map it holds.

use std::io;
use std::sync::Arc;

use azlin_proto::placement::sign::Dispute;

use crate::s3d::map::MayDelete;

/// The question, handed to the store when it is opened: the store itself knows no map.
#[derive(Clone)]
pub struct AskDelete(Arc<dyn Fn() -> MayDelete + Send + Sync>);

impl std::fmt::Debug for AskDelete {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AskDelete")
    }
}

impl AskDelete {
    /// Asks `answer` each time: the answer changes while the server runs.
    pub fn of(answer: impl Fn() -> MayDelete + Send + Sync + 'static) -> AskDelete {
        AskDelete(Arc::new(answer))
    }

    /// A store without a cluster map, as the tests of the store alone use it.
    #[cfg(test)]
    pub fn always() -> AskDelete {
        AskDelete::of(|| MayDelete::Yes)
    }

    /// The answer now. It is not kept: the next removal asks again.
    pub fn now(&self) -> MayDelete {
        (self.0)()
    }
}

/// Two maps with the number 2, for a test.
#[cfg(test)]
pub(crate) fn a_dispute() -> Dispute {
    use azlin_proto::placement::names::MapHash;
    Dispute {
        epoch: 2,
        since: 1_760_000_000,
        hashes: [[1; 48], [2; 48]].map(MapHash::from_bytes).into(),
    }
}

/// A dispute that a test begins and settles.
#[cfg(test)]
#[derive(Clone, Default)]
pub(crate) struct Switch(Arc<std::sync::Mutex<Option<Dispute>>>);

#[cfg(test)]
impl Switch {
    pub(crate) fn ask(&self) -> AskDelete {
        let said = self.0.clone();
        AskDelete::of(move || match said.lock().unwrap().clone() {
            None => MayDelete::Yes,
            Some(dispute) => MayDelete::No(dispute),
        })
    }

    pub(crate) fn begin(&self) {
        *self.0.lock().unwrap() = Some(a_dispute());
    }

    pub(crate) fn settle(&self) {
        *self.0.lock().unwrap() = None;
    }
}

/// What an operator hears whose order would delete something during a dispute. `order` names it, e.g. "the burn-in".
pub fn order_refused(order: &str, dispute: &Dispute) -> String {
    format!(
        "{order} is refused: {dispute}. Nothing is deleted until the root key says which one counts: settle it with `azctl map settle`. This order is not kept, so give it again afterwards"
    )
}

/// Why a shard stays: the answer to a removal that is refused. The caller asks again later, as after any failed one.
pub(super) fn stays(dispute: &Dispute) -> io::Error {
    io::Error::other(format!("nothing is deleted now: {dispute}"))
}
