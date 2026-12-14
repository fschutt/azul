use super::*;

fn emacs() -> Keymap {
    Keymap::new(Preset::Emacs, false, MetaKey::Command, &[])
}

fn meta_alt() -> Mods {
    Mods { alt: true, ..Mods::default() }
}

#[test]
fn a_stroke_lists_its_modifiers_in_a_fixed_order() {
    let all = Mods { ctrl: true, alt: true, shift: true, cmd: true };
    assert_eq!(stroke("A", all), "Ctrl+Alt+Shift+Cmd+A");
    assert_eq!(stroke("F8", Mods::default()), "F8");
    assert_eq!(stroke("O", Mods { ctrl: true, ..Mods::default() }), "Ctrl+O");
}

#[test]
fn strokes_written_any_way_become_the_stroke_of_the_tables() {
    let n = |t: &str| normalize_stroke(t, meta_alt(), false);
    assert_eq!(n("ctrl+shift+a").as_deref(), Some("Ctrl+Shift+A"));
    assert_eq!(n("Shift+Ctrl+a").as_deref(), Some("Ctrl+Shift+A"), "the order is the table's");
    assert_eq!(n("Meta+X").as_deref(), Some("Alt+X"));
    assert_eq!(n("Mod+O").as_deref(), Some("Ctrl+O"));
    assert_eq!(normalize_stroke("Mod+O", meta_alt(), true).as_deref(), Some("Cmd+O"));
    assert_eq!(n("esc").as_deref(), Some("Escape"));
    assert_eq!(n("Alt+backspace").as_deref(), Some("Alt+Backspace"));
    assert_eq!(n("pgup").as_deref(), Some("PageUp"));
    assert_eq!(n("f11").as_deref(), Some("F11"));
    assert_eq!(n("Ctrl+`").as_deref(), Some("Ctrl+Grave"));
    assert_eq!(n("Ctrl+"), None, "no key");
    assert_eq!(n(""), None);
}

#[test]
fn a_chord_is_its_strokes_and_has_a_limit() {
    assert_eq!(normalize_chord("ctrl+c  ctrl+B", meta_alt(), false).as_deref(), Some("Ctrl+C Ctrl+B"));
    assert_eq!(normalize_chord("a b c d e", meta_alt(), false), None, "more than MAX_STROKES");
    assert_eq!(normalize_chord("Ctrl+", meta_alt(), false), None);
    assert_eq!(normalize_chord("   ", meta_alt(), false), None);
}

#[test]
fn meta_is_alt_and_on_macos_what_the_settings_say() {
    assert_eq!(meta_mods(false, MetaKey::Command), Mods { alt: true, ..Mods::default() });
    assert_eq!(meta_mods(false, MetaKey::Option), Mods { alt: true, ..Mods::default() });
    assert_eq!(meta_mods(true, MetaKey::Command), Mods { cmd: true, ..Mods::default() });
    assert_eq!(meta_mods(true, MetaKey::Option), Mods { alt: true, ..Mods::default() });
    let mac = Keymap::new(Preset::Emacs, true, MetaKey::Command, &[]);
    assert_eq!(mac.lookup(&[], "Cmd+X"), Lookup::Command("command-palette".into()));
    assert_eq!(mac.lookup(&[], "Alt+X"), Lookup::Unbound);
    let option = Keymap::new(Preset::Emacs, true, MetaKey::Option, &[]);
    assert_eq!(option.lookup(&[], "Alt+X"), Lookup::Command("command-palette".into()));
}

#[test]
fn the_emacs_preset_binds_the_owners_keys() {
    let k = emacs();
    let c = |s: &str| k.lookup(&[], s);
    assert_eq!(c("Ctrl+A"), Lookup::Command("line-start".into()), "his C-a is the line's start, not select all");
    assert_eq!(c("Ctrl+O"), Lookup::Command("quick-open".into()));
    assert_eq!(c("Ctrl+Q"), Lookup::Command("copy".into()));
    assert_eq!(c("Ctrl+L"), Lookup::Command("select-line".into()));
    assert_eq!(c("Ctrl+Shift+L"), Lookup::Command("duplicate-line".into()));
    assert_eq!(c("Ctrl+Shift+P"), Lookup::Command("blank-line-up".into()), "the palette is not on Ctrl+Shift+P here");
    assert_eq!(c("Alt+X"), Lookup::Command("command-palette".into()));
    assert_eq!(c("Alt+Z"), Lookup::Command("kill-region".into()));
    assert_eq!(c("Alt+Shift+Z"), Lookup::Command("kill-region".into()), "README and elisp differ on Shift: both work");
    assert_eq!(c("Ctrl+X"), Lookup::Command(VIEW.into()));
    assert_eq!(c("Ctrl+W"), Lookup::Unbound);
}

