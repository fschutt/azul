//! The code of a widget in every language: the IR of its definition, printed by the code
//! generators of `azul_css::codegen`.
//!
//! Nothing here is written by hand. A language whose printer does not print DOM construction
//! says so instead of showing an empty box.
//!
//! The page shows what a reader copies: the function. The printers also write the banner, the
//! imports and the scaffold of a file, because the same printers write the files that users
//! build. Those files stay as they are; only the text of the page is cut down, here.

use azul_css::codegen::{all_backends, ir::Module, lang::widget_part, CodegenBackend};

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
    /// `true` for XML and JSON: a format of the definition, not a language of the site. The
    /// language of the site stays as it is while one of them shows.
    pub format: bool,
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
            format: false,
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

/// The snippet of `module` in the language of `backend`, as the page shows and copies it: the
/// widget part of the program, without banner, imports and file scaffold (see [`page_text`]).
#[must_use]
pub fn print(backend: &dyn CodegenBackend, module: &Module) -> Snippet {
    if !backend.exports_dom() {
        return Snippet::NoDom;
    }
    snippet_of(page_text(
        backend.lang(),
        widget_part(&backend.emit_program(module)),
    ))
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

/// How the printer of one language frames the widget part: lines of the part that are no code
/// of the widget.
struct Frame {
    /// The language id of the printer.
    lang: &'static str,
    /// The lines at the top of the part that start with one of these (after the indentation)
    /// are cut: the imports, the package or module line.
    lead: &'static [&'static str],
    /// A line that ends the frame at the top: it is cut with every line before it.
    through: Option<&'static str>,
    /// The lines at the bottom of the part that start with one of these are cut.
    trail: &'static [&'static str],
}

/// The frame of every shipped language, as the printers write it. A printer that writes the
/// frame outside the widget part (the banner and the imports of most languages sit before the
/// begin marker) needs no entry for those lines.
#[rustfmt::skip]
static FRAMES: &[Frame] = &[
    Frame { lang: "c", lead: &["#include"], through: None, trail: &[] },
    Frame { lang: "cpp", lead: &["#include", "#pragma"], through: None, trail: &[] },
    Frame { lang: "rust", lead: &["#[allow(unused_imports)]", "use "], through: None, trail: &[] },
    Frame { lang: "csharp", lead: &["using "], through: None, trail: &[] },
    Frame { lang: "java", lead: &["import ", "package "], through: None, trail: &[] },
    Frame { lang: "kotlin", lead: &["import ", "package "], through: None, trail: &[] },
    Frame { lang: "scala", lead: &["import ", "package "], through: None, trail: &[] },
    Frame {
        lang: "lua",
        lead: &["local azul = require", "local ffi = require", "local C = azul.C", "local M = {}"],
        through: None,
        trail: &[],
    },
    Frame { lang: "ruby", lead: &["require "], through: None, trail: &[] },
    Frame {
        lang: "node",
        lead: &["'use strict'", "const azul = require", "const lib = azul.__lib"],
        through: None,
        trail: &["module.exports"],
    },
    Frame { lang: "ocaml", lead: &["open "], through: None, trail: &[] },
    Frame {
        lang: "zig",
        lead: &["const std = @import", "const azul = @import", "const C = azul.C;"],
        through: None,
        trail: &[],
    },
    Frame { lang: "go", lead: &["package ", "import "], through: None, trail: &[] },
    // the declaration of the unit comes before `implementation`, the function after it
    Frame { lang: "pascal", lead: &[], through: Some("implementation"), trail: &[] },
    // the `public ::` lines come before `contains`, the function after it
    Frame { lang: "fortran", lead: &[], through: Some("contains"), trail: &[] },
    Frame { lang: "haskell", lead: &["module ", "import "], through: None, trail: &[] },
    Frame { lang: "python", lead: &["from azul import", "import azul"], through: None, trail: &[] },
    Frame { lang: "d", lead: &["module ", "import "], through: None, trail: &[] },
    Frame { lang: "crystal", lead: &["require "], through: None, trail: &[] },
    Frame { lang: "swift", lead: &["import "], through: None, trail: &[] },
];

/// The banner the printers write on the first line.
const BANNER: &str = "Generated by azul-css codegen";

/// The text of the page for `part`, the widget part of a program in language `lang`: the
/// function as a reader copies it. The banner, the imports and the package, module and export
/// lines are cut, and so is the indentation of the scaffold the function sits in (a class, a
/// module). The code of the function is as the printer wrote it.
#[must_use]
pub fn page_text(lang: &str, part: &str) -> String {
    let frame = FRAMES.iter().find(|f| f.lang == lang);
    let mut lines: Vec<&str> = part.lines().collect();
    if let Some(end) = frame
        .and_then(|f| f.through)
        .and_then(|word| lines.iter().position(|l| l.trim() == word))
    {
        lines.drain(..=end);
    }
    let starts = |line: &str, words: &[&str]| {
        let line = line.trim();
        words.iter().any(|w| line.starts_with(w))
    };
    let lead = frame.map_or(&[][..], |f| f.lead);
    let trail = frame.map_or(&[][..], |f| f.trail);
    let mut top = 0;
    while top < lines.len() {
        let line = lines[top];
        if lang == "go" && line.trim() == "import (" {
            // a block of imports ends with a line of its own; check before `starts(line, lead)`
            // because `import (` also starts with `"import "`
            top += lines[top..]
                .iter()
                .position(|l| l.trim() == ")")
                .map_or(1, |n| n + 1);
        } else if line.trim().is_empty() || line.contains(BANNER) || starts(line, lead) {
            top += 1;
        } else {
            break;
        }
    }
    let mut bottom = lines.len();
    while bottom > top && (lines[bottom - 1].trim().is_empty() || starts(lines[bottom - 1], trail))
    {
        bottom -= 1;
    }
    let lines = &lines[top..bottom];
    let indent = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    let mut out = String::new();
    for line in lines {
        out.push_str(line.get(indent..).unwrap_or(""));
        out.push('\n');
    }
    out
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
