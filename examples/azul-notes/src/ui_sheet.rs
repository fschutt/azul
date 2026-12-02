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
        SheetAction::History => Action::History,
        SheetAction::ExportPdf => Action::ExportPdf,
        SheetAction::ExportMarkdown => Action::ExportMarkdown,
        SheetAction::Delete if trashed => Action::DeleteForever,
        SheetAction::Delete => Action::Trash,
    }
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
        }
        .dom(),
    )
}

/// A page's actions.
fn page_sheet(s: &AppState, sheet: ActionSheet, id: &str) -> Option<ActionSheet> {
    let note = s.library.get(id)?;
    let trashed = note.is_trashed();
    let mut sheet = sheet.with_title(note.display_title(), note.home_notebook().replace('/', " \u{203a} "));
    if trashed {
        sheet = sheet.with_item(ActionSheetItem::create(label("aznotes-restore"), "restore_from_trash", RESTORE_TAG));
    }
    for (i, row) in nav::SHEET.iter().enumerate() {
        let text = if row.action == SheetAction::Delete && trashed {
            "aznotes-delete-forever"
        } else {
            row.label
        };
        sheet = sheet.with_item(ActionSheetItem::create(label(text), row.icon, nav::sheet_tag(i)).with_danger(row.danger));
    }
    Some(sheet)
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
