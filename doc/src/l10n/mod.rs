//! The words of the site as keys, and the script that shows them in the language of the reader.
//!
//! English is in the HTML of every page: a reader of English, a crawler, a reader with no script and a `noscript` page see
//! the page as it always was. The words are written down once, in `doc/l10n/en/*.ftl` (Fluent files, the format the apps use). A
//! generator that says a word asks for its key and gets a token; one pass over the finished site ([`pass::run`]) turns the
//! tokens into the English text and marks the elements. `i18n.js` reads the marks, loads `/i18n/<code>/<area>.json` of the
//! language the reader wants, and sets the texts by DOM calls (never as markup).
//!
//! How a generator says a word:
//!
//! ```ignore
//! l10n::en("shell-skip-link")                          // a text with no variable
//! l10n::args("apps-count", &[("n", "34")])             // a text with `{ $n }`
//! l10n::rich("front-faq-3", &[("docs", "href=\"/ui/\"")]) // a text with `<a n="docs">..</a>`: the attributes of each anchor
//! l10n::mirror("app-azdrive-card", english)            // English that stays in its own file (api.json, a locked template)
//! l10n::plain("title-apps")                            // English text for a file that is no HTML (a JSON, a text file)
//! ```
//!
//! In a test build these return the English text itself, so the tests of a generator read its words as before. The pass has
//! tests of its own, which use [`resolve::make_token`].
//!
//! The design is `briefs/site_l10n_design_2026-12-12.md`. A page is offered in the released languages only when every
//! word of it is a key (`doc/l10n/offered.toml`); any other page is shown in English.

pub mod catalog;
pub mod cli;
pub mod json;
pub mod langs;
pub mod message;
pub mod pass;
pub mod report;
pub mod resolve;
pub mod scan;
pub mod tree;

#[cfg(test)]
#[path = "files_test.rs"]
mod files_test;
#[cfg(test)]
#[path = "fonts_test.rs"]
mod fonts_test;
#[cfg(test)]
#[path = "i18n_js_test.rs"]
mod i18n_js_test;

/// The English text of a key with variables, for a place that is no HTML or that needs the words before the pass.
///
/// # Panics
///
/// With the key unknown or the variables wrong: a test or a build finds that at once.
pub fn plain_html(key: &str, vars: &[(&str, &str)], anchors: &[(&str, &str)]) -> String {
    let message = catalog::lookup_english(key).unwrap_or_else(|| panic!("the key `{key}` is not defined in doc/l10n/en/"));
    let vars: Vec<(String, String)> = vars.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect();
    let anchors: Vec<(String, String)> = anchors.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect();
    let mut out = String::new();
    resolve::render(&message.parts, &vars, &anchors, resolve::Ctx::Text, &mut out)
        .unwrap_or_else(|why| panic!("{key}: {why}"));
    out
}

/// The English text of a key as plain text: no markup, no escaping. For a title, a JSON or a file of text.
pub fn plain(key: &str) -> String {
    let message = catalog::lookup_english(key).unwrap_or_else(|| panic!("the key `{key}` is not defined in doc/l10n/en/"));
    message::plain_text(&message.parts)
}

/// A key and its variables and anchors, for a text of a page.
pub fn full(key: &str, vars: &[(&str, &str)], anchors: &[(&str, &str)]) -> String {
    if cfg!(test) {
        plain_html(key, vars, anchors)
    } else {
        resolve::make_token(key, vars, anchors, None)
    }
}

/// A key with no variable.
pub fn en(key: &str) -> String {
    full(key, &[], &[])
}

/// A key with variables.
pub fn args(key: &str, vars: &[(&str, &str)]) -> String {
    full(key, vars, &[])
}

/// A key with links: `anchors` are the attributes of each `<a n="name">`, for example `href="/ui/"`.
pub fn rich(key: &str, anchors: &[(&str, &str)]) -> String {
    full(key, &[], anchors)
}

/// A key whose English is in another file. `english` is plain text.
pub fn mirror(key: &str, english: &str) -> String {
    if cfg!(test) {
        resolve::escape(english, resolve::Ctx::Text)
    } else {
        resolve::make_token(key, &[], &[], Some(english))
    }
}
