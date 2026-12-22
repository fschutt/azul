//! What File held before the location took its place: Import, the exports, the settings, the
//! keyboard shortcuts, About and Close. They are behind the more button (`more_horiz`) beside the
//! location's name - the widget's `LocationBar::with_more`, which reports `MoreClicked` - as a menu
//! under the button on a desktop and as the quick-action sheet on a phone (`ui_sheet.rs`). The rows
//! are data (`nav::MORE`), so both are made of one list; a row that cannot run now is greyed
//! ([`why_not`]).

use azul::{menu::MenuItem, prelude::*};

use crate::{
    actions::{self, Action},
    nav::{self, MoreAction, MoreRow},
    ui::{self, ContactsApp},
    ui_sheet::Sheet,
};

/// The command a row of the menu or the sheet runs.
#[must_use]
pub(crate) fn action_of(action: MoreAction) -> Action {
    match action {
        MoreAction::Import => Action::Import,
        MoreAction::ImportOther => Action::ImportOther,
        MoreAction::ExportList => Action::ExportList,
        MoreAction::PrintList => Action::PrintList,
        MoreAction::Settings => Action::Settings,
        MoreAction::Shortcuts => Action::Shortcuts,
        MoreAction::About => Action::About,
        MoreAction::Close => Action::CloseWindow,
    }
}

/// Why `action` cannot run now (a key of the resources), or `None` where it can: the exports need
/// contacts.
#[must_use]
pub(crate) fn why_not(s: &ContactsApp, action: MoreAction) -> Option<&'static str> {
    (nav::needs_contacts(action) && s.book.is_empty()).then_some("azcontacts-nothing-to-export")
}

/// The menu under the more button of a desktop's location.
#[must_use]
pub(crate) fn menu_items(s: &ContactsApp, app: &RefAny) -> Vec<MenuItem> {
    nav::MORE
        .iter()
        .map(|row| match row {
            MoreRow::Item { label, action, .. } => {
                actions::menu_item(app, label, action_of(*action), why_not(s, *action).is_some())
            }
            MoreRow::Separator => MenuItem::Separator,
        })
        .collect()
}

/// The more button was clicked: a desktop's menu opens under it; a phone's sheet opens.
pub(crate) fn open(data: &mut RefAny, info: &mut CallbackInfo) -> Update {
    ui::with_app(data, info, |s, info, app| {
        if s.phone {
            s.sheet = Some(Sheet::File);
        } else {
            actions::open_menu_below(info, menu_items(s, app));
        }
    })
}

#[cfg(test)]
#[path = "ui_more_test.rs"]
mod ui_more_test;
