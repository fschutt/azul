//! Helpers the test files share: typed ids and stamps, an account view over plain structs (the glue's
//! `AccountView` is written later, in iso), a device directory over `FakeScheme`, signed space-chain
//! entries, and `World`, a space whose chain is built one signed entry at a time through `verify_entry`,
//! `admit` and `apply`.
//!
//! The signed bytes of an entry are the real ones (`codec`); only the signatures are fakes.
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;
use std::sync::OnceLock;

use azlin_keys::{DirectoryError, StrongKey};
use azlin_policy::Policy;
use azlin_regbase::{
    EntryRead, Kept, PasskeyDocument, PasskeyId, PasskeySignature, ReadList, SignerPublic,
};
use azlin_seams::{
    AccountId, AccountKind, AccountRole, ByteCount, ChainSeq, DeviceDirectory, DeviceId, Epoch,
    FakeScheme, GroupId, Hash48, KeyId, MemberId, MemberKind, RestoreEpoch, Secret, SigAlg,
    SignatureVerifier, SpaceId, Stamp, UnixTime, VerifyAt, VerifyError, VerifyKey,
};
use azlin_spaces::{
    admit, apply, verify_entry, AccountView, Actor, Admitted, Cosig, EntryText, Fits, GrantRole,
    GrantTo, Grantee, GuestSays, HistoryDays, HistoryMode, PasskeyProof, Payer, PersonSays, Place,
    Read, RekeyReason, RequestId, SignerFacts, SignerThen, SpaceEffects, SpaceEntry, SpaceKind,
    SpaceOp, SpaceProposal, SpaceRefusal, SpaceRole, SpaceState, StampsBy, Standing, TakenOut,
    UpTo, Why,
};
use azlin_teamlog::{account_number, AccountRandom};
use azul_crypto::registry::SUITE_STRONG_1024;

// ---------------------------------------------------------------------------------------------
// Typed values
// ---------------------------------------------------------------------------------------------

pub fn at(secs: u64) -> Stamp {
    UnixTime::from_secs(secs)
}

pub fn space(n: u8) -> SpaceId {
    SpaceId::from_bytes([n; 16])
}

/// The key with which the first device of every test account signs: 2,624 times the byte 1.
pub fn first_signer() -> SignerPublic {
    SignerPublic::new(SUITE_STRONG_1024, &[1; 2_624]).expect("the length of the suite")
}

/// The random bytes in the first entry of the account `n`.
pub fn account_random(n: u8) -> AccountRandom {
    AccountRandom::from_bytes([n; 16])
}

/// The account `n`; the spaces under test belong to the account 1. The number of an account is a hash over the
/// key of its first device and some random bytes, so a test cannot choose it.
pub fn account(n: u8) -> AccountId {
    // Some tests ask for it a million times.
    static NUMBERS: OnceLock<Vec<AccountId>> = OnceLock::new();
    let numbers = NUMBERS.get_or_init(|| {
        let of = |n| account_number(&first_signer(), &account_random(n));
        (0..=u8::MAX).map(of).collect()
    });
    numbers[usize::from(n)]
}

/// The member `n` of the account 1.
pub fn member(n: u8) -> MemberId {
    MemberId::from_bytes([n; 16])
}

/// The device `n` (the device of the member `n`).
pub fn device(n: u8) -> DeviceId {
    DeviceId::from_bytes([n; 16])
}

pub fn group(n: u8) -> GroupId {
    GroupId::from_bytes([n; 16])
}

/// The file request `n`.
pub fn request(n: u8) -> RequestId {
    RequestId::from_bytes([0x70 + n; 16])
}

/// The key id that a chain entry commits for an epoch.
pub fn key(n: u8) -> KeyId {
    KeyId::from_bytes([0x40 + n; 32])
}

/// The fake signing key of the device `n` (its public key is its own bytes).
pub fn device_key(n: u8) -> KeyId {
    KeyId::from_bytes([n ^ 0x5A; 32])
}

/// The member `n` of the OTHER account (the account 2).
pub fn ext_member(n: u8) -> MemberId {
    MemberId::from_bytes([0xE0 + n; 16])
}

/// The device of the external member `n`.
pub fn ext_device(n: u8) -> DeviceId {
    DeviceId::from_bytes([0xE0 + n; 16])
}

