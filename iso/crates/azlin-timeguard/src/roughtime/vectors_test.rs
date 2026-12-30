//! The example of the RFC itself, read by this module. Each question is made anew from its random number, so the signed top of the hash
//! tree also proves that [`super::Request`] writes a question byte for byte as the RFC does.

use super::measure::first_contradiction;
use super::response::{verify, ResponseFault, Verified};
use super::{Nonce, Request, ServerKey};

/// The example under the texts of the RFC.
const CORRECTED: &str = include_str!("vectors/rfc10049-erratum-9238.hex");

/// The example as it is printed, signed over the texts of an earlier draft.
const PRINTED: &str = include_str!("vectors/rfc10049-appendix-b.hex");

/// The bytes that a file has for one answer under one name.
fn bytes(file: &str, answer: usize, name: &str) -> Vec<u8> {
    let start = format!("{answer} {name} ");
    let hex = file
        .lines()
        .find_map(|line| line.strip_prefix(&start))
        .expect("the line is in the file");
    assert!(hex.len().is_multiple_of(2));
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("two hex digits"))
        .collect()
}

fn bytes32(file: &str, answer: usize, name: &str) -> [u8; 32] {
    bytes(file, answer, name).try_into().expect("32 bytes")
}

fn question(file: &str, answer: usize) -> Request {
    let key = ServerKey::new(bytes32(file, answer, "key")).expect("a key");
    Request::new(Nonce::drawn(bytes32(file, answer, "nonce")), key)
}

fn read(file: &str, answer: usize) -> Result<Verified, ResponseFault> {
    verify(&bytes(file, answer, "answer"), &question(file, answer))
}

#[test]
fn the_example_of_the_rfc_verifies() {
    let times: Vec<(u64, u64)> = (0..3)
        .map(|answer| read(CORRECTED, answer).expect("a signed answer"))
        .map(|verified| (verified.midpoint().as_secs(), verified.radius().get()))
        .collect();
    assert_eq!(
        times,
        [(1_773_685_571, 3), (1_773_685_571, 3), (1_773_599_171, 3)]
    );
}

#[test]
fn each_question_of_the_example_follows_from_the_answer_before_it() {
    for file in [CORRECTED, PRINTED] {
        for answer in 1..3 {
            let after = Nonce::after(
                &bytes(file, answer - 1, "answer"),
                &bytes32(file, answer, "random"),
            );
            assert_eq!(after, question(file, answer).nonce());
        }
    }
}

#[test]
fn the_last_answer_of_the_example_contradicts_the_first() {
    // It was made after the other two and names a time that is a day earlier.
    let answers: Vec<Verified> = (0..3)
        .map(|answer| read(CORRECTED, answer).expect("a signed answer"))
        .collect();
    assert_eq!(first_contradiction(&answers), Some((0, 2)));
    assert_eq!(first_contradiction(&answers[..2]), None);
}

#[test]
fn an_answer_in_the_way_of_the_draft_is_refused() {
    for answer in 0..3 {
        assert_eq!(read(PRINTED, answer), Err(ResponseFault::KeyNotSigned));
    }
}

#[test]
fn an_answer_does_not_fit_another_question() {
    let swapped = verify(&bytes(CORRECTED, 0, "answer"), &question(CORRECTED, 1));
    assert_eq!(swapped, Err(ResponseFault::AnotherQuestion));
}

#[test]
fn one_changed_bit_anywhere_and_the_example_is_refused() {
    let question = question(CORRECTED, 0);
    let good = bytes(CORRECTED, 0, "answer");
    for at in 0..good.len() {
        let mut bad = good.clone();
        bad[at] ^= 1 << (at % 8);
        assert!(verify(&bad, &question).is_err(), "byte {at}");
    }
}
