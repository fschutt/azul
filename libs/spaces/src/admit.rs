//! `admit`: THE PERMISSION CHECK of a space chain (planning/architecture.md section 5.9 "Space chains ...
//! signed by its managers", section 5.4 "Spaces", section 5.5 "Epochs must be authorized", section 5.10
//! `external_sharing`, section 6.5 "Members create conversations by policy", section 7.6 "the key agent
//! rotates forward"; section 12 E1 "no entry is accepted unless its signer may sign it"; build unit S16,
//! lane W1-S16b).
//!
//! `admit(state, proposal, who, account, now)` says whether an entry may extend a space's chain. It is a
//! pure function of the state, the proposal (an entry whose signatures hold), the facts about the signer
//! (built by the glue from the team log), the account's view and the leader's stamp `now` (section 2.4):
//! it changes nothing, reads no clock and draws no entropy. The metadata group runs it before it
//! proposes an entry to Raft and again when it applies; every device runs it on every entry it verifies.
//!
//! THE ORDER OF THE CHECKS (the first that fails is the reason):
//!
//! 1. the account view is the space's account (`WrongAccount`); the space is not archived (`Archived`);
//! 2. the chain: the space, the position, `prev`, the leader's stamp, the restore epoch, a fork, and
//!    "the first entry is the `space_create` and nothing but the first entry is" (`Chain`);
//! 3. the place of the team log that the entry names is there (`TeamLogNotRead`, `AnotherTeamLog`). It
//!    comes before the signer: whoever has not read as far as the author cannot say who he is;
//! 4. the signer: the facts are about the signing device, the device is active, its member is active
//!    (`FactsOfAnotherDevice`, `SignerNotActive`, `MemberNotActive`);
//! 5. the entries that wait and whose time has come: they count now, or they never will (`waits.rs`). All that
//!    follows is asked of the state after them;
//! 6. the op, in this order: the app gate (`AppMayOnlyRekey`), the authority (`NotAManager`,
//!    `QuorumShort`, the creation rules), the arguments (the grantee, the cap, the payer, the limits) and
//!    the conditions of the state (`NoSuchGrant`, `LastManager`, `ManagesTooShortly`, `EpochNotNext`,
//!    `KeyIdReused`, `EntryBeforeTheLastKey`, `RequestHasEnded`, `DoesNotWait` ...);
//! 7. when the entry gives a right: nobody who gets one was taken out after the place that it names
//!    (`TakenOutAfterThePlace`, `TeamLogLost`), and the place that a grant names in the log of a guest's
//!    account is there (`GuestLogNotRead`; see `places.rs`);
//! 8. whether a person has to say yes, and whether the entry has to wait (`NeedsAPasskey`,
//!    `PasskeysNotKnown`; the table is in `authority.rs`).
//!
//! WHO MAY SIGN WHAT (the v0 table of the brief, its drift item 1; drift row X-DELTA-W1S16B-1):
//!
//! | op | who |
//! |---|---|
//! | `space_create` | the creation rules: an owner for `root` (only while the account has none), an admin for `system_audit` (only when `audit_level` is not `none`), a member for its own `private_member` space (that the account is a family says the node), an admin or (where the account's policy lets members) a member for every other kind; never an app, a guest or an external member |
//! | `space_grant` | a manager (directly, through a group, or as an external manager); an account owner or admin who is not a manager only to add a MANAGER to an ORPHANED space (nobody of this account manages it), with the admin quorum |
//! | `space_revoke` | a manager; the grantee itself (leaving); an account owner or admin |
//! | `space_rekey` | a manager (an app principal included: the key agent, section 7.6); nobody else, an admin included |
//! | `space_history`, `keep_set`, `request_set`, `request_end`, `log_end_add` | a manager |
//! | `stop` | a manager; whoever signed the waiting entry, with any device; an account owner or admin |
//!
//! **A new manager takes the role from nobody who had it before him**, for seven days (`ManagesTooShortly`).
//! Example: a program on Anna's computer makes Mallory a manager, and a second later Mallory takes Anna out.
//! That does not work, so Anna can still take Mallory out.
//!
//! Nobody removes the last manager. An app principal signs a rekey and its own leaving, nothing else. A
//! suspended or removed member, and a device that is not active, sign nothing.

use std::iter;

use azlin_chain::{ChainRefusal, Placement, StampedBeforeHead};
use azlin_known::Read;
use azlin_policy::{
    quorum_met, required_people, AuditLevel, ExternalSharing, Policy, QuorumClass, Signatory,
};
use azlin_regbase::{Fits, LogName, PasskeyProof, Place, RecordPlace, RequestId};
use azlin_seams::{
    mutant, AccountId, AccountRole, ByteCount, ChainSeq, DeviceId, Epoch, GroupId, Hash48, KeyId,
    MemberId, MemberKind, Stamp,
};
use azlin_space_log::UpTo;
use azlin_teamlog::{Loss, LostBy};

use crate::apply::Admitted;
use crate::authority::{counts_from, person_for, NEW_MANAGER};
use crate::grant::{Grantee, Payer};
use crate::keep::HistoryDays;
use crate::kind::SpaceKind;
use crate::ops::{GrantTo, SpaceOp, SpaceOpName};
use crate::places;
use crate::proposal::{SpaceEntry, SpaceProposal};
use crate::request::FileRequest;
use crate::role::{role_caps, union, Caps, GrantRole, SpaceRole};
use crate::state::{
    Actor, Authority, EntryRecord, SpaceState, MAX_CAPABILITIES, MAX_GRANTS, MAX_LOG_ENDS,
    MAX_REQUESTS,
};
use crate::waits;

/// What is known about the device that signed an entry, built by the glue from the team log of the
/// signer's account. The facts are about ONE device and its member, and say which account the member
/// belongs to: an external member's facts name another account, and its `account_role` is its role THERE
/// (it gives no authority here).
///
/// Implements planning/architecture.md section 5.9 (the team log knows the devices and the members) and
/// section 7.2 (account roles). The `account` field is an addition to the brief's struct (drift row
/// X-DELTA-W1S16B-4): without it an external member whose id equals an internal member's could not be
/// told from it.
///
/// Caller: `admit` (the signer), `AccountView::signer_facts` (the cosigners); built by the SPACES-APPLY
/// glue from S17c's team state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SignerFacts {
    /// The device.
    pub device: DeviceId,
    /// The member the device belongs to.
    pub member: MemberId,
    /// The account the member belongs to.
    pub account: AccountId,
    /// Whether the member is a person or an app.
    pub member_kind: MemberKind,
    /// Whether the device is active (not pending its hold, not revoked).
    pub device_active: bool,
    /// Whether the member is active (not invited, suspended or removed).
    pub member_active: bool,
    /// The member's role in its own account.
    pub account_role: AccountRole,
}

/// Somebody who lost something in the log of the team: a member or a device was taken out or locked, or
/// a member left a group.
///
/// Example: Bob is in the group "sales" and leaves the team with entry 41. Then `at` is 41 and `had`
/// holds Bob and "sales". When he only leaves the group, `had` holds "sales" alone. When his notebook is
/// taken out, `had` holds the same as when Bob himself is, because the notebook could read all that he
/// could.
///
/// Implements planning/architecture.md section 5.6 (what a removal costs).
///
/// Caller: `AccountView::taken_out_after`, `admit`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TakenOut {
    /// The place of the entry in the log of the team.
    pub at: ChainSeq,
    /// Everybody in whose name the person or the device could get at a space until then: the member and
    /// its groups, those above them included. Somebody of another account is a guest, and his groups give
    /// him no right here.
    pub had: Vec<Grantee>,
}