pub fn epoch(n: u32) -> Epoch {
    Epoch::new(n).expect("a test epoch is not zero")
}

pub fn seq(n: u64) -> ChainSeq {
    ChainSeq::new(n)
}

pub fn bytes(n: u64) -> ByteCount {
    ByteCount::new(n)
}

pub fn hash_of_fill(fill: u8) -> Hash48 {
    Hash48::from_bytes([fill; 48])
}

/// A bearer secret whose 32 bytes are all different from each other and from every other `n`.
pub fn secret(n: u8) -> Secret<32> {
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = (i as u8)
            .wrapping_mul(7)
            .wrapping_add(n.wrapping_mul(31))
            .wrapping_add(0x13);
    }
    Secret::from_bytes(out)
}

/// The grantee that is the member `n` of the account.
pub fn m(n: u8) -> Grantee {
    Grantee::Member(member(n))
}

/// The grantee that is the group `n`.
pub fn g(n: u8) -> Grantee {
    Grantee::Group(group(n))
}

/// The grantee that is the external member `n` (of the account 2).
pub fn x(n: u8) -> Grantee {
    Grantee::External {
        account: account(2),
        member: ext_member(n),
    }
}

/// The grantee that is the capability of the secret `n` (its hash).
pub fn cap(n: u8) -> Grantee {
    Grantee::Capability(azlin_spaces::capability_hash(&secret(n)))
}

// ---------------------------------------------------------------------------------------------
// The ops
// ---------------------------------------------------------------------------------------------

pub fn create_op(kind: SpaceKind, history: HistoryMode, first_manager: u8, key_n: u8) -> SpaceOp {
    SpaceOp::Create {
        kind,
        history,
        first_manager: member(first_manager),
        key_id: key(key_n),
    }
}

/// The grantee as a grant names it. A guest is named with the newest entry of the log of the account 2, whose
/// newest entry in most tests is its first one.
pub fn to(grantee: Grantee) -> GrantTo {
    match grantee {
        Grantee::Member(member) => GrantTo::Member(member),
        Grantee::External { account, member } => GrantTo::Guest {
            account,
            member,
            first_entry: FakeLog::first().hash_at(seq(0)),
            log: FakeLog::first().newest_place(),
        },
        Grantee::Group(group) => GrantTo::Group(group),
        Grantee::Capability(hash) => GrantTo::Capability(hash),
    }
}

/// The role as a grant names it. Every uploader of the tests sends to the file request 1.
pub fn with_its_request(role: SpaceRole) -> GrantRole {
    match role {
        SpaceRole::Manager => GrantRole::Manager,
        SpaceRole::Editor => GrantRole::Editor,
        SpaceRole::Viewer => GrantRole::Viewer,
        SpaceRole::Uploader => GrantRole::Uploader {
            request: request(1),
        },
    }
}

pub fn grant_op(grantee: Grantee, role: SpaceRole) -> SpaceOp {
    grant_full(grantee, role, None, Payer::Owner)
}

pub fn grant_full(
    grantee: Grantee,
    role: SpaceRole,
    cap_bytes: Option<u64>,
    payer: Payer,
) -> SpaceOp {
    SpaceOp::Grant {
        to: to(grantee),
        role: with_its_request(role),
        cap_bytes: cap_bytes.map(ByteCount::new),
        payer,
    }
}

pub fn revoke_op(grantee: Grantee) -> SpaceOp {
    SpaceOp::Revoke { grantee }
}

/// A new key in a space whose log is empty.
pub fn rekey_op(epoch_n: u32, key_n: u8) -> SpaceOp {
    rekey_after(epoch_n, key_n, UpTo::Nothing)
}

/// A new key that names this entry of the space's log.
pub fn rekey_after(epoch_n: u32, key_n: u8, after: UpTo) -> SpaceOp {
    SpaceOp::Rekey {
        epoch: epoch(epoch_n),
        key_id: key(key_n),
        reason: RekeyReason::Manual,
        after,
        ends: None,
        guests: None,
    }
}

pub fn history_op(mode: HistoryMode) -> SpaceOp {
    SpaceOp::History { mode }
}

// ---------------------------------------------------------------------------------------------
// The account, as the glue will see it
// ---------------------------------------------------------------------------------------------

