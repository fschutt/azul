//! Helpers the test files share: a small chain entry that hashes its fields with SHA-384, seeded
//! chains, fake signers and verifiers of heads and restore records over `FakeScheme`, and two metadata groups that
//! sign with real keys.
//!
//! The signed bytes of a head are the TEST's own (a fixed layout under a test domain, the restore epoch
//! included: it is part of what a head signature covers): the real ones are the glue's (azlin-cbor,
//! `signing_input`). What is signed of a restore comes out of the crate.
#![allow(dead_code)]

use std::sync::LazyLock;

use azlin_chain::{
    verify_record, ChainEntry, ChainId, CredentialKey, Document, DocumentVerifier, GroupsOfMap,
    Head, HeadVerifier, RestoreNotice, RestoreRecord, RestoreRow, RestoreRows, RestoreSig,
    RestoreSigVerifier, RestoreSigner, Restores, Signed, SignedHead, StrictTrust,
    RESTORE_RECORD_V2,
};
use azlin_regbase::{document_verifier, DocumentKey, MetaGroupId};
use azlin_seams::sim::Rng;
use azlin_seams::{
    hash48, signing_input, AccountId, ChainSeq, Domain, Entropy, EntropyError, FakeScheme, Hash48,
    KeyId, RestoreEpoch, SetVerifier, SigAlg, SignatureVerifier, SpaceId, Stamp, UnixTime,
    VerifyError,
};

pub const ENTRY_DOMAIN: &str = "azlin-chain-test-entry-v1";
pub const HEAD_DOMAIN: Domain = Domain::new("azlin-chain-test-head-v1");

pub fn at(secs: u64) -> Stamp {
    UnixTime::from_secs(secs)
}

pub fn seq(n: u64) -> ChainSeq {
    ChainSeq::new(n)
}

pub fn epoch(n: u64) -> RestoreEpoch {
    RestoreEpoch::new(n)
}

pub fn team_log(fill: u8) -> ChainId {
    ChainId::team_log(AccountId::from_bytes([fill; 16]))
}

pub fn space(fill: u8) -> ChainId {
    ChainId::space(SpaceId::from_bytes([fill; 16]))
}

pub fn key(fill: u8) -> KeyId {
    KeyId::from_bytes([fill; 32])
}

/// The name of a key: the hash of its public part.
pub fn name_of(key: &KeyId) -> Hash48 {
    hash48("azlin-chain-test-key", &[key.as_bytes()])
}

/// A hash that is nobody's: `fill` repeated.
pub fn hash_of_fill(fill: u8) -> Hash48 {
    Hash48::from_bytes([fill; 48])
}

// ---------------------------------------------------------------------------------------------
// The test entry
// ---------------------------------------------------------------------------------------------

/// A chain entry of the tests: its hash is SHA-384 over `(chain, seq, prev, at, epoch, payload)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestEntry {
    pub chain: ChainId,
    pub seq: ChainSeq,
    pub prev: Hash48,
    pub at: Stamp,
    pub epoch: RestoreEpoch,
    pub payload: Vec<u8>,
    pub hash: Hash48,
}

impl TestEntry {
    pub fn hash_of(
        chain: &ChainId,
        seq: ChainSeq,
        prev: &Hash48,
        at: Stamp,
        epoch: RestoreEpoch,
        payload: &[u8],
    ) -> Hash48 {
        let kind = [chain.kind as u8];
        let seq_bytes = seq.get().to_be_bytes();
        let at_bytes = at.as_secs().to_be_bytes();
        let epoch_bytes = epoch.get().to_be_bytes();
        let parts: [&[u8]; 7] = [
            &kind,
            &chain.id,
            &seq_bytes,
            prev.as_bytes(),
            &at_bytes,
            &epoch_bytes,
            payload,
        ];
        hash48(ENTRY_DOMAIN, &parts)
    }

    /// An intact entry of the restore epoch 0: its hash is computed from its fields.
    pub fn new(
        chain: ChainId,
        seq: ChainSeq,
        prev: Hash48,
        at: Stamp,
        payload: &[u8],
    ) -> TestEntry {
        TestEntry::new_in(chain, seq, prev, at, RestoreEpoch::ZERO, payload)
    }

