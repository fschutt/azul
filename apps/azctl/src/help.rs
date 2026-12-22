//! The Help page: how to use AzCtl and what can happen (the runbooks are a page of their own, as
//! checklists) - Markdown under `apps/azctl/help/<language>/`, rendered read-only through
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

/// The two parts, in the sidebar's order (`pages::HELP_SECTIONS` names them).
const EN: [&str; 2] = [
    include_str!("../help/en/using.md"),
    include_str!("../help/en/happen.md"),
];
const DE: [&str; 2] = [
    include_str!("../help/de/using.md"),
    include_str!("../help/de/happen.md"),
];

/// The architecture of the whole system (`planning/architecture.md`), shown as the third part in
/// every language: the one document an operator reads to know how the storage, the apps and the
/// workspace fit together. It is a reference, so it names `azctl` commands, unlike the two parts
/// above.
pub const ARCHITECTURE: &str = include_str!("../../../planning/architecture.md");

/// The Help page's part that shows [`ARCHITECTURE`] (`pages::HELP_SECTIONS` names it).
pub const ARCHITECTURE_SECTION: usize = 2;

/// The Markdown of part `section` in the language of the layout pass.
#[must_use]
pub fn markdown(section: usize) -> &'static str {
    if section == ARCHITECTURE_SECTION {
        return ARCHITECTURE;
    }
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
