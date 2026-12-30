//! The people of an account: a log of signed entries that says who is a member, which devices each
//! member has, which spaces there are, whether the account is locked down, and which key the recovery
//! code stands for.
//!
//! `people/<number>.json`, one object per entry, numbered from 0. An entry is appended with "only
//! when nothing is there", so two devices never write the same number, and it names the hash of the
//! entry before it. Whoever reads the log checks every signature and every rule again, passes over what does not
//! hold, and puts back what was lost, as far as it has read it (`places`).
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
//! | `expire` | anyone: every invitation that is too old ends |
//! | `never` | anyone: the files with these hashes name more entries of this log than there were before this one. So what they name never was, and they do not count |
//!
//! **Versions.** An entry whose `v` is above 1 says one thing only: from here on the account needs programs that know version `v`. An owner signs it.
//! A program that knows less stops there, says so, and changes nothing. All other entries have `v` 1. An account begins with the version [`FORMAT`].
//! Whoever adds an entry, a rule or a form of line that older programs must not pass over raises it, and then this file gets the order that writes
//! such an entry into the accounts that are there. No program writes one today.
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

use std::collections::{BTreeMap, BTreeSet};

use azlin_seams::{hash48, AccountId, DeviceId, Domain, Hash48, MemberId, SpaceId};
use azul_storage::{Drive, DriveError};
use serde::{Deserialize, Serialize};

use crate::{
    guest_lists::{not_shown, About, Hidden, Source, Whom},
    keys::{id16, PublicKeys, SecretKeys},
    places::{self, is_newer, Act, Added, Behind, Fork, Kept, Loose, Fixed, Places, Settles, Side, Step, Two, Unfixed},
    util::{b64, conflict, corrupt, create, denied, hex, now, unb64, unhex, Result, RECORD_LIMIT},
};

const PEOPLE_DOMAIN: Domain = Domain::new("azlin-space-kit-people-v1");
const PEOPLE_HASH: &str = "azlin-space-kit people entry v1";
/// The version of the account that this program knows, and the lowest there is: every account begins with it.
pub(crate) const FORMAT: u32 = 2;
/// The most entries of the log. What is passed over is not counted.
pub(crate) const ENTRIES_MAX: u64 = if cfg!(test) { 700 } else { 100_000 };
/// The last of them are for owners.
pub(crate) const OWNERS_ENTRIES: u64 = if cfg!(test) { 50 } else { 1_000 };
/// The most entries of one plain member, and of one administrator.
const MEMBERS_ENTRIES: u64 = ENTRIES_MAX / 50;
const ADMINISTRATORS_ENTRIES: u64 = ENTRIES_MAX / 4;
/// The most entries `never` of one member who is no owner. They are counted for themselves: whoever writes files that nobody signed makes the others
/// add them.
const SETTLED_MAX: u64 = 2_000;
/// The most open invitations that one member has made.
pub(crate) const OPEN_INVITES_MAX: usize = if cfg!(test) { 8 } else { 100 };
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
    Expire,
    Never { files: Vec<String> },
}

/// Whether an entry with a version above 1 makes this program too old for the account.
enum Newer {
    /// An owner says that the account needs a newer program.
    Yes,
    /// It counts for nothing, and this is why.
    No(DriveError),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Body<W = PeopleOp> {
    v: u32,
    seq: u64,
    prev: String,
    at: u64,
    by: String,
    what: W,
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
    pub(crate) seq: u64,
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
    pub(crate) first: Hash48,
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
    /// Where it is read. From a desk it has only some of the entries, and then what follows from counting all of them is not known here.
    source: Source,
    pub(crate) account: AccountId,
    /// The device that made the account.
    pub(crate) founder: DeviceId,
    pub(crate) next: u64,
    pub(crate) head: Hash48,
    /// The hash after each place, as it was checked.
    hashes: Vec<Hash48>,
    /// The places that were passed over, and those whose entry was refused.
    passed: BTreeSet<u64>,
    refused: BTreeSet<u64>,
    /// The entries that hold, each with whom it is about: a desk shows a guest only some of them.
    pub(crate) abouts: Vec<About>,
    /// How many entries hold, and how many each member signed.
    held: u64,
    wrote: BTreeMap<MemberId, u64>,
    settled: BTreeMap<MemberId, u64>,
    /// What lies behind the last entry that holds.
    behind: Option<Box<Behind<People>>>,
    /// The place where the drive goes on with another history than this device has read. It adds nothing then.
    fork: Option<Fork>,
    /// What the drive did not take back when this device compared the log with it. It adds nothing then, either.
    unfixed: Option<Unfixed>,
    /// The file behind the last entry that made this device compare the whole log with the drive.
    doubted: Option<String>,
    /// Whether this device had copies of the log.
    pub(crate) was_known: bool,
    /// Whether the drive was right, and what this device had read was not, at any time in this run.
    pub(crate) was_wrong: bool,
    /// The copies of this device.
    pub(crate) kept: Kept,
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
    /// The last entry that set one.
    code_set: Option<u64>,
    /// The number of the newest entry that took something away from somebody. What it leaves to do in
    /// the spaces, an owner does.
    pub(crate) taken: Option<u64>,
    /// The number of the newest entry that took from a device the right to act, or a rank from a member.
    pub(crate) lost: Option<u64>,
    /// The files that name a state of this log that never was, each with the number of entries there were.
    never: BTreeMap<String, u64>,
    locks: Vec<Locked>,
}

pub(crate) fn key_of(seq: u64) -> String {
    format!("people/{seq:012}.json")
}

fn hash_of(body: &[u8]) -> Hash48 {
    hash48(PEOPLE_HASH, &[body])
}

/// The entry, the bytes that were signed, and what they say. It may be a kind of entry that this program does not know.
fn parse_entry(key: &str, bytes: &[u8]) -> Result<(Entry, Vec<u8>, Body<serde_json::Value>)> {
    if bytes.len() as u64 > RECORD_LIMIT.max {
        return Err(corrupt(key, "it is too long for an entry"));
    }
    let entry: Entry = serde_json::from_slice(bytes).map_err(|e| corrupt(key, format!("no entry: {e}")))?;
    let raw = unb64(key, &entry.body)?;
    let body = serde_json::from_slice(&raw).map_err(|e| corrupt(key, format!("no entry: {e}")))?;
    Ok((entry, raw, body))
}

impl Places for People {
    fn next(&self) -> u64 {
        self.next
    }

