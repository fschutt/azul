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
