//! The test kit every registry lane builds its tests from (feature `testkit`, and `cfg(test)`):
//! a seeded generator, fixtures, wrappers that fail or count reads, the golden registry and the
//! mutation machinery behind the digest checks (planning/architecture.md section 1.4 rules 1 and 2:
//! "the simulator injects every fault the real world has"; build unit S9, lane W1-S9a).
//!
//! Names other lanes' tests use: [`Fixture`] (`new`, `personal`, `business`, `add_device`,
//! `pending_device`, `set_account`, `ctx`, `commit`), [`golden_registry`],
//! [`check_fixture_invariants`], [`for_each_field_mutation`], [`FaultyRead`], [`CountingRead`],
//! [`SeededRng`], [`SeededEntropy`], [`TestToken`], [`signing_key`], [`key_proof`], [`keys_with`],
//! [`filler_keys`]. Add, never rename.
//!
//! KEYS. A row holds 4,291 bytes of public keys. Where a test signs, it takes [`signing_key`] and puts
//! [`keys_with`] into the row. Where it does not, the row holds filler of the right length
//! ([`filler_keys`]), which costs nothing to make and verifies nothing.
//!
//! The kit is code like any other (no `unwrap`, no `expect`): where a helper can fail it returns the
//! failure. A value made of constants of this file that is refused all the same ends the test
//! ([`made`]), because a fixture that went on without its keys would test nothing.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use azlin_contract::ReadOnlyWhy;
use azlin_keys::{Entropy, EntropyError, Epoch, Secret, Span, UnixTime};
use azlin_regbase::{
    bundle_lens, new_key_suite, sign_key_proof, AccountId, AccountKind, AccountRole, AnchorSet,
    AnchorsFrom, ClientVersion, CredentialNonce, DayStart, DeviceId, DocumentKey, Exporter,
    FamilyId, Features, Generation, GroupId, HardwareChip, HardwareKey, HardwareKind,
    HardwareSignature, KeyEpoch, KeyWindow, LeaderTime, LogIndex, MapEpoch, MapHash, MapMark,
    MemberId, MemberKind, MetaGroupEpoch, MetaGroupId, PolicyEpoch, ProofPurpose, RegionId,
    RegionSet, SealPublic, SealedBlob, SignedBytes, SignerId, SignerPublic, SmallText,
    StrongColumns, TokenHash, UsedHashes, UserGroupId, VoterId,
};
use azlin_seams::{hash48, ByteCount, Hash48};

use crate::apply::{Applied, ApplyCtx};
use crate::entries::{EntriesLimit, EntryKey, EntryRow, LogMark, LogOf};
use crate::error::StoreError;
use crate::events::DerivedEvent;
use crate::family;
use crate::policy::{
    AccountPolicy, AuditLevel, DeviceApproval, ExternalSharing, PolicyCore, PolicyRest,
};
use crate::rows::{
    AccountRow, AccountState, AppFacts, AppScopes, DeviceEvidence, DeviceRow, DeviceState,
    EnrolledBy, FamilyRow, GroupMemberRow, GroupPolicyRow, GroupRow, Holds, KeyEpochRow,
    KeyFailure, KeyKind, KeyState, LogAction, LogActor, LogLine, MemberRow, MemberState,
    ProofOnConnection, RevocationRow, RevocationSubject, RevokeReason, VoterSet,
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
    SignerId,
    Hash48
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

/// A value made of constants of this file. A refusal means that the kit itself is wrong, for example a
/// key with a length its suite does not have, and ends the test that asked for it.
#[allow(clippy::panic)]
fn made<T, E: core::fmt::Debug>(value: Result<T, E>) -> T {
    match value {
        Ok(value) => value,
        // gate:panic! allow: only tests compile the kit, and a fixture without its keys would test nothing
        Err(error) => panic!("the kit made a value that is refused: {error:?}"),
    }
}

/// `len` bytes that are a function of `part` and `seed`: they have the length of a key and are nobody's.
fn filler(part: &str, seed: &[u8], len: usize) -> Vec<u8> {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"azlin registry fixture keys");
    hasher.update(part.as_bytes());
    hasher.update(seed);
    let mut out = vec![0u8; len];
    hasher.finalize_xof().fill(&mut out);
    out
}