    fn key(&self, place: u64) -> String {
        key_of(place)
    }

    fn counts(&self, place: u64) -> bool {
        place < self.next && !self.passed.contains(&place) && !self.refused.contains(&place)
    }

    fn hash_after(&self, place: u64) -> Option<Hash48> {
        self.head_as_of(place + 1)
    }

    fn passed(&self, most: usize) -> Vec<u64> {
        self.passed.iter().rev().take(most).copied().collect()
    }

    fn pass_over(&mut self, bytes: &[u8]) {
        self.head = places::passed_over(&self.head, bytes);
        self.hashes.push(self.head);
        self.passed.insert(self.next);
        self.next += 1;
    }

    fn back(&mut self, places: usize) {
        for _ in 0..places {
            self.next -= 1;
            self.passed.remove(&self.next);
            self.hashes.pop();
        }
        self.head = self.hashes.last().copied().unwrap_or(Hash48::ZERO);
    }
}

impl People {
    /// The log on `drive`, read and checked from its first entry. `None` when there is none. `kept`: what this device keeps of this account.
    pub(crate) fn load(drive: &dyn Drive, kept: Kept) -> Result<Option<People>> {
        let key = key_of(0);
        let copy = kept.get(&key);
        let there = places::place(drive, &key, RECORD_LIMIT)?;
        let first = match (&there, &copy) {
            (Some(there), Some(copy)) if People::found(&key, there).is_err() => copy,
            (Some(there), _) => there,
            (None, Some(copy)) => copy,
            (None, None) => return Ok(None),
        };
        let mut people = People::found(&key, first)?;
        if let Some(copy) = &copy {
            let known = People { kept: kept.clone(), was_known: true, ..People::found(&key, copy)? };
            if known.account != people.account && !known.has_a_later_place(drive)? {
                // Another account lies there now. What this device keeps is not of it.
                people.refresh(drive)?;
                return Ok(Some(people));
            }
            if there.is_none() && !known.has_a_later_place(drive)? {
                // Somebody took the whole list away, and it is not for this device to bring it back.
                return Err(corrupt(&key, "it is not there any more"));
            }
            people = known.replayed()?;
            people.fix(drive)?;
            people.refresh(drive)?;
            return Ok(Some(people));
        }
        people.kept = kept.for_the_first_time();
        people.kept.put(&key, first)?;
        people.refresh(drive)?;
        people.has_no_damage(drive)?;
        kept.take_over(&people.kept)?;
        people.kept = kept;
        Ok(Some(people))
    }

    /// The log as the desk of another device shows it to a guest. Nothing is kept of it on this device.
    pub(crate) fn load_shown(desk: &dyn Drive) -> Result<Option<People>> {
        let key = key_of(0);
        let Some(first) = places::place(desk, &key, RECORD_LIMIT)? else { return Ok(None) };
        let mut people = People { source: Source::Desk, ..People::found(&key, &first)? };
        people.refresh(desk)?;
        Ok(Some(people))
    }

    /// Whether the drive goes on with another history than this device has read, and nobody can tell which one was first.
    pub(crate) fn is_forked(&self) -> bool {
        self.fork.is_some()
    }

    /// `Ok` when the drive has what this device has read, as far as that was compared.
    pub(crate) fn is_fixed(&self) -> Result<()> {
        places::is_fixed(self.unfixed.as_ref())
    }

