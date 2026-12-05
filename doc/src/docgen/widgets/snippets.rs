//! The code of a widget in every language: the IR of its definition, printed by the code
//! generators of `azul_css::codegen`.
//!
//! Nothing here is written by hand. A language whose printer does not print DOM construction
//! says so instead of showing an empty box.

use azul_css::codegen::{all_backends, ir::Module, CodegenBackend};

use crate::docgen::SHIPPED_LANGUAGES;

/// One language of the tab bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Language {
    /// The id of the code generator (`rust`, `cpp`, `csharp`).
    pub id: String,
    /// The name on the tab.
    pub name: String,
    /// The id of the highlighter grammar.
    pub highlight: String,
    /// `false` if the printer does not print DOM construction.
    pub dom: bool,
    /// For a printer without DOM: the reason shown in its tab.
    pub note: String,
}

/// What a language shows for one widget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Snippet {
    Code(String),
    /// The printer does not print DOM construction (the reason is the one of the language).
    NoDom,
    /// The printer prints DOM construction but not this widget: its output says why, instead of
    /// building the widget. The reason is the one the printer gives.
    Limited(String),
}

/// The id of the grammar the page highlights `id` with.
fn highlight_id(id: &str) -> String {
    match id {
        "node" => "javascript".to_string(),
        "cpp" => "cpp".to_string(),
        other => other.to_string(),
    }
}

/// The printers in tab order: the shipped languages of the site first, in the order of the
/// site, then the others in the order of the generator.
#[must_use]
pub fn backends() -> Vec<Box<dyn CodegenBackend>> {
    let mut all = all_backends();
    let rank = |id: &str| {
        SHIPPED_LANGUAGES
            .iter()
            .position(|s| *s == id)
            .unwrap_or(SHIPPED_LANGUAGES.len())
    };
    all.sort_by_key(|b| rank(b.lang()));
    all
}

/// The languages of the tab bar.
#[must_use]
pub fn languages() -> Vec<Language> {
    backends()
        .iter()
        .map(|b| Language {
            id: b.lang().to_string(),
            name: b.display_name().to_string(),
            highlight: highlight_id(b.lang()),
            dom: b.exports_dom(),
            note: azul_core::codegen::dom_warning(b.as_ref()).unwrap_or_default(),
        })
        .collect()
}

/// The reason a printer gives for a value it cannot build: the text after `not expressible`.
fn limitation_of(code: &str) -> Option<String> {
    code.lines().find_map(|line| {
        let at = line.find("not expressible")?;
        let reason = line[at..]
            .trim_end_matches(|c: char| matches!(c, '"' | ')' | '}' | ';' | '\\' | ' '))
            .replace("\\\"", "\"");
        Some(reason)
    })
}

/// The snippet of `module` in the language of `backend`.
#[must_use]
pub fn print(backend: &dyn CodegenBackend, module: &Module) -> Snippet {
    if !backend.exports_dom() {
        return Snippet::NoDom;
    }
    let code = backend.emit_module(module);
    match limitation_of(&code) {
        Some(reason) => Snippet::Limited(reason),
        None => Snippet::Code(code),
    }
}

/// The snippets of `module` in every language, in tab order.
#[must_use]
pub fn print_all(module: &Module) -> Vec<(String, Snippet)> {
    backends()
        .iter()
        .map(|b| (b.lang().to_string(), print(b.as_ref(), module)))
        .collect()
}
