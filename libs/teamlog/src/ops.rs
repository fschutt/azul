//! The ops of the team log, typed (planning/architecture.md section 5.9 "The team log and the space
//! chains": the table of ops and who may sign; build unit S17, lane W1-S17c1).
//!
//! `Op` is one variant for each row of the table of section 5.9, with the arguments that row needs:
//! `genesis`, `device_add`, `device_remove`, `member_invite`, `member_join`, `member_role`,
//! `member_suspend`, `member_remove`, `member_managed`, `group_create`, `group_member`, `group_move`,
//! `policy_set`, `escrow_set`, `audit_key_set`, `admin_quorum_set`, `escrow_open`, `delegate`,
//! `entitlement` and the `app:<name>/...` ops, which are "stored and served, never interpreted" by the
//! storage layer (`Op::App` carries the app's own bytes and changes no row).
//!
//! The wire form of an entry (azlin-cbor, S5's contract types) is mapped to `RawEntry` by a glue unit;
//! `OpName::from_wire` is the one place the words of the table are read, and a word that is not in it is
//! `UnknownOp` ("unknown wire op -> `Refusal::UnknownOp`"). A person with two members in one account
//! defeats a quorum of distinct people: the authority table counts members, not people (drift row of
//! lane S47a).

use core::fmt;
use std::collections::{BTreeMap, BTreeSet};

use azlin_policy::{AdminQuorum, Policy, PolicyPatch};
use azlin_regbase::{PasskeyId, Place, SealPublic, SignerId, SignerPublic, Way};
use azlin_seams::{
    hash48, ByteCount, DeviceId, Epoch, GroupId, Hash48, KeyId, MemberId, MemberKind, Stamp,
};

use crate::account::AccountRandom;
use crate::carry::CarriedOrder;
use crate::devices::PublicKeys;
use crate::members::AppSpec;
use crate::passkeys::PasskeyKey;
use crate::roles::Role;

/// The longest `app:<name>` an app name may have, in bytes.
///
/// Implements planning/architecture.md section 1.4 rule 4 (everything has a limit, stated up front).
///
/// Caller: `AppName::new`.
pub const APP_NAME_MAX_LEN: usize = 48;

/// The largest `body` of an `app:<name>/...` op: a few hundred bytes are typical (planning/
/// architecture.md section 5.9 "Size"), and the cap keeps one app from filling the log (est.).
///
/// Implements planning/architecture.md section 1.4 rule 4 and section 5.9 (`app:<name>/...`: stored
/// and served).
///
/// Caller: `admit.rs` (`app_op_over_size_cap_refused`).
pub const APP_BODY_MAX: ByteCount = ByteCount::kib(16);

/// The most bytes of the sealed names of an entry (names and mail addresses are short; est.).
///
/// Implements planning/architecture.md section 1.4 rule 4 and section 5.9 (the `sealed` field).
///
/// Caller: `admit.rs`, `sealed.rs` (`seal_names` refuses a longer text).
pub const SEALED_MAX: ByteCount = ByteCount::kib(4);

/// Why a text is no op of the table.
///
/// Implements planning/architecture.md section 5.9 ("unknown wire op -> `Refusal::UnknownOp`").
///
/// Caller: `OpName::from_wire`; `Refusal::UnknownOp` is made from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("not an op of the team log")]
pub struct UnknownOp;

/// Why a text is no app name.
///
/// Implements planning/architecture.md section 5.9 (`app:<name>/...`).
///
/// Caller: `AppName::new`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadAppName;

impl fmt::Display for BadAppName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "an app name is 1 to {APP_NAME_MAX_LEN} lower-case letters, digits, '.', '_' or '-', and starts with a letter or a digit"
        )
    }
}

impl std::error::Error for BadAppName {}

/// The name of an app in `app:<name>/...`: 1 to [`APP_NAME_MAX_LEN`] bytes of lower-case ASCII letters,
/// digits, `.`, `_` and `-`, starting with a letter or a digit. Ordered, so it can sit in a set.
///
/// Implements planning/architecture.md section 5.9 (`app:<name>/...`).
///
/// Caller: `Op::App`, `AppSpec::scopes`, `OpName::from_wire`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AppName(String);

impl AppName {
    /// The app name of this text; `BadAppName` for any other text.
    pub fn new(name: &str) -> Result<AppName, BadAppName> {
        let bytes = name.as_bytes();
        let starts_ok = matches!(bytes.first(), Some(b'a'..=b'z' | b'0'..=b'9'));
        let rest_ok = bytes
            .iter()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'.' | b'_' | b'-'));
        if bytes.is_empty() || bytes.len() > APP_NAME_MAX_LEN || !starts_ok || !rest_ok {
            return Err(BadAppName);
        }
        Ok(AppName(name.to_string()))
    }

    /// The name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AppName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The name of an op: the fixed words of the table of planning/architecture.md section 5.9 and
