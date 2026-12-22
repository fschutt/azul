//! The test kit every registry lane builds its tests from (feature `testkit`, and `cfg(test)`):
//! a seeded generator, fixtures, wrappers that fail or count reads, the golden registry and the
//! mutation machinery behind the digest checks (planning/architecture.md section 1.4 rules 1 and 2:
//! "the simulator injects every fault the real world has"; build unit S9, lane W1-S9a).
//!
//! Names other lanes' tests use: [`Fixture`] (`new`, `personal`, `business`, `add_device`,
//! `pending_device`, `set_account`, `ctx`, `commit`), [`golden_registry`],
//! [`check_fixture_invariants`], [`for_each_field_mutation`], [`FaultyRead`], [`CountingRead`],
//! [`SeededRng`], [`TestToken`]. Add, never rename.
//!
//! The kit is code like any other (no `unwrap`, no `expect`, no `panic!`): where a helper can
//! fail it returns the failure.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use azlin_contract::ReadOnlyWhy;
use azlin_keys::{Epoch, Secret, Span, UnixTime};
use azlin_regbase::{
    AccountId, AccountKind, AccountRole, AnchorSet, ClientVersion, CredentialNonce, DayStart,
    DeviceId, FamilyId, Features, Generation, GroupId, KeyEpoch, KeyWindow, LeaderTime, LogIndex,
    MemberId, MemberKind, MetaGroupEpoch, MetaGroupId, PolicyEpoch, PublicKey32, RegionId,
    RegionSet, SealedBlob, SignedBytes, SmallText, TokenHash, UsedHashes, UserGroupId, VoterId,
};
use azlin_seams::ByteCount;

use crate::apply::{Applied, ApplyCtx};
use crate::error::StoreError;
use crate::events::DerivedEvent;
use crate::family;
use crate::policy::{
    AccountPolicy, AuditLevel, DeviceApproval, ExternalSharing, PolicyCore, PolicyRest,
};
use crate::rows::{
    AccountRow, AccountState, AppFacts, AppScopes, DeviceEvidence, DeviceRow, DeviceState,
    EnrolledBy, FamilyRow, GroupMemberRow, GroupPolicyRow, GroupRow, Holds, KeyEpochRow,
    KeyFailure, KeyKind, KeyState, LogAction, LogActor, LogLine, MemberRow, MemberState, PqPublic,
    RevocationRow, RevocationSubject, RevokeReason, VoterSet,
};
use crate::store::{
    Change, GroupMemberKey, KeyEpochKey, LogSeq, LoggedLine, MemRegistry, PageLimit, RegistryRead,
    RegistryStore,
};

// ---- Vary: one-field mutations -------------------------------------------------------------------

/// A value that can be changed to another value of its type and that has a fixed arbitrary sample:
/// the machinery of the digest checks (S9A-09: a one-field mutation of every field of every row must
/// change the digest). Implemented for every type of a field; the macros of `canon` implement it
/// for rows and for the closed enums.
///
/// Caller: `field_mutations` of every row, [`for_each_field_mutation`].
pub trait Vary: Sized {
    /// A value of the type that is not this one.
    fn mutated(&self) -> Self;

    /// A fixed arbitrary value (the payload of a mutated `None`).
    fn sample() -> Self;
}

macro_rules! vary_uint {
    ($($ty:ty),+) => {
        $(
            impl Vary for $ty {
                fn mutated(&self) -> $ty {
                    self.wrapping_add(1)
                }

                fn sample() -> $ty {
                    7
                }
            }
        )+
    };
}

vary_uint!(u8, u16, u32, u64);

impl Vary for bool {
    fn mutated(&self) -> bool {
        !*self
    }

    fn sample() -> bool {
        true
    }
}

impl<const N: usize> Vary for [u8; N] {
    fn mutated(&self) -> [u8; N] {
        let mut out = *self;
        if let Some(byte) = out.first_mut() {
            *byte ^= 0x01;
        }
        out
    }

    fn sample() -> [u8; N] {
        [7; N]
    }
}

impl<T: Vary> Vary for Option<T> {
    fn mutated(&self) -> Option<T> {
        match self {
            Some(_) => None,
            None => Some(T::sample()),
        }
    }

    fn sample() -> Option<T> {
        Some(T::sample())
    }
}

impl<T: Vary + Clone> Vary for Vec<T> {
    fn mutated(&self) -> Vec<T> {
        let mut out = self.clone();
        if out.pop().is_none() {
            out.push(T::sample());
        }
        out
    }

    fn sample() -> Vec<T> {
        vec![T::sample()]
    }
}

impl<A: Vary, B: Vary + Clone> Vary for (A, B) {
    fn mutated(&self) -> (A, B) {
        (self.0.mutated(), self.1.clone())
    }

    fn sample() -> (A, B) {
        (A::sample(), B::sample())
    }
}

macro_rules! vary_id {
    ($($ty:ty),+) => {
        $(
            impl Vary for $ty {
                fn mutated(&self) -> $ty {
                    <$ty>::from_bytes(self.as_bytes().mutated())
                }

                fn sample() -> $ty {
                    <$ty>::from_bytes(Vary::sample())
                }
            }
        )+
    };
}

vary_id!(
    AccountId,
    MemberId,
    DeviceId,
    GroupId,
    FamilyId,
    CredentialNonce,
    TokenHash,
    PublicKey32
);

macro_rules! vary_counter {
    ($($ty:ty),+) => {
        $(
            impl Vary for $ty {
                fn mutated(&self) -> $ty {
                    <$ty>::new(self.get().wrapping_add(1))
                }

                fn sample() -> $ty {
                    <$ty>::new(7)
                }
            }
        )+
    };
}

vary_counter!(
    VoterId,
    MetaGroupId,
    MetaGroupEpoch,
    LogIndex,
    KeyEpoch,
    Generation,
    PolicyEpoch,
    RegionId
);

