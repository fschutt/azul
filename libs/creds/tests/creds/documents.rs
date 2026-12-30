//! The four documents that a metadata group signs with its credential key: each one gets the name of its own
//! kind and both signatures, and the holder of the key is told what he signs.

use std::cell::RefCell;

use azlin_cbor::Value;
use azlin_chain::{
    Document, LogRecordEnd, NoDocument, Signed, SignedEnds, SignedTime, SpaceHead, SpaceLog,
    TeamHead, LOG_ENDS_V1, SPACE_HEAD_V1, TEAM_HEAD_V1, TIME_V1,
};
use azlin_creds::{
    sign_ends, sign_space_head, sign_team_head, sign_time, DocumentError, SignError, SignFor,
    SignOrder, Signer, ALL_DOMAINS,
};
use azlin_keys::Entropy;
use azlin_regbase::written::group;
use azlin_regbase::{document_verifier, SignatureSet, SignerPublic, SpaceId, Written};
use azlin_seams::{Hash48, RestoreEpoch};

use crate::support::*;

const SPACE: SpaceId = SpaceId::from_bytes([0x44; 16]);

fn team_head() -> TeamHead {
    TeamHead {
        account: ACCOUNT,
        place: place(),
        state: Hash48::from_bytes([7; 48]),
        times: Hash48::from_bytes([9; 48]),
        signed: at(ISSUED),
    }
}

fn space_head() -> SpaceHead {
    SpaceHead {
        account: ACCOUNT,
        space: SPACE,
        place: place(),
        times: Hash48::from_bytes([9; 48]),
        log: SpaceLog::Never {
            restores: RestoreEpoch::from_value(&Value::Uint(0)).expect("no restore"),
        },
        signed: at(ISSUED),
    }
}

fn the_time() -> SignedTime {
    let root = Hash48::from_bytes([8; 48]).to_value();
    SignedTime::from_value(&group([
        Value::Uint(u64::from(GROUP.get())),
        Value::Uint(ISSUED),
        Value::Uint(3),
        root,
    ]))
    .expect("a time")
}

fn ends(ends: Vec<LogRecordEnd>) -> SignedEnds {
    SignedEnds {
        account: ACCOUNT,
        space: SPACE,
        at: at(ISSUED),
        ends,
    }
}

/// A holder that writes down what it is asked for. `honest` is false for one whose key is not the one it names.
struct Holder {
    key: TestKey,
    named: SignerPublic,
    asked: RefCell<Vec<(SignFor, &'static str)>>,
}

impl Holder {
    fn new(key: u8, named: u8) -> Holder {
        Holder {
            key: signer(key),
            named: signer(named).public(),
            asked: RefCell::new(Vec::new()),
        }
    }
}

impl Signer for Holder {
    fn public(&self) -> SignerPublic {
        self.named.clone()
    }

    fn sign(&self, order: &SignOrder, ent: &mut dyn Entropy) -> Result<SignatureSet, SignError> {
        self.asked
            .borrow_mut()
            .push((*order.what(), order.domain().as_str()));
        self.key.sign(order, ent)
    }
}

/// Both signatures are there and are over these bytes.
fn holds_both<D: Document>(signed: &Signed<D>, key: &SignerPublic) -> bool {
    let set = SignatureSet::from_bytes(signed.signatures()).expect("both signatures");
    signed.signer() == key.id()
        && key
            .check(&document_verifier(), &signed.signed_bytes(), &set)
            .is_ok()
}

#[test]
fn each_document_is_signed_under_its_own_name() {
    let holder = Holder::new(2, 2);
    let key = holder.public();
    let team = sign_team_head(&holder, team_head(), &mut ent()).expect("a team head");
    let space = sign_space_head(&holder, space_head(), &mut ent()).expect("a space head");
    let time = sign_time(&holder, the_time(), &mut ent()).expect("a time");
    let ends = sign_ends(&holder, ends(Vec::new()), &mut ent()).expect("the ends");
    assert!(holds_both(&team, &key));
    assert!(holds_both(&space, &key));
    assert!(holds_both(&time, &key));
    assert!(holds_both(&ends, &key));
    assert_eq!(team.told(), &team_head());
    assert_eq!(
        holder.asked.into_inner(),
        vec![
            (
                SignFor::TeamHead {
                    account: ACCOUNT,
                    place: place(),
                },
                "azlin-team-head-v1",
            ),
            (
                SignFor::SpaceHead {
                    account: ACCOUNT,
                    space: SPACE,
                    place: place(),
                },
                "azlin-space-head-v1",
            ),
            (
                SignFor::Time {
                    group: GROUP,
                    time: at(ISSUED),
                },
                "azlin-time-v1",
            ),
            (
                SignFor::LogEnds {
                    account: ACCOUNT,
                    space: SPACE,
                    at: at(ISSUED),
                },
                "azlin-log-ends-v1",
            ),
        ]
    );
}

/// The same key signs credentials. A signature over one kind must not fit another kind.
#[test]
fn no_document_has_the_name_of_a_paper() {
    let documents = [TEAM_HEAD_V1, SPACE_HEAD_V1, TIME_V1, LOG_ENDS_V1];
    for (number, one) in documents.iter().enumerate() {
        assert!(!ALL_DOMAINS.contains(one), "{one:?} is a paper too");
        assert!(!documents[number + 1..].contains(one), "{one:?} twice");
    }
}

/// A head with a hash of zeros is taken by no device, so the key is not asked for one.
#[test]
fn a_document_that_breaks_a_rule_is_not_signed() {
    let holder = Holder::new(2, 2);
    let mut empty = team_head();
    empty.state = Hash48::ZERO;
    assert_eq!(
        sign_team_head(&holder, empty, &mut ent()).err(),
        Some(DocumentError::Document(NoDocument::NotAllowed))
    );
    let mut nobody = the_time();
    nobody.root = Hash48::ZERO;
    assert_eq!(
        sign_time(&holder, nobody, &mut ent()).err(),
        Some(DocumentError::Document(NoDocument::NotAllowed))
    );
    assert!(holder.asked.into_inner().is_empty());
}

/// The key in memory is not the one that the certificate names, for example after half a rotation. No device could
/// check that head, so it does not leave the server.
#[test]
fn a_signature_of_another_key_than_the_named_one_does_not_leave() {
    let holder = Holder::new(2, 3);
    assert_eq!(
        sign_team_head(&holder, team_head(), &mut ent()).err(),
        Some(DocumentError::SignerFault)
    );
    assert_eq!(
        sign_ends(&holder, ends(Vec::new()), &mut ent()).err(),
        Some(DocumentError::SignerFault)
    );
}