/// The log of a team, as somebody has read it: how many entries it has, and what the restores took away. Its
/// entries are numbers with a hash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FakeLog {
    /// The place of the newest entry.
    pub newest: ChainSeq,
    /// For each restore the last entry that it kept.
    pub kept: Vec<ChainSeq>,
}

impl FakeLog {
    /// A log with its first entry.
    pub fn first() -> FakeLog {
        FakeLog {
            newest: seq(0),
            kept: Vec::new(),
        }
    }

    /// The hash of the entry with this number. An entry that was written again after a restore has another
    /// hash than the one that had its number before.
    pub fn hash_at(&self, place: ChainSeq) -> Hash48 {
        let written_after = self.kept.iter().rposition(|kept| place > *kept);
        let era = written_after.map_or(0, |restore| restore as u8 + 1);
        let mut bytes = [0xC0 + era; 48];
        for (to, from) in bytes.iter_mut().zip(place.get().to_be_bytes()) {
            *to = from;
        }
        Hash48::from_bytes(bytes)
    }

    /// The place `n` as somebody signs it who has read this log.
    pub fn place(&self, n: u64) -> Place {
        Place {
            seq: seq(n),
            hash: self.hash_at(seq(n)),
            restores: self.restores(),
        }
    }

    pub fn newest_place(&self) -> Place {
        self.place(self.newest.get())
    }

    /// The metadata is restored from a copy that ends with this entry.
    pub fn is_restored_to(&mut self, last: u64) {
        self.kept.push(seq(last));
        self.newest = seq(last);
    }
}

impl ReadList for FakeLog {
    fn restores(&self) -> RestoreEpoch {
        RestoreEpoch::new(self.kept.len() as u64)
    }

    fn entry(&self, place: ChainSeq) -> EntryRead {
        if place <= self.newest {
            EntryRead::Hash(self.hash_at(place))
        } else {
            EntryRead::NotReadYet
        }
    }

    fn kept_since(&self, restores: RestoreEpoch) -> Kept {
        let later = self.kept.iter().skip(restores.get() as usize);
        later.min().map_or(Kept::NotKnown, |last| Kept::UpTo(*last))
    }
}

/// A member of the account: its role, what it is, whether it is active.
#[derive(Clone, Copy, Debug)]
pub struct Person {
    pub role: AccountRole,
    pub kind: MemberKind,
    pub active: bool,
}

/// A device of the account: its member and whether it is active.
#[derive(Clone, Copy, Debug)]
pub struct DeviceRow {
    pub member: MemberId,
    pub active: bool,
}

/// The roles of the members 1 to 12 of the test account: 1 owner, 2 admin, 3 group admin, 4 helpdesk,
/// 5 member, 6 guest, and plain members from 7 on.
pub fn role_of(n: u8) -> AccountRole {
    match n {
        1 => AccountRole::Owner,
        2 => AccountRole::Admin,
        3 => AccountRole::GroupAdmin,
        4 => AccountRole::Helpdesk,
        6 => AccountRole::Guest,
        _ => AccountRole::Member,
    }
}

/// The test account: members `1..=12` (each with its device of the same number), three groups, the
/// policy defaults of its kind, and the kinds of space that members may create.
#[derive(Clone)]
pub struct FakeAccount {
    pub id: AccountId,
    pub kind: AccountKind,
    pub policy: Policy,
    pub creators: BTreeSet<SpaceKind>,
    pub people: BTreeMap<MemberId, Person>,
    pub devices: BTreeMap<DeviceId, DeviceRow>,
    pub groups: BTreeSet<GroupId>,
    pub membership: BTreeMap<MemberId, Vec<GroupId>>,
    pub root_space: bool,
    /// The team log.
    pub log: FakeLog,
    /// Everybody who was taken out, in the order of the team log.
    pub taken_out: Vec<TakenOut>,
    /// Since when a member is in a group, for the tests that ask.
    pub in_group_since: BTreeMap<(MemberId, GroupId), Stamp>,
    /// The log of the account 2, when it is at hand.
    pub guests: Read<FakeLog>,
    /// Everybody who was taken out of the account 2.
    pub guests_out: Vec<TakenOut>,
    /// Those of them who came back.
    pub guests_back: BTreeSet<Grantee>,
    /// The file with the team log cannot be read.
    pub log_is_damaged: bool,
    /// What the passkeys of everybody say who signs, besides those in `says`.
    pub person: PersonSays,
    /// What the passkeys of single members say.
    pub says: BTreeMap<MemberId, PersonSays>,
    pub history: Read<HistoryDays>,
    pub stamps_by: StampsBy,
    /// The time of each entry of the team log, for the tests in which one comes while another entry waits. An
    /// entry that is not here is older than everything that a test asks about.
    pub written: BTreeMap<ChainSeq, Stamp>,
}