impl Vary for Epoch {
    fn mutated(&self) -> Epoch {
        match self.next().or_else(|| self.prev()) {
            Some(epoch) => epoch,
            None => *self,
        }
    }

    fn sample() -> Epoch {
        Epoch::FIRST
    }
}

impl Vary for UnixTime {
    fn mutated(&self) -> UnixTime {
        match self.checked_add(Span::secs(1)) {
            Some(time) => time,
            None => UnixTime::EPOCH,
        }
    }

    fn sample() -> UnixTime {
        UnixTime::from_secs(1_800_000_123)
    }
}

impl Vary for Span {
    fn mutated(&self) -> Span {
        match self.checked_add(Span::secs(1)) {
            Some(span) => span,
            None => Span::ZERO,
        }
    }

    fn sample() -> Span {
        Span::hours(1)
    }
}

impl Vary for ByteCount {
    fn mutated(&self) -> ByteCount {
        match self.checked_add(ByteCount::new(1)) {
            Some(size) => size,
            None => ByteCount::ZERO,
        }
    }

    fn sample() -> ByteCount {
        ByteCount::kib(4)
    }
}

impl Vary for DayStart {
    fn mutated(&self) -> DayStart {
        match self.next() {
            Some(day) => day,
            None => DayStart::of(UnixTime::EPOCH),
        }
    }

    fn sample() -> DayStart {
        DayStart::of(UnixTime::from_secs(1_800_000_000))
    }
}

/// A text of the kit: printable ASCII within the bound, so `new` accepts it (the empty text is the
/// total fallback).
fn text(word: &str) -> SmallText {
    match SmallText::new(word) {
        Ok(text) => text,
        Err(_) => SmallText::empty(),
    }
}

/// A sealed blob of `len` copies of `byte`: one byte at least, halved until it is within the bound,
/// so it is total.
fn blob(byte: u8, len: usize) -> SealedBlob {
    match SealedBlob::new(vec![byte; len.max(1)]) {
        Ok(blob) => blob,
        Err(_) => blob(byte, len / 2),
    }
}

/// A signed structure of `len` copies of `byte`, total like [`blob`].
fn signed(byte: u8, len: usize) -> SignedBytes {
    match SignedBytes::new(vec![byte; len.max(1)]) {
        Ok(signed) => signed,
        Err(_) => signed(byte, len / 2),
    }
}

/// A post-quantum public key of `len` copies of `byte`, total like [`blob`].
fn pq_key(byte: u8, len: usize) -> PqPublic {
    match PqPublic::new(vec![byte; len.max(1)]) {
        Ok(key) => key,
        Err(_) => pq_key(byte, len / 2),
    }
}

/// App scopes of these bytes (the empty scopes are the total fallback).
fn scopes(bytes: Vec<u8>) -> AppScopes {
    match AppScopes::new(bytes) {
        Ok(scopes) => scopes,
        Err(_) => scopes(Vec::new()),
    }
}

/// A policy rest of these bytes (empty is the total fallback).
fn policy_rest(bytes: Vec<u8>) -> PolicyRest {
    match PolicyRest::new(bytes) {
        Ok(rest) => rest,
        Err(_) => PolicyRest::empty(),
    }
}

impl Vary for SmallText {
    fn mutated(&self) -> SmallText {
        text(if self.as_str() == "x" { "y" } else { "x" })
    }

    fn sample() -> SmallText {
        text("sample")
    }
}

/// One of two blobs: `[1]`, or `[2]` when the value is `[1]` already.
fn other_bytes(bytes: &[u8]) -> Vec<u8> {
    if bytes == [1] {
        vec![2]
    } else {
        vec![1]
    }
}

impl Vary for SealedBlob {
    fn mutated(&self) -> SealedBlob {
        match SealedBlob::new(other_bytes(self.as_bytes())) {
            Ok(blob) => blob,
            Err(_) => self.clone(),
        }
    }

    fn sample() -> SealedBlob {
        blob(9, 8)
    }
}

impl Vary for SignedBytes {
    fn mutated(&self) -> SignedBytes {
        match SignedBytes::new(other_bytes(self.as_bytes())) {
            Ok(signed) => signed,
            Err(_) => self.clone(),
        }
    }

    fn sample() -> SignedBytes {
        signed(9, 8)
    }
}

impl Vary for Features {
    fn mutated(&self) -> Features {
        if self.is_empty() {
            Features::sample()
        } else {
            Features::empty()
        }
    }

    fn sample() -> Features {
        match Features::new(vec![text("team")]) {
            Ok(features) => features,
            Err(_) => Features::empty(),
        }
    }
}

impl Vary for RegionSet {
    fn mutated(&self) -> RegionSet {
        if self.is_empty() {
            RegionSet::sample()
        } else {
            RegionSet::empty()
        }
    }

    fn sample() -> RegionSet {
        match RegionSet::new(vec![RegionId::new(1)]) {
            Ok(set) => set,
            Err(_) => RegionSet::empty(),
        }
    }
}

impl Vary for UsedHashes {
    fn mutated(&self) -> UsedHashes {
        if self.is_empty() {
            UsedHashes::sample()
        } else {
            UsedHashes::empty()
        }
    }

    fn sample() -> UsedHashes {
        UsedHashes::empty().pushed(TokenHash::sample())
    }
}

impl Vary for ClientVersion {
    fn mutated(&self) -> ClientVersion {
        ClientVersion::new(self.major(), self.minor(), self.patch().wrapping_add(1))
    }

    fn sample() -> ClientVersion {
        ClientVersion::new(1, 2, 3)
    }
}

/// The next value of a closed set of the shared vocabulary, in declaration order.
macro_rules! vary_words {
    ($($ty:ty),+) => {
        $(
            impl Vary for $ty {
                fn mutated(&self) -> $ty {
                    let all = <$ty>::ALL;
                    let next = all.iter().skip_while(|value| *value != self).nth(1);
                    match next.or_else(|| all.first()) {
                        Some(value) => *value,
                        None => *self,
                    }
                }

                fn sample() -> $ty {
                    <$ty>::ALL[0]
                }
            }
        )+
    };
}

