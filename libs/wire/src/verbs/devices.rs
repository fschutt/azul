//! The devices of a person: `device_enroll_begin`, `device_enroll_finish`, `device_remove`, `member_assert`, `push_register`.
//!
//! A new device begins, somebody approves it with the entry `device_add` of the team log ([`crate::verbs::TeamLogAppend`]), and the device finishes. It
//! has no credential before the end, so it asks as a stranger.

use azlin_contract::native::{Right, Verb};
use azlin_regbase::{AccountId, DeviceId, LeaderTime, MemberId};

use crate::{
    body::BodyLength,
    head::Header,
    ids::ChipPublic,
    limits::{
        DOCUMENT_MOST, EVIDENCE_PIECES_MOST, PUSH_TOKEN_MOST, REFRESH_ANSWER_MOST,
        STRANGER_BODY_MOST,
    },
    question::{Answer, Ask},
    values::{DeviceKeys, EvidenceBytes, List, SealedLabel, Setting, Signatures},
    verbs::{
        chain::{EntryAdded, TeamChange},
        papers::PeerAddress,
        session::Hardware,
    },
};

// ---- device_enroll_begin ----

header! {
    /// A new device says who it is. The body is an [`Enrollment`]. Nobody hears of it before somebody approves it, and until then it can do nothing.
    DeviceEnrollBegin {
        1 must account: AccountId,
        2 must member: MemberId,
        3 must device: DeviceId,
    }
}

words! {
    /// Who lets a new device in. Whoever has no device any more comes back in another way: his printed code or his contacts sign an entry of the
    /// team log themselves ([`crate::verbs::Way`]).
    EnrollWay {
        /// One of his other devices approves it.
        1 OwnDevice,
        /// So many admins as the policy asks for approve it.
        2 Admins,
        /// The recovery key of the company.
        3 Escrow,
    }
}

words! {
    /// What a piece of evidence is.
    EvidenceKind {
        /// The words that both devices showed were compared.
        1 Phrase,
        2 Admins,
        /// The company's sign-on service says who it is, `azlin-sso-attest-v1`.
        3 SignOn,
        4 Escrow,
        /// The device belongs to the company, or its chip is a real one.
        5 Device,
    }
}

header! {
    Evidence {
        1 must kind: EvidenceKind,
        2 must bytes: EvidenceBytes,
    }
}

choice! {
    /// The public key in the chip of a device, for its second signature.
    #[derive(Copy)]
    ChipKey {
        1 P256 { chip: Chip, public: ChipPublic },
    }
}

words! {
    /// Where a key lies that cannot be copied.
    Chip {
        1 SecureEnclave,
        2 Tpm,
        3 StrongBox,
    }
}

header! {
    /// The body of `device_enroll_begin`.
    Enrollment {
        1 must keys: DeviceKeys,
        2 must chip: Setting<ChipKey>,
        /// The name of the device, sealed to its owner.
        3 must label: Setting<SealedLabel>,
        4 must way: EnrollWay,
        /// At least one: without the word of somebody who knows the person, a stranger could use up the places of his waiting devices.
        5 must evidence: List<Evidence, 1, EVIDENCE_PIECES_MOST>,
    }
}

choice! {
    /// How far a new device has come.
    #[derive(Copy)]
    Enrolled {
        /// Nobody has approved it yet.
        1 Waits,
        /// It is approved, and it waits until this time. The person's other devices and the admins were told, and each of them can stop it.
        2 Held { until: LeaderTime },
        /// It is approved. `device_enroll_finish` gives it its credential.
        3 Approved,
        /// The person has as many devices as the policy allows.
        4 TooMany,
        /// Other devices of the person wait for an approval already.
        5 OthersWait,
        /// There is a device with this id, and it has other keys.
        6 OtherKeys,
    }
}

header! {
    DeviceEnrollBeginAnswer {
        1 must state: Enrolled,
    }
}

impl Ask for DeviceEnrollBegin {
    const VERB: Verb = Verb::DeviceEnrollBegin;
    type Answer = DeviceEnrollBeginAnswer;

    fn right(&self) -> Right {
        Right::Anybody
    }

    fn body(&self) -> BodyLength {
        // Eight pieces of the longest kind are more than a stranger may send. The node reads no more than this.
        BodyLength::UpTo(STRANGER_BODY_MOST)
    }
}

impl Answer for DeviceEnrollBeginAnswer {}

