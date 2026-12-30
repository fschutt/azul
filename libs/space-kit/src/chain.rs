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
//! | `never` | the files with these hashes, lines of a document, name a state of this chain that never was. A line that names a state from before this entry counts all the same | here: who writes in the space, an owner |
//! | `link` | a permission link to one document (`documents`): its public key, the document, the right, the end | here: who shares in the space, for a document that was begun |
//! | `link_end` | a link that takes files takes none any more, but those it names with their hash | here: who writes in the space. It counts when a manager or the maker of the link signed it |
//! | `logs` | these logs begin. A line of a log is judged as of this entry at least | here: who writes in the space |
//! | `accept` | some lines of a log are gone for good: it goes on with those that are there | here: an owner |
//!
//! An entry that names more entries of the people log than there are is not judged: they could still come, and then it could hold. The chain ends before
//! it, for everybody. When the device that is said to have signed it is not known, whoever adds something to the chain settles that with an entry of the
//! people log (`never`). When it is known, not out, and did sign it, then the people log was cut, or that device pretends it. Nobody settles that by
//! himself: the entry that is gone could be the one that put somebody out. A device that has it puts it back, or an owner removes the one who pretends it.

use std::collections::{BTreeMap, BTreeSet};

use azlin_keys::{DirectoryError, StrongKey};
use azlin_policy::Policy;
use azlin_seams::{
    signing_input, AccountId, AccountKind, AccountRole, ChainSeq, DeviceDirectory, DeviceId, Domain, Epoch, GroupId, Hash48,
    KeyId, MemberId, MemberKind, MixedVerifier, RestoreEpoch, SpaceId, UnixTime, VerifyAt, VerifyKey,
};
use azlin_spaces::{
    admit, apply, entry_hash, role_caps, verify_entry_in_another_form, AccountView, Actor, EntryText, Fits, GrantRole, GrantTo, Grantee,
    GuestSays, HistoryDays, HistoryMode, PasskeyProof, Payer, PersonSays, Place, Read, RekeyReason, RequestId, SignerFacts, SignerThen,
    SpaceEntry, SpaceKind, SpaceOp, SpaceRole, SpaceState, StampsBy, TakenOut, UpTo, Why,
};
use azul_storage::{Drive, DriveError};
use serde::{Deserialize, Serialize};

use crate::{
    documents::{KeyName, Right, DOCUMENT_LINKS_MAX},
    guest_lists::{not_shown, Hidden, Source},
    keys::{id16, policy, PublicKeys, SecretKeys},
    names::{Carried, NameRule},
    people::{Device, Member, People, PeopleOp, Rank},
    places::{self, is_newer, Act, Added, Behind, Fork, Kept, Loose, Fixed, Places, Settles, Side, Step, Two, Unfixed, HEAVIEST},
    uploads::{name_of, BOXES},
    util::{b64, conflict, corrupt, denied, hex, invalid, now, of_the_drive, unb64, unhex, Result, RECORD_LIMIT},
};

/// The signature domain of an entry. The lists on our servers have another one, because their entries have another text.
const LIST_DOMAIN: Domain = Domain::new("azlin-space-chain-v1");

/// An op of a chain in its stored form.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ChainOp {
    /// `names`: what the folders of the logs and documents are named by.
    Create {
        manager: String,
        key: String,
        uploads: String,
        #[serde(default)]
        names: NameRule,
    },
    Grant { member: String, role: String },
    Revoke { member: String },
    /// `index` is the revision the index of the space had: an older one is not taken for it. `names`: the name key, sealed under this one.
    Rekey {
        epoch: u32,
        key: String,
        uploads: String,
        why: String,
        index: u64,
        #[serde(default, skip_serializing_if = "Carried::is_unsaid")]
        names: Carried,
    },
    Sealed { epoch: u32 },
    Seen,
    /// `whose`: the member whose right to send ended, or that of a device of it. `boxes`: where each file lies,
    /// and the hash of its bytes. A file that this member sent, or that came through a link it made, is judged
    /// as of when the people log had `people` entries and this chain `before`: just before the end. A file of
    /// anybody else is judged as of now, noted or not.
    Arrived { whose: String, boxes: BTreeMap<String, String>, people: u64, before: u64 },
    /// `boxes`: whose notes are used up. One that is put there again is judged as of then.
    Taken { boxes: Vec<String> },
    /// The files in these `boxes` are in the space, or a manager refused them. A box counts once: whoever kept a copy of one and puts it back changes nothing.
    TakenIn { boxes: Vec<String> },
    /// `link`: the id of the link. `boxes` as in `Arrived`: files that were there when it ended. The end is the
    /// first such entry of its signer, a second one adds files that landed in that very moment.
    LinkEnd { link: String, boxes: BTreeMap<String, String> },
    /// The logs in these folders begin.
    Logs { folders: Vec<String> },
    /// The log in the folder `log` goes on with what lies there up to the place `number`, which has the running hash `hash` then. `gone`: the places
    /// where nothing lies, each from and to. Whatever comes to lie there does not count.
    Accept { log: String, number: u64, hash: String, gone: Vec<(u64, u64)> },
    /// The lines of a document in these files name a state of this chain that never was.
    Never { files: Vec<String> },
    /// A permission link to one document: whoever holds its secret may do `right` there (`documents`). `keys`: its
    /// public keys. `until`: when it is to end, in seconds since 1970; 0: when somebody ends it. The same entry once more, from another
    /// device of whoever made it: that one answers for the link too, and it goes on when the first one is removed.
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
    /// The devices of that member that signed it, each with its entry.
    pub(crate) signed: Vec<(u64, DeviceId)>,
}

impl Door {
    /// Whether a device that signed the link could act when the two logs had so many entries. Whoever had a stolen device in their hands can have made
    /// links on it, and nobody sees which ones: they end with the device.
    pub(crate) fn is_vouched(&self, people: &People, (people_len, chain_len): (u64, u64)) -> bool {
        self.signed.iter().any(|(seq, device)| *seq < chain_len && people.is_active(device, people_len))
    }
}

/// The entry that the link `id` was made with.
fn door_entry(id: &str, door: &Door) -> ChainOp {
    ChainOp::Link { link: id.to_string(), doc: door.doc.clone(), keys: door.keys.clone(), right: door.right.clone(), until: door.until }
}

/// The most holes of a log that goes on with what lies there.
pub(crate) const HOLES_MAX: usize = 1_000;

/// How often a state of the people log that is not there is looked for, and how long between: a file server can answer from a moment ago.
pub(crate) const LOOKS: usize = 3;
pub(crate) const LOOK_AGAIN: std::time::Duration = std::time::Duration::from_millis(250);

