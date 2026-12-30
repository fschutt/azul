use super::*;

#[test]
fn a_word_answers_for_the_variable_of_the_same_name() {
    let on = DevSwitches::parse("scroll-debug cpu-threads=1\toverlay=hit-test,overdraw  dump-dl-dir=/tmp/a=b", Build::Scripted);
    assert_eq!(on.value("AZ_SCROLL_DEBUG"), Some("1"), "a word without a value means 1");
    assert_eq!(on.value("AZ_CPU_THREADS"), Some("1"));
    assert_eq!(on.value("AZ_OVERLAY"), Some("hit-test,overdraw"), "a value may hold a comma");
    assert_eq!(on.value("AZ_DUMP_DL_DIR"), Some("/tmp/a=b"), "the value begins after the first =");
    assert_eq!(on.value("AZ_CPU_GRID"), None);
    assert_eq!(DevSwitches::parse("", Build::Scripted), DevSwitches::default());
}

#[test]
fn the_library_that_ships_takes_no_switch() {
    let shipped = DevSwitches::parse("scroll-debug dump-frame-dir=/tmp/frames", Build::Shipped);
    assert_eq!(shipped.value("AZ_SCROLL_DEBUG"), None);
    assert_eq!(shipped.value("AZ_DUMP_FRAME_DIR"), None);
    assert_eq!(Build::THIS == Build::Scripted, cfg!(any(feature = "debug-server", feature = "e2e-scripting")));
}

#[test]
fn a_name_of_ours_without_a_row_is_closed() {
    assert_eq!(door("AZ_LOG"), Door::Open);
    assert_eq!(door("AZ_DEV"), Door::Open);
    assert_eq!(door("AZ_DUMP_FRAME_DIR"), Door::Developers);
    assert_eq!(door("AZ_A_NAME_THAT_CAME_YESTERDAY"), Door::Developers);
    for field in azul_css::accessibility::PREFERENCE_FIELDS {
        assert_eq!(door(&format!("AZ_A11Y_{}", field.to_ascii_uppercase())), Door::Open, "{field}");
    }
    assert_eq!(door("AZ_A11Y_EAGER"), Door::Developers, "a switch, no option of a person");
    // The names of others and the second name of a backend are not ours to close.
    for name in ["HOME", "WAYLAND_DISPLAY", "AZUL_HEADLESS", "AZURE_TOKEN"] {
        assert_eq!(door(name), Door::Open, "{name}");
    }
}

#[test]
fn the_two_tables_are_sorted_and_share_no_name() {
    assert!(OPEN.windows(2).all(|pair| pair[0].name < pair[1].name), "OPEN is sorted by name, each name once");
    assert!(SWITCHES.windows(2).all(|pair| pair[0].0 < pair[1].0), "SWITCHES is sorted by word, each word once");
    for (word, what) in SWITCHES {
        assert_eq!(door(&variable(word)), Door::Developers, "{word} is a switch and an open variable");
        assert!(!what.is_empty(), "{word} says what it does");
        assert_eq!(*word, word.to_ascii_lowercase(), "{word}");
    }
}

#[test]
fn what_has_no_effect_is_said() {
    let set = |name: &str| name == "AZ_SCROLL_DEBUG" || name == "AZ_LOG";
    let told = without_effect("scrol-debug hit-debug", set, Build::Scripted);
    assert_eq!(told.len(), 2, "{told:?}");
    assert!(told[0].starts_with("AZ_SCROLL_DEBUG has no effect") && told[0].contains("AZ_DEV=scroll-debug"), "{}", told[0]);
    assert!(told[1].contains("[\"scrol-debug\"]") && told[1].contains("  hit-debug: "), "{}", told[1]);

    assert!(without_effect("hit-debug", |_| false, Build::Scripted).is_empty());
    // A library that ships says once that AZ_DEV has no effect in it (`shell_settings::gated_knobs`), not word by word.
    assert!(without_effect("scrol-debug", |_| false, Build::Shipped).is_empty());
}
