//! The head of a space, the one value that says which files it has now: `head_get`, `head_cas`.

use azlin_contract::native::Verb;
use azlin_regbase::{LeaderTime, SpaceId};
use azlin_seams::{Epoch, RestoreEpoch};

use crate::{
    body::BodyLength,
    ids::{HeadHash, HeadNumber},
    limits::HEAD_MOST,
    question::{Answer, Ask},
};

// ---- head_get ----

choice! {
    /// The newest head of the space that this device has seen, from any server.
    #[derive(Copy)]
    Newest {
        1 Never,
        2 Head { number: HeadNumber },
    }
}

header! {
    /// Reads the head of a space.
    HeadGet {
        1 must space: SpaceId,
        /// A server that has not come as far answers `lagging` and not an older head. Otherwise a slow server looks like one that went back.
        2 must newest: Newest,
    }
}

choice! {
    /// The head as the node has it.
    #[derive(Copy)]
    HeadNow {
        /// Nobody has written one yet.
        1 Never,
        /// The body is the head, a reference to the newest entry of the space's log, and `hash` is `azlin_sync_node::HeadValue::hash` of it. What is
        /// signed stands in the log and not here. `restores` says how often the metadata was brought back from a copy. It is only the server's word:
        /// a device that reads a higher number than before asks for the signed record, [`crate::verbs::Wanted::Restore`].
        2 At { number: HeadNumber, hash: HeadHash, restores: RestoreEpoch },
    }
}

impl HeadNow {
    /// The body that goes with it: the head, when there is one.
    pub const fn body(&self) -> BodyLength {
        match self {
            HeadNow::Never => BodyLength::None,
            HeadNow::At { .. } => BodyLength::UpTo(HEAD_MOST),
        }
    }
}

words! {
    /// Who read the head.
    Seen {
        /// The leader of the metadata group: there is no newer one.
        1 Leader,
        /// Another server of the group. A newer head may be on its way, so nobody makes a change on this one.
        2 MaybeOld,
    }
}

header! {
    HeadGetAnswer {
        1 must head: HeadNow,
        2 must seen: Seen,
    }
}

impl Ask for HeadGet {
    const VERB: Verb = Verb::HeadGet;
    type Answer = HeadGetAnswer;
}

impl Answer for HeadGetAnswer {
    fn body(&self) -> BodyLength {
        self.head.body()
    }
}

// ---- head_cas ----

choice! {
    /// The head that a device built the new one on.
    #[derive(Copy)]
    Expected {
        1 Never,
        2 Head { number: HeadNumber, hash: HeadHash },
    }
}

header! {
    /// Puts a new head in the place of the expected one. The body is the new head. When another device was faster, the answer is `conflict` with the
    /// head that is there ([`crate::refuse::Lost::Head`]).
    HeadCas {
        1 must space: SpaceId,
        2 must expected: Expected,
        /// The key with which the new entry of the log is sealed. The node cannot read it there. It refuses an old one with
        /// [`crate::refuse::Lost::KeyEpoch`], so nobody writes with a key that a former member still has.
        3 must key_epoch: Epoch,
    }
}

header! {
    /// The number and the hash under which the new head stands now.
    HeadCasAnswer {
        1 must number: HeadNumber,
        2 must hash: HeadHash,
        3 must restores: RestoreEpoch,
        4 must time: LeaderTime,
    }
}

impl Ask for HeadCas {
    const VERB: Verb = Verb::HeadCas;
    type Answer = HeadCasAnswer;

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(HEAD_MOST)
    }
}

impl Answer for HeadCasAnswer {}
