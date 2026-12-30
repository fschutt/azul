//! A key whose halves lie outside the program, as in a browser: WebCrypto has the Ed25519 half and never
//! gives it out.

use azlin_regbase::{
    proof_message, sign_key_proof, verify_key_proof, AccountId, AlgId, DocumentKey, Exporter, Half,
    KeyProof, NotWhole, ProofKeys, ProofPurpose, ToSign,
};

use crate::common::{records, signing_key, Counting};

const ACCOUNT: AccountId = AccountId::from_bytes([1; 16]);
const DEVICE: [u8; 16] = [2; 16];

fn message(connection: u8) -> Vec<u8> {
    let exporter = Exporter::from_bytes([connection; Exporter::LEN]);
    proof_message(ProofPurpose::Refresh, &ACCOUNT, &DEVICE, &exporter)
}

/// What the halves of `key` answer for this connection, each for itself. The key that lies in one piece in
/// the memory of this test signs the same bytes, so its set taken apart is what they answer.
fn halves_of(key: &DocumentKey, connection: u8) -> Vec<(AlgId, Vec<u8>)> {
    let exporter = Exporter::from_bytes([connection; Exporter::LEN]);
    let purpose = ProofPurpose::Refresh;
    let whole = sign_key_proof(purpose, &ACCOUNT, &DEVICE, &exporter, key, &mut Counting(7));
    records(whole.expect("a proof").signature.as_bytes())
        .records
        .into_iter()
        .map(|record| (record.alg, record.bytes))
        .collect()
}

fn as_halves(halves: &[(AlgId, Vec<u8>)]) -> Vec<Half<'_>> {
    halves
        .iter()
        .map(|(alg, signature)| Half {
            alg: *alg,
            signature,
        })
        .collect()
}

fn to_sign(key: &DocumentKey, connection: u8) -> ToSign {
    ToSign::new(key.public(), message(connection)).expect("a key of today's suite")
}

#[test]
fn halves_that_sign_outside_make_the_same_proof() {
    let key = signing_key(3);
    let asks = to_sign(&key, 5);
    let halves = halves_of(&key, 5);
    let named: Vec<AlgId> = asks.algorithms().collect();
    assert_eq!(
        named,
        halves.iter().map(|(alg, _)| *alg).collect::<Vec<_>>()
    );
    // WebCrypto may answer first or last.
    for halves in [halves.clone(), halves.into_iter().rev().collect()] {
        let signature = asks.signed(&as_halves(&halves)).expect("a whole signature");
        let proof = KeyProof {
            signature,
            hardware: None,
        };
        let keys = ProofKeys {
            public: key.public(),
            hardware: None,
        };
        for (connection, good) in [(5, true), (6, false)] {
            let exporter = Exporter::from_bytes([connection; Exporter::LEN]);
            let purpose = ProofPurpose::Refresh;
            let checked = verify_key_proof(purpose, &ACCOUNT, &DEVICE, &exporter, &keys, &proof);
            assert_eq!(checked.is_ok(), good, "connection {connection}");
        }
    }
}

/// A script on the page reads everything that the page can read, and takes it home. The half in WebCrypto is
/// not among it, and one half alone makes no proof, whatever is put in the place of the other one.
#[test]
fn nothing_that_the_page_can_read_is_enough_to_sign() {
    let key = signing_key(3);
    let asks = to_sign(&key, 5);
    let halves = halves_of(&key, 5);
    for at_home in 0..halves.len() {
        let (alg, _) = &halves[at_home];
        let mut stolen = halves.clone();
        stolen.remove(at_home);
        let said = asks.signed(&as_halves(&stolen));
        assert_eq!(said, Err(NotWhole::Missing(*alg)), "without {alg}");
        // The thief makes the missing half with a key of his own, or takes one that he has seen on
        // another connection.
        for other in [halves_of(&signing_key(4), 5), halves_of(&key, 6)] {
            let mut mixed = halves.clone();
            mixed[at_home] = other[at_home].clone();
            let said = asks.signed(&as_halves(&mixed));
            assert_eq!(said, Err(NotWhole::Wrong), "a foreign half of {alg}");
        }
        for length in [0, 1] {
            let mut short = halves.clone();
            short[at_home].1.truncate(length);
            let said = asks.signed(&as_halves(&short));
            assert_eq!(said, Err(NotWhole::Wrong), "{length} bytes of {alg}");
        }
    }
    assert!(asks.signed(&as_halves(&halves)).is_ok(), "the control");
}

#[test]
fn a_signature_that_belongs_to_no_half_is_refused() {
    let key = signing_key(3);
    let asks = to_sign(&key, 5);
    let halves = halves_of(&key, 5);
    let mut three = halves.clone();
    three.push(halves[0].clone());
    assert_eq!(asks.signed(&as_halves(&three)), Err(NotWhole::TooMany));
    let twice = vec![halves[0].clone(), halves[0].clone()];
    assert_eq!(asks.signed(&as_halves(&twice)), Err(NotWhole::TooMany));
    assert!(asks.signed(&[]).is_err());
}