vary_words!(AccountKind, AccountRole, MemberKind);

impl Vary for Holds {
    fn mutated(&self) -> Holds {
        match Holds::from_bits(self.bits() ^ 1) {
            Some(holds) => holds,
            None => Holds::empty(),
        }
    }

    fn sample() -> Holds {
        match Holds::empty().with(ReadOnlyWhy::Unpaid) {
            Some(holds) => holds,
            None => Holds::empty(),
        }
    }
}

impl Vary for PqPublic {
    fn mutated(&self) -> PqPublic {
        match PqPublic::new(other_bytes(self.as_bytes())) {
            Ok(key) => key,
            Err(_) => self.clone(),
        }
    }

    fn sample() -> PqPublic {
        pq_key(5, 16)
    }
}

impl Vary for AppScopes {
    fn mutated(&self) -> AppScopes {
        scopes(other_bytes(self.as_bytes()))
    }

    fn sample() -> AppScopes {
        scopes(vec![3; 4])
    }
}

impl Vary for PolicyRest {
    fn mutated(&self) -> PolicyRest {
        policy_rest(other_bytes(self.as_bytes()))
    }

    fn sample() -> PolicyRest {
        policy_rest(vec![4; 4])
    }
}

impl Vary for LogActor {
    fn mutated(&self) -> LogActor {
        match self {
            LogActor::Member(member) => LogActor::Member(member.mutated()),
            LogActor::Device(device) => LogActor::Device(device.mutated()),
            LogActor::Operator => LogActor::System,
            LogActor::System => LogActor::Operator,
        }
    }

    fn sample() -> LogActor {
        LogActor::Member(MemberId::sample())
    }
}

impl Vary for RevocationSubject {
    fn mutated(&self) -> RevocationSubject {
        match self {
            RevocationSubject::Family(id) => RevocationSubject::Family(id.mutated()),
            RevocationSubject::Device(id) => RevocationSubject::Device(id.mutated()),
            RevocationSubject::Member(account, member) => {
                RevocationSubject::Member(*account, member.mutated())
            }
            RevocationSubject::CredentialNonce(nonce) => {
                RevocationSubject::CredentialNonce(nonce.mutated())
            }
            RevocationSubject::KeyEpoch(group, epoch) => {
                RevocationSubject::KeyEpoch(*group, epoch.mutated())
            }
        }
    }

    fn sample() -> RevocationSubject {
        RevocationSubject::Family(FamilyId::sample())
    }
}

impl Vary for VoterSet {
    fn mutated(&self) -> VoterSet {
        if self.is_empty() {
            VoterSet::sample()
        } else {
            VoterSet::empty()
        }
    }

    fn sample() -> VoterSet {
        match VoterSet::new(vec![VoterId::new(1), VoterId::new(2), VoterId::new(3)]) {
            Ok(voters) => voters,
            Err(_) => VoterSet::empty(),
        }
    }
}

// ---- the seeded generator and the test token -----------------------------------------------------

/// A xorshift64* generator: the same seed gives the same sequence on every machine, with no
/// dependency (planning/architecture.md section 1.4 rule 2: a failing seed replays exactly).
///
/// Caller: `Fixture`, the property tests of every registry lane.
#[derive(Clone, Debug)]
pub struct SeededRng(u64);

impl SeededRng {
    /// The generator of this seed (a zero seed is made non-zero).
    pub fn new(seed: u64) -> SeededRng {
        SeededRng(seed | 1)
    }

    /// The next 64 bits.
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// A number below `bound` (0 for a bound of 0).
    pub fn below(&mut self, bound: u64) -> u64 {
        let draw = self.next_u64();
        if bound == 0 {
            0
        } else {
            draw % bound
        }
    }

    /// `N` random bytes.
    pub fn bytes<const N: usize>(&mut self) -> [u8; N] {
        let mut out = [0u8; N];
        for byte in out.iter_mut() {
            *byte = (self.next_u64() >> 24) as u8;
        }
        out
    }

    /// Shuffles a slice (Fisher-Yates).
    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        let mut i = items.len();
        while i > 1 {
            let j = self.below(i as u64) as usize;
            i -= 1;
            items.swap(i, j);
        }
    }
}

/// A token for a test: the secret and its hash. `Secret` does not print, copy or compare.
///
/// Caller: `Fixture::personal`, the tests of S9b and S9c.
#[derive(Debug)]
pub struct TestToken {
    /// The token's secret.
    pub secret: Secret<32>,
    /// Its hash: what the registry stores.
    pub hash: TokenHash,
}

impl TestToken {
    /// A token from a generator.
    pub fn new(rng: &mut SeededRng) -> TestToken {
        TestToken::from_bytes(rng.bytes::<32>())
    }

    /// The token with these secret bytes.
    pub fn from_bytes(bytes: [u8; 32]) -> TestToken {
        let secret = Secret::from_bytes(bytes);
        let hash = TokenHash::of_secret(&secret);
        TestToken { secret, hash }
    }
}

// ---- wrappers that fail or count reads -----------------------------------------------------------

/// A hook a read wrapper runs before every read.
trait Gate {
    fn before(&self, method: &'static str) -> Result<(), StoreError>;
}

/// A registry view whose n-th read (counting every method, from 1) fails with
/// [`StoreError::Unavailable`] and answers nothing: the fault the apply functions must surface as
/// an error, never as an absent value (S9A-04).
///
/// Caller: the `a_store_failure_is_an_error` checks of S9b to S9g.
pub struct FaultyRead<R: RegistryRead> {
    inner: R,
    nth: usize,
    calls: Cell<usize>,
}

impl<R: RegistryRead> FaultyRead<R> {
    /// A view that fails the `nth` read (the first read is number 1).
    pub fn new(inner: R, nth: usize) -> FaultyRead<R> {
        FaultyRead {
            inner,
            nth,
            calls: Cell::new(0),
        }
    }

