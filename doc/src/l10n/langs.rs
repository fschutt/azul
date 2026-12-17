//! The languages of the site (`doc/l10n/languages.toml`) and the pages that are offered in them (`doc/l10n/offered.toml`).

use std::{borrow::Cow, collections::BTreeSet};

use serde_derive::Deserialize;

/// The text of `languages.toml`: the file of the checkout in a run that reads the checkout, else the compiled-in one.
pub fn languages_text() -> Cow<'static, str> {
    crate::live_templates::data("l10n/languages.toml", include_str!("../../l10n/languages.toml"))
}

/// The text of `offered.toml`.
pub fn offered_text() -> Cow<'static, str> {
    crate::live_templates::data("l10n/offered.toml", include_str!("../../l10n/offered.toml"))
}

fn ltr() -> String {
    "ltr".to_string()
}

/// One language.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Language {
    /// The code of the language, as the dictionary folder and the script know it: `de`, `pt-BR`.
    pub code: String,
    /// The name of the language in the language, shown in the switcher.
    pub native: String,
    #[serde(default = "ltr")]
    pub dir: String,
    /// `source` (English), `draft` or `released`.
    pub status: String,
    /// The plural categories a plural message must write for whole numbers.
    #[serde(default)]
    pub plural: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct LanguagesFile {
    #[serde(default)]
    js_keys: Vec<String>,
    #[serde(default, rename = "language")]
    languages: Vec<Language>,
}

/// The file `languages.toml`, read and checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Languages {
    pub list: Vec<Language>,
    /// The keys only a script asks for.
    pub js_keys: BTreeSet<String>,
}