/// `app` for every `app:<name>/...` op. Ordered and hashable, so it can sit in the set of ops a
/// delegation names.
///
/// Implements planning/architecture.md section 5.9 (the table of ops).
///
/// Caller: `Op::name`, `Delegation::ops`, `Notice::op`, `Refusal`, `authority.rs` (the table).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OpName {
    /// `genesis`: the first entry of the log.
    Genesis,
    /// `device_add`.
    DeviceAdd,
    /// `device_remove`.
    DeviceRemove,
    /// `member_invite`.
    MemberInvite,
    /// `member_join`.
    MemberJoin,
    /// `member_role`.
    MemberRole,
    /// `member_suspend`.
    MemberSuspend,
    /// `member_remove`.
    MemberRemove,
    /// `member_managed`.
    MemberManaged,
    /// `group_create`.
    GroupCreate,
    /// `group_member`.
    GroupMember,
    /// `group_move`.
    GroupMove,
    /// `policy_set`.
    PolicySet,
    /// `escrow_set`.
    EscrowSet,
    /// `audit_key_set`.
    AuditKeySet,
    /// `admin_quorum_set`.
    AdminQuorumSet,
    /// `escrow_open`.
    EscrowOpen,
    /// `delegate`.
    Delegate,
    /// `entitlement`.
    Entitlement,
    /// `app:<name>/...`.
    App,
    /// `group_kind`: sets the kind of a group. It sits next to `group_create`, which has no kind.
    GroupKind,
    /// `group_rename`: the new sealed name of a group.
    GroupRename,
    /// `group_state`: archives or restores a group, and sets the end day of a project.
    GroupState,
    /// `group_role`: the role of a member in a group and the day the membership ends. It sits next to
    /// `group_member`, which adds and removes with the plain role.
    GroupRole,
    /// `device_refuse`: the keys of a device that nobody let in yet never come in.
    DeviceRefuse,
    /// `member_rekey`: the next keys of a person.
    MemberRekey,
    /// `group_rekey`: the next key of a group.
    GroupRekey,
    /// `passkeys_set`: the whole list of the passkeys of a person.
    PasskeysSet,
    /// `recovery_set`: the whole list of the ways back of a person.
    RecoverySet,
    /// `stop`: ends an order that waits.
    Stop,
    /// `account_delete`: the account goes, 14 days later.
    AccountDelete,
    /// `member_resume`: somebody who was suspended comes back.
    MemberResume,
    /// `order_carry`: brings in an order that was signed when the log stood at an earlier place.
    OrderCarry,
    /// `rename`: another name for a person or a device.
    Rename,
}

impl OpName {
    /// Every op, each once, in the order of the authority table.
    pub const ALL: [OpName; 34] = [
        OpName::Genesis,
        OpName::DeviceAdd,
        OpName::DeviceRemove,
        OpName::MemberInvite,
        OpName::MemberJoin,
        OpName::MemberRole,
        OpName::MemberSuspend,
        OpName::MemberRemove,
        OpName::MemberManaged,
        OpName::GroupCreate,
        OpName::GroupMember,
        OpName::GroupMove,
        OpName::PolicySet,
        OpName::EscrowSet,
        OpName::AuditKeySet,
        OpName::AdminQuorumSet,
        OpName::EscrowOpen,
        OpName::Delegate,
        OpName::Entitlement,
        OpName::App,
        OpName::GroupKind,
        OpName::GroupRename,
        OpName::GroupState,
        OpName::GroupRole,
        OpName::DeviceRefuse,
        OpName::MemberRekey,
        OpName::GroupRekey,
        OpName::PasskeysSet,
        OpName::RecoverySet,
        OpName::Stop,
        OpName::AccountDelete,
        OpName::MemberResume,
        OpName::OrderCarry,
        OpName::Rename,
    ];

