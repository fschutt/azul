//! Gate: the words of the apps are short, and say only what a thing does (the rules: `src/copy.rs`).
//!
//! The owner's rule of 2026-12-19: short wording, short buttons, no subtitle text. An agent that
//! writes a screen adds a line under every title, a "New" to every button and a full stop to every
//! label; a person then takes them out again. This gate reads every catalog of the apps
//! (`{apps,libs,examples}/*/resources/en.ftl` and `de.ftl`) with [`azul_srcgate::copy`] and fails
//! on:
//!
//! - a filler phrase: "Create New ...", "Add a new ...", "until you sign out", "simply",
//!   "easily", "Welcome to", "Please", and their German forms ("Neues Konto erstellen",
//!   "einfach", "bitte", "Willkommen bei");
//! - a full stop at the end of a label: a key whose last part is `title`, `label`, `button`,
//!   `tab`, `placeholder`, `heading`, `menu`, `tip` or `tooltip`;
//! - a full stop after at most three English words ("Not found."), which is a label too;
//! - a button's text of more than 24 characters in English or 36 in German, for every key the
//!   app's code hands to a button (`Button::create(label("key"))`, `primary(app, "key", ..)`);
//! - one more key that names a line under a title or a button (`-note`, `-lead`, `-intro`,
//!   `-subtitle`, `-hint`, `-help`, `-tagline`, `-explain`, `-blurb`, `-desc`, `-description`)
//!   than [`EXPLAINERS`] counts for the catalog. The count only goes down: take a line out and
//!   lower the number.
//!
//! What it cannot know stands in `copy_allow.txt` with its reason, one line each: a sentence
//! whose key ends in `-title`, the stop of an abbreviation, a short sentence among sentences. A
//! line that no finding uses fails the gate, so the list cannot go stale.
//!
//! The rules' own cases are in `src/copy_test.rs`; the cases of the list are here.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use azul_srcgate::copy::{self, Lang};
use azul_srcgate::workspace;

/// The message of every failure.
const RULE: &str =
    "the words of the apps are short and say only what a thing does; see the rules in libs/srcgate/src/copy.rs";

/// The allow-list: `file | key | rule | reason`, one per line, `#` for a comment.
const ALLOW: &str = include_str!("copy_allow.txt");

/// Every catalog, and how many of its keys name a line under a title or a button. The count only
/// goes down.
static EXPLAINERS: &[(&str, usize)] = &[
    ("apps/azctl", 40),
    ("apps/calculator", 3),
    ("apps/calendar", 0),
    ("apps/chat", 6),
    ("apps/clock", 2),
    ("apps/code", 4),
    ("apps/companion", 5),
    ("apps/contacts", 2),
    ("apps/dashboard", 0),
    ("apps/drive", 15),
    ("apps/erp", 3),
    ("apps/mail", 26),
    ("apps/maps", 1),
    ("apps/meet", 10),
    ("apps/monitor", 2),
    ("apps/music", 2),
    ("apps/news", 3),
    ("apps/notes", 5),
    ("apps/paint", 1),
    ("apps/password-manager", 17),
    ("apps/pdf", 1),
    ("apps/photo", 2),
    ("apps/player", 10),
    ("apps/reader", 1),
    ("apps/review", 11),
    ("apps/setup", 10),
    ("apps/sheets", 0),
    ("apps/show", 2),
    ("apps/tasks", 2),
    ("apps/term", 1),
    ("apps/videocut", 3),
    ("apps/workspace", 101),
    ("apps/writer", 1),
    ("examples/azul-widgets", 1),
    ("libs/appkit", 9),
    ("libs/dav-ui", 0),
    ("libs/forge-ui", 18),
    ("libs/importer", 0),
    ("libs/room-core", 0),
];

/// One finding in the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Hit {
    /// The catalog's file, relative to the workspace.
    file: String,
    key: String,
    /// The line of the key (from 1).
    line: usize,
    rule: &'static str,
    detail: String,
}

/// One line of the allow-list.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Allowed {
    file: String,
    key: String,
    rule: String,
    why: String,
}

/// What was read, so that a gate that read nothing does not pass.
#[derive(Debug, Default)]
struct Read {
    catalogs: usize,
    entries: usize,
    /// The keys of the catalogs that the code hands to a button.
    buttons: usize,
}

/// The directories with a catalog (`resources/en.ftl`), relative to `base`, in a stable order.
fn catalogs(base: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for root in ["apps", "libs", "examples"] {
        let dir = base.join(root);
        let dirs = fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
        for d in dirs.flatten() {
            let rel = format!("{root}/{}", d.file_name().to_string_lossy());
            if base.join(&rel).join("resources/en.ftl").is_file() {
                out.push(rel);
            }
        }
    }
    out.sort();
    out
}

