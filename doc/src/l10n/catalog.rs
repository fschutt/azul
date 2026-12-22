//! The catalog: the messages of one language, read from the files of `doc/l10n/<lang>/`.
//!
//! A file is an area (`shell.ftl` is the area `shell`). A key is defined once. Terms (`-azul = Azul`) may be in any
//! file of the language, usually `brands.ftl`. A problem of a file is a line of [`Catalog::problems`]; the catalog is
//! still built from what is good, so that a check can say everything that is wrong in one run.

use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
};

use fluent_syntax::{ast::Entry, parser};

use super::autokey::{collapse, key_of};
use super::message::{literal_text, parse_pattern, Part, Terms};

// The files of the English catalog: the area and the compiled-in text. Every file of `doc/l10n/en/` is in it (`build.rs`
// writes the list).
include!(concat!(env!("OUT_DIR"), "/en_files.rs"));

/// The areas whose keys are written by `azul-doc l10n sync-mirrors` from a file that owns the English (the site map, the
/// copy of the apps in `api.json`, the scenes of the screenshots). A key of such an area that no page uses any more is a
/// note, not an error: a page was renamed in its own file. The English of such an area is the text of that file, so it may
/// hold a straight double quote, which a translation may not.
pub static MIRROR_AREAS: &[&str] = &["nav", "appcards", "app-workspace", "products"];

/// The files of the sections of the pages of the apps: `apppages-<slug>`, one for each app, so that a page loads the words of its own
/// app only.
pub const APP_PAGES: &str = "apppages-";

/// Whether the keys of an area are written from a source and not by hand: the mirrors, and the texts of the pages that
/// `azul-doc l10n sync-pages` keys by their English (`pages-<group>`).
pub fn is_generated_area(area: &str) -> bool {
    MIRROR_AREAS.contains(&area) || area.starts_with("pages-") || area.starts_with(APP_PAGES)
}

/// One message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub key: String,
    /// The area: the name of the file.
    pub area: String,
    pub parts: Vec<Part>,
    /// The terms the value writes.
    pub terms: BTreeSet<String>,
    /// The text of the value that was typed by hand: what is left when the terms are taken out.
    pub literal: String,
    /// The value as the file has it, its spaces collapsed: the text that the key of a `pages-*` file is the hash of.
    pub value: String,
}

/// The messages of one language.
#[derive(Debug, Clone, Default)]
pub struct Catalog {
    pub lang: String,
    pub messages: BTreeMap<String, Message>,
    pub terms: Terms,
    /// What is wrong with the files, one sentence each, with the file and the key.
    pub problems: Vec<String>,
}

/// Whether `key` is written the way keys are: lower case words and digits joined by dashes.
pub fn is_key(key: &str) -> bool {
    let mut chars = key.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_lowercase())
        && key.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !key.ends_with('-')
        && !key.contains("--")
}

/// The lines of the entry `key` in a file: from `key = ` to the line before the next entry. The files are written as
/// `key = value`, with one space on each side of the `=`, so that this can find an entry without parsing the file.
pub fn find_entry<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("{key} =");
    let mut from = 0;
    while let Some(i) = text[from..].find(&needle) {
        let at = from + i;
        if at == 0 || text.as_bytes()[at - 1] == b'\n' {
            let rest = &text[at..];
            let mut end = rest.len();
            let mut pos = 0;
            for line in rest.split_inclusive('\n') {
                let continued = line.starts_with(' ') || line.starts_with('\t') || line.trim().is_empty();
                if pos > 0 && !continued {
                    end = pos;
                    break;
                }
                pos += line.len();
            }
            return Some(&rest[..end]);
        }
        from = at + needle.len();
    }
    None
}

