//! The phone's quick-action sheets (azul's `ActionSheet`): a page's actions - Pin, Move, the
//! history, the exports and, last and in red, the Trash - from a long press on its row in the
//! sidebar's drawer, and File's old items from the `...` of the location. The sheet lies over the
//! whole frame; a scrim tap or Escape closes it. A desktop has no sheet (it has the ribbon and the
//! menu).
//!
//! The rows run the same commands the ribbon and the menu run (`actions.rs`) on the page the sheet
//! was opened for, which the long press had opened in the main view.

use azul::{
    callbacks::ActionSheetOnEventCallbackType,
    prelude::*,
    widgets::{ActionSheet, ActionSheetEvent, ActionSheetEventKind, ActionSheetItem},
};
use azul_appkit::l10n::{label, t};

use crate::{
    actions::{self, Action},
    nav::{self, SheetAction},
    ui_more, with_state, AppState, Sheet,
};

/// The command a row of a page's sheet runs; the Trash row of a page already in the Trash deletes
/// it for good.
#[must_use]
pub(crate) fn command(action: SheetAction, trashed: bool) -> Action {
    match action {
        SheetAction::TogglePin => Action::Pin,
        SheetAction::Move => Action::MovePage,
        SheetAction::Share => Action::Share,
        SheetAction::History => Action::History,
        SheetAction::ExportPdf => Action::ExportPdf,
        SheetAction::ExportMarkdown => Action::ExportMarkdown,
        SheetAction::ExportText => Action::ExportText,
        SheetAction::Delete if trashed => Action::DeleteForever,
        SheetAction::Delete => Action::Trash,
    }
}

/// What a row of a page's sheet or menu says of the page: a pinned one is unpinned, one in the Trash is deleted for good.
#[must_use]
fn row_text(row: &nav::SheetRow, trashed: bool, pinned: bool) -> &'static str {
    match row.action {
        SheetAction::Delete if trashed => "aznotes-delete-forever",
        SheetAction::TogglePin if pinned => "aznotes-unpin-page",
        _ => row.label,
    }
}

/// The rows of a page's right-click menu on a desktop - what a long press offers a phone - as (the words' key, the command): a page in the
/// Trash starts with Restore, and its red row deletes it for good.
#[must_use]
pub(crate) fn page_rows(trashed: bool, pinned: bool) -> Vec<(&'static str, Action)> {
    let mut rows = Vec::with_capacity(nav::SHEET.len() + 1);
    if trashed {
        rows.push(("aznotes-restore", Action::Restore));
    }
    for row in &nav::SHEET {
        rows.push((row_text(row, trashed, pinned), command(row.action, trashed)));
    }
    rows
}

/// The right-click menu of a page: the rows of [`page_rows`] as menu items.
#[must_use]
pub(crate) fn page_menu_items(app: &RefAny, trashed: bool, pinned: bool) -> Vec<azul::menu::MenuItem> {
    page_rows(trashed, pinned)
        .into_iter()
        .map(|(text, action)| actions::menu_item(app, text, action, false))
        .collect()
}

/// The command a row of a notebook's sheet runs on the notebook at `path`.
#[must_use]
pub(crate) fn notebook_command(action: nav::NotebookAction, path: &str) -> Action {
    match action {
        nav::NotebookAction::NewInside => Action::NewNotebookIn(path.to_string()),
        nav::NotebookAction::Rename => Action::RenameNotebook(path.to_string()),
        nav::NotebookAction::Trash => Action::TrashNotebook(path.to_string()),
    }
}

/// The right-click menu of a notebook: the rows of the notebook's sheet as menu items.
#[must_use]
pub(crate) fn notebook_menu_items(app: &RefAny, path: &str) -> Vec<azul::menu::MenuItem> {
    nav::NOTEBOOK_SHEET
        .iter()
        .map(|row| actions::menu_item(app, row.label, notebook_command(row.action, path), false))
        .collect()
}

/// The tag of the row that takes a page out of the Trash (only a page in the Trash has it).
const RESTORE_TAG: usize = 100;

