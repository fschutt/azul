//! Copies of a space in another region: `replicate_stream`, `replica_status`, `space_promote`.
//!
//! One region writes, the home of the space. Its servers tell the other region what was committed, and the other region fetches the sealed bytes with
//! `object_get`. Only a signed order makes the other region the home: two regions that both write would have two truths.

use azlin_content::PackName;
use azlin_contract::native::Verb;
use azlin_regbase::{
    AccountId, DeviceId, Domain, LeaderTime, LogIndex, MetaGroupEpoch, MetaGroupId, RegionId,
    SpaceId,
};

use crate::{
    body::BodyLength,
    head::Header,
    ids::{HeadHash, HeadNumber, ObjectName, ObjectVersion},
    limits::REPLICAS_MOST,
    question::{Answer, Ask},
    values::{Behind, HeadBytes, List, ObjectLength, Segment, Signatures},
    verbs::space::{Expected, Newest},
};

// ---- replicate_stream ----

header! {
    /// The home region opens the stream to a server of the other region. The body is a row of [`Replicated`] without an end.
    ReplicateStream {
        1 must home: RegionId,
        2 must group: MetaGroupId,
        3 must epoch: MetaGroupEpoch,
    }
}

header! {
    /// The body is a row of [`ReplicaHas`] without an end.
    ReplicateStreamAnswer {
        /// The other region has everything up to this entry. The home region begins with the one after it.
        1 must has: LogIndex,
    }
}

choice! {
    /// One thing that the home region has committed.
    ReplicatedThing {
        1 Object {
            space: SpaceId,
            name: ObjectName,
            version: ObjectVersion,
            length: ObjectLength,
            hash: PackName,
            time: LeaderTime,
        },
        /// The object was deleted at home. The other region deletes it when its own locks allow it.
        2 Gone { space: SpaceId, name: ObjectName, version: ObjectVersion },
        3 Head { space: SpaceId, number: HeadNumber, hash: HeadHash, value: HeadBytes },
        /// A piece of the tables of an account, with which its devices can sign in and open their keys in the other region.
        4 Account { account: AccountId, segment: Segment },
        /// Nothing happened, and the line is alive.
        5 Nothing,
    }
}

header! {
    /// One message of the home region.
    Replicated {
        1 must index: LogIndex,
        2 must thing: ReplicatedThing,
    }
}

header! {
    /// One message of the other region: everything up to this entry is on its disks.
    ReplicaHas {
        1 must index: LogIndex,
    }
}

impl Ask for ReplicateStream {
    const VERB: Verb = Verb::ReplicateStream;
    type Answer = ReplicateStreamAnswer;

    fn body(&self) -> BodyLength {
        BodyLength::Frames {
            each: Replicated::MOST,
        }
    }
}

impl Answer for ReplicateStreamAnswer {
    fn body(&self) -> BodyLength {
        BodyLength::Frames {
            each: ReplicaHas::MOST,
        }
    }
}

// ---- replica_status ----

header! {
    /// Asks how far the copies of a space are.
    ReplicaStatus {
        1 must space: SpaceId,
    }
}

words! {
    /// When a write is saved.
    ReplicaMode {
        /// When the home region has it. The copy follows seconds later.
        1 Later,
        /// When both regions have it.
        2 Together,
    }
}

choice! {
    /// How far a copy is.
    #[derive(Copy)]
    ReplicaState {
        /// It has this head. `behind` is how old the first change is that it does not have yet.
        1 Follows { head: HeadNumber, behind: Behind },
        /// It answers, and it has no head of this space yet.
        2 Empty,
        /// It does not answer. What it has is not known.
        3 Silent { since: LeaderTime },
    }
}

header! {
    Replica {
        1 must region: RegionId,
        2 must mode: ReplicaMode,
        3 must state: ReplicaState,
    }
}

header! {
    ReplicaStatusAnswer {
        /// The region that writes.
        1 must home: RegionId,
        2 must replicas: List<Replica, 0, REPLICAS_MOST>,
    }
}

impl Ask for ReplicaStatus {
    const VERB: Verb = Verb::ReplicaStatus;
    type Answer = ReplicaStatusAnswer;
}

impl Answer for ReplicaStatusAnswer {}

// ---- space_promote ----

choice! {
    /// Who signs that a copy becomes the home.
    #[derive(Copy)]
    OrderedBy {
        /// An admin of the account, with this device.
        1 Admin { device: DeviceId },
        2 Operator,
    }
}

/// What is signed in front of the bytes of a [`PromoteOrder`].
pub const PROMOTE_ORDER_V1: Domain = Domain::new("azlin-promote-order-v1");

header! {
    /// Makes another region the home of a space. The bytes of this order, as [`Header::encode`] writes them, are what the signatures sign, under
    /// [`PROMOTE_ORDER_V1`].
    PromoteOrder {
        1 must space: SpaceId,
        /// The region that writes until now. The order counts only while it does, so nobody can use an old order a second time.
        2 must home: RegionId,
        /// The region that is asked.
        3 must to: RegionId,
        /// The head that the one who signs has seen there. When the region is further by now, it answers `conflict`.
        4 must head: Expected,
        5 must by: OrderedBy,
    }
}

header! {
    /// Makes the region that is asked the home of a space, when the old one is gone.
    SpacePromote {
        1 must order: PromoteOrder,
        2 must signatures: Signatures,
    }
}

header! {
    /// The region writes from now on, and goes on after this head.
    SpacePromoteAnswer {
        1 must head: Newest,
        2 must time: LeaderTime,
    }
}

impl Ask for SpacePromote {
    const VERB: Verb = Verb::SpacePromote;
    type Answer = SpacePromoteAnswer;
}

impl Answer for SpacePromoteAnswer {}
