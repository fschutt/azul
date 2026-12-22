use super::*;

#[test]
fn hexadecimal_has_one_text_for_one_value() {
    assert_eq!(hex(&[0, 0x0a, 0xff]), "000aff");
    assert_eq!(hex_decode("000aff"), Some(vec![0, 0x0a, 0xff]));
    assert_eq!(hex_decode(""), Some(vec![]));
    for bad in ["0", "0g", "0A", " 0", "é"] {
        assert_eq!(hex_decode(bad), None, "{bad:?}");
    }
}

#[test]
fn base64_reads_back() {
    for bytes in [&b""[..], b"a", b"ab", b"abc", &[0xfb, 0xff]] {
        assert_eq!(b64_decode(&b64(bytes)).as_deref(), Some(bytes));
        assert_eq!(b64url_decode(&b64url(bytes)).as_deref(), Some(bytes));
    }
    assert_eq!(
        (b64(&[0xfb, 0xff]), b64url(&[0xfb, 0xff])),
        ("+/8=".into(), "-_8".into())
    );
    assert_eq!(b64_decode("-_8"), None);
}

#[test]
fn the_hash_is_sha256() {
    assert_eq!(
        hex(&sha256(b"abc")),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn a_time_is_written_in_utc() {
    for (unix, text) in [
        (0, "1970-01-01T00:00:00Z"),
        (951_782_399, "2000-02-28T23:59:59Z"),
        (951_782_400, "2000-02-29T00:00:00Z"),
        (1_798_761_599, "2026-12-31T23:59:59Z"),
        (1_798_761_600, "2027-01-01T00:00:00Z"),
        (-1, "1969-12-31T23:59:59Z"),
    ] {
        assert_eq!(rfc3339(unix), text);
    }
    // no number a peer can send makes it panic
    let _ = (rfc3339(i64::MAX), rfc3339(i64::MIN));
}

#[test]
fn characters_that_hide_or_turn_a_text_are_found_and_letters_are_not() {
    for c in [
        '\n', '\u{0}', '\u{85}', '\u{200b}', '\u{202e}', '\u{2066}', '\u{feff}',
    ] {
        assert!(hides(c), "{c:?}");
    }
    for c in "aÄ \u{5d0}\u{645}\u{200d}\u{1f4f1}".chars() {
        assert!(!hides(c), "{c:?}");
    }
}
