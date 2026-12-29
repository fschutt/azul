//! Gate: the words a screen shows are keys of the app's resources, not English in the code.
//!
//! The 36 apps say their words through Fluent keys (`t("azmail-send")`, `label("azmail-send")`), so that the
//! system's language decides what a button, a tip or a name for a screen reader says. An accessible name, a tip, a
//! button's text, a span's text, a placeholder, a menu entry, the name of a tab or a sidebar section, a label or a
//! title that is written as English words in the code is said in English in every language. This gate finds those
//! calls with a string literal of English words as the first argument, in the shipped code of every app that has
//! resources.
//!
//! What is not English words is not found: a key (`app-what-name`), a text with a `/` (a URL, a path, a folder:
//! placeholders such as `https://` and `Documents/`), a text without a lowercase letter (a code such as
//! `XXXXX-XXXXX`), and the name of a product (one word that begins with `Az`). Words that have to stay English stand
//! in the budget with their reason: the sample content of the example frame of azlin-appkit, and the widget showcase,
//! an English page for developers whose demonstrated widgets (field names, button texts, sample content) are the
//! demo. The page chrome of the showcase (`lib.rs` and the sections that use its `Words`) is said in the language of
//! the system.
//!
//! A new English literal in one of these calls fails the gate: make it a key of the app's resources (en and de), or,
//! when it is sample content, say so in the budget. The count only goes down.
//!
//! Test code is not read (`#[cfg(test)]` items and `#[test]` functions are blanked).

use azul_srcgate::{Allow, Budget, Gate, Located, Orphans, Root, Rule, Tok};

/// The shipped code of the app `$name`, which has resources.
macro_rules! app {
    ($name:literal) => {
        Root {
            dir: concat!($name, "/src"),
            min_files: 1,
        }
    };
}

/// Every app that has resources (`resources/en.ftl`).
const ROOTS: &[Root] = &[
    app!("libs/appkit"),
    app!("apps/calculator"),
    app!("apps/calendar"),
    app!("apps/chat"),
    app!("apps/clock"),
    app!("apps/code"),
    app!("apps/companion"),
    app!("apps/contacts"),
    app!("apps/dashboard"),
    app!("apps/drive"),
    app!("apps/erp"),
    app!("libs/forge-ui"),
    app!("apps/mail"),
    app!("apps/maps"),
    app!("apps/meet"),
    app!("apps/monitor"),
    app!("apps/music"),
    app!("apps/news"),
    app!("apps/notes"),
    app!("apps/paint"),
    app!("apps/password-manager"),
    app!("apps/pdf"),
    app!("apps/photo"),
    app!("apps/player"),
    app!("apps/reader"),
    app!("apps/review"),
    app!("libs/room-core"),
    app!("apps/setup"),
    app!("apps/sheets"),
    app!("apps/show"),
    app!("apps/tasks"),
    app!("apps/term"),
    app!("apps/videocut"),
    app!("apps/widgets"),
    app!("apps/workspace"),
    app!("apps/writer"),
];

/// Why the example frame of azlin-appkit keeps English words.
const FRAME: &str = "the example frame of a small mail client that the apps copy from: its folders, tabs and quick actions are sample content";
/// Why the widget showcase keeps English words in its sections.
const SHOWCASE: &str = "the widget showcase is an English page for developers: the words of its demonstrated widgets (field names, button texts, sample content) are the demo";