#[test]
fn the_standard_preset_has_no_table() {
    let k = Keymap::new(Preset::Standard, false, MetaKey::Command, &[]);
    assert_eq!(k.lookup(&[], "Ctrl+A"), Lookup::Unbound);
    assert!(k.bindings().is_empty());
    assert!(k.app_keys().is_empty(), "the view keeps all its keys");
}

#[test]
fn a_chord_waits_for_its_next_stroke() {
    let user = vec![("Ctrl+C Ctrl+B".to_string(), "cargo-build".to_string())];
    let k = Keymap::new(Preset::Emacs, false, MetaKey::Command, &user);
    assert_eq!(k.lookup(&[], "Ctrl+C"), Lookup::Prefix);
    assert_eq!(k.lookup(&["Ctrl+C".to_string()], "Ctrl+B"), Lookup::Command("cargo-build".into()));
    assert_eq!(k.lookup(&["Ctrl+C".to_string()], "Ctrl+J"), Lookup::Unbound);
}

#[test]
fn the_users_bindings_change_and_remove_chords() {
    let user = vec![
        ("ctrl+shift+k".to_string(), "kill-line".to_string()),
        ("Ctrl+Q".to_string(), String::new()),
        ("Ctrl+L".to_string(), "duplicate-line".to_string()),
        ("Ctrl+".to_string(), "nonsense".to_string()),
    ];
    let k = Keymap::new(Preset::Emacs, false, MetaKey::Command, &user);
    assert_eq!(k.lookup(&[], "Ctrl+Shift+K"), Lookup::Command("kill-line".into()));
    assert_eq!(k.lookup(&[], "Ctrl+Q"), Lookup::Unbound, "an empty command takes the chord away");
    assert_eq!(k.lookup(&[], "Ctrl+L"), Lookup::Command("duplicate-line".into()));
}

#[test]
fn too_many_user_bindings_are_cut_not_a_crash() {
    let user: Vec<(String, String)> = (0..MAX_USER_BINDINGS + 50).map(|i| (format!("Ctrl+Alt+F{}", i % 24 + 1), format!("c{i}"))).collect();
    let k = Keymap::new(Preset::Emacs, false, MetaKey::Command, &user);
    assert!(!k.bindings().is_empty());
}

#[test]
fn a_command_shows_its_shortest_chord() {
    let k = emacs();
    assert_eq!(k.keys_of("line-start"), "Ctrl+A");
    assert_eq!(k.keys_of("command-palette"), "F1", "the shorter and then the earlier of two");
    assert_eq!(k.keys_of("no-such-command"), "");
}

#[test]
fn the_app_takes_only_what_the_view_does_not_handle_itself() {
    let k = emacs();
    let taken = k.app_keys();
    let has = |chord: &str| taken.split(' ').any(|t| t == chord);
    assert!(has("Ctrl+A") && has("Ctrl+Q") && has("Alt+X"));
    assert!(!has("Ctrl+X") && !has("Ctrl+V") && !has("Ctrl+Z"), "cut, paste, undo stay the view's: {taken}");
}

#[test]
fn no_two_chords_of_the_table_are_the_same_after_normalizing() {
    let meta = meta_mods(false, MetaKey::Command);
    let mut seen: Vec<String> = Vec::new();
    for (chord, _) in EMACS {
        let n = normalize_chord(chord, meta, false).expect("every chord of the table is valid");
        assert!(!seen.contains(&n), "{chord} is bound twice");
        seen.push(n);
    }
}

#[test]
fn presets_are_found_by_their_ids() {
    for p in Preset::ALL {
        assert_eq!(Preset::from_id(p.id()), p);
    }
    assert_eq!(Preset::from_id("nonsense"), Preset::Standard);
    assert_eq!(Preset::from_id(" emacs "), Preset::Emacs);
    assert_eq!(MetaKey::from_id("option"), MetaKey::Option);
    assert_eq!(MetaKey::from_id(""), MetaKey::Command);
}

