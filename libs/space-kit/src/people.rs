//! The people of an account: a log of signed entries that says who is a member, which devices each
//! member has, which spaces there are, whether the account is locked down, and which key the recovery
//! code stands for.
//!
//! `people/<number>.json`, one object per entry, numbered from 0. An entry is appended with "only
//! when nothing is there", so two devices never write the same number, and it names the hash of the
//! entry before it. Whoever reads the log checks every signature and every rule again.
//!
//! | entry | who signs it |
//! |---|---|
//! | `found` | the first device, about itself |
//! | `invite` | an owner; an administrator for a new member; a member for a further device of its own |
//! | `join` | the new device, and the key of the invitation |
//! | `withdraw` | takes an invitation back: an owner, its maker, the member it is for; an administrator when it is for a plain member; anyone when it is too old |
//! | `space` | an owner: a space, with the hash of the first entry of its chain |
//! | `rank` | an owner: makes a member an owner, an administrator or a plain member, never the last owner anything else. A lower rank ends the open invitations it made for others |
//! | `remove_member` | an owner, never the last owner; an administrator for a plain member. Ends the open invitations it made and those for it |
//! | `remove_device` | an owner; an administrator for one of a plain member; a member for its own device; never the last one of a member, who could not come back. Ends the open invitations the device made |
//! | `recovery` | an owner, once; to change the code, the key of the old code too |
//! | `lockdown` | an owner's device |
//! | `lockdown_cancel` | the key of the recovery code |
//!
//! An administrator lets members in and out, and has no say over an owner, over another administrator, over a space or over the recovery code: it
//! makes no code for a device of somebody else, for whoever joins as an owner is one.
//!
//! Entries are judged in the order of the log, so a device that was removed adds none: there is no
//! older state it could name. A time in an entry is the clock of its signer and orders nothing: one
//! wrong clock must not date what the others write. So whoever joins says itself when that is, and could
//! set its clock back: an invitation that is too old ends for good only when a device writes that
//! (`withdraw`). Every device does so for all of them when it connects and when it lists spaces or codes.
//! One that was made in the future is taken by nobody and ended by nobody: a clock is wrong, and it may be
//! one's own.

use std::collections::BTreeMap;

use azlin_seams::{hash32, AccountId, DeviceId, Domain, Hash32, MemberId, SpaceId};
use azul_storage::Drive;
use serde::{Deserialize, Serialize};

use crate::{
    keys::{id16, PublicKeys, SecretKeys},
    util::{b64, conflict, corrupt, create, denied, hex, now, read, unb64, unhex, Result, RECORD_LIMIT},
};

const PEOPLE_DOMAIN: Domain = Domain::new("azlin-space-kit-people-v1");
const PEOPLE_HASH: &str = "azlin-space-kit people entry v1";
/// The most entries of the log.
const ENTRIES_MAX: u64 = 100_000;
/// The last of them are for owners.
const OWNERS_ENTRIES: u64 = 1_000;
/// The most members of an account, without those who were removed.
const MEMBERS_MAX: usize = 10_000;
/// The most devices of one member.
const DEVICES_MAX: usize = 100;
/// The most spaces of an account.
pub const SPACES_MAX: usize = 100_000;
/// How long an invitation can be used: 7 days.
pub const INVITE_SECS: u64 = 7 * 86_400;
/// How far the clocks of two devices may be apart.
const CLOCK_SECS: u64 = 86_400;

/// What a member may do with the account.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rank {
    /// Its own devices, and nothing else of the account.
    Member,
    /// Lets members in, and plain members out.
    Administrator,
    /// Everything: the ranks, the spaces, the recovery code, a lockdown.
    Owner,
}