    /// The word of the op on the wire (`app` for every app op).
    pub const fn as_str(self) -> &'static str {
        match self {
            OpName::Genesis => "genesis",
            OpName::DeviceAdd => "device_add",
            OpName::DeviceRemove => "device_remove",
            OpName::MemberInvite => "member_invite",
            OpName::MemberJoin => "member_join",
            OpName::MemberRole => "member_role",
            OpName::MemberSuspend => "member_suspend",
            OpName::MemberRemove => "member_remove",
            OpName::MemberManaged => "member_managed",
            OpName::GroupCreate => "group_create",
            OpName::GroupMember => "group_member",
            OpName::GroupMove => "group_move",
            OpName::PolicySet => "policy_set",
            OpName::EscrowSet => "escrow_set",
            OpName::AuditKeySet => "audit_key_set",
            OpName::AdminQuorumSet => "admin_quorum_set",
            OpName::EscrowOpen => "escrow_open",
            OpName::Delegate => "delegate",
            OpName::Entitlement => "entitlement",
            OpName::App => "app",
            OpName::GroupKind => "group_kind",
            OpName::GroupRename => "group_rename",
            OpName::GroupState => "group_state",
            OpName::GroupRole => "group_role",
            OpName::DeviceRefuse => "device_refuse",
            OpName::MemberRekey => "member_rekey",
            OpName::GroupRekey => "group_rekey",
            OpName::PasskeysSet => "passkeys_set",
            OpName::RecoverySet => "recovery_set",
            OpName::Stop => "stop",
            OpName::AccountDelete => "account_delete",
            OpName::MemberResume => "member_resume",
            OpName::OrderCarry => "order_carry",
            OpName::Rename => "rename",
        }
    }

    /// The op of a wire word: one of the fixed words, exactly, or `app:<name>/<anything>` with a
    /// valid app name (which is `OpName::App`). Any other text is `UnknownOp`: there is no default op.
    ///
    /// Implements planning/architecture.md section 5.9 ("unknown wire op -> `Refusal::UnknownOp`").
    ///
    /// Caller: the glue that decodes a wire entry (CHAIN-GLUE) before it reads the op's arguments; the
    /// tests.
    pub fn from_wire(text: &str) -> Result<OpName, UnknownOp> {
        if let Some(rest) = text.strip_prefix("app:") {
            let name = match rest.split_once('/') {
                Some((name, _)) => name,
                None => rest,
            };
            return match AppName::new(name) {
                Ok(_) => Ok(OpName::App),
                Err(_) => Err(UnknownOp),
            };
        }
        OpName::ALL
            .into_iter()
            .find(|op| *op != OpName::App && op.as_str() == text)
            .ok_or(UnknownOp)
    }
}

impl fmt::Display for OpName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What a group is for (planning/architecture.md section 5.3 `reg_group.kind`). A group that no
/// `group_kind` entry has named is a department: the v0 groups are departments, and the v0 rules hold
/// for them.
///
/// Implements planning/architecture.md section 5.3 (`reg_group`) and section 5.9 (`group_kind`).
///
/// Caller: `Op::GroupKind`, `Groups::kind_of`, `admit.rs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GroupKind {
    /// A working group: in a department or a team, or on the top level.
    Team,
    /// A department: on the top level or in a department.
    Department,
    /// A project: holds no group, may take guests, may end.
    Project,
    /// Every active member who is not a guest. One for an account, on the top level, with no group in
    /// it.
    Everyone,
}

impl GroupKind {
    /// The word of the kind.
    pub const fn word(self) -> &'static str {
        match self {
            GroupKind::Team => "team",
            GroupKind::Department => "department",
            GroupKind::Project => "project",
            GroupKind::Everyone => "everyone",
        }
    }

    /// Whether a group of this kind may sit directly in a group of kind `parent`. A project and the
    /// everyone group hold no group, and nothing makes a group of kind everyone a child.
    pub const fn fits_in(self, parent: GroupKind) -> bool {
        match (parent, self) {
            (GroupKind::Everyone | GroupKind::Project, _) | (_, GroupKind::Everyone) => false,
            (GroupKind::Department, _) => true,
            (GroupKind::Team, GroupKind::Department) => false,
            (GroupKind::Team, _) => true,
        }
    }
}

/// Whether a group takes new members (planning/architecture.md section 5.3 `reg_group.state`).
///
/// Implements planning/architecture.md section 5.3 (`reg_group`) and section 5.9 (`group_state`).
///
/// Caller: `Op::GroupState`, `Groups::state_of`, `admit.rs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GroupState {
    /// Takes members.
    Active,
    /// Takes no new member, keeps its keys, can be restored.
    Archived,
}

impl GroupState {
    /// The word of the state.
    pub const fn word(self) -> &'static str {
        match self {
            GroupState::Active => "active",
            GroupState::Archived => "archived",
        }
    }
}

/// The role of a member in one group (planning/architecture.md section 5.3
/// `reg_group_member.role`). It is not the account role. The order is the order of power.
///
/// Implements planning/architecture.md section 5.3 (`reg_group_member`) and section 5.9
/// (`group_role`).
///
/// Caller: `Op::GroupRole`, `Groups::role_in`, `admit.rs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GroupRole {
    /// Is in the group.
    Member,
    /// Also adds and removes people and makes groups inside.
    Admin,
    /// Also names admins and owners, archives and deletes.
    Owner,
}

impl GroupRole {
    /// The word of the role.
    pub const fn word(self) -> &'static str {
        match self {
            GroupRole::Member => "member",
            GroupRole::Admin => "admin",
            GroupRole::Owner => "owner",
        }
    }

    /// Whether the role acts on the group and every group below it.
    pub const fn administers(self) -> bool {
        !matches!(self, GroupRole::Member)
    }
}