/// Where English words stand in these calls, and why.
const BUDGET: &[Allow] = &[
    Allow::exactly("libs/appkit/src/frame.rs", "label", 1, FRAME),
    Allow::exactly("libs/appkit/src/frame.rs", "sidebar text", 4, FRAME),
    Allow::exactly("libs/appkit/src/frame.rs", "title", 1, FRAME),
    Allow::exactly("apps/widgets/src/blocks.rs", "accessibility name", 5, SHOWCASE),
    Allow::exactly("apps/widgets/src/blocks.rs", "button text", 3, SHOWCASE),
    Allow::exactly("apps/widgets/src/dialogs.rs", "accessibility name", 2, SHOWCASE),
    Allow::exactly("apps/widgets/src/display_settings.rs", "accessibility name", 1, SHOWCASE),
    Allow::exactly("apps/widgets/src/display_settings.rs", "button text", 1, SHOWCASE),
    Allow::exactly("apps/widgets/src/display_settings.rs", "span text", 10, SHOWCASE),
    Allow::exactly("apps/widgets/src/forms.rs", "accessibility name", 22, SHOWCASE),
    Allow::exactly("apps/widgets/src/forms.rs", "button text", 1, SHOWCASE),
    Allow::exactly("apps/widgets/src/forms.rs", "placeholder", 6, SHOWCASE),
    Allow::exactly("apps/widgets/src/forms.rs", "span text", 1, SHOWCASE),
    Allow::exactly("apps/widgets/src/icon_grids.rs", "accessibility name", 2, SHOWCASE),
    Allow::exactly("apps/widgets/src/lib.rs", "button text", 1, SHOWCASE),
    Allow::exactly("apps/widgets/src/lib.rs", "span text", 3, SHOWCASE),
    Allow::exactly("apps/widgets/src/mail.rs", "accessibility name", 1, SHOWCASE),
    Allow::exactly("apps/widgets/src/mail.rs", "label", 1, SHOWCASE),
    Allow::exactly("apps/widgets/src/materials.rs", "accessibility name", 1, SHOWCASE),
    Allow::exactly("apps/widgets/src/notifications.rs", "button text", 2, SHOWCASE),
    Allow::exactly("apps/widgets/src/sidebar.rs", "button text", 3, SHOWCASE),
    Allow::exactly("apps/widgets/src/sidebar.rs", "label", 1, SHOWCASE),
    Allow::exactly("apps/widgets/src/sidebar.rs", "placeholder", 1, SHOWCASE),
    Allow::exactly("apps/widgets/src/sidebar.rs", "sidebar text", 10, SHOWCASE),
    Allow::exactly("apps/widgets/src/video.rs", "accessibility name", 1, SHOWCASE),
];