    /// An intact entry of the given restore epoch.
    pub fn new_in(
        chain: ChainId,
        seq: ChainSeq,
        prev: Hash48,
        at: Stamp,
        epoch: RestoreEpoch,
        payload: &[u8],
    ) -> TestEntry {
        let hash = TestEntry::hash_of(&chain, seq, &prev, at, epoch, payload);
        TestEntry {
            chain,
            seq,
            prev,
            at,
            epoch,
            payload: payload.to_vec(),
            hash,
        }
    }

    pub fn genesis(chain: ChainId, at: Stamp, payload: &[u8]) -> TestEntry {
        TestEntry::new(chain, seq(0), Hash48::ZERO, at, payload)
    }

    /// The entry after this one, in the same restore epoch.
    pub fn after(&self, at: Stamp, payload: &[u8]) -> TestEntry {
        self.after_in(at, self.epoch, payload)
    }

    /// The entry after this one, in the given restore epoch.
    pub fn after_in(&self, at: Stamp, epoch: RestoreEpoch, payload: &[u8]) -> TestEntry {
        let next = self.seq.next().expect("a test chain is short");
        TestEntry::new_in(self.chain, next, self.hash, at, epoch, payload)
    }

    /// A copy whose content changed but whose claimed hash did not: a corrupt copy.
    pub fn corrupted(&self) -> TestEntry {
        let mut copy = self.clone();
        copy.payload.push(0xEE);
        copy
    }

    pub fn head(&self) -> Head {
        Head {
            chain: self.chain,
            seq: self.seq,
            hash: self.hash,
        }
    }
}

impl ChainEntry for TestEntry {
    fn chain(&self) -> ChainId {
        self.chain
    }
    fn seq(&self) -> ChainSeq {
        self.seq
    }
    fn prev(&self) -> Hash48 {
        self.prev
    }
    fn hash(&self) -> Hash48 {
        self.hash
    }
    fn at(&self) -> Stamp {
        self.at
    }
    fn epoch(&self) -> RestoreEpoch {
        self.epoch
    }
    fn is_intact(&self) -> bool {
        self.hash
            == TestEntry::hash_of(
                &self.chain,
                self.seq,
                &self.prev,
                self.at,
                self.epoch,
                &self.payload,
            )
    }
}

/// A valid chain of `len` entries (at least 1) with non-decreasing stamps (equal ones included) and
/// non-decreasing restore epochs (a restore now and then: one in eight entries starts a new epoch).
pub fn build_chain(chain: ChainId, len: usize, rng: &mut Rng) -> Vec<TestEntry> {
    let mut out: Vec<TestEntry> = Vec::with_capacity(len);
    let mut now = 1_000_000 + rng.below(1000).unwrap_or(0);
    let mut restores = 0u64;
    for _ in 0..len {
        now += rng.below(50).unwrap_or(0);
        if rng.chance(1, 8) {
            restores += 1;
        }
        let size = rng.below(12).unwrap_or(0) as usize + 1;
        let payload = rng.bytes(size);
        let entry = match out.last() {
            None => TestEntry::new_in(
                chain,
                seq(0),
                Hash48::ZERO,
                at(now),
                RestoreEpoch::new(restores),
                &payload,
            ),
            Some(previous) => previous.after_in(at(now), RestoreEpoch::new(restores), &payload),
        };
        out.push(entry);
    }
    out
}