impl TakenOut {
    /// The loss as the member list of a space of the account `here` sees it. `of` is the account whose log
    /// says it.
    pub fn new(loss: &Loss, of: AccountId, here: AccountId) -> TakenOut {
        let member = match loss.by {
            LostBy::Member(member) | LostBy::Device { member, .. } | LostBy::Ways(member) => {
                Some(member)
            }
            LostBy::InGroups(_) | LostBy::Below(_) => None,
        };
        let had = if of == here {
            let groups = loss.groups.iter().copied().map(Grantee::Group);
            let member = member.into_iter().map(Grantee::Member);
            member.chain(groups).collect()
        } else {
            let as_a_guest = |member| Grantee::External {
                account: of,
                member,
            };
            member.into_iter().map(as_a_guest).collect()
        };
        TakenOut { at: loss.at, had }
    }
}

/// What the log of another account says about a member of it.
///
/// Implements planning/architecture.md section 5.12 (external members).
///
/// Caller: `AccountView::guest`, `admit` (a grant to a guest).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuestSays {
    /// The hash of the first entry of that log.
    pub first_entry: Hash48,
    /// Whether he belongs to that account now.
    pub standing: Standing,
}

/// Whoever signed an entry, as the log of the space's account has him at the end of its wait.
///
/// Implements planning/architecture.md section 7.5 (at the end of a hold the rules are asked again).
///
/// Caller: `AccountView::signer_at`, `settle`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignerThen {
    /// The device and its member.
    pub facts: SignerFacts,
    /// Every group that he was in, those above them included.
    pub groups: Vec<GroupId>,
    /// What the policy that held for him said about people of other accounts.
    pub external_sharing: ExternalSharing,
}

/// Whether a member may act for his account.
///
/// Implements planning/architecture.md section 5.9.
///
/// Caller: `GuestSays`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// He has joined, and is neither suspended nor removed.
    Active,
    /// He is invited, suspended or removed.
    NotActive,
}

/// Whether the person behind an entry said yes to it with a passkey. A program on her computer can sign an
/// entry with the key of the device. It cannot give a finger, a face or a PIN.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `AccountView::person_says`, `admit`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PersonSays {
    /// A passkey of her signed list has signed the hash of the entry, and a person was there.
    Yes,
    /// She has passkeys, and none of them signed this entry.
    No,
    /// Her signed list has no passkey.
    HasNone,
    /// Her signed list could not be read. This is no verdict.
    NotKnown,
}

/// Who said what time an entry is from.
///
/// Implements planning/architecture.md section 2.4 (time is the leader's stamp).
///
/// Caller: `AccountView::stamps_by`, `admit`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StampsBy {
    /// The leader of the metadata group. An entry can wait for a day, and somebody can be a manager for
    /// seven days.
    Leader,
    /// The device that signed the entry, because the list lies in a storage without a server of ours. Such a
    /// device can say that yesterday is tomorrow, so no rule about a time protects anybody, and no entry of
    /// this list waits.
    Signer,
}

/// The account, as the space chain needs to see it: its policy, its members and groups, and who may
/// create what. Built by the glue from the team log (S17c's `TeamState`) FOR THE ACCOUNT OF THE SPACE and
/// for the signer: `policy()` is the signer's effective policy (`azlin_policy::effective`: a group may
/// only tighten it).
///
/// Implements planning/architecture.md section 5.9 ("The account log's policy bounds what chains may
/// do"), section 5.10 (`external_sharing`), section 7.2 and section 6.5 (members create conversations by
/// policy). `has_group`, `has_root_space` and `signer_facts` are additions to the brief's trait
/// (drift row X-DELTA-W1S16B-4).
///
/// AS OF WHEN: a node answers with what it knows now. A device that reads an old chain answers for each
/// entry with the log of the team as it was then: all entries whose leader's stamp lies before that of
/// the entry. A removal with the very same stamp is left out. One second does not say which of the two
/// came first, and when it was the removal the node has refused the entry already. The place of that team
/// is `azlin_teamlog::TeamState::last_place_before`, and `at_place` says who was there.
///
/// Caller: `admit`; implemented by the SPACES-APPLY glue and, in the tests, by plain structs (an azul
/// crate never names an iso type, COMMON-W1R R5; S46b's `AccountView` is another crate's own trait,
/// R15).
pub trait AccountView {
    /// The account's policy as it applies to the signer.
    fn policy(&self) -> &Policy;

    /// Whether members (who are not admins) may create a space of this kind: the account's policy says
    /// (drift row X-DELTA-W1S16B-5: the plan has no policy field for conversation spaces yet).
    fn members_may_create(&self, kind: SpaceKind) -> bool;

    /// Whether `member` is a member of this account who is active (joined, not suspended or removed).
    fn is_member(&self, member: MemberId) -> bool;

    /// Whether the group exists in this account.
    fn has_group(&self, group: GroupId) -> bool;

    /// Every group the member is in, ancestors included (nesting is resolved by the team log's group
    /// tree: a grant to a group reaches the members of its subgroups).
    fn groups_of(&self, member: MemberId) -> Vec<GroupId>;

    /// Whether `account` is this account.
    fn same_account(&self, account: AccountId) -> bool;

    /// Whether the account already has its root space.
    fn has_root_space(&self) -> bool;

    /// The facts about a device: used for the devices that cosigned an entry (the admin quorum). `None`
    /// for a device the team log does not know.
    fn signer_facts(&self, device: DeviceId) -> Option<SignerFacts>;

    /// Who said what time the entries of this list are from.
    fn stamps_by(&self) -> StampsBy;

    /// How a place in the log of a team fits what this view has read of that log. `of` is the account of the
    /// space or that of a guest.
    ///
    /// The log of another account that is not at hand is [`Fits::NotReadYet`].
    fn fits(&self, of: AccountId, place: &Place) -> Fits;

    /// When a restore took away the place that somebody names: the last entry of what he had read that the log
    /// still has. It is asked only for a place that is [`Fits::LostWithRestore`]. [`Read::NotThere`]: no entry
    /// of it is left.
    fn last_common(&self, of: AccountId, place: &Place) -> Read<ChainSeq>;

    /// Everybody of the space's account who lost something after this place of its log and before this time, by
    /// `azlin_teamlog::Loss::since`. An order that waited is among them as soon as it counts, also when no entry
    /// came after it.
    fn taken_out_until(&self, place: ChainSeq, time: Stamp) -> Read<Vec<TakenOut>>;

    /// This device of the space's account as it stood right before `time`, for an entry whose wait is over then:
    /// at the last place that the leader stamped before it (`azlin_teamlog::TeamState::last_place_before`), and
    /// with the orders that waited until then. [`Read::NotThere`]: the log did not have it. The time lies before
    /// the entry that is checked, or it is now, so the log is at hand that far.
    fn signer_at(&self, device: DeviceId, time: Stamp) -> Read<SignerThen>;

    /// Everybody who was taken out after this place of the log of a team: `azlin_teamlog::Then::taken_out_after`
    /// knows them. It is asked only for a place that fits.
    fn taken_out_after(&self, of: AccountId, place: ChainSeq) -> Read<Vec<TakenOut>>;

    /// How many people of this account are an active owner or admin now. An app does not count. It is asked only
    /// when fewer people have signed than the `admin_quorum` of the policy says, or fewer of them with a passkey.
    ///
    /// Example: the rule of a company says two, and it has one owner and one admin. The admin leaves. From then on
    /// the answer is 1, and what the owner signs alone holds. `azlin_teamlog` counts in the same way for the orders
    /// of its own list.
    fn admins(&self) -> Read<usize>;