impl Catalog {
    /// The catalog of `lang` from the files `(area, text)`.
    pub fn from_sources(lang: &str, files: &[(String, String)]) -> Catalog {
        let mut catalog = Catalog {
            lang: lang.to_string(),
            ..Catalog::default()
        };
        let mut parsed = Vec::new();
        for (area, text) in files {
            let name = format!("{lang}/{area}.ftl");
            let resource = match parser::parse(text.as_str()) {
                Ok(resource) => resource,
                Err((resource, errors)) => {
                    for error in &errors {
                        let line = text[..error.pos.start.min(text.len())].matches('\n').count() + 1;
                        catalog.problems.push(format!("{name}:{line}: {error}"));
                    }
                    resource
                }
            };
            parsed.push((area, text, name, resource));
        }
        // The terms first: a message may name a term of a file that comes after it.
        for (_, _, name, resource) in &parsed {
            for entry in &resource.body {
                if let Entry::Term(term) = entry {
                    let id = term.id.name.to_string();
                    if !term.attributes.is_empty() {
                        catalog.problems.push(format!("{name}: the term -{id} has attributes"));
                        continue;
                    }
                    let mut used = BTreeSet::new();
                    match parse_pattern(&term.value, &catalog.terms, &mut used) {
                        Ok(parts) => match parts.as_slice() {
                            [Part::Text(text)] => {
                                if catalog.terms.insert(id.clone(), text.clone()).is_some() {
                                    catalog.problems.push(format!("{name}: the term -{id} is defined twice"));
                                }
                            }
                            _ => catalog
                                .problems
                                .push(format!("{name}: the term -{id} must be plain text, a name")),
                        },
                        Err(why) => catalog.problems.push(format!("{name}: -{id}: {why}")),
                    }
                }
            }
        }
        for (area, text, name, resource) in &parsed {
            for entry in &resource.body {
                match entry {
                    Entry::Message(message) => {
                        let key = message.id.name.to_string();
                        if !is_key(&key) {
                            catalog.problems.push(format!("{name}: `{key}` is not a key (lower case words joined by dashes)"));
                            continue;
                        }
                        if !message.attributes.is_empty() {
                            catalog.problems.push(format!("{name}: {key} has attributes, which the site does not use"));
                            continue;
                        }
                        let Some(pattern) = &message.value else {
                            catalog.problems.push(format!("{name}: {key} has no value"));
                            continue;
                        };
                        if find_entry(text, &key).is_none() {
                            catalog
                                .problems
                                .push(format!("{name}: {key}: write the line as `{key} = value`, one space on each side of the `=`"));
                            continue;
                        }
                        if let Some(first) = catalog.messages.get(&key) {
                            catalog
                                .problems
                                .push(format!("{name}: {key} is also defined in {}.ftl", first.area));
                            continue;
                        }
                        let mut used = BTreeSet::new();
                        match parse_pattern(pattern, &catalog.terms, &mut used) {
                            Ok(parts) => {
                                let value = find_entry(text, &key)
                                    .and_then(|entry| entry.split_once('='))
                                    .map(|(_, value)| collapse(value))
                                    .unwrap_or_default();
                                if lang == "en" && area.starts_with("pages-") && key_of(&value) != key {
                                    catalog.problems.push(format!(
                                        "{name}: {key} is not the key of its value (`{}`): the key is the hash of the English, and the file is written by `azul-doc l10n sync-pages`, not by hand",
                                        value.chars().take(50).collect::<String>()
                                    ));
                                }
                                let owned_elsewhere = lang == "en" && is_generated_area(area.as_str());
                                if let Some(bad) = quote_in(&parts).filter(|_| !owned_elsewhere) {
                                    catalog.problems.push(format!(
                                        "{name}: {key}: the text has a straight double quote (`{bad}`): write the typographic one of the language"
                                    ));
                                    continue;
                                }
                                catalog.messages.insert(
                                    key.clone(),
                                    Message {
                                        key,
                                        area: area.to_string(),
                                        parts,
                                        terms: used,
                                        literal: literal_text(pattern),
                                        value,
                                    },
                                );
                            }
                            Err(why) => catalog.problems.push(format!("{name}: {key}: {why}")),
                        }
                    }
                    Entry::Junk { content } => {
                        let first: String = content.lines().next().unwrap_or("").chars().take(60).collect();
                        catalog.problems.push(format!("{name}: junk: {first}"));
                    }
                    Entry::Term(_) | Entry::Comment(_) | Entry::GroupComment(_) | Entry::ResourceComment(_) => {}
                }
            }
        }
        catalog
    }