    /// Whether one of the places behind the first one is on the drive as this device has read it: then the log is the one that it knows.
    fn has_a_later_place(&self, drive: &dyn Drive) -> Result<bool> {
        for key in (1..).map(key_of) {
            let Some(copy) = self.kept.get(&key) else { break };
            if places::place(drive, &key, RECORD_LIMIT)?.as_ref() == Some(&copy) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// What says that something is wrong before the end of the log: the places behind its last entry with an entry that a device signed which acts, and
    /// that does not follow, or lies behind a gap. `near`: as far as a listing of the next places goes.
    fn signs_of_damage(&self, drive: &dyn Drive, near: bool) -> Result<Vec<(u64, DeviceId)>> {
        let behind = self.behind.as_deref();
        let mut out: Vec<_> = behind.iter().flat_map(|behind| &behind.loose).map(|device| (self.next, *device)).collect();
        let end = behind.map_or(self.next, |behind| behind.log.next);
        for number in places::behind_a_gap(drive, "people/", end, near, key_of)? {
            let bytes = places::place(drive, &key_of(number), RECORD_LIMIT)?;
            out.extend(bytes.and_then(|bytes| self.signed_here(number, &bytes)).map(|entry| (end, entry.by)));
        }
        Ok(out)
    }

    /// The damage as an error, when the drive shows one.
    pub(crate) fn has_no_damage(&self, drive: &dyn Drive) -> Result<()> {
        match self.signs_of_damage(drive, false)?.first() {
            Some((number, device)) => Err(self.damaged(*number, device)),
            None => Ok(()),
        }
    }

    fn damaged(&self, number: u64, device: &DeviceId) -> DriveError {
        let (id, member) = (hex(device.as_bytes()), self.devices.get(device).map(|device| hex(device.member.as_bytes())).unwrap_or_default());
        places::damaged(
            &key_of(number),
            format!("something is missing or was exchanged there, or the device {id} of the member {member} pretends it, by an entry behind it, and has to be removed"),
        )
    }

    /// Whether the entry of `device` behind the end keeps `what` from being added. Whoever signed it is taken out in any case: by the entry `what`
    /// itself, and by an owner as long as it is no owner. Else two members could protect each other.
    fn is_held_up(&self, what: &PeopleOp, by: &MemberId, device: &DeviceId) -> bool {
        let is_owner = |member: &MemberId| self.members.get(member).is_some_and(Member::is_owner);
        let member = self.devices.get(device).map(|device| device.member);
        let takes_out = matches!(what, PeopleOp::RemoveMember { .. } | PeopleOp::RemoveDevice { .. } | PeopleOp::Rank { .. } | PeopleOp::Lockdown);
        let by_owner = takes_out && is_owner(by) && !member.is_some_and(|member| is_owner(&member));
        !by_owner && !self.taken_out(what).contains(device)
    }

    /// This log with the places that this device has copies of. Ends with the last entry that holds.
    fn replayed(&self) -> Result<People> {
        let mut people = self.clone();
        let passed = places::replay(&mut people, &self.kept, u64::MAX, &mut People::judge)?;
        people.back(passed);
        Ok(people)
    }

    /// Compares what this device has read with the drive, and puts back there what is damaged or gone, or takes what the drive has ([`places::fix`]).
    fn fix(&mut self, drive: &dyn Drive) -> Result<()> {
        let key = key_of(0);
        let Some(first) = self.kept.get(&key) else { return Ok(()) };
        let start = People { kept: self.kept.clone(), ..People::found(&key, &first)? };
        let mut unfixed = None;
        if places::place(drive, &key, RECORD_LIMIT)?.as_ref() != Some(&first) {
            unfixed = places::put_back(drive, &key, &first).err().map(|why| Unfixed::now(&key, why));
        }
        let fixed = places::fix("people", (&start, self), drive, &self.kept, &mut People::judge, &People::words)?;
        self.fork = None;
        match fixed {
            Fixed::Whole => {}
            Fixed::Refused(left) => unfixed = unfixed.or(Some(left)),
            Fixed::Theirs(people) => *self = People { was_known: self.was_known, was_wrong: true, doubted: self.doubted.take(), ..people },
            Fixed::Open(fork) => self.fork = Some(fork),
        }
        self.unfixed = unfixed;
        Ok(())
    }

    /// Two histories of the list, for the choice between them.
    fn words(two: &Two<'_, People>) -> [Side; 2] {
        let read = |entries: &[Vec<u8>]| -> Vec<(DeviceId, Option<PeopleOp>)> {
            let entry = |bytes: &Vec<u8>| {
                let (_, _, body) = parse_entry("", bytes).ok()?;
                let by = DeviceId::from_bytes(id16("", &body.by).ok()?);
                Some((by, (body.v == 1).then(|| serde_json::from_value::<PeopleOp>(body.what).ok()).flatten()))
            };
            // The code alone signs the end of a lockdown: that is nobody's word.
            entries.iter().filter_map(entry).filter(|(_, what)| !matches!(what, Some(PeopleOp::LockdownCancel { .. }))).collect()
        };
        let (mine, theirs) = (read(&two.my_entries), read(&two.their_entries));
        // The device that was there before the two parted, and let this one in, or let the one in that did.
        let root = |entries: &[(DeviceId, Option<PeopleOp>)], own: &People, by: &DeviceId| {
            let mut at = *by;
            for _ in 0..entries.len() {
                if two.before.devices.contains_key(&at) {
                    break;
                }
                let invite = entries.iter().find_map(|(id, what)| match what {
                    Some(PeopleOp::Join { invite, .. }) if *id == at => own.invite_of(invite).ok(),
                    _ => None,
                });
                let Some(invite) = invite else { break };
                at = invite.by;
            }
            at
        };
        let member_of = |own: &People, device: &DeviceId| own.devices.get(device).map(|device| device.member);
        let rank = |people: &People, member: &MemberId| people.members.get(member).filter(|m| m.removed.is_none()).map(Member::rank);
        let acts = |entries: &[(DeviceId, Option<PeopleOp>)], own: &People, other: &People| -> Vec<Act> {
            let act = |(by, what): &(DeviceId, Option<PeopleOp>)| {
                let (member, root) = (member_of(own, by), root(entries, own, by));
                let before = member.and_then(|member| rank(two.before, &member));
                let now = member.and_then(|member| rank(other, &member));
                let changed = |id: &str, to: Rank| {
                    let had = id16("", id).ok().and_then(|id| rank(two.before, &MemberId::from_bytes(id))).unwrap_or(Rank::Member);
                    had.cmp(&to)
                };
                let (takes, gives) = match what {
                    Some(PeopleOp::RemoveMember { member }) => (Some(member.clone()), None),
                    Some(PeopleOp::RemoveDevice { device }) => (Some(device.clone()), None),
                    Some(PeopleOp::Rank { member, rank }) => match changed(member, *rank) {
                        std::cmp::Ordering::Greater => (Some(member.clone()), None),
                        std::cmp::Ordering::Less => (None, Some(member.clone())),
                        std::cmp::Ordering::Equal => (None, None),
                    },
                    // Whoever joins has it from the one who made the code.
                    Some(PeopleOp::Join { .. }) => (None, Some(hex(by.as_bytes()))),
                    _ => (None, None),
                };
                Act {
                    by: [Some(hex(by.as_bytes())), Some(hex(root.as_bytes())), member.map(|member| hex(member.as_bytes()))].into_iter().flatten().collect(),
                    is_heavy: before == Some(Rank::Owner),
                    // The member, or the device that he had when the two parted, is out by the other one, or has a lower rank there.
                    is_out: member.is_none() || !other.is_active(&root, other.next) || before.is_some_and(|before| now.is_none_or(|now| now < before)),
                    takes,
                    gives,
                    ..Act::default()
                }
            };
            entries.iter().map(act).collect()
        };
        let (my_acts, their_acts) = (acts(&mine, two.mine, two.theirs), acts(&theirs, two.theirs, two.mine));
        let side = |acts: &[Act], own: &People, others: &[Act]| {
            // Nobody can say again that the code is another one, and its owner relies on the one that he has.
            let grade = if own.code_set_since(two.first) { 2 } else { u8::from(own.lost.is_some_and(|lost| lost >= two.first)) };
            Side { is_there: !acts.is_empty(), said: places::weigh(acts, others), disputed: Settles::Nobody, key: 0, has_first: false, grade, hash: Hash48::ZERO }
        };
        [side(&my_acts, two.mine, &their_acts), side(&their_acts, two.theirs, &my_acts)]
    }

    /// Another window of this device has found out that the drive had the right list, and what it had read was not: then the copies are other ones than
    /// what this one goes by. It begins anew with them.
    fn follow_other_windows(&mut self, drive: &dyn Drive) -> Result<()> {
        let Some(last) = self.next.checked_sub(1).filter(|last| *last > 0 && self.kept.has(&key_of(*last))) else { return Ok(()) };
        let hash = self.kept.get(&key_of(last)).and_then(|bytes| parse_entry("", &bytes).ok()).map(|(_, raw, _)| hash_of(&raw));
        if hash != Some(self.head) {
            let kept = self.kept.clone();
            *self = People::load(drive, kept)?.ok_or_else(|| corrupt(&key_of(0), "it is not there any more"))?;
            self.was_wrong = true;
        }
        Ok(())
    }

    /// Whether `what` changes anything, and takes something: only that is said again.
    pub(crate) fn is_to_say_again(&self, what: &PeopleOp) -> bool {
        let member = |id: &str| id16("", id).ok().and_then(|id| self.members.get(&MemberId::from_bytes(id))).filter(|member| member.removed.is_none());
        let device = |id: &str| id16("", id).ok().map(DeviceId::from_bytes);
        match what {
            PeopleOp::Space { space, tag, .. } => !self.tags.contains_key(tag) && id16("", space).is_ok_and(|id| !self.spaces.contains_key(&SpaceId::from_bytes(id))),
            PeopleOp::Rank { member: id, rank } => member(id).is_some_and(|member| member.rank() > *rank),
            PeopleOp::RemoveMember { member: id } => member(id).is_some(),
            PeopleOp::RemoveDevice { device: id } => device(id).and_then(|id| self.devices.get(&id)).is_some_and(|device| device.removed.is_none()),
            PeopleOp::Withdraw { invite } => self.invite_of(invite).is_ok_and(|invite| invite.state == InviteState::Open),
            _ => false,
        }
    }

    /// Settles a fork with the word of an owner, when nobody else has one there ([`places::choose`]).
    pub(crate) fn settle_fork(&mut self, drive: &dyn Drive, keys: &SecretKeys) -> Result<()> {
        let Some(fork) = self.fork.as_ref().filter(|fork| fork.settles == Settles::Heaviest) else { return Ok(()) };
        // An entry that says nothing new: the file that lies there does not count.
        let there = places::place(drive, &fork.key, RECORD_LIMIT)?.unwrap_or_default();
        self.append(drive, &PeopleOp::Never { files: vec![places::file_hash(&there)] }, keys, None)
    }

    /// Takes the next place as the desk of another device shows it: an entry that holds, or that one is hidden there.
    fn take_shown(&mut self, bytes: &[u8]) -> Result<Step> {
        if let Some(hidden) = Hidden::decode(bytes) {
            self.head = hidden.hash;
            self.hashes.push(self.head);
            self.next += 1;
            return Ok(Step::Held);
        }
        let key = key_of(self.next);
        match self.take(bytes) {
            Ok(None) => Ok(Step::Held),
            Err(e) if is_newer(&e) => Err(e),
            Ok(Some(_)) | Err(_) => Err(not_shown(&key)),
        }
    }

    /// Judges the bytes of the next place, and applies them when they hold.
    fn judge(&mut self, bytes: &[u8]) -> Result<Step> {
        match self.source {
            Source::Drive => {}
            Source::Desk => return self.take_shown(bytes),
        }
        match self.take(bytes) {
            Ok(None) => Ok(Step::Held),
            Ok(Some(_)) => Ok(Step::Refused),
            Err(e) if is_newer(&e) => Err(e),
            Err(_) => Ok(match self.signed_here(self.next, bytes) {
                Some(entry) if entry.prev != self.head => Step::Loose(entry),
                _ => Step::Passed,
            }),
        }
    }

    /// The entry in `bytes`, when a device that may act signed it for the place `number`.
    fn signed_here(&self, number: u64, bytes: &[u8]) -> Option<Loose> {
        let key = key_of(number);
        let (entry, raw, body) = parse_entry(&key, bytes).ok().filter(|(_, _, body)| body.seq == number)?;
        let (by, _) = self.signer(&key, &body.by, &raw, &unb64(&key, &entry.sig).ok()?).ok()?;
        Some(Loose { by, prev: Hash48::from_bytes(unhex::<48>(&key, &body.prev).ok()?), hash: hash_of(&raw) })
    }

    /// The device that signed `raw`, which may act now, and its member.
    fn signer(&self, key: &str, by: &str, raw: &[u8], sig: &[u8]) -> Result<(DeviceId, MemberId)> {
        let id = DeviceId::from_bytes(id16(key, by)?);
        let device = self.devices.get(&id).filter(|_| self.is_active(&id, self.next)).ok_or_else(|| corrupt(key, "a device that is not active signed it"))?;
        device.keys.verify(key, PEOPLE_DOMAIN, raw, sig)?;
        Ok((id, device.member))
    }

    fn found(key: &str, bytes: &[u8]) -> Result<People> {
        let (entry, raw, body) = parse_entry(key, bytes)?;
        let Ok(PeopleOp::Found { member, name, keys }) = serde_json::from_value(body.what) else {
            return Err(corrupt(key, "the first entry does not found an account"));
        };
        let device = keys.id()?;
        if body.v != 1 || body.seq != 0 || !body.prev.is_empty() {
            return Err(corrupt(key, "the first entry is not the beginning of a list"));
        }
        keys.verify(key, PEOPLE_DOMAIN, &raw, &unb64(key, &entry.sig)?)?;
        // The founder signed another id than his keys have. An older version made the ids with another hash, and nothing in such an account can be checked here.
        if body.by != hex(device.as_bytes()) {
            return Err(DriveError::Unsupported(String::from(
                "an older version of this program made this account, and this version cannot open it. It has changed nothing",
            )));
        }
        let head = hash_of(&raw);
        let mut account = [0u8; 16];
        account.copy_from_slice(head.as_bytes().get(..16).unwrap_or(&[0; 16]));
        let member_id = MemberId::from_bytes(id16(key, &member)?);
        Ok(People {
            source: Source::Drive,
            account: AccountId::from_bytes(account),
            founder: device,
            next: 1,
            head,
            hashes: vec![head],
            passed: BTreeSet::new(),
            refused: BTreeSet::new(),
            abouts: vec![About { seq: 0, by: Some(member_id), whom: Whom::Everybody }],
            held: 1,
            wrote: BTreeMap::new(),
            settled: BTreeMap::new(),
            behind: None,
            fork: None,
            unfixed: None,
            doubted: None,
            was_known: false,
            was_wrong: false,
            kept: Kept::default(),
            members: BTreeMap::from([(member_id, Member { name, ranks: vec![(0, Rank::Owner)], since: 0, removed: None })]),
            devices: BTreeMap::from([(device, Device { member: member_id, keys, joined: body.at, since: 0, removed: None })]),
            invites: BTreeMap::new(),
            spaces: BTreeMap::new(),
            tags: BTreeMap::new(),
            recovery: None,
            recovery_by: None,
            code_replaced: None,
            code_set: None,
            taken: None,
            lost: None,
            never: BTreeMap::new(),
            locks: Vec::new(),
        })
    }

    /// Where the next entry will be; `None`: there is more to look at than that.
    pub(crate) fn next_key(&self) -> Option<String> {
        (self.fork.is_none() && self.behind.is_none()).then(|| key_of(self.next))
    }

    /// Reads the entries that came since. One request when there are none.
    pub(crate) fn refresh(&mut self, drive: &dyn Drive) -> Result<bool> {
        self.follow_other_windows(drive)?;
        let mut grew = false;
        if self.unfixed.as_ref().is_some_and(Unfixed::is_due) {
            let head = self.head;
            self.fix(drive)?;
            grew = self.head != head;
        }
        if let Some(fork) = &self.fork {
            if places::place(drive, &fork.key, RECORD_LIMIT)? != self.kept.get(&fork.key) {
                return Ok(grew);
            }
            self.fork = None;
        }
        if let Some(behind) = self.behind.take() {
            if behind.is_still_all(drive)? {
                self.behind = Some(behind);
                return Ok(grew);
            }
        }
        grew |= self.read_on(drive)?;
        // Something does not follow. Perhaps this device has passed over damage that another one has fixed since.
        let doubted = self.behind.as_ref().filter(|behind| behind.is_doubted).and_then(|behind| behind.files.first()).map(|(_, bytes)| places::file_hash(bytes));
        if doubted.is_some() && doubted != self.doubted {
            self.doubted = doubted;
            self.fix(drive)?;
            if self.was_wrong && self.fork.is_none() {
                grew |= self.read_on(drive)?;
            }
        }
        Ok(grew)
    }

    /// What the device `me` said in entries that were lost because the drive was right, as far as it can be said again, each with its key among the
    /// copies.
    pub(crate) fn to_say_again(&self, me: &DeviceId) -> Vec<(String, PeopleOp)> {
        let me = hex(me.as_bytes());
        let again = |bytes: &[u8]| {
            let (_, _, body) = parse_entry("", bytes).ok().filter(|(_, _, body)| body.v == 1 && body.by == me)?;
            serde_json::from_value::<PeopleOp>(body.what).ok()
        };
        let mut out = Vec::new();
        for (key, bytes) in self.kept.lost("people") {
            match again(&bytes) {
                Some(what) => out.push((key, what)),
                None => {
                    // drop: the next look finds the file again and reads nothing from it, either
                    let _ = self.kept.forget(&key);
                }
            }
        }
        out
    }

    /// Takes away what this device `me` signed for a history that was not the right one ([`places::take_back`]).
    pub(crate) fn take_back(&mut self, drive: &dyn Drive, me: &DeviceId) -> Result<()> {
        let me = hex(me.as_bytes());
        let is_mine = |bytes: &[u8]| parse_entry("", bytes).is_ok_and(|(_, _, body)| body.by == me);
        let behind = self.behind.as_deref();
        if self.was_known && self.fork.is_none() && places::take_back(self, behind, "people/", (drive, &self.kept), is_mine)? {
            self.read_on(drive)?;
        }
        Ok(())
    }

    fn read_on(&mut self, drive: &dyn Drive) -> Result<bool> {
        let kept = self.kept.clone();
        let (grew, behind) = places::read_on(self, drive, &kept, &mut People::judge)?;
        self.behind = behind.map(Box::new);
        Ok(grew)
    }

    /// Takes the entry of the next place. An error: it is none for this place, or the account needs a newer program, and nothing was changed. A text
    /// for one that is signed and follows, and is refused: the log goes on behind it, and nothing else was changed.
    fn take(&mut self, bytes: &[u8]) -> Result<Option<DriveError>> {
        let key = key_of(self.next);
        let (entry, raw, body) = parse_entry(&key, bytes)?;
        if self.held >= ENTRIES_MAX {
            return Err(corrupt(&key, format!("the log has more than {ENTRIES_MAX} entries")));
        }
        if body.seq != self.next || unhex::<48>(&key, &body.prev)? != *self.head.as_bytes() {
            return Err(corrupt(&key, "it does not follow the entry before it"));
        }
        let sig = unb64(&key, &entry.sig)?;
        let second = entry.second.as_deref().map(|text| unb64(&key, text)).transpose()?;
        let by = body.by.clone();
        let what = serde_json::from_value::<PeopleOp>(body.what);
        let refused = match (body.v, what) {
            // Another key than that of a device which acts signs these. Such an entry holds, or is none.
            (1, Ok(what @ (PeopleOp::Found { .. } | PeopleOp::Join { .. } | PeopleOp::LockdownCancel { .. }))) => {
                self.check_own_key(&key, &what, &by, body.at, &raw, (&sig, second.as_deref()))?;
                self.apply(&key, &what, &by, body.at)?;
                self.held += 1;
                None
            }
            (v, what) => {
                let (_, member) = self.signer(&key, &by, &raw, &sig)?;
                // The hash does not hold the second signature. So an entry without the right one is none, and not one that is refused: else whoever
                // takes it away changes what the entry does, and nobody sees it.
                match (&self.recovery, &what, &second) {
                    (Some(old), Ok(PeopleOp::Recovery { .. }), Some(second)) if v == 1 => old.verify(&key, PEOPLE_DOMAIN, &raw, second)?,
                    (Some(_), Ok(PeopleOp::Recovery { .. }), None) if v == 1 => return Err(corrupt(&key, "the old recovery code did not sign it")),
                    (_, _, Some(_)) => return Err(corrupt(&key, "it has a signature that belongs to nothing")),
                    _ => {}
                }
                match self.counted(&member, matches!(&what, Ok(PeopleOp::Never { .. }))) {
                    Err(why) => Some(why),
                    Ok(()) if v != 1 => match self.needs_newer(v, &member) {
                        Newer::Yes => {
                            return Err(DriveError::Unsupported(String::from(
                                "a newer version of this program is used in this account: update this one. It has changed nothing",
                            )))
                        }
                        Newer::No(why) => Some(why),
                    },
                    Ok(()) => match what {
                        Err(_) => Some(denied("this program does not know this kind of entry: update it")),
                        Ok(what) => self
                            .check_right(&key, &what, &member, body.at)
                            .and_then(|()| self.apply(&key, &what, &by, body.at))
                            .err(),
                    },
                }
            }
        };
        self.head = hash_of(&raw);
        self.hashes.push(self.head);
        if refused.is_some() {
            self.refused.insert(self.next);
        }
        self.next += 1;
        Ok(refused)
    }

    /// Counts an entry of `member`, whatever it says. Refuses one more than that member may add.
    fn counted(&mut self, member: &MemberId, settles: bool) -> Result<()> {
        let rank = self.members.get(member).map_or(Rank::Member, Member::rank);
        if settles {
            let settled = self.settled.entry(*member).or_default();
            if rank != Rank::Owner && *settled >= SETTLED_MAX {
                return Err(denied("this member has settled too many files that nobody signed: an owner does it"));
            }
            *settled += 1;
            return Ok(());
        }
        if rank != Rank::Owner {
            // Whoever fills the log takes nobody the last entries: with them an owner takes him out.
            if self.is_nearly_full() {
                return Err(denied("the log of the account is nearly full: only an owner writes in it"));
            }
            let most = if rank == Rank::Administrator { ADMINISTRATORS_ENTRIES } else { MEMBERS_ENTRIES };
            if self.wrote.get(member).is_some_and(|wrote| *wrote >= most) {
                return Err(denied(format!("this member has changed the account {most} times, which is the most there can be: an owner does it")));
            }
        }
        self.held += 1;
        *self.wrote.entry(*member).or_default() += 1;
        Ok(())
    }

    /// What an entry of `member` says that has the version `v`, above 1.
    fn needs_newer(&self, v: u32, member: &MemberId) -> Newer {
        if v <= FORMAT || !self.members.get(member).is_some_and(Member::is_owner) {
            return Newer::No(denied("only an owner of the account raises its version"));
        }
        Newer::Yes
    }

    /// The hash of the newest entry when the log had `len` entries.
    pub(crate) fn head_as_of(&self, len: u64) -> Option<Hash48> {
        self.hashes.get(usize::try_from(len.checked_sub(1)?).ok()?).copied()
    }

    /// The signatures of an entry that no device signs which acts already.
    fn check_own_key(&self, key: &str, what: &PeopleOp, by: &str, at: u64, raw: &[u8], (sig, second): (&[u8], Option<&[u8]>)) -> Result<()> {
        match what {
            PeopleOp::Join { invite, keys } => {
                if by != hex(keys.id()?.as_bytes()) {
                    return Err(corrupt(key, "a device joins for itself"));
                }
                keys.verify(key, PEOPLE_DOMAIN, raw, sig)?;
                let invite = self.invite(invite, at)?;
                let by_owner = self.devices.get(&invite.by).and_then(|device| self.members.get(&device.member)).is_some_and(Member::is_owner);
                if self.is_nearly_full() && !by_owner {
                    return Err(denied("the log of the account is nearly full: only a code of an owner lets somebody in"));
                }
                invite.keys.verify(key, PEOPLE_DOMAIN, raw, second.unwrap_or_default())
            }
            PeopleOp::LockdownCancel { .. } if second.is_none() => {
                let recovery = self.recovery.as_ref().ok_or_else(|| corrupt(key, "the account has no recovery code"))?;
                recovery.verify(key, PEOPLE_DOMAIN, raw, sig)
            }
            _ => Err(corrupt(key, "an account is founded once")),
        }
    }

    /// Whether `member`, whose device signed the entry, may do what it says.
    fn check_right(&self, key: &str, what: &PeopleOp, member: &MemberId, at: u64) -> Result<()> {
        let rank = self.members.get(member).map_or(Rank::Member, Member::rank);
        let owner = rank == Rank::Owner;
        // What an administrator does to somebody, it does to a plain member only.
        let over = |member: &MemberId| rank == Rank::Administrator && self.members.get(member).is_some_and(|m| m.rank() == Rank::Member);
        let allowed = match what {
            // A device of somebody is let in by that one alone: it is him in everything that is signed.
            PeopleOp::Invite { member: whose, name, .. } => match name {
                Some(_) => rank > Rank::Member,
                None => *whose == hex(member.as_bytes()),
            },
            // They end what has ended, and say what everybody can count.
            PeopleOp::Expire | PeopleOp::Never { .. } => true,
            PeopleOp::Withdraw { invite } => {
                let invite = self.invite_of(invite)?;
                let maker = self.devices.get(&invite.by).map(|d| d.member);
                owner || invite.member == *member || maker == Some(*member) || over(&invite.member) || invite.is_over(at)
            }
            PeopleOp::RemoveDevice { device: other } => {
                let other = DeviceId::from_bytes(id16(key, other)?);
                owner || self.devices.get(&other).is_some_and(|d| d.member == *member || over(&d.member))
            }
            PeopleOp::RemoveMember { member: other } => owner || over(&MemberId::from_bytes(id16(key, other)?)),
            _ => owner,
        };
        if allowed {
            Ok(())
        } else {
            Err(denied("only an owner of the account does this"))
        }
    }

    /// Whether only owners add entries now.
    pub(crate) fn is_nearly_full(&self) -> bool {
        self.held >= ENTRIES_MAX - OWNERS_ENTRIES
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

    /// Applies an entry, whole or not at all.
    fn apply(&mut self, key: &str, what: &PeopleOp, by: &str, at: u64) -> Result<()> {
        let seq = self.next;
        match what {
            PeopleOp::Found { .. } => {}
            PeopleOp::Invite { invite, member, name, until, with_keys } => {
                let invite_id = invite.id()?;
                if *until > at.saturating_add(INVITE_SECS) {
                    return Err(corrupt(key, "an invitation lasts seven days at most"));
                }
                if self.invites.contains_key(&invite_id) || self.devices.contains_key(&invite_id) {
                    return Err(corrupt(key, "the key of an invitation is used once"));
                }
                let id = MemberId::from_bytes(id16(key, member)?);
                let by = DeviceId::from_bytes(id16(key, by)?);
                let maker = |device: &DeviceId| self.devices.get(device).map(|device| device.member);
                let open = self.invites.values().filter(|i| i.state == InviteState::Open && maker(&i.by) == maker(&by)).count();
                if open >= OPEN_INVITES_MAX && self.source == Source::Drive {
                    return Err(denied(format!("a member has at most {OPEN_INVITES_MAX} join codes that nobody has used: take some back first")));
                }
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
                    by,
                    made: at,
                    until: *until,
                    seq,
                    with_keys: *with_keys,
                    state: InviteState::Open,
                };
                self.invites.insert(invite_id, entry);
            }
            PeopleOp::Join { invite, keys } => {
                let member = self.invite(invite, at)?.member;
                let device = keys.id()?;
                let count = self.devices.values().filter(|d| d.member == member && d.removed.is_none()).count();
                if self.devices.contains_key(&device) || self.invites.contains_key(&device) || count >= DEVICES_MAX {
                    return Err(denied(format!("a device joins once, and a member has at most {DEVICES_MAX} devices")));
                }
                if self.members.get(&member).is_none_or(|m| m.removed.is_some()) || self.locked_by().is_some() {
                    return Err(denied("nobody joins as a removed member or during a lockdown"));
                }
                self.devices.insert(device, Device { member, keys: keys.clone(), joined: at, since: seq, removed: None });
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
                let record = SpaceRecord { name: name.clone(), first: Hash48::from_bytes(unhex::<48>(key, first)?) };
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
                let is_last = self.has_one_owner();
                let has_joined = self.devices.values().any(|device| device.member == id);
                let before = self.members.get(&id).filter(|m| m.removed.is_none()).ok_or_else(|| crate::util::missing("the member"))?.rank();
                // Else an account could be left with an owner who never comes.
                if *rank > Rank::Member && !has_joined {
                    return Err(denied("this member has not joined yet"));
                }
                if before == Rank::Owner && *rank != Rank::Owner && is_last {
                    return Err(denied("the last owner of an account stays one"));
                }
                if before == Rank::Owner && *rank != Rank::Owner {
                    self.end_code_of(&id, seq)?;
                }
                if let Some(member) = self.members.get_mut(&id) {
                    member.ranks.push((seq, *rank));
                }
                if *rank < before {
                    (self.taken, self.lost) = (Some(seq), Some(seq));
                    let devices = &self.devices;
                    let made_by = |device: &DeviceId| devices.get(device).is_some_and(|d| d.member == id);
                    close(&mut self.invites, |invite| invite.member != id && made_by(&invite.by));
                }
            }
            PeopleOp::RemoveMember { member } => {
                let id = MemberId::from_bytes(id16(key, member)?);
                let is_last = self.has_one_owner();
                let gone = self.members.get(&id).filter(|m| m.removed.is_none()).ok_or_else(|| crate::util::missing("the member"))?;
                if gone.is_owner() {
                    if is_last {
                        return Err(denied("the last owner of an account stays"));
                    }
                    self.end_code_of(&id, seq)?;
                }
                if let Some(gone) = self.members.get_mut(&id) {
                    gone.removed = Some(seq);
                }
                (self.taken, self.lost) = (Some(seq), Some(seq));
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
                (self.taken, self.lost) = (Some(seq), Some(seq));
                // Whoever has the device has the codes it made, too.
                close(&mut self.invites, |invite| invite.by == id);
            }
            PeopleOp::Recovery { keys } => {
                keys.id()?;
                let signer = DeviceId::from_bytes(id16(key, by)?);
                self.recovery_by = self.devices.get(&signer).map(|device| device.member);
                self.code_set = Some(seq);
                if self.recovery.replace(keys.clone()).is_some() {
                    self.code_replaced = Some(seq);
                    self.taken = Some(seq);
                }
            }
            PeopleOp::Lockdown => {
                if self.locked_by().is_some() {
                    return Err(conflict("the account is locked down already"));
                }
                if self.recovery.is_none() {
                    return Err(denied("make a recovery code first: only the code cancels a lockdown"));
                }
                (self.taken, self.lost) = (Some(seq), Some(seq));
                self.locks.push(Locked { from: seq, to: None, device: DeviceId::from_bytes(id16(key, by)?) });
                // A code made before the lockdown may be in the wrong hands.
                close(&mut self.invites, |_| true);
            }
            PeopleOp::LockdownCancel { .. } => match self.locks.last_mut().filter(|l| l.to.is_none()) {
                Some(lock) => lock.to = Some(seq),
                None => return Err(conflict("the account is not locked down")),
            },
            PeopleOp::Expire => {
                let is_due = |invite: &Invite| invite.state == InviteState::Open && invite.is_over(at);
                if !self.invites.values().any(is_due) {
                    return Err(conflict("the invitations (none is too old)"));
                }
                self.taken = Some(seq);
                close(&mut self.invites, |invite| invite.is_over(at));
            }
            PeopleOp::Never { files } => {
                if files.is_empty() || files.len() > places::LOOKED_AT_MAX || files.iter().any(|file| unhex::<48>(key, file).is_err()) {
                    return Err(corrupt(key, "it names files as nobody does"));
                }
                for file in files {
                    self.never.entry(file.clone()).or_insert(seq);
                }
            }
        }
        let about = self.about(seq, what, by);
        self.abouts.push(about);
        Ok(())
    }

    /// Whom the entry `what` is about, which was applied.
    fn about(&self, seq: u64, what: &PeopleOp, by: &str) -> About {
        let member = |id: &str| id16("", id).ok().map(MemberId::from_bytes);
        let device = |id: &str| id16("", id).ok().and_then(|id| self.devices.get(&DeviceId::from_bytes(id))).map(|device| device.member);
        let invited = |id: &str| self.invite_of(id).ok().map(|invite| invite.member);
        let whom = match what {
            PeopleOp::Found { .. } | PeopleOp::Never { .. } => Some(Whom::Everybody),
            PeopleOp::Invite { member: id, .. } | PeopleOp::Rank { member: id, .. } | PeopleOp::RemoveMember { member: id } => member(id).map(Whom::Member),
            PeopleOp::Join { invite, .. } | PeopleOp::Withdraw { invite } => invited(invite).map(Whom::Member),
            PeopleOp::RemoveDevice { device: id } => device(id).map(Whom::Member),
            PeopleOp::Space { space, .. } => id16("", space).ok().map(|id| Whom::Space(SpaceId::from_bytes(id))),
            PeopleOp::Recovery { .. } | PeopleOp::Lockdown | PeopleOp::LockdownCancel { .. } => Some(Whom::Lockdown),
            PeopleOp::Expire => Some(Whom::Nobody),
        };
        // (An entry about somebody who is not there was refused above.)
        About { seq, by: device(by), whom: whom.unwrap_or(Whom::Nobody) }
    }

    /// Whether a signed entry says that the file with these bytes names a state of this log, with `named` entries, that never was.
    pub(crate) fn never_was(&self, bytes: &[u8], named: u64) -> bool {
        !self.never.is_empty() && self.never.get(&places::file_hash(bytes)).is_some_and(|there_were| named > *there_were)
    }

    /// Whether the recovery code ends with the rank of the member `id`, who set it.
    pub(crate) fn code_is_of(&self, id: &MemberId) -> bool {
        self.recovery.is_some() && self.recovery_by == Some(*id)
    }

    /// Whether only one owner is left. Each has a device: nobody is one before joining, and the only device of a member stays. A guest is not shown who else
    /// is an owner: there the device that shows the entry has looked.
    fn has_one_owner(&self) -> bool {
        match self.source {
            Source::Drive => self.members.values().filter(|m| m.is_owner() && m.removed.is_none()).count() <= 1,
            Source::Desk => false,
        }
    }

    /// The owner `id` is none from the entry `seq` on: the recovery code that he set ends, or he would open with it what comes after him.
    fn end_code_of(&mut self, id: &MemberId, seq: u64) -> Result<()> {
        if self.recovery_by != Some(*id) {
            return Ok(());
        }
        if self.locked_by().is_some() {
            return Err(denied(
                "the account is locked down, and only the recovery code of this owner ends that. Replace the code first, with the old one, on \
                 the device that locked the account down",
            ));
        }
        (self.recovery, self.recovery_by) = (None, None);
        self.code_replaced = Some(seq);
        Ok(())
    }

    /// The space called what `tag` stands for.
    pub(crate) fn space_tagged(&self, tag: &str) -> Option<SpaceId> {
        self.tags.get(tag).copied()
    }

    /// Whether an open invitation is too old to join with.
    pub(crate) fn has_old_codes(&self) -> bool {
        let now = now();
        self.invites.values().any(|i| i.state == InviteState::Open && i.is_over(now))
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

    fn code_set_since(&self, len: u64) -> bool {
        self.code_replaced_since(len) || self.code_set.is_some_and(|seq| seq >= len)
    }

    /// Whether the rules refuse `what` for now only. The only device of a member who is still here can be taken out once he has another one.
    pub(crate) fn refuses_for_now(&self, what: &PeopleOp) -> bool {
        let PeopleOp::RemoveDevice { device } = what else { return false };
        let member = id16("", device).ok().and_then(|id| self.devices.get(&DeviceId::from_bytes(id))).map(|device| device.member);
        member.is_some_and(|member| self.active_devices(&member).len() == 1)
    }

    /// Whether the account ever was locked down.
    pub(crate) fn was_locked_down(&self) -> bool {
        !self.locks.is_empty()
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
        self.say(drive, what, keys, second)?.done()
    }

    /// [`People::append`] for a caller who has to know whether the rules refused it.
    pub(crate) fn say(&mut self, drive: &dyn Drive, what: &PeopleOp, keys: &SecretKeys, second: Option<&SecretKeys>) -> Result<Added> {
        for _ in 0..32 {
            self.refresh(drive)?;
            if self.fork.is_some() || self.unfixed.is_some() || !places::is_whole(self, drive, &self.kept)? {
                let next = self.next;
                self.fix(drive)?;
                if self.next != next {
                    continue;
                }
            }
            // Behind a hole nobody else would read it.
            self.is_fixed()?;
            let by = self.devices.get(&keys.id).map_or(MemberId::from_bytes([0; 16]), |device| device.member);
            if let Some(fork) = self.fork.take() {
                if fork.settles != Settles::Heaviest || !self.members.get(&by).is_some_and(Member::is_owner) {
                    let refused = places::forked(&fork);
                    self.fork = Some(fork);
                    return Err(refused);
                }
                // With what he adds now this history has the word of an owner, and the other one has none.
                if let Some(left) = places::impose(self, fork.first, drive, &self.kept) {
                    (self.fork, self.unfixed) = (Some(fork), Some(left));
                    return self.is_fixed().map(|()| Added::Done);
                }
                self.read_on(drive)?;
            }
            self.take_back(drive, &keys.id)?;
            if let Some((number, device)) = self.signs_of_damage(drive, true)?.iter().find(|(_, device)| self.is_held_up(what, &by, device)) {
                return Err(self.damaged(*number, device));
            }
            let after = self.behind.as_ref().map_or(&*self, |behind| &behind.log).clone();
            let mut after = People { kept: self.kept.clone(), ..after };
            let body = Body { v: 1, seq: after.next, prev: hex(after.head.as_bytes()), at: now(), by: hex(keys.id.as_bytes()), what: what.clone() };
            let (key, bytes) = (key_of(after.next), sign_entry(&body, keys, second)?);
            if let Some(refused) = Added::refused(after.take(&bytes))? {
                return Ok(refused);
            }
            if places::add(drive, &key, &bytes)? {
                // Without a copy it is not known here: then the next look reads it, and until then it is an error.
                let behind = self.behind.take();
                behind.iter().flat_map(|behind| &behind.files).try_for_each(|(key, bytes)| self.kept.put(key, bytes))?;
                self.kept.put(&key, &bytes)?;
                *self = after;
                return Ok(Added::Done);
            }
        }
        Err(conflict("the account (it kept changing)"))
    }

    /// The devices that may not act any more after the entry `what`.
    fn taken_out(&self, what: &PeopleOp) -> Vec<DeviceId> {
        let goes = |(id, device): &(&DeviceId, &Device)| match what {
            PeopleOp::RemoveMember { member } => *member == hex(device.member.as_bytes()),
            PeopleOp::RemoveDevice { device } => *device == hex(id.as_bytes()),
            _ => false,
        };
        self.devices.iter().filter(goes).map(|(id, _)| *id).collect()
    }
}

/// Ends the open invitations `which` names.
fn close(invites: &mut BTreeMap<DeviceId, Invite>, which: impl Fn(&Invite) -> bool) {
    for invite in invites.values_mut().filter(|i| i.state == InviteState::Open && which(i)) {
        invite.state = InviteState::Closed;
    }
}

fn sign_entry<W: Serialize>(body: &Body<W>, keys: &SecretKeys, second: Option<&SecretKeys>) -> Result<Vec<u8>> {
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
