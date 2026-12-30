//! Devices of the team log: the keys, the state and the hold of a device (planning/architecture.md
//! section 5.3 `reg_device`, section 7.5 "Notice and hold"; build unit S17, lane W1-S17c1).
//!
//! A device is a row of the registry that the team log creates (`genesis`, `member_join`,
//! `device_add`) and revokes (`device_remove`, `member_remove`). Its `state` is `pending (in its
//! hold)`, `active` or `revoked`: a device added without the person's own device starts `Pending` and
//! its hold ends at `hold_until`, a time the metadata group computes from the leader's stamp and the
//! way in which it came (`order.rs`, [`DeviceState::Pending`]). No entry says that a hold is over, so
//! whether a device may sign is a function of its state AND of the leader's stamp:
//! [`DeviceState::is_active_at`].

use azlin_regbase::{BoundError, SignerId, SignerPublic, StrongColumns, Way};
use azlin_seams::{ChainSeq, DeviceId, MemberId, Stamp};

use crate::order::Standing;

/// The public keys of a member or a device: the bundle that things are sealed to and the bundle that
/// checks its signatures, both of suite 3. An entry is signed with both algorithms of the suite, and one
/// signature alone is refused.
///
/// Implements planning/architecture.md section 5.3 (`reg_member` and `reg_device`: `kem_pub`,
/// `sig_pub`).
///
/// Caller: `Op::Genesis`, `Op::DeviceAdd`, `Op::MemberJoin`, `Op::MemberRekey` (the keys the entry
/// registers), `Device`, `Member` (the rows).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicKeys {
    columns: StrongColumns,
    signer: SignerPublic,
}

impl PublicKeys {
    /// The keys with these two bundles.
    ///
    /// # Errors
    ///
    /// [`BoundError::UnknownSuite`]: nobody may sign under the suite of these bundles any more.
    ///
    /// Caller: the codec of the entries, the device that makes its keys.
    pub fn from_columns(columns: StrongColumns) -> Result<PublicKeys, BoundError> {
        let signer = columns.signer()?;
        Ok(PublicKeys { columns, signer })
    }

    /// Both bundles with their suite, as a row holds them.
    pub fn columns(&self) -> &StrongColumns {
        &self.columns
    }

    /// The key that checks the signatures.
    pub fn signer(&self) -> &SignerPublic {
        &self.signer
    }

    /// The name of the key that signs.
    pub fn signer_id(&self) -> SignerId {
        self.signer.id()
    }

    /// Whether something that is sealed to one of the two can be opened with the other.
    pub(crate) fn has_the_same_seal_key(&self, other: &PublicKeys) -> bool {
        self.columns.kem_pub() == other.columns.kem_pub()
    }
}

/// The state of a device: in its hold, active, or revoked (planning/architecture.md section 5.3
/// `reg_device.state`: "pending (in its hold), active, revoked").
///
/// Implements planning/architecture.md section 5.3 and section 7.5 (the enrollment hold).
///
/// Caller: `Device`, `apply.rs` (the transitions), `admit.rs` (a pending device signs nothing).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DeviceState {
    /// In its enrollment hold until `hold_until` (the leader's stamp): the device signs nothing and
    /// the group withholds every wrap for it until then (planning/architecture.md section 7.5).
    Pending {
        /// The exact time the hold ends.
        hold_until: Stamp,
    },
    /// An enrolled device.
    Active,
    /// A removed device: it signs nothing, for ever.
    Revoked,
}

impl DeviceState {
    /// Whether a device in this state may sign at the leader's stamp `now`: an `Active` one, and a
    /// `Pending` one whose hold has ended (`now` is at or after `hold_until`). A `Revoked` one never.
    ///
    /// Implements planning/architecture.md section 7.5 ("The group withholds the wrap until
    /// `hold_until`") and the authority table v0 ("a Pending device, one in its hold, signs nothing").
    ///
    /// Caller: `TeamState::device_is_active_at`, `admit.rs` (the signer and the cosigners).
    pub fn is_active_at(&self, now: Stamp) -> bool {
        match *self {
            DeviceState::Active => true,
            DeviceState::Pending { hold_until } => now >= hold_until,
            DeviceState::Revoked => false,
        }
    }

