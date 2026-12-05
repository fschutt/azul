//! The text of the app pages: a card, a description, docs and a changelog for each app.
//!
//! The text is in `api.json`, under `apps` in the entry of a version. An app is keyed by its
//! `package` in `scripts/demo_apps.toml`. Each text is an array of strings that make up one
//! Markdown document, as `notes` does. One function below renders each of the three pages:
//!
//! - `/apps/<slug>`: [`description_html`] (and [`card_html`] on the front page)
//! - `/apps/<slug>/docs`: [`docs_html`]
//! - `/apps/<slug>/releases`: [`changelog_html`]
//!
//! The functions take `Option<&AppCopy>` and give an empty string for an app without copy.
//! [`problems`] holds the rules that keep the copy honest. `azul-doc check` runs it and a test
//! runs it on the `api.json` of the repository.

use indexmap::IndexMap;

use super::site_map::SiteMap;
use crate::{
    api::{AppCopy, ChangelogEntry},
    dllgen::demo_apps::Manifest,
};

/// The most words a card may have.
pub const CARD_MAX_WORDS: usize = 40;

/// The fewest and the most words a description may have.
pub const DESCRIPTION_WORDS: std::ops::RangeInclusive<usize> = 30..=180;

/// The most words one sentence may have.
pub const SENTENCE_MAX_WORDS: usize = 40;

/// Words that must not reach a public page: addresses, and planning that is private.
static PRIVATE: &[&str] = &[
    "http://",
    "https://",
    "www.",
    "@",
    ".io",
    ".com",
    "azul-apps",
    "planning",
    "threat",
    "ticket",
    "pricing",
    "per month",
    "per year",
    "per user",
    "euro",
    "subscription plan",
    "partner",
    "todo",
    "fixme",
];

/// British spellings. The pages use US spelling.
static BRITISH: &[&str] = &[
    "colour",
    "behaviour",
    "favour",
    "centre",
    "grey",
    "organis",
    "recognis",
    "licence",
    "catalogue",
    "analyse",
];

/// The apps whose copy is still to be written. [`problems`] does not ask for their copy. The
/// commit that adds the copy of an app takes the app off this list, and a test keeps the list
/// honest. It is empty when every app has its text.
pub static PENDING: &[&str] = &[
    "AzMail",
    "AzCalendar",
    "AzMeet",
    "AzNotes",
    "AzContacts",
    "AzTasks",
    "AzDrive",
    "AzPdf",
    "AzReview",
    "AzCompanion",
    "AzBuilder",
    "AzCalculator",
    "AzClock",
    "AzCode",
    "AzMonitor",
    "AzPasswordManager",
    "AzTerm",
    "AzMaps",
    "AzPaint",
    "AzMusic",
    "AzNews",
    "AzPhoto",
    "AzPlayer",
    "AzReader",
    "AzVideoCut",
    "AzWidgets",
    "AzDashboard",
    "AzERP",
    "AzInstallManager",
    "AzSetup",
    "AzShells",
];

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The lines of a Markdown document as HTML. Raw HTML in the lines is left out.
pub fn markdown_html(lines: &[String]) -> String {
    comrak::markdown_to_html(&lines.join("\n"), &comrak::Options::default())
}

fn block(class: &str, lines: &[String]) -> String {
    if lines.iter().all(|l| l.trim().is_empty()) {
        return String::new();
    }
    format!(
        "<div class=\"{class}\">\n{}</div>\n",
        markdown_html(lines)
    )
}

/// The text on the card of the front page.
pub fn card_html(copy: Option<&AppCopy>) -> String {
    copy.map(|c| block("app-copy app-card-text", &c.card))
        .unwrap_or_default()
}

/// The description on the page of the app.
pub fn description_html(copy: Option<&AppCopy>) -> String {
    copy.map(|c| block("app-copy app-description", &c.description))
        .unwrap_or_default()
}

/// The body of the docs page.
pub fn docs_html(copy: Option<&AppCopy>) -> String {
    copy.map(|c| block("app-copy app-docs", &c.docs))
        .unwrap_or_default()
}

/// The date a changelog entry shows: its own, else the date of the release it belongs to.
fn entry_date<'a>(
    entry: &'a ChangelogEntry,
    release_version: &str,
    release_date: &'a str,
) -> Option<&'a str> {
    match entry.date.as_deref() {
        Some(date) => Some(date),
        None if entry.version == release_version && !release_date.is_empty() => {
            Some(release_date)
        }
        None => None,
    }
}

/// The body of the releases page: a section for each release, newest first as the data has them.
/// `release_version` and `release_date` are those of the `api.json` entry that is being built.
pub fn changelog_html(
    copy: Option<&AppCopy>,
    release_version: &str,
    release_date: &str,
) -> String {
    let Some(copy) = copy else {
        return String::new();
    };
    let mut out = String::new();
    for entry in &copy.changelog {
        out.push_str(&format!(
            "<section class=\"app-copy app-release\">\n<h2>{}</h2>\n",
            esc(&entry.version)
        ));
        if let Some(date) = entry_date(entry, release_version, release_date) {
            out.push_str(&format!(
                "<p class=\"app-release-date\"><time datetime=\"{0}\">{0}</time></p>\n",
                esc(date)
            ));
        }
        out.push_str(&markdown_html(&entry.notes));
        out.push_str("</section>\n");
    }
    out
}

