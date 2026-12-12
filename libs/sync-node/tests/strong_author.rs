//! The author of a log record signs with the strongest suite of its key: a device whose registry row
//! holds a signing bundle of suite 3 has its records checked as a signature set under the bundle, a
//! device with an Ed25519 key only as before. The verifier here is a recorder, so the test says WHICH
//! algorithm and WHICH key the log hands the verifier; the real sets are checked in `azlin-seams`,
//! `azlin-teamlog` and `azlin-spaces`, which hold the crypto crate as a dependency.
//!
//! Implements planning/architecture.md section 5.13 (`log_append`: every record carries `author_device`
//! and a signature) and section 5.9 (every entry is signed by a device, with the strongest suite its
//! key has); crypto audit 2026-12-09, CRYPTO-32.

mod common;

use std::cell::RefCell;
use std::collections::BTreeMap;

use azlin_seams::{DeviceId, SigAlg, SignatureVerifier, SpaceId, VerifyError, VerifyKey};
use azlin_sync_node::{AccountLogQuota, AppendLog, AppendRefusal, SpaceAccess};
use common::*;

/// A verifier that records what it was asked and answers as told.
struct Recorder {
    seen: RefCell<Vec<(SigAlg, usize)>>,
    answer: Result<(), VerifyError>,
}

impl Recorder {
    fn answering(answer: Result<(), VerifyError>) -> Recorder {
        Recorder {
            seen: RefCell::new(Vec::new()),
            answer,
        }
    }
}

impl SignatureVerifier for Recorder {
    fn verify(
        &self,
        alg: SigAlg,
        public_key: &[u8],
        _preimage: &[u8],
        _sig: &[u8],
    ) -> Result<(), VerifyError> {
        self.seen.borrow_mut().push((alg, public_key.len()));
        self.answer
    }
}

/// The table of the tests, with a signing bundle for some devices.
struct StrongAccess {
    inner: FakeAccess,
    strong: BTreeMap<DeviceId, Vec<u8>>,
}

impl SpaceAccess for StrongAccess {
    fn may_head_get(&self, device: DeviceId, space: SpaceId) -> bool {
        self.inner.may_head_get(device, space)
    }

    fn may_append(&self, device: DeviceId, space: SpaceId) -> bool {
        self.inner.may_append(device, space)
    }

    fn author_key(&self, device: DeviceId) -> Option<VerifyKey> {
        self.inner.author_key(device)
    }

    fn author_strong_key(&self, device: DeviceId) -> Option<Vec<u8>> {
        self.strong.get(&device).cloned()
    }
}

fn access() -> StrongAccess {
    StrongAccess {
        inner: FakeAccess::open(1, &[1, 2]),
        strong: BTreeMap::from([(device(2), vec![0x5A; 2624])]),
    }
}

fn append(who: &StrongAccess, device_n: u8, verifier: &Recorder) -> Result<(), AppendRefusal> {
    let mut log = AppendLog::new(log_id(1, 1), account(1));
    let mut quota = AccountLogQuota::new(account(1));
    let record = signed(&log.id(), device_n, b"a record");
    log.append(record, at(10), &mut quota, who, verifier)
        .map(|_| ())
}

#[test]
fn a_device_with_a_signing_bundle_is_checked_as_a_set_under_the_bundle() {
    let who = access();
    let verifier = Recorder::answering(Ok(()));
    assert_eq!(append(&who, 2, &verifier), Ok(()));
    let seen = verifier.seen.borrow();
    assert_eq!(seen.len(), 1);
    assert!(matches!(seen[0].0, SigAlg::Set(_)), "a set, not Ed25519");
    assert_eq!(seen[0].1, 2624, "the whole bundle is the key");
}

#[test]
fn a_device_with_an_ed25519_key_only_is_checked_as_before() {
    let who = access();
    let verifier = Recorder::answering(Ok(()));
    assert_eq!(append(&who, 1, &verifier), Ok(()));
    assert_eq!(*verifier.seen.borrow(), vec![(SigAlg::Ed25519, 32)]);
}

#[test]
fn the_refusal_of_the_verifier_is_the_refusal_of_the_append() {
    let who = access();
    let verifier = Recorder::answering(Err(VerifyError::Malformed));
    assert_eq!(
        append(&who, 2, &verifier),
        Err(AppendRefusal::BadSignature(VerifyError::Malformed))
    );
}
