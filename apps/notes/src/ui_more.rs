//! What File held before the location took its place: New page, New notebook, the exports, the
//! version history, the command palette, the keyboard shortcuts, the settings, About and Close.
//! They are behind the more button (`more_horiz`) beside the page's title - the widget's
//! `LocationBar::with_more`, which reports `MoreClicked` - as a menu under the button on a desktop
//! and as the quick-action sheet on a phone (`ui_sheet.rs`). The rows are data (`nav::MORE`), so both
//! are made of one list; a row that cannot run now is greyed ([`why_not`]).

use azul::{menu::MenuItem, prelude::*};

use crate::{
    actions::{self, menu_item, Action},
    nav::{self, MoreAction, MoreRow},
    AppState,
};

/// The command a row of the menu runs.
#[must_use]
pub(crate) fn action_of(action: MoreAction) -> Action {
    match action {
        MoreAction::NewPage => Action::NewPage,
        MoreAction::NewNotebook => Action::NewNotebook,
        MoreAction::OpenFile => Action::OpenFile,
        MoreAction::ImportOther => Action::ImportOther,
        MoreAction::ExportPdf => Action::ExportPdf,
        MoreAction::ExportMarkdown => Action::ExportMarkdown,
        MoreAction::ExportText => Action::ExportText,
        MoreAction::Share => Action::Share,
        MoreAction::History => Action::History,
        MoreAction::Palette => Action::Palette,
        MoreAction::Shortcuts => Action::Shortcuts,
        MoreAction::Settings => Action::Settings,
        MoreAction::About => Action::About,
        MoreAction::Close => Action::CloseWindow,
    }
}

/// Why `action` cannot run now (a key of the resources), or `None` where it can: the exports and
/// the history need a page in the main view.
#[must_use]
pub(crate) fn why_not(s: &AppState, action: MoreAction) -> Option<&'static str> {
    (nav::needs_page(action) && s.open_note().is_none()).then_some("aznotes-no-note-open")
}

/// The menu under the more button of a desktop's location.
#[must_use]
pub(crate) fn menu_items(s: &AppState, app: &RefAny) -> Vec<MenuItem> {
    nav::MORE
        .iter()
        .map(|row| match row {
            MoreRow::Item { label, action, .. } => menu_item(app, label, action_of(*action), why_not(s, *action).is_some()),
            MoreRow::Separator => MenuItem::Separator,
        })
        .collect()
}

/// The more button was clicked on a desktop: the menu opens under it.
pub(crate) fn open_menu(info: &mut CallbackInfo, app: &RefAny, s: &AppState) {
    actions::open_menu_below(info, menu_items(s, app));
}

#[cfg(test)]
#[path = "ui_more_test.rs"]
mod ui_more_test;
