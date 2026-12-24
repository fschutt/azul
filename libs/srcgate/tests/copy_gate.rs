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
//!   `-subtitle`, `-sub`, `-hint`, `-help`, `-about`, `-why`, `-tagline`, `-explain`, `-blurb`,
//!   `-desc`, `-description`) than [`KNOWN`] counts for the catalog. The count only goes down:
//!   take a line out, or put it behind the (?) (`-info`), and lower the number;
//! - a text that fits every program ("1 item needs attention", "Something went wrong", "Alles in
//!   Ordnung", "Eine Sache braucht einen Blick"), and a button that names nothing ("Look",
//!   "Ansehen"): the thing itself is said, or nothing;
//! - a state in the Help row of a sidebar, and a Help row too long for it: it would be cut off;
//! - one more button, title or other label with an article ("Add the lines", "Den Server
//!   löschen") than [`KNOWN`] counts for the catalog, English and German together.
//!
//! What it cannot know stands in `copy_allow.txt` with its reason, one line each: a sentence
//! whose key ends in `-title`, the stop of an abbreviation, a short sentence among sentences. A
//! line that no finding uses fails the gate, so the list cannot go stale.
//!
//! The rules' own cases are in `src/copy_test.rs`; the cases of the list are here.

use std::cmp::Ordering;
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

/// Every catalog: its keys that name a line under a title or a button, and its buttons, titles and
/// other labels with an article. Both numbers only go down.
static KNOWN: &[Known] = &[
    known("apps/azctl", 51, 904),
    known("apps/calculator", 3, 0),
    known("apps/calendar", 3, 0),
    known("apps/chat", 6, 0),
    known("apps/clock", 2, 0),
    known("apps/code", 5, 0),
    known("apps/companion", 6, 0),
    known("apps/contacts", 2, 0),
    known("apps/dashboard", 0, 0),
    known("apps/drive", 21, 0),
    known("apps/erp", 5, 0),
    known("apps/mail", 24, 0),
    known("apps/maps", 4, 0),
    known("apps/meet", 7, 0),
    known("apps/monitor", 2, 0),
    known("apps/music", 2, 0),
    known("apps/news", 3, 0),
    known("apps/notes", 3, 0),
    known("apps/paint", 2, 0),
    known("apps/password-manager", 17, 0),
    known("apps/pdf", 1, 0),
    known("apps/photo", 3, 0),
    known("apps/player", 12, 0),
    known("apps/reader", 2, 0),
    known("apps/review", 13, 0),
    known("apps/setup", 11, 0),
    known("apps/sheets", 1, 0),
    known("apps/show", 3, 0),
    known("apps/tasks", 4, 0),
    known("apps/term", 2, 0),
    known("apps/videocut", 4, 0),
    known("apps/widgets", 1, 0),
    known("apps/workspace", 62, 0),
    known("apps/writer", 3, 0),
    known("libs/appkit", 11, 0),
    known("libs/dav-ui", 0, 0),
    known("libs/forge-ui", 36, 0),
    known("libs/importer", 0, 0),
    known("libs/room-core", 0, 0),
    known("libs/together-ui", 0, 0),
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

/// What the gate says a catalog holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Known {
    catalog: &'static str,
    /// Its keys that name a line under a title or a button.
    explainers: usize,
    /// Its buttons, titles and other labels with an article, English and German together.
    articles: usize,
}

const fn known(catalog: &'static str, explainers: usize, articles: usize) -> Known {
    Known {
        catalog,
        explainers,
        articles,
    }
}

/// What a catalog holds.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Counted {
    catalog: String,
    explainers: usize,
    /// The labels with an article: language and key.
    articles: Vec<String>,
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

/// What is wrong with one count of a catalog: `n` is what it holds, `max` what the gate says.
fn judge_count(catalog: &str, n: usize, max: usize, what: &str, instead: &str) -> Option<String> {
    match n.cmp(&max) {
        Ordering::Greater => Some(format!(
            "{catalog} holds {n} {what}, {max} are counted: {instead}"
        )),
        Ordering::Less => Some(format!(
            "{catalog} holds {n} {what}, {max} are counted: lower its number in KNOWN to {n}"
        )),
        Ordering::Equal => None,
    }
}

