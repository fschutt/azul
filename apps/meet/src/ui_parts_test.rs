use super::*;

#[test]
fn a_person_has_one_colour_and_people_differ() {
    assert_eq!(tint_of("Anna"), tint_of("Anna"));
    let names = ["Anna", "Bernd", "Carla", "Dario", "Elif", "Farid"];
    let mut seen: Vec<&str> = names.iter().map(|n| tint_of(n).face).collect();
    seen.sort_unstable();
    seen.dedup();
    assert!(seen.len() >= 3, "{seen:?}");
}

#[test]
fn a_tip_names_the_shortcut_in_the_windows_language() {
    let _words = crate::l10n::in_english();
    let key = Key {
        id: AzString::from("x"),
        icon: "mic",
        name: String::from("Mute"),
        command: Some(keys::Command::ToggleMic),
        look: Look::Plain,
        on: None,
        mark: None,
        w: 48.0,
        h: 48.0,
        tip_above: true,
    };
    let modifier = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };
    assert_eq!(key.tip(), format!("Mute ({modifier}+D)"));
    assert_eq!(Key { command: None, ..key }.tip(), "Mute");
}
