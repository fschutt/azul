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

#[test]
fn the_help_words_are_asked_for_anywhere_among_the_arguments() {
    let words = |list: &[&str]| list.iter().map(|w| w.to_string()).collect::<Vec<String>>();
    for case in [&["-h"][..], &["--help"], &["--theme", "flat", "--help"], &["gui", "-h"], &["a.pdf", "--help", "--size", "1x1"]] {
        assert!(asks_for_help(&words(case)), "{case:?}");
    }
    assert!(asks_for_help(&["--help"]), "string slices are fine too");
}

#[test]
fn a_wrong_switch_a_missing_value_and_a_near_miss_are_no_request_for_the_help() {
    let words = |list: &[&str]| list.iter().map(|w| w.to_string()).collect::<Vec<String>>();
    for case in [&[][..], &["--bogus"], &["--size"], &["--helpme"], &["-help"], &["--HELP"], &["-H"], &["help"], &["--help=1"], &[""]] {
        assert!(!asks_for_help(&words(case)), "{case:?}");
    }
}

#[test]
fn the_help_goes_out_as_the_text_and_one_line_end() {
    let mut out = Vec::new();
    write_help(&mut out, "line one\nline two");
    assert_eq!(String::from_utf8(out).unwrap(), "line one\nline two\n");
    let mut out = Vec::new();
    write_help(&mut out, "line one\n\nline three\n\n");
    assert_eq!(String::from_utf8(out).unwrap(), "line one\n\nline three\n", "any number of line ends at the end of the text becomes one");
    assert_eq!(EXIT_HELP, 0);
    assert_ne!(EXIT_HELP, EXIT_NO_DISPLAY, "the help and the missing display end with different codes");
}

#[test]
fn a_reader_that_is_gone_does_not_make_the_help_fail() {
    struct Gone;
    impl std::io::Write for Gone {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe))
        }
    }
    write_help(&mut Gone, "text");
}

/// The program starts of the apps that open no console on Windows by themselves: another window program, a terminal FOR the person, or
/// a tool of another system. (file, how many, why)
static WITHOUT_THE_FLAG: [(&str, usize, &str); 6] = [
    ("apps/drive/src/actions.rs", 6, "a second AzDrive, AzTerm, `open`, the terminal the person asks for, `lp`"),
    ("apps/review/src/recorder_app.rs", 1, "`date`, on macOS and Linux"),
    ("apps/workspace/src/model.rs", 2, "`kill` on Unix, and the installed app itself"),
    ("apps/workspace/src/ws_sshagent.rs", 1, "AzWorkspace itself, as the key agent"),
    ("libs/appkit/src/files.rs", 4, "`open`, `rundll32` and `explorer` (window programs), `xdg-open`"),
    ("libs/appkit/src/update/app.rs", 1, "the app itself, after its update"),
];

/// Every other start in an app goes through [`no_console_window`]: a window program that starts `git` without it puts a console
/// window on the screen of the person for as long as `git` runs.
#[test]
fn every_program_an_app_starts_for_its_output_opens_no_console_window() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut folders: Vec<std::path::PathBuf> = std::fs::read_dir(root.join("apps"))
        .expect("apps/")
        .flatten()
        .map(|entry| entry.path())
        .filter(|dir| dir.join("app.toml").is_file() && !dir.ends_with("selftest"))
        .map(|dir| dir.join("src")) // a build.rs runs on the computer that builds
        .collect();
    folders.extend(["libs/appkit/src", "libs/workspace-core/src", "libs/forge/src"].map(|lib| root.join(lib)));
    let (mut files, mut wrong) = (0, Vec::new());
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if !matches!(name.as_str(), "tests" | "e2e") {
                    folders.push(path);
                }
                continue;
            }
            if !name.ends_with(".rs") || name.ends_with("_test.rs") || name.ends_with("_tests.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("a source file");
            let code = text.split("#[cfg(test)]\nmod ").next().unwrap_or_default();
            if !code.contains("std::process") {
                continue;
            }
            files += 1;
            let lines = || code.lines().filter(|line| !line.trim_start().starts_with("//"));
            let starts = lines().filter(|line| line.contains("Command::new(") && !line.contains("BarCommand::new(")).count();
            let flagged = lines().filter(|line| line.contains("no_console_window(")).count();
            let rel = path.strip_prefix(&root).expect("below the root").to_string_lossy().replace('\\', "/");
            let allowed = WITHOUT_THE_FLAG.iter().find(|(file, ..)| *file == rel).map_or(0, |(_, count, _)| *count);
            if starts != flagged + allowed {
                wrong.push(format!("{rel}: {starts} program starts, {flagged} with no_console_window, {allowed} allowed without"));
            }
        }
    }
    assert!(files > 8, "the sources were not found: {files}");
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn the_mark_changes_neither_the_program_nor_its_arguments() {
    let mut command = std::process::Command::new("git");
    no_console_window(command.arg("status"));
    assert_eq!(command.get_program(), "git");
    assert_eq!(command.get_args().collect::<Vec<_>>(), ["status"]);
}
