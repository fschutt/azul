//! Members of the team log: the state, the invitation and the app principal of a member (planning/
//! architecture.md section 5.3 `reg_member`, section 5.11 "Invites", section 7.2; build unit S17,
//! lane W1-S17c1).
//!
//! A member is a person or an app. The log creates it (`genesis` for the first owner, `member_invite`
//! for every other one), activates it (`member_join`), and changes its role, state and managed flag.
//! The registry's `reg_member` columns that the log does not write (`quota_cap`) are the registry's
//! own.

use std::collections::{BTreeMap, BTreeSet};

use azlin_regbase::{PasskeyId, Way};
use azlin_seams::{ChainSeq, Epoch, GroupId, Hash48, MemberId, MemberKind, Stamp};

use crate::devices::PublicKeys;
use crate::ops::{AppName, WayKeys};
use crate::passkeys::PasskeyKey;
use crate::roles::Role;

/// The state of a member (planning/architecture.md section 5.3 `reg_member.state`: "pending, invited,
/// active, suspended, removed").
///
/// A member made by `member_invite` is `Invited` until its `member_join`, and then `Active`. In v0 the
/// log never makes a member `Pending` (the registry's word for a proposal that an admin has not
/// approved: the authority table has no op for the approval; drift row of lane W1-S17c). `Suspended`
/// and `Removed` are made by `member_suspend` and `member_remove`. `member_resume` makes somebody who was
/// suspended `Active` again; whoever was removed is invited anew.
///
/// Implements planning/architecture.md section 5.3 (`reg_member.state`).
///
/// Caller: `Member`, `apply.rs` (the transitions), `admit.rs` (a member signs only while `Active`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MemberState {
    /// Invited and not joined yet: it has no keys and no device.
    Invited,
    /// A proposal that an admin has not approved (never made by the log in v0).
    Pending,
    /// A member: its devices may sign.
    Active,
    /// Suspended: none of its devices signs anything.
    Suspended,
    /// Removed: its devices are revoked and it is in no group.
    Removed,
}

impl MemberState {
    /// The word of the state in the registry's column.
    ///
    /// Implements planning/architecture.md section 5.3 (`reg_member.state`).
    ///
    /// Caller: the registry glue (TEAMLOG-APPLY); the tests.
    pub const fn word(self) -> &'static str {
        match self {
            MemberState::Invited => "invited",
            MemberState::Pending => "pending",
            MemberState::Active => "active",
            MemberState::Suspended => "suspended",
            MemberState::Removed => "removed",
        }
    }
}

/// An open invitation: the hash of the invite secret and the member who invited (planning/
/// architecture.md section 5.11: "a `member_invite` entry carries the hash of a secret").
///
/// `inviter` is `None` when a delegate key (the identity service) made the invitation: no member
/// confirmed it, so the join must be confirmed by an Active device of an owner or an admin (drift row
/// of lane W1-S17c).
///
/// Implements planning/architecture.md section 5.11 (invites; "the inviter's device confirms").
///
/// Caller: `Member::invite`, `invite.rs` (`check_join`), `apply.rs` (`member_invite`, `member_join`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invite {
    /// The hash of the invite secret (`invite::invite_hash`).
    pub hash: Hash48,
    /// The member whose device confirms the join; `None` for an invitation made by a delegate key.
    pub inviter: Option<MemberId>,
}

/// What an app principal may do: the apps it may sign `app:<name>/...` ops for, and when it expires
/// (planning/architecture.md section 5.3: "For `kind = app`: `app_name`, `scopes`, `expires_at`,
/// `attestation_policy`"; the authority table v0: "an app principal whose `scopes` name `app:<name>`").
///
/// Implements planning/architecture.md section 5.3 (`reg_member` app columns) and section 5.9
/// (`app:<name>/...` ops).
///
/// Caller: `Member::app`, `Op::MemberInvite`, `admit.rs` (`app_op`: the scope and the expiry).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppSpec {
    /// The apps the principal may sign ops for.
    pub scopes: BTreeSet<AppName>,
    /// The leader's stamp from which the principal signs nothing; `None`: it does not expire.
    pub expires_at: Option<Stamp>,
}