#[test]
fn the_engines_key_names_become_the_names_of_a_stroke() {
    assert_eq!(key_token("Key1"), "1");
    assert_eq!(key_token("Back"), "Backspace");
    assert_eq!(key_token("Comma"), ",");
    assert_eq!(key_token("Period"), ".");
    assert_eq!(key_token("Backslash"), "\\");
    assert_eq!(key_token("A"), "A");
    assert_eq!(key_token("F8"), "F8");
    assert_eq!(key_token("Grave"), "Grave");
    assert_eq!(key_token("Space"), "Space");
    assert_eq!(key_token("Key"), "Key");
    // What a table writes and what the engine says meet in one stroke.
    let meta = meta_mods(false, MetaKey::Command);
    for (written, engine) in [("Meta+;", "Semicolon"), ("Ctrl+Space", "Space"), ("Meta+6", "Key6"), ("Meta+Backspace", "Back")] {
        let mods = Mods { alt: written.starts_with("Meta"), ctrl: written.starts_with("Ctrl"), ..Mods::default() };
        assert_eq!(normalize_stroke(written, meta, false), Some(stroke(&key_token(engine), mods)), "{written}");
    }
}

#[test]
fn the_later_strokes_of_a_chord_are_taken_from_the_widget_too_but_not_its_own_keys() {
    let k = Keymap::new(Preset::Emacs, false, MetaKey::Command, &[]);
    let taken: Vec<&str> = k.app_keys().split(' ').collect();
    assert!(taken.contains(&"Ctrl+C"), "the first stroke");
    assert!(taken.contains(&"Ctrl+Shift+K"), "a stroke that only ends a chord");
    assert!(taken.contains(&"Ctrl+G"), "a stroke of its own chords");
    assert!(!taken.contains(&"Ctrl+V"), "paste is the widget's, though a chord ends in it");
    assert!(!taken.contains(&"Ctrl+Z") && !taken.contains(&"Ctrl+X"));
}

#[test]
fn the_compile_chords_walk_a_prefix_to_their_command() {
    let k = Keymap::new(Preset::Emacs, false, MetaKey::Command, &[]);
    let mut pending: Vec<String> = Vec::new();
    for (i, stroke) in ["Ctrl+C", "Ctrl+G", "Ctrl+V"].iter().enumerate() {
        match k.lookup(&pending, stroke) {
            Lookup::Prefix => pending.push((*stroke).to_string()),
            Lookup::Command(c) => {
                assert_eq!((i, c.as_str()), (2, "go-vet"));
                return;
            }
            Lookup::Unbound => panic!("{stroke} is unbound"),
        }
    }
    panic!("no command");
}

#[test]
fn the_shortest_chord_is_the_one_shown_for_a_command() {
    let k = Keymap::new(Preset::Emacs, false, MetaKey::Command, &[]);
    assert_eq!(k.keys_of("cargo-check"), "Ctrl+Shift+B");
    assert_eq!(k.keys_of("next-error"), "F11");
    assert_eq!(k.keys_of("go-vet"), "Ctrl+C Ctrl+G Ctrl+V");
}

#[test]
fn a_later_stroke_that_types_text_is_not_a_chord() {
    for stroke in ["a", "Shift+A", "Space", "Shift+Space", ";"] {
        assert!(types_text(stroke), "{stroke}");
    }
    for stroke in ["Ctrl+A", "Alt+B", "F5", "Escape", "Return", "Cmd+;", "Ctrl+Shift+K"] {
        assert!(!types_text(stroke), "{stroke}");
    }
    let meta = meta_mods(false, MetaKey::Command);
    assert_eq!(normalize_chord("Ctrl+C B", meta, false), None, "B would be typed while the chord waits");
    assert_eq!(normalize_chord("Ctrl+C Ctrl+B", meta, false), Some("Ctrl+C Ctrl+B".to_string()));
    assert_eq!(normalize_chord("Ctrl+C F5", meta, false), Some("Ctrl+C F5".to_string()));
    assert_eq!(normalize_chord("a", meta, false), Some("A".to_string()), "a first stroke may be a key of its own");
}

#[test]
fn no_row_of_the_emacs_table_has_a_later_stroke_that_types() {
    let meta = meta_mods(false, MetaKey::Command);
    for (chord, _) in EMACS {
        assert!(normalize_chord(chord, meta, false).is_some(), "{chord} is a chord");
    }
}

#[test]
fn the_mark_is_set_by_a_chord_no_system_owns_as_well_as_by_ctrl_space() {
    let k = Keymap::new(Preset::Emacs, false, MetaKey::Command, &[]);
    let mark: Vec<String> = k.bindings().into_iter().filter(|(_, c)| c == "set-mark").map(|(s, _)| s).collect();
    assert_eq!(mark, ["Ctrl+Shift+Space", "Ctrl+Space"], "Emacs' key, and one for the Mac whose input source switch takes it");
    assert_eq!(k.keys_of("set-mark"), "Ctrl+Space", "the shortcuts page shows Emacs' own");
}
