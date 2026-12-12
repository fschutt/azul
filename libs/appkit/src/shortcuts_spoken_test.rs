//! The keys of a shortcut as words, for a sentence, a tooltip and a screen reader: the Mac's
//! symbols are no words, and no face an app bundles draws them.

use super::*;

fn same(part: &str) -> String {
    part.to_string()
}

#[test]
fn keys_in_words_say_cmd_option_and_ctrl_and_keep_the_other_names() {
    assert_eq!(spoken_keys_with("Mod+Shift+S", true, &same), "Cmd+Shift+S");
    assert_eq!(spoken_keys_with("Mod+Shift+S", false, &same), "Ctrl+Shift+S");
    assert_eq!(spoken_keys_with("Alt+1", true, &same), "Option+1");
    assert_eq!(spoken_keys_with("Alt+1", false, &same), "Alt+1");
    assert_eq!(spoken_keys_with("Ctrl+Tab", true, &same), "Ctrl+Tab");
    assert_eq!(spoken_keys_with("Escape", true, &same), "Escape");
}

#[test]
fn the_names_come_from_the_windows_language() {
    let german = |part: &str| match part {
        "Ctrl" => "Strg".to_string(),
        "Space" => "Leertaste".to_string(),
        other => other.to_string(),
    };
    assert_eq!(spoken_keys_with("Mod+Space", false, &german), "Strg+Leertaste");
    assert_eq!(spoken_keys_with("Mod+Space", true, &german), "Cmd+Leertaste");
}

#[test]
fn no_shortcut_of_the_kit_is_said_with_a_symbol() {
    for shortcut in KIT_SHORTCUTS {
        for mac in [true, false] {
            let said = spoken_keys_with(shortcut.keys, mac, &same);
            assert!(said.is_ascii(), "{said:?} holds a symbol");
        }
    }
}
