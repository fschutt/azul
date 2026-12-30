//! Helpers the test files share: typed ids and stamps, a table-driven registry (`SpaceAccess`), signed
//! log records over `FakeScheme` and an honest server that numbers them, restore requests and verified restore
//! records (the witnesses), and the compile-time proofs of what a type is NOT.
//!
//! The signed bytes of a restore request and of a restore record are the TEST's own (a fixed layout
//! under a test domain): the real ones are S43's and the glue's, and this crate never builds them.
#![allow(dead_code)]

use std::collections::BTreeSet;
use std::num::NonZeroU64;

use azlin_chain::{
    verify_record, ChainId, Head, Home, LogEnd, Position, RestoreNotice, RestoreRecord, RestoreRow,
    RestoreRows, RestoreSig, RestoreSigVerifier, RestoreSigner, Restores, StrictTrust,
    VerifiedRestore,
};
use azlin_regbase::{LogName, Place, RecordNumber, RecordPlace, SignerId};
use azlin_seams::{
    hash48, signing_input, AccountId, ChainSeq, DeviceId, Domain, Epoch, FakeScheme, Hash48, KeyId,
    MemberId, RestoreEpoch, SigAlg, SignatureVerifier, SpaceId, Stamp, UnixTime, VerifyError,
};
use azlin_sync_node::{
    BeforeRecord, DeviceAuthor, HeadRegister, HeadValue, LockTerm, LogId, LoggedRecord,
    RecordAuthor, RecordText, Requester, RestoreAuth, RestoreRequest, RestoreRequestVerifier,
    SignedRecord, SpaceAccess, Version, What, WhichLog,
};

// ---------------------------------------------------------------------------------------------
// Typed values
// ---------------------------------------------------------------------------------------------

pub fn at(secs: u64) -> Stamp {
    UnixTime::from_secs(secs)
}

pub fn space(n: u8) -> SpaceId {
    SpaceId::from_bytes([n; 16])
}

pub fn device(n: u8) -> DeviceId {
    DeviceId::from_bytes([n; 16])
}

pub fn account(n: u8) -> AccountId {
    AccountId::from_bytes([n; 16])
}

pub fn version(n: u64) -> Version {
    Version::new(n).expect("a test version is not zero")
}

pub fn seq(n: u64) -> RecordNumber {
    RecordNumber::new(n).expect("a test record number is not zero")
}

pub fn epoch(n: u64) -> RestoreEpoch {
    RestoreEpoch::new(n)
}

pub fn value(text: &str) -> HeadValue {
    HeadValue::new(text.as_bytes().to_vec())
}

pub fn log_id(space_n: u8, name_n: u8) -> LogId {
    LogId {
        space: space(space_n),
        log: WhichLog::Named {
            log: LogName::from_bytes([name_n; 16]),
        },
    }
}

pub fn hash_of_fill(fill: u8) -> Hash48 {
    Hash48::from_bytes([fill; 48])
}

/// The fake key of a device: its signing key in the tests.
pub fn device_key(n: u8) -> KeyId {
    KeyId::from_bytes([n ^ 0x5A; 32])
}

// ---------------------------------------------------------------------------------------------
// A register helper
// ---------------------------------------------------------------------------------------------

