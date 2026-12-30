//! The author of a record signs with both algorithms of his suite, and the record names the key. The keys and the
//! signatures here are real ones. Before, a record named only the device, and a device with one Ed25519 key was
//! allowed; there is no such device any more.
//!
//! Implements planning/architecture.md section 5.13 (`log_append`: every record carries its author
//! and a signature) and section 5.9 (every entry is signed by a device, with the strongest suite its
//! key has).

mod common;

use azlin_links::PublicLinkId;
use azlin_regbase::{document_verifier, DocumentKey, SignerId, SignerPublic};
use azlin_seams::{Domain, Entropy, EntropyError, VerifyError};
use azlin_sync_node::{
    BeforeRecord, RecordAuthor, RecordText, SignedRecord, LOG_RECORD_V2, RECORD_SIGNATURES_MAX,
};
use common::*;

/// Bytes that count up: the same key for the same begin.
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

fn key(n: u8) -> DocumentKey {
    DocumentKey::generate(&mut Counting(n)).expect("the source never fails")
}

/// A message of the device 1 that names the key `signer`.
fn said(signer: SignerId) -> RecordText {
    let mut said = text(log_id(1, 1), 1, BeforeRecord::First, message(b"hello"));
    if let RecordAuthor::Device(device) = &mut said.author {
        device.signer = signer;
    }
    said
}

fn sign(text: RecordText, key: &DocumentKey, domain: &Domain) -> SignedRecord {
    let bytes = text.to_bytes().expect("a text that is allowed");
    let set = key
        .sign(domain, &bytes, &mut Counting(99))
        .expect("a signature");
    SignedRecord::read(&bytes, set.as_bytes().to_vec(), Vec::new()).expect("a record")
}

fn check(record: &SignedRecord, key: &SignerPublic) -> Result<(), VerifyError> {
    record.check(key, &document_verifier())
}

#[test]
fn a_record_is_checked_with_both_algorithms_of_the_key_that_it_names() {
    let (anna, bob) = (key(1), key(2));
    let record = sign(said(anna.public().id()), &anna, &LOG_RECORD_V2);
    assert_eq!(check(&record, anna.public()), Ok(()));
    assert!(record.signatures().len() < RECORD_SIGNATURES_MAX.get() as usize);

    // The registry gives the key of another device.
    assert_eq!(check(&record, bob.public()), Err(VerifyError::BadKey));
    // Bob signs a record that names Anna's key.
    let forged = sign(said(anna.public().id()), &bob, &LOG_RECORD_V2);
    assert_eq!(
        check(&forged, anna.public()),
        Err(VerifyError::BadSignature)
    );
    // Anna signed these bytes for something else.
    let other = Domain::new("azlin-something-else-v1");
    let moved = sign(said(anna.public().id()), &anna, &other);
    assert_eq!(check(&moved, anna.public()), Err(VerifyError::BadSignature));
}

/// Half a set: whoever breaks one of the two algorithms cannot leave the other signature out.
#[test]
fn a_changed_or_missing_signature_is_refused() {
    let anna = key(1);
    let record = sign(said(anna.public().id()), &anna, &LOG_RECORD_V2);
    let of = |signatures: Vec<u8>| {
        let record = SignedRecord::read(record.text_bytes(), signatures, Vec::new());
        check(&record.expect("a record"), anna.public())
    };
    let set = record.signatures().to_vec();
    assert_eq!(of(set.clone()), Ok(()));
    assert_eq!(of(Vec::new()), Err(VerifyError::BadSignature));
    assert_eq!(
        of(set[..set.len() / 2].to_vec()),
        Err(VerifyError::BadSignature)
    );
    // One bit anywhere in the set. The shorter one of the two signatures has 64 bytes, so each step hits one of both.
    for at in (0..set.len()).step_by(61) {
        let mut changed = set.clone();
        changed[at] ^= 1;
        assert_eq!(of(changed), Err(VerifyError::BadSignature), "byte {at}");
    }
}

/// A visitor of a link brings his key along. Whoever has another key cannot write under it.
#[test]
fn a_visitor_is_checked_with_the_key_in_his_record() {
    let (visitor, other) = (key(3), key(4));
    let text = RecordText {
        author: RecordAuthor::Visitor {
            link: PublicLinkId::from_bytes([1; 8]).expect("60 bits"),
            signer: visitor.public().clone(),
        },
        ..said(visitor.public().id())
    };
    let good = sign(text.clone(), &visitor, &LOG_RECORD_V2);
    let RecordAuthor::Visitor { signer, .. } = &good.text().author else {
        panic!("a visitor");
    };
    assert_eq!(check(&good, signer), Ok(()));
    let forged = sign(text, &other, &LOG_RECORD_V2);
    assert_eq!(check(&forged, signer), Err(VerifyError::BadSignature));
    assert_eq!(check(&forged, other.public()), Err(VerifyError::BadKey));
}
