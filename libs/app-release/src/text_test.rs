//! The spelling of a signed text: one way to write each thing.

use super::*;

#[test]
fn a_number_has_one_spelling() {
    assert_eq!(number("0"), Some(0));
    assert_eq!(number("1781234567"), Some(1_781_234_567));
    assert_eq!(number("999999999999999"), Some(999_999_999_999_999));
    for wrong in [
        "",
        "00",
        "01",
        "+1",
        "-1",
        " 1",
        "1 ",
        "1_000",
        "0x1",
        "1.0",
        "1000000000000000",
        "\u{661}",
    ] {
        assert_eq!(number(wrong), None, "{wrong:?}");
    }
}

#[test]
fn bytes_are_lower_case_hex() {
    let all: Vec<u8> = (0..=255).collect();
    let text = hex(&all);
    assert_eq!(text.len(), 512);
    assert!(text.starts_with("000102030405060708090a0b0c0d0e0f10"));
    assert_eq!(from_hex(&text), Some(all));
    for wrong in ["A0", "0", "g0", "0g", " 0", "\u{e4}"] {
        assert_eq!(from_hex(wrong), None, "{wrong:?}");
    }
    assert!(sha384_from_hex(&"ab".repeat(48)).is_some());
    assert!(
        sha384_from_hex(&"ab".repeat(32)).is_none(),
        "the length of a SHA-256"
    );
}

#[test]
fn a_word_is_safe_in_a_name_and_in_an_address() {
    for right in [
        "azwriter",
        "0.3.0",
        "AzWriter-linux.tar.gz",
        "1.0.0-rc.1+7",
        "a",
    ] {
        assert!(is_word(right, 80), "{right}");
    }
    for wrong in [
        "",
        ".hidden",
        "..",
        "a/b",
        "a\\b",
        "a b",
        "-x",
        "a:b",
        "a%2e",
        "caf\u{e9}",
        "a\nb",
    ] {
        assert!(!is_word(wrong, 80), "{wrong:?}");
    }
    assert!(!is_word("abcd", 3));
}

#[test]
fn the_lines_are_read_in_their_order_and_nothing_is_left_over() {
    let text = "azlin-app-list 1\nchannel stable\nissued 5\nfile a b\nfile c d\n";
    let mut lines = Lines::open(text, "azlin-app-list").unwrap();
    assert_eq!(lines.take("channel").unwrap(), "stable");
    assert_eq!(lines.take_number("issued").unwrap(), 5);
    assert_eq!(lines.take_if("note"), None);
    assert_eq!(lines.take_if("file"), Some("a b"));
    let left = Lines {
        kind: lines.kind,
        lines: lines.lines.clone(),
    }
    .end()
    .unwrap_err();
    assert_eq!(left.why, Why::Unreadable);
    assert_eq!(lines.take_if("file"), Some("c d"));
    lines.end().unwrap();

    let mut lines = Lines::open(text, "azlin-app-list").unwrap();
    assert_eq!(
        lines.take("issued").unwrap_err().why,
        Why::Unreadable,
        "a line before its turn"
    );
    assert_eq!(
        lines.take_number("channel").unwrap_err().why,
        Why::Unreadable
    );
}

#[test]
fn a_text_in_another_spelling_is_no_text() {
    for wrong in [
        "",
        "azlin-app-list 1",
        "azlin-app-list 1\r\nchannel stable\r\n",
        "azlin-app-list 1\n\nchannel stable\n",
        "azlin-app-list 1\n channel stable\n",
        "azlin-app-list 1\nchannel stable \n",
        "azlin-app-list 1\nchannel\tstable\n",
        "\u{feff}azlin-app-list 1\nchannel stable\n",
        "azlin-app-list 01\nchannel stable\n",
        "azlin-app-list\nchannel stable\n",
        "azlin-app-lists 1\nchannel stable\n",
        "azlin-release-key 1\nchannel stable\n",
        "azlin-app-list 0\nchannel stable\n",
        "azlin-app-list 1\nchannel sta\u{0}ble\n",
    ] {
        let refused = Lines::open(wrong, "azlin-app-list")
            .map(|_| ())
            .unwrap_err();
        assert_eq!(refused.why, Why::Unreadable, "{wrong:?}");
    }
    let long = format!("azlin-app-list 1\nnote {}\n", "x".repeat(20_000));
    assert_eq!(
        Lines::open(&long, "azlin-app-list")
            .map(|_| ())
            .unwrap_err()
            .why,
        Why::Unreadable
    );
    let huge = format!("azlin-app-list 1\n{}", "file x\n".repeat(TEXT_MAX / 7 + 1));
    assert_eq!(
        Lines::open(&huge, "azlin-app-list")
            .map(|_| ())
            .unwrap_err()
            .why,
        Why::Unreadable
    );
}

#[test]
fn a_newer_form_says_so() {
    let refused = Lines::open("azlin-app-list 2\nanything new\n", "azlin-app-list")
        .map(|_| ())
        .unwrap_err();
    assert_eq!(refused.why, Why::Newer);
}
