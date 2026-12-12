//! Encoding of paths and values.

use super::*;

#[test]
fn a_path_keeps_its_slashes_and_encodes_the_rest() {
    assert_eq!(encode_path("docs/My File.md"), "docs/My%20File.md");
    assert_eq!(encode_path("src/lib.rs"), "src/lib.rs");
    assert_eq!(encode_path("a#b?c&d=e"), "a%23b%3Fc%26d%3De");
    assert_eq!(encode_path(""), "");
}

#[test]
fn a_component_encodes_the_slash_too() {
    assert_eq!(encode_component("feature/new thing"), "feature%2Fnew%20thing");
    assert_eq!(encode_component("group/sub/project"), "group%2Fsub%2Fproject");
    assert_eq!(encode_component("v1.2.3-rc_1~x"), "v1.2.3-rc_1~x");
}

#[test]
fn non_ascii_is_encoded_byte_wise_as_utf8() {
    assert_eq!(encode_component("ä"), "%C3%A4");
    assert_eq!(encode_path("Übersicht/ß.md"), "%C3%9Cbersicht/%C3%9F.md");
}

#[test]
fn nothing_encoded_holds_a_space_or_control_character() {
    let nasty = "a b\tc\nd\u{7f}e\0f";
    for out in [encode_path(nasty), encode_component(nasty)] {
        assert!(out.chars().all(|c| !c.is_control() && c != ' '), "{out}");
    }
}