    /// Whether the member is a person or an app. [`Read::NotThere`]: this account has no such member.
    fn member_kind(&self, member: MemberId) -> Read<MemberKind>;

    /// Since when the member is in this group, or in one below it, without a break.
    ///
    /// Example: Eve comes into the group of the managers today. She takes out nobody who managed the space
    /// before her until she has been in it for seven days. [`Read::NotThere`]: he is not in the group.
    fn in_group_since(&self, member: MemberId, group: GroupId) -> Read<Stamp>;

    /// For how long a space of this account keeps what was replaced or deleted when its own list says
    /// nothing about it.
    fn history_days(&self) -> Read<HistoryDays>;

    /// What the log of another account says about one of its members. [`Read::NotThere`]: that log has no such
    /// member. [`Read::NotKnown`]: the log is not at hand.
    fn guest(&self, account: AccountId, member: MemberId) -> Read<GuestSays>;

    /// Whether the person `who` said yes to the entry with the hash `entry` with one of these passkeys.
    fn person_says(&self, who: &Actor, entry: &Hash48, passkeys: &[PasskeyProof]) -> PersonSays;
}

/// Why an entry is refused (planning/architecture.md section 5.9: the group "rejects an entry with a
/// reason"). The first variants are about the chain and the signer, the rest about the op.
///
/// Implements planning/architecture.md section 5.9 and section 12 E1.
///
/// Caller: `admit`, `verify_entry`, `replay`; the registry glue maps it to a status (the reason words of
/// `azlin-regbase`), S47a maps it to its classes.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SpaceRefusal {
    /// The entry does not continue the chain (a wrong `prev`, a gap, a fork, a stamp that runs backwards,
    /// an entry of the lost timeline of a restore, a second `space_create`, a copy that is not intact).
    #[error("the entry does not continue the space chain: {0}")]
    Chain(ChainRefusal),
    /// The account view is not the space's account.
    #[error("the account view is not the space's account")]
    WrongAccount,
    /// The space is archived: its chain does not change.
    #[error("the space is archived")]
    Archived,
    /// The facts are about another device than the one that signed.
    #[error("the signer facts are about another device than the signer")]
    FactsOfAnotherDevice,
    /// The signer's device is not in the directory.
    #[error("the signer's device is unknown")]
    SignerUnknown,
    /// The signer's device has an Ed25519 key and no key of suite 3. Its signature alone counts for no
    /// entry.
    #[error("the signer's device has no key of suite 3")]
    OnlyClassicKey,
    /// A signature of the entry does not verify.
    #[error("a signature of the entry does not verify")]
    BadSignature,
    /// The signer's key cannot be read now (a store failure): try again, this is no verdict.
    #[error("the signer's key cannot be read now")]
    KeyUnavailable,
    /// The signer's device is not active: it signs nothing.
    #[error("the signer's device is not active and signs nothing")]
    SignerNotActive,
    /// The signer's member is not active: none of its devices signs anything.
    #[error("the signer's member is not active and signs nothing")]
    MemberNotActive,
    /// A part of the entry is over its limit.
    #[error("{0} is too big")]
    TooBig(&'static str),
    /// The signer does not hold the manage capability the op needs (and no override applies).
    #[error("{op} needs the manage capability of the space")]
    NotAManager {
        /// The op.
        op: SpaceOpName,
    },
    /// An app principal signs a rekey and its own leaving, nothing else.
    #[error("an app principal may only rekey a space or leave it, not {op}")]
    AppMayOnlyRekey {
        /// The op.
        op: SpaceOpName,
    },
    /// Too few different people signed the admin override.
    #[error("quorum short: {have} different people signed, {need} are needed")]
    QuorumShort {
        /// The number of different people among the signatures.
        have: u8,
        /// The number the change needs.
        need: u8,
    },
    /// The signer may not create a space of this kind.
    #[error("the signer may not create a {kind} space")]
    CreateNotAllowed {
        /// The kind.
        kind: SpaceKind,
    },
    /// The account already has its root space.
    #[error("the account already has its root space")]
    RootExists,
    /// The account's `audit_level` is `none`: there is no audit space to create.
    #[error("the account's audit_level is none: there is no audit space")]
    AuditLevelNone,
    /// The first manager is no active member of the account.
    #[error("the first manager is no active member of the account")]
    FirstManagerUnknown,
    /// A member grantee is no active member of the account.
    #[error("the grantee is no active member of the account")]
    GranteeNotAMember,
    /// A group grantee does not exist in the account.
    #[error("the grantee's group does not exist")]
    GranteeGroupUnknown,
    /// An external grantee names this very account (or one of its members).
    #[error("an external grantee must be a member of another account")]
    ExternalIsInternal,
    /// The signer's policy does not allow external members, and so no secret either that anybody can pass on.
    #[error("the external_sharing policy forbids external members")]
    ExternalSharingForbidden,
    /// A capability (a bearer secret) cannot be a manager.
    #[error("a capability grant cannot be a manager")]
    CapabilityCannotManage,
    /// A capability has no account of its own: the owner pays.
    #[error("a capability grant is paid by the owner")]
    CapabilityPaidByOwner,
    /// A cap on writes needs a role that sends files.
    #[error("a cap needs a role that sends files")]
    CapNeedsWriteRole,
    /// A cap of no bytes is no cap: it would be a viewer.
    #[error("a cap of no bytes is no cap")]
    CapIsZero,
    /// The space holds as many grant rows as it may.
    #[error("the space holds the most grants it may")]
    TooManyGrants,
    /// The space holds as many capability grants as it may.
    #[error("the space holds the most capability grants it may")]
    TooManyCapabilities,
    /// The grantee holds no grant in force.
    #[error("the grantee holds no grant in force")]
    NoSuchGrant,
    /// The change would leave the space without a manager.
    #[error("the change would leave the space without a manager")]
    LastManager,
    /// A rekey must commit the next epoch.
    #[error("the new epoch must be {expected}, not {got}")]
    EpochNotNext {
        /// The epoch that is next.
        expected: Epoch,
        /// The epoch the entry commits.
        got: Epoch,
    },
    /// A key id that an earlier epoch already committed.
    #[error("the key id was committed by an earlier epoch")]
    KeyIdReused,
    /// The epoch counter is at its largest number.
    #[error("the epoch counter is at its largest number")]
    EpochExhausted,
    /// A new key names an earlier place in the log of the space than the key before it, or another entry
    /// with the same number.
    #[error("the new key names {named} of the space's log, and the key before it names {last}")]
    EntryBeforeTheLastKey {
        /// What the new key names.
        named: UpTo,
        /// What the key before it names.
        last: UpTo,
    },
    /// The entry names a place in the log of a team that this view has not come to. For a device this is no
    /// verdict: it reads on and checks again. A node has the whole log of the space's account, so there it is
    /// one.
    #[error("the entry names place {} of the team log, which was not read here", .named.seq)]
    TeamLogNotRead {
        /// The place that the entry names.
        named: Place,
    },
    /// The entry names another entry of the team log than the one that lies at that place. Its author
    /// invented the place, or read a false log.
    #[error("the entry names another entry {} of the team log than the one that is there", .named.seq)]
    AnotherTeamLog {
        /// The place that the entry names.
        named: Place,
    },
    /// The entry gives a right, and a restore took away the entry of the team log that it names. The author
    /// reads the log again and signs anew.
    #[error("the entry names place {} of the team log, which was lost with a restore", .named.seq)]
    TeamLogLost {
        /// The place that the entry names.
        named: Place,
    },
    /// The log of a team cannot be read now (a store failure): try again, this is no verdict.
    #[error("the log of the team cannot be read now")]
    TeamLogUnreadable,
    /// Somebody who would get a right by this entry, or who could get at the space, was taken out of the
    /// team after the place that the entry names. The author reads the log of the team again and signs
    /// anew.
    #[error("the entry names place {} of the team log, and somebody whom it gives a right was taken out at place {taken_out}", .named.seq)]
    TakenOutAfterThePlace {
        /// The place that the entry names.
        named: Place,
        /// The place of the newest such removal.
        taken_out: ChainSeq,
    },
    /// The log of the guest's account is not at hand, so nobody can say whether he still belongs to it. This
    /// is no verdict.
    #[error("the log of the guest's account {account} is not at hand")]
    GuestLogNotRead {
        /// The guest's account.
        account: AccountId,
    },
    /// The first entry of the log of the guest's account is another one than the grant says. Two accounts
    /// have the same id, or somebody shows a false one.
    #[error("the account of the guest is another one than the grant names")]
    GuestOfAnotherAccount,
    /// The guest does not belong to his account, or not any more.
    #[error("the guest is no active member of his account")]
    GuestNotAMember,
    /// Only an app gets the right to delete without the limits for people.
    #[error("only an app may delete without a limit")]
    ClearingNeedsAnApp,
    /// What the order takes away cannot be given back, so a person has to say yes with a passkey, and none of hers
    /// signed it. Or a passkey lies beside an order that could wait without one, and it is not hers or signed
    /// another entry. Or two people had to sign the order, and the passkey of one alone lies beside it.
    #[error("{op} needs a passkey of the person who signs it")]
    NeedsAPasskey {
        /// The op.
        op: SpaceOpName,
    },
    /// The person's list of passkeys cannot be read now: try again, this is no verdict.
    #[error("the list of passkeys of the signer cannot be read now")]
    PasskeysNotKnown,
    /// Somebody who has managed the space for less than seven days takes out nobody who managed it before
    /// him.
    #[error(
        "the signer manages the space since less than seven days, and the other one did before"
    )]
    ManagesTooShortly,
    /// The policy of the account does not allow this file request.
    #[error("the policy of the account does not allow this file request")]
    RequestOverThePolicy,
    /// The space has no such file request that is open.
    #[error("the space has no such open file request")]
    NoSuchRequest,
    /// The id belongs to a file request that has ended. A new request gets a new id.
    #[error("a file request with this id has ended")]
    RequestHasEnded,
    /// The order gives a file request that is open another key. Files that are on their way are sealed to the
    /// old one. A new key needs a new request.
    #[error("an open file request keeps its key")]
    AnotherRequestKey,
    /// The space holds as many file requests as it may.
    #[error("the space holds the most file requests it may")]
    TooManyRequests,
    /// The entry names the end of a log at a key that did not end any log: the space never had this key, or it
    /// is the first one.
    #[error("no log of the space ended with key {epoch}")]
    KeyHasNotEnded {
        /// The key that the entry names.
        epoch: Epoch,
    },
    /// The log has another end for this key already.
    #[error("the log has another end for this key already")]
    AnotherEnd,
    /// The space holds as many ends of logs as it may.
    #[error("the space holds the most ends of logs it may")]
    TooManyEnds,
    /// The table that came with a new key is not the one that the entry names, or there is one too many or
    /// one too few.
    #[error("the table is not the one that the entry names")]
    AnotherTable,
    /// The entry to stop is not in the list, or it does not wait any more.
    #[error("the entry to stop does not wait")]
    DoesNotWait,
    /// Only a manager, the devices of the one who signed the waiting entry, and an owner or administrator of
    /// the account stop it.
    #[error("the signer may not stop this entry")]
    MayNotStop,
    /// As many orders of this person wait already as may. Whoever signs with a passkey does not have to wait, and
    /// a `stop` ends one of them.
    #[error("the most orders of one person that may wait do so already")]
    TooManyWait,
    /// An entry has a later stamp than the signed head that covers it. The servers sign a head after its entries,
    /// so this one wants a wait to be over that is not. That is an alarm, and nothing of this answer is taken.
    #[error(
        "the entry came at {} (seconds since 1970), and the head that covers it was signed at {}",
        .entry.as_secs(),
        .head.as_secs()
    )]
    AfterHead {
        /// The leader's stamp of the entry.
        entry: Stamp,
        /// The time of the head.
        head: Stamp,
    },
    /// An entry says that it came before a signed head that this device has seen, and that head does not cover it. An
    /// alarm. Example: Bob was taken out today, and the servers write "last month" beside it. Then all that he has
    /// written since would count for nothing.
    #[error(transparent)]
    StampedBeforeHead(StampedBeforeHead),
}

