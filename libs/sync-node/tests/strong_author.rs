//! The author of a record signs with both algorithms of his suite, and the record names the key. The keys and the
//! signatures here are real ones. Before, a record named only the device, and a device with one Ed25519 key was
//! allowed; there is no such device any more.
//!
//! Implements planning/architecture.md section 5.13 (`log_append`: every record carries its author
//! and a signature) and section 5.9 (every entry is signed by a device, with the strongest suite its
//! key has).

mod common;

use azlin_chain::{CredentialKey, DocumentVerifier, GroupsOfMap, NotByTheGroup};
use azlin_links::PublicLinkId;
use azlin_regbase::{document_verifier, DocumentKey, MetaGroupId, SignerId, SignerPublic};
use azlin_seams::{AccountId, Domain, Entropy, EntropyError, SignatureVerifier, VerifyError};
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
    record.check_device(key, &document_verifier())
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
    let by = document_verifier();
    assert_eq!(good.check_visitor(&by), Ok(()));
    let forged = sign(text, &other, &LOG_RECORD_V2);
    assert_eq!(forged.check_visitor(&by), Err(VerifyError::BadSignature));
}

/// Three kinds of authors, and each is asked for in another way. Whoever asks whether Anna's laptop wrote something gets no
/// yes for the comment of a visitor, although his signature is right.
#[test]
fn a_record_counts_only_as_what_it_is() {
    let (anna, visitor, group) = (key(1), key(3), key(5));
    let of_device = sign(said(anna.public().id()), &anna, &LOG_RECORD_V2);
    let link = PublicLinkId::from_bytes([1; 8]).expect("60 bits");
    let signer = visitor.public().clone();
    let of_visitor = RecordText {
        author: RecordAuthor::Visitor { link, signer },
        ..said(anna.public().id())
    };
    let of_visitor = sign(of_visitor, &visitor, &LOG_RECORD_V2);
    let of_group = by_the_group(&group);
    let bad_key = Err(VerifyError::BadKey);
    assert_eq!(check(&of_visitor, visitor.public()), bad_key);
    assert_eq!(check(&of_group, group.public()), bad_key);
    let by = document_verifier();
    assert_eq!(of_device.check_visitor(&by), bad_key);
    assert_eq!(of_group.check_visitor(&by), bad_key);
    let map = OneGroup::with(&[(&group, 100, 200), (&anna, 0, 1_000), (&visitor, 0, 1_000)]);
    for record in [&of_device, &of_visitor] {
        assert_eq!(
            record.check_group(&account(1), at(150), map.by()),
            Err(NotByTheGroup::BadSignature(VerifyError::BadKey))
        );
    }
}

/// The record of the metadata group names no key. Its keys change from time to time, and each counts for the records of its
/// own time.
#[test]
fn a_record_of_the_group_is_checked_with_the_keys_of_its_time() {
    let (old, new, stranger) = (key(5), key(6), key(7));
    let map = OneGroup::with(&[(&old, 100, 200), (&new, 200, 300)]);
    let check = |by: &DocumentKey, of: AccountId, secs: u64| {
        by_the_group(by).check_group(&of, at(secs), map.by())
    };
    assert_eq!(check(&old, account(1), 199), Ok(()));
    assert_eq!(check(&new, account(1), 200), Ok(()));
    let bad = |why| Err(NotByTheGroup::BadSignature(why));
    // Somebody finds the old key and writes with it today: only the new key counts now, and that one did not sign.
    assert_eq!(check(&old, account(1), 250), bad(VerifyError::BadSignature));
    assert!(matches!(
        check(&stranger, account(1), 150),
        Err(NotByTheGroup::BadSignature(_))
    ));
    // Which group writes for this account is not known here. That is no lie of anybody.
    assert_eq!(
        check(&old, account(2), 150),
        Err(NotByTheGroup::KeyNotKnown)
    );
}

/// The record of an access, by the metadata group.
fn by_the_group(key: &DocumentKey) -> SignedRecord {
    let text = RecordText {
        author: RecordAuthor::Group,
        ..said(key.public().id())
    };
    sign(text, key, &LOG_RECORD_V2)
}

/// A map with one group, which writes for account 1.
struct OneGroup {
    keys: Vec<CredentialKey>,
    algorithms: Box<dyn SignatureVerifier>,
}

impl OneGroup {
    /// Its keys, each with the times from and until which it signs.
    fn with(keys: &[(&DocumentKey, u64, u64)]) -> OneGroup {
        let keys = keys.iter().map(|(key, from, until)| CredentialKey {
            public: key.public().clone(),
            from: at(*from),
            until: at(*until),
        });
        OneGroup {
            keys: keys.collect(),
            algorithms: Box::new(document_verifier()),
        }
    }

    fn by(&self) -> DocumentVerifier<'_> {
        DocumentVerifier {
            groups: self,
            signatures: &*self.algorithms,
        }
    }
}

impl GroupsOfMap for OneGroup {
    fn group_of(&self, of: &AccountId) -> Option<MetaGroupId> {
        (*of == account(1)).then_some(MetaGroupId::FIRST)
    }

    fn keys_of(&self, group: MetaGroupId) -> &[CredentialKey] {
        if group == MetaGroupId::FIRST {
            &self.keys
        } else {
            &[]
        }
    }
}
