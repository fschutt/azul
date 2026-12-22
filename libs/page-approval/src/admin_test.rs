use azul_crypto::rng::OsRng;

use super::*;
use crate::fixtures::{control, NOW};

fn decision(verdict: Verdict) -> Decision {
    Decision { id: [1; 16], build: [2; 32], verdict, by: "Ada Admin".to_string(), at: NOW }
}

#[test]
fn a_decision_reads_back_for_its_own_request_only() {
    let keys = control();
    let admin = fingerprint(&keys.verify_keys());
    for verdict in [Verdict::Approved { later: true }, Verdict::Approved { later: false }, Verdict::Refused { reason: "No".to_string() }] {
        let text = decision(verdict.clone()).sign(&keys, &mut OsRng).unwrap();
        assert_eq!(Decision::open(&text, &admin, &[1; 16], &[2; 32], NOW).unwrap(), decision(verdict));
        assert_eq!(Decision::open(&text, &admin, &[3; 16], &[2; 32], NOW).unwrap_err().code, "other-request");
        assert_eq!(Decision::open(&text, &admin, &[1; 16], &[3; 32], NOW).unwrap_err().code, "other-request", "another build was not approved");
        assert_eq!(Decision::open(&text, &"0".repeat(32), &[1; 16], &[2; 32], NOW).unwrap_err().code, "signature");
        assert!(Decision::open(&text, &admin, &[1; 16], &[2; 32], NOW - 2 * MAX_SKEW_SECONDS).is_err(), "dated ahead");
    }
    assert_eq!(decision(Verdict::Refused { reason: " \n".to_string() }).sign(&keys, &mut OsRng).unwrap_err().code, "reason");
}

#[test]
fn a_card_says_the_key_that_signed_it() {
    let keys = control();
    let (card, text) = Card::sign("Ada Admin", &keys, NOW, &mut OsRng).unwrap();
    assert_eq!(Card::open(&text, NOW).unwrap(), card);
    assert_eq!(card.id, fingerprint(&keys.verify_keys()));
    let code = card.code();
    assert_eq!((code.len(), code.split(' ').count()), (23, 4), "{code}");
    assert!(Card::sign("\u{200b}", &keys, NOW, &mut OsRng).is_err());
}