impl FakeAccount {
    pub fn new(kind: AccountKind) -> FakeAccount {
        let mut account_view = FakeAccount {
            id: account(1),
            kind,
            policy: Policy::defaults(kind),
            creators: BTreeSet::from([SpaceKind::Shared, SpaceKind::Conversation]),
            people: BTreeMap::new(),
            devices: BTreeMap::new(),
            groups: BTreeSet::from([group(1), group(2), group(3)]),
            membership: BTreeMap::new(),
            root_space: false,
            log: FakeLog::first(),
            taken_out: Vec::new(),
            in_group_since: BTreeMap::new(),
            guests: Read::Known(FakeLog::first()),
            guests_out: Vec::new(),
            guests_back: BTreeSet::new(),
            log_is_damaged: false,
            // Whoever signs in these tests says yes with a finger, unless a test says something else.
            person: PersonSays::Yes,
            says: BTreeMap::new(),
            history: Read::Known(HistoryDays::LEAST),
            stamps_by: StampsBy::Leader,
            written: BTreeMap::new(),
        };
        for n in 1..=12u8 {
            account_view.add_person(n, role_of(n), MemberKind::Person);
        }
        account_view
    }

    /// Adds the member `n` with its device `n`.
    pub fn add_person(&mut self, n: u8, role: AccountRole, kind: MemberKind) {
        self.people.insert(
            member(n),
            Person {
                role,
                kind,
                active: true,
            },
        );
        self.devices.insert(
            device(n),
            DeviceRow {
                member: member(n),
                active: true,
            },
        );
    }

    /// Adds a second device (`device_n`) to the member `member_n`.
    pub fn add_device(&mut self, device_n: u8, member_n: u8) {
        self.devices.insert(
            device(device_n),
            DeviceRow {
                member: member(member_n),
                active: true,
            },
        );
    }

    /// Puts the member `n` into the groups `groups`.
    pub fn put_in_groups(&mut self, n: u8, groups: &[u8]) {
        self.membership
            .insert(member(n), groups.iter().map(|g| group(*g)).collect());
    }

    /// The member `n` leaves the team with the entry `place` of the team log, the newest one now.
    pub fn leaves(&mut self, n: u8, place: u64) {
        self.suspend(n);
        let groups = self.groups_of(member(n));
        let had = std::iter::once(m(n)).chain(groups.into_iter().map(Grantee::Group));
        self.took_out(place, had.collect());
    }

    /// An entry of the team log, the newest one now, that takes this away from somebody.
    pub fn took_out(&mut self, place: u64, had: Vec<Grantee>) {
        self.log.newest = seq(place);
        self.taken_out.push(TakenOut {
            at: seq(place),
            had,
        });
    }

    /// The entry `place` of the team log has this time.
    pub fn is_from(&mut self, place: u64, time: Stamp) {
        self.written.insert(seq(place), time);
    }

    /// The external member `n` leaves his own account with the entry `place` of its log.
    pub fn guest_leaves(&mut self, n: u8, place: u64) {
        if let Read::Known(log) = &mut self.guests {
            log.newest = seq(place);
        }
        self.guests_out.push(TakenOut {
            at: seq(place),
            had: vec![x(n)],
        });
    }

    /// Suspends the member `n`: it is no active member any more.
    pub fn suspend(&mut self, n: u8) {
        if let Some(person) = self.people.get_mut(&member(n)) {
            person.active = false;
        }
    }

    /// The device `n` is revoked or still in its hold.
    pub fn deactivate_device(&mut self, device_n: u8) {
        if let Some(row) = self.devices.get_mut(&device(device_n)) {
            row.active = false;
        }
    }

    /// The facts about an internal device, as the team log would give them.
    pub fn facts_of(&self, device_id: DeviceId) -> Option<SignerFacts> {
        let row = self.devices.get(&device_id)?;
        let person = self.people.get(&row.member)?;
        Some(SignerFacts {
            device: device_id,
            member: row.member,
            account: self.id,
            member_kind: person.kind,
            device_active: row.active,
            member_active: person.active,
            account_role: person.role,
        })
    }
}

