//! The `mock` op's `passkey` key: each form a scenario writes becomes the answer the next
//! `Passkey::create` / `Passkey::get` resumes with, and a malformed one is refused by name.

use azul_layout::request::mock::MockPasskey;
use serde_json::json;

use super::{e2e_hex_decode, e2e_mock_passkeys};

const PRF_HEX: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

fn prf_bytes() -> [u8; 32] {
    core::array::from_fn(|i| i as u8)
}

#[test]
fn a_passkey_with_a_prf_output_and_a_credential_id_is_one_answer() {
    let answers = e2e_mock_passkeys(&json!({"prf": PRF_HEX, "credential_id": "C0FFEE"}))
        .expect("parses");
    assert_eq!(
        answers,
        [Some(MockPasskey {
            prf: Some(prf_bytes()),
            credential_id: vec![0xc0, 0xff, 0xee],
        })]
    );
}

/// `null` is the person cancelling; an object without `prf` is an authenticator without PRF
/// (the assertion has no `prf_first`), its credential id empty when none is given.
#[test]
fn null_cancels_and_a_missing_prf_is_an_authenticator_without_one() {
    assert_eq!(e2e_mock_passkeys(&json!(null)).expect("parses"), [None]);
    assert_eq!(
        e2e_mock_passkeys(&json!({"credential_id": "01"})).expect("parses"),
        [Some(MockPasskey {
            prf: None,
            credential_id: vec![1],
        })]
    );
    assert_eq!(
        e2e_mock_passkeys(&json!({})).expect("parses"),
        [Some(MockPasskey::default())]
    );
}

/// A registration and the assertion after it are two calls: an array queues one answer each.
#[test]
fn an_array_queues_one_answer_per_call_in_order() {
    let answers = e2e_mock_passkeys(&json!([
        {"prf": PRF_HEX, "credential_id": "aa"},
        null,
    ]))
    .expect("parses");
    assert_eq!(answers.len(), 2);
    assert_eq!(answers[0].as_ref().map(|p| p.prf), Some(Some(prf_bytes())));
    assert_eq!(answers[1], None);
}

#[test]
fn a_malformed_passkey_is_refused_with_the_reason() {
    let short = e2e_mock_passkeys(&json!({"prf": "0011"})).expect_err("2 bytes");
    assert!(short.contains("32 bytes"), "{short}");
    let not_hex = e2e_mock_passkeys(&json!({"credential_id": "xyz0"})).expect_err("not hex");
    assert!(not_hex.contains("credential_id"), "{not_hex}");
    let unknown = e2e_mock_passkeys(&json!({"prf_output": PRF_HEX})).expect_err("unknown key");
    assert!(unknown.contains("prf_output"), "{unknown}");
    assert!(e2e_mock_passkeys(&json!("yes")).is_err());
    assert!(e2e_mock_passkeys(&json!([{"prf": 7}])).is_err());
}

#[test]
fn hex_takes_both_cases_and_refuses_odd_counts() {
    assert_eq!(e2e_hex_decode("00fFa0"), Some(vec![0x00, 0xff, 0xa0]));
    assert_eq!(e2e_hex_decode(""), Some(Vec::new()));
    assert_eq!(e2e_hex_decode("abc"), None);
    assert_eq!(e2e_hex_decode("g0"), None);
}