/// A valid chain of `len` entries with the stamps 100, 110, 120, ..., payload `e<i>` and the restore
/// epoch 0.
pub fn plain_chain(chain: ChainId, len: usize) -> Vec<TestEntry> {
    let mut out: Vec<TestEntry> = Vec::with_capacity(len);
    for i in 0..len {
        let payload = format!("e{i}");
        let stamp = at(100 + 10 * i as u64);
        let entry = match out.last() {
            None => TestEntry::genesis(chain, stamp, payload.as_bytes()),
            Some(previous) => previous.after(stamp, payload.as_bytes()),
        };
        out.push(entry);
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Heads
// ---------------------------------------------------------------------------------------------

/// The bytes a test head signature covers: kind, id, position, hash, restore epoch, signing stamp.
pub fn head_bytes(head: &Head, epoch: RestoreEpoch, signed_at: Stamp) -> Vec<u8> {
    let mut out = vec![head.chain.kind as u8];
    out.extend_from_slice(&head.chain.id);
    out.extend_from_slice(&head.seq.get().to_be_bytes());
    out.extend_from_slice(head.hash.as_bytes());
    out.extend_from_slice(&epoch.get().to_be_bytes());
    out.extend_from_slice(&signed_at.as_secs().to_be_bytes());
    out
}

pub fn head_preimage(head: &Head, epoch: RestoreEpoch, signed_at: Stamp) -> Vec<u8> {
    signing_input(&HEAD_DOMAIN, &head_bytes(head, epoch, signed_at))
}

/// A head of the restore epoch 0 signed by the fake key `signer`.
pub fn sign_head(head: Head, signed_at: Stamp, signer: KeyId) -> SignedHead {
    sign_head_in(head, RestoreEpoch::ZERO, signed_at, signer)
}

/// A head of the given restore epoch signed by the fake key `signer`.
pub fn sign_head_in(
    head: Head,
    epoch: RestoreEpoch,
    signed_at: Stamp,
    signer: KeyId,
) -> SignedHead {
    let sig = FakeScheme::sign(&signer, &head_preimage(&head, epoch, signed_at));
    SignedHead {
        head,
        epoch,
        signed_at,
        signer: name_of(&signer),
        sig,
    }
}

/// A head of `chain` at position `n` whose hash is derived from `(n, variant)`: two variants of
/// one position are two different entries there (a fork).
pub fn head_at(chain: ChainId, n: u64, variant: u8) -> Head {
    Head {
        chain,
        seq: seq(n),
        hash: hash48(
            "azlin-chain-test-head-hash",
            &[&n.to_be_bytes(), &[variant], &chain.id],
        ),
    }
}

/// The group key of the tests.
pub fn group_key() -> KeyId {
    key(0x61)
}

/// The map key of the tests.
pub fn map_key() -> KeyId {
    key(0x4D)
}

/// A head of `chain` at `n`, restore epoch 0, signed by the group key at `n * 10` seconds.
pub fn group_head(chain: ChainId, n: u64, variant: u8) -> SignedHead {
    sign_head(
        head_at(chain, n, variant),
        at(n.saturating_mul(10)),
        group_key(),
    )
}

/// A head of `chain` at `n` signed by the group key in the restore epoch `in_epoch` at `signed_at`
/// seconds.
pub fn group_head_in(
    chain: ChainId,
    n: u64,
    variant: u8,
    in_epoch: u64,
    signed_at: u64,
) -> SignedHead {
    sign_head_in(
        head_at(chain, n, variant),
        RestoreEpoch::new(in_epoch),
        at(signed_at),
        group_key(),
    )
}

/// A head verifier over `FakeScheme` that trusts the given keys.
pub struct FakeHeadVerifier {
    trusted: Vec<KeyId>,
}

impl FakeHeadVerifier {
    pub fn trusting(keys: &[KeyId]) -> FakeHeadVerifier {
        FakeHeadVerifier {
            trusted: keys.to_vec(),
        }
    }

    /// The verifier of the tests: it trusts the group key.
    pub fn group() -> FakeHeadVerifier {
        FakeHeadVerifier::trusting(&[group_key()])
    }
}

impl HeadVerifier for FakeHeadVerifier {
    fn verify_head(&self, h: &SignedHead) -> Result<(), VerifyError> {
        let named = self.trusted.iter().find(|key| name_of(key) == h.signer);
        FakeScheme.verify(
            SigAlg::Ed25519,
            &FakeScheme::public_key(named.ok_or(VerifyError::BadKey)?),
            &head_preimage(&h.head, h.epoch, h.signed_at),
            &h.sig,
        )
    }
}

/// A head verifier whose algorithm is unsupported: it never passes anything.
pub struct UnsupportedHeadVerifier;

impl HeadVerifier for UnsupportedHeadVerifier {
    fn verify_head(&self, _h: &SignedHead) -> Result<(), VerifyError> {
        Err(VerifyError::Unsupported(SigAlg::MlDsa65))
    }
}

// ---------------------------------------------------------------------------------------------
// What the metadata group signs: the two heads, the time, the ends of the logs
// ---------------------------------------------------------------------------------------------

/// The second metadata group. No account of the tests belongs to it.
pub const OTHER_GROUP: MetaGroupId = MetaGroupId::new(2);

/// Bytes that count up. The same begin gives the same key, and the same signature under the same text.
struct Counting(u8);

impl Entropy for Counting {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        for byte in out {
            *byte = self.0;
            self.0 = self.0.wrapping_add(1);
        }
        Ok(())
    }
}

/// A key with both algorithms, the same one for the same `n`.
pub fn document_key(n: u8) -> DocumentKey {
    DocumentKey::generate(&mut Counting(n)).expect("the source never fails")
}

/// The keys of [`MetaGroupId::FIRST`] and of [`OTHER_GROUP`].
static KEYS: LazyLock<[DocumentKey; 2]> = LazyLock::new(|| [1, 2].map(document_key));

/// The key with which a metadata group signs.
pub fn key_of(group: MetaGroupId) -> &'static DocumentKey {
    let [first, other] = &*KEYS;
    if group == OTHER_GROUP {
        other
    } else {
        first
    }
}

