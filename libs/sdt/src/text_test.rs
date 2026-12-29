use super::*;

#[test]
fn hex_round_trips_and_is_lower_case() {
    let bytes = [0x00, 0x0f, 0xa5, 0xff];
    assert_eq!(hex(&bytes), "000fa5ff");
    assert_eq!(unhex::<4>("000fa5ff"), Some(bytes));
}

#[test]
fn hex_refuses_upper_case_the_wrong_length_and_other_characters() {
    assert_eq!(unhex::<2>("00FF"), None);
    assert_eq!(unhex::<2>("00f"), None);
    assert_eq!(unhex::<2>("00fff"), None);
    assert_eq!(unhex::<2>("00fg"), None);
    assert_eq!(unhex::<1>("+1"), None);
}

#[test]
fn hex_of_any_even_length_is_read_and_a_bad_digit_or_an_odd_count_is_none() {
    assert_eq!(unhex_vec("000fa5ff"), Some(vec![0x00, 0x0f, 0xa5, 0xff]));
    assert_eq!(unhex_vec(""), Some(Vec::new()));
    assert_eq!(unhex_vec("00F0"), None);
    assert_eq!(unhex_vec("00f"), None);
    assert_eq!(unhex_vec("00fg"), None);
    let long = "ab".repeat(1665);
    assert_eq!(unhex_vec(&long).map(|bytes| bytes.len()), Some(1665));
}

#[test]
fn base64url_matches_the_rfc_4648_vectors_without_padding() {
    assert_eq!(base64url(b""), "");
    assert_eq!(base64url(b"f"), "Zg");
    assert_eq!(base64url(b"fo"), "Zm8");
    assert_eq!(base64url(b"foo"), "Zm9v");
    assert_eq!(base64url(b"foob"), "Zm9vYg");
    assert_eq!(base64url(b"fooba"), "Zm9vYmE");
    assert_eq!(base64url(b"foobar"), "Zm9vYmFy");
    // the two characters that differ from standard base64
    assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
}

#[test]
fn standard_base64_has_the_padding_and_the_plus_and_slash_of_rfc_4648() {
    assert_eq!(base64_std(b""), "");
    assert_eq!(base64_std(b"f"), "Zg==");
    assert_eq!(base64_std(b"fo"), "Zm8=");
    assert_eq!(base64_std(b"foo"), "Zm9v");
    assert_eq!(base64_std(b"foob"), "Zm9vYg==");
    assert_eq!(base64_std(&[0xfb, 0xff, 0xbf]), "+/+/");
    assert_eq!(base64url(&[0xfb, 0xff, 0xbf]), "-_-_");
}

#[test]
fn the_words_of_a_machine_have_no_escape_no_line_break_and_no_mark_that_turns_text_around() {
    assert_eq!(plain_words("hello\u{1b}[2Jworld", 100), "hello [2Jworld");
    assert_eq!(plain_words("  a\r\n\tb   c  ", 100), "a b c");
    assert_eq!(plain_words("paid \u{202e}drowssap\u{202c} now", 100), "paid drowssap now");
    assert_eq!(plain_words("zero\u{200b}width\u{feff}joined\u{2066}x", 100), "zero width joined x");
    assert_eq!(plain_words("\u{1b}\u{202e}  \n", 100), "");
    assert_eq!(plain_words("", 100), "");
    for mark in ['\u{200b}', '\u{200f}', '\u{202a}', '\u{202e}', '\u{2060}', '\u{2066}', '\u{2069}', '\u{206f}', '\u{feff}'] {
        assert!(is_format_mark(mark), "{mark:?}");
    }
    assert!(!is_format_mark('a') && !is_format_mark(' ') && !is_format_mark('\u{e4}'));
}

#[test]
fn the_lines_of_a_stranger_keep_their_ends_and_show_what_a_terminal_would_do() {
    assert_eq!(visible_lines("a\n\tb\r\nc"), "a\n\tb\nc");
    assert_eq!(visible_lines("\u{1b}[2J\u{7}\rover\u{9b}31m"), "\\u{1b}[2J\\u{7}\\u{d}over\\u{9b}31m");
    assert_eq!(visible_lines("a\u{202e}gpj.exe"), "a\\u{202e}gpj.exe");
    assert_eq!(visible_lines("Acme\\Shop: gr\u{f6}\u{df}e, \u{1f600}"), "Acme\\Shop: gr\u{f6}\u{df}e, \u{1f600}", "every other letter stays");
    assert_eq!(visible_line("a\nb\tc"), "a\\u{a}b\\u{9}c", "a name begins no line of its own");
}

#[test]
fn the_words_are_cut_between_two_words_at_the_most_bytes() {
    assert_eq!(plain_words("aaa bbb ccc", 100), "aaa bbb ccc");
    assert_eq!(plain_words("aaa bbb ccc", 11), "aaa bbb ccc");
    assert_eq!(plain_words("aaa bbb ccc", 10), "aaa bbb", "a word is counted with the space before it");
    assert_eq!(plain_words("aaa bbb ccc", 6), "aaa");
    assert_eq!(plain_words("aaaaaaaaaaaa", 5), "");
    assert!(plain_words(&"word ".repeat(1000), 200).len() <= 200);
}

#[test]
fn the_accept_header_names_a_kind_only_when_it_says_the_kind_itself() {
    for (accept, named) in [("image/avif", true), ("IMAGE/AVIF , a/b", true), ("image/avif;q=0.1", true), ("image/avif; q=0", false), ("image/avif;q=0.0", false), ("image/avif;q=x", false), ("image/*", false), ("*/*", false), ("image/avif2", false), ("text/html,application/xhtml+xml,image/avif,image/webp,*/*;q=0.8", false), ("", false)] {
        assert_eq!(accepts(accept, "image/avif"), named, "{accept}");
    }
}
