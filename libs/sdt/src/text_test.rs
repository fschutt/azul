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