impl From<ChainRefusal> for SpaceRefusal {
    fn from(why: ChainRefusal) -> SpaceRefusal {
        SpaceRefusal::Chain(why)
    }
}

/// The link rules of the chain (`azlin_chain::Chain::check`) and the rule of the first entry.
pub(crate) fn check_chain(state: &SpaceState, record: &EntryRecord) -> Result<(), SpaceRefusal> {
    match state.chain.check(record) {
        Ok(Placement::Next) => {}
        // An entry the chain already holds does not extend it: it is a gap, as the team log reads it.
        Ok(Placement::Held { .. }) => {
            return Err(match state.chain.tip().next_seq() {
                Some(expected) => SpaceRefusal::Chain(ChainRefusal::Gap {
                    expected,
                    got: record.seq,
                }),
                None => SpaceRefusal::Chain(ChainRefusal::Full),
            });
        }
        Err(_) if mutant!("spaces_chain_unchecked") => {}
        Err(why) => return Err(SpaceRefusal::Chain(why)),
    }
    let is_create = matches!(record.op, SpaceOp::Create { .. });
    match (state.chain.is_empty(), is_create) {
        (true, true) | (false, false) => Ok(()),
        (true, false) => Err(SpaceRefusal::Chain(ChainRefusal::NotGenesis)),
        (false, true) => {
            if mutant!("spaces_second_create_allowed") {
                return Ok(());
            }
            match state.chain.entries().first() {
                Some(genesis) => Err(SpaceRefusal::Chain(ChainRefusal::GenesisAgain {
                    have: genesis.hash,
                    got: record.hash,
                })),
                None => Err(SpaceRefusal::Chain(ChainRefusal::NotGenesis)),
            }
        }
    }
}

/// The signer's own state: the facts are about the signing device, the device is active and its member is
/// active (an internal member must be an active member in the account's view too).
fn check_signer(
    who: &SignerFacts,
    e: &SpaceEntry,
    account: &dyn AccountView,
) -> Result<(), SpaceRefusal> {
    if who.device != e.text.signer && !mutant!("spaces_facts_device_unchecked") {
        return Err(SpaceRefusal::FactsOfAnotherDevice);
    }
    if !who.device_active && !mutant!("spaces_device_active_unchecked") {
        return Err(SpaceRefusal::SignerNotActive);
    }
    if !who.member_active && !mutant!("spaces_member_active_unchecked") {
        return Err(SpaceRefusal::MemberNotActive);
    }
    if account.same_account(who.account)
        && !account.is_member(who.member)
        && !mutant!("spaces_member_active_unchecked")
    {
        return Err(SpaceRefusal::MemberNotActive);
    }
    Ok(())
}

/// Adds the capabilities of the grantee's grant, if it is in force, to `caps`.
fn add_caps(state: &SpaceState, grantee: &Grantee, caps: &mut Caps) {
    if let Some(grant) = state.grants.get(grantee) {
        if grant.is_active() || mutant!("spaces_standing_uses_revoked") {
            *caps = union(*caps, role_caps(grant.role.word()));
        }
    }
}