/// What an entry says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum PeopleOp {
    Found { member: String, name: String, keys: PublicKeys },
    /// `with_keys`: its package holds the keys of the spaces its member reads.
    Invite { invite: PublicKeys, member: String, name: Option<String>, until: u64, with_keys: bool },
    Join { invite: String, keys: PublicKeys },
    Withdraw { invite: String },
    /// `tag` is the name under a keyed hash, `name` the name sealed, `first` the hash of the first entry
    /// of the chain.
    Space { space: String, tag: String, name: String, first: String },
    Rank { member: String, rank: Rank },
    RemoveMember { member: String },
    RemoveDevice { device: String },
    Recovery { keys: PublicKeys },
    Lockdown,
    LockdownCancel { device: String },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Body {
    v: u32,
    seq: u64,
    prev: String,
    at: u64,
    by: String,
    what: PeopleOp,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    body: String,
    sig: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    second: Option<String>,
}

/// A member of the account.
#[derive(Clone, Debug)]
pub(crate) struct Member {
    /// The name, sealed under the account's name key.
    pub(crate) name: String,
    /// The ranks it was given, each with the number of the entry. Before the first one it is a plain member.
    ranks: Vec<(u64, Rank)>,
    since: u64,
    removed: Option<u64>,
}

/// A device of a member.
#[derive(Clone, Debug)]
pub(crate) struct Device {
    pub(crate) member: MemberId,
    pub(crate) keys: PublicKeys,
    /// When it joined, by its own clock.
    pub(crate) joined: u64,
    since: u64,
    removed: Option<u64>,
}

/// An invitation.
#[derive(Clone, Debug)]
pub(crate) struct Invite {
    pub(crate) keys: PublicKeys,
    /// Who joins with it.
    pub(crate) member: MemberId,
    /// The device that made it.
    pub(crate) by: DeviceId,
    pub(crate) made: u64,
    pub(crate) until: u64,
    /// The number of its entry.
    seq: u64,
    with_keys: bool,
    pub(crate) state: InviteState,
}

impl Member {
    pub(crate) fn rank(&self) -> Rank {
        self.ranks.last().map_or(Rank::Member, |(_, rank)| *rank)
    }

    pub(crate) fn is_owner(&self) -> bool {
        self.rank() == Rank::Owner
    }

    /// The rank when the log had `len` entries.
    pub(crate) fn rank_as_of(&self, len: u64) -> Rank {
        self.ranks.iter().rev().find(|(seq, _)| *seq < len).map_or(Rank::Member, |(_, rank)| *rank)
    }

    /// Whether it was an owner at any time from when the log had `len` entries on.
    pub(crate) fn was_owner_since(&self, len: u64) -> bool {
        self.rank_as_of(len) == Rank::Owner || self.ranks.iter().any(|(seq, rank)| *seq >= len && *rank == Rank::Owner)
    }
}

impl Invite {
    /// Whether nobody joins with it any more at the time `at`.
    pub(crate) fn is_over(&self, at: u64) -> bool {
        at > self.until
    }
}

/// What became of an invitation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InviteState {
    Open,
    Used,
    /// Taken back, or ended with its maker, its member or a lockdown.
    Closed,
}

/// A space of the account.
#[derive(Clone, Debug)]
pub(crate) struct SpaceRecord {
    /// The name, sealed under the account's name key.
    pub(crate) name: String,
    /// The hash of the first entry of its chain.
    pub(crate) first: Hash32,
}

/// A time the account was locked down: the entries `[from, to)`, and the one device that went on.
#[derive(Clone, Debug)]
struct Locked {
    from: u64,
    to: Option<u64>,
    device: DeviceId,
}

/// The state the log gives.
#[derive(Clone, Debug)]
pub(crate) struct People {
    pub(crate) account: AccountId,
    /// The device that made the account.
    pub(crate) founder: DeviceId,
    pub(crate) next: u64,
    pub(crate) head: Hash32,
    /// The hash of each entry, as it was checked.
    hashes: Vec<Hash32>,
    pub(crate) members: BTreeMap<MemberId, Member>,
    pub(crate) devices: BTreeMap<DeviceId, Device>,
    pub(crate) invites: BTreeMap<DeviceId, Invite>,
    pub(crate) spaces: BTreeMap<SpaceId, SpaceRecord>,
    /// The spaces by the keyed hash of their names.
    tags: BTreeMap<String, SpaceId>,
    pub(crate) recovery: Option<PublicKeys>,
    /// Who set it. It ends when that one is no owner any more.
    recovery_by: Option<MemberId>,
    /// The number of the newest entry that put another recovery code in place of one, or ended one.
    code_replaced: Option<u64>,
    /// The number of the newest entry that took something away from somebody. What it leaves to do in
    /// the spaces, an owner does.
    pub(crate) taken: Option<u64>,
    locks: Vec<Locked>,
}

