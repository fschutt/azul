use super::*;

#[cfg(unix)]
fn odd(bytes: &[u8]) -> OsString {
    std::os::unix::ffi::OsStringExt::from_vec(bytes.to_vec())
}

#[cfg(unix)]
#[test]
fn an_argument_with_bytes_outside_utf8_is_read_with_the_replacement_character_and_the_call_is_told() {
    let (text, whole) = arguments_of(&[OsString::from("check"), odd(&[0x66, 0xFF, 0x67])]);
    assert_eq!(text, vec!["check".to_string(), "f\u{FFFD}g".to_string()]);
    assert!(!whole);
    let (text, whole) = arguments_of(&[OsString::from("check"), OsString::from("a.yml")]);
    assert_eq!(text, vec!["check".to_string(), "a.yml".to_string()]);
    assert!(whole);
    assert_eq!(arguments_of(&[]), (Vec::new(), true));
}

#[cfg(unix)]
#[test]
fn a_variable_with_bytes_outside_utf8_is_one_pair_of_text_and_the_others_are_kept() {
    let pairs = pairs_of(
        vec![(OsString::from("A"), OsString::from("1")), (OsString::from("B"), odd(&[0xFF, 0x41])), (odd(&[0x43, 0xFE]), OsString::from("3"))].into_iter(),
    );
    assert_eq!(
        pairs,
        vec![("A".to_string(), "1".to_string()), ("B".to_string(), "\u{FFFD}A".to_string()), ("C\u{FFFD}".to_string(), "3".to_string())]
    );
}

#[test]
fn the_variables_of_the_process_hold_the_path() {
    assert!(variables().iter().any(|(name, _)| name == "PATH"));
    assert!(variable_names().iter().any(|name| name == "PATH"));
}
