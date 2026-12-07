//! The phone's quick-action sheets (azul's `ActionSheet`): a task's actions - Complete, Start (where the board is),
//! Flag, Due today, Due tomorrow and, last and in red, Delete - from a long press on its row, and File's old items from the
//! `...` of the location. The sheet lies over the whole frame; a scrim tap or Escape closes it. A desktop
//! has no sheet (it has the ribbon and the menu).
//!
//! The rows run the same commands the ribbon and the menu run (`chrome::run`) on the task the sheet was
//! opened for, which the long press had selected.

use azul::{
    callbacks::ActionSheetOnEventCallbackType,
    prelude::*,
    widgets::{ActionSheet, ActionSheetEvent, ActionSheetEventKind, ActionSheetItem},
};
use azul_appkit::l10n::{label, t};
use chrono::NaiveDateTime;

use crate::{
    chrome::{self, Command},
    nav::{self, SheetAction},
    state::{Sheet, Tasks},
    ui_more, views,
    with_tasks,
};

/// The command a row of a task's sheet runs.
#[must_use]
pub fn command_of(action: SheetAction) -> Command {
    match action {
        SheetAction::Complete => Command::Complete,
        SheetAction::Start => Command::Start,
        SheetAction::Flag => Command::Flag,
        SheetAction::Today => Command::DueToday,
        SheetAction::Tomorrow => Command::DueTomorrow,
        SheetAction::Delete => Command::Delete,
    }
}

/// The sheet over the frame, when a phone has one open.
pub fn sheet(s: &Tasks, app: &RefAny, now: NaiveDateTime) -> Option<Dom> {
    let open = s.sheet.clone().filter(|_| s.phone)?;
    let sheet = ActionSheet::create()
        .with_open(true)
        .with_form(s.form)
        .with_on_event(app.clone(), on_sheet as ActionSheetOnEventCallbackType);
    Some(
        match open {
            Sheet::Task(id) => task_sheet(s, sheet, &id, now)?,
            Sheet::File => file_sheet(s, sheet),
        }
        .dom(),
    )
}

/// A task's actions: its title over its due day, the rows of `nav::SHEET`.
fn task_sheet(s: &Tasks, sheet: ActionSheet, id: &str, now: NaiveDateTime) -> Option<ActionSheet> {
    let task = &s.tasks[s.index_of(id)?];
    let due = views::due_label(task, now.date()).unwrap_or_default();
    let mut sheet = sheet.with_title(task.title.as_str(), due);
    // the Start row is for the board's tasks: Doing is a column there and nowhere else
    let board = s.board && matches!(s.view, views::View::List(_));
    for (i, row) in nav::SHEET.iter().enumerate() {
        if !nav::sheet_has(row.action, board, task.is_done()) {
            continue;
        }
        // the Complete, Start and Flag rows say what a tap does now
        let (icon, text) = match row.action {
            SheetAction::Complete => nav::complete_row(task.is_done()),
            SheetAction::Start => nav::start_row(task.started.is_some()),
            SheetAction::Flag => nav::flag_row(task.flagged),
            _ => (row.icon, row.label),
        };
        sheet = sheet.with_item(ActionSheetItem::create(label(text), icon, nav::sheet_tag(i)).with_danger(row.danger));
    }
    Some(sheet)
}

/// File's old items.
fn file_sheet(s: &Tasks, sheet: ActionSheet) -> ActionSheet {
    let mut sheet = sheet.with_title(t("aztasks-file-sheet"), "");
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
pub fn chosen(sheet: Option<&Sheet>, tag: usize) -> Option<Command> {
    match sheet? {
        Sheet::Task(_) => nav::sheet_row_of(tag).map(|row| command_of(row.action)),
        Sheet::File => nav::more_of(tag).map(ui_more::command_of),
    }
}

/// A row chosen runs its command; a scrim tap closes the sheet.
extern "C" fn on_sheet(mut data: RefAny, mut info: CallbackInfo, event: ActionSheetEvent) -> Update {
    with_tasks(&mut data, &mut info, |info, app, s| {
        let open = s.sheet.take();
        if matches!(event.kind, ActionSheetEventKind::ItemChosen) {
            // a task's sheet acts on the task it was opened for
            if let Some(Sheet::Task(id)) = &open {
                s.select(id, false, false);
                s.sync_drafts();
            }
            if let Some(command) = chosen(open.as_ref(), event.tag) {
                chrome::run(info, app, s, command);
            }
        }
    })
}

#[cfg(test)]
#[path = "ui_sheet_test.rs"]
mod ui_sheet_test;