/// The text of every shipped `.rs` file under `dir`: a `tests` directory and a `_test.rs` or
/// `_tests.rs` file are not read.
fn sources(dir: &Path, out: &mut Vec<String>) {
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    for f in read.flatten() {
        let path = f.path();
        let name = f.file_name().to_string_lossy().to_string();
        if path.is_dir() {
            if name != "tests" {
                sources(&path, out);
            }
        } else if name.ends_with(".rs")
            && !name.ends_with("_test.rs")
            && !name.ends_with("_tests.rs")
        {
            out.push(
                fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())),
            );
        }
    }
}

/// The keys that the code of the catalog's crate hands to a button.
fn buttons(base: &Path, catalog: &str) -> BTreeSet<String> {
    let mut texts = Vec::new();
    sources(&base.join(catalog).join("src"), &mut texts);
    texts.iter().flat_map(|t| copy::button_keys(t)).collect()
}

/// Every finding of the rules in the catalogs under `base`, and what was read for it.
fn tree(base: &Path) -> (Vec<Hit>, Read) {
    let mut hits = Vec::new();
    let mut read = Read::default();
    for catalog in catalogs(base) {
        let keys = buttons(base, &catalog);
        read.catalogs += 1;
        for (lang, name) in [(Lang::En, "en"), (Lang::De, "de")] {
            let file = format!("{catalog}/resources/{name}.ftl");
            let text =
                fs::read_to_string(base.join(&file)).unwrap_or_else(|e| panic!("{file}: {e}"));
            let entries = copy::entries(&text);
            if lang == Lang::En {
                read.entries += entries.len();
                read.buttons += entries.iter().filter(|e| keys.contains(&e.key)).count();
            }
            for f in copy::check(&entries, lang, &keys) {
                hits.push(Hit {
                    file: file.clone(),
                    key: f.key,
                    line: f.line,
                    rule: f.rule,
                    detail: f.detail,
                });
            }
        }
    }
    (hits, read)
}

/// The allow-list as lines of `file | key | rule | reason`.
fn parse_allow(text: &str) -> Result<Vec<Allowed>, String> {
    let mut out = Vec::new();
    for (i, l) in text.lines().enumerate() {
        let t = l.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = t.splitn(4, '|').map(str::trim).collect();
        if parts.len() != 4 || parts.iter().any(|p| p.is_empty()) {
            return Err(format!(
                "allow-list line {}: want `file | key | rule | reason`, all four filled: {t}",
                i + 1
            ));
        }
        if !copy::RULES.contains(&parts[2]) {
            return Err(format!(
                "allow-list line {}: \"{}\" is no rule ({})",
                i + 1,
                parts[2],
                copy::RULES.join(", ")
            ));
        }
        out.push(Allowed {
            file: parts[0].to_string(),
            key: parts[1].to_string(),
            rule: parts[2].to_string(),
            why: parts[3].to_string(),
        });
    }
    Ok(out)
}

/// What is wrong: each hit no allow-list line takes, each line that takes no hit or has no reason.
fn judge(hits: &[Hit], allow: &[Allowed]) -> Vec<String> {
    let mut wrong = Vec::new();
    let mut used = vec![false; allow.len()];
    for h in hits {
        let taken = allow
            .iter()
            .position(|a| a.file == h.file && a.key == h.key && a.rule == h.rule);
        match taken {
            Some(i) => used[i] = true,
            None => wrong.push(format!(
                "{} {} (line {}): {} [{}]",
                h.file, h.key, h.line, h.detail, h.rule
            )),
        }
    }
    for (i, a) in allow.iter().enumerate() {
        if !used[i] {
            wrong.push(format!(
                "unused allow-list line: {} | {} | {} (no such finding any more: delete it)",
                a.file, a.key, a.rule
            ));
        }
        if a.why.chars().count() < 8 {
            wrong.push(format!(
                "allow-list line {} | {} has no reason",
                a.file, a.key
            ));
        }
    }
    wrong
}

/// What is wrong with the counts of the lines under titles and buttons: `counted` is what the
/// catalogs hold, `known` what the gate says they hold.
fn judge_explainers(counted: &[(String, usize)], known: &[(&str, usize)]) -> Vec<String> {
    let mut wrong = Vec::new();
    for (catalog, n) in counted {
        match known.iter().find(|(name, _)| name == catalog) {
            None => wrong.push(format!(
                "{catalog} is a new catalog: add (\"{catalog}\", {n}) to EXPLAINERS, {n} being its keys that name a \
                 line under a title or a button (0 is best)"
            )),
            Some((_, max)) if n > max => wrong.push(format!(
                "{catalog} holds {n} keys that name a line under a title or a button, {max} are counted: say it in \
                 the label, or leave it out"
            )),
            Some((_, max)) if n < max => wrong.push(format!(
                "{catalog} holds {n} keys that name a line under a title or a button, {max} are counted: lower its \
                 number in EXPLAINERS to {n}"
            )),
            Some(_) => {}
        }
    }
    for (name, _) in known {
        if !counted.iter().any(|(catalog, _)| catalog == name) {
            wrong.push(format!(
                "{name} is in EXPLAINERS and has no resources/en.ftl: take it out"
            ));
        }
    }
    wrong
}