/// The sheet over the frame, when a phone has one open.
pub(crate) fn sheet(s: &AppState, app: &RefAny, phone: bool) -> Option<Dom> {
    let open = s.sheet.clone().filter(|_| phone)?;
    let sheet = ActionSheet::create()
        .with_open(true)
        .with_form(s.form)
        .with_on_event(app.clone(), on_sheet as ActionSheetOnEventCallbackType);
    Some(
        match open {
            Sheet::Page(id) => page_sheet(s, sheet, &id)?,
            Sheet::File => file_sheet(s, sheet),
            Sheet::Notebook(path) => notebook_sheet(sheet, &path),
        }
        .dom(),
    )
}

/// A page's actions.
fn page_sheet(s: &AppState, sheet: ActionSheet, id: &str) -> Option<ActionSheet> {
    let note = s.library.get(id)?;
    let trashed = note.is_trashed();
    let pinned = note.meta.pinned;
    let mut sheet = sheet.with_title(note.shown_title(), crate::model::place_label(note.home_notebook()));
    if trashed {
        sheet = sheet.with_item(ActionSheetItem::create(label("aznotes-restore"), "restore_from_trash", RESTORE_TAG));
    }
    for (i, row) in nav::SHEET.iter().enumerate() {
        let text = row_text(row, trashed, pinned);
        sheet = sheet.with_item(ActionSheetItem::create(label(text), row.icon, nav::sheet_tag(i)).with_danger(row.danger));
    }
    Some(sheet)
}

/// A notebook's actions.
fn notebook_sheet(sheet: ActionSheet, path: &str) -> ActionSheet {
    let parent = path.rsplit_once('/').map_or_else(String::new, |(parent, _)| crate::model::place_label(parent));
    let mut sheet = sheet.with_title(crate::model::notebook_name(path), parent);
    for (i, row) in nav::NOTEBOOK_SHEET.iter().enumerate() {
        sheet = sheet.with_item(ActionSheetItem::create(label(row.label), row.icon, nav::sheet_tag(i)).with_danger(row.danger));
    }
    sheet
}

/// File's old items.
fn file_sheet(s: &AppState, sheet: ActionSheet) -> ActionSheet {
    let mut sheet = sheet.with_title(t("aznotes-file-sheet"), "");
    for (i, (text, icon, action)) in nav::more_sheet_rows().into_iter().enumerate() {
        let mut item = ActionSheetItem::create(label(text), icon, nav::more_tag(i));
        if let Some(why) = ui_more::why_not(s, action) {
            item = item.with_disabled_reason(t(why));
        }
        sheet = sheet.with_item(item);
    }
    sheet
}

/// The command a chosen row of `sheet` runs; `None` for a tag no row has.
#[must_use]
pub(crate) fn chosen(sheet: Option<&Sheet>, tag: usize, trashed: bool) -> Option<Action> {
    match sheet? {
        Sheet::Page(_) if tag == RESTORE_TAG && trashed => Some(Action::Restore),
        Sheet::Page(_) => nav::sheet_row_of(tag).map(|row| command(row.action, trashed)),
        Sheet::File => nav::more_of(tag).map(ui_more::action_of),
        Sheet::Notebook(path) => nav::notebook_row_of(tag).map(|row| notebook_command(row.action, path)),
    }
}

/// A row chosen runs its command; a scrim tap closes the sheet.
extern "C" fn on_sheet(mut data: RefAny, mut info: CallbackInfo, event: ActionSheetEvent) -> Update {
    let mut action = None;
    let update = with_state(&mut data, &mut info, |s, _, _| {
        let open = s.sheet.take();
        if matches!(event.kind, ActionSheetEventKind::ItemChosen) {
            let trashed = matches!(&open, Some(Sheet::Page(id)) if s.library.get(id).is_some_and(crate::model::Note::is_trashed));
            action = chosen(open.as_ref(), event.tag, trashed);
        }
        Update::RefreshDom
    });
    match action {
        Some(action) => actions::run(&mut data, &mut info, action),
        None => update,
    }
}

#[cfg(test)]
#[path = "ui_sheet_test.rs"]
mod ui_sheet_test;
