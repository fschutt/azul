//! DOM half of Azul's code generator (enabled with the `codegen` feature).
//!
//! [`dom`] lowers XML markup into [`azul_css::codegen::ir`], and [`project`] combines DOM and CSS
//! lowering to emit source files or full projects via [`azul_css::codegen::lang`].
//! Use [`backend`] as the entry point to look up a target language printer.

use alloc::{boxed::Box, string::String};

use azul_css::codegen::{backend_for, ir::Ident, supported_languages, CodegenBackend};

pub mod dom;
pub mod project;

/// The code generator for `language` (an id or an alias of
/// [`azul_css::codegen::supported_languages`]).
///
/// # Errors
/// An unknown language; the message lists the available ones.
pub fn backend(language: &str) -> Result<Box<dyn CodegenBackend>, String> {
    backend_for(language).ok_or_else(|| {
        format!(
            "no code generator for {language:?}; available: {}",
            supported_languages()
        )
    })
}

/// `render_<base>` in snake case: the name of the render function the code
/// export gives a subtree, a page, or a component (`card` -> `render_card`,
/// `my-card` -> `render_my_card`).
#[must_use]
pub fn render_fn_name(base: &str) -> String {
    format!("render_{}", Ident::from_text(base).snake())
}

/// The warning a DOM export carries when `b`'s printer does not print DOM
/// construction (it prints the reason, item by item, instead of a UI).
#[must_use]
pub fn dom_warning(b: &dyn CodegenBackend) -> Option<String> {
    (!b.exports_dom()).then(|| {
        format!(
            "the {} printer does not print DOM construction yet: the code says why instead of \
             building the UI",
            b.display_name()
        )
    })
}