/// The metadata groups of a signed map, each with its keys. All accounts belong to the first one.
pub struct Groups(pub Vec<(MetaGroupId, Vec<CredentialKey>)>);

impl GroupsOfMap for Groups {
    fn group_of(&self, _account: &AccountId) -> Option<MetaGroupId> {
        self.0.first().map(|(group, _)| *group)
    }

    fn keys_of(&self, group: MetaGroupId) -> &[CredentialKey] {
        match self.0.iter().find(|(name, _)| *name == group) {
            Some((_, keys)) => keys,
            None => &[],
        }
    }
}

/// `key` signs from `from` on and before `until`.
pub fn signs_between(key: &DocumentKey, from: u64, until: u64) -> CredentialKey {
    CredentialKey {
        public: key.public().clone(),
        from: at(from),
        until: at(until),
    }
}

/// Both groups of the tests, whose keys sign for 300 years.
static GROUPS: LazyLock<Groups> = LazyLock::new(|| {
    let row = |group| (group, vec![signs_between(key_of(group), 0, 10_000_000_000)]);
    Groups(vec![row(MetaGroupId::FIRST), row(OTHER_GROUP)])
});

static SIGNATURES: LazyLock<SetVerifier> = LazyLock::new(document_verifier);

/// What a device of the tests checks documents with. It knows both groups.
pub fn documents() -> DocumentVerifier<'static> {
    documents_of(&GROUPS)
}

/// The same with other groups or keys in the map.
pub fn documents_of(groups: &Groups) -> DocumentVerifier<'_> {
    DocumentVerifier {
        groups,
        signatures: &*SIGNATURES,
    }
}

/// `says`, signed by the first group under the name of its document.
pub fn group_signs<T: Document>(says: T) -> Signed<T> {
    signs(key_of(MetaGroupId::FIRST), &T::DOMAIN, says)
}

/// `says`, signed by [`OTHER_GROUP`].
pub fn other_group_signs<T: Document>(says: T) -> Signed<T> {
    signs(key_of(OTHER_GROUP), &T::DOMAIN, says)
}

/// `says`, signed by `key` under any name.
pub fn signs<T: Document>(key: &DocumentKey, name: &Domain, says: T) -> Signed<T> {
    let text = says.text().expect("a document that somebody may sign");
    let set = key.sign(name, &text, &mut Counting(9));
    let set = set.expect("the source never fails").as_bytes().to_vec();
    Signed::new(says, key.public().id(), set).expect("its text was just written")
}

/// Another text with the signature of `signed`: what somebody makes who has no key.
pub fn forged<T: Document>(signed: &Signed<T>, says: T) -> Signed<T> {
    Signed::new(says, signed.signer(), signed.signatures().to_vec()).expect("a text")
}

// ---------------------------------------------------------------------------------------------
// Restore records
// ---------------------------------------------------------------------------------------------

pub fn restore_preimage(rec: &RestoreRecord) -> Vec<u8> {
    signing_input(&RESTORE_RECORD_V2, &rec.signed_bytes())
}

/// A signature of `rec` as it is now, by the fake key `key`, claimed for the role `by`.
pub fn restore_sig(rec: &RestoreRecord, by: RestoreSigner, key: KeyId) -> RestoreSig {
    RestoreSig {
        by,
        key: name_of(&key),
        sig: FakeScheme::sign(&key, &restore_preimage(rec)),
    }
}

