//! Documents in other languages (`doc/l10n/DOCS.md`): where the translation of a long document lives, and what a reader gets
//! when there is none.
//!
//! A long document has no keys. Its English file is the source and a translation is a file next to it: the folder `en` of the
//! path becomes the code (`doc/guide/en/x.md` to `doc/guide/de/x.md`), or the code goes before the extension
//! (`doc/ci_docs/docs.md` to `doc/ci_docs/docs.de.md`). A missing or an empty translation is the English document.

use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};

/// Whether `code` can be the code of a language: letters and dashes, the first a letter.
pub fn is_code(code: &str) -> bool {
    let mut chars = code.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic()) && code.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// The path of the translation of the English document `english` into `code`.
pub fn twin_path(english: &Path, code: &str) -> PathBuf {
    let parts: Vec<OsString> = english.iter().map(OsString::from).collect();
    // a folder `en` (not the file itself) below the folder `doc` of the checkout is the language folder: a checkout that lies
    // in a folder named `en` has no say. A path with no `doc` in it has its last folder `en`.
    let folder = parts.len().checked_sub(1).and_then(|last| {
        let below = |doc: usize| parts[doc + 1..last].iter().position(|p| p == "en").map(|i| doc + 1 + i);
        match (0..last).rev().filter(|i| parts[*i] == "doc").find_map(below) {
            Some(at) => Some(at),
            None if parts[..last].iter().any(|p| p == "doc") => None,
            None => parts[..last].iter().rposition(|p| p == "en"),
        }
    });
    if let Some(at) = folder {
        let mut out = PathBuf::new();
        for (i, part) in parts.iter().enumerate() {
            if i == at {
                out.push(code);
            } else {
                out.push(part);
            }
        }
        return out;
    }
    let stem = english.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let name = match english.extension() {
        Some(ext) => format!("{stem}.{code}.{}", ext.to_string_lossy()),
        None => format!("{stem}.{code}"),
    };
    english.with_file_name(name)
}

/// A document and the language its text is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub text: String,
    /// The code of the language of `text`: the one asked for when its file exists, else `en`.
    pub lang: String,
}

/// The document `english` in the language `code`: the translation when its file exists and holds text, else the English file.
///
/// # Errors
///
/// The English file cannot be read.
pub fn read(english: &Path, code: &str) -> io::Result<Document> {
    if code != "en" && is_code(code) {
        if let Ok(text) = fs::read_to_string(twin_path(english, code)) {
            if !text.trim().is_empty() {
                return Ok(Document { text, lang: code.to_string() });
            }
        }
    }
    Ok(Document { text: fs::read_to_string(english)?, lang: "en".to_string() })
}

/// The classes of the elements that hold a long document of a page, whatever the page is: the text of the API reference
/// (`doc-block`, the summary of a widget, and the lists of the API that a widget uses), the documents and the readme of an app, the notes of a release,
/// the pages of a product's documents.
static DOCUMENT_CLASSES: [&str; 11] = [
    "doc-block",
    "app-docs",
    "app-readme",
    "app-release-notes",
    "pd-content",
    "pd-toc",
    "docs-card-file",
    "wg-related",
    "wg-events",
    "wg-sum",
    "wg-note",
];

/// The classes of the long documents of the page at `address`: the ones of every page, and `docs-content` and the title where the
/// page is a chapter of the guide.
fn island_classes(address: &str) -> Vec<&'static str> {
    let mut classes: Vec<&'static str> = DOCUMENT_CLASSES.to_vec();
    if in_folder(address, "/ui/guide") {
        classes.extend(["docs-content", "docs-hero"]);
    }
    classes
}

/// Whether `address` is the page `folder` or one below it.
fn in_folder(address: &str, folder: &str) -> bool {
    address == folder || address.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/'))
}

/// The page with `data-i18n-en` on each element that holds a long document: its text is English until a translation of the
/// document exists (`doc/l10n/DOCS.md`), and no key is made for it.
pub fn mark_islands(address: &str, html: &str) -> String {
    use super::scan::{attr, scan, Ev};
    let classes = island_classes(address);
    // the title of a page of the reference or the guide is a name of a document
    let title_is_english = in_folder(address, "/ui/api") || in_folder(address, "/ui/guide");
    let mut inserts: Vec<usize> = Vec::new();
    for event in scan(html) {
        if let Ev::Open { name, ins, attrs, void: false, .. } = event {
            if attrs.iter().any(|a| a.name == "data-i18n-en") {
                continue;
            }
            let by_class = attr(&attrs, "class").is_some_and(|c| c.split_whitespace().any(|t| classes.contains(&t)));
            if by_class || (title_is_english && name == "title") {
                inserts.push(ins);
            }
        }
    }
    let mut out = html.to_string();
    for at in inserts.into_iter().rev() {
        out.insert_str(at, " data-i18n-en");
    }
    out
}

/// The English documents of a checkout, by group: the guide, the documents of the products and of the tools.
pub fn documents(project_root: &Path) -> Vec<(String, PathBuf)> {
    let doc = project_root.join("doc");
    let mut out = Vec::new();
    for entry in walkdir::WalkDir::new(doc.join("guide").join("en")).into_iter().filter_map(Result::ok) {
        if entry.file_type().is_file() && entry.path().extension().is_some_and(|e| e == "md") {
            out.push(("guide".to_string(), entry.into_path()));
        }
    }
    for (group, rel) in [
        ("ci", "ci_docs/docs.md"),
        ("pages", "pages_docs/docs.md"),
        ("sdk", "sync_sdk/docs.md"),
        ("storage", "storage_pages/storage_docs.md"),
        ("workspace", "workspace_docs/docs.md"),
    ] {
        let path = doc.join(rel);
        if path.is_file() {
            out.push((group.to_string(), path));
        }
    }
    out
}

/// `azul-doc l10n docs`: for each group of documents, how many are there and how many have a translation in each language of
/// `codes`.
pub fn report(project_root: &Path, codes: &[String]) -> Vec<String> {
    let mut groups: std::collections::BTreeMap<String, Vec<PathBuf>> = std::collections::BTreeMap::new();
    for (group, path) in documents(project_root) {
        groups.entry(group).or_default().push(path);
    }
    let mut lines = Vec::new();
    for (group, paths) in &groups {
        let mut line = format!("{group}: {} document(s)", paths.len());
        for code in codes {
            let done = paths
                .iter()
                .filter(|p| fs::read_to_string(twin_path(p, code)).is_ok_and(|t| !t.trim().is_empty()))
                .count();
            line.push_str(&format!(", {done} in {code}"));
        }
        lines.push(line);
    }
    lines
}

#[cfg(test)]
#[path = "docs_test.rs"]
mod docs_test;
