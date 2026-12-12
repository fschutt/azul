use super::*;
use crate::crypto::{open_entry, open_message, seal_entry, seal_message, Plain, RoomKey};

const ROOM: &str = "a2h859hyqkfaa11nhzxfh3gd7f";
const DEVICE: &str = "dev-a";

fn key() -> RoomKey {
    RoomKey::generate().unwrap()
}

#[test]
fn a_plain_message_of_azmeet_is_an_entry_of_the_kind_message_and_the_other_way_round() {
    let k = key();
    let plain = Plain { text: String::from("Hello"), name: String::from("Ada"), ts: 7 };
    let body = seal_message(&k, ROOM, "m1", DEVICE, &plain).unwrap();
    let entry = open_entry(&k, ROOM, "m1", DEVICE, &body).unwrap();
    assert_eq!((entry.text.as_str(), entry.name.as_str(), entry.ts), ("Hello", "Ada", 7));
    assert_eq!(entry.kind, Kind::Msg);
    assert!(entry.to.is_none() && entry.files.is_empty() && entry.on);
    // An entry of AzChat opens in AzMeet as a plain message: the three fields every reader knows are there.
    let mut chat = Entry::message("Hi", Some("m0"), 9);
    chat.name = String::from("Ben");
    let body = seal_entry(&k, ROOM, "m2", DEVICE, &chat).unwrap();
    let plain = open_message(&k, ROOM, "m2", DEVICE, &body).unwrap();
    assert_eq!((plain.text.as_str(), plain.name.as_str(), plain.ts), ("Hi", "Ben", 9));
}

#[test]
fn every_kind_survives_the_seal() {
    let k = key();
    let all = [
        Entry::message("Hi", Some("m0"), 1),
        Entry::edit("m1", "Hi there", 2),
        Entry::delete("m1", 3),
        Entry::react("m1", "thumb", false, 4),
        Entry::call("azlin://meet/room#secret", 5),
    ];
    for (n, e) in all.into_iter().enumerate() {
        let id = format!("m{n}");
        let body = seal_entry(&k, ROOM, &id, DEVICE, &e).unwrap();
        assert_eq!(open_entry(&k, ROOM, &id, DEVICE, &body).unwrap(), e, "{n}");
    }
}

#[test]
fn a_kind_a_later_version_adds_is_read_as_other_and_dropped() {
    let json = r#"{"text":"","name":"Ada","ts":1,"k":"poll","options":["a","b"]}"#;
    let e: Entry = serde_json::from_str(json).unwrap();
    assert_eq!(e.kind, Kind::Other);
    assert_eq!(e.limited(), None);
}

#[test]
fn the_plain_kind_leaves_its_extra_fields_out_of_the_json() {
    let json = serde_json::to_string(&Entry::message("Hi", None, 3)).unwrap();
    assert_eq!(json, r#"{"text":"Hi","name":"","ts":3}"#);
    let react = serde_json::to_string(&Entry::react("m1", "heart", true, 3)).unwrap();
    assert!(react.contains(r#""k":"react""#) && !react.contains("\"on\""), "{react}");
}

#[test]
fn the_limits_cut_the_text_and_the_lists_and_drop_what_has_no_target() {
    let long = "ü".repeat(MAX_ENTRY_BYTES);
    let e = Entry::message(&long, None, 0).limited().unwrap();
    assert!(e.text.len() <= MAX_ENTRY_BYTES && e.text.chars().all(|c| c == 'ü'), "cut at a character boundary");
    let mut many = Entry::message("x", None, 0);
    many.mentions = (0..50).map(|n| format!("d{n}")).collect();
    many.files = (0..9)
        .map(|n| Attachment { name: format!("{n}-{}", "n".repeat(500)), size: 1, link: String::new(), data: String::new() })
        .collect();
    let many = many.limited().unwrap();
    assert_eq!((many.mentions.len(), many.files.len()), (MAX_MENTIONS, MAX_FILES));
    assert!(many.files.iter().all(|f| f.name.len() <= MAX_FILE_NAME_BYTES));
    // A file too big to travel inline keeps its name and size, not its bytes.
    let mut big = Entry::message("", None, 0);
    big.files = vec![Attachment {
        name: String::from("big.bin"),
        size: 9_000_000,
        link: String::new(),
        data: "A".repeat(MAX_INLINE_BYTES * 2),
    }];
    let big = big.limited().unwrap();
    assert!(big.files[0].data.is_empty() && big.files[0].size == 9_000_000);
    assert_eq!(Entry::message("  ", None, 0).limited(), None, "an empty message");
    assert_eq!(Entry::delete("", 0).limited(), None, "a delete without a target");
    assert_eq!(Entry::react("m", "", true, 0).limited(), None, "a reaction without a name");
    assert_eq!(Entry::call("", 0).limited(), None, "a call without a link");
}
