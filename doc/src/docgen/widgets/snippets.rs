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

/// The printers in tab order: the shipped languages of the site, in the order of the site.
///
/// The page claims exactly what `ui.html` claims. A printer of another language stays in the
/// code generators but has no tab here.
#[must_use]
pub fn backends() -> Vec<Box<dyn CodegenBackend>> {
    let mut all: Vec<Box<dyn CodegenBackend>> = all_backends()
        .into_iter()
        .filter(|b| SHIPPED_LANGUAGES.contains(&b.lang()))
        .collect();
    all.sort_by_key(|b| SHIPPED_LANGUAGES.iter().position(|s| *s == b.lang()));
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
            .trim_end_matches(['"', ')', '}', ';', '\\', ' '])
            .replace("\\\"", "\"");
        Some(reason)
    })
}

/// The snippet of `module` in the language of `backend`: the imports and the code, as the page
/// shows it.
#[must_use]
pub fn print(backend: &dyn CodegenBackend, module: &Module) -> Snippet {
    if !backend.exports_dom() {
        return Snippet::NoDom;
    }
    snippet_of(backend.emit_module(module))
}

/// The program of `module` in the language of `backend`: what `print` gives, with the widget part
/// between the two marker comments (`azul_css::codegen::lang::widget_part` crops it). The check of
/// the snippets builds this text.
#[must_use]
pub fn print_program(backend: &dyn CodegenBackend, module: &Module) -> Snippet {
    if !backend.exports_dom() {
        return Snippet::NoDom;
    }
    snippet_of(backend.emit_program(module))
}

fn snippet_of(code: String) -> Snippet {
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

/// Writes the snippet of every widget with a constructor in every language of the page:
/// `<dir>/<language>/<file stem of the class>.<extension>`.
///
/// This is what the check of the snippets reads (`doc/widget_snippets/check_snippets.py`): each
/// file is built with the compiler of its language against the generated binding.
///
/// # Errors
/// api.json or a widget definition is wrong, or a file cannot be written.
pub fn write_all(api: &crate::api::ApiData, dir: &std::path::Path) -> Result<usize, String> {
    let latest = api
        .get_latest_version_str()
        .ok_or_else(|| "api.json has no version".to_string())?;
    let version = api
        .get_version(latest)
        .ok_or_else(|| format!("api.json has no version {latest}"))?;
    let defs = super::def::load_defs(&super::def::defs_dir())?;
    let catalog = super::catalog::build(version, &defs)?;
    let backends = backends();
    let mut written = 0usize;
    for widget in catalog.widgets.iter().filter(|w| w.gap.is_none()) {
        let module = catalog.module(widget, false)?;
        for backend in &backends {
            let Snippet::Code(code) = print_program(backend.as_ref(), &module) else {
                return Err(format!(
                    "{} prints no code for {}",
                    backend.lang(),
                    widget.class
                ));
            };
            let file = dir.join(backend.lang()).join(format!(
                "{}.{}",
                super::catalog::file_stem(&widget.class),
                backend.extension()
            ));
            std::fs::create_dir_all(file.parent().ok_or("a file without a folder")?)
                .map_err(|e| format!("{}: {e}", file.display()))?;
            std::fs::write(&file, code).map_err(|e| format!("{}: {e}", file.display()))?;
            written += 1;
        }
    }
    Ok(written)
}

#[cfg(test)]
#[path = "snippets_test.rs"]
mod snippets_test;
