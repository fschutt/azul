//! The chain of a space: signed entries that say who holds which role, and which key each epoch of
//! the space has. The rules are those of azlin-spaces (`admit`, `apply`); this module is the form of
//! an entry on a drive and the facts the rules ask for.
//!
//! `s/<space>/c/<number>.json`. The people log names every space with the hash of the first entry of
//! its chain, so nobody brings in a space by writing files. An entry names how many entries the
//! people log had when it was signed. The rules judge the signer as of then, and that number never
//! goes down along a chain. What does not hold is passed over, and what was lost is put back, as in the
//! people log (`places`).
//!
//! A device that is removed from the account could still sign an entry that names an older people
//! log. It is refused as soon as the chain has an entry from after the removal. So whoever removes a
//! member or a device, or locks the account down, writes one into every chain where that device had a
//! say: the end of a role, a new key, or `seen`, which says nothing else. A removal by an owner
//! reaches every space. Between the entry of the removal and that pass a removed device that can write
//! to the drive could still add an entry where it had a say. That is a moment; when the program stopped
//! in between, it is until an owner connects again or a manager opens the space. The audit shows it.
//!
//! | entry | what | rules |
//! |---|---|---|
//! | `create`, `grant`, `revoke`, `rekey` | roles and keys | azlin-spaces |
//! | `sealed` | the index is sealed under the key of this epoch | here: a manager |
//! | `seen` | nothing: the chain has an entry from after a removal | here: a manager, an owner |
//! | `arrived` | files that landed in the moment somebody's right to send ended, each with the hash of its bytes | here: a manager |
//! | `taken` | the notes of these files are used up: they are in the space, are held, are not there, or may not come in | here: a manager |
//! | `link` | a permission link to one document (`documents`): its public key, the document, the right, the end | here: who shares in the space, for a document that was begun |
//! | `link_end` | a link that takes files takes none any more, but those it names with their hash | here: who writes in the space. It counts when a manager or the maker of the link signed it |
//! | `logs` | these logs begin, or were there in version 1. A line of a log is judged as of this entry at least | here: who writes in the space |
//! | `accept` | some lines of a log are gone for good: it goes on with those that are there | here: an owner |
//! | `never` | the files with these hashes, lines of a log, name more entries of this chain than there were before this one: what they name never was | here: who writes in the space, an owner |
//!
//! An entry that names more entries of the people log than there are is not judged: they could still come, and then it could hold. The chain ends before
//! it, for everybody, until one who adds something to the chain has settled it with an entry of the people log (`never`).

use std::collections::{BTreeMap, BTreeSet};

use azlin_keys::DirectoryError;
use azlin_policy::Policy;
use azlin_seams::{
    signing_input, AccountId, AccountKind, AccountRole, ChainSeq, DeviceDirectory, DeviceId, Epoch, GroupId, Hash32,
    KeyId, MemberId, MemberKind, MixedVerifier, RestoreEpoch, SpaceId, UnixTime, VerifyAt, VerifyKey,
};
use azlin_spaces::{
    admit, apply, entry_hash, role_caps, verify_entry, AccountView, Grantee, HistoryMode, Payer, RekeyReason,
    SignerFacts, SpaceEntry, SpaceKind, SpaceOp, SpaceRole, SpaceState, SPACE_CHAIN_DOMAIN,
};
use azul_storage::{Drive, DriveError};
use serde::{Deserialize, Serialize};

use crate::{
    documents::{Right, DOCUMENT_LINKS_MAX},
    keys::{id16, policy, PublicKeys, SecretKeys},
    people::{is_newer, Device, People, PeopleOp, Rank},
    places::{self, Behind, Kept, Places, Step},
    uploads::{name_of, BOXES},
    util::{b64, conflict, corrupt, denied, hex, invalid, now, of_the_drive, unb64, unhex, Result, RECORD_LIMIT},
};

/// An op of a chain in its stored form.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ChainOp {
    Create { manager: String, key: String, uploads: String },
    Grant { member: String, role: String },
    Revoke { member: String },
    /// `index` is the revision the index of the space had: an older one is not taken for it.
    Rekey { epoch: u32, key: String, uploads: String, why: String, index: u64 },
    Sealed { epoch: u32 },
    Seen,
    /// `whose`: the member whose right to send ended, or that of a device of it. `boxes`: where each file lies,
    /// and the hash of its bytes. A file that this member sent, or that came through a link it made, is judged
    /// as of when the people log had `people` entries and this chain `before`: just before the end. A file of
    /// anybody else is judged as of now, noted or not.
    Arrived { whose: String, boxes: BTreeMap<String, String>, people: u64, before: u64 },
    /// `boxes`: whose notes are used up. One that is put there again is judged as of then.
    Taken { boxes: Vec<String> },
    /// `link`: the id of the link. `boxes` as in `Arrived`: files that were there when it ended. The end is the
    /// first such entry of its signer, a second one adds files that landed in that very moment.
    LinkEnd { link: String, boxes: BTreeMap<String, String> },
    /// The logs in these folders begin. None: a space from version 1 has no other old ones than those that were noted.
    Logs { folders: Vec<String> },
    /// The log in the folder `log` goes on with what lies there up to the place `number`, which has the running hash `hash` then.
    Accept { log: String, number: u64, hash: String },
    /// The lines in these files name a state of this chain that never was.
    Never { files: Vec<String> },
    /// A permission link to one document: whoever holds its secret may do `right` there (`documents`). `keys`: its
    /// public keys. `until`: when it is to end, in seconds since 1970; 0: when somebody ends it.
    Link { link: String, doc: String, keys: PublicKeys, right: String, until: u64 },
}

/// A permission link, as the chain says it.
#[derive(Clone, Debug)]
pub(crate) struct Door {
    pub(crate) doc: String,
    pub(crate) keys: PublicKeys,
    pub(crate) right: String,
    pub(crate) until: u64,
    /// Who made it, and with which entry.
    pub(crate) by: MemberId,
    pub(crate) seq: u64,
}

/// How often a state of the people log that is not there is looked for, and how long between: a file server can answer from a moment ago.
pub(crate) const LOOKS: usize = 3;
pub(crate) const LOOK_AGAIN: std::time::Duration = std::time::Duration::from_millis(250);