    /// How many reads were made (the failed one included).
    pub fn calls(&self) -> usize {
        self.calls.get()
    }
}

impl<R: RegistryRead> Gate for FaultyRead<R> {
    fn before(&self, _method: &'static str) -> Result<(), StoreError> {
        let call = self.calls.get().saturating_add(1);
        self.calls.set(call);
        if call == self.nth {
            Err(StoreError::Unavailable)
        } else {
            Ok(())
        }
    }
}

/// A registry view that counts the reads it passes on, per method.
///
/// Caller: the one-read-per-check tests of S9g, the bounded-work tests of the sweeps.
pub struct CountingRead<R: RegistryRead> {
    inner: R,
    counts: RefCell<BTreeMap<&'static str, usize>>,
}

impl<R: RegistryRead> CountingRead<R> {
    /// A view over `inner` that has counted nothing yet.
    pub fn new(inner: R) -> CountingRead<R> {
        CountingRead {
            inner,
            counts: RefCell::new(BTreeMap::new()),
        }
    }

    /// The reads counted so far, by method name.
    pub fn counts(&self) -> BTreeMap<&'static str, usize> {
        self.counts.borrow().clone()
    }

    /// The reads counted so far, all methods together.
    pub fn total(&self) -> usize {
        self.counts.borrow().values().sum()
    }
}

impl<R: RegistryRead> Gate for CountingRead<R> {
    fn before(&self, method: &'static str) -> Result<(), StoreError> {
        let mut counts = self.counts.borrow_mut();
        let count = counts.entry(method).or_insert(0);
        *count = count.saturating_add(1);
        Ok(())
    }
}

