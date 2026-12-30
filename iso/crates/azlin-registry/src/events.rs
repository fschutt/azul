//! Derived events and their audiences (planning/architecture.md section 5.13 "Sync: events,
//! watch, push, append logs, peers"; build unit S9, lane W1-S9a).
//!
//! "Every event is derived from a committed Raft entry by a pure function of that entry (1.4 rule
//! 3). So every replica derives the same events with the same index, the entry's Raft log index,
//! and a duplicate is recognized by its index." An apply returns the events of its entry as
//! [`DerivedEvent`]s; the node's watcher registry delivers them (a bounded queue per watcher).
//!
//! The audience of an event is data, resolved against the registry by [`audience_devices`]:
//! "Security events (`revoked`, `wipe_requested`, `key_epoch`, `policy_changed`) reach every device
//! of the member, whatever it asked for", and [`Audience::Device`] delivers to a device WHATEVER
//! its state (a removed device must learn it); every other audience reaches ACTIVE devices only.

use std::collections::BTreeSet;

use azlin_keys::{ChainSeq, Epoch};
use azlin_links::PublicLinkId;
use azlin_regbase::{
    AccountId, AccountRole, DeviceId, LogIndex, MemberId, PeerAddress, PolicyEpoch, SmallText,
    SpaceId, UserGroupId,
};
use azlin_wire::ids::HeadNumber;
use azlin_wire::verbs::KeysAt;

use crate::error::StoreError;
use crate::rows::{DeviceState, MemberState};
use crate::store::{PageLimit, RegistryRead, PAGE_MAX};

pub mod from_changes;
pub mod keys;

pub use keys::KeyPeople;

/// The most devices an audience resolves to: a larger audience is `TooLarge`, never truncated (the
/// watcher registry of a node fans out to watchers, it does not hold an account's whole fleet).
pub const AUDIENCE_DEVICES_MAX: usize = 4_096;

closed_enum! {
    /// The kinds of event (planning/architecture.md section 5.13, the events table: `head_changed`,
    /// `log_appended`, `revoked`, `key_epoch`, `policy_changed`, `inbox_item`, `objects_written`,
    /// `peer_online`, `link_used`, `key_arrived`, `key_awaited`). A test parses the table. `wipe_requested` is not in it, because no device is
    /// told of it: a device reads the signed entry that takes it out.
    ///
    /// Caller: `DerivedEvent::kind`; S9b (`revoked`), S9c (`log_appended`, `revoked`,
    /// `wipe_requested`), later the sync units.
    EventKind, "event kind", {
        /// A space's head moved.
        HeadChanged = 0 => "head_changed",
        /// An entry was appended to the team log or a space chain.
        LogAppended = 1 => "log_appended",
        /// A device or member was revoked.
        Revoked = 2 => "revoked",
        /// A space or group key moved to a new epoch.
        KeyEpoch = 3 => "key_epoch",
        /// The policy epoch changed.
        PolicyChanged = 4 => "policy_changed",
        /// An inbox item arrived (a request).
        InboxItem = 5 => "inbox_item",
        /// Objects were written (the keys before the commit: others prefetch).
        ObjectsWritten = 6 => "objects_written",
        /// A peer came online (LAN sync).
        PeerOnline = 7 => "peer_online",
        /// A link was used.
        LinkUsed = 8 => "link_used",
        /// A device is asked to wipe itself.
        WipeRequested = 9 => "wipe_requested",
        /// A sealed key lies there for somebody who had none, or only one that does not open. No key has a new number.
        KeyArrived = 10 => "key_arrived",
        /// Somebody says that a sealed key does not open, so another device has to seal it again.
        KeyAwaited = 11 => "key_awaited",
    }
}

/// Who an event reaches (planning/architecture.md section 5.9 "Notices come from the metadata
/// group ... to every admin and to the subject's devices"; section 5.13).
///
/// Caller: `DerivedEvent::audience`, `audience_devices`; S9b to S9f.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Audience {
    /// The active devices of the account's owners and admins.
    AccountAdmins,
    /// The active devices of one member.
    MemberDevices(MemberId),
    /// One device, whatever its state: a revoked or removed device must learn it.
    Device(DeviceId),
    /// The union of the admins' and the member's active devices, without duplicates.
    AdminsAndMemberDevices(MemberId),
    /// Every active device of the account.
    AllDevicesOfAccount,
}