impl AccountView for FakeAccount {
    fn policy(&self) -> &Policy {
        &self.policy
    }

    fn members_may_create(&self, kind: SpaceKind) -> bool {
        self.creators.contains(&kind)
    }

    fn is_member(&self, member_id: MemberId) -> bool {
        self.people
            .get(&member_id)
            .is_some_and(|person| person.active)
    }

    fn has_group(&self, group_id: GroupId) -> bool {
        self.groups.contains(&group_id)
    }

    fn groups_of(&self, member_id: MemberId) -> Vec<GroupId> {
        self.membership.get(&member_id).cloned().unwrap_or_default()
    }

    fn same_account(&self, other: AccountId) -> bool {
        other == self.id
    }

    fn has_root_space(&self) -> bool {
        self.root_space
    }

    fn signer_facts(&self, device_id: DeviceId) -> Option<SignerFacts> {
        self.facts_of(device_id)
    }

    fn stamps_by(&self) -> StampsBy {
        self.stamps_by
    }

    fn fits(&self, of: AccountId, place: &Place) -> Fits {
        if self.log_is_damaged {
            return Fits::NotKnown;
        }
        if of == self.id {
            return place.fits(&self.log);
        }
        match &self.guests {
            Read::Known(log) if of == account(2) => place.fits(log),
            Read::Known(_) | Read::NotThere | Read::NotKnown(_) => Fits::NotReadYet,
        }
    }

    fn last_common(&self, of: AccountId, place: &Place) -> Read<ChainSeq> {
        let kept = match &self.guests {
            _ if of == self.id => self.log.kept_since(place.restores),
            Read::Known(log) if of == account(2) => log.kept_since(place.restores),
            Read::Known(_) | Read::NotThere | Read::NotKnown(_) => Kept::NotKnown,
        };
        match kept {
            Kept::UpTo(last) => Read::Known(last.min(place.seq)),
            Kept::Nothing => Read::NotThere,
            Kept::NotKnown => Read::NotKnown(Why::NoAnswer),
        }
    }

    fn taken_out_until(&self, place: ChainSeq, time: Stamp) -> Read<Vec<TakenOut>> {
        if self.log_is_damaged {
            return Read::NotKnown(Why::NoAnswer);
        }
        let is_later = |out: &TakenOut| self.written.get(&out.at).is_some_and(|at| *at >= time);
        let after = self.taken_out.iter().filter(|out| out.at > place);
        Read::Known(after.filter(|out| !is_later(out)).cloned().collect())
    }

    /// The people as they are now. A test that wants to know about an earlier time asks before it changes them.
    fn signer_at(&self, device_id: DeviceId, _time: Stamp) -> Read<SignerThen> {
        if self.log_is_damaged {
            return Read::NotKnown(Why::NoAnswer);
        }
        match self.facts_of(device_id) {
            Some(facts) => Read::Known(SignerThen {
                facts,
                groups: self.groups_of(facts.member),
                external_sharing: self.policy.external_sharing,
            }),
            None => Read::NotThere,
        }
    }

    fn taken_out_after(&self, of: AccountId, place: ChainSeq) -> Read<Vec<TakenOut>> {
        let all = if of == self.id {
            &self.taken_out
        } else if of == account(2) {
            &self.guests_out
        } else {
            return Read::NotKnown(Why::NoAnswer);
        };
        let after = all.iter().filter(|out| out.at > place);
        Read::Known(after.cloned().collect())
    }

    fn admins(&self) -> Read<usize> {
        if self.log_is_damaged {
            return Read::NotKnown(Why::NoAnswer);
        }
        let counts = |person: &&Person| {
            person.active
                && person.kind == MemberKind::Person
                && matches!(person.role, AccountRole::Owner | AccountRole::Admin)
        };
        Read::Known(self.people.values().filter(counts).count())
    }

    fn member_kind(&self, member_id: MemberId) -> Read<MemberKind> {
        match self.people.get(&member_id) {
            Some(person) => Read::Known(person.kind),
            None => Read::NotThere,
        }
    }

    fn in_group_since(&self, member_id: MemberId, group_id: GroupId) -> Read<Stamp> {
        if !self.groups_of(member_id).contains(&group_id) {
            return Read::NotThere;
        }
        match self.in_group_since.get(&(member_id, group_id)) {
            Some(since) => Read::Known(*since),
            None => Read::NotKnown(Why::NoAnswer),
        }
    }