    /// The word of the state in the registry's column: `pending`, `active` or `revoked`.
    ///
    /// Implements planning/architecture.md section 5.3 (`reg_device.state`).
    ///
    /// Caller: the registry glue (TEAMLOG-APPLY); the tests.
    pub const fn word(&self) -> &'static str {
        match self {
            DeviceState::Pending { .. } => "pending",
            DeviceState::Active => "active",
            DeviceState::Revoked => "revoked",
        }
    }
}

/// How a device was enrolled (planning/architecture.md section 5.3 `reg_device.enrolled_by`: "own
/// device, quorum, recovery code"), plus the two ways a FIRST device comes into being.
///
/// Implements planning/architecture.md section 5.3 and section 7.5 (the paths of a new device).
///
/// Caller: `Device`, `apply.rs`, the registry glue (maps `Genesis` and `Invite` to the paths that
/// need no hold).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EnrolledBy {
    /// The account's first device, made by the `genesis` entry.
    Genesis,
    /// The first device of a member who joined by an invitation (`member_join`).
    Invite,
    /// Another device of the same member let it in.
    OwnDevice,
    /// Somebody who stands above the member let it in: a second owner, or as many admins as the rule
    /// asks for.
    Quorum,
    /// The member came back with this way: the code on the paper, or two contacts.
    Recovery(Way),
}

impl EnrolledBy {
    /// Where those stand who let the device in. It matters while the device waits.
    ///
    /// Implements planning/architecture.md section 7.5.
    ///
    /// Caller: `TeamState::devices_hit_by`.
    pub const fn standing(self) -> Standing {
        match self {
            // These never wait.
            EnrolledBy::Genesis | EnrolledBy::Invite => Standing::OneDevice,
            // With a passkey it would not wait.
            EnrolledBy::OwnDevice | EnrolledBy::Quorum => Standing::NobodySeen,
            EnrolledBy::Recovery(way) => Standing::of_way(way),
        }
    }

    /// The word of the path.
    ///
    /// Implements planning/architecture.md section 5.3 (`reg_device.enrolled_by`).
    ///
    /// Caller: the registry glue (TEAMLOG-APPLY); the tests.
    pub const fn word(self) -> &'static str {
        match self {
            EnrolledBy::Genesis => "genesis",
            EnrolledBy::Invite => "invite",
            EnrolledBy::OwnDevice => "own_device",
            EnrolledBy::Quorum => "quorum",
            EnrolledBy::Recovery(Way::Code) => "code",
            EnrolledBy::Recovery(Way::Contacts) => "contacts",
        }
    }
}

/// One device of the account, as the team log defines it: the columns of `reg_device` that the log
/// writes. The columns the log does not write (`push_sealed`, `p2p_id`, `wipe_requested_at`,
/// `last_seen`, the evidence kind) belong to the registry's own commands.
///
/// Implements planning/architecture.md section 5.3 (`reg_device`: `device_id`, `account_id`,
/// `member_id`, the keys, `state`, `enrolled_by`, `hold_until`, `label_sealed`).
///
/// Caller: `TeamState::devices`, `RegistryDelta::Device`, `admit.rs` (the signer's device).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    /// The id of the device.
    pub id: DeviceId,
    /// The member the device belongs to.
    pub member: MemberId,
    /// The device's keys.
    pub keys: PublicKeys,
    /// Pending (in its hold), active or revoked.
    pub state: DeviceState,
    /// How the device was enrolled.
    pub enrolled_by: EnrolledBy,
    /// The device's name, sealed to the member (`label_sealed`): the `sealed` field of the entry that
    /// added the device.
    pub label_sealed: Option<Vec<u8>>,
    /// The leader's stamp of the entry that added the device.
    pub added_at: Stamp,
    /// The leader's stamp of the entry that revoked the device.
    pub revoked_at: Option<Stamp>,
    /// When the wait of the device ended or ends; `None` for one that had none. It stays when the device is
    /// taken out: what a device signed that was taken out before that time never counts.
    pub hold: Option<Stamp>,
    /// The first place of the log at which the device is out: the place of the entry, or for an order that
    /// waited the place after the newest entry of that moment.
    pub out_from: Option<ChainSeq>,
    /// The position of the newest entry that touched the device.
    pub log_seq: ChainSeq,
}
