//! Copies of a space in another region: `replicate_stream`, `replica_status`, `space_promote`.
//!
//! One region writes, the home of the space. Its servers tell the other region what was committed, and the other region fetches the sealed bytes with
//! `object_get`. Only a signed order makes the other region the home: two regions that both write would have two truths.

use azlin_content::PackName;
use azlin_contract::native::{Right, Verb};
use azlin_regbase::{
    AccountId, DeviceId, Domain, LeaderTime, LogIndex, MetaGroupEpoch, MetaGroupId, RegionId,
    SpaceId,
};

use crate::{
    bad::Bad,
    body::{Body, BodyLength},
    head::Header,
    ids::{Again, HeadHash, HeadNumber, ObjectName, ObjectVersion, PasskeyProof, Place},
    limits::{COSIGNERS_MOST, REPLICAS_MOST},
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

    fn right(&self) -> Right {
        Right::OtherNode
    }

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

    fn right(&self) -> Right {
        Right::Read
    }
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
pub const PROMOTE_ORDER_V2: Domain = Domain::new("azlin-promote-order-v2");

header! {
    /// Makes another region the home of a space. The bytes of this order, as [`Header::encode`] writes them, are what the signatures sign, under
    /// [`PROMOTE_ORDER_V2`].
    PromoteOrder {
        1 must space: SpaceId,
        /// The region that writes until now. The order counts only while it does, so nobody can use an old order a second time.
        2 must home: RegionId,
        /// The region that is asked.
        3 must to: RegionId,
        /// The head that the one who signs has seen there. When the region is further by now, it answers `conflict`.
        4 must head: Expected,
        5 must by: OrderedBy,
        /// How far the one who signs had read the team log. Somebody who is no admin any more cannot date an order back.
        6 must team: Place,
        7 must time: LeaderTime,
    }
}

header! {
    /// Makes the region that is asked the home of a space, when the old one is gone. The body is a [`SignedPromote`].
    SpacePromote {
        1 must space: SpaceId,
    }
}

header! {
    /// The body of `space_promote`.
    SignedPromote {
        1 must order: PromoteOrder,
        2 must signatures: Signatures,
        /// An admin needs one: a program on his computer alone cannot move a space. The operator has none.
        3 must passkeys: List<PasskeyProof, 0, COSIGNERS_MOST>,
    }
}

impl Body for SignedPromote {
    fn check(&self) -> Result<(), Bad> {
        if self.order.home == self.order.to {
            return Err(Bad::NotAllowed { field: "to" });
        }
        let passkeys = self.passkeys.as_slice().len();
        match self.order.by {
            OrderedBy::Admin { .. } if passkeys == 0 => Err(Bad::Missing { field: "passkeys" }),
            OrderedBy::Operator if passkeys > 0 => Err(Bad::NotAllowed { field: "passkeys" }),
            OrderedBy::Admin { .. } | OrderedBy::Operator => Ok(()),
        }
    }
}

impl SignedPromote {
    /// Whether the order is about the space of the question. The node looked up the right of the sender for that space only.
    ///
    /// # Errors
    ///
    /// The order is about another one.
    pub fn answers(&self, asked: &SpacePromote) -> Result<(), Bad> {
        if self.order.space == asked.space {
            Ok(())
        } else {
            Err(Bad::NotAllowed { field: "space" })
        }
    }
}

header! {
    /// The region writes from now on, and goes on after this head.
    SpacePromoteAnswer {
        /// `Already` when it was the home by this same order.
        1 must again: Again,
        2 must head: Newest,
        3 must time: LeaderTime,
    }
}

impl Ask for SpacePromote {
    const VERB: Verb = Verb::SpacePromote;
    type Answer = SpacePromoteAnswer;

    fn right(&self) -> Right {
        Right::Signed
    }

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(SignedPromote::MOST)
    }
}

impl Answer for SpacePromoteAnswer {}
