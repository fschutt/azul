use super::*;
use crate::server_orders::drive::{Number, SecretText};

#[test]
fn a_note_tells_one_key_from_another_and_opens_nothing() {
    let number = |digits: &str| Number::try_from(digits.repeat(8)).unwrap();
    let key = Key { account: number("aaaa"), member: number("12ef"), key: SecretText::new("5c".repeat(66)) };
    let note = KeyNote::of(&key, "s1", 7);
    assert_eq!((note.tail.as_str(), note.server.as_str(), note.since), ("12ef", "s1", 7));
    let kept = serde_json::to_string(&note).unwrap();
    assert!(!kept.contains("5c5c") && !kept.contains("aaaa"), "{kept}");
}
