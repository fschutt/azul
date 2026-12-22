//! AzCtl's words in azul's localization: every key its source names is in resources/en.ftl and
//! resources/de.ftl and both parse; the engine gets them with appkit's; a language switch
//! changes a label; money and counts follow the language. No window.

use std::path::Path;

use azul_appkit::{
    l10n::{keep, set_locale, t},
    l10n_check::check,
};

use crate::l10n::{count, money, sources, t_args, Arg, DE, EN};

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
    let _words = keep(&sources());
    let _words = set_locale("en-US");
    assert_eq!(t("azctl-page-overview"), "Overview");
    assert_eq!(money(499, "EUR"), "EUR 4.99");
    assert_eq!(money(-50, "EUR"), "-EUR 0.50");
    assert_eq!(count(1_234_567), "1,234,567");
    let _words = set_locale("de-DE");
    assert_eq!(t("azctl-page-overview"), "Übersicht");
    assert_eq!(money(499, "EUR"), "4,99 EUR");
    assert_eq!(count(1_234_567), "1.234.567");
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
        "is no prices read", "is no setup document",
    ];
    // every source file of the window, the folders under src too (A1-14: the scan was the top
    // folder's only); the tests' own files and folders are not looked at
    let mut files = Vec::new();
    let mut todo = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
    while let Some(dir) = todo.pop() {
        for entry in std::fs::read_dir(&dir).expect("src").flatten() {
            let path = entry.path();
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if path.is_dir() {
                if name != "tests" {
                    todo.push(path);
                }
            } else if name.ends_with(".rs") && !name.ends_with("_tests.rs") {
                files.push(path);
            }
        }
    }
    for path in files {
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

/// A1-14: counts had no singular ("1 vouchers are unused", "1 days", "1 tables, 1 rows") and four
/// pieces of text were English literals of the code that reached the German window ("8 of 9",
/// "n1 ring: ...", the secrets-init summary, a row's name). The counts pick their form by the
/// number; the literals are words of the bundles.
#[test]
fn a1_14_a_count_of_one_has_its_singular_and_the_german_window_has_no_english_literal() {
    let _words = keep(&sources());
    let n = |key: &str, n: i64| t_args(key, &[("n", Arg::from(n))]);
    let _words = set_locale("en-US");
    assert_eq!(n("azctl-finance-days", 1), "1 day");
    assert_eq!(n("azctl-finance-days", 3), "3 days");
    assert_eq!(n("azctl-golive-vouchers-status-left", 1), "1 voucher is unused.");
    assert_eq!(n("azctl-golive-vouchers-status-left", 4), "4 vouchers are unused.");
    assert_eq!(n("azctl-logs-boot-lines", 1), "1 line");
    assert_eq!(n("azctl-golive-backups-count-tables", 1), "1 table");
    assert_eq!(n("azctl-golive-backups-count-rows", 2), "2 rows");
    let groups = |n: i64, shown: &str| {
        t_args("azctl-health-groups-waiting", &[("n", Arg::from(n)), ("shown", Arg::from(shown))])
    };
    assert_eq!(groups(1, "1"), "1 group");
    assert_eq!(groups(16_381, "16,381"), "16,381 groups");
    let nodes = |up: i64, total: i64| t_args("azctl-light-running", &[("up", Arg::from(up)), ("total", Arg::from(total))]);
    assert_eq!(nodes(1, 1), "Running, 1 of 1 node");
    assert_eq!(nodes(3, 3), "Running, 3 of 3 nodes");
    let reported = |disks: i64| {
        t_args("azctl-servers-reported", &[("name", Arg::from("s1")), ("n", Arg::from(disks))])
    };
    assert_eq!(reported(1), "s1 reported: 1 disk found");
    assert_eq!(reported(4), "s1 reported: 4 disks found");
    assert_eq!(crate::view::of_words(8, 9), "8 of 9");
    let _words = set_locale("de-DE");
    assert_eq!(n("azctl-finance-days", 1), "1 Tag");
    assert_eq!(n("azctl-finance-days", 3), "3 Tage");
    assert_eq!(n("azctl-golive-vouchers-status-left", 1), "1 Gutschein ist unbenutzt.");
    assert_eq!(crate::view::of_words(8, 9), "8 von 9", "no English 'of' in the German window");
    let ring = t_args("azctl-logs-ring-line", &[("node", Arg::from("n1")), ("line", Arg::from("ok"))]);
    assert_eq!(ring, "n1-Ring: ok");
    let summary = t_args(
        "azctl-secrets-init-summary",
        &[("repo", Arg::from("/x")), ("recipient", Arg::from("age1r"))],
    );
    assert_eq!(summary, "Geheimnisspeicher unter /x (Empfänger age1r)");
    assert_eq!(
        t_args("azctl-servers-not-trusted-name", &[("node", Arg::from("s2"))]),
        "s2 nicht vertraut"
    );
}