/// The two bundles of a row in which nobody signs: filler of the right length, one per seed.
///
/// Caller: the rows of [`Fixture`], the tests of every registry lane.
pub fn filler_keys(seed: &[u8]) -> StrongColumns {
    let suite = new_key_suite();
    let (kem_len, sig_len) = made(bundle_lens(suite));
    made(StrongColumns::new(
        suite,
        filler("kem", seed, kem_len),
        filler("sig", seed, sig_len),
    ))
}

/// The two bundles filled with one byte each, for a row whose printed form a test searches for them.
fn repeated_keys(kem: u8, sig: u8) -> StrongColumns {
    let suite = new_key_suite();
    let (kem_len, sig_len) = made(bundle_lens(suite));
    made(StrongColumns::new(
        suite,
        vec![kem; kem_len],
        vec![sig; sig_len],
    ))
}

/// A signer's public key that is filler: for anchors and key epochs under which nothing is verified.
///
/// Caller: the tests of the store, the digest and the key revocation.
pub fn filler_signer(byte: u8) -> SignerPublic {
    let suite = new_key_suite();
    let (_, sig_len) = made(bundle_lens(suite));
    made(SignerPublic::new(suite, &vec![byte; sig_len]))
}

/// A key to seal to that is filler (a team's audit or escrow key).
///
/// Caller: [`golden_registry`], the tests of the account commands.
pub fn filler_seal_key(byte: u8) -> SealPublic {
    let suite = new_key_suite();
    let (kem_len, _) = made(bundle_lens(suite));
    made(SealPublic::new(suite, vec![byte; kem_len]))
}

/// A real signing key, the same one for the same seed: a device, an app principal or a voter of a test
/// that signs. Making one takes some milliseconds in a debug build.
///
/// Caller: the tests of the proofs of S9b and S9c, the key custody of S9f.
pub fn signing_key(seed: u8) -> DocumentKey {
    // the generator takes odd seeds only, so the byte goes above the lowest bit
    let seed = 0x6b65_7900 | (u64::from(seed) << 1);
    made(DocumentKey::generate(&mut SeededEntropy::new(seed)))
}

/// The connection of a test: its exporter is one repeated byte.
pub fn connection(byte: u8) -> Exporter {
    Exporter::from_bytes([byte; Exporter::LEN])
}

/// The proof somebody with `key` makes on the connection of this byte. The same arguments give the same
/// proof.
///
/// Caller: the tests of S9b and S9c.
pub fn key_proof(
    purpose: ProofPurpose,
    account: &AccountId,
    subject: &[u8; 16],
    connection: u8,
    key: &DocumentKey,
) -> ProofOnConnection {
    let exporter = self::connection(connection);
    let proof = made(sign_key_proof(
        purpose,
        account,
        subject,
        &exporter,
        key,
        &mut SeededEntropy::new(0x7072_6f6f),
    ));
    ProofOnConnection { exporter, proof }
}

impl ProofOnConnection {
    /// The same proof with the signature of a chip beside it.
    pub fn with_hardware(self, signature: HardwareSignature) -> ProofOnConnection {
        ProofOnConnection {
            proof: self.proof.with_hardware(signature),
            ..self
        }
    }
}

/// A cluster map with this number. Maps with the same number are the same one, unless a test says otherwise
/// ([`another_map`]).
pub fn map_mark(number: u64) -> MapMark {
    made(MapMark::new(
        made(MapEpoch::new(number).ok_or("a map has a number from 1 on")),
        MapHash::of(&format!("map {number}")),
    ))
}

/// Another map with this number.
pub fn another_map(number: u64) -> MapMark {
    made(MapMark::new(
        map_mark(number).number(),
        MapHash::of(&format!("another map {number}")),
    ))
}

/// Anchors from the map with this number.
pub fn from_map(number: u64) -> AnchorsFrom {
    AnchorsFrom::Map(map_mark(number))
}

