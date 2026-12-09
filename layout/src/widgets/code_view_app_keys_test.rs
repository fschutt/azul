use super::*;

fn ctrl() -> Held {
    Held { ctrl: true, ..Held::default() }
}

#[test]
fn an_empty_list_takes_no_key() {
    assert!(!app_key_taken("", VirtualKeyCode::A, ctrl(), false));
    assert!(!app_key_taken("   ", VirtualKeyCode::A, ctrl(), false));
}

#[test]
fn a_listed_chord_is_taken_and_a_neighbour_is_not() {
    let spec = "Ctrl+A Ctrl+D Alt+X";
    assert!(app_key_taken(spec, VirtualKeyCode::A, ctrl(), false));
    assert!(app_key_taken(spec, VirtualKeyCode::D, ctrl(), false));
    assert!(!app_key_taken(spec, VirtualKeyCode::C, ctrl(), false), "C is not listed");
    assert!(!app_key_taken(spec, VirtualKeyCode::A, Held::default(), false), "no modifier held");
    let alt = Held { alt: true, ..Held::default() };
    assert!(app_key_taken(spec, VirtualKeyCode::X, alt, false));
    assert!(!app_key_taken(spec, VirtualKeyCode::X, ctrl(), false), "Ctrl+X is not Alt+X");
}

#[test]
fn the_modifiers_must_match_exactly() {
    let spec = "Ctrl+A";
    let shifted = Held { ctrl: true, shift: true, ..Held::default() };
    assert!(!app_key_taken(spec, VirtualKeyCode::A, shifted, false), "Ctrl+Shift+A is another chord");
    assert!(app_key_taken("Ctrl+Shift+A", VirtualKeyCode::A, shifted, false));
}

#[test]
fn mod_is_command_on_macos_and_control_elsewhere() {
    let logo = Held { logo: true, ..Held::default() };
    assert!(app_key_taken("Mod+D", VirtualKeyCode::D, logo, true));
    assert!(!app_key_taken("Mod+D", VirtualKeyCode::D, ctrl(), true));
    assert!(app_key_taken("Mod+D", VirtualKeyCode::D, ctrl(), false));
    assert!(!app_key_taken("Mod+D", VirtualKeyCode::D, logo, false));
}

#[test]
fn keys_are_found_by_their_common_names() {
    let none = Held::default();
    assert!(app_key_taken("F8", VirtualKeyCode::F8, none, false));
    assert!(app_key_taken("Esc", VirtualKeyCode::Escape, none, false));
    assert!(app_key_taken("Enter", VirtualKeyCode::Return, none, false));
    assert!(app_key_taken("Backspace", VirtualKeyCode::Back, none, false));
    assert!(app_key_taken("PgUp", VirtualKeyCode::PageUp, none, false));
    assert!(app_key_taken("Alt+1", VirtualKeyCode::Key1, Held { alt: true, ..none }, false));
    assert!(app_key_taken("Ctrl+`", VirtualKeyCode::Grave, ctrl(), false));
    assert!(!app_key_taken("F8", VirtualKeyCode::F9, none, false));
}

#[test]
fn punctuation_keys_are_found_by_their_signs() {
    let alt = Held { alt: true, ..Held::default() };
    assert!(app_key_taken("Alt+.", VirtualKeyCode::Period, alt, false));
    assert!(app_key_taken("Alt+,", VirtualKeyCode::Comma, alt, false));
    assert!(app_key_taken("Alt+;", VirtualKeyCode::Semicolon, alt, false));
    assert!(app_key_taken("Alt+/", VirtualKeyCode::Slash, alt, false));
    assert!(app_key_taken("Ctrl+\\", VirtualKeyCode::Backslash, ctrl(), false));
    assert!(app_key_taken("Alt+[", VirtualKeyCode::LBracket, alt, false));
    assert!(!app_key_taken("Alt+.", VirtualKeyCode::Comma, alt, false));
}

#[test]
fn a_list_with_no_key_in_a_chord_takes_nothing() {
    assert!(!app_key_taken("Ctrl+", VirtualKeyCode::A, ctrl(), false));
    assert!(!app_key_taken("Ctrl+Shift", VirtualKeyCode::A, ctrl(), false));
}

#[test]
fn a_new_view_leaves_the_app_no_keys_and_the_builder_sets_them() {
    let view = CodeView::create(3);
    assert!(view.app_keys.as_str().is_empty());
    let view = view.with_app_keys(AzString::from("Ctrl+A Ctrl+D"));
    assert_eq!(view.app_keys.as_str(), "Ctrl+A Ctrl+D");
}