/// The most files one entry notes: with more of them it would be too long to read.
pub(crate) const NOTED_MAX: usize = 256;
/// The most logs of a space.
const LOGS_MAX: usize = 100_000;
/// The most notes that are open at a time.
const NOTES_MAX: usize = 10_000;

/// The longest id of a link.
const LINK_ID_MAX: usize = 64;

/// Whether a role shares files with links: it reads and writes.
pub(crate) fn shares(role: SpaceRole) -> bool {
    let caps = role_caps(role);
    caps.can_read() && caps.can_write()
}

/// A state of the account and of a space: how many entries the two logs had.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AsOf {
    pub(crate) people: u64,
    pub(crate) chain: u64,
}

/// What ended when a file was noted. The note is about nothing else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Whose {
    /// The right of a member to send, or of a device of it.
    Member(MemberId),
    /// A link, by its id.
    Link(String),
}

/// A file that landed when the right of its sender ended.
#[derive(Clone, Debug)]
pub(crate) struct Noted {
    /// The hash of the bytes of its box: another file in its place is not the one that was noted.
    pub(crate) hash: String,
    pub(crate) whose: Whose,
    pub(crate) as_of: AsOf,
    /// The device that signed the note, and its member.
    by: (DeviceId, MemberId),
}

/// The end of a link, as a member signed it.
#[derive(Clone, Debug)]
struct LinkEnd {
    by: MemberId,
    manages: bool,
    as_of: AsOf,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Body<W = ChainOp> {
    v: u32,
    space: String,
    seq: u64,
    prev: String,
    at: u64,
    by: String,
    people: u64,
    what: W,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    body: String,
    sig: String,
}

/// One line of the space's audit: what a signed entry did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Done {
    /// The number of the entry.
    pub(crate) seq: u64,
    pub(crate) at: u64,
    pub(crate) by: MemberId,
    /// How many entries the people log had when it was signed.
    pub(crate) people: u64,
    pub(crate) what: ChainOp,
}

/// A space's chain, checked, and what it says now.
#[derive(Clone, Debug)]
pub(crate) struct Chain {
    pub(crate) space: SpaceId,
    pub(crate) next: u64,
    pub(crate) head: Hash32,
    /// The hash after each place, as it was checked.
    hashes: Vec<Hash32>,
    /// The places that were passed over.
    passed: BTreeSet<u64>,
    /// What lies behind the last entry that holds.
    behind: Option<Box<Behind<Chain>>>,
    /// The place where the drive goes on with another history than this device has read. It adds nothing then.
    fork: Option<String>,
    /// The copies of this device.
    kept: Kept,
    /// The hash of the first entry: what the people log calls this space.
    pub(crate) first: Hash32,
    last_people: u64,
    state: SpaceState,
    /// The number and the hash before for the next entry the rules of azlin-spaces see. They number
    /// their own entries and know nothing of `sealed` and `seen`.
    rules: (u64, Hash32),
    /// The time they were told last: theirs never goes back, and the clocks of two devices may.
    rules_at: u64,
    /// The public key that uploads are sealed to, per epoch: signed with the epoch's entry.
    uploads: BTreeMap<u32, String>,
    /// How many entries the people log had when the newest key was signed.
    epoch_people: u64,
    /// The newest epoch whose key the index is sealed under.
    sealed: u32,
    /// The revision the index had when the newest key was signed.
    index: u64,
    pub(crate) done: Vec<Done>,
    /// The files that were noted and are not in the space yet, by where they lie. A file may have several notes:
    /// two links end, or a link and the role of its maker. One that lets it in is enough.
    arrived: BTreeMap<String, Vec<Noted>>,
    /// How many notes there are.
    notes: usize,
    /// The ends of links, by the id of the link: the first one of each signer.
    link_ends: BTreeMap<String, Vec<LinkEnd>>,
    /// The logs that were begun, by their folders, each with the state right after the entry that says so.
    logs: BTreeMap<String, AsOf>,
    /// Whether the logs from version 1 are noted, all of them.
    has_noted_logs: bool,
    /// How many entries the people log had when the space was made.
    made: u64,
    /// The logs that an owner let go on with what lies there.
    accepted: BTreeMap<String, Accepted>,
    /// The files that name a state of this chain that never was, each with the number of entries there were.
    never: BTreeMap<String, u64>,
    /// How many entries there were with the newest one that took a role from somebody, or a part of it; 0 without one.
    pub(crate) lost: u64,
    /// The permission links to documents, by their ids.
    pub(crate) doors: BTreeMap<String, Door>,
}

/// A log that goes on with what lies there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Accepted {
    /// The number of the entry that says so.
    pub(crate) seq: u64,
    /// Up to this place nothing has to follow what lies before it, and may be missing.
    pub(crate) number: u64,
    /// The running hash after it.
    pub(crate) hash: Hash32,
}

/// How much a role may do, to compare two.
fn weight(role: SpaceRole) -> u8 {
    match role {
        SpaceRole::Manager => 3,
        SpaceRole::Editor => 2,
        SpaceRole::Viewer => 1,
        SpaceRole::Uploader => 0,
    }
}

/// Why somebody who must not read any more has the newest key ([`Chain::known_outside`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outside {
    /// A member or a device is gone.
    Gone,
    /// A join code that carried it was not used.
    UnusedCode,
    /// A recovery code was replaced.
    OldCode,
}

/// The account as of an entry.
struct View<'a> {
    people: &'a People,
    len: u64,
    policy: Policy,
}

impl View<'_> {
    fn facts(&self, device: &DeviceId) -> Option<SignerFacts> {
        let d = self.people.devices.get(device)?;
        let m = self.people.members.get(&d.member)?;
        Some(SignerFacts {
            device: *device,
            member: d.member,
            account: self.people.account,
            member_kind: MemberKind::Person,
            device_active: self.people.is_active(device, self.len),
            member_active: self.people.is_member(&d.member, self.len),
            // As of the entry: an owner who is none any more made his spaces while he was one.
            account_role: if m.rank_as_of(self.len) == Rank::Owner { AccountRole::Owner } else { AccountRole::Member },
        })
    }
}

