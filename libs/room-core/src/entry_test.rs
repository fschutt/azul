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
        .map(|n| Attachment { name: format!("{n}-{}", "n".repeat(500)), size: 1, ..Attachment::default() })
        .collect();
    let many = many.limited().unwrap();
    assert_eq!((many.mentions.len(), many.files.len()), (MAX_MENTIONS, MAX_FILES));
    assert!(many.files.iter().all(|f| f.name.len() <= MAX_FILE_NAME_BYTES));
    // A file too big to travel inline keeps its name and size, not its bytes.
    let mut big = Entry::message("", None, 0);
    big.files = vec![Attachment {
        name: String::from("big.bin"),
        size: 9_000_000,
        data: "A".repeat(MAX_INLINE_BYTES * 2),
        ..Attachment::default()
    }];
    let big = big.limited().unwrap();
    assert!(big.files[0].data.is_empty() && big.files[0].size == 9_000_000);
    assert_eq!(Entry::message("  ", None, 0).limited(), None, "an empty message");
    assert_eq!(Entry::delete("", 0).limited(), None, "a delete without a target");
    assert_eq!(Entry::react("m", "", true, 0).limited(), None, "a reaction without a name");
    assert_eq!(Entry::call("", 0).limited(), None, "a call without a link");
}

#[test]
fn a_place_names_a_team_a_channel_a_topic_or_a_pinned_message() {
    let team = Entry::place(place::TEAM, " Harbour ", "", None, true, 1).limited().expect("a team");
    assert_eq!(team.title, "Harbour");
    let long = Entry::place(place::TEXT, &"n".repeat(500), "", Some("azlin://chat/x"), true, 1).limited().expect("a channel");
    assert_eq!(long.title.len(), MAX_TITLE_BYTES);
    assert_eq!(Entry::place(place::TEAM, " ", "", None, true, 1).limited(), None, "a team has a name");
    assert_eq!(Entry::place(place::TEXT, "general", "", None, true, 1).limited(), None, "a channel has a link");
    assert!(Entry::place(place::VOICE, "", "", Some("azlin://meet/x"), false, 1).limited().is_some(), "taking one away needs no name");
    assert!(Entry::pin("m1", true, 1).limited().is_some());
    assert_eq!(Entry::pin("", true, 1).limited(), None);
    assert_eq!(Entry::place("later", "x", "x", Some("x"), true, 1).limited(), None, "a word this version does not know");
}

#[test]
fn what_a_message_gained_is_left_out_when_it_is_empty_and_read_back_when_it_is_there() {
    let plain = serde_json::to_string(&Entry::message("hi", None, 5)).expect("json");
    assert_eq!(plain, r#"{"text":"hi","name":"","ts":5}"#, "a device of an earlier version reads the same bytes as before");
    let mut e = Entry::message("", None, 5);
    e.re = Some(String::from("m1"));
    e.files = vec![Attachment { name: String::from("v.ogg"), size: 3, data: String::from("AAAA"), ms: 1_500, wave: String::from("az1Zb"), ..Attachment::default() }];
    let e = e.limited().expect("a voice message");
    assert_eq!(e.files[0].wave, "azb", "only the letters of a picture stay");
    let back: Entry = serde_json::from_str(&serde_json::to_string(&e).expect("json")).expect("read");
    assert_eq!(back, e);
}

#[test]
fn the_title_of_a_place_is_one_line_without_marks_that_turn_the_text() {
    let place = Entry::place(place::TEAM, " Har\nbour\u{202e} \u{200b}Studio ", "", None, true, 0).limited().expect("a team");
    assert_eq!(place.title, "Har bour Studio");
    assert!(Entry::place(place::TEAM, "\u{202e}\n", "", None, true, 0).limited().is_none(), "nothing is left of it");
}