    fn history_days(&self) -> Read<HistoryDays> {
        self.history
    }

    fn guest(&self, of: AccountId, member_id: MemberId) -> Read<GuestSays> {
        // Everybody who is not in the account of the spaces belongs to that one.
        let is_there = !self.people.contains_key(&member_id);
        self.guests.as_ref().and_then(|log| {
            if of != account(2) {
                return Read::NotKnown(Why::NoAnswer);
            }
            if !is_there {
                return Read::NotThere;
            }
            let grantee = Grantee::External {
                account: of,
                member: member_id,
            };
            let is_out = !self.guests_back.contains(&grantee)
                && self.guests_out.iter().any(|out| out.had.contains(&grantee));
            Read::Known(GuestSays {
                first_entry: log.hash_at(seq(0)),
                standing: if is_out {
                    Standing::NotActive
                } else {
                    Standing::Active
                },
            })
        })
    }

    fn person_says(&self, who: &Actor, _entry: &Hash48, _keys: &[PasskeyProof]) -> PersonSays {
        self.says.get(&who.member).copied().unwrap_or(self.person)
    }
}

// ---------------------------------------------------------------------------------------------
// The device directory over FakeScheme
// ---------------------------------------------------------------------------------------------

/// The directory of the tests: every device's fake signing key, and the answers of the devices the test
/// breaks.
#[derive(Default)]
pub struct FakeDirectory {
    pub keys: BTreeMap<DeviceId, KeyId>,
    pub errors: BTreeMap<DeviceId, DirectoryError>,
}

impl FakeDirectory {
    /// Every device of the account 1 (1 to 40) and of the external members (1 to 9).
    pub fn full() -> FakeDirectory {
        let mut dir = FakeDirectory::default();
        for n in 1..=40u8 {
            dir.keys.insert(device(n), device_key(n));
        }
        for n in 1..=9u8 {
            dir.keys
                .insert(ext_device(n), KeyId::from_bytes([0xE0 + n; 32]));
        }
        dir
    }
}

impl DeviceDirectory for FakeDirectory {
    fn verify_key(&self, device_id: &DeviceId, _at: VerifyAt) -> Result<VerifyKey, DirectoryError> {
        if let Some(error) = self.errors.get(device_id) {
            return Err(*error);
        }
        match self.keys.get(device_id) {
            Some(key_id) => Ok(VerifyKey::from_bytes(*key_id.as_bytes())),
            None => Err(DirectoryError::Unknown),
        }
    }

    fn strong_key(&self, device_id: &DeviceId, at: VerifyAt) -> Result<StrongKey, DirectoryError> {
        let key = self.verify_key(device_id, at)?;
        Ok(StrongKey::Bundle(key.as_bytes().to_vec()))
    }
}

/// The signature sets of suite 3 in the tests: the bundle is the 32 bytes of a fake key, and the set is
/// the hash that [`FakeScheme`] signs with. Like the real verifier of sets it takes no other algorithm, so
/// an entry that the code checks with an Ed25519 key alone is refused here.
pub struct FakeSets;

impl SignatureVerifier for FakeSets {
    fn verify(
        &self,
        alg: SigAlg,
        public_key: &[u8],
        preimage: &[u8],
        sig: &[u8],
    ) -> Result<(), VerifyError> {
        if alg != SigAlg::Set(SUITE_STRONG_1024) {
            return Err(VerifyError::Unsupported(alg));
        }
        FakeScheme.verify(SigAlg::Ed25519, public_key, preimage, sig)
    }
}

/// The fake signing key of any test device: an internal device `n`, or an external one.
pub fn signing_key(device_id: DeviceId) -> KeyId {
    for n in 1..=40u8 {
        if device_id == device(n) {
            return device_key(n);
        }
    }
    for n in 1..=9u8 {
        if device_id == ext_device(n) {
            return KeyId::from_bytes([0xE0 + n; 32]);
        }
    }
    KeyId::from_bytes([0xFF; 32])
}

// ---------------------------------------------------------------------------------------------
// Signed entries
// ---------------------------------------------------------------------------------------------

