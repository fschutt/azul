//! Source-level verification that every shell blur handler clears held mouse buttons and keys.
//!
//! When focus leaves while a button or modifier is pressed, the OS delivers the release event
//! to the newly focused application, leaving buttons or modifiers latched unless cleared on blur.
//! Checked at the source level because native blur requires live OS windows across all backends.

use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("dll/ has a parent")
        .to_path_buf()
}

/// (backend file, marker identifying its blur handler)
const BLUR_HANDLERS: &[(&str, &str)] = &[
    (
        "dll/src/desktop/shell2/macos/mod.rs",
        "window_did_resign_key",
    ),
    (
        "dll/src/desktop/shell2/windows/mod.rs",
        "Drop every held key",
    ),
    (
        "dll/src/desktop/shell2/linux/x11/mod.rs",
        "window_focused = false",
    ),
    (
        "dll/src/desktop/shell2/linux/wayland/mod.rs",
        "window_focused = false",
    ),
];

/// Text of the ~80 lines following the blur marker -- the handler's body.
fn handler_body(root: &Path, file: &str, marker: &str) -> String {
    let src = std::fs::read_to_string(root.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
    let at = src
        .find(marker)
        .unwrap_or_else(|| panic!("{file}: no blur handler marker {marker:?} — did it move?"));
    src[at..].lines().take(80).collect::<Vec<_>>().join("\n")
}

#[test]
fn every_blur_handler_releases_the_mouse_buttons() {
    let root = repo_root();
    let mut missing = Vec::new();

    for (file, marker) in BLUR_HANDLERS {
        let body = handler_body(&root, file, marker);
        if !body.contains("left_down = false") {
            missing.push(*file);
        }
    }

    assert!(
        missing.is_empty(),
        "these blur handlers do not release the mouse buttons: {missing:?}\n\nA button held when \
         focus leaves has its button-UP delivered to whoever took focus. `left_down` stays \
         latched, every later move reads as a drag, and the window is left selecting text instead \
         of clicking buttons with no way back. Clear left/right/middle_down in the blur handler \
         and let the state diff emit the MouseUp."
    );
}

/// Verifies every shell blur handler clears `pressed_virtual_keycodes` so modifiers like Cmd
/// or Alt do not remain latched after switching windows.
#[test]
fn every_blur_handler_drops_held_keys() {
    let root = repo_root();
    let mut missing = Vec::new();
    for (file, marker) in BLUR_HANDLERS {
        let body = handler_body(&root, file, marker);
        if !body.contains("pressed_virtual_keycodes") {
            missing.push(*file);
        }
    }
    assert!(
        missing.is_empty(),
        "these blur handlers do not drop held keys: {missing:?}\n\nThe key-UP of whatever caused \
         the focus change is delivered to the app that took focus — the Cmd of Cmd-Tab, the Alt \
         of Alt-Tab — so it stays latched and every later keystroke is read as a shortcut."
    );
}
