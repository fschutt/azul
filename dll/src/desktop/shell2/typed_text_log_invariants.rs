//! What a person types never stands in the log: the letters can be those of a password, and a log is sent to others when something is
//! wrong. The shells of all systems are read as text here, because a test binary on one host compiles only its own.

/// Every shell source that receives typed text or key presses.
const SHELLS: [(&str, &str); 8] = [
    ("macos/events.rs", include_str!("macos/events.rs")),
    ("macos/mod.rs", include_str!("macos/mod.rs")),
    ("windows/mod.rs", include_str!("windows/mod.rs")),
    ("linux/x11/mod.rs", include_str!("linux/x11/mod.rs")),
    ("linux/wayland/events.rs", include_str!("linux/wayland/events.rs")),
    ("linux/wayland/mod.rs", include_str!("linux/wayland/mod.rs")),
    ("android/mod.rs", include_str!("android/mod.rs")),
    ("ios/text_input.rs", include_str!("ios/text_input.rs")),
];

/// Sources that print to stderr behind a debug switch and hold the text of the page: the font fallback and the layout.
const PRINTERS: [(&str, &str); 2] = [
    (
        "layout/text3/cache/shaping.rs",
        include_str!("../../../../layout/src/text3/cache/shaping.rs"),
    ),
    ("common/layout.rs", include_str!("common/layout.rs")),
];

/// The names under which the shells hold typed text or the key that names a letter.
const TYPED: [&str; 15] = [
    "text",
    "segment_text",
    "text_input",
    "character",
    "ch",
    "chars",
    "preedit",
    "commit",
    "committed_text",
    "composed",
    "comp_str",
    "ime_composition",
    "key_code",
    "keycode",
    "keysym",
];

/// The calls of the `log_*!` macros and of `eprintln!` in `source`, each with the text between its parentheses.
fn log_calls(source: &str) -> Vec<&str> {
    [
        "log_trace!(",
        "log_debug!(",
        "log_info!(",
        "log_warn!(",
        "log_error!(",
        "eprintln!(",
    ]
    .iter()
    .flat_map(|name| {
        source
            .match_indices(name)
            .map(|(at, _)| arguments(&source[at + name.len()..]))
    })
    .collect()
}

/// `rest` up to the parenthesis that closes the call; a parenthesis in a string does not count.
fn arguments(rest: &str) -> &str {
    let (mut depth, mut in_string, mut escaped) = (1_usize, false, false);
    for (at, c) in rest.char_indices() {
        match (in_string, c) {
            (true, _) if escaped => escaped = false,
            (true, '\\') => escaped = true,
            (_, '"') => in_string = !in_string,
            (false, '(') => depth += 1,
            (false, ')') => {
                depth -= 1;
                if depth == 0 {
                    return &rest[..at];
                }
            }
            _ => {}
        }
    }
    rest
}

/// The typed values that a call prints: an argument that is one of the names (`window.ime_composition` too), or one in the braces of the
/// message (`{text}`, `{text:?}`), or its first letters (`text.chars().take(20).collect::<String>()`). `text.chars().count()` is a number
/// and none of them.
fn typed_values(call: &str) -> Vec<&str> {
    let bare = call
        .split([',', '\n'])
        .map(|argument| argument.trim().trim_start_matches('&'));
    let last_part = bare
        .filter(|argument| {
            argument
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '.')
        })
        .filter_map(|argument| argument.rsplit('.').next());
    let in_message = call
        .split('{')
        .skip(1)
        .filter_map(|part| part.split(['}', ':']).next());
    let first_letters = call
        .split([',', '\n'])
        .filter(|argument| argument.contains("collect::<String>"))
        .filter_map(|argument| argument.trim().split('.').next());
    last_part
        .chain(in_message)
        .chain(first_letters)
        .filter(|name| TYPED.contains(name))
        .collect()
}

/// Mutation: one of the letters put back into a line of the log, on any system.
#[test]
fn no_shell_writes_typed_letters_into_the_log() {
    for (file, source) in SHELLS.into_iter().chain(PRINTERS) {
        let calls = log_calls(source);
        for call in calls {
            assert_eq!(typed_values(call), Vec::<&str>::new(), "{file} logs what is typed: log the number of letters instead\n{call}");
        }
    }
}

/// The reader above finds a letter in each form that a call can have, so that the test before it is not green by finding nothing.
///
/// Mutation: only arguments, or only braces, read.
#[test]
fn the_reader_finds_a_typed_value_in_every_form() {
    let source = r#"
        log_debug!(LogCategory::Input, "a ) in the message {}", window.ime_composition);
        crate::log_trace!(
            LogCategory::Input,
            "two \" of them {} {:?}",
            key_code,
            &text
        );
        log_info!(LogCategory::Input, "in the message {text:?}");
        log_info!(LogCategory::Input, "only how many {}", text.chars().count());
        eprintln!("the first of them {}", text.chars().take(20).collect::<String>());
    "#;
    let found: Vec<Vec<&str>> = log_calls(source).into_iter().map(typed_values).collect();
    assert_eq!(
        found,
        [
            vec!["key_code", "text"],
            vec!["ime_composition"],
            vec!["text"],
            vec![],
            vec!["text"]
        ],
        "by macro: trace, debug, info, info, eprintln"
    );
    let shells_with_calls = SHELLS
        .iter()
        .filter(|(_, source)| !log_calls(source).is_empty())
        .count();
    assert!(
        shells_with_calls >= 6,
        "{shells_with_calls} shells with log calls: were the macros renamed?"
    );
}