/// What the grants give somebody in this space now: his direct grant and the grants of `groups`, the groups that
/// he is in (an internal member), or his external grant (a member of another account, who has no groups here).
pub(crate) fn caps_of(state: &SpaceState, who: &Actor, groups: &[GroupId]) -> Caps {
    let mut caps = Caps::NONE;
    let grantee = who.grantee(state.account);
    add_caps(state, &grantee, &mut caps);
    if matches!(grantee, Grantee::External { .. }) {
        if mutant!("spaces_external_confused_with_member") {
            add_caps(state, &Grantee::Member(who.member), &mut caps);
        }
        return caps;
    }
    if !mutant!("spaces_standing_ignores_groups") {
        for group in groups {
            add_caps(state, &Grantee::Group(*group), &mut caps);
        }
    }
    caps
}

/// What `admit` checks an op with.
struct Ctx<'a> {
    state: &'a SpaceState,
    who: &'a SignerFacts,
    account: &'a dyn AccountView,
    /// Whether the signer is a member of the space's own account.
    internal: bool,
    /// The groups of the signer, those above them included. A guest has none here.
    groups: Vec<GroupId>,
    /// What the signer's grants give it now.
    caps: Caps,
    now: Stamp,
}

/// Whether a new key that names `next` goes on from one that names `last`: the same entry, or one with a
/// higher number.
fn goes_on(last: &UpTo, next: &UpTo) -> bool {
    match (last, next) {
        (UpTo::Nothing, UpTo::Nothing | UpTo::Entry(_)) => true,
        (UpTo::Entry(_), UpTo::Nothing) => false,
        (UpTo::Entry(last), UpTo::Entry(next)) => next.number > last.number || next == last,
    }
}

/// What an op decided: the authority the signer signed under and the members whose cosignature counted.
type Decision = (Authority, Vec<MemberId>);