/// Since when a member has a role. An owner and an admin count in the order of who
/// may stop whom only after a while, so a role that a thief gave away today helps nobody today.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `Member::in_role`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum InRole {
    /// Since the first entry of the log: the owner who opened the account.
    FromTheStart,
    /// Since this time.
    Since(Stamp),
}

/// Whether something may be sealed to the newest key of a member.
///
/// Example: an admin takes Anna's stolen phone out. The phone still has Anna's key, and the admin cannot
/// make her a new one. So the key is due, and nobody seals anything to it until Anna's next device has made
/// a new one.
///
/// Implements planning/architecture.md section 5.5 and section 7.5.
///
/// Caller: `Member::key_stands`, `TeamState::member_key_now`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum KeyStands {
    /// Yes.
    InUse,
    /// No: somebody who should not have it may have it.
    Due {
        /// The first place of the log at which it is due: the entry that took a device out or gave the member new
        /// ways back in. For ways that waited it is the place after the newest entry of that moment. Example: a set
        /// that was asked for at 10 counts 30 days later, when the log has 39 entries. The key is due since 40.
        since: ChainSeq,
    },
}

/// The ways back in that a member has set up: the code on the paper, two contacts, or both.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `Member::recovery`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WaySet {
    /// The number of the set. The next one has the next number, and only the newest set counts.
    pub number: Epoch,
    /// The public keys of each way.
    pub ways: BTreeMap<Way, WayKeys>,
    /// The leader's time from which this set counted.
    pub since: Stamp,
    /// The `recovery_set` entry it came with.
    pub log_seq: ChainSeq,
    /// The ways that sign no order but `stop` before this time, because somebody who stands higher stopped what they
    /// had begun ([`crate::order::BARRED_AFTER_A_STOP`]). A new paper is not among them, and a card that stays in the
    /// next set keeps its time.
    pub barred: BTreeMap<Way, Stamp>,
}

impl WaySet {
    /// Until when this way signs no order but `stop`; `None`: it may sign now.
    ///
    /// Implements planning/architecture.md section 7.5.
    ///
    /// Caller: `admit`; a program that shows what the paper can do today.
    pub fn barred_until(&self, way: Way, now: Stamp) -> Option<Stamp> {
        self.barred.get(&way).copied().filter(|until| now < *until)
    }
}

/// A moment of the log: a place, and the leader's time.
///
/// Implements planning/architecture.md section 5.9.
///
/// Caller: `Away`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LogMoment {
    /// The place.
    pub place: ChainSeq,
    /// The time.
    pub at: Stamp,
}

/// A time in which a member was suspended, and which is over. What his devices signed in it counts for nobody, also
/// after it.
///
/// Example: Bob is suspended with entry 40 on Monday, and entry 45 takes that back on Thursday. A file that his
/// laptop signed on Tuesday does not count on Friday either: somebody else may have had the laptop.
///
/// Implements planning/architecture.md section 5.9.
///
/// Caller: `Member::away`, `rows::MemberRow::away`; `azlin-guest-proof`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Away {
    /// The first place at which he was out, and since when: what [`Member::out_from`] and [`Member::out_at`] said.
    pub from: LogMoment,
    /// The first place at which he is in again, and since when. For an order that waited it is the place after the
    /// newest entry of that moment.
    pub to: LogMoment,
}

impl Away {
    /// Whether somebody who signs at `time`, and has read the log up to `place`, signs in this time.
    ///
    /// The time decides, and a place from before does not help: whoever has a stolen laptop would name one. The place
    /// decides only for a `time` that is too early, for example the time of a member list that is older than the entry.
    ///
    /// Example: Bob was away from Monday, entry 40, to Thursday, entry 45. An entry of Tuesday that names place 39 is
    /// from this time, and so is one that names place 41 and shows no better time than Sunday. One of Friday is not,
    /// whatever place it names.
    ///
    /// Implements planning/architecture.md section 5.9.
    ///
    /// Caller: `azlin-guest-proof`.
    pub fn covers(&self, place: ChainSeq, time: Stamp) -> bool {
        let before_the_end = time < self.to.at;
        let by_time = self.from.at <= time;
        let by_place = self.from.place <= place && place < self.to.place;
        before_the_end && (by_time || by_place)
    }
}

/// How often somebody can be suspended and come back. After that he is invited anew.
///
/// Implements planning/architecture.md section 1.4 rule 4 (everything has a limit, stated up front).
///
/// Caller: `admit` (`member_resume`), `rows` (the longest row).
pub const MOST_AWAY: usize = 16;