/// The scope of a `policy_set`: the account's own policy, or the patch of one group (planning/
/// architecture.md section 7.2: "Policies sit on the account or a group").
///
/// Implements planning/architecture.md section 5.9 (`policy_set`) and section 7.2.
///
/// Caller: `Op::PolicySet`, `admit.rs`, `apply.rs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PolicyScope {
    /// The account's policy.
    Account,
    /// The patch of this group's policy: what the group sets on top of what it inherits.
    Group(GroupId),
}

/// Why an `escrow_open` is asked (planning/architecture.md section 7.5: "a leaver's handover, a legal
/// request"). A closed set of words: a text that somebody types would be read by every server.
///
/// Implements planning/architecture.md section 7.5 ("an `escrow_open` entry with a reason").
///
/// Caller: `Op::EscrowOpen`, `PendingOpen::reason`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EscrowReason {
    /// A leaver's handover.
    LeaverHandover,
    /// A legal request.
    LegalRequest,
    /// Any other reason. The admin tells the person himself which one; the log has no room for it.
    Other,
}

impl EscrowReason {
    /// The word of the reason.
    pub const fn word(self) -> &'static str {
        match self {
            EscrowReason::LeaverHandover => "leaver_handover",
            EscrowReason::LegalRequest => "legal_request",
            EscrowReason::Other => "other",
        }
    }
}

/// The `state` of an entitlement (COMMON-W1R R10: the words are `Active | Lapsed`).
///
/// Implements planning/architecture.md section 5.3 (`reg_account.entitlement`).
///
/// Caller: `Op::Entitlement`, `EntitlementFacts::state`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EntitlementState {
    /// The account's plan is paid.
    Active,
    /// The plan lapsed.
    Lapsed,
}

impl EntitlementState {
    /// The word of the state.
    pub const fn word(self) -> &'static str {
        match self {
            EntitlementState::Active => "active",
            EntitlementState::Lapsed => "lapsed",
        }
    }
}

/// The version of an entitlement: monotone per account, the higher wins (COMMON-W1R R10).
///
/// Implements planning/architecture.md section 5.3 (`reg_account.entitlement`: "the latest
/// entitlement, signed by the payments key").
///
/// Caller: `Op::Entitlement`, `EntitlementFacts::version`, `admit.rs` (a version that is not newer is
/// refused).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntitlementVersion(pub u64);

/// The secret of an invitation, as it travels in a `member_join` entry. The invitation's secret is
/// SPENT by the entry that carries it: the entry is logged and public, so the value is no secret any
/// more (planning/architecture.md section 5.11). `Debug` prints no byte, so a log line never shows one
/// before the join.
///
/// Implements planning/architecture.md section 5.11 ("a `member_invite` entry carries the hash of a
/// secret").
///
/// Caller: `Op::MemberJoin`, `invite::invite_hash`.
#[derive(Clone, PartialEq, Eq)]
pub struct InviteSecret(pub [u8; 32]);

impl fmt::Debug for InviteSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("InviteSecret(***)")
    }
}

/// Who or what gets another name.
///
/// Implements planning/architecture.md section 5.9 (`rename`).
///
/// Caller: `Op::Rename`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NameOf {
    /// A person or an app. Example: Anna Huber marries and is Anna Maier now.
    Member {
        /// The member.
        member: MemberId,
    },
    /// A device. Example: "Laptop 2" becomes "Laptop in the office".
    Device {
        /// The device.
        device: DeviceId,
    },
}

/// Which devices a `device_remove` takes out.
///
/// Implements planning/architecture.md section 7.5 (a stolen phone).
///
/// Caller: `Op::DeviceRemove`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Which {
    /// This one.
    One {
        /// The device.
        device: DeviceId,
    },
    /// Every device of the person but this one. Example: Anna's phone is stolen, and she presses "lock
    /// everything else" on her laptop. A phone that a thief lets in a second before is taken out with it.
    AllBut {
        /// The person.
        member: MemberId,
        /// The device that stays.
        device: DeviceId,
    },
    /// Every device of the person. Example: Anna types the code from her paper into a borrowed computer.
    All {
        /// The person.
        member: MemberId,
    },
}

/// What a device that is taken out does with the files that lie on it.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `Op::DeviceRemove`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Wipe {
    /// They stay.
    Keep,
    /// It deletes them. The device does so only when it reads this in the signed entry.
    Erase,
}

/// The next keys of a person, and their number.
///
/// Implements planning/architecture.md section 5.6 (key rotation).
///
/// Caller: `Op::MemberRekey`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NextMemberKeys {
    /// One more than the number of the keys before. The keys of `genesis` and of `member_join` are the first.
    pub epoch: Epoch,
    /// The keys.
    pub keys: PublicKeys,
}

/// The next key of a group, and its number.
///
/// Implements planning/architecture.md section 5.6 (key rotation).
///
/// Caller: `Op::GroupRekey`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NextGroupKey {
    /// One more than the number of the key before; the first key of a group has the first number.
    pub epoch: Epoch,
    /// The key that others seal to.
    pub public: SealPublic,
}