/// The answer of a passkey, with made-up bytes.
pub fn passkey_proof() -> PasskeyProof {
    let document = || PasskeyDocument::new(vec![2; 8]).expect("8 bytes");
    PasskeyProof {
        passkey: PasskeyId::new(vec![1; 8]).expect("8 bytes"),
        client_data: document(),
        authenticator_data: document(),
        signature: PasskeySignature::new(vec![3; 8]).expect("8 bytes"),
    }
}

/// An entry with this text, signed by its device and cosigned by `cosigners`.
pub fn signed(text: EntryText, cosigners: &[DeviceId]) -> SpaceEntry {
    let preimage = text.preimage().expect("the entry of a test is short");
    let sig = FakeScheme::sign(&signing_key(text.signer), &preimage);
    let cosigs = cosigners.iter().map(|cosigner| Cosig {
        device: *cosigner,
        sig: FakeScheme::sign(&signing_key(*cosigner), &preimage),
    });
    text.signed(sig, cosigs.collect(), Vec::new())
        .expect("the entry of a test is short")
}

/// An entry at an arbitrary place, signed by `signer` and cosigned by `cosigners`, by somebody who has read
/// the first entry of the team log.
pub fn signed_entry(
    space_id: SpaceId,
    entry_seq: ChainSeq,
    prev: Hash48,
    signer: DeviceId,
    op: SpaceOp,
    cosigners: &[DeviceId],
    restore: RestoreEpoch,
) -> SpaceEntry {
    let text = EntryText {
        space: space_id,
        seq: entry_seq,
        prev,
        epoch: restore,
        signer,
        team: FakeLog::first().newest_place(),
        op,
    };
    signed(text, cosigners)
}

// ---------------------------------------------------------------------------------------------
// The world: a space and its account, built one signed entry at a time
// ---------------------------------------------------------------------------------------------

pub struct World {
    pub account: FakeAccount,
    pub externals: BTreeMap<DeviceId, SignerFacts>,
    pub state: SpaceState,
    pub dir: FakeDirectory,
    pub clock: u64,
    pub restore: RestoreEpoch,
    /// How far the authors of the next entries have read the team log, when that is not its newest entry.
    pub named: Option<Place>,
}

impl World {
    /// An account of this kind and the space 1 of it, whose chain is empty.
    pub fn new(kind: AccountKind) -> World {
        let mut externals = BTreeMap::new();
        for n in 1..=9u8 {
            externals.insert(
                ext_device(n),
                SignerFacts {
                    device: ext_device(n),
                    member: ext_member(n),
                    account: account(2),
                    member_kind: MemberKind::Person,
                    device_active: true,
                    member_active: true,
                    // Its role in its OWN account: it must give no authority in this one.
                    account_role: AccountRole::Owner,
                },
            );
        }
        World {
            account: FakeAccount::new(kind),
            externals,
            state: SpaceState::new(space(1), account(1)),
            dir: FakeDirectory::full(),
            clock: 1_000,
            restore: RestoreEpoch::ZERO,
            named: None,
        }
    }

    /// The authors of the next entries have read the team log up to this entry.
    pub fn names(&mut self, place: u64) {
        self.named = Some(self.account.log.place(place));
    }

    /// A world whose space was created by the owner (member 1): a space of this kind and history, the
    /// owner its first manager, the key 1 its first epoch.
    pub fn created(kind: AccountKind, space_kind: SpaceKind, history: HistoryMode) -> World {
        let mut world = World::new(kind);
        world.do_by(1, create_op(space_kind, history, 1, 1));
        world
    }

    /// The stamp the next entry is admitted at.
    pub fn now(&self) -> Stamp {
        at(self.clock + 10)
    }

    /// The facts about a device (an internal one, or an external member's).
    pub fn facts(&self, device_id: DeviceId) -> SignerFacts {
        if let Some(facts) = self.account.facts_of(device_id) {
            return facts;
        }
        *self
            .externals
            .get(&device_id)
            .expect("a test device has facts")
    }

    /// The next entry of the chain, signed by `signer` (and cosigned).
    pub fn build(&self, signer: DeviceId, op: SpaceOp, cosigners: &[DeviceId]) -> SpaceEntry {
        let next = self
            .state
            .chain()
            .tip()
            .next_seq()
            .expect("a test chain has a next position");
        let prev = self
            .state
            .chain_head()
            .map_or(Hash48::ZERO, |head| head.hash);
        let team = self.named;
        let text = EntryText {
            space: self.state.id(),
            seq: next,
            prev,
            epoch: self.restore,
            signer,
            team: team.unwrap_or_else(|| self.account.log.newest_place()),
            op,
        };
        signed(text, cosigners)
    }

