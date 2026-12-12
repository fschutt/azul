//! The text inside a drop: one JSON line, then the message.

use crate::{
    error::DropError,
    plain::{decode, encode, DropMeta, Folder, MAX_KEYWORDS, MAX_META_LINE},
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