impl Languages {
    /// Reads the file and checks it: one English source first, unique codes, a known status, left to right.
    pub fn parse(text: &str) -> Result<Languages, Vec<String>> {
        let file: LanguagesFile = toml::from_str(text).map_err(|e| vec![format!("languages.toml is not readable: {e}")])?;
        let mut problems = Vec::new();
        let mut seen = BTreeSet::new();
        for language in &file.languages {
            if !seen.insert(language.code.clone()) {
                problems.push(format!("the language {} is listed twice", language.code));
            }
            if !matches!(language.status.as_str(), "source" | "draft" | "released") {
                problems.push(format!(
                    "{}: the status `{}` is none of source, draft, released",
                    language.code, language.status
                ));
            }
            if language.dir != "ltr" {
                problems.push(format!(
                    "{}: dir = \"{}\": the stylesheet is not ready for a right-to-left language",
                    language.code, language.dir
                ));
            }
            if language.plural.is_empty() || !language.plural.iter().any(|c| c == "other") {
                problems.push(format!("{}: `plural` must list the categories, with \"other\"", language.code));
            }
            let well_formed = !language.code.is_empty()
                && language.code.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
            if !well_formed {
                problems.push(format!("`{}` is not a language code", language.code));
            }
        }
        let sources = file.languages.iter().filter(|l| l.status == "source").count();
        if sources != 1 || file.languages.first().map(|l| l.code.as_str()) != Some("en") {
            problems.push("the first language must be `en`, the one source".to_string());
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        Ok(Languages {
            list: file.languages,
            js_keys: file.js_keys.into_iter().collect(),
        })
    }

    /// The languages with a dictionary on the site.
    pub fn released(&self) -> Vec<&Language> {
        self.list.iter().filter(|l| l.status == "released").collect()
    }

    /// The languages with files to read: released and draft ones.
    pub fn translated(&self) -> Vec<&Language> {
        self.list.iter().filter(|l| l.status != "source").collect()
    }

    pub fn get(&self, code: &str) -> Option<&Language> {
        self.list.iter().find(|l| l.code == code)
    }
}

#[derive(Debug, Deserialize)]
struct OfferedFile {
    #[serde(default)]
    pages: Vec<String>,
    /// An address and every page below it. These pages are prepared: every text is a key, and a text a language lacks shows English.
    #[serde(default)]
    below: Vec<String>,
    /// Pages that are prepared like those of `below`, each one alone.
    #[serde(default)]
    prepared: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct StaleGroup {
    languages: Vec<String>,
    #[serde(default)]
    keys: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct StaleFile {
    #[serde(default)]
    group: Vec<StaleGroup>,
}

/// The keys whose English was reworded after a language was translated (`doc/l10n/stale.toml`), by language code. A draft
/// language that holds a value for such a key holds the translation of the old English: the report lists it as stale. A
/// language that is released has none (the check refuses it): the file loses a language when its values are up to date.
pub fn parse_stale(text: &str) -> Result<std::collections::BTreeMap<String, BTreeSet<String>>, Vec<String>> {
    let file: StaleFile = toml::from_str(text).map_err(|e| vec![format!("stale.toml is not readable: {e}")])?;
    let mut problems = Vec::new();
    let mut out: std::collections::BTreeMap<String, BTreeSet<String>> = std::collections::BTreeMap::new();
    for group in file.group {
        for key in &group.keys {
            if !super::catalog::is_key(key) {
                problems.push(format!("`{key}` is not a key"));
            }
        }
        for code in &group.languages {
            let keys = out.entry(code.clone()).or_default();
            for key in &group.keys {
                if !keys.insert(key.clone()) {
                    problems.push(format!("`{key}` is listed twice for {code}"));
                }
            }
        }
    }
    if problems.is_empty() {
        Ok(out)
    } else {
        Err(problems)
    }
}

/// The end of an entry of the offer that stands for every page below an address (`/ui/guide/*`).
pub const BELOW: &str = "/*";

/// The start of an entry of the offer that stands for one prepared page (`~/ui`).
pub const PREPARED: char = '~';

/// Whether the page at `address` is offered: it is listed, or an address above it is listed with `below`.
pub fn is_offered(offered: &BTreeSet<String>, address: &str) -> bool {
    if offered.contains(address) || offered.contains(&format!("{PREPARED}{address}")) {
        return true;
    }
    offered.iter().any(|entry| {
        entry
            .strip_suffix(BELOW)
            .is_some_and(|base| address == base || address.strip_prefix(base).is_some_and(|rest| rest.starts_with('/')))
    })
}

/// The pages that are offered, by address: `/`, `/storage`; an address with `/*` is that page and all below it; an address with
/// `~` in front is a prepared page.
pub fn parse_offered(text: &str) -> Result<BTreeSet<String>, Vec<String>> {
    let file: OfferedFile = toml::from_str(text).map_err(|e| vec![format!("offered.toml is not readable: {e}")])?;
    let mut problems = Vec::new();
    let mut pages = BTreeSet::new();
    for below in file.below {
        if !below.starts_with('/') || below.len() < 2 || below.ends_with('/') || below.ends_with(".html") {
            problems.push(format!("`{below}` is not an address of the site (start with `/`, no end `/`, no `.html`)"));
        } else if !pages.insert(format!("{below}{BELOW}")) {
            problems.push(format!("`{below}` is listed twice"));
        }
    }
    for page in file.prepared {
        if !page.starts_with('/') || (page.len() > 1 && page.ends_with('/')) || page.ends_with(".html") {
            problems.push(format!("`{page}` is not an address of the site (start with `/`, no end `/`, no `.html`)"));
        } else if !pages.insert(format!("{PREPARED}{page}")) {
            problems.push(format!("`{page}` is listed twice"));
        }
    }
    for page in file.pages {
        if !page.starts_with('/') || (page.len() > 1 && page.ends_with('/')) || page.ends_with(".html") {
            problems.push(format!("`{page}` is not an address of the site (start with `/`, no end `/`, no `.html`)"));
        }
        if !pages.insert(page.clone()) {
            problems.push(format!("`{page}` is listed twice"));
        }
    }
    if problems.is_empty() {
        Ok(pages)
    } else {
        Err(problems)
    }
}

#[cfg(test)]
#[path = "langs_test.rs"]
mod langs_test;