    /// The signature check of an entry.
    pub fn verify(&self, entry: &SpaceEntry) -> Result<SpaceProposal, SpaceRefusal> {
        verify_entry(entry, &self.dir, &FakeSets, self.now())
    }

    /// The permission check of an entry, with the facts of its signer.
    pub fn admit_entry(&self, entry: &SpaceEntry) -> Result<Admitted, SpaceRefusal> {
        let proposal = self.verify(entry)?;
        let who = self.facts(entry.text.signer);
        admit(&self.state, &proposal, &who, &self.account, self.now())
    }

    /// The next entry by `signer`: checked and not applied.
    pub fn try_admit_as(
        &self,
        signer: DeviceId,
        op: SpaceOp,
        cosigners: &[DeviceId],
    ) -> Result<Admitted, SpaceRefusal> {
        self.admit_entry(&self.build(signer, op, cosigners))
    }

    /// The next entry by the device of member `n`: checked and not applied.
    pub fn admit_by(&self, n: u8, op: SpaceOp) -> Result<Admitted, SpaceRefusal> {
        self.try_admit_as(device(n), op, &[])
    }

    /// The next entry by `signer`, checked and applied.
    pub fn submit_as(
        &mut self,
        signer: DeviceId,
        op: SpaceOp,
        cosigners: &[DeviceId],
    ) -> Result<SpaceEffects, SpaceRefusal> {
        let admitted = self.try_admit_as(signer, op, cosigners)?;
        let effects = apply(&mut self.state, admitted);
        assert!(effects.applied, "an admitted entry applies");
        self.clock += 10;
        Ok(effects)
    }

    /// The next entry by the device of member `n`, checked and applied.
    pub fn submit_by(&mut self, n: u8, op: SpaceOp) -> Result<SpaceEffects, SpaceRefusal> {
        self.submit_as(device(n), op, &[])
    }

    /// The next entry by the device of member `n`; it must be admitted.
    pub fn do_by(&mut self, n: u8, op: SpaceOp) -> SpaceEffects {
        match self.submit_by(n, op.clone()) {
            Ok(effects) => effects,
            Err(why) => panic!("member {n} signs {op:?}: refused: {why}"),
        }
    }

    /// The next entry by the device of member `n`; it must be refused, and the state stays as it was.
    pub fn refused_by(&mut self, n: u8, op: SpaceOp) -> SpaceRefusal {
        let before = self.state.state_hash();
        let refusal = match self.admit_by(n, op.clone()) {
            Err(why) => why,
            Ok(admitted) => panic!("member {n} signs {op:?}: admitted {admitted:?}"),
        };
        assert_eq!(self.state.state_hash(), before, "a refusal changes nothing");
        refusal
    }

    /// The next entry by the external member `n`; it must be admitted.
    pub fn do_by_ext(&mut self, n: u8, op: SpaceOp) -> SpaceEffects {
        match self.submit_as(ext_device(n), op.clone(), &[]) {
            Ok(effects) => effects,
            Err(why) => panic!("external member {n} signs {op:?}: refused: {why}"),
        }
    }
}

/// The refusal in a result that must be an `Err`.
pub fn refusal_of<T: Debug>(result: Result<T, SpaceRefusal>) -> SpaceRefusal {
    match result {
        Err(why) => why,
        Ok(value) => panic!("expected a refusal, got {value:?}"),
    }
}

// ---------------------------------------------------------------------------------------------
// Compile-time witnesses of what a type is NOT
// ---------------------------------------------------------------------------------------------

/// `<T as AmbiguousIfClone<_>>::check()` compiles only when `T` is not `Clone`.
pub trait AmbiguousIfClone<A> {
    fn check() {}
}
impl<T: ?Sized> AmbiguousIfClone<()> for T {}
impl<T: Clone> AmbiguousIfClone<u8> for T {}

/// The same for `Default`.
pub trait AmbiguousIfDefault<A> {
    fn check() {}
}
impl<T: ?Sized> AmbiguousIfDefault<()> for T {}
impl<T: Default> AmbiguousIfDefault<u8> for T {}