impl Ctx<'_> {
    /// Whether the signer is an account owner or admin of THIS account.
    fn is_admin(&self) -> bool {
        matches!(
            self.who.account_role,
            AccountRole::Owner | AccountRole::Admin
        )
    }

    /// Whether a grant of this grantee is a manager that is really there: a member that is an active
    /// member of the account, a group that exists, an external member (whose standing in its own account
    /// this account cannot see). A capability is never a manager.
    fn viable(&self, grantee: &Grantee) -> bool {
        match grantee {
            Grantee::Member(member) => self.account.is_member(*member),
            Grantee::Group(group) => self.account.has_group(*group),
            Grantee::External { .. } => true,
            Grantee::Capability(_) => false,
        }
    }

    /// Whether some manager grant other than `except`'s is in force and viable.
    fn other_viable_manager(&self, except: &Grantee) -> bool {
        self.state.grants.iter().any(|(grantee, grant)| {
            grantee != except
                && grant.is_active()
                && grant.role.word() == SpaceRole::Manager
                && self.viable(grantee)
        })
    }

    /// Whether nobody of the space's own account manages it: an account owner or admin may then add a
    /// manager, with the admin quorum. The space belongs to this account, so a guest does not stand in the
    /// way of that, and he stays a manager beside the new one.
    ///
    /// Example: Anna leaves the company, and only Carol of another company manages "Plans" now. In summer
    /// Carol's company lets her go. The servers of this account learn that, and a device of Bob's does not. By
    /// this rule nobody has to know it: an administrator could name Bob as a manager since the day on which
    /// Anna left.
    fn orphaned(&self) -> bool {
        !self.state.grants.iter().any(|(grantee, grant)| {
            let is_ours = match grantee {
                Grantee::Member(_) | Grantee::Group(_) => true,
                Grantee::External { .. } => mutant!("spaces_override_stopped_by_a_guest"),
                Grantee::Capability(_) => false,
            };
            is_ours
                && grant.is_active()
                && grant.role.word() == SpaceRole::Manager
                && self.viable(grantee)
        })
    }

    /// Whether the grant of `grantee` is the signer's own.
    fn is_own(&self, grantee: &Grantee) -> bool {
        match grantee {
            Grantee::Member(member) => self.internal && *member == self.who.member,
            Grantee::External { account, member } => {
                !self.internal && *account == self.who.account && *member == self.who.member
            }
            Grantee::Group(_) | Grantee::Capability(_) => false,
        }
    }

    /// An app principal signs a rekey and its own leaving, nothing else.
    fn app_gate(&self, op: SpaceOpName, own_grant: bool) -> Result<(), SpaceRefusal> {
        if self.who.member_kind != MemberKind::App || mutant!("spaces_app_any_op") {
            return Ok(());
        }
        match op {
            SpaceOpName::Rekey => Ok(()),
            SpaceOpName::Revoke if own_grant => Ok(()),
            SpaceOpName::Create
            | SpaceOpName::Grant
            | SpaceOpName::Revoke
            | SpaceOpName::History
            | SpaceOpName::Keep
            | SpaceOpName::RequestSet
            | SpaceOpName::RequestEnd
            | SpaceOpName::LogEndAdd
            | SpaceOpName::Stop => Err(SpaceRefusal::AppMayOnlyRekey { op }),
        }
    }

    /// The admin quorum of an override: the signer and the cosigners whose cosignature counts are
    /// different people; a cosigner counts only if it is an active owner or admin of this account (an
    /// app never counts). Returns the members of the cosigners that counted.
    ///
    /// An account that has fewer owners and admins than the rule says needs all of them, and no more.
    fn admin_quorum(&self, p: &SpaceProposal) -> Result<Vec<MemberId>, SpaceRefusal> {
        let mut signatories = vec![Signatory {
            member: self.who.member,
            kind: self.who.member_kind,
        }];
        let mut counted = Vec::new();
        for device in p.cosigners() {
            let Some(facts) = self.account.signer_facts(*device) else {
                continue;
            };
            let admin_of_this_account = self.account.same_account(facts.account)
                && facts.device == *device
                && facts.device_active
                && facts.member_active
                && matches!(facts.account_role, AccountRole::Owner | AccountRole::Admin);
            if !admin_of_this_account && !mutant!("spaces_cosigner_role_unchecked") {
                continue;
            }
            signatories.push(Signatory {
                member: facts.member,
                kind: facts.member_kind,
            });
            if facts.member_kind == MemberKind::Person
                && facts.member != self.who.member
                && !counted.contains(&facts.member)
            {
                counted.push(facts.member);
            }
        }
        if mutant!("spaces_override_quorum_skipped") {
            return Ok(counted);
        }
        let policy = self.account.policy();
        let short = match quorum_met(policy, QuorumClass::AdminChange, &signatories) {
            Ok(()) => return Ok(counted),
            Err(short) => short,
        };
        let need = self.admins_needed()?;
        if short.have >= need {
            Ok(counted)
        } else {
            Err(SpaceRefusal::QuorumShort {
                have: short.have,
                need,
            })
        }
    }

    /// How many owners and admins have to sign an override: as many as the rule says, or all of them when there
    /// are fewer.
    fn admins_needed(&self) -> Result<u8, SpaceRefusal> {
        let by_the_rule = required_people(self.account.policy(), QuorumClass::AdminChange);
        if mutant!("spaces_quorum_of_people_who_are_not_there") {
            return Ok(by_the_rule);
        }
        match self.account.admins() {
            // More than 255 are never fewer than the rule says. Whoever signs is one of them, so 0 is a mistake.
            Read::Known(people) => {
                let there_are = u8::try_from(people.max(1)).unwrap_or(u8::MAX);
                Ok(by_the_rule.min(there_are))
            }
            Read::NotThere | Read::NotKnown(_) => Err(SpaceRefusal::TeamLogUnreadable),
        }
    }

    /// Whether the people behind an order said yes to it with a passkey. `cosigners` are those whose signatures
    /// it needed beside the one of the signer. When there are some, as many people have to say yes as have to
    /// sign.
    ///
    /// Example: Anna names a manager for a space that has none, and touches her key. Eve is the other
    /// administrator, and somebody has broken into her laptop. A program there signs beside Anna. Only one person
    /// has looked at the order. So her passkey alone is not enough, the order waits for a day, and Eve can stop it.
    fn people_say(
        &self,
        entry: &SpaceEntry,
        cosigners: &[MemberId],
    ) -> Result<PersonSays, SpaceRefusal> {
        let says = |member: &MemberId| {
            let who = Actor {
                account: self.who.account,
                member: *member,
            };
            self.account.person_says(&who, &entry.hash, &entry.passkeys)
        };
        let signer = says(&self.who.member);
        if cosigners.is_empty() || mutant!("spaces_one_passkey_for_two_people") {
            return Ok(signer);
        }
        let others = cosigners.iter().map(says);
        let answers: Vec<PersonSays> = iter::once(signer).chain(others).collect();
        let yes = answers.iter().filter(|says| **says == PersonSays::Yes);
        let seen = u8::try_from(yes.count()).unwrap_or(u8::MAX);
        let by_the_rule = required_people(self.account.policy(), QuorumClass::AdminChange);
        if seen >= by_the_rule || (seen > 0 && seen >= self.admins_needed()?) {
            Ok(PersonSays::Yes)
        } else if answers.contains(&PersonSays::NotKnown) {
            Ok(PersonSays::NotKnown)
        } else {
            Ok(PersonSays::No)
        }
    }

    /// `space_create`: the creation rules.
    fn create(&self, kind: SpaceKind, first_manager: MemberId) -> Result<Decision, SpaceRefusal> {
        self.app_gate(SpaceOpName::Create, false)?;
        let not_allowed = SpaceRefusal::CreateNotAllowed { kind };
        if !self.internal {
            return Err(not_allowed);
        }
        let role = self.who.account_role;
        let may_create = match kind {
            SpaceKind::Root => role == AccountRole::Owner,
            SpaceKind::SystemAudit => self.is_admin(),
            SpaceKind::Shared
            | SpaceKind::Team
            | SpaceKind::PrivateMember
            | SpaceKind::Inbox
            | SpaceKind::Conversation => {
                self.is_admin()
                    || (role != AccountRole::Guest && self.account.members_may_create(kind))
            }
        };
        if !may_create && !mutant!("spaces_creation_role_unchecked") {
            return Err(not_allowed);
        }
        match kind {
            SpaceKind::Root => {
                if self.account.has_root_space() && !mutant!("spaces_root_anywhere") {
                    return Err(SpaceRefusal::RootExists);
                }
            }
            SpaceKind::SystemAudit => {
                if self.account.policy().audit_level == AuditLevel::None
                    && !mutant!("spaces_audit_space_unchecked")
                {
                    return Err(SpaceRefusal::AuditLevelNone);
                }
            }
            SpaceKind::PrivateMember => {
                // A private space is its member's own. That it exists only in the account of a family is not
                // checked here: no signed entry says which kind an account is, so nobody who reads this list
                // later could check it. The node asks its row of the account when the entry comes in.
                if first_manager != self.who.member {
                    return Err(not_allowed);
                }
            }
            SpaceKind::Shared | SpaceKind::Team | SpaceKind::Inbox | SpaceKind::Conversation => {}
        }
        if !self.account.is_member(first_manager) && !mutant!("spaces_first_manager_unchecked") {
            return Err(SpaceRefusal::FirstManagerUnknown);
        }
        Ok((Authority::Creator, Vec::new()))
    }

    /// `space_grant`: a manager signs it; an account owner or admin who is not a manager only adds a
    /// manager to an orphaned space, with the admin quorum.
    fn grant(
        &self,
        p: &SpaceProposal,
        to: &GrantTo,
        role: GrantRole,
        cap_bytes: Option<ByteCount>,
        payer: Payer,
    ) -> Result<Decision, SpaceRefusal> {
        self.app_gate(SpaceOpName::Grant, false)?;
        let (authority, cosigners) =
            if self.caps.can_manage() || mutant!("spaces_grant_needs_no_manage") {
                (Authority::Manager, Vec::new())
            } else if self.may_override(role.word()) {
                (Authority::AdminOverride, self.admin_quorum(p)?)
            } else {
                return Err(SpaceRefusal::NotAManager {
                    op: SpaceOpName::Grant,
                });
            };
        self.check_grant(to, role.word(), cap_bytes, payer)?;
        if role.word() != SpaceRole::Manager {
            self.may_end_the_role_of(&to.grantee())?;
        }
        Ok((authority, cosigners))
    }

    /// Whether the signer may take the role of a manager from this grantee, if it has one. Somebody who manages
    /// the space since less than seven days takes it from nobody who had it before him. He can give up his own.
    fn may_end_the_role_of(&self, grantee: &Grantee) -> Result<(), SpaceRefusal> {
        match self.account.stamps_by() {
            StampsBy::Leader => {}
            StampsBy::Signer => return Ok(()),
        }
        let Some(before) = self.state.managers_since.get(grantee) else {
            return Ok(());
        };
        if self.is_own(grantee) || mutant!("spaces_new_manager_takes_out_an_old_one") {
            return Ok(());
        }
        let is_long_enough = |since: Stamp| {
            let managed = self.now.elapsed_since(since);
            since <= *before || managed.is_some_and(|managed| managed >= NEW_MANAGER)
        };
        let signer = Actor {
            account: self.who.account,
            member: self.who.member,
        };
        let since = |grantee: &Grantee| self.state.managers_since.get(grantee).copied();
        if since(&signer.grantee(self.state.account)).is_some_and(is_long_enough) {
            return Ok(());
        }
        // Through a group he is a manager since both are true: the group has the role, and he is in it.
        let mut is_known = true;
        for group in &self.groups {
            if !since(&Grantee::Group(*group)).is_some_and(is_long_enough) {
                continue;
            }
            match self.account.in_group_since(self.who.member, *group) {
                Read::Known(since) if is_long_enough(since) => return Ok(()),
                Read::Known(_) | Read::NotThere => {}
                Read::NotKnown(_) => is_known = false,
            }
        }
        if is_known {
            Err(SpaceRefusal::ManagesTooShortly)
        } else {
            Err(SpaceRefusal::TeamLogUnreadable)
        }
    }

    /// Whether an account owner or admin who is not a manager may sign a grant of `role` (to be decided
    /// by the quorum): an internal owner or admin, adding a manager, to a space that has none.
    fn may_override(&self, role: SpaceRole) -> bool {
        let internal = self.internal || mutant!("spaces_override_for_external");
        let admin = self.is_admin();
        let adds_manager = role == SpaceRole::Manager || mutant!("spaces_override_any_role");
        let orphaned = self.orphaned() || mutant!("spaces_override_not_orphaned");
        internal && admin && adds_manager && orphaned
    }

    /// The arguments of a grant: the grantee, the cap, the payer, the limits and the last manager.
    fn check_grant(
        &self,
        to: &GrantTo,
        role: SpaceRole,
        cap_bytes: Option<ByteCount>,
        payer: Payer,
    ) -> Result<(), SpaceRefusal> {
        let grantee = &to.grantee();
        match to {
            GrantTo::Member(member) | GrantTo::ClearingApp(member) => {
                if !self.account.is_member(*member) && !mutant!("spaces_grantee_member_unchecked") {
                    return Err(SpaceRefusal::GranteeNotAMember);
                }
                if matches!(to, GrantTo::ClearingApp(_)) {
                    match self.account.member_kind(*member) {
                        Read::Known(MemberKind::App) => {}
                        Read::Known(MemberKind::Person) | Read::NotThere => {
                            return Err(SpaceRefusal::ClearingNeedsAnApp);
                        }
                        Read::NotKnown(_why) => return Err(SpaceRefusal::TeamLogUnreadable),
                    }
                }
            }
            GrantTo::Guest {
                account,
                member,
                first_entry,
                log: _,
            } => {
                if (self.account.same_account(*account) || self.account.is_member(*member))
                    && !mutant!("spaces_external_internal_unchecked")
                {
                    return Err(SpaceRefusal::ExternalIsInternal);
                }
                if self.account.policy().external_sharing != ExternalSharing::Allowed
                    && !mutant!("spaces_external_policy_unchecked")
                {
                    return Err(SpaceRefusal::ExternalSharingForbidden);
                }
                match self.account.guest(*account, *member) {
                    Read::Known(guest) if guest.first_entry != *first_entry => {
                        return Err(SpaceRefusal::GuestOfAnotherAccount);
                    }
                    Read::Known(guest) => match guest.standing {
                        Standing::Active => {}
                        Standing::NotActive => return Err(SpaceRefusal::GuestNotAMember),
                    },
                    Read::NotThere => return Err(SpaceRefusal::GuestNotAMember),
                    Read::NotKnown(_why) => {
                        return Err(SpaceRefusal::GuestLogNotRead { account: *account });
                    }
                }
            }
            GrantTo::Group(group) => {
                if !self.account.has_group(*group) && !mutant!("spaces_group_unchecked") {
                    return Err(SpaceRefusal::GranteeGroupUnknown);
                }
            }
            GrantTo::Capability(_) => {
                if role == SpaceRole::Manager && !mutant!("spaces_capability_manager_allowed") {
                    return Err(SpaceRefusal::CapabilityCannotManage);
                }
                if payer != Payer::Owner && !mutant!("spaces_capability_paid_by_grantee") {
                    return Err(SpaceRefusal::CapabilityPaidByOwner);
                }
                // Whoever has the secret can be anybody. So a company that shares with nobody outside gives none.
                if self.account.policy().external_sharing != ExternalSharing::Allowed
                    && !mutant!("spaces_capability_policy_unchecked")
                {
                    return Err(SpaceRefusal::ExternalSharingForbidden);
                }
            }
        }
        if let Some(cap) = cap_bytes {
            if !role_caps(role).can_send_files() {
                return Err(SpaceRefusal::CapNeedsWriteRole);
            }
            if cap.is_zero() {
                return Err(SpaceRefusal::CapIsZero);
            }
        }
        let existing = self.state.grants.get(grantee);
        if existing.is_none() && !mutant!("spaces_grants_limit_unchecked") {
            // Each entry that waits can become one more row.
            let rows = self
                .state
                .grants
                .len()
                .saturating_add(self.state.waiting.len());
            if rows >= MAX_GRANTS {
                return Err(SpaceRefusal::TooManyGrants);
            }
            if matches!(grantee, Grantee::Capability(_)) {
                let capabilities = self
                    .state
                    .grants
                    .keys()
                    .filter(|key| matches!(key, Grantee::Capability(_)))
                    .count();
                if capabilities >= MAX_CAPABILITIES {
                    return Err(SpaceRefusal::TooManyCapabilities);
                }
            }
        }
        // Replacing the last manager's grant with a lesser role removes the last manager as surely as a
        // revoke does.
        if let Some(held) = existing {
            if held.is_active()
                && held.role.word() == SpaceRole::Manager
                && role != SpaceRole::Manager
                && self.viable(grantee)
                && !self.other_viable_manager(grantee)
                && !mutant!("spaces_last_manager_check_off")
            {
                return Err(SpaceRefusal::LastManager);
            }
        }
        Ok(())
    }

    /// `space_revoke`: a manager, the grantee itself, or an account owner or admin.
    fn revoke(&self, grantee: Grantee) -> Result<Decision, SpaceRefusal> {
        let own = self.is_own(&grantee);
        self.app_gate(SpaceOpName::Revoke, own)?;
        let authority = if self.caps.can_manage() || mutant!("spaces_revoke_needs_no_authority") {
            Authority::Manager
        } else if own || mutant!("spaces_leave_any_grantee") {
            Authority::SelfLeave
        } else if self.internal && self.is_admin() {
            Authority::AdminRevoke
        } else {
            return Err(SpaceRefusal::NotAManager {
                op: SpaceOpName::Revoke,
            });
        };
        let Some(target) = self
            .state
            .grants
            .get(&grantee)
            .filter(|grant| grant.is_active())
        else {
            return Err(SpaceRefusal::NoSuchGrant);
        };
        if target.role.word() == SpaceRole::Manager
            && self.viable(&grantee)
            && !self.other_viable_manager(&grantee)
            && !mutant!("spaces_last_manager_check_off")
        {
            return Err(SpaceRefusal::LastManager);
        }
        if authority == Authority::Manager {
            match self.may_end_the_role_of(&grantee) {
                Ok(()) => {}
                // An owner or admin of the account does not need the role for this.
                Err(_) if self.internal && self.is_admin() => {
                    return Ok((Authority::AdminRevoke, Vec::new()));
                }
                Err(why) => return Err(why),
            }
        }
        Ok((authority, Vec::new()))
    }

    /// `space_rekey`: a manager (an app principal included), the next epoch, a key id never used, and no
    /// earlier entry of the space's log than the key before it names. Whether the entry that it names is in
    /// the log asks the node, which has the log.
    fn rekey(&self, epoch: Epoch, key_id: KeyId, after: UpTo) -> Result<Decision, SpaceRefusal> {
        self.app_gate(SpaceOpName::Rekey, false)?;
        let admin_override = mutant!("spaces_rekey_admin_override") && self.is_admin();
        if !self.caps.can_manage() && !admin_override && !mutant!("spaces_rekey_needs_no_manage") {
            return Err(SpaceRefusal::NotAManager {
                op: SpaceOpName::Rekey,
            });
        }
        let Some(core) = self.state.core.as_ref() else {
            return Err(SpaceRefusal::Chain(ChainRefusal::NotGenesis));
        };
        let Some(expected) = core.key_epoch.next() else {
            return Err(SpaceRefusal::EpochExhausted);
        };
        if epoch != expected && !mutant!("spaces_rekey_epoch_unchecked") {
            return Err(SpaceRefusal::EpochNotNext {
                expected,
                got: epoch,
            });
        }
        if self
            .state
            .epochs
            .values()
            .any(|record| record.key_id == key_id)
            && !mutant!("spaces_rekey_key_reuse_allowed")
        {
            return Err(SpaceRefusal::KeyIdReused);
        }
        if let Some(last) = self.state.key_changes.last() {
            if !goes_on(&last.after, &after) && !mutant!("spaces_rekey_entry_goes_back") {
                return Err(SpaceRefusal::EntryBeforeTheLastKey {
                    named: after,
                    last: last.after,
                });
            }
        }
        Ok((Authority::Manager, Vec::new()))
    }

    /// An order that a manager signs, and nobody else: `space_history`, `keep_set`, and those about file
    /// requests and the ends of logs.
    fn by_a_manager(&self, op: SpaceOpName) -> Result<Decision, SpaceRefusal> {
        self.app_gate(op, false)?;
        if !self.caps.can_manage() && !mutant!("spaces_history_needs_no_manage") {
            return Err(SpaceRefusal::NotAManager { op });
        }
        Ok((Authority::Manager, Vec::new()))
    }

    /// `request_set`: the policy of the account allows it, and an id is used once.
    fn request_set(&self, request: &FileRequest) -> Result<Decision, SpaceRefusal> {
        let decision = self.by_a_manager(SpaceOpName::RequestSet)?;
        let there = self.state.requests.get(&request.request);
        match there {
            Some(row) if row.ended_at.is_some() && !mutant!("spaces_ended_request_reopened") => {
                return Err(SpaceRefusal::RequestHasEnded);
            }
            Some(row) if row.request.key != request.key => {
                return Err(SpaceRefusal::AnotherRequestKey);
            }
            Some(_) => {}
            None if self.state.requests.len() >= MAX_REQUESTS => {
                return Err(SpaceRefusal::TooManyRequests);
            }
            None => {}
        }
        let policy = &self.account.policy().request_policy;
        let since = there.map_or(self.now, |row| row.made_at);
        let in_time = match (policy.max_expiry, request.expires) {
            (None, _) => true,
            (Some(_), None) => false,
            (Some(most), Some(until)) => {
                since.checked_add(most).is_none_or(|latest| until <= latest)
            }
        };
        let is_allowed = policy.allowed
            && in_time
            && request.most_files.get() <= policy.max_files
            && request.most_bytes <= policy.max_bytes;
        if !is_allowed && !mutant!("spaces_request_over_the_policy") {
            return Err(SpaceRefusal::RequestOverThePolicy);
        }
        Ok(decision)
    }

    /// `request_end`: the request is open.
    fn request_end(&self, request: &RequestId) -> Result<Decision, SpaceRefusal> {
        let decision = self.by_a_manager(SpaceOpName::RequestEnd)?;
        match self.state.requests.get(request) {
            None => Err(SpaceRefusal::NoSuchRequest),
            Some(row) if row.ended_at.is_some() => Err(SpaceRefusal::RequestHasEnded),
            Some(_) => Ok(decision),
        }
    }

    /// `log_end_add`: the key is a new key of this space, and no other entry names another end. Whether the
    /// table of that key has the log already is the question of the node, which has the table
    /// ([`SpaceOp::LogEndAdd`]).
    fn log_end_add(
        &self,
        epoch: Epoch,
        log: LogName,
        end: &RecordPlace,
    ) -> Result<Decision, SpaceRefusal> {
        let decision = self.by_a_manager(SpaceOpName::LogEndAdd)?;
        let is_a_new_key = epoch != Epoch::FIRST && self.state.epochs.contains_key(&epoch);
        if !is_a_new_key {
            return Err(SpaceRefusal::KeyHasNotEnded { epoch });
        }
        match self.state.log_ends.get(&(epoch, log)) {
            Some(there) if there != end && !mutant!("spaces_log_end_changed") => {
                Err(SpaceRefusal::AnotherEnd)
            }
            Some(_) => Ok(decision),
            None if self.state.log_ends.len() >= MAX_LOG_ENDS => Err(SpaceRefusal::TooManyEnds),
            None => Ok(decision),
        }
    }

    /// `stop`: a manager, whoever signed the waiting entry, or an account owner or admin.
    fn stop(&self, entry: &Place) -> Result<Decision, SpaceRefusal> {
        self.app_gate(SpaceOpName::Stop, false)?;
        let Some(waiting) = self.state.waiting_at(entry) else {
            return Err(SpaceRefusal::DoesNotWait);
        };
        let is_the_signer =
            waiting.by.account == self.who.account && waiting.by.member == self.who.member;
        let authority = if self.caps.can_manage() || mutant!("spaces_stop_by_anybody") {
            Authority::Manager
        } else if is_the_signer {
            Authority::OwnOrder
        } else if self.internal && self.is_admin() {
            Authority::AdminRevoke
        } else {
            return Err(SpaceRefusal::MayNotStop);
        };
        Ok((authority, Vec::new()))
    }
}