fn key_of(seq: u64) -> String {
    format!("people/{seq:012}.json")
}

fn hash_of(body: &[u8]) -> Hash32 {
    hash32(PEOPLE_HASH, &[body])
}

fn parse_entry(key: &str, bytes: &[u8]) -> Result<(Entry, Vec<u8>, Body)> {
    let entry: Entry = serde_json::from_slice(bytes).map_err(|e| corrupt(key, format!("no entry: {e}")))?;
    let raw = unb64(key, &entry.body)?;
    let body: Body = serde_json::from_slice(&raw).map_err(|e| corrupt(key, format!("no entry: {e}")))?;
    if body.v != 1 {
        return Err(corrupt(key, format!("it is of version {}: update this program", body.v)));
    }
    Ok((entry, raw, body))
}

impl People {
    /// The log on `drive`, read and checked from its first entry. `None` when there is none.
    pub(crate) fn load(drive: &dyn Drive) -> Result<Option<People>> {
        let key = key_of(0);
        let Some(bytes) = read(drive, &key, RECORD_LIMIT)? else {
            return Ok(None);
        };
        let mut people = People::found(&key, &bytes)?;
        people.refresh(drive)?;
        Ok(Some(people))
    }

    fn found(key: &str, bytes: &[u8]) -> Result<People> {
        let (entry, raw, body) = parse_entry(key, bytes)?;
        let PeopleOp::Found { member, name, keys } = &body.what else {
            return Err(corrupt(key, "the first entry does not found an account"));
        };
        let device = keys.id()?;
        if body.seq != 0 || !body.prev.is_empty() || body.by != hex(device.as_bytes()) {
            return Err(corrupt(key, "the first entry is not about its own device"));
        }
        keys.verify(key, PEOPLE_DOMAIN, &raw, &unb64(key, &entry.sig)?)?;
        let head = hash_of(&raw);
        let mut account = [0u8; 16];
        account.copy_from_slice(head.as_bytes().get(..16).unwrap_or(&[0; 16]));
        let member_id = MemberId::from_bytes(id16(key, member)?);
        Ok(People {
            account: AccountId::from_bytes(account),
            founder: device,
            next: 1,
            head,
            hashes: vec![head],
            members: BTreeMap::from([(member_id, Member { name: name.clone(), ranks: vec![(0, Rank::Owner)], since: 0, removed: None })]),
            devices: BTreeMap::from([(device, Device { member: member_id, keys: keys.clone(), joined: body.at, since: 0, removed: None })]),
            invites: BTreeMap::new(),
            spaces: BTreeMap::new(),
            tags: BTreeMap::new(),
            recovery: None,
            recovery_by: None,
            code_replaced: None,
            taken: None,
            locks: Vec::new(),
        })
    }

    /// Reads the entries that came since. One request when there are none.
    pub(crate) fn refresh(&mut self, drive: &dyn Drive) -> Result<bool> {
        let mut grew = false;
        while let Some(bytes) = read(drive, &key_of(self.next), RECORD_LIMIT)? {
            self.take(&bytes)?;
            grew = true;
        }
        Ok(grew)
    }

    /// The hash of the entry `seq` as the drive holds it, for the check against a remembered head. Never for anything that is decided: the
    /// drive could answer another thing than when the entry was checked ([`People::head_as_of`]).
    pub(crate) fn hash_at(drive: &dyn Drive, seq: u64) -> Result<Option<Hash32>> {
        let key = key_of(seq);
        read(drive, &key, RECORD_LIMIT)?
            .map(|bytes| parse_entry(&key, &bytes).map(|(_, raw, _)| hash_of(&raw)))
            .transpose()
    }

