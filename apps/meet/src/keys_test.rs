use super::*;

#[test]
fn every_listed_shortcut_runs_its_command_and_none_is_listed_twice() {
    for (s, command) in SHORTCUTS.iter().zip(COMMANDS) {
        let letter = s.keys.chars().last().unwrap();
        assert!(letter.is_ascii_uppercase() && s.keys.starts_with("Mod+"), "{}", s.keys);
        assert_eq!(command_for(letter, true, s.keys.contains("Shift")), Some(command), "{}", s.keys);
        assert_eq!(keys_of(command), s.keys);
    }
    let mut keys: Vec<&str> = SHORTCUTS.iter().map(|s| s.keys).collect();
    keys.extend(azul_appkit::shortcuts::KIT_SHORTCUTS.iter().map(|s| s.keys));
    let all = keys.len();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), all, "a key listed twice, here or beside the kit's");
}

#[test]
fn the_call_keys_need_the_shortcut_modifier() {
    assert_eq!(command_for('D', false, false), None, "a plain D is typing");
    assert_eq!(command_for('H', true, false), None, "the hand needs Shift too");
    assert_eq!(command_for('Z', true, false), None);
}

#[test]
fn no_shortcut_is_one_macos_takes_for_itself() {
    // Cmd+Shift+Q logs the user out, Cmd+Shift+3, 4 and 5 take pictures of the screen
    let taken = ["Mod+Q", "Mod+W", "Mod+H", "Mod+M", "Mod+Shift+Q", "Mod+Shift+3", "Mod+Shift+4", "Mod+Shift+5"];
    assert!(SHORTCUTS.iter().all(|s| !taken.contains(&s.keys)));
}