/// What a team-log event is about.
///
/// Caller: `EventSubject::TeamLog`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LogSubject {
    /// A device (`device_add`, `device_remove`).
    Device(DeviceId),
    /// A member.
    Member(MemberId),
    /// The account itself.
    Account,
}

/// The payload of an event (planning/architecture.md section 5.13, the events table).
///
/// Caller: `DerivedEvent::subject`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventSubject {
    /// A device (`revoked`, `wipe_requested`).
    Device(DeviceId),
    /// A member (`revoked`).
    Member(MemberId),
    /// A team-log entry (`log_appended`): the operation word and what it is about.
    TeamLog {
        /// The number of the entry. A device that has read up to the one before asks for this one.
        seq: ChainSeq,
        /// The entry's operation (`device_add`): a word of the team log's own list.
        op: SmallText,
        /// What the entry is about.
        subject: LogSubject,
    },
    /// With `log_appended`: the member list of a space, or a log in it, has a new entry. Whoever listens to the space
    /// hears it. With `revoked`: somebody may not read there any more, and his devices hear it
    /// ([`DerivedEvent::audience`]), so they ask why and forget the space.
    Space(SpaceId),
    /// Somebody was let into a space (`log_appended`). His devices do not listen to it, because they do not know it
    /// yet, so the event goes to them ([`DerivedEvent::audience`]).
    LetIn(SpaceId),
    /// A space has a new newest head (`head_changed`). Whoever listens to the space hears it.
    Head {
        /// The space.
        space: SpaceId,
        /// The number of the head.
        number: HeadNumber,
    },
    /// A space key's new epoch (`key_epoch`).
    SpaceKey {
        /// The space.
        space: SpaceId,
        /// The new epoch.
        epoch: Epoch,
    },
    /// A group key's new epoch (`key_epoch`).
    GroupKey {
        /// The group.
        group: UserGroupId,
        /// The new epoch.
        epoch: Epoch,
    },
    /// A sealed key has come (`key_arrived`).
    KeyArrived {
        /// Where its reader looks. A device hears no more than that.
        at: KeysAt,
        /// Who opens it.
        to: KeyPeople,
    },
    /// Somebody waits for a sealed key (`key_awaited`).
    KeyAwaited {
        /// Where whoever has the key asks who misses it. A device hears no more than that.
        at: KeysAt,
        /// Who may bring it.
        from: KeyPeople,
    },
    /// The new policy epoch (`policy_changed`).
    Policy(PolicyEpoch),
    /// Where a device answers the other devices of the same person (`peer_online`). The device signed
    /// it, and it goes on whole: a server that made up an address could not sign it.
    Peer(PeerAddress),
    /// A link was used (`link_used`).
    Link {
        /// The space of the link.
        space: SpaceId,
        /// The link.
        link: PublicLinkId,
        /// How many downloads it has had, this one with it.
        downloads: u64,
    },
}

/// One event derived from a committed entry: the same on every replica, recognized by its index.
///
/// Implements planning/architecture.md section 5.13 ("Where events come from").
///
/// Caller: `Applied::events` of every apply; the node's watcher registry (later).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DerivedEvent {
    /// The kind of event.
    pub kind: EventKind,
    /// The account it is about.
    pub account: AccountId,
    /// The payload.
    pub subject: EventSubject,
    /// Who it reaches. An event that is about a space goes to whoever may read there, and to nobody else of these.
    ///
    /// Example: a space of Anna's company gets a new key, and Carl of another company is a guest in it.
    /// That is one event for the account of the space with [`Audience::AllDevicesOfAccount`], and the
    /// server leaves out whoever may not read the space; and one for the account of Carl, with
    /// [`Audience::MemberDevices`] and Carl.
    pub audience: Audience,
    /// The Raft log index of the entry it was derived from.
    pub index: LogIndex,
}