    /// Checks one entry and applies it.
    fn take(&mut self, bytes: &[u8]) -> Result<()> {
        let key = key_of(self.next);
        let (entry, raw, body) = parse_entry(&key, bytes)?;
        if self.next >= ENTRIES_MAX {
            return Err(corrupt(&key, format!("the log has more than {ENTRIES_MAX} entries")));
        }
        if body.seq != self.next || unhex::<32>(&key, &body.prev)? != *self.head.as_bytes() {
            return Err(corrupt(&key, "it does not follow the entry before it"));
        }
        let sig = unb64(&key, &entry.sig)?;
        let second = entry.second.as_deref().map(|text| unb64(&key, text)).transpose()?;
        self.check_signer(&key, &body, &raw, &sig, second.as_deref())?;
        self.apply(&key, &body)?;
        self.head = hash_of(&raw);
        self.hashes.push(self.head);
        self.next += 1;
        Ok(())
    }

    /// The hash of the newest entry when the log had `len` entries.
    pub(crate) fn head_as_of(&self, len: u64) -> Option<Hash32> {
        self.hashes.get(usize::try_from(len.checked_sub(1)?).ok()?).copied()
    }

    /// The signatures of an entry, and whether its signer may sign it.
    fn check_signer(&self, key: &str, body: &Body, raw: &[u8], sig: &[u8], second: Option<&[u8]>) -> Result<()> {
        match &body.what {
            PeopleOp::Found { .. } => return Err(corrupt(key, "an account is founded once")),
            PeopleOp::Join { invite, keys } => {
                if body.by != hex(keys.id()?.as_bytes()) {
                    return Err(corrupt(key, "a device joins for itself"));
                }
                keys.verify(key, PEOPLE_DOMAIN, raw, sig)?;
                let invite = self.invite(invite, body.at)?;
                return invite.keys.verify(key, PEOPLE_DOMAIN, raw, second.unwrap_or_default());
            }
            PeopleOp::LockdownCancel { .. } => {
                let recovery = self.recovery.as_ref().ok_or_else(|| corrupt(key, "the account has no recovery code"))?;
                return recovery.verify(key, PEOPLE_DOMAIN, raw, sig);
            }
            _ => {}
        }
        let signer = DeviceId::from_bytes(id16(key, &body.by)?);
        let device = self
            .devices
            .get(&signer)
            .filter(|_| self.is_active(&signer, self.next))
            .ok_or_else(|| corrupt(key, "a device that is not active signed it"))?;
        device.keys.verify(key, PEOPLE_DOMAIN, raw, sig)?;
        let rank = self.members.get(&device.member).map_or(Rank::Member, Member::rank);
        let owner = rank == Rank::Owner;
        // Whoever fills the log takes nobody the last entries: with them an owner takes him out.
        if !owner && self.next >= ENTRIES_MAX - OWNERS_ENTRIES {
            return Err(denied("the log of the account is nearly full: only an owner writes in it"));
        }
        // What an administrator does to somebody, it does to a plain member only.
        let over = |member: &MemberId| rank == Rank::Administrator && self.members.get(member).is_some_and(|m| m.rank() == Rank::Member);
        let allowed = match &body.what {
            // A device of somebody is let in by that one alone: it is him in everything that is signed.
            PeopleOp::Invite { member, name, .. } => match name {
                Some(_) => rank > Rank::Member,
                None => *member == hex(device.member.as_bytes()),
            },
            PeopleOp::Withdraw { invite } => {
                let invite = self.invite_of(invite)?;
                let maker = self.devices.get(&invite.by).map(|d| d.member);
                owner || invite.member == device.member || maker == Some(device.member) || over(&invite.member) || invite.is_over(body.at)
            }
            PeopleOp::RemoveDevice { device: other } => {
                let other = DeviceId::from_bytes(id16(key, other)?);
                owner || self.devices.get(&other).is_some_and(|d| d.member == device.member || over(&d.member))
            }
            PeopleOp::RemoveMember { member } => owner || over(&MemberId::from_bytes(id16(key, member)?)),
            PeopleOp::Recovery { .. } => {
                if let Some(old) = &self.recovery {
                    old.verify(key, PEOPLE_DOMAIN, raw, second.unwrap_or_default())?;
                }
                owner
            }
            _ => owner,
        };
        if allowed {
            Ok(())
        } else {
            Err(denied("only an owner of the account does this"))
        }
    }

