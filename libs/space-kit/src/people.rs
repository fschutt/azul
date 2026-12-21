//! The people of an account: a log of signed entries that says who is a member, which devices each
//! member has, whether the account is locked down, and which key the recovery code stands for.
//!
//! `people/<number>.json`, one object per entry, numbered from 0. An entry is appended with "only
//! when nothing is there", so two devices never write the same number, and it names the hash of the
//! entry before it. Whoever reads the log checks every signature and every rule again.
//!
//! | entry | who signs it |
//! |---|---|
//! | `found` | the first device, about itself |
//! | `invite` | an owner; a member for a further device of its own |
//! | `join` | the new device, and the key of the invitation |
//! | `remove_member` | an owner, never the last owner |
//! | `remove_device` | an owner; a member for its own device |
//! | `recovery` | an owner, once; to change the code, the key of the old code too |
//! | `lockdown` | an owner's device |
//! | `lockdown_cancel` | the key of the recovery code |

use std::collections::BTreeMap;

use azlin_seams::{hash32, AccountId, DeviceId, Domain, Hash32, MemberId};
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
/// The most members of an account.
const MEMBERS_MAX: usize = 10_000;
/// The most devices of one member.
const DEVICES_MAX: usize = 100;
/// How long an invitation can be used: 7 days.
pub const INVITE_SECS: u64 = 7 * 86_400;

/// What an entry says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum PeopleOp {
    Found { member: String, name: String, keys: PublicKeys },
    Invite { invite: PublicKeys, member: String, name: Option<String>, owner: bool, until: u64 },
    Join { invite: String, keys: PublicKeys },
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
    pub(crate) owner: bool,
    since: u64,
    removed: Option<u64>,
}

/// A device of a member.
#[derive(Clone, Debug)]
pub(crate) struct Device {
    pub(crate) member: MemberId,
    pub(crate) keys: PublicKeys,
    since: u64,
    removed: Option<u64>,
}

#[derive(Clone, Debug)]
struct Invite {
    keys: PublicKeys,
    member: MemberId,
    until: u64,
    open: bool,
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
    last_at: u64,
    pub(crate) members: BTreeMap<MemberId, Member>,
    pub(crate) devices: BTreeMap<DeviceId, Device>,
    invites: BTreeMap<DeviceId, Invite>,
    pub(crate) recovery: Option<PublicKeys>,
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
            last_at: body.at,
            members: BTreeMap::from([(member_id, Member { name: name.clone(), owner: true, since: 0, removed: None })]),
            devices: BTreeMap::from([(device, Device { member: member_id, keys: keys.clone(), since: 0, removed: None })]),
            invites: BTreeMap::new(),
            recovery: None,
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

