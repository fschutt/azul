//! Objects by their shards, for a client that codes them itself or reads from several servers at once: `shard_put`, `shard_forward`, `object_locate`.
//!
//! An object is cut into stripes of at most 4 MiB, and a stripe into shards: some with its data, the others with parity, so that a few of them can be
//! lost. A node does this for a `pack_put`. A node that does not take shards from clients answers `unsupported_verb`.

use azlin_content::PackName;
use azlin_contract::native::{Right, Verb};
use azlin_regbase::SpaceId;

use crate::{
    bad::Bad,
    body::{Body, BodyLength},
    head::Header,
    ids::{MapMark, NodeId, ObjectName, ShardHash, StripeId},
    limits::{RECEIPT_MOST, SHARDS_MOST},
    question::{Answer, Ask},
    values::{List, ReadBytes, ReadLength, Rows, SessionToken, ShardPlace, StripeLength},
    verbs::data::HowMuch,
};

header! {
    /// Which shard, and what it has to be. The hash of the stripe goes with each shard, so a rebuild notices a parity that somebody computed wrongly.
    Shard {
        1 must stripe: StripeId,
        2 must place: ShardPlace,
        3 must length: StripeLength,
        4 must hash: ShardHash,
        5 must stripe_length: StripeLength,
        6 must stripe_hash: ShardHash,
    }
}

impl Shard {
    fn check(&self) -> Result<(), Bad> {
        if self.length <= self.stripe_length {
            Ok(())
        } else {
            Err(Bad::NotAllowed { field: "length" })
        }
    }
}

choice! {
    /// What a node did with a shard.
    #[derive(Copy)]
    ShardKept {
        /// It lies on the disk. The body is the signed receipt for it. A repeat gets the same one.
        1 Stored,
        /// By the map of the node the shard does not belong on its disks.
        2 NotHere,
        /// The disk is full. The next server for this place takes it.
        3 Full,
        /// There is a shard at this place already, and it is another one.
        4 AnotherIsThere,
    }
}

impl ShardKept {
    const fn body(&self) -> BodyLength {
        match self {
            ShardKept::Stored => BodyLength::UpTo(RECEIPT_MOST),
            ShardKept::NotHere | ShardKept::Full | ShardKept::AnotherIsThere => BodyLength::None,
        }
    }
}

// ---- shard_put ----

header! {
    /// Sends one shard to the server that keeps it. The body is the shard.
    ShardPut {
        1 must token: SessionToken,
        2 must map: MapMark,
        3 must shard: Shard,
    }
}

header! {
    ShardPutAnswer {
        1 must kept: ShardKept,
    }
}

impl Ask for ShardPut {
    const VERB: Verb = Verb::ShardPut;
    type Answer = ShardPutAnswer;

    fn right(&self) -> Right {
        Right::OwnUpload
    }

    fn body(&self) -> BodyLength {
        BodyLength::Exactly(self.shard.length.get())
    }

    fn check(&self) -> Result<(), Bad> {
        self.shard.check()
    }
}

impl Answer for ShardPutAnswer {
    fn body(&self) -> BodyLength {
        self.kept.body()
    }
}

// ---- shard_forward ----

header! {
    /// Sends one shard with data to the server that keeps it, and this server passes it on to those that compute the parity. The body is the shard.
    ShardForward {
        1 must token: SessionToken,
        2 must map: MapMark,
        3 must shard: Shard,
        /// The servers of the parity, in the order of their places.
        4 must parity: List<NodeId, 1, SHARDS_MOST>,
    }
}

header! {
    /// What this server did with its own shard. The parity has receipts of its own.
    ShardForwardAnswer {
        1 must kept: ShardKept,
    }
}

impl Ask for ShardForward {
    const VERB: Verb = Verb::ShardForward;
    type Answer = ShardForwardAnswer;

    fn right(&self) -> Right {
        Right::OwnUpload
    }

    fn body(&self) -> BodyLength {
        BodyLength::Exactly(self.shard.length.get())
    }

    fn check(&self) -> Result<(), Bad> {
        self.shard.check()
    }
}

impl Answer for ShardForwardAnswer {
    fn body(&self) -> BodyLength {
        self.kept.body()
    }
}

// ---- object_locate ----

header! {
    /// Asks on which servers the shards of an object lie. The client reads them there itself.
    ObjectLocate {
        1 must space: SpaceId,
        2 must object: ObjectName,
        3 must from: ReadBytes,
        4 must much: HowMuch,
    }
}

header! {
    /// The body is a row of [`Stripe`], those that the wanted part touches, in their order.
    ObjectLocateAnswer {
        1 must whole: ReadLength,
        /// The BLAKE3 hash of the whole object.
        2 must hash: PackName,
        /// How many stripes follow. When fewer come, the answer broke off.
        3 must stripes: Rows,
    }
}

header! {
    /// One shard of a stripe, and who has it.
    #[derive(Copy, PartialOrd, Ord)]
    ShardAt {
        1 must place: ShardPlace,
        2 must node: NodeId,
    }
}

header! {
    Stripe {
        1 must id: StripeId,
        2 must length: StripeLength,
        3 must hash: ShardHash,
        /// In the order of the places. The same shard may lie on two servers, for example while one of them is being emptied; then it stands here twice.
        4 must shards: List<ShardAt, 0, SHARDS_MOST>,
    }
}

impl Body for Stripe {
    /// No shard stands twice with the same server.
    fn check(&self) -> Result<(), Bad> {
        self.shards.rises("shards")
    }
}

impl Ask for ObjectLocate {
    const VERB: Verb = Verb::ObjectLocate;
    type Answer = ObjectLocateAnswer;

    /// As for `object_get`, but never for somebody who came over a link.
    fn right(&self) -> Right {
        match self.object {
            ObjectName::Drop { .. } => Right::Change,
            ObjectName::Pack { .. } | ObjectName::Repository { .. } => Right::Read,
        }
    }
}

impl Answer for ObjectLocateAnswer {
    fn body(&self) -> BodyLength {
        BodyLength::Frames { each: Stripe::MOST }
    }
}