/// The two public keys of one way back.
///
/// Example: from the code on Anna's paper come a key that signs and a key that opens. The log holds the public
/// halves, so every device can check an entry that the paper signed.
///
/// Implements planning/architecture.md section 5.5 and section 7.5 (recovery).
///
/// Caller: `Op::RecoverySet`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WayKeys {
    /// Checks what the way signs.
    pub sign: SignerPublic,
    /// What the keys of the person are sealed to.
    pub seal: SealPublic,
}

/// The most passkeys of one person.
///
/// Implements planning/architecture.md section 1.4 rule 4 (everything has a limit, stated up front).
///
/// Caller: `codec.rs` (a longer list is unreadable), `admit.rs`.
pub const MOST_PASSKEYS: usize = 16;

/// The most ways back of one person: the paper and the contacts.
///
/// Implements planning/architecture.md section 1.4 rule 4.
///
/// Caller: `codec.rs`, `admit.rs`.
pub const MOST_WAYS: usize = 2;

/// The domain of [`note_hash`].
///
/// Implements planning/architecture.md section 2.5.
pub const NOTE_DOMAIN: &str = "azlin-device-note-v1";

/// The hash that a `device_add` entry has for the sealed note that travels beside it.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: the device that lets another one in, the new device, the node.
pub fn note_hash(sealed: &[u8]) -> Hash48 {
    hash48(NOTE_DOMAIN, &[sealed])
}

/// The domain of [`names_hash`].
///
/// Implements planning/architecture.md section 2.5.
pub const NAMES_DOMAIN: &str = "azlin-team-names-v1";

/// The hash that an entry has for the sealed names that travel beside it.
///
/// Example without it: everybody who ever was in the company has the key of the names. A former colleague and a
/// hacked server together could write "Anna" beside the number of Mallory, and Bob would share a folder with her.
///
/// Implements planning/architecture.md section 5.9 (`sealed`).
///
/// Caller: the device that makes an entry with a name in it, `verify_signatures`.
pub fn names_hash(sealed: &[u8]) -> Hash48 {
    hash48(NAMES_DOMAIN, &[sealed])
}

/// What the names of an entry are about. It is bound into the seal, so the name of one group opens for no other.
///
/// Implements planning/architecture.md section 5.9 (`sealed`).
///
/// Caller: [`Op::names_about`], [`crate::seal_names`], [`crate::open_names`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum About {
    /// A person or an app.
    Member(MemberId),
    /// A device.
    Device(DeviceId),
    /// A group.
    Group(GroupId),
}

/// The names of an entry, as one copy of the log has them.
///
/// Implements planning/architecture.md section 5.9 (`sealed`).
///
/// Caller: `Device::label`, `Group::name`, `Waiting::names`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Names {
    /// What the entry signs: the [`names_hash`] of the sealed names. The root over the state covers it.
    pub hash: Hash48,
    /// The sealed names. `None`: the server that gave the entry did not give them. Then another one is asked, and
    /// until it answers the app shows the number.
    pub sealed: Option<Vec<u8>>,
}

impl Names {
    /// These sealed names with their hash.
    ///
    /// Implements planning/architecture.md section 5.9 (`sealed`).
    ///
    /// Caller: the tests, whoever makes rows by hand.
    pub fn of(sealed: Vec<u8>) -> Names {
        Names {
            hash: names_hash(&sealed),
            sealed: Some(sealed),
        }
    }

    /// The sealed names, when they are here.
    ///
    /// Implements planning/architecture.md section 5.9 (`sealed`).
    ///
    /// Caller: the registry glue (the rows of groups and devices).
    pub fn sealed(&self) -> Option<&[u8]> {
        self.sealed.as_deref()
    }
}

