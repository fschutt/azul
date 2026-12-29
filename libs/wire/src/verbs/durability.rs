//! Whether objects are safe, and for how long nobody can delete them: `object_verify`, `lock_set`, `lock_get`, `hold_set`.

use azlin_contract::native::Verb;
use azlin_regbase::{LeaderTime, SpaceId};

use crate::{
    bad::Bad,
    body::BodyLength,
    head::Header,
    ids::ObjectName,
    limits::NAMES_MOST,
    question::{Answer, Ask},
    values::{Days, List, Setting, ShardCount, Told, WhyNotKnown},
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
        /// All its shards are there.
        1 Whole { read: Setting<LeaderTime> },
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
        let (names, outcomes) = (asked.names.as_slice(), self.outcomes.as_slice());
        if names.len() == outcomes.len() {
            Ok(names.iter().zip(outcomes).collect())
        } else {
            Err(Bad::NotAllowed { field: "outcomes" })
        }
    }
}

impl Ask for ObjectVerify {
    const VERB: Verb = Verb::ObjectVerify;
    type Answer = ObjectVerifyAnswer;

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
    /// The rule for new objects of a space.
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
    /// What a lock is for.
    LockChange {
        /// Every object that is written from now on.
        1 NewObjects { rule: LockRule },
        /// One object that is there. An earlier time than the one it has needs the right to pass over a lock, and answers `locked` without it.
        2 Object { name: ObjectName, until: Setting<LeaderTime> },
    }
}

header! {
    LockSet {
        1 must space: SpaceId,
        2 must change: LockChange,
    }
}

header! {
    LockSetAnswer {
        1 must time: LeaderTime,
    }
}

impl Ask for LockSet {
    const VERB: Verb = Verb::LockSet;
    type Answer = LockSetAnswer;
}

impl Answer for LockSetAnswer {}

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
}

impl Answer for LockGetAnswer {}

// ---- hold_set ----

words! {
    Hold {
        1 Set,
        2 Lift,
    }
}

header! {
    /// Keeps everything as it is, for a court or an authority, until somebody lifts it.
    HoldSet {
        1 must space: SpaceId,
        2 must on: HeldThing,
        3 must hold: Hold,
    }
}

words! {
    HoldChanged {
        1 Now,
        /// It was like this before.
        2 Already,
    }
}

header! {
    HoldSetAnswer {
        1 must outcome: HoldChanged,
    }
}

impl Ask for HoldSet {
    const VERB: Verb = Verb::HoldSet;
    type Answer = HoldSetAnswer;
}

impl Answer for HoldSetAnswer {}
