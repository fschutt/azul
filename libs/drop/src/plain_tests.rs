//! The text inside a drop: one JSON line, then the message.

use crate::{
    error::DropError,
    plain::{
        decode, encode, DropMeta, Folder, MAX_KEYWORDS, MAX_KEYWORD_CHARS, MAX_META_LINE,
        MAX_PLACE_BYTES,
    },
};

#[test]
fn a_line_and_a_message_come_back_as_they_went() {
    let meta = DropMeta::new(
        1_765_300_000,
        Folder::Spam,
        &["$seen".to_string(), "$flagged".to_string()],
    );
    let message = b"From: a@example.org\r\n\r\nline one\nline two\n";
    let plain = encode(&meta, message).unwrap();
    assert!(plain.starts_with(b"{\"v\":1,\"received\":1765300000,\"folder\":\"Spam\",\"keywords\":[\"$seen\",\"$flagged\"]}\n"));
    let (back, rest) = decode(&plain).unwrap();
    assert_eq!(back, meta);
    assert_eq!(rest, message);
}

#[test]
fn the_message_may_hold_any_bytes_and_be_empty() {
    let meta = DropMeta::new(1, Folder::Inbox, &[]);
    for message in [&b""[..], &[0u8, 255, 10, 13, 0][..], b"\n\n\n"] {
        let plain = encode(&meta, message).unwrap();
        assert_eq!(decode(&plain).unwrap().1, message);
    }
}

#[test]
fn keywords_are_capped_with_a_rule_and_never_hold_a_line_break() {
    let many: Vec<String> = (0..100).map(|i| format!("k{i}")).collect();
    assert_eq!(
        DropMeta::new(1, Folder::Inbox, &many).keywords.len(),
        MAX_KEYWORDS
    );
    let odd = vec![
        "a\nb".to_string(),
        String::new(),
        "x".repeat(65),
        "ok".to_string(),
    ];
    assert_eq!(
        DropMeta::new(1, Folder::Inbox, &odd).keywords,
        vec!["ok".to_string()]
    );
}

#[test]
fn a_text_that_is_not_a_drop_is_refused_with_a_reason() {
    assert_eq!(
        decode(b"no line feed here").err(),
        Some(DropError::BadPlain("no-line"))
    );
    assert_eq!(
        decode(b"not json\nbody").err(),
        Some(DropError::BadPlain("json"))
    );
    assert_eq!(
        decode(b"{\"v\":2,\"received\":1,\"folder\":\"Inbox\"}\nbody").err(),
        Some(DropError::BadPlain("layout"))
    );
    assert_eq!(
        decode(b"{\"v\":1,\"received\":1,\"folder\":\"Trash\"}\nbody").err(),
        Some(DropError::BadPlain("json"))
    );
    let long = format!(
        "{{\"v\":1,\"received\":1,\"folder\":\"Inbox\",\"keywords\":[\"{}\"]}}\nbody",
        "x".repeat(MAX_META_LINE)
    );
    assert_eq!(
        decode(long.as_bytes()).err(),
        Some(DropError::BadPlain("no-line"))
    );
}

#[test]
fn a_line_without_keywords_is_a_line_with_none() {
    let (meta, rest) = decode(b"{\"v\":1,\"received\":5,\"folder\":\"Inbox\"}\nm").unwrap();
    assert!(meta.keywords.is_empty());
    assert_eq!(rest, b"m");
}

#[test]
fn the_mailbox_and_the_folder_come_back_and_an_older_line_is_read() {
    let meta = DropMeta::new(7, Folder::Inbox, &["$seen".to_string()]).of("anna@example.org", Some("Projects/2026"));
    let plain = encode(&meta, b"Subject: x\r\n\r\nhi").unwrap();
    let (read, message) = decode(&plain).unwrap();
    assert_eq!(read, meta);
    assert_eq!(message, b"Subject: x\r\n\r\nhi");
    let old = b"{\"v\":1,\"received\":9,\"folder\":\"Spam\"}\nbody";
    let (read, message) = decode(old).unwrap();
    assert_eq!((read.mailbox, read.place, read.folder), (None, None, Folder::Spam));
    assert_eq!(message, b"body");
}

/// A line without the new fields is byte for byte the line of before: an AzMail in the field reads it.
#[test]
fn a_line_without_the_new_fields_is_the_line_of_before() {
    let plain = encode(&DropMeta::new(5, Folder::Inbox, &[]), b"m").unwrap();
    assert_eq!(plain, b"{\"v\":1,\"received\":5,\"folder\":\"Inbox\",\"keywords\":[]}\nm");
}

/// Thirty-two long keywords made a line no reader took, so the message stayed in the bucket for good.
#[test]
fn a_line_is_never_longer_than_a_reader_takes() {
    let many: Vec<String> = (0..MAX_KEYWORDS).map(|i| format!("{i:02}{}", "k".repeat(MAX_KEYWORD_CHARS - 2))).collect();
    let place = "\"".repeat(MAX_PLACE_BYTES);
    let meta = DropMeta::new(5, Folder::Inbox, &many).of(&format!("{}@example.org", "a".repeat(200)), Some(&place));
    let plain = encode(&meta, b"message").unwrap();
    let (read, message) = decode(&plain).unwrap();
    assert_eq!(message, b"message");
    assert_eq!(read.mailbox, meta.mailbox);
    assert!(read.keywords.len() < MAX_KEYWORDS);
    let few = DropMeta::new(5, Folder::Inbox, &many).of("a@example.org", Some("Projects"));
    let (read, _) = decode(&encode(&few, b"").unwrap()).map(|(m, b)| (m, b.to_vec())).unwrap();
    assert_eq!(read.place.as_deref(), Some("Projects"));
    assert!(!read.keywords.is_empty());
}

#[test]
fn a_text_that_cannot_stand_in_the_line_is_left_out() {
    let meta = DropMeta::new(5, Folder::Inbox, &[]).of("a\nb@example.org", Some(""));
    assert_eq!((meta.mailbox, meta.place), (None, None));
    let long = "x".repeat(MAX_PLACE_BYTES + 1);
    assert_eq!(DropMeta::new(5, Folder::Inbox, &[]).of("a@example.org", Some(&long)).place, None);
}