/// What is wrong with the counts of the lines under titles and of the labels with an article:
/// `counted` is what the catalogs hold, `known` what the gate says they hold.
fn judge_counts(counted: &[Counted], known: &[Known]) -> Vec<String> {
    let mut wrong = Vec::new();
    for c in counted {
        let catalog = c.catalog.as_str();
        let (lines, articles) = (c.explainers, c.articles.len());
        let Some(k) = known.iter().find(|k| k.catalog == catalog) else {
            wrong.push(format!(
                "{catalog} is a new catalog: add known(\"{catalog}\", {lines}, {articles}) to KNOWN, its keys that name \
                 a line under a title or a button and its labels with an article (0 is best)"
            ));
            continue;
        };
        wrong.extend(judge_count(
            catalog,
            lines,
            k.explainers,
            "keys that name a line under a title or a button",
            "say it in the label, put it behind the (?), or leave it out",
        ));
        wrong.extend(judge_count(
            catalog,
            articles,
            k.articles,
            "buttons, titles and other labels with an article",
            &format!(
                "take the article out (\"Add DNS records\", not \"Add the lines\"). All of them: {}",
                c.articles.join(", ")
            ),
        ));
    }
    for k in known {
        if !counted.iter().any(|c| c.catalog == k.catalog) {
            wrong.push(format!(
                "{} is in KNOWN and has no resources/en.ftl: take it out",
                k.catalog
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

/// The lines under titles and the labels with an article are counted per catalog, and the counts
/// only go down.
#[test]
fn the_lines_under_titles_and_the_articles_in_labels_only_get_fewer() {
    let base = workspace();
    let mut counted = Vec::new();
    for catalog in catalogs(&base) {
        let keys = buttons(&base, &catalog);
        let read = |name: &str| {
            let file = format!("{catalog}/resources/{name}.ftl");
            let text =
                fs::read_to_string(base.join(&file)).unwrap_or_else(|e| panic!("{file}: {e}"));
            copy::entries(&text)
        };
        let (en, de) = (read("en"), read("de"));
        let mut articles = Vec::new();
        for (entries, lang, name) in [(&en, Lang::En, "en"), (&de, Lang::De, "de")] {
            for key in copy::with_article(entries, lang, &keys) {
                articles.push(format!("{name} {key}"));
            }
        }
        counted.push(Counted {
            explainers: copy::explainers(&en),
            articles,
            catalog,
        });
    }
    let wrong = judge_counts(&counted, KNOWN);
    assert!(wrong.is_empty(), "{RULE}\n{}", wrong.join("\n"));
}

/// The most characters of a sidebar's Help row: what fits beside its icon at the usual width.
const HELP_ROW_MAX: usize = 26;

/// The Help row of a sidebar holds fixed, short words. A state that stood there ("Noch kein
/// Wiederherstellungsschlüssel") was cut off, and said a second time what the foot of the window says.
#[test]
fn the_help_row_of_a_sidebar_is_short_and_no_state() {
    let base = workspace();
    let (mut wrong, mut rows) = (Vec::new(), 0);
    for catalog in catalogs(&base) {
        let mut texts = Vec::new();
        sources(&base.join(&catalog).join("src"), &mut texts);
        for row in texts.iter().flat_map(|text| copy::sidebar_help(text)) {
            rows += 1;
            let key = match row {
                copy::HelpRow::Key(key) => key,
                copy::HelpRow::Computed(code) => {
                    wrong.push(format!("{catalog}: the Help row is found out by `{code}`: a state belongs to the foot of the window"));
                    continue;
                }
            };
            for name in ["en", "de"] {
                let file = format!("{catalog}/resources/{name}.ftl");
                let text = fs::read_to_string(base.join(&file)).unwrap_or_else(|e| panic!("{file}: {e}"));
                let len = copy::entries(&text).iter().find(|e| e.key == key).map_or(0, |e| copy::shown_len(&e.value));
                if len == 0 || len > HELP_ROW_MAX {
                    wrong.push(format!("{file} {key}: {len} characters in the Help row of the sidebar, 1 to {HELP_ROW_MAX} fit"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{RULE}\n{}", wrong.join("\n"));
    assert!(rows >= 5, "only {rows} Help rows were read");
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

/// A catalog with that many lines under titles, and labels with an article.
fn counted(catalog: &str, explainers: usize, articles: &[&str]) -> Counted {
    Counted {
        catalog: catalog.to_string(),
        explainers,
        articles: articles.iter().map(ToString::to_string).collect(),
    }
}

#[test]
fn one_more_and_one_fewer_are_both_seen() {
    let list = [known("apps/a", 2, 1), known("apps/b", 0, 0)];
    let b = || counted("apps/b", 0, &[]);
    let same = [counted("apps/a", 2, &["en a-go"]), b()];
    assert!(judge_counts(&same, &list).is_empty());
    let more = [counted("apps/a", 3, &["en a-go", "de a-go"]), b()];
    let wrong = judge_counts(&more, &list);
    assert_eq!(wrong.len(), 2, "{wrong:?}");
    assert!(wrong[0].contains("say it in the label"), "{wrong:?}");
    assert!(wrong[1].ends_with("All of them: en a-go, de a-go"), "{wrong:?}");
    let fewer = [counted("apps/a", 1, &[]), b()];
    let wrong = judge_counts(&fewer, &list);
    assert!(wrong[0].contains("lower its number in KNOWN to 1"), "{wrong:?}");
    assert!(wrong[1].contains("lower its number in KNOWN to 0"), "{wrong:?}");
    let new = [
        counted("apps/a", 2, &["en a-go"]),
        b(),
        counted("apps/c", 4, &[]),
    ];
    assert!(judge_counts(&new, &list)[0].contains("add known(\"apps/c\", 4, 0) to KNOWN"));
    let gone = [counted("apps/a", 2, &["en a-go"])];
    assert!(judge_counts(&gone, &list)[0]
        .contains("apps/b is in KNOWN and has no resources/en.ftl"));
}