    /// The hash of the entry `seq` as the drive holds it, for the check against a remembered head.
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
        if body.seq != self.next || unhex::<32>(&key, &body.prev)? != *self.head.as_bytes() || body.at < self.last_at {
            return Err(corrupt(&key, "it does not follow the entry before it"));
        }
        let sig = unb64(&key, &entry.sig)?;
        let second = entry.second.as_deref().map(|text| unb64(&key, text)).transpose()?;
        self.check_signer(&key, &body, &raw, &sig, second.as_deref())?;
        self.apply(&key, &body)?;
        self.head = hash_of(&raw);
        self.last_at = body.at;
        self.next += 1;
        Ok(())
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
        let owner = self.members.get(&device.member).is_some_and(|m| m.owner);
        let allowed = match &body.what {
            PeopleOp::Invite { member, name, owner: as_owner, .. } => {
                let own = *member == hex(device.member.as_bytes()) && name.is_none() && *as_owner == owner;
                owner || own
            }
            PeopleOp::RemoveDevice { device: other } => {
                let other = DeviceId::from_bytes(id16(key, other)?);
                owner || self.devices.get(&other).is_some_and(|d| d.member == device.member)
            }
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

    fn invite(&self, id: &str, at: u64) -> Result<&Invite> {
        let id = DeviceId::from_bytes(id16("an invitation", id)?);
        let invite = self.invites.get(&id).ok_or_else(|| denied("this invitation is not of this account"))?;
        if !invite.open {
            return Err(denied("this code was used already: a code adds one device"));
        }
        if at > invite.until {
            return Err(denied("this code has expired: make a new one"));
        }
        Ok(invite)
    }

    fn apply(&mut self, key: &str, body: &Body) -> Result<()> {
        let seq = self.next;
        match &body.what {
            PeopleOp::Found { .. } => {}
            PeopleOp::Invite { invite, member, name, owner, until } => {
                let id = MemberId::from_bytes(id16(key, member)?);
                match (self.members.get(&id), name) {
                    (Some(m), None) if m.removed.is_none() && m.owner == *owner => {}
                    (None, Some(name)) if self.members.len() < MEMBERS_MAX => {
                        let member = Member { name: name.clone(), owner: *owner, since: seq, removed: None };
                        self.members.insert(id, member);
                    }
                    (None, Some(_)) => return Err(denied(format!("an account has at most {MEMBERS_MAX} members"))),
                    _ => return Err(corrupt(key, "an invitation for a member that is not there, or is there already")),
                }
                let entry = Invite { keys: invite.clone(), member: id, until: *until, open: true };
                self.invites.insert(invite.id()?, entry);
            }
            PeopleOp::Join { invite, keys } => {
                let member = self.invite(invite, body.at)?.member;
                let device = keys.id()?;
                let count = self.devices.values().filter(|d| d.member == member && d.removed.is_none()).count();
                if self.devices.contains_key(&device) || count >= DEVICES_MAX {
                    return Err(denied(format!("a device joins once, and a member has at most {DEVICES_MAX} devices")));
                }
                if self.members.get(&member).is_none_or(|m| m.removed.is_some()) || self.locked_by().is_some() {
                    return Err(denied("nobody joins as a removed member or during a lockdown"));
                }
                self.devices.insert(device, Device { member, keys: keys.clone(), since: seq, removed: None });
                let id = DeviceId::from_bytes(id16(key, invite)?);
                if let Some(invite) = self.invites.get_mut(&id) {
                    invite.open = false;
                }
            }
            PeopleOp::RemoveMember { member } => {
                let id = MemberId::from_bytes(id16(key, member)?);
                let owners = self.members.values().filter(|m| m.owner && m.removed.is_none()).count();
                let gone = self
                    .members
                    .get_mut(&id)
                    .filter(|m| m.removed.is_none())
                    .ok_or_else(|| crate::util::missing("the member"))?;
                if gone.owner && owners <= 1 {
                    return Err(denied("the last owner of an account stays"));
                }
                gone.removed = Some(seq);
                for device in self.devices.values_mut().filter(|d| d.member == id && d.removed.is_none()) {
                    device.removed = Some(seq);
                }
                self.close_invites(|invite| invite.member == id);
            }
            PeopleOp::RemoveDevice { device } => {
                let id = DeviceId::from_bytes(id16(key, device)?);
                let device = self
                    .devices
                    .get_mut(&id)
                    .filter(|d| d.removed.is_none())
                    .ok_or_else(|| crate::util::missing("the device"))?;
                device.removed = Some(seq);
            }
            PeopleOp::Recovery { keys } => {
                keys.id()?;
                self.recovery = Some(keys.clone());
            }
            PeopleOp::Lockdown => {
                if self.locked_by().is_some() {
                    return Err(conflict("the account is locked down already"));
                }
                self.locks.push(Locked { from: seq, to: None, device: DeviceId::from_bytes(id16(key, &body.by)?) });
                // A code made before the lockdown may be in the wrong hands.
                self.close_invites(|_| true);
            }
            PeopleOp::LockdownCancel { .. } => match self.locks.last_mut().filter(|l| l.to.is_none()) {
                Some(lock) => lock.to = Some(seq),
                None => return Err(conflict("the account is not locked down")),
            },
        }
        Ok(())
    }

    fn close_invites(&mut self, which: impl Fn(&Invite) -> bool) {
        for invite in self.invites.values_mut().filter(|i| which(i)) {
            invite.open = false;
        }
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
                at: now().max(self.last_at),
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

fn sign_entry(body: &Body, keys: &SecretKeys, second: Option<&SecretKeys>) -> Result<Vec<u8>> {
    let raw = serde_json::to_vec(body).map_err(|e| corrupt("a new entry", e.to_string()))?;
    let entry = Entry {
        body: b64(&raw),
        sig: b64(&keys.sign(PEOPLE_DOMAIN, &raw)?),
        second: second.map(|k| k.sign(PEOPLE_DOMAIN, &raw).map(|s| b64(&s))).transpose()?,
    };
    serde_json::to_vec(&entry).map_err(|e| corrupt("a new entry", e.to_string()))
}