macro_rules! delegate_registry_read_through_gate {
    ($wrapper:ident; $($(#[$meta:meta])* fn $name:ident(&self $(, $arg:ident : $ty:ty)*) -> $ret:ty;)*) => {
        impl<R: RegistryRead> RegistryRead for $wrapper<R> {
            $(
                fn $name(&self $(, $arg: $ty)*) -> Result<$ret, StoreError> {
                    Gate::before(self, stringify!($name))?;
                    self.inner.$name($($arg),*)
                }
            )*
        }
    };
}

macro_rules! delegate_faulty {
    ($($t:tt)*) => { delegate_registry_read_through_gate!(FaultyRead; $($t)*); };
}

macro_rules! delegate_counting {
    ($($t:tt)*) => { delegate_registry_read_through_gate!(CountingRead; $($t)*); };
}

registry_read_methods!(delegate_faulty);
registry_read_methods!(delegate_counting);

// ---- the fixture ---------------------------------------------------------------------------------

/// The day every fixture starts on: 2027-01-15 (a day start).
fn fixture_today() -> DayStart {
    DayStart::of(UnixTime::from_secs(1_800_000_000))
}

/// A registry with accounts built for tests, and spare ids and a spare token to build more.
///
/// `Fixture::new()` is an empty registry; `Fixture::personal()` has one personal account (its owner,
/// one active device, one family with its first token) and `Fixture::business(admins, members)` a
/// business account with an owner, admins and members, each with devices. The fields name the
/// PRIMARY account's ids (`account`, `owner`, `device`, `family`, `token`): in `new()` they are
/// spare ids no row uses yet.
///
/// Caller: the tests of every registry lane (S9b to S9i), S34b, S40a.
pub struct Fixture {
    /// The registry the tests apply to and read from.
    pub reg: MemRegistry,
    /// The generator the fixture draws ids and keys from.
    pub rng: SeededRng,
    /// The day the fixture's rows were made.
    pub today: DayStart,
    /// The primary account.
    pub account: AccountId,
    /// The primary account's owner.
    pub owner: MemberId,
    /// The owner's first device.
    pub device: DeviceId,
    /// The family of that device.
    pub family: FamilyId,
    /// The first token of that family.
    pub token: TestToken,
    /// The admins of a business fixture (the owner is not among them).
    pub admins: Vec<MemberId>,
    /// The plain members of a business fixture.
    pub members: Vec<MemberId>,
    /// The next team-log position handed to a device.
    next_seq: u64,
}

impl Fixture {
    /// An empty registry with spare ids.
    pub fn new() -> Fixture {
        let mut rng = SeededRng::new(0x5eed_f1c5);
        let account = AccountId::from_bytes(rng.bytes::<16>());
        let owner = MemberId::from_bytes(rng.bytes::<16>());
        let device = DeviceId::from_bytes(rng.bytes::<16>());
        let family = FamilyId::from_bytes(rng.bytes::<16>());
        let token = TestToken::new(&mut rng);
        Fixture {
            reg: MemRegistry::new(),
            rng,
            today: fixture_today(),
            account,
            owner,
            device,
            family,
            token,
            admins: Vec::new(),
            members: Vec::new(),
            next_seq: 1,
        }
    }

    /// A fixture with one personal account: its owner (active), one active device and one family
    /// with its first token (`token`, generation 0, unused).
    pub fn personal() -> Fixture {
        let mut fixture = Fixture::new();
        let account = fixture.account;
        let owner = fixture.owner;
        let account_row = fixture.account_row(account, AccountKind::Personal);
        let owner_row = fixture.member_row(account, owner, AccountRole::Owner, MemberState::Active);
        let device_row = fixture.device_row(account, owner, fixture.device, DeviceState::Active);
        let family_row = family::first(
            account,
            owner,
            fixture.device,
            fixture.family,
            fixture.token.hash,
            fixture.today,
        );
        fixture.reg.seed(&[
            Change::PutAccount(account_row),
            Change::PutMember(owner_row),
            Change::PutDevice(device_row),
            Change::PutFamily(family_row),
        ]);
        fixture
    }

    /// A fixture with one business account: an owner, `admins` admins and `members` members, all
    /// active; the owner and each admin has two active devices, member `i` has `1 + i % 3`.
    pub fn business(admins: u8, members: u8) -> Fixture {
        let mut fixture = Fixture::new();
        let account = fixture.account;
        let owner = fixture.owner;
        let account_row = fixture.account_row(account, AccountKind::Business);
        let owner_row = fixture.member_row(account, owner, AccountRole::Owner, MemberState::Active);
        let device_row = fixture.device_row(account, owner, fixture.device, DeviceState::Active);
        fixture.reg.seed(&[
            Change::PutAccount(account_row),
            Change::PutMember(owner_row),
            Change::PutDevice(device_row),
        ]);
        fixture.add_device(account, owner, DeviceState::Active);
        for _ in 0..admins {
            let admin = fixture.add_member(account, AccountRole::Admin, MemberState::Active);
            fixture.admins.push(admin);
            fixture.add_device(account, admin, DeviceState::Active);
            fixture.add_device(account, admin, DeviceState::Active);
        }
        for index in 0..members {
            let member = fixture.add_member(account, AccountRole::Member, MemberState::Active);
            fixture.members.push(member);
            for _ in 0..(1 + index % 3) {
                fixture.add_device(account, member, DeviceState::Active);
            }
        }
        fixture
    }

    /// A draw of 16 random bytes.
    fn id_bytes(&mut self) -> [u8; 16] {
        self.rng.bytes::<16>()
    }

    /// An account row of this kind: writable, entitlement-less, the fixture's policy.
    pub fn account_row(&self, account: AccountId, kind: AccountKind) -> AccountRow {
        AccountRow {
            account,
            kind,
            meta_group: MetaGroupId::FIRST,
            region: None,
            state: AccountState::Writable,
            holds: Holds::empty(),
            ban_until: None,
            links_disabled: false,
            opaque_setup: None,
            entitlement: None,
            entitlement_version: 0,
            period_until: None,
            quota: ByteCount::gib(10),
            seats: 1,
            retention: Span::days(30),
            regions_allowed: RegionSet::empty(),
            features: Features::empty(),
            operator_seq: 0,
            step_due: None,
            policy: AccountPolicy {
                core: fixture_policy(kind),
                rest: PolicyRest::empty(),
            },
            policy_epoch: PolicyEpoch::new(1),
            genesis_hash: None,
            audit_pub: None,
            escrow_pub: None,
            min_client: None,
        }
    }

    /// A member row: a person with fresh keys.
    pub fn member_row(
        &self,
        account: AccountId,
        member: MemberId,
        role: AccountRole,
        state: MemberState,
    ) -> MemberRow {
        MemberRow {
            account,
            member,
            kind: MemberKind::Person,
            role,
            admin_scope: None,
            managed: false,
            state,
            sign_pub: PublicKey32::from_bytes(derived_bytes(member.as_bytes(), 1)),
            kx_pub: derived_bytes(member.as_bytes(), 2),
            pq_pub: None,
            quota_cap: None,
            log_seq: 0,
            added_at: self.today,
            removed_at: None,
            app: None,
        }
    }

    /// A device row with fresh keys, in this state (a pending one has no hold yet).
    pub fn device_row(
        &self,
        account: AccountId,
        member: MemberId,
        device: DeviceId,
        state: DeviceState,
    ) -> DeviceRow {
        DeviceRow {
            device,
            account,
            member,
            sign_pub: PublicKey32::from_bytes(derived_bytes(device.as_bytes(), 1)),
            kx_pub: derived_bytes(device.as_bytes(), 2),
            pq_pub: None,
            state,
            enrolled_by: match state {
                DeviceState::Pending => EnrolledBy::Quorum,
                DeviceState::Active | DeviceState::Revoked => EnrolledBy::OwnDevice,
            },
            hold_until: None,
            evidence: None,
            label_sealed: None,
            push_sealed: None,
            p2p_id: None,
            wipe_requested_at: None,
            last_seen: self.today,
            added_seq: 0,
            removed_seq: None,
        }
    }

    /// Adds a member of the account (a person with fresh ids and keys) and returns its id.
    pub fn add_member(
        &mut self,
        account: AccountId,
        role: AccountRole,
        state: MemberState,
    ) -> MemberId {
        let member = MemberId::from_bytes(self.id_bytes());
        let row = self.member_row(account, member, role, state);
        self.reg.seed(&[Change::PutMember(row)]);
        member
    }

    /// Adds a device of the member in this state and returns its id. The device gets the next
    /// team-log position as its `added_seq`.
    pub fn add_device(
        &mut self,
        account: AccountId,
        member: MemberId,
        state: DeviceState,
    ) -> DeviceId {
        let device = DeviceId::from_bytes(self.id_bytes());
        let mut row = self.device_row(account, member, device, state);
        row.added_seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        self.reg.seed(&[Change::PutDevice(row)]);
        device
    }

    /// Adds a pending device of the member whose enrollment hold ends at `hold_until` (exact) and
    /// returns its id.
    pub fn pending_device(
        &mut self,
        account: AccountId,
        member: MemberId,
        hold_until: LeaderTime,
    ) -> DeviceId {
        let device = DeviceId::from_bytes(self.id_bytes());
        let mut row = self.device_row(account, member, device, DeviceState::Pending);
        row.hold_until = Some(hold_until);
        row.added_seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        self.reg.seed(&[Change::PutDevice(row)]);
        device
    }

    /// Adds a family of the device with a fresh first token and returns the ids and the token.
    pub fn add_family(&mut self, device: DeviceId) -> Option<(FamilyId, TestToken)> {
        let row = match self.reg.device(&device) {
            Ok(Some(row)) => row,
            Ok(None) | Err(_) => return None,
        };
        let family_id = FamilyId::from_bytes(self.id_bytes());
        let token = TestToken::new(&mut self.rng);
        let family = family::first(
            row.account,
            row.member,
            device,
            family_id,
            token.hash,
            self.today,
        );
        self.reg.seed(&[Change::PutFamily(family)]);
        Some((family_id, token))
    }

    /// Changes the account's row with `edit` and writes it back; `false` when there is no such
    /// account.
    pub fn set_account(&mut self, account: AccountId, edit: impl FnOnce(&mut AccountRow)) -> bool {
        match self.reg.account(&account) {
            Ok(Some(mut row)) => {
                edit(&mut row);
                self.reg.seed(&[Change::PutAccount(row)]);
                true
            }
            _ => false,
        }
    }

    /// The context of an entry in group 0 at this Raft log index and leader stamp.
    pub fn ctx(&self, index: u64, unix: u64) -> ApplyCtx {
        ApplyCtx::new(
            MetaGroupId::FIRST,
            LogIndex::new(index),
            UnixTime::from_secs(unix),
        )
    }

    /// Commits the changes of an apply into the registry and returns its events.
    pub fn commit<R>(&mut self, applied: &Applied<R>) -> Result<Vec<DerivedEvent>, StoreError> {
        self.reg.commit(&applied.changes)?;
        Ok(applied.events.clone())
    }
}

impl Default for Fixture {
    fn default() -> Fixture {
        Fixture::new()
    }
}

/// Bytes derived from an id and a salt, so a fixture's keys are a function of its ids.
fn derived_bytes(id: &[u8; 16], salt: u8) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"azlin registry fixture keys");
    hasher.update(&[salt]);
    hasher.update(id);
    *hasher.finalize().as_bytes()
}

