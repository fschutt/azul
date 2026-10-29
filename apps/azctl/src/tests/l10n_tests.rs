//! AzCtl's words in azul's localization: every key its source names is in resources/en.ftl and
//! resources/de.ftl and both parse; the engine gets them with appkit's; a language switch
//! changes a label; money and counts follow the language. No window.

use std::path::Path;

use azul_appkit::{
    l10n::{keep, set_locale, t},
    l10n_check::check,
};

use crate::l10n::{count, money, sources, DE, EN};

#[test]
fn every_key_of_azctls_source_is_in_english_and_german_and_both_parse() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let problems = check(&dir, &["azctl"], EN, DE);
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn the_engine_gets_azctls_words_and_appkits_in_english_and_german() {
    let sources = sources();
    let tags: Vec<&str> = sources.iter().map(|(tag, _)| tag.as_str()).collect();
    assert_eq!(tags, vec!["en", "de"]);
    for (tag, source) in &sources {
        for key in ["kit-general-language", "azctl-page-overview"] {
            assert!(source.contains(&format!("{key} = ")), "{tag} lacks {key}");
        }
    }
}

#[test]
fn switching_the_language_changes_a_label_and_how_money_is_written() {
    keep(&sources());
    set_locale("en-US");
    assert_eq!(t("azctl-page-overview"), "Overview");
    assert_eq!(money(499, "EUR"), "EUR 4.99");
    assert_eq!(money(-50, "EUR"), "-EUR 0.50");
    assert_eq!(count(1_234_567), "1,234,567");
    set_locale("de-DE");
    assert_eq!(t("azctl-page-overview"), "Übersicht");
    assert_eq!(money(499, "EUR"), "4,99 EUR");
    assert_eq!(count(1_234_567), "1.234.567");
    set_locale("en-US");
}

/// AzCtl's own words never tell the operator to type an azctl command, use a terminal or pass a
/// switch: every action is a button or a form.
#[test]
fn no_word_of_azctl_tells_the_operator_to_type_a_command() {
    // azctl's commands, as they would follow its name in a terminal
    const COMMANDS: &[&str] = &[
        "alert", "alerts", "authority", "backup", "block", "build", "cert", "check", "config",
        "dev", "disk", "dns", "drives", "finance", "firewall", "image", "init", "logs", "map",
        "net", "node", "offsite", "overflow", "payments", "prices", "providers", "release",
        "repair", "reports", "rollout", "schema", "scrub", "secrets", "selftest", "server",
        "speed", "status", "test", "trial", "vswitch",
    ];
    for (lang, source) in [("en", EN), ("de", DE)] {
        for line in source.lines().filter(|l| l.starts_with("azctl-")) {
            let Some((id, words)) = line.split_once(" = ") else { continue };
            for c in COMMANDS {
                assert!(!words.contains(&format!("azctl {c} ")), "{lang} {id}: {words}");
            }
            for needle in ["in a terminal", "im Terminal", "--yes", "--azctl", "AZCTL_BIN", "`azctl"] {
                assert!(!words.contains(needle), "{lang} {id}: {words}");
            }
        }
    }
}

/// Fluent keeps the first of two messages with one id and the window shows the wrong words
/// (a disks card titled like a cost field). The ids of a resource are unique.
#[test]
fn no_message_id_is_defined_twice_in_a_resource() {
    for (lang, source) in [("en", EN), ("de", DE)] {
        let mut seen = std::collections::BTreeSet::new();
        let twice: Vec<&str> = source
            .lines()
            .filter_map(|line| {
                let (id, _) = line.split_once(" = ")?;
                let id = id.trim();
                (id.starts_with("azctl-") && !seen.insert(id)).then_some(id)
            })
            .collect();
        assert!(twice.is_empty(), "{lang}: {twice:?}");
    }
}

/// No word of AzCtl, and no help page, names a command-line switch, a tool's command, an
/// internal decision or document, or a configuration file: the operator acts through buttons
/// and Settings, and reads plain words.
#[test]
fn no_word_names_a_switch_a_tool_command_an_internal_paper_or_a_config_file() {
    const NEEDLES: &[&str] = &[
        // whole commands: "mit Homebrew installiert" names no command
        " --", "lb sync", "wrangler tail", "npx ", "npm install ", "cargo build", "brew install ",
        "apt install ", ".md", "config show", ".toml",
    ];
    let help = [
        include_str!("../../help/en/using.md"),
        include_str!("../../help/en/happen.md"),
        include_str!("../../help/de/using.md"),
        include_str!("../../help/de/happen.md"),
    ];
    let mut texts: Vec<(String, String)> = Vec::new();
    for (lang, source) in [("en", EN), ("de", DE)] {
        for line in source.lines().filter(|l| l.starts_with("azctl-")) {
            if let Some((id, words)) = line.split_once(" = ") {
                texts.push((format!("{lang} {id}"), words.to_string()));
            }
        }
    }
    for (i, page) in help.iter().enumerate() {
        for line in page.lines() {
            texts.push((format!("help {i}"), line.to_string()));
        }
    }
    for (what, words) in &texts {
        for n in NEEDLES {
            assert!(!words.contains(n), "{what} names {n:?}: {words}");
        }
        // a decision's id, `(D36)`
        let decision = words.match_indices("(D").any(|(at, _)| {
            words[at + 2..].chars().next().is_some_and(|c| c.is_ascii_digit())
        });
        assert!(!decision, "{what} names a decision's id: {words}");
    }
}

/// A form's check speaks the window's language: no message the operator reads is an English
/// literal in the code. Only the reads of a document azctl never sends stay as they are.
#[test]
fn no_form_check_answers_in_an_english_literal() {
    const INTERNAL: &[&str] = &[
        "is no return", "is no finance read", "is no file of the books", "is no period",
        "is no prices read",
    ];
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for entry in std::fs::read_dir(&dir).expect("src").flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        let source = std::fs::read_to_string(&path).expect("a source file");
        for (n, line) in source.lines().enumerate() {
            let english = ["Err(\"", "Err(format!(\"", "|| format!(\"", "|_| format!(\"", "form_error(s, Page::"]
                .iter()
                .any(|open| {
                    line.find(open).is_some_and(|at| {
                        let rest = &line[at + open.len()..];
                        let rest = rest.split_once(", \"").map_or(rest, |(_, r)| r);
                        rest.starts_with(|c: char| c.is_ascii_lowercase() || c == '{')
                    })
                });
            let internal = INTERNAL.iter().any(|i| line.contains(i));
            assert!(!english || internal, "{}:{}: {line}", path.display(), n + 1);
        }
    }
}
