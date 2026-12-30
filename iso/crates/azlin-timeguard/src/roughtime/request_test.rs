//! A question.

use super::*;
use crate::roughtime::message::Message;
use crate::roughtime::packet::unframe;
use crate::roughtime::testing::{key, question};

#[test]
fn a_question_has_the_five_values_and_its_length() {
    let request = question(1, 9);
    let message = unframe(request.packet()).unwrap();
    assert_eq!(message.len(), REQUEST);
    let message = Message::parse(message).unwrap();
    assert_eq!(message.get(Tag::VER), Some([1, 0, 0, 0].as_slice()));
    assert_eq!(message.get(Tag::NONC), Some([9; 32].as_slice()));
    assert_eq!(message.get(Tag::TYPE), Some([0; 4].as_slice()));
    assert_eq!(
        message.get(Tag::SRV),
        Some(hash(&[&[0xff], key(1).as_bytes()]).as_slice())
    );
    assert!(message
        .get(Tag::ZZZZ)
        .unwrap()
        .iter()
        .all(|byte| *byte == 0));
}

#[test]
fn two_questions_to_one_server_differ_in_the_random_number_only() {
    let (one, two) = (question(1, 9), question(1, 10));
    let differs: Vec<usize> = (0..one.packet().len())
        .filter(|at| one.packet()[*at] != two.packet()[*at])
        .collect();
    assert_eq!(differs, (88..120).collect::<Vec<_>>());
}

#[test]
fn the_next_number_follows_from_the_answer_and_new_random_bytes() {
    let next = Nonce::after(b"answer", &[1; 32]);
    assert_eq!(next, Nonce::after(b"answer", &[1; 32]));
    assert_ne!(next, Nonce::after(b"answer", &[2; 32]));
    assert_ne!(next, Nonce::after(b"another", &[1; 32]));
}

#[test]
fn a_key_that_anybody_can_sign_for_is_refused() {
    let mut identity = [0u8; 32];
    identity[0] = 1;
    assert_eq!(ServerKey::new(identity), Err(KeyFault::Weak));
    let mut no_point = [0u8; 32];
    no_point[0] = 2;
    assert_eq!(ServerKey::new(no_point), Err(KeyFault::NotAKey));
}
