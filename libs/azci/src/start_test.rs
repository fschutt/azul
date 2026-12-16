use super::*;

#[test]
fn only_a_start_with_no_terminal_and_a_display_opens_the_window() {
    assert_eq!(start_of(false, true), Start::Window);
    assert_eq!(start_of(true, true), Start::Help, "a person at a shell gets the help");
    assert_eq!(start_of(false, false), Start::Help, "no display, no window");
    assert_eq!(start_of(true, false), Start::Help);
}

#[test]
fn a_display_is_named_by_a_variable_on_linux_and_always_there_elsewhere() {
    let none = |_: &str| None;
    let only = |want: &'static str| move |name: &str| (name == want).then(|| ":0".to_string());
    assert!(!display_in(true, &none));
    assert!(display_in(true, &only("DISPLAY")));
    assert!(display_in(true, &only("WAYLAND_DISPLAY")));
    assert!(!display_in(true, &|_: &str| Some(String::new())), "an empty variable is no display");
    assert!(display_in(false, &none), "macOS and Windows always have one");
}

#[test]
fn the_short_help_names_the_window_word_and_says_why_none_opens() {
    let with = short_help(true);
    assert!(with.lines().any(|l| l == "azci gui opens the window."), "{with}");
    assert!(!with.contains("DISPLAY"), "{with}");
    let without = short_help(false);
    assert!(without.ends_with(NO_DISPLAY), "{without}");
    for word in ["azci run", "azci status", "azci wait", "azci logs", "azci check", "azci help"] {
        assert!(with.contains(word), "{word}");
    }
    assert!(with.lines().all(|l| l.len() <= 80));
    assert!(with.is_ascii());
}