// ---- the rules ------------------------------------------------------------------------------

fn words(lines: &[String]) -> usize {
    lines.iter().map(|l| l.split_whitespace().count()).sum()
}

/// A line without its code spans: `<id>.md` in backticks is code, not HTML.
fn outside_code(line: &str) -> String {
    line.split('`')
        .step_by(2)
        .collect::<Vec<_>>()
        .join(" ")
}

/// What is wrong with the lines of one text.
fn line_problems(what: &str, lines: &[String], out: &mut Vec<String>) {
    for (i, line) in lines.iter().enumerate() {
        let at = format!("{what}, line {}", i + 1);
        if !line.is_ascii() {
            out.push(format!("{at}: use ASCII only"));
        }
        if line != line.trim_end() || line.contains('\t') {
            out.push(format!("{at}: no tabs and no trailing blanks"));
        }
        if line.trim_start().starts_with('|') {
            out.push(format!("{at}: no tables, use a list"));
        }
        if line.starts_with("# ") {
            out.push(format!("{at}: the page has its own title, start at ##"));
        }
        let plain = outside_code(line);
        if plain.contains('<') {
            out.push(format!("{at}: no HTML"));
        }
        let lower = line.to_lowercase();
        for word in PRIVATE {
            if lower.contains(word) {
                out.push(format!("{at}: `{word}` must not reach a public page"));
            }
        }
        for word in BRITISH {
            if lower.contains(word) {
                out.push(format!("{at}: `{word}` is British, use US spelling"));
            }
        }
        if let Some(pos) = line.find("Status:") {
            if !line[pos..].starts_with("Status: planned") {
                out.push(format!("{at}: the only status is `Status: planned`"));
            }
        }
        for sentence in plain.split(". ") {
            if sentence.split_whitespace().count() > SENTENCE_MAX_WORDS {
                out.push(format!(
                    "{at}: a sentence of more than {SENTENCE_MAX_WORDS} words, split it"
                ));
            }
        }
    }
}

/// What is wrong with the copy of the apps: the keys against the demo list, a card for each app
/// of the front page, and the rules for the lines. An empty list means the copy can ship.
pub fn problems(
    apps: &IndexMap<String, AppCopy>,
    manifest: &Manifest,
    map: &SiteMap,
) -> Vec<String> {
    problems_with_pending(apps, manifest, map, PENDING)
}

/// [`problems`] with the apps whose copy may be missing named by the caller.
pub fn problems_with_pending(
    apps: &IndexMap<String, AppCopy>,
    manifest: &Manifest,
    map: &SiteMap,
    pending: &[&str],
) -> Vec<String> {
    let mut out = Vec::new();
    for app in &manifest.apps {
        if !apps.contains_key(&app.package) && !pending.contains(&app.package.as_str()) {
            out.push(format!(
                "{}: no copy in api.json under `apps` (scripts/demo_apps.toml lists the app)",
                app.package
            ));
        }
    }
    for package in apps.keys() {
        if manifest.app(package).is_none() {
            out.push(format!(
                "{package}: copy for an app that scripts/demo_apps.toml does not list"
            ));
        }
    }
    for front in &map.front_apps {
        let has_card = apps.get(&front.package).is_some_and(|c| !c.card.is_empty());
        if !has_card {
            out.push(format!(
                "{}: the front page shows a card for the app, and the card has no text",
                front.package
            ));
        }
    }
    for (package, copy) in apps {
        let what = |part: &str| format!("{package} {part}");
        if copy.card.len() > 1 {
            out.push(format!("{}: one line, one or two sentences", what("card")));
        }
        if words(&copy.card) > CARD_MAX_WORDS {
            out.push(format!(
                "{}: more than {CARD_MAX_WORDS} words",
                what("card")
            ));
        }
        let description = words(&copy.description);
        if !DESCRIPTION_WORDS.contains(&description) {
            out.push(format!(
                "{}: {description} words, expected {} to {}",
                what("description"),
                DESCRIPTION_WORDS.start(),
                DESCRIPTION_WORDS.end()
            ));
        }
        if copy.docs.iter().all(|l| l.trim().is_empty()) {
            out.push(format!("{}: empty", what("docs")));
        }
        if copy.changelog.is_empty() {
            out.push(format!("{}: needs an entry", what("changelog")));
        }
        line_problems(&what("card"), &copy.card, &mut out);
        line_problems(&what("description"), &copy.description, &mut out);
        line_problems(&what("docs"), &copy.docs, &mut out);
        for entry in &copy.changelog {
            let part = format!("changelog {}", entry.version);
            if entry.version.trim().is_empty() || entry.notes.is_empty() {
                out.push(format!("{}: a version and notes are needed", what(&part)));
            }
            if let Some(date) = &entry.date {
                let digits = date.chars().filter(char::is_ascii_digit).count();
                if date.len() != 10 || digits != 8 {
                    out.push(format!("{}: the date is YYYY-MM-DD", what(&part)));
                }
            }
            line_problems(&what(&part), &entry.notes, &mut out);
        }
    }
    out
}

#[cfg(test)]
#[path = "app_copy_test.rs"]
mod app_copy_test;
