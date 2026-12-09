use super::*;
use crate::l10n::in_english;

#[test]
fn a_subject_is_the_first_line() {
    assert_eq!(subject("fix: retry on 503 from ledger\n\nlong body"), "fix: retry on 503 from ledger");
    assert_eq!(subject("  padded  \nmore"), "padded");
    assert_eq!(subject(""), "");
}

#[test]
fn initials_of_logins() {
    assert_eq!(initials("mia-k"), "MK");
    assert_eq!(initials("bot-renovate"), "BR");
    assert_eq!(initials("tom"), "TO");
    assert_eq!(initials("x"), "X");
    assert_eq!(initials(""), "?");
    assert_eq!(initials("--"), "?");
    assert_eq!(initials("lena_w.x"), "LW");
}

#[test]
fn the_parent_of_a_path() {
    assert_eq!(parent_of("internal/ledger/ledger.go"), "internal/ledger");
    assert_eq!(parent_of("internal"), "");
    assert_eq!(parent_of(""), "");
    assert_eq!(parent_of("a/b/"), "a");
}

#[test]
fn the_state_words_exist() {
    let _words = in_english();
    assert_eq!(azul_appkit::l10n::t(state_key(ItemState::Merged)), "Merged");
    assert_eq!(azul_appkit::l10n::t(state_key(ItemState::Open)), "Open");
    assert_eq!(azul_appkit::l10n::t(state_key(ItemState::Closed)), "Closed");
}

#[test]
fn the_icons_are_material_icons() {
    let names: Vec<&str> = material_icons::ALL_ICONS.iter().map(material_icons::icon_to_html_name).collect();
    for icon in icons::ALL {
        assert!(names.contains(&icon), "{icon} is no Material icon");
    }
}

#[test]
fn every_icon_the_source_draws_is_in_the_list() {
    // A name written as a literal next to create_icon would escape the list above.
    let source = include_str!("code.rs");
    let source = source.split("#[cfg(test)]").next().unwrap_or("");
    assert!(!source.contains("create_icon(AzString::from(\""), "draw an icon of the icons module");
}