/// The bundles of a row whose owner signs with `key`: the real signing bundle beside a KEM bundle that is
/// filler.
///
/// Caller: the tests of the proofs of S9b and S9c.
pub fn keys_with(key: &DocumentKey) -> StrongColumns {
    let public = key.public();
    let (kem_len, _) = made(bundle_lens(public.suite()));
    made(StrongColumns::new(
        public.suite(),
        filler("kem", public.id().as_bytes(), kem_len),
        public.keys().to_vec(),
    ))
}

/// A key inside a security chip that nobody has the secret of: the base point of P-256, a constant that
/// every description of the curve prints.
///
/// Caller: the tests of the rows and of an enrollment that names a hardware key.
pub fn public_point(chip: HardwareChip) -> HardwareKey {
    const BASE_POINT: [u8; HardwareKey::PUBLIC_LEN] = [
        0x04, 0x6b, 0x17, 0xd1, 0xf2, 0xe1, 0x2c, 0x42, 0x47, 0xf8, 0xbc, 0xe6, 0xe5, 0x63, 0xa4,
        0x40, 0xf2, 0x77, 0x03, 0x7d, 0x81, 0x2d, 0xeb, 0x33, 0xa0, 0xf4, 0xa1, 0x39, 0x45, 0xd8,
        0x98, 0xc2, 0x96, 0x4f, 0xe3, 0x42, 0xe2, 0xfe, 0x1a, 0x7f, 0x9b, 0x8e, 0xe7, 0xeb, 0x4a,
        0x7c, 0x0f, 0x9e, 0x16, 0x2b, 0xce, 0x33, 0x57, 0x6b, 0x31, 0x5e, 0xce, 0xcb, 0xb6, 0x40,
        0x68, 0x37, 0xbf, 0x51, 0xf5,
    ];
    made(HardwareKey::new(HardwareKind::P256, chip, &BASE_POINT))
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

/// The bytes with the last one changed: a bundle keeps the length its suite wants.
fn last_byte_changed(bytes: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    if let Some(last) = out.last_mut() {
        *last ^= 1;
    }
    out
}

impl Vary for StrongColumns {
    fn mutated(&self) -> StrongColumns {
        made(StrongColumns::new(
            self.suite(),
            self.kem_pub().to_vec(),
            last_byte_changed(self.sig_pub()),
        ))
    }

    fn sample() -> StrongColumns {
        filler_keys(b"sample")
    }
}

impl Vary for SignerPublic {
    fn mutated(&self) -> SignerPublic {
        made(SignerPublic::new(
            self.suite(),
            &last_byte_changed(self.keys()),
        ))
    }

    fn sample() -> SignerPublic {
        filler_signer(9)
    }
}

impl Vary for SealPublic {
    fn mutated(&self) -> SealPublic {
        made(SealPublic::new(
            self.suite(),
            last_byte_changed(self.keys()),
        ))
    }

    fn sample() -> SealPublic {
        filler_seal_key(9)
    }
}

impl Vary for HardwareKey {
    fn mutated(&self) -> HardwareKey {
        let chip = match self.chip() {
            HardwareChip::SecureEnclave => HardwareChip::Tpm,
            HardwareChip::Tpm => HardwareChip::StrongBox,
            HardwareChip::StrongBox => HardwareChip::SecureEnclave,
        };
        made(HardwareKey::new(self.kind(), chip, self.public()))
    }

    fn sample() -> HardwareKey {
        public_point(HardwareChip::SecureEnclave)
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

/// The random source of the seam over [`SeededRng`]: the same seed gives the same draws. Test keys and
/// test signatures take it.
///
/// Caller: [`signing_key`], the tests of every registry lane that sign or draw.
#[derive(Clone, Debug)]
pub struct SeededEntropy(SeededRng);

impl SeededEntropy {
    /// The source of this seed.
    pub fn new(seed: u64) -> SeededEntropy {
        SeededEntropy(SeededRng::new(seed))
    }
}

impl Entropy for SeededEntropy {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        for byte in out.iter_mut() {
            *byte = (self.0.next_u64() >> 24) as u8;
        }
        Ok(())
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

/// The first entry of the team log of `account`. A credential names the newest entry, so an account whose
/// devices get one has at least this.
pub fn first_entry(account: AccountId) -> EntryRow {
    EntryRow {
        account,
        key: EntryKey::first_of(LogOf::Team),
        time: UnixTime::from_secs(1_800_000_000),
        hash: hash48("azlin-registry-test-entry", &[account.as_bytes()]),
        entry: vec![1; 20],
    }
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
            Change::AddEntry(first_entry(account)),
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
            Change::AddEntry(first_entry(account)),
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
            held: None,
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

    /// A member row: a person whose keys are filler of its own.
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
            keys: Some(filler_keys(member.as_bytes())),
            key_epoch: Epoch::FIRST,
            quota_cap: None,
            log_seq: 0,
            added_at: self.today,
            removed_at: None,
            app: None,
        }
    }

    /// A device row whose keys are filler of its own, with no hardware key, in this state (a pending
    /// one has no hold yet).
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
            keys: filler_keys(device.as_bytes()),
            hardware: None,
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
        held: Some(ByteCount::gib(120)),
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
        genesis_hash: Some(Hash48::from_bytes([0x71; 48])),
        audit_pub: Some(filler_seal_key(0x72)),
        escrow_pub: Some(filler_seal_key(0x73)),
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
        keys: Some(repeated_keys(0x82, 0x83)),
        key_epoch: Epoch::FIRST.next().unwrap_or(Epoch::FIRST),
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
        keys: Some(repeated_keys(0x84, 0x85)),
        key_epoch: Epoch::FIRST,
        quota_cap: None,
        log_seq: 7,
        added_at: day(1),
        removed_at: Some(day(20)),
        app: Some(AppFacts {
            apps: scopes(b"azmail\n".to_vec()),
            expires_at: Some(day(60)),
            attestation_policy: Some(small("platform")),
        }),
    };
    let device_row = DeviceRow {
        device,
        account,
        member: owner,
        keys: repeated_keys(0xb1, 0xb2),
        hardware: Some(public_point(HardwareChip::Tpm)),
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
        enrolled_by: EnrolledBy::Code,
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
            public: filler_signer(0xe2),
            not_before: UnixTime::from_secs(1_700_000_000),
            not_after: None,
            revoked_from: None,
        }],
        operator: vec![KeyWindow {
            public: filler_signer(0xe3),
            not_before: UnixTime::from_secs(1_700_000_000),
            not_after: Some(UnixTime::from_secs(1_900_000_000)),
            revoked_from: Some(UnixTime::from_secs(1_850_000_000)),
        }],
        identity: vec![(
            MetaGroupId::FIRST,
            KeyWindow {
                public: filler_signer(0xe4),
                not_before: UnixTime::from_secs(1_700_000_000),
                not_after: None,
                revoked_from: None,
            },
        )],
        from: from_map(6),
    };
    let key_row = KeyEpochRow {
        group: MetaGroupId::FIRST,
        kind: KeyKind::Credential,
        epoch: KeyEpoch::new(3),
        public: filler_signer(0xf1),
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

/// The mark of the team log of `account`, in whose rows is all that counts up to `settled`. A test that waits
/// for the end of a hold needs it: a device whose log says nothing goes on waiting.
pub fn settled_log(account: AccountId, settled: LeaderTime) -> Change {
    Change::PutLogMark(LogMark {
        account,
        log: LogOf::Team,
        run: Hash48::from_bytes([1; 48]),
        settled,
        due: None,
    })
}

/// Checks that a registry is consistent the way fixtures are built: every account has exactly one
/// owner and the owner is active; every member's account exists; every device belongs to a member
/// of its account; every family belongs to a device of its account and member; a pending device
/// that came in with a printed code or with contacts has a hold; no member or device row is orphaned. `Err` says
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
            && matches!(device.enrolled_by, EnrolledBy::Code | EnrolledBy::Contacts)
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
    for invitation in base.invitations_page(None, PageLimit::MAX)? {
        for (field, row) in invitation.field_mutations() {
            f(
                "reg_invitation",
                field,
                put(base, Change::PutInvitation(row)),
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
