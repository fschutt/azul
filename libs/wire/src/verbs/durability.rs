//! Whether objects are safe, and for how long nobody can delete them: `object_verify`, `lock_set`, `lock_get`, `hold_set`.

use azlin_content::PackName;
use azlin_contract::native::{Right, Verb};
use azlin_regbase::{LeaderTime, SpaceId};

use crate::{
    bad::Bad,
    body::BodyLength,
    head::Header,
    ids::{Again, Named, ObjectName},
    limits::NAMES_MOST,
    question::{Answer, Ask},
    values::{Days, List, Setting, ShardCount, Told, WhyNotKnown},
    verbs::{
        data::{paired, Held, Pieces},
        logs::Record,
    },
};

// ---- object_verify ----

header! {
    /// Asks whether objects are whole. The body is a [`ObjectVerifyBody`].
    ObjectVerify {
        1 must space: SpaceId,
    }
}

header! {
    /// The body of `object_verify`.
    ObjectVerifyBody {
        1 must names: List<ObjectName, 1, NAMES_MOST>,
    }
}

choice! {
    /// How an object is. `read` is when its bytes were read and compared with their hashes the last time.
    #[derive(Copy)]
    ObjectHealth {
        /// It can be read, and nothing is missing that has to be made again.
        1 Whole { read: Setting<LeaderTime>, pieces: Pieces },
        /// It can be read, and some shards are missing. `spare` more can go before it cannot be read any more. The servers are making them again.
        2 Short { missing: ShardCount, spare: ShardCount, read: Setting<LeaderTime> },
        /// Too many shards are gone.
        3 Lost,
        4 NotThere,
        /// A server or a disk did not answer. That is not "lost".
        5 NotKnown { why: WhyNotKnown },
    }
}

header! {
    /// The body is a [`Healths`].
    ObjectVerifyAnswer {}
}

header! {
    /// The body of the answer to `object_verify`: one outcome for each name, in the order of the question.
    Healths {
        1 must outcomes: List<ObjectHealth, 1, NAMES_MOST>,
    }
}

impl Healths {
    /// Each name with its outcome.
    ///
    /// # Errors
    ///
    /// Another number of outcomes than names. Nobody knows then which belongs to which.
    pub fn pairs<'a>(
        &'a self,
        asked: &'a ObjectVerifyBody,
    ) -> Result<Vec<(&'a ObjectName, &'a ObjectHealth)>, Bad> {
        paired(asked.names.as_slice(), self.outcomes.as_slice())
    }
}

impl Ask for ObjectVerify {
    const VERB: Verb = Verb::ObjectVerify;
    type Answer = ObjectVerifyAnswer;

    fn right(&self) -> Right {
        Right::Read
    }

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(ObjectVerifyBody::MOST)
    }
}

impl Answer for ObjectVerifyAnswer {
    fn body(&self) -> BodyLength {
        BodyLength::UpTo(Healths::MOST)
    }
}

// ---- lock_set, lock_get ----

choice! {
    /// The rule for new objects of a space. An entry of its member list sets it (`retention_set`).
    #[derive(Copy)]
    LockRule {
        1 None,
        /// Nobody deletes an object for so many days, except somebody whom the policy allows to.
        2 Governance { days: Days },
        /// Nobody at all, the operator included. It can be made longer and never shorter.
        3 Compliance { days: Days },
    }
}

choice! {
    /// What became of a lock, a hold or an "erase this now" for one object.
    #[derive(Copy)]
    Ordered {
        1 Now,
        /// It counts from this time on, and until then a manager can stop it. Example: a lock that nobody can shorten waits 48 hours, because a thief could
        /// otherwise lock everything for ten years.
        2 Waits { until: LeaderTime },
        3 NotThere,
        /// Another lock or a hold does not allow it.
        4 Locked { held: Held },
        5 NotKnown { why: WhyNotKnown },
        /// The object with this name has another hash.
        6 Changed { hash: PackName },
        /// The order was stopped, or whoever gave it could not give it any more when its time had come. Only the repeat of an order hears this.
        7 WithoutEffect,
    }
}

header! {
    /// The body of the answers to `lock_set` and `hold_set`: one outcome for each name, in the order of the record. An order that names no object, such as a
    /// hold on the whole space, has one.
    Outcomes {
        1 must outcomes: List<Ordered, 1, NAMES_MOST>,
    }
}

impl Outcomes {
    /// Each name of the order with its outcome.
    ///
    /// # Errors
    ///
    /// Another number of outcomes than names. Nobody knows then which belongs to which.
    pub fn pairs<'a>(&'a self, names: &'a [Named]) -> Result<Vec<(&'a Named, &'a Ordered)>, Bad> {
        paired(names, self.outcomes.as_slice())
    }
}

header! {
    /// Locks objects, or erases them now. The body is a [`Record`] of the log of orders with the order `Lock`, `Erase` or `Stop`: who wants it stands there
    /// with his signature. The rule for all new objects is an entry of the member list (`retention_set`), because it is true for everybody.
    LockSet {
        1 must space: SpaceId,
    }
}

header! {
    /// The body is [`Outcomes`].
    LockSetAnswer {
        /// `Already` when the log of orders has this record.
        1 must again: Again,
    }
}

impl Ask for LockSet {
    const VERB: Verb = Verb::LockSet;
    type Answer = LockSetAnswer;

    fn right(&self) -> Right {
        Right::Signed
    }

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(Record::MOST)
    }
}

impl Answer for LockSetAnswer {
    fn body(&self) -> BodyLength {
        BodyLength::UpTo(Outcomes::MOST)
    }
}

choice! {
    /// A space as a whole, or one of its objects.
    HeldThing {
        1 Space,
        2 Object { name: ObjectName },
    }
}

header! {
    LockGet {
        1 must space: SpaceId,
        2 must of: HeldThing,
    }
}

header! {
    /// What keeps somebody from deleting.
    LockNow {
        /// The rule of the space for new objects.
        1 must rule: LockRule,
        /// Until when the object is locked. `Unset` for a space, and for an object without a lock.
        2 must until: Setting<LeaderTime>,
        /// Since when a legal hold lies on it, on the object itself or on its space.
        3 must hold: Setting<LeaderTime>,
    }
}

header! {
    /// A client deletes nothing when this is not `Known`. The node asks again itself before it deletes.
    LockGetAnswer {
        1 must lock: Told<LockNow>,
    }
}

impl Ask for LockGet {
    const VERB: Verb = Verb::LockGet;
    type Answer = LockGetAnswer;

    fn right(&self) -> Right {
        Right::Read
    }
}

impl Answer for LockGetAnswer {}

// ---- hold_set ----

header! {
    /// Keeps everything as it is, for a court or an authority, until somebody ends it. The body is a [`Record`] of the log of orders with the order `Hold`,
    /// `HoldEnd` or `Stop`, signed by an admin of the account.
    HoldSet {
        1 must space: SpaceId,
    }
}

header! {
    /// The body is [`Outcomes`].
    HoldSetAnswer {
        /// `Already` when the log of orders has this record.
        1 must again: Again,
    }
}

impl Ask for HoldSet {
    const VERB: Verb = Verb::HoldSet;
    type Answer = HoldSetAnswer;

    fn right(&self) -> Right {
        Right::Signed
    }

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(Record::MOST)
    }
}

impl Answer for HoldSetAnswer {
    fn body(&self) -> BodyLength {
        BodyLength::UpTo(Outcomes::MOST)
    }
}
