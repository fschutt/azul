//! The devices of a person: `device_enroll_begin`, `device_enroll_finish`, `device_remove`, `account_lockdown`, `member_assert`, `push_register`.
//!
//! A new device begins, somebody approves it with the entry `device_add` of the team log ([`crate::verbs::TeamLogAppend`]), and the device finishes. It
//! has no credential before the end, so it asks as a stranger.

use azlin_contract::native::Verb;
use azlin_regbase::{AccountId, Challenge, DeviceId, LeaderTime, MemberId};

use crate::{
    body::BodyLength,
    head::Header,
    ids::{ChipPublic, PeerId},
    limits::{DOCUMENT_MOST, EVIDENCE_PIECES_MOST, PUSH_TOKEN_MOST, REFRESH_ANSWER_MOST},
    question::{Answer, Ask},
    values::{Amount, DeviceKeys, EvidenceBytes, List, SealedLabel, Setting, Signatures},
    verbs::session::Hardware,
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
    /// By which way a person gets to his data on a new device: those of `azlin_enroll::Path` that end with a device.
    EnrollWay {
        /// One of his other devices approves it.
        1 OwnDevice,
        /// So many admins as the policy asks for approve it.
        2 Admins,
        3 RecoveryCode,
        /// Two of the three people to whom he gave a part of his code.
        4 Contacts,
        5 Passkey,
        /// The recovery key of the company.
        6 Escrow,
    }
}

words! {
    /// What a piece of evidence is. They are those of `azlin_enroll::EvidenceKind`.
    EvidenceKind {
        /// The words that both devices showed were compared.
        1 Phrase,
        2 Admins,
        /// The company's sign-on service says who it is, `azlin-sso-attest-v1`.
        3 SignOn,
        4 Escrow,
        5 RecoveryCode,
        6 Contacts,
        7 Passkey,
        /// The device belongs to the company, or its chip is a real one.
        8 Device,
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
        5 must evidence: List<Evidence, 0, EVIDENCE_PIECES_MOST>,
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

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(Enrollment::MOST)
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
    /// The body of `device_enroll_finish`: the device shows that it has the keys that it named, `azlin_regbase::KeyProof` for
    /// `ProofPurpose::EnrollFinish`.
    EnrollmentProof {
        /// The one of the answer to `hello` on this connection.
        1 must challenge: Challenge,
        2 must signatures: Signatures,
        3 must hardware: Setting<Hardware>,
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

words! {
    /// Which device goes.
    Removing {
        /// One that is in use. The body is a [`crate::verbs::TeamChange`] with the entry `device_remove`.
        1 InUse,
        /// One that still waits for its approval, or for the end of its hold. Any other device of the person and any admin can stop it. It is in no
        /// log yet, so there is no body.
        2 Waiting,
    }
}

words! {
    /// Whether the device is asked to delete what it has.
    Wipe {
        1 Keep,
        /// It deletes its copies and its keys when it comes online the next time. A thief who keeps it offline is not stopped by this; that its credential
        /// ends does stop him.
        2 Erase,
    }
}

header! {
    /// Takes a device away from its person.
    DeviceRemove {
        1 must device: DeviceId,
        2 must which: Removing,
        3 must wipe: Wipe,
    }
}

words! {
    DeviceRemoved {
        /// Its credential and its tokens have ended.
        1 Now,
        /// Somebody else was faster.
        2 Already,
    }
}

header! {
    DeviceRemoveAnswer {
        1 must outcome: DeviceRemoved,
    }
}

impl Ask for DeviceRemove {
    const VERB: Verb = Verb::DeviceRemove;
    type Answer = DeviceRemoveAnswer;

    fn body(&self) -> BodyLength {
        match self.which {
            Removing::InUse => BodyLength::UpTo(crate::verbs::TeamChange::MOST),
            Removing::Waiting => BodyLength::None,
        }
    }
}

impl Answer for DeviceRemoveAnswer {}

// ---- account_lockdown ----

header! {
    /// "Lock everything but this device": every other device of the person loses its credential at once, those that wait for an approval too. It is for
    /// the moment in which somebody notices that a device is gone.
    AccountLockdown {}
}

header! {
    /// The body is an `azlin_creds::RefreshAnswerWire` with the next token of this device: its old one has ended with the others.
    AccountLockdownAnswer {
        /// How many devices lost their credential. With none left the answer is the same, and the number is 0.
        1 must revoked: Amount,
    }
}

impl Ask for AccountLockdown {
    const VERB: Verb = Verb::AccountLockdown;
    type Answer = AccountLockdownAnswer;
}

impl Answer for AccountLockdownAnswer {
    fn body(&self) -> BodyLength {
        BodyLength::UpTo(REFRESH_ANSWER_MOST)
    }
}

// ---- member_assert ----

header! {
    /// Asks for a paper that says who the owner of this device is in his account, for a service that does not read the storage: a meeting, the
    /// service that sends mail.
    MemberAssert {}
}

header! {
    /// The body is an assertion of `azlin_creds`, good for a few minutes.
    MemberAssertAnswer {
        1 must until: LeaderTime,
    }
}

impl Ask for MemberAssert {
    const VERB: Verb = Verb::MemberAssert;
    type Answer = MemberAssertAnswer;
}

impl Answer for MemberAssertAnswer {
    fn body(&self) -> BodyLength {
        BodyLength::UpTo(DOCUMENT_MOST as u64)
    }
}

// ---- push_register ----

choice! {
    /// How a device is reached while it does not `watch`.
    #[derive(Copy)]
    Reach {
        /// Through Apple's or Google's push service. The body is the token, sealed to the push relay, so the storage cannot read it.
        1 Push,
        2 NoPush,
        /// By other devices of the same people, directly.
        3 Peer { peer: PeerId },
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

    fn body(&self) -> BodyLength {
        match self.reach {
            Reach::Push => BodyLength::UpTo(PUSH_TOKEN_MOST as u64),
            Reach::NoPush | Reach::Peer { .. } | Reach::NoPeer => BodyLength::None,
        }
    }
}

impl Answer for PushRegisterAnswer {}