    /// The member the invitation with this key is for.
    pub(crate) fn invited(&self, invite: &DeviceId) -> Option<MemberId> {
        self.invites.get(invite).map(|i| i.member)
    }

    fn invite_of(&self, id: &str) -> Result<&Invite> {
        let id = DeviceId::from_bytes(id16("an invitation", id)?);
        self.invites.get(&id).ok_or_else(|| denied("this invitation is not of this account"))
    }

    /// The invitation `id`, when a device can join with it at the time `at`.
    fn invite(&self, id: &str, at: u64) -> Result<&Invite> {
        let invite = self.invite_of(id)?;
        match invite.state {
            InviteState::Open => {}
            InviteState::Used => return Err(denied("this code was used already: a code adds one device")),
            InviteState::Closed => return Err(denied("this code was taken back: ask for a new one")),
        }
        if invite.made > at.saturating_add(CLOCK_SECS) {
            return Err(denied(
                "this code was made at a later time than the clock says: check the clock of this device, and of the one that \
                 made it",
            ));
        }
        if invite.is_over(at) {
            return Err(denied("this code has expired: make a new one"));
        }
        Ok(invite)
    }

    fn apply(&mut self, key: &str, body: &Body) -> Result<()> {
        let seq = self.next;
        match &body.what {
            PeopleOp::Found { .. } => {}
            PeopleOp::Invite { invite, member, name, until, with_keys } => {
                let invite_id = invite.id()?;
                if *until > body.at.saturating_add(INVITE_SECS) {
                    return Err(corrupt(key, "an invitation lasts seven days at most"));
                }
                if self.invites.contains_key(&invite_id) || self.devices.contains_key(&invite_id) {
                    return Err(corrupt(key, "the key of an invitation is used once"));
                }
                let id = MemberId::from_bytes(id16(key, member)?);
                match (self.members.get(&id), name) {
                    (Some(m), None) if m.removed.is_none() => {}
                    (None, Some(name)) if self.members.values().filter(|m| m.removed.is_none()).count() < MEMBERS_MAX => {
                        self.members.insert(id, Member { name: name.clone(), ranks: Vec::new(), since: seq, removed: None });
                    }
                    (None, Some(_)) => return Err(denied(format!("an account has at most {MEMBERS_MAX} members"))),
                    _ => return Err(corrupt(key, "an invitation for a member that is not there, or is there already")),
                }
                let entry = Invite {
                    keys: invite.clone(),
                    member: id,
                    by: DeviceId::from_bytes(id16(key, &body.by)?),
                    made: body.at,
                    until: *until,
                    seq,
                    with_keys: *with_keys,
                    state: InviteState::Open,
                };
                self.invites.insert(invite_id, entry);
            }
            PeopleOp::Join { invite, keys } => {
                let member = self.invite(invite, body.at)?.member;
                let device = keys.id()?;
                let count = self.devices.values().filter(|d| d.member == member && d.removed.is_none()).count();
                if self.devices.contains_key(&device) || self.invites.contains_key(&device) || count >= DEVICES_MAX {
                    return Err(denied(format!("a device joins once, and a member has at most {DEVICES_MAX} devices")));
                }
                if self.members.get(&member).is_none_or(|m| m.removed.is_some()) || self.locked_by().is_some() {
                    return Err(denied("nobody joins as a removed member or during a lockdown"));
                }
                self.devices.insert(device, Device { member, keys: keys.clone(), joined: body.at, since: seq, removed: None });
                let id = DeviceId::from_bytes(id16(key, invite)?);
                if let Some(invite) = self.invites.get_mut(&id) {
                    invite.state = InviteState::Used;
                }
            }
            PeopleOp::Withdraw { invite } => {
                if self.invite_of(invite)?.state != InviteState::Open {
                    return Err(conflict("this invitation (it is over)"));
                }
                self.taken = Some(seq);
                let id = DeviceId::from_bytes(id16(key, invite)?);
                if let Some(invite) = self.invites.get_mut(&id) {
                    invite.state = InviteState::Closed;
                }
            }
            PeopleOp::Space { space, tag, name, first } => {
                let id = SpaceId::from_bytes(id16(key, space)?);
                unhex::<32>(key, tag)?;
                let record = SpaceRecord { name: name.clone(), first: Hash32::from_bytes(unhex::<32>(key, first)?) };
                if self.tags.contains_key(tag) || self.spaces.contains_key(&id) {
                    return Err(conflict("the space (another device made it just now)"));
                }
                if self.spaces.len() >= SPACES_MAX {
                    return Err(denied(format!("an account has at most {SPACES_MAX} spaces")));
                }
                self.tags.insert(tag.clone(), id);
                self.spaces.insert(id, record);
            }
            PeopleOp::Rank { member, rank } => {
                let id = MemberId::from_bytes(id16(key, member)?);
                let owners = self.owners();
                let has_joined = self.devices.values().any(|device| device.member == id);
                let before = self.members.get(&id).filter(|m| m.removed.is_none()).ok_or_else(|| crate::util::missing("the member"))?.rank();
                // Else an account could be left with an owner who never comes.
                if *rank > Rank::Member && !has_joined {
                    return Err(denied("this member has not joined yet"));
                }
                if before == Rank::Owner && *rank != Rank::Owner && owners <= 1 {
                    return Err(denied("the last owner of an account stays one"));
                }
                if before == Rank::Owner && *rank != Rank::Owner {
                    self.end_code_of(&id, seq)?;
                }
                if let Some(member) = self.members.get_mut(&id) {
                    member.ranks.push((seq, *rank));
                }
                if *rank < before {
                    self.taken = Some(seq);
                    let devices = &self.devices;
                    let made_by = |device: &DeviceId| devices.get(device).is_some_and(|d| d.member == id);
                    close(&mut self.invites, |invite| invite.member != id && made_by(&invite.by));
                }
            }
            PeopleOp::RemoveMember { member } => {
                let id = MemberId::from_bytes(id16(key, member)?);
                let owners = self.owners();
                let gone = self.members.get(&id).filter(|m| m.removed.is_none()).ok_or_else(|| crate::util::missing("the member"))?;
                if gone.is_owner() {
                    if owners <= 1 {
                        return Err(denied("the last owner of an account stays"));
                    }
                    self.end_code_of(&id, seq)?;
                }
                if let Some(gone) = self.members.get_mut(&id) {
                    gone.removed = Some(seq);
                }
                self.taken = Some(seq);
                for device in self.devices.values_mut().filter(|d| d.member == id && d.removed.is_none()) {
                    device.removed = Some(seq);
                }
                let devices = &self.devices;
                let made_by = |device: &DeviceId| devices.get(device).is_some_and(|d| d.member == id);
                close(&mut self.invites, |invite| invite.member == id || made_by(&invite.by));
            }
            PeopleOp::RemoveDevice { device } => {
                let id = DeviceId::from_bytes(id16(key, device)?);
                let missing = || crate::util::missing("the device");
                let member = self.devices.get(&id).filter(|d| d.removed.is_none()).ok_or_else(missing)?.member;
                if self.devices.values().filter(|d| d.member == member && d.removed.is_none()).count() < 2 {
                    return Err(denied(
                        "this is the only device of its member, who could not come back: join with another one first, or \
                         remove the member",
                    ));
                }
                self.devices.get_mut(&id).ok_or_else(missing)?.removed = Some(seq);
                self.taken = Some(seq);
                // Whoever has the device has the codes it made, too.
                close(&mut self.invites, |invite| invite.by == id);
            }
            PeopleOp::Recovery { keys } => {
                keys.id()?;
                let signer = DeviceId::from_bytes(id16(key, &body.by)?);
                self.recovery_by = self.devices.get(&signer).map(|device| device.member);
                if self.recovery.replace(keys.clone()).is_some() {
                    self.code_replaced = Some(seq);
                    self.taken = Some(seq);
                }
            }
            PeopleOp::Lockdown => {
                if self.locked_by().is_some() {
                    return Err(conflict("the account is locked down already"));
                }
                self.taken = Some(seq);
                self.locks.push(Locked { from: seq, to: None, device: DeviceId::from_bytes(id16(key, &body.by)?) });
                // A code made before the lockdown may be in the wrong hands.
                close(&mut self.invites, |_| true);
            }
            PeopleOp::LockdownCancel { .. } => match self.locks.last_mut().filter(|l| l.to.is_none()) {
                Some(lock) => lock.to = Some(seq),
                None => return Err(conflict("the account is not locked down")),
            },
        }
        Ok(())
    }