impl AccountView for View<'_> {
    fn policy(&self) -> &Policy {
        &self.policy
    }
    fn kind(&self) -> AccountKind {
        AccountKind::Team
    }
    fn members_may_create(&self, _kind: SpaceKind) -> bool {
        false
    }
    fn is_member(&self, member: MemberId) -> bool {
        self.people.is_member(&member, self.len)
    }
    fn has_group(&self, _group: GroupId) -> bool {
        false
    }
    fn groups_of(&self, _member: MemberId) -> Vec<GroupId> {
        Vec::new()
    }
    fn same_account(&self, account: AccountId) -> bool {
        account == self.people.account
    }
    fn has_root_space(&self) -> bool {
        false
    }
    fn signer_facts(&self, device: DeviceId) -> Option<SignerFacts> {
        self.facts(&device)
    }
}

/// The devices' signing keys, for `verify_entry`.
struct Directory<'a>(&'a People);

impl Directory<'_> {
    fn bundle(&self, device: &DeviceId) -> std::result::Result<Vec<u8>, DirectoryError> {
        let device = self.0.devices.get(device).ok_or(DirectoryError::Unknown)?;
        device.keys.sign_bundle().map_err(|_| DirectoryError::Unavailable)
    }
}

impl DeviceDirectory for Directory<'_> {
    /// The Ed25519 part of the bundle, its first 32 bytes. Never used alone: `strong_key` always answers a bundle, and an entry of a device
    /// that has one is checked against the whole of it.
    fn verify_key(&self, device: &DeviceId, _at: VerifyAt) -> std::result::Result<VerifyKey, DirectoryError> {
        let bundle = self.bundle(device)?;
        let part = bundle.get(..32).and_then(|b| <[u8; 32]>::try_from(b).ok());
        part.map(VerifyKey::from_bytes).ok_or(DirectoryError::Unavailable)
    }

    fn strong_key(&self, device: &DeviceId, _at: VerifyAt) -> std::result::Result<Option<Vec<u8>>, DirectoryError> {
        self.bundle(device).map(Some)
    }
}

/// A member as a grantee.
pub(crate) fn member(id: MemberId) -> Grantee {
    Grantee::Member(id)
}

