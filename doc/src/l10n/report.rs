//! What a language lacks and what is wrong in it, against English.
//!
//! | item | result |
//! |---|---|
//! | a key of English that the language lacks | missing (a warning for a draft, an error for a page that is offered) |
//! | a key that English lacks | extra, a warning |
//! | other variables, other markup, other terms | an error: the dictionary would break the page |
//! | a plural that lacks a category of the language | an error |
//! | a value equal to the English with words in it | listed, for a look |
//! | a value more than 2.5 times as long as the English | a warning, for the layout |
//! | a literal brand in a value | an error: write it as a term |

use std::collections::BTreeSet;

use super::{
    catalog::Catalog,
    langs::Language,
    message::{markup, plain_text, variables, Part},
};

/// The comparison of one language with English.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Parity {
    pub missing: Vec<String>,
    pub extra: Vec<String>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub identical: Vec<String>,
}

/// The categories a select of a message names, with where the select is.
fn selects(parts: &[Part], out: &mut Vec<Vec<String>>) {
    for part in parts {
        match part {
            Part::Select { cases, .. } => {
                out.push(cases.iter().map(|(k, _)| k.clone()).collect());
                for (_, case) in cases {
                    selects(case, out);
                }
            }
            Part::Elem { children, .. } => selects(children, out),
            Part::Text(_) | Part::Var(_) | Part::Br => {}
        }
    }
}

/// Holds the plurals of a message against the categories of its language.
pub fn plural_problems(catalog: &Catalog, language: &Language) -> Vec<String> {
    let mut out = Vec::new();
    for (key, message) in &catalog.messages {
        let mut found = Vec::new();
        selects(&message.parts, &mut found);
        for keys in found {
            for needed in &language.plural {
                if !keys.contains(needed) {
                    out.push(format!("{}/{key}: the plural has no `{needed}` variant", language.code));
                }
            }
            for key_of_case in &keys {
                let numeric = key_of_case.chars().all(|c| c.is_ascii_digit());
                let known = matches!(key_of_case.as_str(), "zero" | "one" | "two" | "few" | "many" | "other");
                if !numeric && !known {
                    out.push(format!("{}/{key}: `{key_of_case}` is no plural category", language.code));
                }
            }
        }
    }
    out
}

/// The literal names in the values of a catalog: a name must be written as a term.
pub fn brand_literals(catalog: &Catalog) -> Vec<String> {
    let mut out = Vec::new();
    for (key, message) in &catalog.messages {
        for (term, name) in &catalog.terms {
            if contains_word(&message.literal, name) {
                out.push(format!("{}/{key}: `{name}` is written out: write {{ -{term} }}", catalog.lang));
            }
        }
    }
    out
}

/// Whether `word` is in `text` as a word of its own.
fn contains_word(text: &str, word: &str) -> bool {
    if word.is_empty() {
        return false;
    }
    let mut from = 0;
    while let Some(i) = text[from..].find(word) {
        let at = from + i;
        let before = text[..at].chars().next_back();
        let after = text[at + word.len()..].chars().next();
        let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
        if edge(before) && edge(after) {
            return true;
        }
        from = at + word.len();
    }
    false
}

/// The keys of `stale` (those of one language) that the language holds a value for: translations of English that was
/// reworded since.
pub fn stale_keys(stale: Option<&BTreeSet<String>>, other: &Catalog) -> Vec<String> {
    stale
        .map(|keys| keys.iter().filter(|key| other.messages.contains_key(key.as_str())).cloned().collect())
        .unwrap_or_default()
}

/// Compares `other` with `english`. `extra_ok` are the keys that exist outside the files of English (mirrors).
pub fn compare(english: &Catalog, other: &Catalog, extra_ok: &BTreeSet<String>) -> Parity {
    let mut parity = Parity::default();
    let name = &other.lang;
    for (key, en) in &english.messages {
        let Some(tr) = other.messages.get(key) else {
            parity.missing.push(key.clone());
            continue;
        };
        if variables(&en.parts) != variables(&tr.parts) {
            parity.errors.push(format!(
                "{name}/{key}: the variables are {:?}, English has {:?}",
                variables(&tr.parts),
                variables(&en.parts)
            ));
        }
        if markup(&en.parts) != markup(&tr.parts) {
            parity.errors.push(format!("{name}/{key}: the markup is not the markup of the English value"));
        }
        if en.terms != tr.terms {
            parity.errors.push(format!(
                "{name}/{key}: the names are {:?}, English has {:?}: a name stays",
                tr.terms, en.terms
            ));
        }
        let (a, b) = (plain_text(&en.parts), plain_text(&tr.parts));
        if a == b && a.chars().any(char::is_alphabetic) && en.terms.is_empty() && a.split_whitespace().count() > 1 {
            parity.identical.push(key.clone());
        }
        let (la, lb) = (a.chars().count(), b.chars().count());
        if la >= 12 && lb * 2 > la * 5 {
            parity.warnings.push(format!("{name}/{key}: {lb} characters against {la} of English (more than 2.5 times)"));
        }
    }
    for key in other.messages.keys() {
        if !english.messages.contains_key(key) && !extra_ok.contains(key) {
            parity.extra.push(key.clone());
        }
    }
    parity
}

/// Whether a key is one of the prepared pages (`pages-<group>.ftl`, written by `sync-pages`, and the sections of the pages of the
/// apps, `apppages-<slug>.ftl`). A released language may lack the text of such a key: the page shows its English until the text is written.
pub fn is_prepared_key(english: &Catalog, key: &str) -> bool {
    english.message(key).is_some_and(|m| m.area.starts_with("pages-") || m.area.starts_with(super::catalog::APP_PAGES))
}

#[cfg(test)]
#[path = "report_test.rs"]
mod report_test;