/// One op of the team log with its arguments (planning/architecture.md section 5.9, the table of
/// ops). Which signer may make which op, and under what conditions, is `authority.rs` and
/// `admit.rs`; what an op does to the state is `apply.rs`.
///
/// Implements planning/architecture.md section 5.9.
///
/// Caller: `RawEntry::op`, `Admitted`, `apply.rs`, `admit.rs`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    /// `genesis`: the account's first entry. It makes the first owner (`owner`) and the owner's first
    /// device, and pins the genesis hash.
    Genesis {
        /// The first owner's member id.
        owner: MemberId,
        /// The first owner device's id.
        device: DeviceId,
        /// The first owner's member keys.
        member_keys: PublicKeys,
        /// The first owner device's keys: the entry is signed with its `sign` key.
        device_keys: PublicKeys,
        /// 16 random bytes. The number of the account is the hash over them and over the key of the device
        /// ([`crate::account::account_number`]), so nobody else can send the first entry of this account.
        random: AccountRandom,
        /// All rules of the account, by value. The table of the usual values is part of the program and
        /// changes with it, so two servers that read one log at different times could not agree about it.
        policy: Policy,
        /// The id of the key of the names in this log. An account has one such key for life. Without the id a
        /// stolen phone could be the first to seal a false key to a newcomer, and nobody could say which of the two
        /// is right.
        names_key: KeyId,
    },
    /// `device_add`: a new device for `member`. The member's own device approves at once; admins
    /// approve by quorum and the device starts in its hold.
    DeviceAdd {
        /// The member the device is for.
        member: MemberId,
        /// The new device's id.
        device: DeviceId,
        /// The new device's keys.
        keys: PublicKeys,
        /// The hash of the note that travels beside the entry ([`note_hash`]): what the new device has to
        /// know to notice an older state of the storage.
        note: Option<Hash48>,
    },
    /// `device_remove`: takes out one or several devices of one person. It counts at once.
    DeviceRemove {
        /// Which.
        which: Which,
        /// Whether they delete their files.
        wipe: Wipe,
    },
    /// `member_invite`: makes an Invited member with a role of member or guest.
    MemberInvite {
        /// The pseudonymous id the inviter chose.
        member: MemberId,
        /// A person or an app.
        kind: MemberKind,
        /// The role: member or guest.
        role: Role,
        /// The hash of the invite secret (`invite::invite_hash`).
        invite_hash: Hash48,
        /// The groups the member starts in.
        groups: BTreeSet<GroupId>,
        /// The app columns: `Some` exactly for a member of kind `App`.
        app: Option<AppSpec>,
    },
    /// `member_join`: the invitee's new device joins with the invite secret; the inviter's device
    /// confirms the fingerprint phrase by cosigning (planning/architecture.md section 5.11).
    MemberJoin {
        /// The invited member.
        member: MemberId,
        /// The joiner's first device.
        device: DeviceId,
        /// The member's keys.
        member_keys: PublicKeys,
        /// The device's keys: the entry is signed with its `sign` key.
        device_keys: PublicKeys,
        /// The preimage of the invite hash.
        secret: InviteSecret,
    },
    /// `member_role`: sets the role (and the `admin_scope` of a group admin or a helpdesk member).
    MemberRole {
        /// The subject.
        member: MemberId,
        /// The new role.
        role: Role,
        /// The scope group: `Some` exactly for a group admin or a helpdesk member.
        admin_scope: Option<GroupId>,
    },
    /// `member_suspend`.
    MemberSuspend {
        /// The subject.
        member: MemberId,
    },
    /// `member_remove`.
    MemberRemove {
        /// The subject.
        member: MemberId,
    },
    /// `member_managed`: makes a member managed (escrow-recoverable) or private.
    MemberManaged {
        /// The subject.
        member: MemberId,
        /// The new value.
        managed: bool,
    },
    /// `group_create`: a new group under `parent` (or a new top-level group).
    GroupCreate {
        /// The new group's id.
        group: GroupId,
        /// The parent; `None` for a top-level group.
        parent: Option<GroupId>,
    },
    /// `group_member`: adds a member to a group, or takes it out.
    GroupMember {
        /// The group.
        group: GroupId,
        /// The member.
        member: MemberId,
        /// `true` adds, `false` removes.
        present: bool,
    },
    /// `group_move`: moves a group (and its subtree) under another parent.
    GroupMove {
        /// The group to move.
        group: GroupId,
        /// The new parent.
        new_parent: GroupId,
    },
    /// `policy_set`: a patch of the account's policy, or of one group's.
    PolicySet {
        /// The account or one group.
        scope: PolicyScope,
        /// What the entry sets.
        patch: PolicyPatch,
    },
    /// `escrow_set`: the escrow public key and the set of holders.
    EscrowSet {
        /// The team's escrow public key.
        escrow_pub: SealPublic,
        /// The members who hold shares of the escrow key.
        holders: BTreeSet<MemberId>,
    },
    /// `audit_key_set`: the team's audit public key.
    AuditKeySet {
        /// The audit public key.
        audit_pub: SealPublic,
    },
    /// `admin_quorum_set`: the number of different people the guarded changes need.
    AdminQuorumSet {
        /// The new quorum.
        quorum: AdminQuorum,
    },
    /// `escrow_open`: a request to open a member's escrow, signed by a quorum of admins.
    EscrowOpen {
        /// The member whose data is opened.
        member: MemberId,
        /// Why.
        reason: EscrowReason,
    },
    /// `delegate`: names a key and the exact ops it may sign; an empty set revokes the key's
    /// delegation.
    Delegate {
        /// The delegate key.
        key: SignerPublic,
        /// The ops the key may sign.
        ops: BTreeSet<OpName>,
        /// The leader's stamp from which the delegation is over; `None`: it does not expire.
        expires: Option<Stamp>,
    },
    /// `entitlement`: the payments service's entitlement, replayed into the log.
    Entitlement {
        /// The version: the higher wins.
        version: EntitlementVersion,
        /// Active or lapsed.
        state: EntitlementState,
        /// The quota the plan gives.
        quota: ByteCount,
        /// The seats the plan gives.
        seats: u32,
    },
    /// `app:<name>/...`: stored and served, never interpreted.
    App {
        /// The app.
        name: AppName,
        /// The app's own bytes.
        body: Vec<u8>,
    },
    /// `group_kind`: team, department, project or everyone. A group that has no such entry is a
    /// department.
    GroupKind {
        /// The group.
        group: GroupId,
        /// The kind.
        kind: GroupKind,
    },
    /// `group_rename`: the entry signs the hash of the new name.
    GroupRename {
        /// The group.
        group: GroupId,
    },
    /// `group_state`: archives or restores a group. `ends` is the first day on which a project is over: from
    /// this stamp of the leader on, only its owner is still in it. `None` for no end.
    ///
    /// The entry always says the whole. Whoever only archives a project that has an end day names the day
    /// once more: `None` takes it away, and after that everybody is in the project again.
    GroupState {
        /// The group.
        group: GroupId,
        /// The new state.
        state: GroupState,
        /// The end of a project; only for a group of kind project.
        ends: Option<Stamp>,
    },
    /// `group_role`: the role of a member of the group, and the stamp from which the membership is over
    /// (`None`: no end).
    GroupRole {
        /// The group.
        group: GroupId,
        /// The member, who is a direct member of the group.
        member: MemberId,
        /// The role in this group.
        role: GroupRole,
        /// The end of the membership.
        ends: Option<Stamp>,
    },
    /// `device_refuse`: a device asked to be let in, and somebody says no. The same keys cannot be let in later
    /// by somebody who did not see the notice, unless he stands higher than the one who said no.
    DeviceRefuse {
        /// The id that the device gave itself.
        device: DeviceId,
        /// The key that it showed.
        key: SignerId,
    },
    /// `member_rekey`: the next keys of a person. Only a device of that person makes them.
    MemberRekey {
        /// The person.
        member: MemberId,
        /// The keys.
        keys: NextMemberKeys,
    },
    /// `group_rekey`: the next key of a group.
    GroupRekey {
        /// The group.
        group: GroupId,
        /// The key.
        keys: NextGroupKey,
    },
    /// `passkeys_set`: all passkeys of a person. A passkey that does not stand here is not the person's word.
    PasskeysSet {
        /// The person.
        member: MemberId,
        /// The list, at most [`MOST_PASSKEYS`].
        passkeys: BTreeMap<PasskeyId, PasskeyKey>,
    },
    /// `recovery_set`: all ways back of a person. It takes the place of the set before as a whole.
    RecoverySet {
        /// The person.
        member: MemberId,
        /// One more than the number of the set before; the first set has the first number.
        number: Epoch,
        /// One or two ways.
        ways: BTreeMap<Way, WayKeys>,
    },
    /// `stop`: ends an entry that waits, before it counts.
    Stop {
        /// The place of that entry.
        entry: Place,
    },
    /// `account_delete`: everything of the account is erased 14 days later, unless somebody stops it.
    AccountDelete,
    /// `member_resume`: takes back a suspension. His devices that were in at that moment count again. What they
    /// signed while he was suspended never counts.
    ///
    /// Example: the helpdesk suspends Bob instead of Rob. An admin takes it back, and Bob opens his files with the
    /// same laptop as before.
    MemberResume {
        /// The subject.
        member: MemberId,
    },
    /// `order_carry`: an order that several people have signed goes in, although others have written into the log meanwhile.
    /// The device of one of them signs this entry, and beside it stand the signatures and the passkeys of all of them, over
    /// the order. What it does is what the order in it does ([`Op::order_in_it`]).
    ///
    /// Example: Anna sends Bob an order at ten, he signs it at noon, and at eleven a trainee was invited.
    OrderCarry {
        /// The signed bytes of the order.
        order: CarriedOrder,
    },
    /// `rename`: a person or a device gets another name. The new name is sealed and stands beside the entry, as in every
    /// other one with a name.
    ///
    /// A member does not change his own name. Example: Mallory calls himself "Anna Huber", and Bob shares a folder with the
    /// wrong one. So whoever may change the role of a member also says what he is called. A person names her own devices, and
    /// nobody else does.
    Rename {
        /// Who gets the name.
        who: NameOf,
    },
}