// ---- device_enroll_finish ----

header! {
    /// A new device asks for its first credential. The body is an [`EnrollmentProof`]. The question can be asked again and again: this is how the
    /// device learns that it was approved.
    DeviceEnrollFinish {
        1 must account: AccountId,
        2 must device: DeviceId,
    }
}

header! {
    /// The body of `device_enroll_finish`: the device shows that it has the keys that it named. Both signatures are over this connection, as in
    /// `hello`, for `azlin_regbase::ProofPurpose::EnrollFinish`.
    EnrollmentProof {
        1 must signatures: Signatures,
        2 must hardware: Setting<Hardware>,
    }
}

choice! {
    /// Whether a new device is one now.
    #[derive(Copy)]
    Finished {
        /// The body is an `azlin_creds::RefreshAnswerWire` with its first credential and its first token.
        1 Now,
        2 Waits,
        3 Held { until: LeaderTime },
        /// Somebody stopped it. It makes new keys and begins again.
        4 Stopped,
    }
}

header! {
    DeviceEnrollFinishAnswer {
        1 must state: Finished,
    }
}

impl Ask for DeviceEnrollFinish {
    const VERB: Verb = Verb::DeviceEnrollFinish;
    type Answer = DeviceEnrollFinishAnswer;

    fn right(&self) -> Right {
        Right::Anybody
    }

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(EnrollmentProof::MOST)
    }
}

impl Answer for DeviceEnrollFinishAnswer {
    fn body(&self) -> BodyLength {
        match self.state {
            Finished::Now => BodyLength::UpTo(REFRESH_ANSWER_MOST),
            Finished::Waits | Finished::Held { .. } | Finished::Stopped => BodyLength::None,
        }
    }
}

// ---- device_remove ----

header! {
    /// Takes devices away from a person. The body is a [`TeamChange`] with the entry `device_remove`, and everything stands there under a signature: one
    /// device, all but one, or all of them, and whether they are to erase themselves. A device that still waits for its approval goes with an entry
    /// too, `device_refuse`.
    ///
    /// The entry counts at once. The device that is out gets it as the proof beside `revoked` ([`crate::verbs::EndProof`]), and what it does on its own
    /// disk it does because of the entry, and never because a server says so.
    DeviceRemove {}
}

impl Ask for DeviceRemove {
    const VERB: Verb = Verb::DeviceRemove;
    type Answer = EntryAdded;

    fn right(&self) -> Right {
        Right::Signed
    }

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(TeamChange::MOST)
    }
}

// ---- member_assert ----

header! {
    /// Asks for a paper that says who the owner of this device is in his account, for a service that does not read the storage: a meeting, the
    /// service that sends mail.
    MemberAssert {}
}

header! {
    /// The body is an assertion of `azlin_creds`, good for a few minutes, and only for whoever has the key that it names.
    MemberAssertAnswer {
        1 must until: LeaderTime,
    }
}

impl Ask for MemberAssert {
    const VERB: Verb = Verb::MemberAssert;
    type Answer = MemberAssertAnswer;

    fn right(&self) -> Right {
        Right::Own
    }
}

impl Answer for MemberAssertAnswer {
    fn body(&self) -> BodyLength {
        BodyLength::UpTo(DOCUMENT_MOST as u64)
    }
}

// ---- push_register ----

choice! {
    /// How a device is reached while it does not `watch`.
    Reach {
        /// Through Apple's or Google's push service. The body is the token, sealed to the push relay, so the storage cannot read it.
        1 Push,
        2 NoPush,
        /// By other devices of the same people, directly.
        3 Peer { address: PeerAddress },
        4 NoPeer,
    }
}

header! {
    /// Says how this device is reached. The two ways do not change each other.
    PushRegister {
        1 must reach: Reach,
    }
}

header! {
    PushRegisterAnswer {}
}

impl Ask for PushRegister {
    const VERB: Verb = Verb::PushRegister;
    type Answer = PushRegisterAnswer;

    fn right(&self) -> Right {
        Right::Own
    }

    fn body(&self) -> BodyLength {
        match self.reach {
            Reach::Push => BodyLength::UpTo(PUSH_TOKEN_MOST as u64),
            Reach::NoPush | Reach::Peer { .. } | Reach::NoPeer => BodyLength::None,
        }
    }
}

impl Answer for PushRegisterAnswer {}