/// The policy values of the fixtures: FIXTURE values, not the defaults of planning/architecture.md
/// section 5.10 (those are azlin-policy's table, COMMON-W1R R11); a test that depends on a value
/// sets it.
fn fixture_policy(kind: AccountKind) -> PolicyCore {
    let business = kind == AccountKind::Business;
    PolicyCore {
        credential_ttl: if business {
            Span::hours(1)
        } else {
            Span::hours(12)
        },
        device_approval: if business {
            DeviceApproval::SelfOrQuorum
        } else {
            DeviceApproval::SelfOnly
        },
        max_devices_per_member: 10,
        managed_default: business,
        sso_required: false,
        sso_max_age: None,
        enroll_hold: Span::hours(48),
        passkey_recovery: !business,
        escrow_open_wait: Span::hours(72),
        audit_level: AuditLevel::None,
        admin_quorum: if business { 2 } else { 1 },
        browser_devices: true,
        external_sharing: ExternalSharing::Allowed,
    }
}

// ---- the golden registry, the invariants, the mutations ------------------------------------------

/// A registry with every kind of row, built from fixed bytes: the input of the digest golden
/// (S9A-08). Changing any value here, or the encoding of any field, changes its digest.
pub fn golden_registry() -> MemRegistry {
    let mut reg = MemRegistry::new();
    reg.seed(&golden_changes());
    reg
}