impl Op {
    /// The order that this one brings in, when it is an `order_carry`. Every other one is the order itself.
    ///
    /// Whoever shows an entry or sends a notice about it asks for this. [`RawEntry::order_in_it`](crate::RawEntry::order_in_it)
    /// says also who signed it first.
    ///
    /// Implements planning/architecture.md section 5.9 (`order_carry`).
    ///
    /// Caller: whoever shows an entry, sends a notice about it, or asks what an entry does.
    pub fn order_in_it(&self) -> &Op {
        match self {
            Op::OrderCarry { order } => &order.says().op,
            op => op,
        }
    }

    /// Who or what the names beside this order are about; `None`: the order names nobody, and an entry with one
    /// signs no names.
    ///
    /// Example: Anna invites Bob, and "Bob Schmidt" is sealed beside the entry for the number that he gets. Whoever
    /// takes him out later names the number alone.
    ///
    /// Implements planning/architecture.md section 5.9 (`sealed`).
    ///
    /// Caller: `admit`, the device that seals or opens the names of an entry.
    pub fn names_about(&self) -> Option<About> {
        match self {
            Op::Genesis { owner, .. } => Some(About::Member(*owner)),
            Op::MemberInvite { member, .. } => Some(About::Member(*member)),
            Op::MemberJoin { device, .. } | Op::DeviceAdd { device, .. } => {
                Some(About::Device(*device))
            }
            Op::GroupCreate { group, .. } | Op::GroupRename { group } => Some(About::Group(*group)),
            Op::Rename { who } => Some(match who {
                NameOf::Member { member } => About::Member(*member),
                NameOf::Device { device } => About::Device(*device),
            }),
            Op::OrderCarry { order } => order.says().op.names_about(),
            Op::DeviceRemove { .. }
            | Op::MemberRole { .. }
            | Op::MemberSuspend { .. }
            | Op::MemberResume { .. }
            | Op::MemberRemove { .. }
            | Op::MemberManaged { .. }
            | Op::GroupMember { .. }
            | Op::GroupMove { .. }
            | Op::PolicySet { .. }
            | Op::EscrowSet { .. }
            | Op::AuditKeySet { .. }
            | Op::AdminQuorumSet { .. }
            | Op::EscrowOpen { .. }
            | Op::Delegate { .. }
            | Op::Entitlement { .. }
            | Op::App { .. }
            | Op::GroupKind { .. }
            | Op::GroupState { .. }
            | Op::GroupRole { .. }
            | Op::DeviceRefuse { .. }
            | Op::MemberRekey { .. }
            | Op::GroupRekey { .. }
            | Op::PasskeysSet { .. }
            | Op::RecoverySet { .. }
            | Op::Stop { .. }
            | Op::AccountDelete => None,
        }
    }