/// The most files one entry notes: with more of them it would be too long to read.
pub(crate) const NOTED_MAX: usize = 256;
/// The most logs of a space.
const LOGS_MAX: usize = 20_000;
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
    /// Where it is read. From a desk it has only some of the entries.
    source: Source,
    pub(crate) space: SpaceId,
    pub(crate) next: u64,
    pub(crate) head: Hash48,
    /// The hash after each place, as it was checked.
    hashes: Vec<Hash48>,
    /// The places that were passed over, and those whose entry was refused.
    passed: BTreeSet<u64>,
    refused: BTreeSet<u64>,
    /// What lies behind the last entry that holds.
    behind: Option<Box<Behind<Chain>>>,
    /// The place where the drive goes on with another history than this device has read. It adds nothing then.
    fork: Option<Fork>,
    /// What the drive did not take back when this device compared the chain with it. It adds nothing then, either.
    unfixed: Option<Unfixed>,
    /// The file behind the last entry that made this device compare the whole chain with the drive.
    doubted: Option<String>,
    /// The copies of this device, and whether it had some.
    kept: Kept,
    pub(crate) was_known: bool,
    /// The hash of the first entry: what the people log calls this space.
    pub(crate) first: Hash48,
    last_people: u64,
    state: SpaceState,
    /// The number and the hash before for the next entry the rules of azlin-spaces see. They number
    /// their own entries and know nothing of `sealed` and `seen`.
    rules: (u64, Hash48),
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
    /// What the folders of the logs and documents are named by, and the name key as the entry of the newest key carries it.
    pub(crate) name_rule: NameRule,
    pub(crate) carried: Carried,
    pub(crate) done: Vec<Done>,
    /// The places whose entries a desk does not show, each with how many entries of the people log the last entry up to there names.
    hidden: Vec<(u64, u64)>,
    /// The files that were noted and are not in the space yet, by where they lie. A file may have several notes:
    /// two links end, or a link and the role of its maker. One that lets it in is enough.
    arrived: BTreeMap<String, Vec<Noted>>,
    /// How many notes there are.
    notes: usize,
    /// The uploads that were taken in or refused, by the random part of their names.
    taken_in: BTreeSet<[u8; 16]>,
    /// How many entries say nothing but that: who may do what is the same after them.
    only_taken_in: u64,
    /// The ends of links, by the id of the link: the first one of each signer.
    link_ends: BTreeMap<String, Vec<LinkEnd>>,
    /// The logs that were begun, by their folders, each with the state right after the entry that says so.
    logs: BTreeMap<String, AsOf>,
    /// The logs that an owner let go on with what lies there.
    accepted: BTreeMap<String, Accepted>,
    /// How many entries there were with the newest one that took a role from somebody, or a part of it; 0 without one.
    pub(crate) lost: u64,
    /// The files of documents that name what never was, each with the number of entries there were.
    never: BTreeMap<String, u64>,
    /// The permission links to documents, by their ids.
    pub(crate) doors: BTreeMap<String, Door>,
}

/// A log that goes on with what lies there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Accepted {
    /// The number of the entry that says so.
    pub(crate) seq: u64,
    /// Up to this place nothing has to follow what lies before it.
    pub(crate) number: u64,
    /// The places that are gone, each from and to.
    pub(crate) gone: Vec<(u64, u64)>,
    /// The running hash after it.
    pub(crate) hash: Hash48,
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
    /// The last entry of the people log that the author of the entry had read.
    place: Place,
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
    /// The device that signed an entry wrote the time into it, and the storage has no clock of ours.
    fn stamps_by(&self) -> StampsBy {
        StampsBy::Signer
    }
    /// The view ends at the place that the entry names, and [`Chain::take`] has looked it up.
    fn fits(&self, of: AccountId, place: &Place) -> Fits {
        if of == self.people.account && *place == self.place {
            Fits::Same
        } else {
            Fits::NotKnown
        }
    }
    /// Asked for places that a restore took away, and `fits` answers with none of those.
    fn last_common(&self, _of: AccountId, _place: &Place) -> Read<ChainSeq> {
        Read::NotKnown(Why::NoAnswer)
    }
    /// Asked at the end of a wait. No entry of these logs waits, because the devices say the time themselves.
    fn taken_out_until(&self, _place: ChainSeq, _time: UnixTime) -> Read<Vec<TakenOut>> {
        Read::NotKnown(Why::NoAnswer)
    }
    /// The same.
    fn signer_at(&self, _device: DeviceId, _time: UnixTime) -> Read<SignerThen> {
        Read::NotKnown(Why::NoAnswer)
    }
    /// Nobody: every entry says how far its author had read the people log, and this view ends there. Who is out since then is asked in
    /// [`Chain::known_outside`].
    fn taken_out_after(&self, _of: AccountId, _place: ChainSeq) -> Read<Vec<TakenOut>> {
        Read::Known(Vec::new())
    }
    /// The owners as of the entry. `facts` calls nobody else an owner or an admin.
    fn admins(&self) -> Read<usize> {
        let is_one = |(id, member): &(&MemberId, &Member)| {
            self.people.is_member(id, self.len) && member.rank_as_of(self.len) == Rank::Owner
        };
        Read::Known(self.people.members.iter().filter(is_one).count())
    }
    fn member_kind(&self, member: MemberId) -> Read<MemberKind> {
        if self.people.members.contains_key(&member) {
            Read::Known(MemberKind::Person)
        } else {
            Read::NotThere
        }
    }
    /// These accounts have no groups.
    fn in_group_since(&self, _member: MemberId, _group: GroupId) -> Read<UnixTime> {
        Read::NotThere
    }
    fn history_days(&self) -> Read<HistoryDays> {
        Read::NotKnown(Why::NoAnswer)
    }
    fn guest(&self, _account: AccountId, _member: MemberId) -> Read<GuestSays> {
        Read::NotKnown(Why::NoAnswer)
    }
    /// The people log has no passkeys.
    fn person_says(&self, _who: &Actor, _entry: &Hash48, _passkeys: &[PasskeyProof]) -> PersonSays {
        PersonSays::HasNone
    }
}

/// The devices' signing keys, for `verify_entry_in_another_form`.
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

    fn strong_key(&self, device: &DeviceId, _at: VerifyAt) -> std::result::Result<StrongKey, DirectoryError> {
        self.bundle(device).map(StrongKey::Bundle)
    }
}

/// A member as a grantee.
pub(crate) fn member(id: MemberId) -> Grantee {
    Grantee::Member(id)
}

/// The entry in the words of azlin-spaces; `None` for one those rules know nothing of.
fn to_op(key: &str, op: &ChainOp) -> Result<Option<SpaceOp>> {
    let member_of = |text: &str| id16(key, text).map(MemberId::from_bytes);
    Ok(Some(match op {
        ChainOp::Create { manager, key: commitment, .. } => SpaceOp::Create {
            kind: SpaceKind::Shared,
            history: HistoryMode::Full,
            first_manager: MemberId::from_bytes(id16(key, manager)?),
            key_id: KeyId::from_bytes(unhex::<32>(key, commitment)?),
        },
        ChainOp::Grant { member, role } => SpaceOp::Grant {
            to: GrantTo::Member(member_of(member)?),
            role: match role.parse::<SpaceRole>().map_err(|_| corrupt(key, format!("\"{role}\" is no role")))? {
                SpaceRole::Manager => GrantRole::Manager,
                SpaceRole::Editor => GrantRole::Editor,
                SpaceRole::Viewer => GrantRole::Viewer,
                // The files of an uploader lie in his box, and the box has the number of the member.
                SpaceRole::Uploader => GrantRole::Uploader { request: RequestId::from_bytes(id16(key, member)?) },
            },
            cap_bytes: None,
            payer: Payer::Owner,
        },
        ChainOp::Revoke { member } => SpaceOp::Revoke { grantee: Grantee::Member(member_of(member)?) },
        ChainOp::Rekey { epoch, key: commitment, why, .. } => SpaceOp::Rekey {
            epoch: Epoch::new(*epoch).ok_or_else(|| corrupt(key, "epoch 0"))?,
            key_id: KeyId::from_bytes(unhex::<32>(key, commitment)?),
            reason: why.parse::<RekeyReason>().map_err(|_| corrupt(key, format!("\"{why}\" is no reason")))?,
            // The files of such a space have no log of signed entries. How far its index had come says `index`.
            after: UpTo::Nothing,
            ends: None,
            guests: None,
        },
        ChainOp::Sealed { .. } | ChainOp::Seen | ChainOp::Arrived { .. } | ChainOp::Taken { .. } | ChainOp::TakenIn { .. } | ChainOp::LinkEnd { .. } | ChainOp::Logs { .. } | ChainOp::Accept { .. } | ChainOp::Never { .. } | ChainOp::Link { .. } => return Ok(None),
    }))
}