/// One member of the account, as the team log defines it: the columns of `reg_member` that the log
/// writes.
///
/// Implements planning/architecture.md section 5.3 (`reg_member`: `member_id`, `kind`, `role`,
/// `admin_scope`, `managed`, `state`, the keys, `log_seq`, `added_at`, `removed_at`, the app columns).
///
/// Caller: `TeamState::members`, `RegistryDelta::Member`, `admit.rs` (the signer's and the subject's
/// member).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    /// The pseudonymous id of the member (chosen by the inviter, or by the first owner's device).
    pub id: MemberId,
    /// A person or an app.
    pub kind: MemberKind,
    /// The role.
    pub role: Role,
    /// The group whose subtree a group admin or a helpdesk member acts in; `None` for every other
    /// role.
    pub admin_scope: Option<GroupId>,
    /// Whether the company can recover the member's keys through escrow (planning/architecture.md
    /// section 7.2: managed or private).
    pub managed: bool,
    /// Invited, pending, active, suspended or removed.
    pub state: MemberState,
    /// The member's keys; `None` until the member joins.
    pub keys: Option<PublicKeys>,
    /// The number of `keys`: 1 for the first ones, one more with each `member_rekey`.
    pub key_epoch: Epoch,
    /// The entry that named `keys`; for somebody who has none yet the entry of his invitation.
    pub key_seq: ChainSeq,
    /// Whether something may be sealed to these keys.
    pub key_stands: KeyStands,
    /// Since when he has the role that he has now.
    pub in_role: InRole,
    /// Since when he is owner or admin without a break; for every other role the time of the last change. An
    /// admin who becomes an owner today counts against another owner in 7 days, and for everybody else he
    /// goes on counting.
    pub admin_since: InRole,
    /// The first place of the log at which he has the role that he has now: 0 for the owner who opened the
    /// account, the place of the invitation, or the place of the last change. For a change that waited it is
    /// the place after the newest entry of that moment. Example: a guest asks whether Anna was an admin when
    /// she invited Bob at 40; she is an admin from 31 on, so the answer is yes.
    pub role_from: ChainSeq,
    /// His passkeys, by their ids. Only these count as him at the keyboard.
    pub passkeys: BTreeMap<PasskeyId, PasskeyKey>,
    /// One of his passkeys was taken out, and no passkey confirmed that. Until this time a device that one of
    /// his devices lets in without a passkey waits, although his list may be empty now.
    pub passkey_missed_until: Option<Stamp>,
    /// His ways back in; `None` until the first `recovery_set`.
    pub recovery: Option<WaySet>,
    /// The open invitation; `None` once the member joined (or for the first owner).
    pub invite: Option<Invite>,
    /// The app columns, for a member of kind `App`.
    pub app: Option<AppSpec>,
    /// The leader's stamp of the entry that made the member.
    pub added_at: Stamp,
    /// The leader's stamp of the entry that removed the member.
    pub removed_at: Option<Stamp>,
    /// The first place of the log at which he is out (suspended or removed): the place of the entry, or for an
    /// order that waited the place after the newest entry of that moment. It stays when he is removed after that.
    /// Example: suspended at 40 and removed at 55 gives 40. A `member_resume` moves it to [`Self::away`].
    pub out_from: Option<ChainSeq>,
    /// When he was out: the leader's stamp of the entry of [`Self::out_from`], or for an order that waited the time
    /// from which it counts. It stays like the place. Example: a guest reads one row and asks whether the admin
    /// who invited her was still there when the 24 hours of his order were over.
    pub out_at: Option<Stamp>,
    /// The times in which he was suspended and which are over, oldest first, at most [`MOST_AWAY`].
    pub away: Vec<Away>,
    /// When all devices of this person but one, or all of them, were taken out in one order for the last time: the
    /// time from which that counts. Example: Anna's phone is stolen, and she presses "lock everything else". Her
    /// links from before that moment do not open, because the thief may have made some of them. Somebody who sells
    /// an old phone takes out this one device ([`crate::Which::One`]), and that is no lock.
    pub locked_at: Option<Stamp>,
    /// The position of the newest entry that touched the member.
    pub log_seq: ChainSeq,
}