/// Writes `texts` to the register, one after another, each expecting the head, at the stamps `10, 20,
/// ...` by the device 1: the first CAS creates the register.
pub fn fill(register: &mut HeadRegister, texts: &[&str]) {
    for (i, text) in texts.iter().enumerate() {
        let expected = register.get().map(|record| record.version);
        let stamp = at(10 * (i as u64 + 1));
        let outcome = register.cas(expected, value(text), device(1), stamp, LockTerm::Unlocked);
        assert!(
            matches!(outcome, azlin_sync_node::CasOutcome::Ok { .. }),
            "fill: {outcome:?}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// The registry's view
// ---------------------------------------------------------------------------------------------

/// A table-driven `SpaceAccess`.
#[derive(Default)]
pub struct FakeAccess {
    pub readers: BTreeSet<(DeviceId, SpaceId)>,
}

impl SpaceAccess for FakeAccess {
    fn may_head_get(&self, device: DeviceId, space: SpaceId) -> bool {
        self.readers.contains(&(device, space))
    }
}

// ---------------------------------------------------------------------------------------------
// Records of a log
// ---------------------------------------------------------------------------------------------

/// A place in one of the lists that say who may write.
pub fn list_place(seq: u64, fill: u8) -> Place {
    Place {
        seq: ChainSeq::new(seq),
        hash: hash_of_fill(fill),
        restores: epoch(0),
    }
}

/// The device `n` of the member `n` as an author. Nobody looks at its two places here.
pub fn author(n: u8) -> RecordAuthor {
    RecordAuthor::Device(DeviceAuthor {
        home: Home::Here,
        member: MemberId::from_bytes([n; 16]),
        device: device(n),
        signer: SignerId::from_bytes([n; 48]),
        position: Position {
            space_chain: list_place(7, 0xC1),
            team_log: list_place(9, 0xC2),
        },
        key_epoch: Epoch::FIRST,
    })
}

pub fn text(log: LogId, device_n: u8, before: BeforeRecord, what: What) -> RecordText {
    RecordText {
        space: log.space,
        log: log.log,
        author: author(device_n),
        before,
        what,
    }
}

pub fn message(sealed: &[u8]) -> What {
    What::Message {
        sealed: sealed.to_vec(),
    }
}

/// The record of a text, with the fake signature of the device that it names.
pub fn signed(text: RecordText) -> SignedRecord {
    let RecordAuthor::Device(author) = &text.author else {
        panic!("only a device has a fake key");
    };
    let key = device_key(author.device.as_bytes()[0]);
    let unsigned = SignedRecord::new(text, Vec::new(), Vec::new()).expect("a text that is allowed");
    let signature = FakeScheme::sign(&key, &unsigned.signed_bytes());
    SignedRecord::read(unsigned.text_bytes(), signature, Vec::new()).expect("the same text")
}

pub fn after(place: Option<RecordPlace>) -> BeforeRecord {
    match place {
        Some(place) => BeforeRecord::At { place },
        None => BeforeRecord::First,
    }
}

/// A log on an honest server. It gives each record its number and its running hash. The numbers are counted here
/// by hand, and not by the function that the library has for it.
#[derive(Clone)]
pub struct Log {
    pub id: LogId,
    pub rows: Vec<LoggedRecord>,
    /// The newest restore of the whole storage; 0 without one.
    restore: u64,
}

impl Log {
    pub fn new(id: LogId) -> Log {
        Log {
            id,
            rows: Vec::new(),
            restore: 0,
        }
    }

    pub fn end(&self) -> Option<RecordPlace> {
        self.rows.last().map(LoggedRecord::place)
    }

    /// Puts a record at the end.
    pub fn take(&mut self, record: SignedRecord, at_secs: u64) -> RecordPlace {
        let before = self.end().map_or(Hash48::ZERO, |last| last.running);
        // The places count on, whatever restores there were.
        let place = self.rows.len() as u64 + 1;
        let number = self.restore * 4_294_967_296 + place;
        let row = LoggedRecord {
            seq: seq(number),
            at: at(at_secs),
            running: record.running(&before),
            record,
        };
        let place = row.place();
        self.rows.push(row);
        place
    }

    /// The next message of the device `device_n`, which has read everything.
    pub fn says(&mut self, device_n: u8, sealed: &[u8]) -> RecordPlace {
        let record = signed(text(self.id, device_n, after(self.end()), message(sealed)));
        let at_secs = self.rows.len() as u64 + 1;
        self.take(record, at_secs)
    }

    /// The server burns down and comes back with a copy, by the restore with this number.
    pub fn comes_back_with(&mut self, copy: &[LoggedRecord], restore: u64) {
        self.rows = copy.to_vec();
        self.restore = restore;
    }
}

/// The number of the record at this place that was written after this restore, counted by hand.
pub fn after_restore(restore: u64, place: u64) -> RecordNumber {
    seq(restore * 4_294_967_296 + place)
}

/// What the devices know that have read the signed records of these restores of the whole storage: the number of each, and
/// the one of the restore before its copy. The member list of space 1 is in all of them.
pub fn storage_restores(restores: &[(u64, u64)]) -> Restores {
    let mut known = Restores::new();
    for (number, before) in restores {
        let members = RestoreRow::Chain {
            head: Head {
                chain: ChainId::space(space(1)),
                seq: ChainSeq::new(1),
                hash: hash_of_fill(1),
            },
            before: epoch(*before),
        };
        let rows = RestoreRows::new([members]).expect("one row");
        known
            .add(witness(&rows, *number))
            .expect("they fit together");
    }
    known
}

/// The restore with these rows, signed by the map key.
fn witness(rows: &RestoreRows, number: u64) -> VerifiedRestore {
    let notice = map_signed(RestoreNotice {
        record: rows
            .record(epoch(number), at(1_000 + number))
            .expect("the root of a tree in memory"),
        rows: rows.show(|_| true).expect("the proofs of a tree in memory"),
    });
    verify_record(&notice, &StrictTrust::new(&FakeRestoreVerifier)).expect("signed by the map key")
}

/// The restore `number` of the files of space 1 alone, back to before the first entry.
pub fn restore_of_a_space(number: u64) -> VerifiedRestore {
    let rows = RestoreRows::of_space(space(1), LogEnd::Empty, epoch(0)).expect("one row");
    witness(&rows, number)
}

// ---------------------------------------------------------------------------------------------
// Restore requests (the witness of restore_as_of)
// ---------------------------------------------------------------------------------------------

pub const REQUEST_DOMAIN: Domain = Domain::new("azlin-sync-test-restore-request-v1");

pub fn operator_key() -> KeyId {
    KeyId::from_bytes([0x0A; 32])
}

pub fn request_preimage(space: SpaceId, as_of: Stamp) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(space.as_bytes());
    bytes.extend_from_slice(&as_of.as_secs().to_be_bytes());
    signing_input(&REQUEST_DOMAIN, &bytes)
}

/// A request for `space` as of `as_of`, signed by the fake key `by`.
pub fn signed_request(space: SpaceId, as_of: Stamp, by: KeyId) -> RestoreRequest {
    RestoreRequest {
        space,
        as_of,
        sig: FakeScheme::sign(&by, &request_preimage(space, as_of)),
    }
}

/// The verifier of the tests: the operator's key makes an `Operator`, an owner device's key an
/// `Owner`; anything else is refused.
pub struct FakeRequestVerifier {
    pub owners: Vec<(DeviceId, KeyId)>,
}

impl RestoreRequestVerifier for FakeRequestVerifier {
    fn verify_request(&self, req: &RestoreRequest) -> Result<Requester, VerifyError> {
        let preimage = request_preimage(req.space, req.as_of);
        if FakeScheme
            .verify(
                SigAlg::Ed25519,
                &FakeScheme::public_key(&operator_key()),
                &preimage,
                &req.sig,
            )
            .is_ok()
        {
            return Ok(Requester::Operator);
        }
        for (device, key) in &self.owners {
            if FakeScheme
                .verify(
                    SigAlg::Ed25519,
                    &FakeScheme::public_key(key),
                    &preimage,
                    &req.sig,
                )
                .is_ok()
            {
                return Ok(Requester::Owner(*device));
            }
        }
        Err(VerifyError::BadSignature)
    }
}

/// The witness of an operator's restore of `space` as of `as_of` that carries the epoch `epoch_n`.
pub fn operator_auth(space: SpaceId, as_of: Stamp, epoch_n: u64) -> RestoreAuth {
    let request = signed_request(space, as_of, operator_key());
    RestoreAuth::verify(
        &request,
        epoch(epoch_n),
        &FakeRequestVerifier { owners: Vec::new() },
    )
    .expect("the operator's request verifies")
}

/// The witness of an owner's restore (through the device `owner_n`).
pub fn owner_auth(space: SpaceId, as_of: Stamp, epoch_n: u64, owner_n: u8) -> RestoreAuth {
    let request = signed_request(space, as_of, device_key(owner_n));
    RestoreAuth::verify(
        &request,
        epoch(epoch_n),
        &FakeRequestVerifier {
            owners: vec![(device(owner_n), device_key(owner_n))],
        },
    )
    .expect("the owner's request verifies")
}

// ---------------------------------------------------------------------------------------------
// Restore records (the witness of the device guard)
// ---------------------------------------------------------------------------------------------

pub const RESTORE_DOMAIN: Domain = Domain::new("azlin-sync-test-restore-v1");

pub fn map_key() -> KeyId {
    KeyId::from_bytes([0x4D; 32])
}

pub fn group_key() -> KeyId {
    KeyId::from_bytes([0x61; 32])
}

/// The name of a key: the hash of its public part.
pub fn name_of(key: &KeyId) -> Hash48 {
    hash48("azlin-sync-test-key", &[key.as_bytes()])
}

pub fn restore_preimage(rec: &RestoreRecord) -> Vec<u8> {
    signing_input(&RESTORE_DOMAIN, &rec.signed_bytes())
}

pub fn restore_sig(rec: &RestoreRecord, by: RestoreSigner, key: KeyId) -> RestoreSig {
    RestoreSig {
        by,
        key: name_of(&key),
        sig: FakeScheme::sign(&key, &restore_preimage(rec)),
    }
}

/// The restore of the epoch `epoch_n` at `at_secs` that covers the spaces `spaces`, the member list of
/// each and the log of its files, with no signature yet.
pub fn restore_record(epoch_n: u64, at_secs: u64, spaces: &[u8]) -> RestoreNotice {
    let rows = spaces.iter().flat_map(|n| {
        let hash = hash_of_fill(*n);
        let members = Head {
            chain: ChainId::space(space(*n)),
            seq: ChainSeq::new(1),
            hash,
        };
        let files = RestoreRow::Log {
            space: space(*n),
            end: LogEnd::Entry {
                number: NonZeroU64::MIN,
                hash,
            },
            before: epoch(0),
        };
        let members = RestoreRow::Chain {
            head: members,
            before: epoch(0),
        };
        [members, files]
    });
    let rows = RestoreRows::new(rows).expect("each space once");
    RestoreNotice {
        record: rows
            .record(epoch(epoch_n), at(at_secs))
            .expect("the root of a tree in memory"),
        rows: rows.show(|_| true).expect("the proofs of a tree in memory"),
    }
}

/// The restore signed by the map key.
pub fn map_signed(mut notice: RestoreNotice) -> RestoreNotice {
    let sig = restore_sig(&notice.record, RestoreSigner::MapKey, map_key());
    notice.record.signatures = vec![sig];
    notice
}

/// The restore signed by the group alone (the attack of E4).
pub fn group_signed(mut notice: RestoreNotice) -> RestoreNotice {
    let sig = restore_sig(&notice.record, RestoreSigner::Group, group_key());
    notice.record.signatures = vec![sig];
    notice
}

/// The signature verifier of restore records over `FakeScheme`.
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

/// The witness of a restore of epoch `epoch_n` at `at_secs` that covers `spaces`, signed by the map
/// key and verified under the strict trust.
pub fn verified(epoch_n: u64, at_secs: u64, spaces: &[u8]) -> VerifiedRestore {
    let rec = map_signed(restore_record(epoch_n, at_secs, spaces));
    verify_record(&rec, &StrictTrust::new(&FakeRestoreVerifier))
        .expect("a map-signed record verifies under the strict trust")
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
