//! What the keys of a hardware keyboard type: characters and modifiers as Android's key character maps say them for a
//! German (T1), a Spanish and a French keyboard.

use super::{typed_text, Key, COMBINING_ACCENT, META_ALT_LEFT_ON, META_ALT_ON, META_ALT_RIGHT_ON, META_CTRL_ON, META_META_ON};

const SHIFT: i32 = 0x1;
const ALT: i32 = META_ALT_ON | META_ALT_LEFT_ON;
const ALT_GR: i32 = META_ALT_ON | META_ALT_RIGHT_ON;

fn press(character: char, modifiers: i32) -> Key {
    Key { down: true, character: character as i32, without_alt: character as i32, modifiers, ..Key::default() }
}

/// A key with AltGr: `plain` is what it types without.
fn alt_gr(plain: char, character: char) -> Key {
    Key { without_alt: plain as i32, ..press(character, ALT_GR) }
}

fn dead(accent: char) -> Key {
    Key { character: accent as i32 | COMBINING_ACCENT, without_alt: accent as i32 | COMBINING_ACCENT, ..press(accent, 0) }
}

/// The accents as `KeyCharacterMap` says them for a dead key (`\u0302` in the layout's file is U+02C6 on the event).
const ACUTE: char = '\u{b4}';
const CIRCUMFLEX: char = '\u{2c6}';
const DIAERESIS: char = '\u{a8}';
const GRAVE: char = '\u{2cb}';
const TILDE: char = '\u{2dc}';

fn after(accent: char, character: char, composed: Option<char>) -> Key {
    Key { accent: accent as i32, composed: composed.map_or(0, |c| c as i32), ..press(character, 0) }
}

fn types(key: Key) -> Option<String> {
    typed_text(key)
}

#[test]
fn a_letter_types() {
    for (character, modifiers) in [('a', 0), ('A', SHIFT), ('Ä', 0), ('€', 0), (' ', 0), ('😀', 0)] {
        assert_eq!(types(press(character, modifiers)), Some(character.to_string()));
    }
}

#[test]
fn a_release_a_shortcut_and_a_control_character_type_nothing() {
    assert_eq!(types(Key { down: false, ..press('a', 0) }), None, "the release");
    for modifiers in [META_CTRL_ON, META_META_ON, ALT, META_CTRL_ON | ALT_GR, ALT | META_ALT_RIGHT_ON] {
        assert_eq!(types(press('x', modifiers)), None, "{modifiers:#x}");
    }
    for control in ['\n', '\t', '\u{8}', '\u{1b}', '\u{7f}'] {
        assert_eq!(types(press(control, 0)), None, "{control:?} has its own path");
    }
    assert_eq!(types(Key { down: true, ..Key::default() }), None, "a key with no character");
    assert_eq!(types(Key { character: 0xD800, ..press('a', 0) }), None, "a lone surrogate is no character");
}

/// AltGr is not Alt: without it nobody writes an e-mail address on a German keyboard.
#[test]
fn alt_gr_types_the_third_character_of_a_key() {
    for (plain, third) in [('q', '@'), ('e', '€'), ('7', '{'), ('8', '['), ('9', ']'), ('0', '}'), ('ß', '\\'), ('+', '~'), ('<', '|'), ('m', 'µ')] {
        assert_eq!(types(alt_gr(plain, third)), Some(third.to_string()), "AltGr+{plain}");
    }
    assert_eq!(types(alt_gr('x', 'x')), None, "no third character there: a shortcut, as with the left Alt");
    assert_eq!(types(Key { modifiers: ALT, ..alt_gr('q', '@') }), None, "the left Alt is a shortcut's, whatever its key could type");
}

#[test]
fn a_dead_key_waits_and_the_next_letter_has_its_accent() {
    assert_eq!(types(dead(ACUTE)), None);
    assert_eq!(types(after(ACUTE, 'e', Some('é'))).as_deref(), Some("é"));
    assert_eq!(types(after(CIRCUMFLEX, 'o', Some('ô'))).as_deref(), Some("ô"));
    assert_eq!(types(after(TILDE, 'n', Some('ñ'))).as_deref(), Some("ñ"));
    assert_eq!(types(after(DIAERESIS, 'E', Some('Ë'))).as_deref(), Some("Ë"));
}

#[test]
fn an_accent_that_fits_no_letter_is_typed_before_it_and_alone_with_a_space() {
    assert_eq!(types(after(ACUTE, 'x', None)).as_deref(), Some("´x"));
    assert_eq!(types(after(CIRCUMFLEX, '2', None)).as_deref(), Some("^2"), "a power in a formula");
    // `getDeadChar` answers a space with the accent
    for (accent, alone) in [(CIRCUMFLEX, "^"), (GRAVE, "`"), (TILDE, "~"), (ACUTE, "´"), (DIAERESIS, "¨")] {
        assert_eq!(types(after(accent, ' ', Some(accent))).as_deref(), Some(alone));
        assert_eq!(types(Key { accent: accent as i32, ..dead(accent) }).as_deref(), Some(alone), "the key twice");
    }
    let another = Key { accent: GRAVE as i32, ..dead(CIRCUMFLEX) };
    assert_eq!(types(another), None, "the new accent waits, the old one is forgotten");
}