/// The changes that build [`golden_registry`], in the order they are written: a test that writes
/// them in another order (the digest does not depend on it) or one at a time uses them.
pub fn golden_changes() -> Vec<Change> {
    let account = AccountId::from_bytes([0x11; 16]);
    let owner = MemberId::from_bytes([0x21; 16]);
    let app = MemberId::from_bytes([0x22; 16]);
    let device = DeviceId::from_bytes([0x31; 16]);
    let pending = DeviceId::from_bytes([0x32; 16]);
    let revoked = DeviceId::from_bytes([0x33; 16]);
    let family = FamilyId::from_bytes([0x41; 16]);
    let day = |n: u64| DayStart::of(UnixTime::from_secs(1_800_000_000 + n * 86_400));
    let small = text;

    let account_row = AccountRow {
        account,
        kind: AccountKind::Business,
        meta_group: MetaGroupId::FIRST,
        region: Some(RegionId::new(2)),
        state: AccountState::ReadOnly,
        holds: Holds::sample(),
        ban_until: Some(day(40)),
        links_disabled: true,
        opaque_setup: Some(blob(0xa1, 40)),
        entitlement: Some(signed(0xe1, 90)),
        entitlement_version: 3,
        period_until: Some(day(30)),
        quota: ByteCount::gib(100),
        seats: 25,
        retention: Span::days(90),
        regions_allowed: RegionSet::new(vec![RegionId::new(2), RegionId::new(1)])
            .unwrap_or_else(|_| RegionSet::empty()),
        features: Features::new(vec![small("team"), small("audit"), small("future_thing")])
            .unwrap_or_else(|_| Features::empty()),
        operator_seq: 9,
        step_due: Some(day(12)),
        policy: AccountPolicy {
            core: fixture_policy(AccountKind::Business),
            rest: policy_rest(vec![0xf0, 0x0d]),
        },
        policy_epoch: PolicyEpoch::new(5),
        genesis_hash: Some([0x71; 32]),
        audit_pub: Some(PublicKey32::from_bytes([0x72; 32])),
        escrow_pub: Some(PublicKey32::from_bytes([0x73; 32])),
        min_client: Some(ClientVersion::new(0, 3, 1)),
    };
    let owner_row = MemberRow {
        account,
        member: owner,
        kind: MemberKind::Person,
        role: AccountRole::Owner,
        admin_scope: None,
        managed: true,
        state: MemberState::Active,
        sign_pub: PublicKey32::from_bytes([0x81; 32]),
        kx_pub: [0x82; 32],
        pq_pub: Some(pq_key(0x83, 24)),
        quota_cap: Some(ByteCount::gib(50)),
        log_seq: 4,
        added_at: day(0),
        removed_at: None,
        app: None,
    };
    let app_row = MemberRow {
        account,
        member: app,
        kind: MemberKind::App,
        role: AccountRole::Member,
        admin_scope: Some(GroupId::from_bytes([0x91; 16])),
        managed: false,
        state: MemberState::Suspended,
        sign_pub: PublicKey32::from_bytes([0x84; 32]),
        kx_pub: [0x85; 32],
        pq_pub: None,
        quota_cap: None,
        log_seq: 7,
        added_at: day(1),
        removed_at: Some(day(20)),
        app: Some(AppFacts {
            app_name: small("azmail"),
            scopes: scopes(vec![1, 2, 3]),
            expires_at: day(60),
            attestation_policy: Some(small("platform")),
        }),
    };
    let device_row = DeviceRow {
        device,
        account,
        member: owner,
        sign_pub: PublicKey32::from_bytes([0xb1; 32]),
        kx_pub: [0xb2; 32],
        pq_pub: None,
        state: DeviceState::Active,
        enrolled_by: EnrolledBy::OwnDevice,
        hold_until: None,
        evidence: Some(DeviceEvidence::MdmCertificate),
        label_sealed: Some(blob(0xb3, 20)),
        push_sealed: Some(blob(0xb4, 30)),
        p2p_id: Some([0xb5; 32]),
        wipe_requested_at: Some(day(8)),
        last_seen: day(10),
        added_seq: 2,
        removed_seq: None,
    };
    let pending_row = DeviceRow {
        device: pending,
        state: DeviceState::Pending,
        enrolled_by: EnrolledBy::RecoveryCode,
        hold_until: Some(UnixTime::from_secs(1_800_172_800 + 3_600)),
        evidence: None,
        label_sealed: None,
        push_sealed: None,
        p2p_id: None,
        wipe_requested_at: None,
        added_seq: 5,
        ..device_row.clone()
    };
    let revoked_row = DeviceRow {
        device: revoked,
        state: DeviceState::Revoked,
        removed_seq: Some(6),
        ..device_row.clone()
    };
    let family_row = FamilyRow {
        family,
        account,
        member: owner,
        device,
        current: TokenHash::from_bytes([0xc1; 32]),
        used: UsedHashes::new(vec![
            TokenHash::from_bytes([0xc2; 32]),
            TokenHash::from_bytes([0xc3; 32]),
        ])
        .unwrap_or_else(|_| UsedHashes::empty()),
        generation: Generation::new(2),
        current_used: true,
        created_at: day(0),
        rotated_at: day(9),
        last_used: day(10),
        revoked_at: Some(day(11)),
        reason: Some(RevokeReason::Reuse),
    };
    let revocations = [
        RevocationRow {
            subject: RevocationSubject::Family(family),
            at: day(11),
            reason: RevokeReason::Reuse,
            prune_after: None,
        },
        RevocationRow {
            subject: RevocationSubject::Device(revoked),
            at: day(12),
            reason: RevokeReason::DeviceRemoved,
            prune_after: None,
        },
        RevocationRow {
            subject: RevocationSubject::Member(account, app),
            at: day(20),
            reason: RevokeReason::MemberRemoved,
            prune_after: None,
        },
        RevocationRow {
            subject: RevocationSubject::CredentialNonce(CredentialNonce::from_bytes([0xd1; 16])),
            at: day(13),
            reason: RevokeReason::Operator,
            prune_after: Some(day(14)),
        },
        RevocationRow {
            subject: RevocationSubject::KeyEpoch(MetaGroupId::FIRST, KeyEpoch::new(3)),
            at: day(14),
            reason: RevokeReason::Compromised,
            prune_after: None,
        },
    ];
    let log = [
        LogLine {
            account,
            at: day(11),
            action: LogAction::TokenReuse,
            by: Some(LogActor::Member(owner)),
            detail: small("family"),
        },
        LogLine {
            account,
            at: day(12),
            action: LogAction::Ban,
            by: Some(LogActor::Operator),
            detail: SmallText::empty(),
        },
    ];
    let anchors = AnchorSet {
        payments: vec![KeyWindow {
            public: PublicKey32::from_bytes([0xe2; 32]),
            not_before: UnixTime::from_secs(1_700_000_000),
            not_after: None,
            revoked_from: None,
        }],
        operator: vec![KeyWindow {
            public: PublicKey32::from_bytes([0xe3; 32]),
            not_before: UnixTime::from_secs(1_700_000_000),
            not_after: Some(UnixTime::from_secs(1_900_000_000)),
            revoked_from: Some(UnixTime::from_secs(1_850_000_000)),
        }],
        identity: vec![(
            MetaGroupId::FIRST,
            KeyWindow {
                public: PublicKey32::from_bytes([0xe4; 32]),
                not_before: UnixTime::from_secs(1_700_000_000),
                not_after: None,
                revoked_from: None,
            },
        )],
        map_epoch: 6,
    };
    let key_row = KeyEpochRow {
        group: MetaGroupId::FIRST,
        kind: KeyKind::Credential,
        epoch: KeyEpoch::new(3),
        public: PublicKey32::from_bytes([0xf1; 32]),
        cert: Some(signed(0xf2, 60)),
        not_before: UnixTime::from_secs(1_799_000_000),
        not_after: UnixTime::from_secs(1_801_600_000),
        state: KeyState::Previous,
        failure: Some(KeyFailure::ProbeTimedOut),
        sealed: vec![
            (VoterId::new(1), blob(0xf3, 48)),
            (VoterId::new(2), blob(0xf4, 48)),
        ],
    };

    let mut changes = vec![
        Change::PutAccount(account_row),
        Change::PutMember(owner_row),
        Change::PutMember(app_row),
        Change::PutDevice(device_row),
        Change::PutDevice(pending_row),
        Change::PutDevice(revoked_row),
        Change::PutFamily(family_row),
    ];
    changes.extend(revocations.into_iter().map(Change::PutRevocation));
    changes.extend(log.into_iter().map(Change::AppendLog));
    changes.push(Change::PutAnchors(anchors));
    changes.push(Change::PutVoters(
        VoterSet::new(vec![VoterId::new(1), VoterId::new(2), VoterId::new(3)])
            .unwrap_or_else(|_| VoterSet::empty()),
    ));
    changes.push(Change::PutKeyEpoch(key_row));
    changes
}