    /// The catalog of `lang` from the folder `dir`: every `*.ftl` in it, in the order of the names.
    pub fn load_dir(lang: &str, dir: &Path) -> io::Result<Catalog> {
        let mut files = Vec::new();
        let mut names: Vec<_> = fs::read_dir(dir)?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "ftl"))
            .collect();
        names.sort();
        for path in names {
            let area = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            files.push((area, fs::read_to_string(&path)?));
        }
        Ok(Catalog::from_sources(lang, &files))
    }

    /// The English catalog: the compiled-in files, or the files of the checkout in a run that reads the checkout
    /// (`azul-doc marketing`, `deploy debug`).
    pub fn english() -> Catalog {
        let files: Vec<(String, String)> = english_sources()
            .into_iter()
            .map(|(area, text)| (area.to_string(), text.into_owned()))
            .collect();
        Catalog::from_sources("en", &files)
    }

    /// The areas, in order.
    pub fn areas(&self) -> BTreeSet<String> {
        self.messages.values().map(|m| m.area.clone()).collect()
    }

    /// This catalog, which is English, with the texts of `other` where it has them: the words of a page that is written in the
    /// language of `other`.
    pub fn in_language_of(&self, other: &Catalog) -> Catalog {
        let mut out = self.clone();
        out.lang = other.lang.clone();
        for (key, message) in &other.messages {
            if out.messages.contains_key(key) {
                out.messages.insert(key.clone(), message.clone());
            }
        }
        out
    }

    pub fn message(&self, key: &str) -> Option<&Message> {
        self.messages.get(key)
    }
}

/// The English files as they are read now: `(area, text)`.
pub fn english_sources() -> Vec<(String, Cow<'static, str>)> {
    let mut out: Vec<(String, Cow<'static, str>)> = EN_FILES
        .iter()
        .map(|(area, compiled)| (area.to_string(), crate::live_templates::data(&format!("l10n/en/{area}.ftl"), *compiled)))
        .collect();
    // a run that reads the checkout also reads the files that were written after the build (`sync-pages` writes new ones)
    if crate::live_templates::is_live() {
        let mut extra: Vec<(String, Cow<'static, str>)> = fs::read_dir("l10n/en")
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "ftl"))
            .filter_map(|p| {
                let area = p.file_stem()?.to_string_lossy().into_owned();
                let text = fs::read_to_string(&p).ok()?;
                (!out.iter().any(|(a, _)| *a == area)).then(|| (area, Cow::Owned(text)))
            })
            .collect();
        extra.sort_by(|a, b| a.0.cmp(&b.0));
        out.extend(extra);
    }
    out
}

/// One English message, found without reading the whole catalog: the cheap way for the generators' tests, which ask for
/// a few keys at a time. `None` when no file has the key.
///
/// # Panics
///
/// With the problems of the entry, when the entry is not a good message.
pub fn lookup_english(key: &str) -> Option<Message> {
    let sources = english_sources();
    let brands = sources.iter().find(|(area, _)| area == "brands")?.1.to_string();
    for (area, text) in &sources {
        if let Some(entry) = find_entry(text, key) {
            let files = vec![
                ("brands".to_string(), brands),
                (area.to_string(), entry.to_string()),
            ];
            let mut catalog = Catalog::from_sources("en", &files);
            assert!(catalog.problems.is_empty(), "{key}: {}", catalog.problems.join("; "));
            return catalog.messages.remove(key);
        }
    }
    None
}

/// The first straight double quote in a text of the parts: it would need escaping, and a language has its own marks.
fn quote_in(parts: &[Part]) -> Option<String> {
    for part in parts {
        let found = match part {
            Part::Text(text) => text.contains('"').then(|| text.chars().take(24).collect::<String>()),
            Part::Elem { children, .. } => quote_in(children),
            Part::Select { cases, .. } => cases.iter().find_map(|(_, case)| quote_in(case)),
            Part::Var(_) | Part::Br => None,
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

#[cfg(test)]
#[path = "catalog_test.rs"]
mod catalog_test;
