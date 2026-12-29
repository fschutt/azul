//! What an account has paid for, and who belongs to it: `entitlement_put`, `audit_config`, `is_member`. The team log itself is in
//! [`crate::verbs::chain`].

use azlin_contract::native::Verb;
use azlin_regbase::{LeaderTime, MemberId, SpaceId, UserGroupId};
use azlin_seams::KeyId;

use crate::{
    body::BodyLength,
    ids::EntitlementNumber,
    limits::DOCUMENT_MOST,
    question::{Answer, Ask},
    values::Setting,
};

// ---- entitlement_put ----

header! {
    /// Brings what the payment service signed: the seats, the bytes and the time that an account has paid for. The body is an entitlement of
    /// `azlin_creds`. It names the account, and its signature decides, so it does not matter who brings it.
    EntitlementPut {}
}

choice! {
    #[derive(Copy)]
    EntitlementTaken {
        1 Now { number: EntitlementNumber },
        /// The account has this one already.
        2 Already,
        /// The account has a newer one, and that stays.
        3 Older { newest: EntitlementNumber },
        /// There is another one with the same number. Nobody can say which is right, so the first one stays. It is a fault of the payment service.
        4 AnotherWithThisNumber,
    }
}

header! {
    EntitlementPutAnswer {
        1 must outcome: EntitlementTaken,
    }
}

impl Ask for EntitlementPut {
    const VERB: Verb = Verb::EntitlementPut;
    type Answer = EntitlementPutAnswer;

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(DOCUMENT_MOST as u64)
    }
}

impl Answer for EntitlementPutAnswer {}

// ---- audit_config ----

header! {
    /// Asks what is written down about who reads what in the account. Whoever belongs to it may know this. It is changed in the team log, with
    /// `policy_set` and `audit_key_set`.
    AuditConfig {}
}

words! {
    /// The words are those of `azlin_policy::AuditLevel`.
    AuditLevel {
        1 None,
        /// What admins change, and that stands in the team log anyway.
        2 Admin,
        /// How much each person reads and writes in a space.
        3 AccessSummary,
        /// Each access: the time, the person, the device and the object. Never an address.
        4 AccessFull,
    }
}

header! {
    /// Where the accesses are written, and to which key they are sealed. The servers cannot read them again.
    AuditPlace {
        1 must space: SpaceId,
        2 must key: KeyId,
    }
}

header! {
    AuditConfigAnswer {
        1 must level: AuditLevel,
        /// `Unset` when no accesses are written.
        2 must place: Setting<AuditPlace>,
    }
}

impl Ask for AuditConfig {
    const VERB: Verb = Verb::AuditConfig;
    type Answer = AuditConfigAnswer;
}

impl Answer for AuditConfigAnswer {}

// ---- is_member ----

header! {
    /// Asks whether somebody is in a group now, or in a group below it. A service asks this when the list in a member assertion was cut off.
    IsMember {
        1 must member: MemberId,
        2 must group: UserGroupId,
    }
}

choice! {
    /// The answer of the leader of the metadata group. A server that cannot read the team log says `lagging` or `retry_after`, and never `No`.
    #[derive(Copy)]
    Membership {
        /// `until` is the day on which it ends, when it has one.
        1 Yes { until: Setting<LeaderTime> },
        2 No,
    }
}

header! {
    IsMemberAnswer {
        1 must membership: Membership,
    }
}

impl Ask for IsMember {
    const VERB: Verb = Verb::IsMember;
    type Answer = IsMemberAnswer;
}

impl Answer for IsMemberAnswer {}