    /// The name of the op.
    ///
    /// Implements planning/architecture.md section 5.9 (the table of ops).
    ///
    /// Caller: `Notice::op` (`apply.rs`), `admit.rs`, `authority.rs`.
    pub fn name(&self) -> OpName {
        match self {
            Op::Genesis { .. } => OpName::Genesis,
            Op::DeviceAdd { .. } => OpName::DeviceAdd,
            Op::DeviceRemove { .. } => OpName::DeviceRemove,
            Op::MemberInvite { .. } => OpName::MemberInvite,
            Op::MemberJoin { .. } => OpName::MemberJoin,
            Op::MemberRole { .. } => OpName::MemberRole,
            Op::MemberSuspend { .. } => OpName::MemberSuspend,
            Op::MemberRemove { .. } => OpName::MemberRemove,
            Op::MemberManaged { .. } => OpName::MemberManaged,
            Op::GroupCreate { .. } => OpName::GroupCreate,
            Op::GroupMember { .. } => OpName::GroupMember,
            Op::GroupMove { .. } => OpName::GroupMove,
            Op::PolicySet { .. } => OpName::PolicySet,
            Op::EscrowSet { .. } => OpName::EscrowSet,
            Op::AuditKeySet { .. } => OpName::AuditKeySet,
            Op::AdminQuorumSet { .. } => OpName::AdminQuorumSet,
            Op::EscrowOpen { .. } => OpName::EscrowOpen,
            Op::Delegate { .. } => OpName::Delegate,
            Op::Entitlement { .. } => OpName::Entitlement,
            Op::App { .. } => OpName::App,
            Op::GroupKind { .. } => OpName::GroupKind,
            Op::GroupRename { .. } => OpName::GroupRename,
            Op::GroupState { .. } => OpName::GroupState,
            Op::GroupRole { .. } => OpName::GroupRole,
            Op::DeviceRefuse { .. } => OpName::DeviceRefuse,
            Op::MemberRekey { .. } => OpName::MemberRekey,
            Op::GroupRekey { .. } => OpName::GroupRekey,
            Op::PasskeysSet { .. } => OpName::PasskeysSet,
            Op::RecoverySet { .. } => OpName::RecoverySet,
            Op::Stop { .. } => OpName::Stop,
            Op::AccountDelete => OpName::AccountDelete,
            Op::MemberResume { .. } => OpName::MemberResume,
            Op::OrderCarry { .. } => OpName::OrderCarry,
            Op::Rename { .. } => OpName::Rename,
        }
    }
}