/// An effect another unit carries out because of a committed entry: it is not a change of the
/// registry. Matched with a wildcard arm outside this crate (the list grows).
///
/// Caller: `Applied::effects`; S9c (a lockdown or a member removal), consumed by S16 (links).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Effect {
    /// The member's links are revoked (their share keys can no longer be used).
    RevokeLinksOfMember {
        /// The account.
        account: AccountId,
        /// The member.
        member: MemberId,
    },
}

/// The active devices of `member` of `account`, added to `out`.
fn add_member_devices(
    view: &impl RegistryRead,
    account: &AccountId,
    member: &MemberId,
    out: &mut BTreeSet<DeviceId>,
) -> Result<(), StoreError> {
    for row in view.devices_of_member(account, member)? {
        if row.state == DeviceState::Active {
            out.insert(row.device);
        }
    }
    Ok(())
}

/// The devices an audience reaches, sorted by device id: the ACTIVE devices of the owners and
/// admins ([`Audience::AccountAdmins`]: an owner or an admin in state `active`), of one member, of
/// both without duplicates, of the whole account, or the one device named whatever its state
/// (when it belongs to the account). A revoked or pending device receives nothing through any
/// other audience. At most [`AUDIENCE_DEVICES_MAX`]; a larger audience is
/// [`StoreError::TooLarge`], and a failed read is an error, never an empty audience.
///
/// Implements planning/architecture.md section 5.9 and section 5.13.
///
/// Caller: the node's watcher registry (S33, later), `Fixture` and the tests of S9b to S9d.
pub fn audience_devices(
    view: &impl RegistryRead,
    account: &AccountId,
    audience: &Audience,
) -> Result<Vec<DeviceId>, StoreError> {
    let mut out: BTreeSet<DeviceId> = BTreeSet::new();
    match audience {
        Audience::Device(device) => {
            if let Some(row) = view.device(device)? {
                if row.account == *account {
                    out.insert(row.device);
                }
            }
        }
        Audience::MemberDevices(member) => add_member_devices(view, account, member, &mut out)?,
        Audience::AccountAdmins => add_admin_devices(view, account, &mut out)?,
        Audience::AdminsAndMemberDevices(member) => {
            add_admin_devices(view, account, &mut out)?;
            add_member_devices(view, account, member, &mut out)?;
        }
        Audience::AllDevicesOfAccount => {
            let mut after: Option<DeviceId> = None;
            loop {
                let page = view.devices_page(account, after.as_ref(), PageLimit::MAX)?;
                let done = page.len() < PAGE_MAX;
                after = page.last().map(|row| row.device);
                for row in page {
                    if row.state == DeviceState::Active {
                        out.insert(row.device);
                    }
                }
                if out.len() > AUDIENCE_DEVICES_MAX {
                    return Err(StoreError::TooLarge("audience"));
                }
                if done {
                    break;
                }
            }
        }
    }
    if out.len() > AUDIENCE_DEVICES_MAX {
        return Err(StoreError::TooLarge("audience"));
    }
    Ok(out.into_iter().collect())
}

/// The active devices of the active owners and admins of `account`, added to `out`.
fn add_admin_devices(
    view: &impl RegistryRead,
    account: &AccountId,
    out: &mut BTreeSet<DeviceId>,
) -> Result<(), StoreError> {
    let mut after: Option<MemberId> = None;
    loop {
        let page = view.members_page(account, after.as_ref(), PageLimit::MAX)?;
        let done = page.len() < PAGE_MAX;
        after = page.last().map(|row| row.member);
        for member in page {
            let admin = matches!(member.role, AccountRole::Owner | AccountRole::Admin);
            if admin && member.state == MemberState::Active {
                add_member_devices(view, account, &member.member, out)?;
            }
        }
        if out.len() > AUDIENCE_DEVICES_MAX {
            return Err(StoreError::TooLarge("audience"));
        }
        if done {
            return Ok(());
        }
    }
}