/// The random part of the name of the upload that lies at `at`. No two uploads have the same.
fn number_of(at: &str) -> Option<[u8; 16]> {
    unhex::<16>(at, name_of(BOXES, at)?.split_once('-')?.1).ok()
}

/// What an entry says of the key that it makes the one of the space, and the epoch. (An entry holds only when this is a hash.)
fn key_made(what: &ChainOp) -> Option<(u32, [u8; 32])> {
    let (epoch, key) = match what {
        ChainOp::Create { key, .. } => (1, key),
        ChainOp::Rekey { epoch, key, .. } => (*epoch, key),
        _ => return None,
    };
    Some((epoch, unhex::<32>("a space key", key).ok()?))
}

/// A key that a history of the list gave the space, where that history gave way to another one ([`Chain::keys_that_gave_way`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GaveWay {
    pub(crate) epoch: u32,
    /// What the signed entry says of the key.
    pub(crate) key: [u8; 32],
    /// The revision that the index had then.
    pub(crate) index: u64,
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
fn hash_in(key: &str, bytes: &[u8]) -> Option<Hash48> {
    let (_, raw, _) = parse_entry(key, bytes).ok()?;
    Some(entry_hash(&signing_input(&LIST_DOMAIN, &raw)))
}

impl Places for Chain {
    fn next(&self) -> u64 {
        self.next
    }