/// The entry in the words of azlin-spaces; `None` for one those rules know nothing of.
fn to_op(key: &str, op: &ChainOp) -> Result<Option<SpaceOp>> {
    let member_of = |text: &str| id16(key, text).map(|id| Grantee::Member(MemberId::from_bytes(id)));
    Ok(Some(match op {
        ChainOp::Create { manager, key: commitment, .. } => SpaceOp::Create {
            kind: SpaceKind::Shared,
            history: HistoryMode::Full,
            first_manager: MemberId::from_bytes(id16(key, manager)?),
            key_id: KeyId::from_bytes(unhex::<32>(key, commitment)?),
        },
        ChainOp::Grant { member, role } => SpaceOp::Grant {
            grantee: member_of(member)?,
            role: role.parse().map_err(|_| corrupt(key, format!("\"{role}\" is no role")))?,
            cap_bytes: None,
            payer: Payer::Owner,
        },
        ChainOp::Revoke { member } => SpaceOp::Revoke { grantee: member_of(member)? },
        ChainOp::Rekey { epoch, key: commitment, why, .. } => SpaceOp::Rekey {
            epoch: Epoch::new(*epoch).ok_or_else(|| corrupt(key, "epoch 0"))?,
            key_id: KeyId::from_bytes(unhex::<32>(key, commitment)?),
            reason: why.parse::<RekeyReason>().map_err(|_| corrupt(key, format!("\"{why}\" is no reason")))?,
        },
        ChainOp::Sealed { .. } | ChainOp::Seen | ChainOp::Arrived { .. } | ChainOp::Taken { .. } | ChainOp::LinkEnd { .. } | ChainOp::Logs { .. } | ChainOp::Accept { .. } | ChainOp::Never { .. } | ChainOp::Link { .. } => {
            return Ok(None)
        }
    }))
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

/// The hash of the entry in these bytes.
fn hash_in(key: &str, bytes: &[u8]) -> Option<Hash32> {
    let (_, raw, _) = parse_entry(key, bytes).ok()?;
    Some(entry_hash(&signing_input(&SPACE_CHAIN_DOMAIN, &raw)))
}

impl Places for Chain {
    fn next(&self) -> u64 {
        self.next
    }

    fn key(&self, place: u64) -> String {
        Chain::key_of(&self.space, place)
    }

    fn holds(&self, place: u64) -> bool {
        place < self.next && !self.passed.contains(&place)
    }

    fn hash_after(&self, place: u64) -> Option<Hash32> {
        self.head_as_of(place + 1)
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
        self.head = self.hashes.last().copied().unwrap_or(Hash32::ZERO);
    }
}

impl Chain {
    fn key_of(space: &SpaceId, seq: u64) -> String {
        format!("s/{}/c/{seq:012}.json", hex(space.as_bytes()))
    }

    fn empty(space: SpaceId, account: AccountId) -> Chain {
        Chain {
            space,
            next: 0,
            head: Hash32::ZERO,
            hashes: Vec::new(),
            passed: BTreeSet::new(),
            behind: None,
            fork: None,
            kept: Kept::default(),
            first: Hash32::ZERO,
            last_people: 0,
            state: SpaceState::new(space, account),
            rules: (0, Hash32::ZERO),
            rules_at: 0,
            uploads: BTreeMap::new(),
            epoch_people: 0,
            sealed: 0,
            index: 0,
            done: Vec::new(),
            arrived: BTreeMap::new(),
            notes: 0,
            link_ends: BTreeMap::new(),
            doors: BTreeMap::new(),
            logs: BTreeMap::new(),
            has_noted_logs: false,
            made: 0,
            accepted: BTreeMap::new(),
            never: BTreeMap::new(),
            lost: 0,
        }
    }

    /// The chain of `space`, read and checked. `None` when it is not there, or is another one than that which begins with the entry `first`.
    pub(crate) fn load(drive: &dyn Drive, people: &mut People, space: SpaceId, first: &Hash32) -> Result<Option<Chain>> {
        let key = Chain::key_of(&space, 0);
        let is_first = |bytes: &Vec<u8>| hash_in(&key, bytes) == Some(*first);
        let copy = people.kept.get(&key).filter(is_first);
        let mut chain = Chain { kept: people.kept.clone(), ..Chain::empty(space, people.account) };
        if copy.is_none() {
            if !places::place(drive, &key, RECORD_LIMIT)?.is_some_and(|bytes| is_first(&bytes)) {
                return Ok(None);
            }
            chain.refresh(drive, people)?;
            chain.check_loose()?;
            let end = chain.behind.as_ref().map_or(chain.next, |behind| behind.log.next);
            let folder = format!("s/{}/c/", hex(space.as_bytes()));
            places::check_gap(&chain, end, &folder, drive, |number, bytes| chain.signed_here(people, number, bytes).is_some())?;
        } else {
            chain = chain.replayed(drive, people, u64::MAX)?;
            chain.fork = chain.mend(drive, people)?;
            chain.refresh(drive, people)?;
        }
        Ok((chain.next > 0 && chain.first == *first).then_some(chain))
    }

    /// This chain with the copies of the places before `to`. Ends with the last entry that holds.
    fn replayed(&self, drive: &dyn Drive, people: &mut People, to: u64) -> Result<Chain> {
        let mut chain = self.clone();
        let passed = places::replay(&mut chain, &self.kept, to, &mut |chain, bytes| chain.judge(drive, people, bytes))?;
        chain.back(passed);
        Ok(chain)
    }

    /// Puts what is damaged or gone back on the drive ([`places::mend`]).
    fn mend(&self, drive: &dyn Drive, people: &mut People) -> Result<Option<String>> {
        places::mend(self, drive, &self.kept, &mut |number, bytes| {
            let mut before = Chain { kept: self.kept.clone(), ..Chain::empty(self.space, people.account) };
            places::replay(&mut before, &self.kept, number, &mut |chain, bytes| chain.judge(drive, people, bytes))?;
            let holds = before.next == number && matches!(before.judge(drive, people, bytes)?, Step::Held | Step::Refused);
            Ok(holds.then_some(before.head))
        })
    }

    /// Reads the entries that came since. One request when there are none.
    /// Where the next entry will be; `None`: there is more to look at than that.
    pub(crate) fn next_key(&self) -> Option<String> {
        (self.fork.is_none() && self.behind.is_none()).then(|| Chain::key_of(&self.space, self.next))
    }

    pub(crate) fn refresh(&mut self, drive: &dyn Drive, people: &mut People) -> Result<bool> {
        if let Some(key) = &self.fork {
            if places::place(drive, key, RECORD_LIMIT)? != self.kept.get(key) {
                return Ok(false);
            }
            self.fork = None;
        }
        if let Some(behind) = self.behind.take() {
            if behind.is_still_all(drive)? {
                self.behind = Some(behind);
                return Ok(false);
            }
        }
        let kept = self.kept.clone();
        let (grew, behind) = places::read_on(self, drive, &kept, &mut |chain, bytes| chain.judge(drive, people, bytes))?;
        self.behind = behind.map(Box::new);
        Ok(grew)
    }

    /// Judges the bytes of the next place, and applies them when they hold.
    fn judge(&mut self, drive: &dyn Drive, people: &mut People, bytes: &[u8]) -> Result<Step> {
        let key = Chain::key_of(&self.space, self.next);
        let Some(body) = parse_entry(&key, bytes).ok().map(|(_, _, body)| body).filter(|body| self.is_here(body)) else { return Ok(Step::Passed) };
        if body.people > people.next {
            people.refresh(drive)?;
        }
        // Also when the people log has grown so long since.
        if people.never_was(bytes, body.people) {
            return Ok(Step::Passed);
        }
        if body.people > people.next {
            // Whoever is out stays out. Anybody else could be let in, or get a rank, with what is still to come.
            let is_out = id16(&key, &body.by).is_ok_and(|by| people.is_removed(&DeviceId::from_bytes(by)));
            return Ok(if is_out { Step::Passed } else { Step::Ahead });
        }
        match self.take(people, bytes) {
            Ok(None) => Ok(Step::Held),
            Ok(Some(_)) => Ok(Step::Refused),
            Err(e) if of_the_drive(&e) || is_newer(&e) => Err(e),
            Err(_) => Ok(match self.signed_here(people, self.next, bytes) {
                Some((device, prev)) if prev != self.head => Step::Loose(device),
                _ => Step::Passed,
            }),
        }
    }

    /// Whether an entry was signed for the next place of this chain.
    fn is_here<W>(&self, body: &Body<W>) -> bool {
        body.v == 1 && body.seq == self.next && body.space == hex(self.space.as_bytes())
    }

    /// The device that signed `bytes` for the place `number`, when it may act now and has a say here, and the hash that they name.
    fn signed_here(&self, people: &People, number: u64, bytes: &[u8]) -> Option<(DeviceId, Hash32)> {
        let key = Chain::key_of(&self.space, number);
        let (entry, raw, body) = parse_entry(&key, bytes).ok()?;
        let signer = DeviceId::from_bytes(id16(&key, &body.by).ok()?);
        let device = people.devices.get(&signer).filter(|_| people.is_active(&signer, people.next))?;
        let has_say = self.role(&device.member).is_some() || people.members.get(&device.member).is_some_and(|m| m.is_owner());
        if body.v != 1 || body.seq != number || body.space != hex(self.space.as_bytes()) || !has_say {
            return None;
        }
        device.keys.verify(&key, SPACE_CHAIN_DOMAIN, &raw, &unb64(&key, &entry.sig).ok()?).ok()?;
        Some((signer, Hash32::from_bytes(unhex::<32>(&key, &body.prev).ok()?)))
    }

    /// Refuses a chain that somebody exchanged entries of, or that looks so ([`Behind::loose`]).
    fn check_loose(&self) -> Result<()> {
        let loose = self.behind.iter().flat_map(|behind| &behind.loose).next();
        loose.map_or(Ok(()), |device| {
            let why = format!(
                "the device {} signed an entry behind it that does not follow what lies before: something was exchanged, or that device pretends it, \
                 and then remove it",
                hex(device.as_bytes())
            );
            Err(places::damaged(&Chain::key_of(&self.space, self.next), why))
        })
    }

    /// The hash of the newest entry when the chain had `len` entries.
    pub(crate) fn head_as_of(&self, len: u64) -> Option<Hash32> {
        self.hashes.get(usize::try_from(len.checked_sub(1)?).ok()?).copied()
    }

    /// Takes the entry of the next place, as of the people log that it names, which is there. An error: it is none for this place, and nothing was
    /// changed. A text for one that is signed and follows, and is refused: the chain goes on behind it, and nothing else was changed.
    fn take(&mut self, people: &People, bytes: &[u8]) -> Result<Option<DriveError>> {
        let key = Chain::key_of(&self.space, self.next);
        let (entry, raw, body) = parse_entry(&key, bytes)?;
        if !self.is_here(&body) {
            return Err(corrupt(&key, "it is of another space or another version"));
        }
        if body.people > people.next || body.people < self.last_people {
            return Err(corrupt(&key, "it was signed against another state of the account"));
        }
        if unhex::<32>(&key, &body.prev)? != *self.head.as_bytes() {
            return Err(corrupt(&key, "it does not follow the entry before it"));
        }
        let preimage = signing_input(&SPACE_CHAIN_DOMAIN, &raw);
        let hash = entry_hash(&preimage);
        let signer = DeviceId::from_bytes(id16(&key, &body.by)?);
        let sig = unb64(&key, &entry.sig)?;
        let view = View { people, len: body.people, policy: Policy::defaults(AccountKind::Team) };
        let who = view.facts(&signer).filter(|who| who.device_active && who.member_active).ok_or_else(|| corrupt(&key, "a device that is not active signed it"))?;
        let device = people.devices.get(&signer).ok_or_else(|| corrupt(&key, "an unknown device signed it"))?;
        device.keys.verify(&key, SPACE_CHAIN_DOMAIN, &raw, &sig)?;
        let (seq, at) = (self.next, body.at);
        let refused = match serde_json::from_value::<ChainOp>(body.what) {
            Err(_) if seq == 0 => return Err(corrupt(&key, "a chain begins with the making of its space")),
            Err(_) => Some(denied("this program does not know this kind of entry: update it")),
            Ok(what) => match self.enter(&key, &what, at, (signer, sig, preimage, hash), &who, &view) {
                Err(e) if seq == 0 => return Err(e),
                Err(e) => Some(e),
                Ok(()) => {
                    self.done.push(Done { seq, at, by: who.member, people: view.len, what });
                    None
                }
            },
        };
        self.head = hash;
        self.hashes.push(hash);
        self.last_people = view.len;
        self.next += 1;
        Ok(refused)
    }

    /// Checks what an entry says and applies it, whole or not at all.
    fn enter(
        &mut self,
        key: &str,
        what: &ChainOp,
        at: u64,
        (signer, sig, preimage, hash): (DeviceId, Vec<u8>, Vec<u8>, Hash32),
        who: &SignerFacts,
        view: &View<'_>,
    ) -> Result<()> {
        if let ChainOp::Create { uploads, .. } | ChainOp::Rekey { uploads, .. } = what {
            unb64(key, uploads)?;
        }
        let whose = match what {
            ChainOp::Arrived { whose, .. } => Some(MemberId::from_bytes(id16(key, whose)?)),
            _ => None,
        };
        let changed = match what {
            ChainOp::Grant { member, .. } | ChainOp::Revoke { member } => Some(MemberId::from_bytes(id16(key, member)?)),
            _ => None,
        };
        let role_before = changed.and_then(|id| self.role(&id));
        match to_op(key, what)? {
            Some(op) => {
                let (seq, prev) = self.rules;
                let signed =
                    SpaceEntry { space: self.space, seq: ChainSeq::new(seq), prev, hash, epoch: RestoreEpoch::ZERO, signer, op, sig, cosigs: Vec::new(), preimage };
                let at = at.max(self.rules_at);
                self.by_the_rules(key, &signed, who, view, UnixTime::from_secs(at))?;
                self.rules = (seq + 1, hash);
                self.rules_at = at;
            }
            None => self.own_entry(key, what, who, view)?,
        }
        // Nothing below fails.
        let manages = self.role(&who.member) == Some(SpaceRole::Manager);
        if let (Some(before), Some(id)) = (role_before, changed) {
            if self.role(&id).is_none_or(|role| weight(role) < weight(before)) {
                self.lost = self.next + 1;
            }
        }
        if let ChainOp::Create { uploads, .. } | ChainOp::Rekey { uploads, .. } = what {
            self.uploads.insert(self.epoch(), uploads.clone());
            self.epoch_people = view.len;
        }
        match what {
            ChainOp::Create { .. } => {
                self.first = hash;
                self.sealed = 1;
                self.made = view.len;
            }
            ChainOp::Rekey { index, .. } => self.index = *index,
            ChainOp::Sealed { epoch } => self.sealed = *epoch,
            ChainOp::Arrived { boxes, people, before, .. } => {
                let as_of = AsOf { people: *people, chain: *before };
                if let Some(whose) = whose {
                    self.note(boxes, &Whose::Member(whose), as_of, (signer, who.member));
                }
            }
            ChainOp::Taken { boxes } => {
                for at in boxes {
                    self.notes -= self.arrived.remove(at).map_or(0, |notes| notes.len());
                }
            }
            ChainOp::LinkEnd { link, boxes } => {
                let as_of = AsOf { people: view.len, chain: self.next };
                let ends = self.link_ends.entry(link.clone()).or_default();
                let as_of = ends.iter().find(|end| end.by == who.member).map(|end| end.as_of).unwrap_or_else(|| {
                    ends.push(LinkEnd { by: who.member, manages, as_of });
                    as_of
                });
                self.note(boxes, &Whose::Link(link.clone()), as_of, (signer, who.member));
            }
            ChainOp::Logs { folders } => {
                self.has_noted_logs |= folders.is_empty();
                for folder in folders {
                    self.logs.entry(folder.clone()).or_insert(AsOf { people: view.len, chain: self.next + 1 });
                }
            }
            ChainOp::Accept { log, number, hash } => {
                let hash = Hash32::from_bytes(unhex::<32>(key, hash).unwrap_or_default());
                self.accepted.insert(log.clone(), Accepted { seq: self.next, number: *number, hash });
            }
            ChainOp::Never { files } => {
                for file in files {
                    self.never.entry(file.clone()).or_insert(self.next);
                }
            }
            ChainOp::Link { link, doc, keys, right, until } => {
                let (doc, keys, right) = (doc.clone(), keys.clone(), right.clone());
                let door = Door { doc, keys, right, until: *until, by: who.member, seq: self.next };
                self.doors.insert(link.clone(), door);
            }
            _ => {}
        }
        Ok(())
    }

    /// Checks an entry with the rules of azlin-spaces and applies it.
    fn by_the_rules(&mut self, key: &str, signed: &SpaceEntry, who: &SignerFacts, view: &View<'_>, at: UnixTime) -> Result<()> {
        let proposal = verify_entry(signed, &Directory(view.people), &MixedVerifier::new(policy()), at)
            .map_err(|why| corrupt(key, why.to_string()))?;
        let admitted = admit(&self.state, &proposal, who, view, at).map_err(|why| denied(why.to_string()))?;
        let mut state = self.state.clone();
        if !apply(&mut state, admitted).applied {
            return Err(corrupt(key, "it does not fit the chain"));
        }
        self.state = state;
        Ok(())
    }

    /// The rules of the entries azlin-spaces does not know.
    fn own_entry(&self, key: &str, what: &ChainOp, who: &SignerFacts, view: &View<'_>) -> Result<()> {
        if self.next == 0 {
            return Err(corrupt(key, "a chain begins with the making of its space"));
        }
        if matches!(what, ChainOp::Logs { .. } | ChainOp::Accept { .. } | ChainOp::Never { .. }) && view.people.format < 2 {
            return Err(denied("this account was made by an older version: an owner opens it with this version of the program first"));
        }
        let manages = self.role(&who.member) == Some(SpaceRole::Manager);
        match what {
            ChainOp::Sealed { epoch } if *epoch != self.epoch() || *epoch <= self.sealed => {
                Err(corrupt(key, "the index is not sealed under this key"))
            }
            ChainOp::Sealed { .. } if manages => Ok(()),
            ChainOp::Seen if manages || who.account_role == AccountRole::Owner => Ok(()),
            ChainOp::Logs { folders } if self.role(&who.member).is_some_and(shares) => {
                let is_right = folders.iter().all(|folder| unhex::<16>(key, folder).is_ok() && !self.logs.contains_key(folder));
                let is_last = manages && !self.has_noted_logs && self.is_old(view.people);
                if !is_right || (folders.is_empty() && !is_last) || folders.len() > NOTED_MAX || self.logs.len() + folders.len() > LOGS_MAX {
                    return Err(corrupt(key, "it notes logs as nobody does"));
                }
                Ok(())
            }
            // Not a manager: whoever may do this decides what the log says.
            ChainOp::Accept { log, number, hash } if who.account_role == AccountRole::Owner => {
                let is_older = self.accepted.get(log).is_some_and(|before| before.number > *number);
                if unhex::<16>(key, log).is_err() || unhex::<32>(key, hash).is_err() || *number == 0 || is_older {
                    return Err(corrupt(key, "it takes a log as nobody does"));
                }
                Ok(())
            }
            ChainOp::Never { files } if who.account_role == AccountRole::Owner || self.role(&who.member).is_some_and(shares) => {
                if files.is_empty() || files.len() > places::LOOKED_AT_MAX || files.iter().any(|file| unhex::<32>(key, file).is_err()) {
                    return Err(corrupt(key, "it names files as nobody does"));
                }
                Ok(())
            }
            ChainOp::Arrived { boxes, people, before, .. } => {
                if boxes.is_empty() || !self.may_note(key, boxes) || *people > view.len || *before > self.next {
                    return Err(corrupt(key, "it notes files as nobody does"));
                }
                // Nobody else, not even an owner of the account: a note is judged as of an earlier time, and whoever was put
                // out of the space would write here again with the key of a link, or in the name of a device that is gone.
                if manages { Ok(()) } else { Err(denied("only a manager of the space does this")) }
            }
            ChainOp::Taken { boxes } if manages => {
                if boxes.is_empty() || boxes.len() > NOTED_MAX {
                    return Err(corrupt(key, "it uses up notes as nobody does"));
                }
                Ok(())
            }
            // Whoever writes here may end a link: whether it counts for this one is asked where the link is known.
            ChainOp::LinkEnd { link, boxes } if self.role(&who.member).is_some_and(shares) => {
                if link.len() > LINK_ID_MAX || !self.may_note(key, boxes) {
                    return Err(corrupt(key, "it ends a link as nobody does"));
                }
                Ok(())
            }
            ChainOp::Link { link, doc, keys, right, .. } if self.role(&who.member).is_some_and(shares) => {
                let is_named = unhex::<16>(key, link).is_ok() && self.logs.contains_key(doc) && keys.id().is_ok();
                // (An id is used once, or the end of a link could be undone.)
                let is_new = !self.doors.contains_key(link) && !self.link_ends.contains_key(link);
                let open = self.doors.iter().filter(|(id, _)| !self.door_ended(id, self.next)).count();
                if !is_named || !is_new || Right::of_word(right).is_none() || open >= DOCUMENT_LINKS_MAX {
                    return Err(corrupt(key, "it makes a link as nobody does"));
                }
                Ok(())
            }
            _ => Err(denied("only a manager of the space does this")),
        }
    }

    /// Whether an entry may name these boxes: each has the name of an upload and a hash, and they are not too many.
    fn may_note(&self, key: &str, boxes: &BTreeMap<String, String>) -> bool {
        boxes.iter().all(|(at, hash)| name_of(BOXES, at).is_some() && unhex::<32>(key, hash).is_ok())
            && boxes.len() <= NOTED_MAX
            && self.notes + boxes.len() <= NOTES_MAX
    }

    fn note(&mut self, boxes: &BTreeMap<String, String>, whose: &Whose, as_of: AsOf, by: (DeviceId, MemberId)) {
        for (at, hash) in boxes {
            self.arrived.entry(at.clone()).or_default().push(Noted { hash: hash.clone(), whose: whose.clone(), as_of, by });
            self.notes += 1;
        }
    }

    /// Whether whoever signed a note may still write one: a device that acts, of a manager, or of `maker`, who
    /// ended a link of its own. Without that a device that is out could have named files that it leaves only now.
    pub(crate) fn note_counts(&self, people: &People, noted: &Noted, maker: Option<&MemberId>) -> bool {
        let (device, member) = &noted.by;
        let role = self.role(member);
        people.is_active(device, people.next)
            && (role == Some(SpaceRole::Manager) || (maker == Some(member) && role.is_some_and(shares)))
    }

    /// Appends `what`, signed by `keys`. Checked here first with the rules every reader applies.
    /// `make` is called with the chain as it is, again when another device's entry came in between.
    /// It answers `None` when there is nothing to add any more.
    pub(crate) fn append(
        &mut self,
        drive: &dyn Drive,
        people: &mut People,
        keys: &SecretKeys,
        mut make: impl FnMut(&Chain, &People) -> Result<Option<ChainOp>>,
    ) -> Result<()> {
        let mut looks = 0;
        for _ in 0..32 {
            people.refresh(drive)?;
            self.refresh(drive, people)?;
            let ahead = self.behind.as_ref().map_or(&[][..], |behind| &behind.ahead).to_vec();
            if !ahead.is_empty() && looks < LOOKS {
                looks += 1;
                std::thread::sleep(LOOK_AGAIN);
                continue;
            }
            let Some(what) = make(self, people)? else { return Ok(()) };
            if !ahead.is_empty() {
                // It takes the next place of the people log: so nobody finds there what these files name.
                people.append(drive, &PeopleOp::Never { files: ahead }, keys, None)?;
                continue;
            }
            if self.next > 0 && self.fork.is_none() && !places::is_whole(self, drive, &self.kept)? {
                self.fork = self.mend(drive, people)?;
            }
            if let Some(key) = &self.fork {
                return Err(places::forked(key));
            }
            self.check_loose()?;
            let mut after = self.behind.as_ref().map_or(&*self, |behind| &behind.log).clone();
            let body = Body {
                v: 1,
                space: hex(self.space.as_bytes()),
                seq: after.next,
                prev: hex(after.head.as_bytes()),
                at: now(),
                by: hex(keys.id.as_bytes()),
                people: people.next,
                what,
            };
            let raw = serde_json::to_vec(&body).map_err(|e| corrupt("a new entry", e.to_string()))?;
            let sig = keys.sign_preimage(&signing_input(&SPACE_CHAIN_DOMAIN, &raw))?;
            let bytes = serde_json::to_vec(&Entry { body: b64(&raw), sig: b64(&sig) })
                .map_err(|e| corrupt("a new entry", e.to_string()))?;
            // Nobody could read it, and with that nobody could open the space.
            if bytes.len() as u64 > RECORD_LIMIT.max {
                return Err(invalid("the entry is too long"));
            }
            let key = Chain::key_of(&self.space, after.next);
            if let Some(refused) = after.take(people, &bytes)? {
                return Err(refused);
            }
            if places::add(drive, &key, &bytes)? {
                let behind = self.behind.take();
                behind.iter().flat_map(|behind| &behind.files).for_each(|(key, bytes)| self.kept.put(key, bytes));
                self.kept.put(&key, &bytes);
                *self = after;
                return Ok(());
            }
        }
        Err(conflict("the space (it kept changing)"))
    }

    /// Makes the chain of a new space. `Conflict` when the space is there already, and when the people
    /// changed since the key was sealed to them.
    pub(crate) fn create(
        drive: &dyn Drive,
        people: &mut People,
        space: SpaceId,
        keys: &SecretKeys,
        what: ChainOp,
    ) -> Result<Chain> {
        let sealed_for = people.next;
        let mut chain = Chain { kept: people.kept.clone(), ..Chain::empty(space, people.account) };
        chain.append(drive, people, keys, |chain, people| {
            if chain.next == 0 && people.next == sealed_for {
                Ok(Some(what.clone()))
            } else {
                Err(conflict("the space (it, or the account, changed just now)"))
            }
        })?;
        Ok(chain)
    }

    pub(crate) fn epoch(&self) -> u32 {
        self.state.key_epoch().map_or(1, Epoch::get)
    }

    /// Whether the space was made in version 1 of the account.
    pub(crate) fn is_old(&self, people: &People) -> bool {
        people.raised.is_none_or(|raised| self.made <= raised)
    }

    /// The state in which the log in the folder `log` began.
    pub(crate) fn log_begun(&self, log: &str) -> Option<AsOf> {
        self.logs.get(log).copied()
    }

    pub(crate) fn has_noted_logs(&self) -> bool {
        self.has_noted_logs
    }

    /// The folders of the logs that were begun.
    pub(crate) fn logs(&self) -> Vec<String> {
        self.logs.keys().cloned().collect()
    }

    /// Whether an owner let the log in the folder `log` go on with what lies there.
    pub(crate) fn accepted(&self, log: &str) -> Option<Accepted> {
        self.accepted.get(log).copied()
    }

    /// Whether a signed entry says that the file with these bytes names a state of this chain, with `named` entries, that never was.
    pub(crate) fn never_was(&self, bytes: &[u8], named: u64) -> bool {
        !self.never.is_empty() && self.never.get(&places::file_hash(bytes)).is_some_and(|there_were| named > *there_were)
    }

    /// The entries that hold among the first `len` places.
    pub(crate) fn done_before(&self, len: u64) -> &[Done] {
        self.done.get(..self.done.partition_point(|done| done.seq < len)).unwrap_or(&[])
    }

    /// What the signed entry of the newest epoch says of its key.
    pub(crate) fn commitment(&self) -> Option<[u8; 32]> {
        let epoch = self.state.key_epoch()?;
        self.state.epoch_record(epoch).map(|record| *record.key_id.as_bytes())
    }

    /// The newest epoch whose key the index is sealed under. Lower than [`Chain::epoch`] while a key
    /// change is under way, or stopped.
    pub(crate) fn sealed(&self) -> u32 {
        self.sealed
    }

    /// The revision the index had when the newest key was signed.
    pub(crate) fn index_floor(&self) -> u64 {
        self.index
    }

    /// Whether somebody who must not read any more has the newest key:
    ///
    /// - a member whose role ended ([`SpaceState::rekey_due`]);
    /// - a device that could read when the key was made, or was given a role since, and is removed or
    ///   locked out now;
    /// - whoever has a join code that was given the key and never used, and is closed or too old;
    /// - whoever has a recovery code that was replaced since.
    ///
    /// Then a manager's device gives the space a new key, and nobody writes under the old one.
    pub(crate) fn known_outside(&self, people: &People) -> Option<Outside> {
        let since = self.epoch_people;
        let reads = |id: &MemberId| self.role(id).is_some_and(|role| role_caps(role).can_read());
        let gone = |(id, d): (&DeviceId, &Device)| {
            reads(&d.member) && !people.is_active(id, people.next) && people.was_active_since(id, since)
        };
        if self.state.rekey_due().is_some() || people.devices.iter().any(gone) {
            Some(Outside::Gone)
        } else if people.code_replaced_since(since) {
            Some(Outside::OldCode)
        } else if people.unused_keys_since(since).any(|member| reads(&member)) {
            Some(Outside::UnusedCode)
        } else {
            None
        }
    }

    /// Whether somebody who lost a right in the account could still sign an entry here, as of when it had it: a
    /// device of an owner or of a member with a role that may not act any more, or an owner who is none any more. Then the chain has no
    /// entry from after the loss.
    pub(crate) fn seen_due(&self, people: &People) -> bool {
        let since = self.last_people;
        let was_owner = |id: &MemberId| people.members.get(id).is_some_and(|m| m.was_owner_since(since));
        let lost_rank = people.members.values().any(|m| m.was_owner_since(since) && !m.is_owner());
        lost_rank
            || people.devices.iter().any(|(id, d)| {
                (was_owner(&d.member) || self.role(&d.member).is_some()) && !people.is_active(id, people.next) && people.was_active_since(id, since)
            })
    }

    /// Whether something is left to do that only a manager of the space does: somebody who is out has a role or the key, or could still sign.
    pub(crate) fn waits_for_a_manager(&self, people: &People) -> bool {
        self.known_outside(people).is_some() || self.seen_due(people) || self.roles().iter().any(|(id, _)| !people.is_member(id, people.next))
    }

    /// Whether the space has no manager that is a member of the account.
    pub(crate) fn orphaned(&self, people: &People) -> bool {
        !self.roles().iter().any(|(id, role)| *role == SpaceRole::Manager && people.is_member(id, people.next))
    }

    /// How many entries the people log had when the newest key was signed.
    pub(crate) fn epoch_people(&self) -> u64 {
        self.epoch_people
    }

    /// Whether `commitment` is the key a signed entry named for `epoch`.
    pub(crate) fn is_authorized(&self, epoch: u32, commitment: &[u8; 32]) -> bool {
        Epoch::new(epoch).is_some_and(|e| azlin_spaces::epoch_authorized(&self.state, e, &KeyId::from_bytes(*commitment)))
    }

    /// The key uploads are sealed to in the newest epoch, and the epoch.
    pub(crate) fn uploads_key(&self) -> Option<(u32, PublicKeys)> {
        let (epoch, kem) = self.uploads.last_key_value()?;
        Some((*epoch, PublicKeys { sign: String::new(), kem: kem.clone() }))
    }

    /// The two logs as they are now.
    pub(crate) fn now(&self, people: &People) -> AsOf {
        AsOf { people: people.next, chain: self.next }
    }

    /// The role of a member when the chain had `len` entries.
    pub(crate) fn role_as_of(&self, id: &MemberId, len: u64) -> Option<SpaceRole> {
        if len >= self.next {
            return self.role(id);
        }
        let id = hex(id.as_bytes());
        self.done_before(len).iter().fold(None, |role, done| match &done.what {
            ChainOp::Create { manager, .. } if *manager == id => Some(SpaceRole::Manager),
            ChainOp::Grant { member, role } if *member == id => role.parse().ok(),
            ChainOp::Revoke { member } if *member == id => None,
            _ => role,
        })
    }

    /// Whether the member `id` ever had a role here that sends files.
    pub(crate) fn ever_sent(&self, id: &MemberId) -> bool {
        let id = hex(id.as_bytes());
        self.done.iter().any(|done| match &done.what {
            ChainOp::Create { manager, .. } => *manager == id,
            ChainOp::Grant { member, role } => {
                *member == id && role.parse::<SpaceRole>().is_ok_and(|role| role_caps(role).can_write())
            }
            _ => false,
        })
    }

    /// Whether the member `id` had a role that shares files all the time from when the chain had `from` entries
    /// until it had `to`.
    pub(crate) fn shared_all_along(&self, id: &MemberId, from: u64, to: u64) -> bool {
        let id_text = hex(id.as_bytes());
        let ended = |done: &Done| match &done.what {
            ChainOp::Revoke { member } => *member == id_text,
            ChainOp::Grant { member, role } => *member == id_text && !role.parse().is_ok_and(shares),
            _ => false,
        };
        self.role_as_of(id, from).is_some_and(shares)
            && !self.done_before(to).iter().filter(|done| done.seq >= from).any(ended)
    }

    /// When a manager, or `maker` who made it, ended the link: the first of these ends.
    pub(crate) fn link_end(&self, link: &str, maker: &MemberId) -> Option<AsOf> {
        let ends = self.link_ends.get(link).map_or(&[][..], Vec::as_slice);
        ends.iter().filter(|end| end.manages || end.by == *maker).map(|end| end.as_of).min_by_key(|as_of| as_of.chain)
    }

    /// Whether the link had ended so when the chain had `len` entries.
    pub(crate) fn link_ended(&self, link: &str, maker: &MemberId, len: u64) -> bool {
        self.link_end(link, maker).is_some_and(|end| end.chain < len)
    }

    /// Whether a permission link had ended when the chain had `len` entries. Everybody who shares here may end one,
    /// whoever made it (`own_entry` lets nobody else).
    pub(crate) fn door_ended(&self, link: &str, len: u64) -> bool {
        self.link_ends.get(link).is_some_and(|ends| ends.iter().any(|end| end.as_of.chain < len))
    }

    /// Where the role of a member that has none any more ended.
    pub(crate) fn end_of(&self, id: &MemberId) -> Option<u64> {
        let id = hex(id.as_bytes());
        self.done.iter().rev().find(|done| matches!(&done.what, ChainOp::Revoke { member } if *member == id)).map(|done| done.seq)
    }

    /// The notes of the file that lies at `at`.
    pub(crate) fn notes_of(&self, at: &str) -> &[Noted] {
        self.arrived.get(at).map_or(&[], Vec::as_slice)
    }

    /// Where the files lie that are noted, each with how many notes it has.
    pub(crate) fn noted(&self) -> Vec<(String, usize)> {
        self.arrived.iter().map(|(at, notes)| (at.clone(), notes.len())).collect()
    }

    pub(crate) fn role(&self, id: &MemberId) -> Option<SpaceRole> {
        self.state.grant(&member(*id)).filter(|g| g.is_active()).map(|g| g.role)
    }

    /// The members with a role in force, in the order of their ids.
    pub(crate) fn roles(&self) -> Vec<(MemberId, SpaceRole)> {
        self.state
            .active_grants()
            .filter_map(|g| match g.grantee {
                Grantee::Member(id) => Some((id, g.role)),
                _ => None,
            })
            .collect()
    }
}

#[cfg(test)]
#[path = "chain_test.rs"]
pub(crate) mod chain_test;
