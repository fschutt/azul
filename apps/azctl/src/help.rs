//! The Help page: how to use AzCtl, the runbooks (what to do and where in AzCtl), and what
//! can happen - Markdown under `apps/azctl/help/<language>/`, rendered read-only through
//! azul's rich text (`RichTextDoc::create_from_markdown`). The page follows the window's
//! language: English, or German when the language is German.

use azul::{
    prelude::*,
    widgets::{RichTextDoc, RichTextEditor, RichTextEditorState},
};

use crate::{
    ids,
    l10n::{self, t},
    pages::Page,
    ui::vcol,
    AzCtl,
};

/// The three parts, in the sidebar's order (`pages::HELP_SECTIONS` names them).
const EN: [&str; 3] = [
    include_str!("../help/en/using.md"),
    include_str!("../help/en/runbooks.md"),
    include_str!("../help/en/happen.md"),
];
const DE: [&str; 3] = [
    include_str!("../help/de/using.md"),
    include_str!("../help/de/runbooks.md"),
    include_str!("../help/de/happen.md"),
];

/// The Markdown of part `section` in the language of the layout pass.
#[must_use]
pub fn markdown(section: usize) -> &'static str {
    let german = l10n::locale().starts_with("de");
    let parts = if german { &DE } else { &EN };
    parts[section.min(parts.len() - 1)]
}

/// The Help page: the shown part as a read-only document.
pub fn view(s: &AzCtl, _app: &RefAny) -> Dom {
    let section = s.filters.section(Page::Help);
    let doc = RichTextDoc::create_from_markdown(markdown(section));
    let state = RichTextEditorState::create(doc);
    let name = Page::Help
        .sections()
        .get(section)
        .map_or_else(|| t("azctl-page-help"), |x| t(x.title));
    vcol(
        "min-width: 0px;",
        vec![RichTextEditor::create(state)
            .with_read_only(true)
            .with_id(ids::id(ids::HELP))
            .with_accessibility_name(name)
            .dom()],
    )
}

#[cfg(test)]
#[path = "tests/help_tests.rs"]
mod tests;
