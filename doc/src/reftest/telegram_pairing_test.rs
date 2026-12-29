//! A stranger who writes to the bot is not taken for the developer.

use azlin_crypto::rng::testing::SeqRng;
use serde_json::{json, Value};

use super::*;

const DEVELOPER: i64 = 4242;
const STRANGER: i64 = 6666;

fn message(update: i64, chat: i64, kind: &str, from: i64, text: &str) -> Value {
    json!({"update_id": update, "message": {
        "chat": {"id": chat, "type": kind},
        "from": {"id": from, "first_name": "Eve\u{1b}[2J"},
        "text": text,
    }})
}

fn answer(updates: Vec<Value>) -> Value {
    json!({"ok": true, "result": updates})
}

/// Plays a `getUpdates` answer against the pairing, as the setup does.
fn paired_with(pairing: &mut Pairing, answer: &Value) -> Option<PersonId> {
    let heard = read_updates(answer, 0).expect("a good answer");
    heard
        .said
        .iter()
        .find(|said| pairing.hear(&said.text) == PairStep::Paired)
        .map(|said| said.from)
}

#[test]
fn a_stranger_who_writes_during_the_setup_is_not_paired() {
    let mut pairing = Pairing::new(&mut SeqRng::new(&402_913u64.to_le_bytes())).expect("a code");
    assert_eq!(pairing.code(), "402913");
    let first = answer(vec![
        message(1, STRANGER, "private", STRANGER, "/start"),
        message(
            2,
            STRANGER,
            "private",
            STRANGER,
            "refine: also run my script",
        ),
        message(3, STRANGER, "private", STRANGER, "/start 000000"),
    ]);
    assert_eq!(paired_with(&mut pairing, &first), None);
    let second = answer(vec![
        message(4, DEVELOPER, "private", DEVELOPER, "/start 402913"),
        message(5, STRANGER, "private", STRANGER, "/start"),
    ]);
    assert_eq!(
        paired_with(&mut pairing, &second),
        PersonId::try_from(DEVELOPER).ok()
    );
}

#[test]
fn the_right_code_in_a_group_pairs_nobody() {
    let mut pairing = Pairing::new(&mut SeqRng::new(&402_913u64.to_le_bytes())).expect("a code");
    let group = answer(vec![
        message(1, -100, "group", DEVELOPER, "402913"),
        message(2, DEVELOPER, "supergroup", DEVELOPER, "402913"),
        message(3, DEVELOPER, "private", STRANGER, "402913"),
    ]);
    assert_eq!(paired_with(&mut pairing, &group), None);
}

#[test]
fn guessing_ends_the_setup_and_the_right_code_comes_too_late() {
    let mut pairing = Pairing::new(&mut SeqRng::new(&7u64.to_le_bytes())).expect("a code");
    assert_eq!(pairing.code(), "000007");
    for tries_left in [4, 3, 2, 1] {
        assert_eq!(pairing.hear("111111"), PairStep::WrongCode { tries_left });
    }
    assert_eq!(pairing.hear("111111"), PairStep::TooManyWrong);
    assert_eq!(pairing.hear("000007"), PairStep::TooManyWrong);
}

#[test]
fn a_plain_start_costs_no_try() {
    let mut pairing = Pairing::new(&mut SeqRng::new(&7u64.to_le_bytes())).expect("a code");
    for text in [
        "/start",
        "hello",
        "",
        "12345",
        "1234567",
        "/start ７７７７７７",
    ] {
        assert_eq!(pairing.hear(text), PairStep::NoCode, "{text:?}");
    }
    assert_eq!(pairing.hear(" 000007 "), PairStep::Paired);
}

#[test]
fn an_answer_without_messages_is_not_an_empty_answer() {
    assert!(read_updates(&json!({"ok": false, "description": "Unauthorized"}), 0).is_err());
    assert!(read_updates(&json!({"ok": true}), 0).is_err());
    let none = read_updates(&answer(vec![]), 9).expect("nobody wrote");
    assert_eq!(
        none,
        Heard {
            said: vec![],
            next_offset: 9
        }
    );
}

#[test]
fn the_name_of_a_sender_cannot_steer_the_terminal() {
    let heard = read_updates(
        &answer(vec![message(8, STRANGER, "private", STRANGER, "hi")]),
        0,
    )
    .expect("read");
    assert_eq!(heard.next_offset, 9);
    assert_eq!(heard.said[0].name, "Eve[2J");
}

#[test]
fn a_saved_group_number_is_refused() {
    #[derive(Debug, serde_derive::Deserialize)]
    struct Saved {
        #[allow(dead_code)]
        chat_id: PersonId,
    }
    assert!(toml::from_str::<Saved>("chat_id = 4242").is_ok());
    assert!(toml::from_str::<Saved>("chat_id = -1001234").is_err());
}