/// Whether an entry may extend the space's chain, and the witness that says so. See the module for the
/// order of the checks and the table of who may sign what.
///
/// `who` is the facts about the signing device, `account` the account's view (built for the space's
/// account and for the signer), `now` the leader's stamp of the entry (planning/architecture.md section
/// 2.4: time is the leader's stamp). `Ok` carries the `Admitted` witness that `apply` takes; it changes
/// nothing.
///
/// Implements planning/architecture.md section 5.9 ("signed by its managers"; "The account log's policy
/// bounds what chains may do (for example, external members only if `external_sharing` allows)"),
/// section 5.5 (a rekey commits the next epoch's key id), section 5.6 (what is taken from somebody who
/// was taken out) and section 12 E1.
///
/// Caller: the node's apply path (SPACES-APPLY, before the entry is proposed to Raft and again when it
/// applies) and every device that verifies a chain (`replay`, CHAIN-GLUE).
pub fn admit(
    state: &SpaceState,
    p: &SpaceProposal,
    who: &SignerFacts,
    account: &dyn AccountView,
    now: Stamp,
) -> Result<Admitted, SpaceRefusal> {
    let e = p.entry();
    if !account.same_account(state.account) && !mutant!("spaces_account_view_unchecked") {
        return Err(SpaceRefusal::WrongAccount);
    }
    if state.archived.is_some() && !mutant!("spaces_archived_unchecked") {
        return Err(SpaceRefusal::Archived);
    }
    let actor = Actor {
        account: who.account,
        member: who.member,
    };
    let mut record = EntryRecord::of(e, actor, Authority::Manager, now);
    check_chain(state, &record)?;
    let named = places::look_up(account, state.account, &e.text.team)?;
    check_signer(who, e, account)?;
    let (settled, ends) = match waits::settled(state, account, now)? {
        Some(settled) => (Some(settled.state), settled.ends),
        None => (None, Vec::new()),
    };
    let state = settled.as_ref().unwrap_or(state);
    let internal = account.same_account(who.account);
    let groups = if internal {
        account.groups_of(who.member)
    } else {
        Vec::new()
    };
    let ctx = Ctx {
        state,
        who,
        account,
        internal,
        caps: caps_of(state, &actor, &groups),
        groups,
        now,
    };
    let (authority, cosigners) = match &e.text.op {
        SpaceOp::Create {
            kind,
            first_manager,
            ..
        } => ctx.create(*kind, *first_manager)?,
        SpaceOp::Grant {
            to,
            role,
            cap_bytes,
            payer,
        } => ctx.grant(p, to, *role, *cap_bytes, *payer)?,
        SpaceOp::Revoke { grantee } => ctx.revoke(*grantee)?,
        SpaceOp::Rekey {
            epoch,
            key_id,
            after,
            reason: _,
            ends: _,
            guests: _,
        } => ctx.rekey(*epoch, *key_id, *after)?,
        SpaceOp::History { .. } | SpaceOp::Keep(_) => ctx.by_a_manager(e.text.op.name())?,
        SpaceOp::RequestSet(request) => ctx.request_set(request)?,
        SpaceOp::RequestEnd { request } => ctx.request_end(request)?,
        SpaceOp::LogEndAdd { epoch, log, end } => ctx.log_end_add(*epoch, *log, end)?,
        SpaceOp::Stop { entry } => ctx.stop(entry)?,
    };
    places::check_gains(
        state,
        account,
        &e.text.op,
        (&e.text.team, named),
        e.text.epoch,
    )?;
    let person = person_for(state, account, &e.text.op)?;
    let says = || ctx.people_say(e, &cosigners);
    let counts_from = counts_from(person, account, (e, says), now)?;
    if counts_from > now {
        waits::has_room(state, &actor)?;
    }
    record.authority = authority;
    Ok(Admitted::new(record, cosigners, counts_from, ends))
}
