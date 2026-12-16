use super::*;

#[test]
fn no_argument_opens_the_window_only_with_no_terminal_and_a_display() {
    assert_eq!(decide(None, false, true), Start::Window);
    assert_eq!(decide(None, true, true), Start::Help, "a person at a shell gets the help");
    assert_eq!(decide(None, true, false), Start::HelpNoDisplay, "a person at a shell without a display reads why no window opens");
    assert_eq!(decide(None, false, false), Start::HelpNoDisplay, "no terminal and no display: the help that says why");
}

#[test]
fn the_word_gui_asks_for_the_window_whatever_the_terminal_says() {
    assert_eq!(decide(Some("gui"), false, true), Start::Window);
    assert_eq!(decide(Some("gui"), true, true), Start::Window, "gui in a terminal opens the window");
    assert_eq!(decide(Some("gui"), false, false), Start::WindowNoDisplay);
    assert_eq!(decide(Some("gui"), true, false), Start::WindowNoDisplay, "an error and a code, not a crash");
}

#[test]
fn any_other_argument_is_the_command_line_whatever_the_machine_has() {
    for word in ["run", "status", "--help", "-h", "help", "", "GUI", "gui2", "gui "] {
        for terminal in [false, true] {
            for display in [false, true] {
                assert_eq!(decide(Some(word), terminal, display), Start::Cli, "{word:?} terminal={terminal} display={display}");
            }
        }
    }
}

#[test]
fn every_combination_of_the_three_inputs_has_the_one_answer_of_the_table() {
    use Start::*;
    // first argument (none, gui, other), terminal, display, answer.
    let table = [
        (None, false, false, HelpNoDisplay),
        (None, false, true, Window),
        (None, true, false, HelpNoDisplay),
        (None, true, true, Help),
        (Some("gui"), false, false, WindowNoDisplay),
        (Some("gui"), false, true, Window),
        (Some("gui"), true, false, WindowNoDisplay),
        (Some("gui"), true, true, Window),
        (Some("run"), false, false, Cli),
        (Some("run"), false, true, Cli),
        (Some("run"), true, false, Cli),
        (Some("run"), true, true, Cli),
    ];
    for (first_arg, terminal, display, want) in table {
        assert_eq!(decide(first_arg, terminal, display), want, "{first_arg:?} terminal={terminal} display={display}");
    }
}

#[test]
fn a_display_is_named_by_a_variable_on_linux_and_always_there_elsewhere() {
    let none = |_: &str| None;
    let only = |want: &'static str| move |name: &str| (name == want).then(|| ":0".to_string());
    assert!(!display_in(true, &none), "no variable, no display");
    assert!(display_in(true, &only("DISPLAY")), "X11");
    assert!(display_in(true, &only("WAYLAND_DISPLAY")), "Wayland");
    assert!(!display_in(true, &|_: &str| Some(String::new())), "an empty variable is no display");
    assert!(!display_in(true, &only("SOMETHING_ELSE")), "only the two names count");
    assert!(display_in(false, &none), "macOS and Windows always have one");
    assert!(display_in(false, &|_: &str| Some(String::new())), "and the variables are not looked at there");
}

#[test]
fn the_line_that_says_why_no_window_opens_is_one_ascii_line_with_a_code_of_two() {
    assert!(NO_DISPLAY.is_ascii());
    assert!(!NO_DISPLAY.contains('\n'));
    assert!(NO_DISPLAY.contains("DISPLAY") && NO_DISPLAY.contains("WAYLAND_DISPLAY"));
    assert_eq!(EXIT_NO_DISPLAY, 2);
}

#[test]
fn this_machine_gives_the_command_line_for_any_word_but_gui_and_a_display_on_macos_and_windows() {
    assert_eq!(decide_here(Some("run")), Start::Cli);
    assert_eq!(decide_here(Some("")), Start::Cli);
    #[cfg(any(windows, target_os = "macos"))]
    {
        assert!(display_here());
        assert_eq!(decide_here(Some("gui")), Start::Window);
    }
}

#[test]
fn the_use_in_the_docs_names_every_start_once() {
    fn what_a_main_does(start: Start) -> &'static str {
        match start {
            Start::Window => "window",
            Start::Cli => "cli",
            Start::WindowNoDisplay => "error",
            help @ (Start::Help | Start::HelpNoDisplay) => {
                if help == Start::HelpNoDisplay {
                    "help with the reason"
                } else {
                    "help"
                }
            }
        }
    }
    assert_eq!(what_a_main_does(decide(None, false, false)), "help with the reason");
    assert_eq!(what_a_main_does(decide(None, true, true)), "help");
    assert_eq!(what_a_main_does(decide(Some("gui"), false, false)), "error");
    assert_eq!(what_a_main_does(decide(Some("gui"), false, true)), "window");
    assert_eq!(what_a_main_does(decide(Some("x"), false, true)), "cli");
}