/// The gate over the tree.
#[test]
fn no_catalog_of_the_apps_says_filler_or_ends_a_label_in_a_full_stop() {
    let base = workspace();
    let allow = parse_allow(ALLOW).unwrap_or_else(|e| panic!("{e}"));
    let (hits, read) = tree(&base);
    let wrong = judge(&hits, &allow);
    assert!(wrong.is_empty(), "{RULE}\n{}", wrong.join("\n"));
    // a gate that read nothing would pass
    assert!(read.catalogs >= 30, "{read:?}");
    assert!(read.entries > 10_000, "{read:?}");
    assert!(read.buttons > 300, "{read:?}");
}

/// The lines under titles and buttons are counted per catalog, and the count only goes down.
#[test]
fn the_lines_under_titles_and_buttons_only_get_fewer() {
    let base = workspace();
    let mut counted = Vec::new();
    for catalog in catalogs(&base) {
        let file = format!("{catalog}/resources/en.ftl");
        let text = fs::read_to_string(base.join(&file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        counted.push((catalog, copy::explainers(&copy::entries(&text))));
    }
    let wrong = judge_explainers(&counted, EXPLAINERS);
    assert!(wrong.is_empty(), "{RULE}\n{}", wrong.join("\n"));
}

/// A hit, as the tree would give it.
fn hit(file: &str, key: &str, rule: &'static str) -> Hit {
    Hit {
        file: file.to_string(),
        key: key.to_string(),
        line: 7,
        rule,
        detail: "found".to_string(),
    }
}

#[test]
fn an_allowance_takes_its_finding_and_goes_stale() {
    let allow = parse_allow(
        "# a comment\n\napps/a/resources/en.ftl | aza-x-title | label-stop | a sentence, the key names what is missing\n",
    )
    .unwrap();
    assert_eq!(allow.len(), 1);
    let taken = [hit(
        "apps/a/resources/en.ftl",
        "aza-x-title",
        copy::LABEL_STOP,
    )];
    assert!(judge(&taken, &allow).is_empty());
    // the same key in the other language, or under another rule, is its own finding
    let other = [
        hit("apps/a/resources/en.ftl", "aza-x-title", copy::LABEL_STOP),
        hit("apps/a/resources/de.ftl", "aza-x-title", copy::LABEL_STOP),
        hit("apps/a/resources/en.ftl", "aza-x-title", copy::PHRASE),
    ];
    let wrong = judge(&other, &allow);
    assert_eq!(wrong.len(), 2, "{wrong:?}");
    assert!(
        wrong[0].starts_with("apps/a/resources/de.ftl aza-x-title (line 7): found [label-stop]"),
        "{wrong:?}"
    );
    // a line nothing uses
    let stale = judge(&[], &allow);
    assert_eq!(stale.len(), 1);
    assert!(stale[0].starts_with("unused allow-list line"), "{stale:?}");
}

#[test]
fn an_allow_list_line_names_a_rule_and_gives_a_reason() {
    assert!(parse_allow("apps/a/resources/en.ftl | aza-x | label-stop").is_err());
    assert!(parse_allow("apps/a/resources/en.ftl | aza-x | label-stop | ").is_err());
    assert!(
        parse_allow("apps/a/resources/en.ftl | aza-x | too-long | it is the name of a thing")
            .is_err()
    );
    // a reason may hold a `|`
    let allow =
        parse_allow("apps/a/resources/en.ftl | aza-x | phrase | the name of a button: Add | New")
            .unwrap();
    assert_eq!(allow[0].why, "the name of a button: Add | New");
    let short = parse_allow("apps/a/resources/en.ftl | aza-x | phrase | ok").unwrap();
    let wrong = judge(
        &[hit("apps/a/resources/en.ftl", "aza-x", copy::PHRASE)],
        &short,
    );
    assert_eq!(wrong.len(), 1);
    assert!(wrong[0].ends_with("has no reason"), "{wrong:?}");
}

#[test]
fn one_line_more_and_one_line_fewer_are_both_seen() {
    let known = [("apps/a", 2), ("apps/b", 0)];
    let same = [("apps/a".to_string(), 2), ("apps/b".to_string(), 0)];
    assert!(judge_explainers(&same, &known).is_empty());
    let more = [("apps/a".to_string(), 3), ("apps/b".to_string(), 0)];
    assert!(judge_explainers(&more, &known)[0].contains("say it in the label, or leave it out"));
    let fewer = [("apps/a".to_string(), 1), ("apps/b".to_string(), 0)];
    assert!(judge_explainers(&fewer, &known)[0].contains("lower its number in EXPLAINERS to 1"));
    let new = [
        ("apps/a".to_string(), 2),
        ("apps/b".to_string(), 0),
        ("apps/c".to_string(), 4),
    ];
    assert!(judge_explainers(&new, &known)[0].contains("add (\"apps/c\", 4) to EXPLAINERS"));
    let gone = [("apps/a".to_string(), 2)];
    assert!(judge_explainers(&gone, &known)[0]
        .contains("apps/b is in EXPLAINERS and has no resources/en.ftl"));
}