/// Checks that a registry is consistent the way fixtures are built: every account has exactly one
/// owner and the owner is active; every member's account exists; every device belongs to a member
/// of its account; every family belongs to a device of its account and member; a pending device
/// that was enrolled by a recovery code has a hold; no member or device row is orphaned. `Err` says
/// what is wrong.
pub fn check_fixture_invariants(r: &impl RegistryRead) -> Result<(), String> {
    let mut after: Option<AccountId> = None;
    loop {
        let accounts = r
            .accounts_page(after.as_ref(), PageLimit::MAX)
            .map_err(|e| e.to_string())?;
        for account in &accounts {
            check_account(r, account)?;
        }
        if accounts.len() < PageLimit::MAX.get() {
            return Ok(());
        }
        after = accounts.last().map(|row| row.account);
    }
}

/// The checks of one account's rows.
fn check_account(r: &impl RegistryRead, account: &AccountRow) -> Result<(), String> {
    let id = account.account;
    let members = r
        .members_page(&id, None, PageLimit::MAX)
        .map_err(|e| e.to_string())?;
    let owners = members
        .iter()
        .filter(|member| member.role == AccountRole::Owner)
        .count();
    if owners != 1 {
        return Err(format!("account {id:?} has {owners} owners, not one"));
    }
    if members
        .iter()
        .any(|member| member.role == AccountRole::Owner && member.state != MemberState::Active)
    {
        return Err(format!("the owner of account {id:?} is not active"));
    }
    let devices = r
        .devices_page(&id, None, PageLimit::MAX)
        .map_err(|e| e.to_string())?;
    for device in &devices {
        if !members.iter().any(|member| member.member == device.member) {
            return Err(format!(
                "device {:?} belongs to no member of its account",
                device.device
            ));
        }
        if device.state == DeviceState::Pending
            && device.enrolled_by == EnrolledBy::RecoveryCode
            && device.hold_until.is_none()
        {
            return Err(format!(
                "pending device {:?} on the recovery path has no hold",
                device.device
            ));
        }
    }
    let families = r
        .families_page(&id, None, PageLimit::MAX)
        .map_err(|e| e.to_string())?;
    for family in &families {
        let device = devices.iter().find(|device| device.device == family.device);
        match device {
            None => {
                return Err(format!(
                    "family {:?} belongs to no device of its account",
                    family.family
                ))
            }
            Some(device) if device.member != family.member => {
                return Err(format!(
                    "family {:?} names another member than its device",
                    family.family
                ))
            }
            Some(_) => {}
        }
    }
    Ok(())
}

/// For every field of the first row of every table of the registry (and of the nested policy and
/// app facts) calls `f(table, field, registry)` with a copy of `base` in which that one field has
/// another value. Every such copy must have another digest than `base` (S9A-09): a field that is
/// not part of the digest is found by it. A table with no row in `base` is skipped.
pub fn for_each_field_mutation(
    base: &MemRegistry,
    mut f: impl FnMut(&'static str, &'static str, MemRegistry),
) -> Result<(), StoreError> {
    fn put(base: &MemRegistry, change: Change) -> MemRegistry {
        let mut copy = base.clone();
        copy.seed(&[change]);
        copy
    }
    if let Some(account) = base.accounts_page(None, PageLimit::ONE)?.into_iter().next() {
        for (field, row) in account.field_mutations() {
            f("reg_account", field, put(base, Change::PutAccount(row)));
        }
        for (field, core) in account.policy.core.field_mutations() {
            let mut row = account.clone();
            row.policy.core = core;
            f("reg_account", field, put(base, Change::PutAccount(row)));
        }
        for (field, row) in account.policy.field_mutations() {
            let mut copy = account.clone();
            copy.policy = row;
            f("reg_account", field, put(base, Change::PutAccount(copy)));
        }
        for member in base.members_page(&account.account, None, PageLimit::MAX)? {
            for (field, row) in member.field_mutations() {
                f("reg_member", field, put(base, Change::PutMember(row)));
            }
            if let Some(facts) = &member.app {
                for (field, facts) in facts.field_mutations() {
                    let mut row = member.clone();
                    row.app = Some(facts);
                    f("reg_member", field, put(base, Change::PutMember(row)));
                }
            }
        }
        for device in base.devices_page(&account.account, None, PageLimit::MAX)? {
            for (field, row) in device.field_mutations() {
                f("reg_device", field, put(base, Change::PutDevice(row)));
            }
        }
        for family in base.families_page(&account.account, None, PageLimit::MAX)? {
            for (field, row) in family.field_mutations() {
                f("reg_family", field, put(base, Change::PutFamily(row)));
            }
        }
    }
    for revocation in base.revocations_page(None, PageLimit::MAX)? {
        for (field, row) in revocation.field_mutations() {
            f(
                "reg_revocation",
                field,
                put(base, Change::PutRevocation(row)),
            );
        }
    }
    for key in base.key_epochs_page(None, PageLimit::MAX)? {
        for (field, row) in key.field_mutations() {
            f("reg_key_epoch", field, put(base, Change::PutKeyEpoch(row)));
        }
    }
    Ok(())
}

/// The log lines of an account as the log shows them, for a test that compares logs.
pub fn log_of(r: &impl RegistryRead, account: &AccountId) -> Result<Vec<LoggedLine>, StoreError> {
    r.log_page(account, None::<LogSeq>, PageLimit::MAX)
}

/// The key of a key epoch row, for a test that pages them.
pub fn key_of(row: &KeyEpochRow) -> KeyEpochKey {
    KeyEpochKey::of(row)
}