/// The tree over these heads, from a copy that was made before any restore.
pub fn chain_rows(positions: Vec<Head>) -> RestoreRows {
    chain_rows_after(0, positions)
}

/// The tree over these heads, from a copy that was made after the restore `before`.
pub fn chain_rows_after(before: u64, positions: Vec<Head>) -> RestoreRows {
    let row = |head| RestoreRow::Chain {
        head,
        before: epoch(before),
    };
    RestoreRows::new(positions.into_iter().map(row)).expect("a row for each chain")
}

/// The restore `number` with these heads, from a copy that was made after the restore `before`, signed by
/// the map key.
pub fn map_signed_after(number: u64, before: u64, positions: Vec<Head>) -> RestoreNotice {
    let rows = chain_rows_after(before, positions);
    let mut record = rows
        .record(epoch(number), at(5_000 + number))
        .expect("the root of a tree in memory");
    sign_record(&mut record, false);
    RestoreNotice {
        record,
        rows: rows.show(|_| true).expect("the proofs of a tree in memory"),
    }
}

/// What a device knows that has read these restores.
pub fn read(notices: &[&RestoreNotice]) -> Restores {
    let mut known = Restores::new();
    for notice in notices {
        let restore = verify_record(notice, &StrictTrust::new(&FakeRestoreVerifier))
            .expect("signed by the map key");
        known.add(restore).expect("the restores fit together");
    }
    known
}

/// The restore `number` with these heads, every one of them shown, stamped `5_000 + number`, with no
/// signature yet.
pub fn restore_notice(number: u64, positions: Vec<Head>) -> RestoreNotice {
    restore_notice_at(number, 5_000 + number, positions)
}

/// The restore `number` with these heads, every one of them shown, stamped `at_secs`, with no
/// signature yet.
pub fn restore_notice_at(number: u64, at_secs: u64, positions: Vec<Head>) -> RestoreNotice {
    let rows = chain_rows(positions);
    RestoreNotice {
        record: rows
            .record(RestoreEpoch::new(number), at(at_secs))
            .expect("the root of a tree in memory"),
        rows: rows.show(|_| true).expect("the proofs of a tree in memory"),
    }
}

/// A restore signed by the map key (and optionally the group).
pub fn map_signed(number: u64, positions: Vec<Head>, also_group: bool) -> RestoreNotice {
    let mut notice = restore_notice(number, positions);
    sign_record(&mut notice.record, also_group);
    notice
}

/// A restore stamped `at_secs`, signed by the map key.
pub fn map_signed_at(number: u64, at_secs: u64, positions: Vec<Head>) -> RestoreNotice {
    let mut notice = restore_notice_at(number, at_secs, positions);
    sign_record(&mut notice.record, false);
    notice
}

/// Puts the signature of the map key (and optionally the group's) under a record.
pub fn sign_record(rec: &mut RestoreRecord, also_group: bool) {
    let mut signatures = vec![restore_sig(rec, RestoreSigner::MapKey, map_key())];
    if also_group {
        signatures.push(restore_sig(rec, RestoreSigner::Group, group_key()));
    }
    rec.signatures = signatures;
}

/// A restore signed by the group alone.
pub fn group_signed(number: u64, positions: Vec<Head>) -> RestoreNotice {
    let mut notice = restore_notice(number, positions);
    notice.record.signatures = vec![restore_sig(
        &notice.record,
        RestoreSigner::Group,
        group_key(),
    )];
    notice
}

/// The signature verifier of restore records over `FakeScheme`: the group key signs as `Group`, the
/// map key as `MapKey`, and a key claimed for the wrong role is a bad key.
pub struct FakeRestoreVerifier;

impl RestoreSigVerifier for FakeRestoreVerifier {
    fn verify_signature(&self, rec: &RestoreRecord, sig: &RestoreSig) -> Result<(), VerifyError> {
        let expected = match sig.by {
            RestoreSigner::Group => group_key(),
            RestoreSigner::MapKey => map_key(),
        };
        if sig.key != name_of(&expected) {
            return Err(VerifyError::BadKey);
        }
        FakeScheme.verify(
            SigAlg::Ed25519,
            &FakeScheme::public_key(&expected),
            &restore_preimage(rec),
            &sig.sig,
        )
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