    /// How many owners there are. Each has a device: nobody is one before joining, and the only device of a member stays.
    fn owners(&self) -> usize {
        self.members.values().filter(|m| m.is_owner() && m.removed.is_none()).count()
    }

    /// The owner `id` is none from the entry `seq` on: the recovery code that he set ends, or he would open with it what comes after him.
    fn end_code_of(&mut self, id: &MemberId, seq: u64) -> Result<()> {
        if self.recovery_by != Some(*id) {
            return Ok(());
        }
        if self.locked_by().is_some() {
            return Err(denied("the account is locked down, and only the recovery code of this owner ends that"));
        }
        (self.recovery, self.recovery_by) = (None, None);
        self.code_replaced = Some(seq);
        Ok(())
    }

    /// The space called what `tag` stands for.
    pub(crate) fn space_tagged(&self, tag: &str) -> Option<SpaceId> {
        self.tags.get(tag).copied()
    }

    /// The open invitations that are too old to join with.
    pub(crate) fn too_old(&self) -> Vec<DeviceId> {
        let now = now();
        self.invites.iter().filter(|(_, i)| i.state == InviteState::Open && i.is_over(now)).map(|(id, _)| *id).collect()
    }

    /// The members whose space keys went into an invitation from when the log had `len` entries on,
    /// that nobody joined with and nobody can join with any more.
    pub(crate) fn unused_keys_since(&self, len: u64) -> impl Iterator<Item = MemberId> + '_ {
        let now = now();
        self.invites
            .values()
            .filter(move |i| i.with_keys && i.seq >= len)
            .filter(move |i| i.state == InviteState::Closed || (i.state == InviteState::Open && i.is_over(now)))
            .map(|i| i.member)
    }

    /// Whether a recovery code was replaced from when the log had `len` entries on.
    pub(crate) fn code_replaced_since(&self, len: u64) -> bool {
        self.code_replaced.is_some_and(|seq| seq >= len)
    }

    /// The device that locked the account down, while it is.
    pub(crate) fn locked_by(&self) -> Option<DeviceId> {
        self.locks.last().filter(|l| l.to.is_none()).map(|l| l.device)
    }

    /// Whether `device` was allowed to act when the log had `len` entries.
    pub(crate) fn is_active(&self, device: &DeviceId, len: u64) -> bool {
        let before = |seq: Option<u64>| seq.is_none_or(|seq| seq >= len);
        let Some(d) = self.devices.get(device) else { return false };
        let locked_out = self
            .locks
            .iter()
            .any(|l| l.from < len && before(l.to) && l.device != *device);
        d.since < len && before(d.removed) && !locked_out && self.is_member(&d.member, len)
    }

    /// Whether `device` had joined when the log had `len` entries.
    pub(crate) fn has_joined(&self, device: &DeviceId, len: u64) -> bool {
        self.devices.get(device).is_some_and(|d| d.since < len)
    }

    /// Whether `device` or its member was removed: it comes back with a new code only.
    pub(crate) fn is_removed(&self, device: &DeviceId) -> bool {
        self.devices.get(device).is_some_and(|d| d.removed.is_some() || !self.is_member(&d.member, self.next))
    }

    /// Whether `device` was allowed to act at any time from when the log had `len` entries on.
    pub(crate) fn was_active_since(&self, device: &DeviceId, len: u64) -> bool {
        // It can only begin to be allowed when it joins and when a lockdown ends.
        let begins = self.devices.get(device).map(|d| d.since + 1);
        let ends = self.locks.iter().filter_map(|l| l.to).map(|to| to + 1);
        std::iter::once(len)
            .chain(begins)
            .chain(ends)
            .any(|at| at >= len && self.is_active(device, at))
    }

    /// Whether `member` was a member when the log had `len` entries.
    pub(crate) fn is_member(&self, member: &MemberId, len: u64) -> bool {
        self.members
            .get(member)
            .is_some_and(|m| m.since < len && m.removed.is_none_or(|seq| seq >= len))
    }

    /// The devices of `member` that may act now.
    pub(crate) fn active_devices(&self, member: &MemberId) -> Vec<(DeviceId, PublicKeys)> {
        self.devices
            .iter()
            .filter(|(id, d)| d.member == *member && self.is_active(id, self.next))
            .map(|(id, d)| (*id, d.keys.clone()))
            .collect()
    }

    /// The first entry of a new account, written to `drive`. `Conflict` when another device was
    /// first.
    pub(crate) fn create(drive: &dyn Drive, keys: &SecretKeys, member: MemberId, name: String) -> Result<People> {
        let what = PeopleOp::Found { member: hex(member.as_bytes()), name, keys: keys.public.clone() };
        let body = Body { v: 1, seq: 0, prev: String::new(), at: now(), by: hex(keys.id.as_bytes()), what };
        let bytes = sign_entry(&body, keys, None)?;
        if !create(drive, &key_of(0), &bytes)? {
            return Err(conflict("the account (another device made it just now)"));
        }
        People::found(&key_of(0), &bytes)
    }

    /// Appends `what`, signed by `keys` (and by `second`). The entry is checked here with the rules
    /// every reader applies before it is written. Another device's entry in between is read first
    /// and the append is tried again, so `what` is refused when it no longer fits.
    pub(crate) fn append(
        &mut self,
        drive: &dyn Drive,
        what: &PeopleOp,
        keys: &SecretKeys,
        second: Option<&SecretKeys>,
    ) -> Result<()> {
        for _ in 0..32 {
            self.refresh(drive)?;
            let body = Body {
                v: 1,
                seq: self.next,
                prev: hex(self.head.as_bytes()),
                at: now(),
                by: hex(keys.id.as_bytes()),
                what: what.clone(),
            };
            let bytes = sign_entry(&body, keys, second)?;
            let mut after = self.clone();
            after.take(&bytes)?;
            if create(drive, &key_of(self.next), &bytes)? {
                *self = after;
                return Ok(());
            }
        }
        Err(conflict("the account (it kept changing)"))
    }
}

/// Ends the open invitations `which` names.
fn close(invites: &mut BTreeMap<DeviceId, Invite>, which: impl Fn(&Invite) -> bool) {
    for invite in invites.values_mut().filter(|i| i.state == InviteState::Open && which(i)) {
        invite.state = InviteState::Closed;
    }
}

fn sign_entry(body: &Body, keys: &SecretKeys, second: Option<&SecretKeys>) -> Result<Vec<u8>> {
    let raw = serde_json::to_vec(body).map_err(|e| corrupt("a new entry", e.to_string()))?;
    let entry = Entry {
        body: b64(&raw),
        sig: b64(&keys.sign(PEOPLE_DOMAIN, &raw)?),
        second: second.map(|k| k.sign(PEOPLE_DOMAIN, &raw).map(|s| b64(&s))).transpose()?,
    };
    serde_json::to_vec(&entry).map_err(|e| corrupt("a new entry", e.to_string()))
}

#[cfg(test)]
#[path = "people_test.rs"]
pub(crate) mod people_test;