    fn key(&self, place: u64) -> String {
        Chain::key_of(&self.space, place)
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

impl Chain {
    fn key_of(space: &SpaceId, seq: u64) -> String {
        format!("s/{}/c/{seq:012}.json", hex(space.as_bytes()))
    }

    fn empty(space: SpaceId, account: AccountId) -> Chain {
        Chain {
            source: Source::Drive,
            space,
            next: 0,
            head: Hash48::ZERO,
            hashes: Vec::new(),
            passed: BTreeSet::new(),
            refused: BTreeSet::new(),
            behind: None,
            fork: None,
            unfixed: None,
            doubted: None,
            kept: Kept::default(),
            was_known: false,
            first: Hash48::ZERO,
            last_people: 0,
            state: SpaceState::new(space, account),
            rules: (0, Hash48::ZERO),
            rules_at: 0,
            uploads: BTreeMap::new(),
            epoch_people: 0,
            sealed: 0,
            index: 0,
            name_rule: NameRule::Unsaid,
            carried: Carried::Unsaid,
            done: Vec::new(),
            hidden: Vec::new(),
            arrived: BTreeMap::new(),
            notes: 0,
            taken_in: BTreeSet::new(),
            only_taken_in: 0,
            link_ends: BTreeMap::new(),
            never: BTreeMap::new(),
            doors: BTreeMap::new(),
            logs: BTreeMap::new(),
            accepted: BTreeMap::new(),
            lost: 0,
        }
    }

    /// The chain of `space`, read and checked. `None` when it is not there, or is another one than that which begins with the entry `first`.
    pub(crate) fn load(drive: &dyn Drive, people: &mut People, space: SpaceId, first: &Hash48) -> Result<Option<Chain>> {
        let key = Chain::key_of(&space, 0);
        let is_first = |bytes: &Vec<u8>| hash_in(&key, bytes) == Some(*first);
        let there = places::place(drive, &key, RECORD_LIMIT)?;
        let copy = people.kept.get(&key).filter(is_first);
        let mut chain = Chain { kept: people.kept.clone(), was_known: copy.is_some(), ..Chain::empty(space, people.account) };
        if copy.is_some() {
            let passed = places::replay(&mut chain, &people.kept.clone(), u64::MAX, &mut |chain, bytes| chain.judge(drive, people, bytes))?;
            chain.back(passed);
            // When the list of people is another one than it was, some of it does not hold any more.
            places::forget_behind(&hex(space.as_bytes()), &chain, &people.kept)?;
            chain.fix(drive, people)?;
            chain.refresh(drive, people)?;
        } else {
            if !there.is_some_and(|there| is_first(&there)) {
                return Ok(None);
            }
            chain.kept = people.kept.for_the_first_time();
            chain.refresh(drive, people)?;
            chain.has_no_damage(drive, people)?;
            people.kept.take_over(&chain.kept)?;
            chain.kept = people.kept.clone();
        }
        Ok((chain.next > 0 && chain.first == *first).then_some(chain))
    }

    /// The chain as the desk of another device shows it to a guest, and `people` as well.
    pub(crate) fn load_shown(desk: &dyn Drive, people: &mut People, space: SpaceId, first: &Hash48) -> Result<Option<Chain>> {
        let mut chain = Chain { source: Source::Desk, ..Chain::empty(space, people.account) };
        chain.refresh(desk, people)?;
        Ok((chain.next > 0 && chain.first == *first).then_some(chain))
    }

    /// What says that something is wrong before the end of the chain, as in the people log. Only entries of those count who could have added one.
    fn signs_of_damage(&self, drive: &dyn Drive, people: &People, near: bool) -> Result<Vec<(u64, DeviceId)>> {
        let behind = self.behind.as_deref();
        let mut out: Vec<_> = behind.iter().flat_map(|behind| &behind.loose).map(|device| (self.next, *device)).collect();
        let end = behind.map_or(self.next, |behind| behind.log.next);
        let folder = format!("s/{}/c/", hex(self.space.as_bytes()));
        for number in places::behind_a_gap(drive, &folder, end, near, |number| self.key(number))? {
            let bytes = places::place(drive, &self.key(number), RECORD_LIMIT)?;
            out.extend(bytes.and_then(|bytes| self.signed_here(people, number, &bytes)).map(|entry| (end, entry.by)));
        }
        Ok(out)
    }

    /// The damage as an error, when the drive shows one.
    pub(crate) fn has_no_damage(&self, drive: &dyn Drive, people: &People) -> Result<()> {
        match self.signs_of_damage(drive, people, false)?.first() {
            Some((number, device)) => Err(self.damaged(people, *number, device)),
            None => Ok(()),
        }
    }

    fn damaged(&self, people: &People, number: u64, device: &DeviceId) -> DriveError {
        let (id, member) = (hex(device.as_bytes()), people.devices.get(device).map(|device| hex(device.member.as_bytes())).unwrap_or_default());
        places::damaged(
            &self.key(number),
            format!("something is missing or was exchanged there, or the device {id} of the member {member} pretends it, by an entry behind it, and has to be removed"),
        )
    }

    /// `Ok` when the drive has what this device has read, as far as that was compared.
    pub(crate) fn is_fixed(&self) -> Result<()> {
        places::is_fixed(self.unfixed.as_ref())
    }

    /// Compares what this device has read with the drive ([`places::fix`]).
    fn fix(&mut self, drive: &dyn Drive, people: &mut People) -> Result<()> {
        let start = Chain { kept: self.kept.clone(), ..Chain::empty(self.space, people.account) };
        let people = std::cell::RefCell::new(people);
        let mut judge = |chain: &mut Chain, bytes: &[u8]| chain.judge(drive, &mut people.borrow_mut(), bytes);
        let of = hex(self.space.as_bytes());
        let says = |two: &Two<'_, Chain>| {
            let makes_key = |bytes: &&Vec<u8>| parse_entry("", bytes).ok().and_then(|(_, _, body)| serde_json::from_value(body.what).ok()).and_then(|what| key_made(&what)).is_some();
            for bytes in two.my_entries.iter().chain(&two.their_entries).filter(makes_key) {
                // drop: without the note this device says that the index is damaged when it lies under this key, and another manager's device takes it over
                let _ = two.mine.kept.note_key(&of, bytes);
            }
            Chain::words(two, &people.borrow())
        };
        let fixed = places::fix(&of, (&start, self), drive, &self.kept, &mut judge, &says)?;
        (self.fork, self.unfixed) = (None, None);
        match fixed {
            Fixed::Whole => {}
            Fixed::Refused(left) => self.unfixed = Some(left),
            Fixed::Theirs(chain) => *self = Chain { was_known: self.was_known, doubted: self.doubted.take(), ..chain },
            Fixed::Open(fork) => self.fork = Some(fork),
        }
        Ok(())
    }

    /// Two histories of the chain, for the choice between them.
    fn words(two: &Two<'_, Chain>, people: &People) -> [Side; 2] {
        let acts = |entries: &[Vec<u8>], other: &Chain| -> Vec<Act> {
            let act = |bytes: &Vec<u8>| {
                let (_, _, body) = parse_entry("", bytes).ok()?;
                let id = DeviceId::from_bytes(id16("", &body.by).ok()?);
                let member = people.devices.get(&id)?.member;
                let is_owner = people.members.get(&member).is_some_and(crate::people::Member::is_owner);
                let role = |member: &str| id16("", member).ok().and_then(|id| two.before.role(&MemberId::from_bytes(id))).map_or(0, |role| weight(role) + 1);
                let (takes, gives) = match serde_json::from_value(body.what).ok()? {
                    ChainOp::Revoke { member } => (Some(member), None),
                    ChainOp::Grant { member, role: given } => {
                        let given = given.parse().map_or(0, |given| weight(given) + 1);
                        if given < role(&member) { (Some(member), None) } else { (None, Some(member).filter(|member| given > role(member))) }
                    }
                    // (The word before the id: whoever makes a link gives it its id, and it could be that of a member.)
                    ChainOp::Link { link, .. } => (None, Some(format!("link {link}"))),
                    ChainOp::LinkEnd { link, .. } => (Some(format!("link {link}")), None),
                    _ => (None, None),
                };
                let is_member = people.is_member(&member, people.next);
                Some(Act {
                    by: vec![hex(member.as_bytes())],
                    is_heavy: two.before.weight(people, &member) >= HEAVIEST,
                    is_highest: is_owner,
                    is_out: other.weight(people, &member) < two.before.weight(people, &member),
                    is_old_device: is_member && !people.is_active(&id, people.next),
                    is_void: !is_member,
                    takes,
                    gives,
                })
            };
            entries.iter().filter_map(act).collect()
        };
        let (mine, theirs) = (acts(&two.my_entries, two.theirs), acts(&two.their_entries, two.mine));
        let side = |acts: &[Act], own: &Chain, others: &[Act]| Side {
            // The people log names the first entry. With another one it is the chain of another space.
            is_there: !acts.is_empty() && own.first == two.mine.first,
            said: places::weigh(acts, others),
            disputed: Settles::Highest,
            key: own.epoch(),
            has_first: false,
            grade: u8::from(own.lost > two.first || own.doors.keys().any(|link| own.door_ended(link, own.next) && !two.before.door_ended(link, two.first))),
            hash: Hash48::ZERO,
        };
        [side(&mine, two.mine, &theirs), side(&theirs, two.theirs, &mine)]
    }

    /// As the people log does: another window of this device can have exchanged the copies.
    fn follow_other_windows(&mut self, drive: &dyn Drive, people: &mut People) -> Result<()> {
        let Some(key) = self.next.checked_sub(1).map(|last| self.key(last)).filter(|key| self.kept.has(key)) else { return Ok(()) };
        if self.kept.get(&key).and_then(|bytes| hash_in(&key, &bytes)) != Some(self.head) {
            let first = self.first;
            *self = Chain::load(drive, people, self.space, &first)?.ok_or_else(|| corrupt(&key, "it is not there any more"))?;
        }
        Ok(())
    }

    /// Settles a fork with the word of a manager or an owner, when nobody else has one there.
    pub(crate) fn settle_fork(&mut self, drive: &dyn Drive, people: &mut People, keys: &SecretKeys) -> Result<()> {
        if self.fork.as_ref().is_some_and(|fork| self.settles(fork, people, keys)) {
            self.append(drive, people, keys, |_, _| Ok(Some(ChainOp::Seen)))?;
        }
        Ok(())
    }

    /// Whether the word of whoever has `keys` settles the fork.
    fn settles(&self, fork: &places::Fork, people: &People, keys: &SecretKeys) -> bool {
        let Some(member) = people.devices.get(&keys.id).map(|device| device.member) else { return false };
        match fork.settles {
            Settles::Nobody => false,
            Settles::Heaviest => self.weight(people, &member) >= HEAVIEST,
            Settles::Highest => people.is_member(&member, people.next) && people.members.get(&member).is_some_and(crate::people::Member::is_owner),
        }
    }

    /// What the word of a member weighs here: 2 for a manager and for an owner of the account, 1 for one who writes.
    fn weight(&self, people: &People, member: &MemberId) -> u8 {
        if people.members.get(member).is_some_and(|m| m.is_owner() && people.is_member(member, people.next)) {
            return HEAVIEST;
        }
        match self.role(member) {
            Some(SpaceRole::Manager) => HEAVIEST,
            Some(role) if shares(role) => 1,
            _ => 0,
        }
    }

    /// Where the next entry will be; `None`: there is more to look at than that.
    pub(crate) fn next_key(&self) -> Option<String> {
        (self.fork.is_none() && self.behind.is_none()).then(|| Chain::key_of(&self.space, self.next))
    }

    /// Reads the entries that came since. One request when there are none.
    pub(crate) fn refresh(&mut self, drive: &dyn Drive, people: &mut People) -> Result<bool> {
        self.follow_other_windows(drive, people)?;
        let mut grew = false;
        if self.unfixed.as_ref().is_some_and(Unfixed::is_due) {
            let head = self.head;
            self.fix(drive, people)?;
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
        grew |= self.read_on(drive, people)?;
        let doubted = self.behind.as_ref().filter(|behind| behind.is_doubted).and_then(|behind| behind.files.first()).map(|(_, bytes)| places::file_hash(bytes));
        if doubted.is_some() && doubted != self.doubted {
            self.doubted = doubted;
            let next = self.next;
            self.fix(drive, people)?;
            if self.next != next {
                grew |= self.read_on(drive, people)?;
            }
        }
        Ok(grew)
    }

    /// What the device `me` said in entries that were lost because the drive was right, as far as it can be said again, each with its key among the
    /// copies.
    fn to_say_again(&self, me: &DeviceId) -> Vec<(String, ChainOp)> {
        let me = hex(me.as_bytes());
        let again = |bytes: &[u8]| {
            let (_, _, body) = parse_entry("", bytes).ok().filter(|(_, _, body)| body.by == me)?;
            serde_json::from_value::<ChainOp>(body.what).ok()
        };
        let mut out = Vec::new();
        for (key, bytes) in self.kept.lost(&hex(self.space.as_bytes())) {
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

    /// Whether `what` changes anything here, and takes something or begins a log: only that is said again.
    fn is_news(&self, what: &ChainOp) -> bool {
        let role = |member: &str| id16("", member).ok().and_then(|id| self.role(&MemberId::from_bytes(id)));
        match what {
            ChainOp::Grant { member, role: given } => role(member).is_some_and(|role| given.parse().is_ok_and(|given| weight(given) < weight(role))),
            ChainOp::Revoke { member } => role(member).is_some(),
            ChainOp::Logs { folders } => !folders.is_empty() && folders.iter().all(|folder| !self.logs.contains_key(folder)),
            ChainOp::LinkEnd { .. } => true,
            _ => false,
        }
    }

    /// Takes away what this device `me` signed for a history that was not the right one ([`places::take_back`]).
    pub(crate) fn take_back(&mut self, drive: &dyn Drive, people: &mut People, me: &DeviceId) -> Result<()> {
        let me = hex(me.as_bytes());
        let is_mine = |bytes: &[u8]| parse_entry("", bytes).is_ok_and(|(_, _, body)| body.by == me);
        let (behind, folder) = (self.behind.as_deref(), format!("s/{}/c/", hex(self.space.as_bytes())));
        if self.was_known && self.fork.is_none() && places::take_back(self, behind, &folder, (drive, &self.kept), is_mine)? {
            self.read_on(drive, people)?;
        }
        Ok(())
    }

    fn read_on(&mut self, drive: &dyn Drive, people: &mut People) -> Result<bool> {
        let kept = self.kept.clone();
        let (grew, behind) = places::read_on(self, drive, &kept, &mut |chain, bytes| chain.judge(drive, people, bytes))?;
        self.behind = behind.map(Box::new);
        Ok(grew)
    }

    /// Takes the next place as the desk of another device shows it: an entry that holds, or that one is hidden there.
    fn take_shown(&mut self, desk: &dyn Drive, people: &mut People, bytes: &[u8]) -> Result<Step> {
        let key = self.key(self.next);
        let hidden = Hidden::decode(bytes);
        let named = hidden.map(|hidden| hidden.people).or_else(|| parse_entry(&key, bytes).ok().map(|(_, _, body)| body.people));
        let Some(named) = named.filter(|named| *named < places::NUMBER_MAX) else { return Err(not_shown(&key)) };
        if named > people.next {
            people.refresh(desk)?;
        }
        if named > people.next {
            return Err(not_shown(&key));
        }
        if let Some(hidden) = hidden {
            self.head = hidden.hash;
            self.hashes.push(self.head);
            self.last_people = self.last_people.max(named);
            self.hidden.push((self.next, self.last_people));
            self.next += 1;
            return Ok(Step::Held);
        }
        match self.take(people, bytes) {
            Ok(None) => Ok(Step::Held),
            Err(e) if of_the_drive(&e) || is_newer(&e) => Err(e),
            Ok(Some(_)) | Err(_) => Err(not_shown(&key)),
        }
    }

    /// Judges the bytes of the next place, and applies them when they hold.
    fn judge(&mut self, drive: &dyn Drive, people: &mut People, bytes: &[u8]) -> Result<Step> {
        match self.source {
            Source::Drive => {}
            Source::Desk => return self.take_shown(drive, people, bytes),
        }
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
            let id = id16(&key, &body.by).map(DeviceId::from_bytes);
            if unhex::<48>(&key, &body.prev).ok() != Some(*self.head.as_bytes()) {
                return Ok(Step::Passed);
            }
            // Whoever is out stays out. Anybody else could be let in, or get a rank, with what is still to come.
            return Ok(match id.ok().map(|id| (id, people.devices.get(&id))) {
                Some((id, Some(_))) if people.is_removed(&id) || !self.is_signed(people, &id, bytes) => Step::Passed,
                Some((id, Some(_))) => Step::Cut(id),
                Some((_, None)) => Step::Ahead,
                None => Step::Passed,
            });
        }
        match self.take(people, bytes) {
            Ok(None) => Ok(Step::Held),
            Ok(Some(_)) => Ok(Step::Refused),
            Err(e) if of_the_drive(&e) || is_newer(&e) => Err(e),
            Err(_) => Ok(match self.signed_here(people, self.next, bytes) {
                Some(entry) if entry.prev != self.head => Step::Loose(entry),
                _ => Step::Passed,
            }),
        }
    }

    /// The hash of the newest entry when the chain had `len` entries.
    pub(crate) fn head_as_of(&self, len: u64) -> Option<Hash48> {
        self.hashes.get(usize::try_from(len.checked_sub(1)?).ok()?).copied()
    }

    /// Whether an entry was signed for the next place of this chain.
    fn is_here<W>(&self, body: &Body<W>) -> bool {
        body.v == 1 && body.seq == self.next && body.people < places::NUMBER_MAX && body.space == hex(self.space.as_bytes())
    }

    /// Whether `device`, which is known, signed the entry in `bytes`.
    fn is_signed(&self, people: &People, device: &DeviceId, bytes: &[u8]) -> bool {
        let key = self.key(self.next);
        let Ok((entry, raw, _)) = parse_entry(&key, bytes) else { return false };
        let Ok(sig) = unb64(&key, &entry.sig) else { return false };
        people.devices.get(device).is_some_and(|device| device.keys.verify(&key, LIST_DOMAIN, &raw, &sig).is_ok())
    }

    /// The entry in `bytes`, when a device signed it for the place `number` that may act now, and whose member could add an entry here.
    fn signed_here(&self, people: &People, number: u64, bytes: &[u8]) -> Option<Loose> {
        let key = Chain::key_of(&self.space, number);
        let (_, raw, body) = parse_entry(&key, bytes).ok()?;
        let signer = DeviceId::from_bytes(id16(&key, &body.by).ok()?);
        let member = people.devices.get(&signer).filter(|_| people.is_active(&signer, people.next))?.member;
        if body.v != 1 || body.seq != number || body.space != hex(self.space.as_bytes()) || self.weight(people, &member) == 0 || !self.is_signed(people, &signer, bytes) {
            return None;
        }
        let hash = entry_hash(&signing_input(&LIST_DOMAIN, &raw));
        Some(Loose { by: signer, prev: Hash48::from_bytes(unhex::<48>(&key, &body.prev).ok()?), hash })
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
        if unhex::<48>(&key, &body.prev)? != *self.head.as_bytes() {
            return Err(corrupt(&key, "it does not follow the entry before it"));
        }
        let preimage = signing_input(&LIST_DOMAIN, &raw);
        let hash = entry_hash(&preimage);
        let signer = DeviceId::from_bytes(id16(&key, &body.by)?);
        let sig = unb64(&key, &entry.sig)?;
        let place = Place {
            seq: ChainSeq::new(body.people.saturating_sub(1)),
            hash: people.head_as_of(body.people).ok_or_else(|| corrupt(&key, "it names no entry of the people log"))?,
            restores: RestoreEpoch::ZERO,
        };
        let view = View { people, len: body.people, place, policy: Policy::defaults(AccountKind::Team) };
        let who = view.facts(&signer).filter(|who| who.device_active && who.member_active).ok_or_else(|| corrupt(&key, "a device that is not active signed it"))?;
        let device = people.devices.get(&signer).ok_or_else(|| corrupt(&key, "an unknown device signed it"))?;
        device.keys.verify(&key, LIST_DOMAIN, &raw, &sig)?;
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
        if refused.is_some() {
            self.refused.insert(self.next);
        }
        self.next += 1;
        Ok(refused)
    }

    /// Checks what an entry says and applies it, whole or not at all.
    fn enter(
        &mut self,
        key: &str,
        what: &ChainOp,
        at: u64,
        (signer, sig, preimage, hash): (DeviceId, Vec<u8>, Vec<u8>, Hash48),
        who: &SignerFacts,
        view: &View<'_>,
    ) -> Result<()> {
        if let ChainOp::Create { uploads, .. } | ChainOp::Rekey { uploads, .. } = what {
            unb64(key, uploads)?;
        }
        if let ChainOp::Create { names: NameRule::NameKey(commitment), .. } = what {
            unhex::<32>(key, commitment)?;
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
                let text = EntryText { space: self.space, seq: ChainSeq::new(seq), prev, epoch: RestoreEpoch::ZERO, signer, team: view.place, op };
                let signed = SpaceEntry { text, hash, sig, cosigs: Vec::new(), passkeys: Vec::new() };
                let at = at.max(self.rules_at);
                self.by_the_rules(key, (&signed, preimage.as_slice()), who, view, UnixTime::from_secs(at))?;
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
            ChainOp::Create { names, .. } => {
                self.name_rule = names.clone();
                self.first = hash;
                self.sealed = 1;
            }
            ChainOp::Rekey { index, names, .. } => {
                self.index = *index;
                self.carried = names.clone();
            }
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
            ChainOp::TakenIn { boxes } => {
                self.taken_in.extend(boxes.iter().filter_map(|at| number_of(at)));
                self.only_taken_in += 1;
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
                for folder in folders {
                    self.logs.entry(folder.clone()).or_insert(AsOf { people: view.len, chain: self.next + 1 });
                }
            }
            ChainOp::Accept { log, number, hash, gone } => {
                let hash = Hash48::from_bytes(unhex::<48>(key, hash).unwrap_or([0; 48]));
                self.accepted.insert(log.clone(), Accepted { seq: self.next, number: *number, hash, gone: gone.clone() });
            }
            ChainOp::Never { files } => {
                for file in files {
                    self.never.entry(file.clone()).or_insert(self.next);
                }
            }
            ChainOp::Link { link, doc, keys, right, until } => {
                let (doc, keys, right) = (doc.clone(), keys.clone(), right.clone());
                let new = Door { doc, keys, right, until: *until, by: who.member, seq: self.next, signed: Vec::new() };
                self.doors.entry(link.clone()).or_insert(new).signed.push((self.next, signer));
            }
            _ => {}
        }
        Ok(())
    }

    /// Checks an entry with the rules of azlin-spaces and applies it.
    fn by_the_rules(&mut self, key: &str, (signed, preimage): (&SpaceEntry, &[u8]), who: &SignerFacts, view: &View<'_>, at: UnixTime) -> Result<()> {
        // `to_op` has read the entry from the bytes under the signature.
        let proposal = verify_entry_in_another_form(signed, preimage, &Directory(view.people), &MixedVerifier::new(policy()), at)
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
        let manages = self.role(&who.member) == Some(SpaceRole::Manager);
        match what {
            ChainOp::Sealed { epoch } if *epoch != self.epoch() || *epoch <= self.sealed => {
                Err(corrupt(key, "the index is not sealed under this key"))
            }
            ChainOp::Sealed { .. } if manages => Ok(()),
            ChainOp::Seen if manages || who.account_role == AccountRole::Owner => Ok(()),
            ChainOp::Logs { folders } if self.role(&who.member).is_some_and(shares) => {
                let is_right = folders.iter().all(|folder| unhex::<16>(key, folder).is_ok() && !self.logs.contains_key(folder));
                if !is_right || folders.is_empty() || folders.len() > NOTED_MAX || self.logs.len() + folders.len() > LOGS_MAX {
                    return Err(corrupt(key, "it notes logs as nobody does"));
                }
                Ok(())
            }
            // Not a manager: whoever may do this decides what the log says.
            ChainOp::Accept { log, number, hash, gone } if who.account_role == AccountRole::Owner => {
                let is_older = self.accepted.get(log).is_some_and(|before| before.number > *number);
                // Each hole after the one before it, and the last place is none.
                let mut last = 0;
                let is_right = gone.iter().all(|(from, to)| {
                    let fits = *from > last && from <= to && to < number;
                    last = *to;
                    fits
                });
                if unhex::<16>(key, log).is_err() || unhex::<48>(key, hash).is_err() || *number == 0 || is_older || !is_right || gone.len() > HOLES_MAX {
                    return Err(corrupt(key, "it takes a log as nobody does"));
                }
                Ok(())
            }
            ChainOp::Never { files } if who.account_role == AccountRole::Owner || self.role(&who.member).is_some_and(shares) => {
                if files.is_empty() || files.len() > places::LOOKED_AT_MAX || files.iter().any(|file| unhex::<48>(key, file).is_err()) {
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
            // Whoever writes here takes files in, and could delete each of them as well.
            ChainOp::TakenIn { boxes } if self.role(&who.member).is_some_and(shares) => {
                if boxes.is_empty() || boxes.len() > NOTED_MAX || boxes.iter().any(|at| number_of(at).is_none()) {
                    return Err(corrupt(key, "it takes files in as nobody does"));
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
                let is_right = match self.doors.get(link) {
                    Some(door) => {
                        let has_signed = door.signed.iter().any(|(_, device)| *device == who.device);
                        !has_signed && door.by == who.member && door_entry(link, door) == *what && !self.door_ended(link, self.next)
                    }
                    // (An id is used once, or the end of a link could be undone.)
                    None => {
                        let stands = |(id, door): &(&String, &Door)| !self.door_ended(id, self.next) && door.is_vouched(view.people, (view.len, self.next));
                        !self.link_ends.contains_key(link) && self.doors.iter().filter(stands).count() < DOCUMENT_LINKS_MAX
                    }
                };
                if !is_named || !is_right || Right::of_word(right).is_none() {
                    return Err(corrupt(key, "it makes a link as nobody does"));
                }
                Ok(())
            }
            _ => Err(denied("only a manager of the space does this")),
        }
    }

    /// Whether an entry may name these boxes: each has the name of an upload and a hash, and they are not too many.
    fn may_note(&self, key: &str, boxes: &BTreeMap<String, String>) -> bool {
        boxes.iter().all(|(at, hash)| name_of(BOXES, at).is_some() && unhex::<48>(key, hash).is_ok())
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
        // drop: it stays among the copies. Opening the space says it again, and tells of it (`Work::SayAgainSpace`)
        let _ = self.say_again(drive, people, keys);
        self.add(drive, people, keys, &mut make)?.done()
    }

    /// Says again what this device said and was lost, because the drive had another history than it had read, and that one was right. What does not hold
    /// any more, or was said by somebody else, is not said again. An error for the rest: it waits for the next time.
    pub(crate) fn say_again(&mut self, drive: &dyn Drive, people: &mut People, keys: &SecretKeys) -> Result<()> {
        people.refresh(drive)?;
        self.refresh(drive, people)?;
        let mut waits = Ok(());
        for (key, what) in self.to_say_again(&keys.id) {
            waits = waits.and(match self.add(drive, people, keys, |chain, _| Ok(chain.is_news(&what).then(|| what.clone()))) {
                Ok(Added::Done | Added::Refused(_)) => self.kept.forget(&key),
                Err(why) => Err(why),
            });
        }
        waits
    }

    fn add(
        &mut self,
        drive: &dyn Drive,
        people: &mut People,
        keys: &SecretKeys,
        mut make: impl FnMut(&Chain, &People) -> Result<Option<ChainOp>>,
    ) -> Result<Added> {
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
            let Some(what) = make(self, people)? else { return Ok(Added::Done) };
            if !ahead.is_empty() {
                // It takes the next place of the people log: so nobody finds there what these files name.
                people.append(drive, &PeopleOp::Never { files: ahead }, keys, None)?;
                continue;
            }
            if let Some(device) = self.behind.as_ref().and_then(|behind| behind.cut) {
                if device == keys.id {
                    self.take_back(drive, people, &keys.id)?;
                    if self.behind.as_ref().is_none_or(|behind| behind.cut != Some(device)) {
                        continue;
                    }
                }
                return Err(places::cut_short(&self.key(self.next), &device));
            }
            if self.next > 0 {
                if self.fork.is_some() || self.unfixed.is_some() || !places::is_whole(self, drive, &self.kept)? {
                    let next = self.next;
                    self.fix(drive, people)?;
                    if self.next != next {
                        continue;
                    }
                }
                // Behind a hole nobody else would read it.
                self.is_fixed()?;
                let mine = people.devices.get(&keys.id).map_or(0, |device| self.weight(people, &device.member));
                if let Some(fork) = self.fork.take() {
                    if !self.settles(&fork, people, keys) {
                        let refused = places::forked(&fork);
                        self.fork = Some(fork);
                        return Err(refused);
                    }
                    // With what he adds now this history has the word of a manager, and the other one has none.
                    if let Some(left) = places::impose(self, fork.first, drive, &self.kept) {
                        (self.fork, self.unfixed) = (Some(fork), Some(left));
                        return self.is_fixed().map(|()| Added::Done);
                    }
                    self.read_on(drive, people)?;
                }
                self.take_back(drive, people, &keys.id)?;
                // Who writes here, and pretends that something is missing, does not keep a manager from anything: he ends the role.
                let weighs = |device: &DeviceId| people.devices.get(device).map_or(0, |device| self.weight(people, &device.member));
                let is_held_up = |device: &DeviceId| mine < HEAVIEST || weighs(device) >= HEAVIEST;
                if let Some((number, device)) = self.signs_of_damage(drive, people, true)?.iter().find(|(_, device)| is_held_up(device)) {
                    return Err(self.damaged(people, *number, device));
                }
            }
            let after = self.behind.as_ref().map_or(&*self, |behind| &behind.log).clone();
            let mut after = Chain { kept: self.kept.clone(), ..after };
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
            let sig = keys.sign_preimage(&signing_input(&LIST_DOMAIN, &raw))?;
            let bytes = serde_json::to_vec(&Entry { body: b64(&raw), sig: b64(&sig) })
                .map_err(|e| corrupt("a new entry", e.to_string()))?;
            // Nobody could read it, and with that nobody could open the space.
            if bytes.len() as u64 > RECORD_LIMIT.max {
                return Err(invalid("the entry is too long"));
            }
            let key = Chain::key_of(&self.space, after.next);
            if let Some(refused) = Added::refused(after.take(people, &bytes))? {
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

    /// The state in which the log in the folder `log` began.
    pub(crate) fn log_begun(&self, log: &str) -> Option<AsOf> {
        self.logs.get(log).copied()
    }

    /// The folders of the logs that were begun.
    pub(crate) fn logs(&self) -> Vec<String> {
        self.logs.keys().cloned().collect()
    }

    /// Whether an owner let the log in the folder `log` go on with what lies there.
    pub(crate) fn accepted(&self, log: &str) -> Option<Accepted> {
        self.accepted.get(log).cloned()
    }

    /// The entries before `seq` that let the log in the folder `log` go on.
    pub(crate) fn accepted_before(&self, log: &str, seq: u64) -> Vec<u64> {
        let of_this = |done: &&Done| done.seq < seq && matches!(&done.what, ChainOp::Accept { log: of, .. } if of == log);
        self.done.iter().filter(of_this).map(|done| done.seq).collect()
    }

    /// Whether a signed entry says that the file with these bytes names a state of this chain, with `named` entries, that never was.
    pub(crate) fn never_was(&self, bytes: &[u8], named: u64) -> bool {
        !self.never.is_empty() && self.never.get(&places::file_hash(bytes)).is_some_and(|there_were| named > *there_were)
    }

    /// The entries that hold among the first `len` places.
    pub(crate) fn done_before(&self, len: u64) -> &[Done] {
        self.done.get(..self.done.partition_point(|done| done.seq < len)).unwrap_or(&[])
    }

    /// How many entries of the people log the last entry names that holds among the first `len` places. `None`: none of them holds.
    pub(crate) fn people_named_before(&self, len: u64) -> Option<u64> {
        let hidden = self.hidden.get(..self.hidden.partition_point(|(seq, _)| *seq < len)).and_then(<[_]>::last).map(|(_, people)| *people);
        self.done_before(len).last().map(|done| done.people).max(hidden)
    }

    /// What the signed entry of the newest epoch says of its key.
    pub(crate) fn commitment(&self) -> Option<[u8; 32]> {
        let epoch = self.state.key_epoch()?;
        self.state.epoch_record(epoch).map(|record| *record.key_id.as_bytes())
    }

    /// What the signed entries say of the keys that this space has had, each with its epoch.
    pub(crate) fn named_keys(&self) -> Vec<(u32, [u8; 32])> {
        self.done.iter().filter_map(|done| key_made(&done.what)).collect()
    }

    /// The keys of the histories of this list that gave way, as far as the index can lie under one of them; the newest first. A key counts when a signed
    /// entry gave it to the space, whoever signed that manages the space by this list, too, and the index was not sealed under a later key since.
    ///
    /// Example: Anna and Ben are managers, and both are without a network. Anna puts Cleo out, Ben puts Dora out, and each of the two computers seals the
    /// index under a key of its own. When the two folders come together, the list of Anna holds, and the index that lies there can be the one of Ben.
    pub(crate) fn keys_that_gave_way(&self, people: &People) -> Vec<GaveWay> {
        // (While it is open which history holds, no entry is added, and so no index is taken over.)
        if self.fork.is_some() || self.unfixed.is_some() {
            return Vec::new();
        }
        let named = self.named_keys();
        let key_in = |bytes: &[u8]| {
            let (_, _, body) = parse_entry("", bytes).ok()?;
            let by = DeviceId::from_bytes(id16("", &body.by).ok()?);
            let member = people.devices.get(&by)?.member;
            let what = serde_json::from_value::<ChainOp>(body.what).ok()?;
            let (epoch, key) = key_made(&what)?;
            let ChainOp::Rekey { index, .. } = what else { return None };
            let manages = self.role(&member) == Some(SpaceRole::Manager) && people.is_active(&by, people.next);
            (manages && epoch >= self.sealed && !named.contains(&(epoch, key))).then_some(GaveWay { epoch, key, index })
        };
        let mut out: Vec<GaveWay> = self.kept.noted_keys(&hex(self.space.as_bytes())).iter().filter_map(|(_, bytes)| key_in(bytes)).collect();
        out.sort_unstable_by_key(|key| std::cmp::Reverse(key.epoch));
        out
    }

    /// All keys that the histories of this list which gave way gave the space, whoever signed them, each with its epoch. An index under one of them is
    /// not the index of this space, unless it can be taken over ([`Chain::keys_that_gave_way`]).
    pub(crate) fn keys_of_other_histories(&self) -> Vec<(u32, [u8; 32])> {
        if self.fork.is_some() || self.unfixed.is_some() {
            return Vec::new();
        }
        let named = self.named_keys();
        let key_in = |bytes: &[u8]| {
            let (_, _, body) = parse_entry("", bytes).ok()?;
            key_made(&serde_json::from_value::<ChainOp>(body.what).ok()?).filter(|made| !named.contains(made))
        };
        self.kept.noted_keys(&hex(self.space.as_bytes())).iter().filter_map(|(_, bytes)| key_in(bytes)).collect()
    }

    /// The index lies under the newest key. From now on it is never taken over from a key of a history that gave way: somebody who is out can have such a
    /// key, and could put an index of their own there.
    pub(crate) fn forget_keys_that_gave_way(&self) {
        for (key, _) in self.kept.noted_keys(&hex(self.space.as_bytes())) {
            // drop: a note that stays counts until the index is sealed under the next key
            let _ = self.kept.forget(&key);
        }
    }

    /// What the key of the document `doc` is worked out from, as the entries change it: each with the number of entries from which on it is so.
    ///
    /// Example: Anna makes a space (entry 0), and with entry 4 she stops a link to "letter". Then "letter" has one key in the states with 1 to 4 entries, and
    /// another one from 5 entries on.
    pub(crate) fn keys_of_document(&self, doc: &str) -> Vec<(u64, KeyName)> {
        let mut out: Vec<(u64, KeyName)> = Vec::new();
        let mut name = KeyName { space_key: [0; 32], ended: [0; 48] };
        // The links to it that have not ended, each with who made it.
        let mut links: BTreeMap<&str, String> = BTreeMap::new();
        for done in &self.done {
            let there_were = links.len();
            if let Some((_, key)) = key_made(&done.what) {
                name.space_key = key;
            }
            match &done.what {
                ChainOp::Link { link, doc: of, .. } if of == doc => {
                    links.insert(link, hex(done.by.as_bytes()));
                }
                ChainOp::LinkEnd { link, .. } => {
                    links.remove(link.as_str());
                }
                // Whoever shares here no more takes the links along that he made.
                ChainOp::Revoke { member } => links.retain(|_, by| by != member),
                ChainOp::Grant { member, role } if !role.parse().is_ok_and(shares) => links.retain(|_, by| by != member),
                _ => {}
            }
            if links.len() < there_were {
                name.ended = self.head_as_of(done.seq + 1).map_or(name.ended, |hash| *hash.as_bytes());
            }
            if out.last().is_none_or(|(_, before)| *before != name) {
                out.push((done.seq + 1, name));
            }
        }
        out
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
                *member == id && role.parse::<SpaceRole>().is_ok_and(|role| role_caps(role).can_send_files())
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

    /// What `to` signs so that the permission links go on that stand and that `from`, another device of the same member, made.
    pub(crate) fn links_to_take_over(&self, people: &People, from: &DeviceId, to: &DeviceId) -> Vec<ChainOp> {
        let Some(member) = people.devices.get(to).map(|device| device.member) else { return Vec::new() };
        let has_signed = |door: &Door, by: &DeviceId| door.signed.iter().any(|(_, device)| device == by);
        self.doors
            .iter()
            .filter(|(id, door)| door.by == member && !self.door_ended(id, self.next) && self.shared_all_along(&member, door.seq, self.next))
            .filter(|(_, door)| has_signed(door, from) && !has_signed(door, to))
            .map(|(id, door)| door_entry(id, door))
            .collect()
    }

    /// Where the role of a member that has none any more ended.
    pub(crate) fn end_of(&self, id: &MemberId) -> Option<u64> {
        let id = hex(id.as_bytes());
        self.done.iter().rev().find(|done| matches!(&done.what, ChainOp::Revoke { member } if *member == id)).map(|done| done.seq)
    }

    /// Whether the upload that lies at `at` was taken in before, or refused.
    pub(crate) fn is_taken_in(&self, at: &str) -> bool {
        number_of(at).is_some_and(|number| self.taken_in.contains(&number))
    }

    /// How many entries there are that may change what becomes of an upload.
    pub(crate) fn judging(&self) -> u64 {
        self.next - self.only_taken_in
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
        self.state.grant(&member(*id)).filter(|g| g.is_active()).map(|g| g.role.word())
    }

    /// The members with a role in force, in the order of their ids.
    pub(crate) fn roles(&self) -> Vec<(MemberId, SpaceRole)> {
        self.state
            .active_grants()
            .filter_map(|g| match g.grantee {
                Grantee::Member(id) => Some((id, g.role.word())),
                _ => None,
            })
            .collect()
    }
}

#[cfg(test)]
#[path = "chain_test.rs"]
pub(crate) mod chain_test;