/// How a call is written.
#[derive(Clone, Copy)]
enum Call {
    /// `.name(..)`.
    Method(&'static str),
    /// `Type::name(..)`.
    Path(&'static str, &'static str),
}

/// Whether `text` is a key of the resources: lowercase words and digits joined by dashes (`azmail-send`).
fn is_key(text: &str) -> bool {
    let part = |p: &str| !p.is_empty() && p.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    let mut parts = text.split('-');
    let first = parts.next().unwrap_or("");
    let rest: Vec<&str> = parts.collect();
    first.starts_with(|c: char| c.is_ascii_lowercase()) && part(first) && !rest.is_empty() && rest.iter().all(|p| part(p))
}

/// The lengths of the runs of ASCII letters in `text`.
fn letter_runs(text: &str) -> Vec<usize> {
    text.split(|c: char| !c.is_ascii_alphabetic()).map(str::len).filter(|n| *n > 0).collect()
}

/// Whether `text` is an address without a slash: a scheme, a colon and the name of a host, as in `mailto:anna@example.com`.
fn is_address(text: &str) -> bool {
    let is_scheme = |scheme: &str| scheme.len() >= 2 && scheme.bytes().all(|b| b.is_ascii_lowercase() || b == b'-');
    text.split_once(':').is_some_and(|(scheme, rest)| is_scheme(scheme) && rest.contains('.') && !text.contains(char::is_whitespace))
}

/// Whether `text` is English words a screen would show: not a key, not a URL or a path, not a code, not a product's
/// name. A text with `{name}` arguments needs words of its own around them.
fn says_english(text: &str) -> bool {
    if is_key(text) || is_address(text) || text.contains('/') || !text.chars().any(|c| c.is_ascii_lowercase()) {
        return false;
    }
    if !text.contains(' ') && (text.starts_with("Az") || text.starts_with("AZ")) {
        return false;
    }
    if text.contains('{') {
        let mut outside = String::new();
        let mut depth = 0usize;
        for c in text.chars() {
            match c {
                '{' => depth += 1,
                '}' => depth = depth.saturating_sub(1),
                _ if depth == 0 => outside.push(c),
                _ => {}
            }
        }
        let runs = letter_runs(&outside);
        return runs.iter().any(|n| *n >= 4) && runs.len() >= 2;
    }
    letter_runs(text).iter().any(|n| *n >= 3)
}

/// The string literal that opens the arguments of the call whose `(` is `t[open]`: right after it, or after a
/// `&`, `format!(`, `String::from(` or `AzString::from(` (the shapes in which a literal is handed to a text).
fn first_literal(t: &[Located], open: usize) -> Option<&str> {
    for x in t.iter().skip(open + 1).take(10) {
        match &x.tok {
            Tok::Str(s) => return Some(s),
            Tok::Punct('&' | '(' | '!' | ':') => {}
            Tok::Ident(name) if matches!(name.as_str(), "format" | "String" | "AzString" | "from") => {}
            _ => return None,
        }
    }
    None
}

/// The lines of the calls `call` whose first argument is English words.
fn english_in(call: Call) -> impl Fn(&[Located]) -> Vec<usize> {
    move |t| {
        let name = match call {
            Call::Method(name) | Call::Path(_, name) => name,
        };
        let mut found = Vec::new();
        for (i, x) in t.iter().enumerate() {
            if !x.tok.is_ident(name) || !t.get(i + 1).is_some_and(|n| n.tok.is_punct('(')) {
                continue;
            }
            let written = match call {
                Call::Method(_) => i > 0 && t[i - 1].tok.is_punct('.'),
                Call::Path(ty, _) => {
                    i >= 3 && t[i - 1].tok.is_punct(':') && t[i - 2].tok.is_punct(':') && t[i - 3].tok.is_ident(ty)
                }
            };
            if written && first_literal(t, i + 1).is_some_and(says_english) {
                found.push(x.line);
            }
        }
        found
    }
}

/// One rule: the calls `calls` (the same words, other forms), with a planted and a clean case each.
fn rule(name: &str, calls: &[Call], planted: &[&str], clean: &[&str]) -> Rule {
    let calls = calls.to_vec();
    Rule::new(
        name,
        move |t| {
            let mut found: Vec<usize> = calls.iter().flat_map(|c| english_in(*c)(t)).collect();
            found.sort_unstable();
            found
        },
        planted,
        clean,
    )
}

fn rules() -> Vec<Rule> {
    vec![
        rule(
            "accessibility name",
            &[Call::Method("with_accessibility_name")],
            &[
                r#"b.with_accessibility_name("Close the window");"#,
                r#"b.with_accessibility_name(format!("Open the file {name}"));"#,
            ],
            &[
                r#"b.with_accessibility_name(label("azapp-close"));"#,
                r#"b.with_accessibility_name("azapp-close");"#,
                r#"b.with_accessibility_name(name);"#,
            ],
        ),
        rule(
            "tooltip",
            &[Call::Method("with_tooltip")],
            &[r#"b.with_tooltip("Copy to the clipboard");"#, r#"b.with_tooltip(String::from("Copy the text"));"#],
            &[r#"b.with_tooltip(t("azapp-copy"));"#, r#"b.with_tooltip("azapp-copy");"#],
        ),
        rule(
            "placeholder",
            &[Call::Method("with_placeholder")],
            &[r#"b.with_placeholder("Type a name");"#],
            &[
                r#"b.with_placeholder("https://");"#,
                r#"b.with_placeholder("XXXXX-XXXXX-XXXXX");"#,
                r#"b.with_placeholder(t("azapp-name"));"#,
            ],
        ),
        rule(
            "label",
            &[Call::Method("with_label")],
            &[r#"b.with_label("Mailboxes");"#],
            &[r#"b.with_label(label("azapp-mailboxes"));"#],
        ),
        rule(
            "title",
            &[Call::Method("with_title")],
            &[r#"b.with_title("Message");"#],
            &[r#"b.with_title("AzMail");"#, r#"b.with_title(t("azapp-message"));"#],
        ),
        rule(
            "span text",
            &[Call::Path("Dom", "create_span_with_text")],
            &[
                r#"Dom::create_span_with_text("No files yet");"#,
                r#"Dom::create_span_with_text(&format!("{count} files in {folder}"));"#,
            ],
            &[r#"Dom::create_span_with_text(label("azapp-no-files"));"#, r#"Dom::create_span_with_text("AZLIN");"#],
        ),
        rule(
            "button text",
            &[Call::Path("Button", "create"), Call::Path("Button", "with_type")],
            &[r#"Button::create("Send");"#, r#"Button::with_type("Delete", ButtonType::Danger);"#],
            &[
                r#"Button::create(label("azapp-send"));"#,
                r#"Button::with_type(w.say("dialog-delete-open"), ButtonType::Danger);"#,
            ],
        ),
        rule(
            "menu item",
            &[Call::Path("MenuItem", "create"), Call::Path("MenuItem", "string")],
            &[r#"MenuItem::create("Open file");"#],
            &[r#"MenuItem::create(label("azapp-open"));"#],
        ),
        rule(
            "tab name",
            &[Call::Path("Tab", "create")],
            &[r#"Tab::create("Home");"#],
            &[r#"Tab::create(label("azapp-home"));"#],
        ),
        rule(
            "sidebar text",
            &[Call::Path("SidebarSection", "create"), Call::Path("SidebarQuickAction", "create")],
            &[r#"SidebarSection::create("Favorites");"#, r#"SidebarQuickAction::create("Bold", "format_bold");"#],
            &[r#"SidebarSection::create(label("azapp-favorites"));"#],
        ),
    ]
}

fn gate() -> Gate<'static> {
    Gate {
        name: "no English words in the accessible names, tips, buttons, spans, placeholders, menus, tabs, labels and titles of the apps",
        roots: ROOTS,
        rules: rules(),
        budget: Budget(BUDGET),
        // the apps are read through their targets; a file a build does not compile is not shipped code
        orphans: Orphans::Ignore,
    }
}

#[test]
fn no_app_says_english_words_in_the_calls_that_name_a_screen_element() {
    let found = gate().run();
    assert!(!found.is_empty(), "the budget holds the sample content: a gate that finds nothing reads nothing");
}

/// What the judgement of the words is: a key, a URL, a code and a product's name are not English words.
#[test]
fn a_key_a_url_a_code_and_a_name_are_no_english_words() {
    for not_words in ["azmail-send", "https://", "Documents/", "/path/to/tasks.ics", "XXXXX-XXXXX", "AzMail", "AZLIN", "{name}", "{a}{b}"] {
        assert!(!says_english(not_words), "{not_words}");
    }
    // the example that a field shows for the link of a provider in AzDrive
    for address in ["azlin-operator:token.example.com#…", "mailto:anna@example.com"] {
        assert!(!says_english(address), "{address}");
    }
    for words in ["Send", "Note: see below.", "note:example", "Close the window", "No files yet", "Open the file {name}", "{count} files in {folder}", "Bold", "Favorites"] {
        assert!(says_english(words), "{words}");
    }
}

/// A gate that read nothing would pass: the roots hold the shipped files of the apps, and the showcase's budget
/// stands where the words are.
#[test]
fn the_gate_reads_the_shipped_files_of_the_apps() {
    let read = azul_srcgate::files(&azul_srcgate::workspace(), ROOTS, Orphans::Ignore).unwrap();
    let rels: Vec<&str> = read.iter().map(|f| f.rel.as_str()).collect();
    for shipped in [
        "apps/widgets/src/lib.rs",
        "apps/mail/src/lib.rs",
        "apps/drive/src/lib.rs",
        "libs/appkit/src/frame.rs",
    ] {
        assert!(rels.contains(&shipped), "{shipped} is not read: {} files", rels.len());
    }
    assert!(read.len() > 1000, "{} files", read.len());
    assert!(!rels.iter().any(|r| r.ends_with("_test.rs") || r.ends_with("_tests.rs")), "a test file is read");
}
