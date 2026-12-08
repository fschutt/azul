//! CSS-to-source code generator (gated by the `codegen` feature).
//!
//! Pipeline: CSS text (`parser2`) -> `Css` -> [`lower`] -> [`ir::Module`] -> [`lang`] backend.
//! Entry points: [`backend_for`], [`all_backends`], and [`CodegenBackend`]
//! (`emit_css`, `emit_stylesheet`, `emit_project`).
//! [`format`] holds the legacy `FormatAsRustCode` formatter; DOM lowering lives in `azul_core::codegen`.

use alloc::{boxed::Box, string::String, vec::Vec};

use crate::css::Css;

pub mod doc;
pub mod format;
pub mod ir;
pub mod lang;
pub mod lower;
pub mod lower_types;

/// The api.json version the generated build files depend on.
pub use crate::AZUL_VERSION;

/// One emitted source artifact (e.g. `src/main.rs`, `Cargo.toml`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedFile {
    /// Project-root-relative path, `/`-separated.
    pub path: String,
    pub contents: String,
}

/// A code-generation target language.
pub trait CodegenBackend {
    /// Stable identifier (`"rust"`, `"c"`, `"cpp"`, `"python"`, ...).
    fn lang(&self) -> &'static str;

    /// Other names [`backend_for`] accepts (`"c++"`, `"py"`, ...).
    fn aliases(&self) -> &'static [&'static str] {
        &[]
    }

    /// Human-readable name (`"C++"`).
    fn display_name(&self) -> &'static str;

    /// File extension of [`CodegenBackend::emit_module`] output (no dot).
    fn extension(&self) -> &'static str;

    /// `true` if this printer prints DOM construction (builder methods,
    /// item parameters, apps - see the DOM section of [`ir`]); otherwise a
    /// DOM item comes out as "not expressible" with the reason.
    fn exports_dom(&self) -> bool {
        false
    }

    /// Print a lowered module (the snippet: imports + one function per item).
    fn emit_module(&self, module: &ir::Module) -> String;

    /// The widget as a single-file program: the imports, the widget part between the markers
    /// ([`lang::WIDGET_BEGIN`], [`lang::WIDGET_END`], in the comment style of the language), the rest
    /// of the file. The page crops with [`lang::widget_part`]; the check of the snippets builds
    /// the whole text.
    ///
    /// The markers are found as the lines `module` adds to the same program without items, so no
    /// printer writes them: the shared rule in [`lang::mark_widget`].
    fn emit_program(&self, module: &ir::Module) -> String {
        let mut program = module.clone();
        let mut frame = module.clone();
        frame.items.clear();
        let app = if program.app.is_none() {
            program.items.first().map(|first| ir::AppSpec {
                title: String::new(),
                root: first.name.clone(),
                is_body: false,
            })
        } else {
            None
        };
        if let Some(app) = app {
            program.app = Some(app.clone());
            frame.app = Some(app);
        }
        lang::mark_widget(
            lang::comment_style_of(self.lang()),
            &self.emit_module(&program),
            &self.emit_module(&frame),
        )
    }

    /// A buildable standalone project around `module` (build file + the
    /// snippet + a `main` that builds every item). Paths are root-relative.
    fn emit_project_files(&self, module: &ir::Module) -> Vec<GeneratedFile>;

    /// The stylesheet as named styles (one `CssPropertyWithConditionsVec`
    /// per base selector, conditions as `apply_if`) - see [`lower::lower_styles`].
    fn emit_css(&self, css: &Css) -> String {
        self.emit_module(&lower::lower_styles(css))
    }

    /// The exact `Css` value - see [`lower::lower_stylesheet`].
    fn emit_stylesheet(&self, css: &Css) -> String {
        self.emit_module(&lower::lower_stylesheet(css))
    }

    /// A standalone project around [`CodegenBackend::emit_css`].
    fn emit_project(&self, css: &Css) -> Vec<GeneratedFile> {
        self.emit_project_files(&lower::lower_styles(css))
    }
}

/// Look up a backend by its [`CodegenBackend::lang`] id or an alias.
#[must_use]
pub fn backend_for(lang: &str) -> Option<Box<dyn CodegenBackend>> {
    lang::by_name(lang)
}

/// Every backend, in documentation order.
#[must_use]
pub fn all_backends() -> Vec<Box<dyn CodegenBackend>> {
    lang::all()
}

/// `"rust, c, cpp, ..."` - for error messages.
#[must_use]
pub fn supported_languages() -> String {
    lang::supported_list()
}
