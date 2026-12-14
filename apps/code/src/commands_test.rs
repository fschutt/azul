use super::*;

fn mods(primary: bool, shift: bool, ctrl: bool) -> KeyModifiers {
    let mac = cfg!(target_os = "macos");
    KeyModifiers {
        shift,
        ctrl: ctrl || (primary && !mac),
        alt: false,
        meta: primary && mac,
    }
}

#[test]
fn the_window_keys_are_vscodes() {
    use VirtualKeyCode as K;
    let m = |p, s, c| mods(p, s, c);
    assert_eq!(command_of(K::P, m(true, false, false), false), Some(Action::QuickOpen));
    assert_eq!(command_of(K::P, m(true, true, false), false), Some(Action::CommandPalette));
    assert_eq!(command_of(K::F, m(true, true, false), false), Some(Action::FindInFiles));
    assert_eq!(command_of(K::F, m(true, false, false), false), None, "no file: no find bar");
    assert_eq!(command_of(K::F, m(true, false, false), true), Some(Action::Find));
    assert_eq!(command_of(K::Grave, m(false, false, true), false), Some(Action::ToggleTerminal));
    assert_eq!(command_of(K::Grave, m(false, true, true), false), Some(Action::NewTerminal));
    assert_eq!(command_of(K::J, m(true, false, false), false), Some(Action::ToggleTerminal));
    assert_eq!(command_of(K::O, m(true, false, false), false), Some(Action::OpenFolder));
    assert_eq!(command_of(K::A, m(false, false, false), true), None, "typing is the editor's");
    // the views of the card: source control, run, the panel's problems and output (VSCode's letters, Shift added)
    assert_eq!(command_of(K::G, m(true, true, false), false), Some(Action::ShowSourceControl));
    assert_eq!(command_of(K::G, m(true, false, false), true), Some(Action::GoToLine), "without Shift: the line");
    assert_eq!(command_of(K::D, m(true, true, false), false), Some(Action::ShowRun));
    assert_eq!(command_of(K::M, m(true, true, false), false), Some(Action::ShowProblems));
    assert_eq!(command_of(K::U, m(true, true, false), false), Some(Action::ShowOutput));
    assert_eq!(command_of(K::D, m(true, false, false), false), None, "Mod+D is the editor's (the next occurrence)");
    assert_eq!(chord_command(K::O, m(true, false, false)), Some(Action::OpenFolder));
    assert_eq!(chord_command(K::F, m(false, false, false)), Some(Action::CloseFolder));
    assert_eq!(chord_command(K::X, m(true, false, false)), None);
    assert!(modifier_alone(K::LWin) && modifier_alone(K::RControl) && !modifier_alone(K::K));
}

#[test]
fn a_picked_folders_trailing_slash_is_left_out() {
    let _words = crate::l10n::in_english();
    let root = folder_root(Path::new("/home/me/project/"));
    assert_eq!(root.drive_root, PathBuf::from("/home/me/project"));
    assert_eq!(root.name, "project");
    assert_eq!(root.drive_root.display().to_string(), "/home/me/project");
    assert_eq!(
        keys("Mod+K Mod+O"),
        if cfg!(target_os = "macos") { "\u{2318}K \u{2318}O" } else { "Ctrl+K Ctrl+O" }
    );
    assert_eq!(
        keys("F3 / Shift+F3"),
        if cfg!(target_os = "macos") { "F3 / \u{21e7}F3" } else { "F3 / Shift+F3" }
    );
}

#[test]
fn escape_and_the_phones_back_close_the_topmost_thing_one_per_press() {
    let mut st = AppState::new(RefAny::new(0u8), std::env::temp_dir(), false);
    assert_eq!(escape_closes(&st), None, "nothing open: the key is not taken, BACK leaves as the system does");
    st.compact = true;
    st.panel.open = true;
    st.find.open = true;
    st.phone.drawer = true;
    st.palette = Some(Palette { kind: PaletteKind::Commands, query: String::new() });
    // each press ends one thing: the overlays first, then the bars of the editor
    let mut order = Vec::new();
    while let Some(next) = escape_closes(&st) {
        order.push(next);
        match next {
            Closes::Palette => st.palette = None,
            Closes::Drawer => st.phone.drawer = false,
            Closes::Sheet => st.panel.open = false,
            Closes::Bars => {
                st.find.open = false;
                st.goto = None;
            }
        }
    }
    assert_eq!(order, [Closes::Palette, Closes::Drawer, Closes::Sheet, Closes::Bars]);
    // a desktop's panel keeps Escape for the terminal in it (the shell's own key)
    st.compact = false;
    st.panel.open = true;
    assert_eq!(escape_closes(&st), None);
}

#[test]
fn a_view_shown_by_a_command_opens_the_drawer_on_a_phone_and_the_side_bar_on_a_desktop() {
    let mut st = AppState::new(RefAny::new(0u8), std::env::temp_dir(), false);
    st.compact = false;
    st.side_visible = false;
    show_side(&mut st, Side::Git);
    assert_eq!((st.side, st.side_visible, st.phone.drawer), (Side::Git, true, false), "a desktop has the side bar");
    st.compact = true;
    st.phone.editing = true;
    show_side(&mut st, Side::Run);
    assert_eq!(st.side, Side::Run);
    assert!(st.phone.drawer, "a phone has the drawer");
    assert!(!st.phone.editing, "the drawer leaves the editor: no key row over it");
}

/// A Mac's Ctrl+Space is the system's input source switch, which takes the chord before the app hears it: Complete has
/// the key AppKit completes with, Option+Escape, as well, and the Mac's menus show that one.
#[test]
fn complete_has_a_key_the_macs_input_source_switch_does_not_take() {
    use VirtualKeyCode as K;
    let complete = Some(Action::Nav(NavCommand::Complete));
    let held = |alt, ctrl, meta, shift| KeyModifiers { shift, ctrl, alt, meta };
    assert_eq!(command_of(K::Escape, held(true, false, false, false), true), complete);
    assert_eq!(command_of(K::Escape, held(true, false, false, false), false), None, "no file, nothing to complete");
    assert_eq!(command_of(K::Escape, held(false, false, false, false), true), None, "Escape alone is the window's");
    assert_eq!(command_of(K::Escape, held(true, false, false, true), true), None);
    assert_eq!(command_of(K::Escape, held(true, true, false, false), true), None, "Ctrl+Alt+Escape is no one's of ours");
    assert_eq!(command_of(K::Escape, held(true, false, true, false), true), None, "Cmd+Option+Escape is Force Quit");
    // where the system leaves the chord to the app, it still completes
    assert_eq!(command_of(K::Space, held(false, true, false, false), true), complete);
    assert_eq!(command_of(K::Space, held(false, false, true, false), true), None, "Cmd+Space is Spotlight");
}
