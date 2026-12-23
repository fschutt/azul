//! Every kind of computer has its name in both languages, and no system but Windows says "PC".

use super::Computer;

const EN: &str = include_str!("../resources/en.ftl");
const DE: &str = include_str!("../resources/de.ftl");

/// The value of `key` in the Fluent text `words`.
fn value<'a>(words: &'a str, key: &str) -> &'a str {
    words
        .lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix(" = "))
        .unwrap_or_else(|| panic!("no {key}"))
}

#[test]
fn each_kind_of_computer_has_its_own_name() {
    for (kind, en, de) in [
        (Computer::Mac, "This Mac", "Dieser Mac"),
        (Computer::Pc, "This PC", "Dieser PC"),
        (Computer::Device, "This device", "Dieses Gerät"),
        (Computer::Other, "This computer", "Dieser Computer"),
    ] {
        assert_eq!(value(EN, kind.name_key()), en);
        assert_eq!(value(DE, kind.name_key()), de);
    }
}

#[test]
fn only_windows_is_a_pc() {
    assert_eq!(Computer::here() == Computer::Pc, cfg!(target_os = "windows"));
    assert_eq!(Computer::here() == Computer::Mac, cfg!(target_os = "macos"));
}
