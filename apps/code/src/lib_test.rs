use super::SHORTCUTS;

/// The keys `commands::handle_key` takes (Mod+O, Mod+P, Mod+B included: the welcome page
/// promises them); the F1 list must show every one of them.
#[test]
fn the_shortcut_list_names_every_key_the_window_takes() {
    let window_keys = [
        "Mod+K Mod+O", "Mod+O", "Mod+K F", "Mod+P", "Mod+Shift+P", "Mod+B", "Mod+Shift+E", "Mod+S",
        "Mod+W", "Mod+F", "Mod+Shift+F", "Mod+H", "Mod+G", "F3", "Escape", "Ctrl+`", "Mod+J",
        "Ctrl+Shift+`", "Mod+Shift+G", "Mod+Shift+D", "Mod+Shift+M", "Mod+Shift+U",
    ];
    for key in window_keys {
        assert!(
            SHORTCUTS
                .iter()
                .any(|s| s.keys.split(" / ").any(|k| k == key)),
            "the F1 list does not name {key}"
        );
    }
}

/// Every command with keys names keys the F1 list shows too.
#[test]
fn every_command_with_keys_is_in_the_shortcut_list() {
    for &action in &crate::actions::ACTIONS {
        let keys = action.keys();
        if keys.is_empty() || keys == "Mod+," || keys == "F1" || keys == "Mod+Z" || keys == "Mod+Shift+Z" {
            continue;
        }
        assert!(
            SHORTCUTS.iter().any(|s| s.keys.split(" / ").any(|k| k == keys)),
            "{action:?}: {keys} is not in the F1 list"
        );
    }
}
