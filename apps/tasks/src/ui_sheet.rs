//! The phone's quick-action sheets (azul's `ActionSheet`): a task's actions - Complete, Start (where the board is),
//! Flag, Due today, Due tomorrow, Move to and, last and in red, Delete - from a long press on its row, and File's old items from the
//! `...` of the location. Move to opens a second sheet with the lists: the task goes to the one that is chosen. The sheet lies over
//! the whole frame; a scrim tap or Escape closes it. A desktop has no sheet (it has the ribbon and the menu).
//!
//! The rows run the same commands the ribbon and the menu run (`chrome::run`) on the task the sheet was
//! opened for, which the long press had selected.

use azul::{
    callbacks::ActionSheetOnEventCallbackType,
    prelude::*,
    str::String as AzString,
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

/// The command a row of a task's sheet runs; Move to runs none (it opens the sheet of the lists).
#[must_use]
pub fn command_of(action: SheetAction) -> Option<Command> {
    match action {
        SheetAction::Complete => Some(Command::Complete),
        SheetAction::Start => Some(Command::Start),
        SheetAction::Flag => Some(Command::Flag),
        SheetAction::Today => Some(Command::DueToday),
        SheetAction::Tomorrow => Some(Command::DueTomorrow),
        SheetAction::MoveTo => None,
        SheetAction::Delete => Some(Command::Delete),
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
            Sheet::MoveTo(id) => move_sheet(s, sheet, &id)?,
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

/// The lists a task can move to, in the sidebar's order: the task's title over "Move to...", a row for each list. A row's tag is its place in
/// that order plus one.
fn move_sheet(s: &Tasks, sheet: ActionSheet, id: &str) -> Option<ActionSheet> {
    let task = &s.tasks[s.index_of(id)?];
    let mut sheet = sheet.with_title(task.title.as_str(), t("aztasks-move-to"));
    for (place, &list) in views::lists_in_nav_order(&s.lists).iter().enumerate() {
        sheet = sheet.with_item(ActionSheetItem::create(
            AzString::from(s.lists[list].name.as_str()),
            "checklist",
            move_tag(place),
        ));
    }
    Some(sheet)
}

/// The tag of the row of the list at `place` of the move sheet.
#[must_use]
pub fn move_tag(place: usize) -> usize {
    place + 1
}

/// The place in the sidebar's order of the list a tag of the move sheet names.
#[must_use]
pub fn move_place_of(tag: usize) -> Option<usize> {
    tag.checked_sub(1)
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

/// The command a chosen row of `sheet` runs; `None` for a tag no row has and for the rows that run none (Move to, a list of the move sheet).
#[must_use]
pub fn chosen(sheet: Option<&Sheet>, tag: usize) -> Option<Command> {
    match sheet? {
        Sheet::Task(_) => nav::sheet_row_of(tag).and_then(|row| command_of(row.action)),
        Sheet::File => nav::more_of(tag).map(ui_more::command_of),
        Sheet::MoveTo(_) => None,
    }
}

/// A row chosen runs its command; a scrim tap closes the sheet.
extern "C" fn on_sheet(mut data: RefAny, mut info: CallbackInfo, event: ActionSheetEvent) -> Update {
    with_tasks(&mut data, &mut info, |info, app, s| {
        let open = s.sheet.take();
        if !matches!(event.kind, ActionSheetEventKind::ItemChosen) {
            return;
        }
        // a task's sheet acts on the task it was opened for
        match &open {
            Some(Sheet::Task(id)) => {
                s.select(id, false, false);
                s.sync_drafts();
                if nav::sheet_row_of(event.tag).is_some_and(|row| row.action == SheetAction::MoveTo) {
                    s.sheet = Some(Sheet::MoveTo(id.clone()));
                    return;
                }
            }
            Some(Sheet::MoveTo(id)) => {
                s.select(id, false, false);
                if let Some(place) = move_place_of(event.tag) {
                    chrome::move_selected(info, app, s, place);
                }
                return;
            }
            _ => {}
        }
        if let Some(command) = chosen(open.as_ref(), event.tag) {
            chrome::run(info, app, s, command);
        }
    })
}

#[cfg(test)]
#[path = "ui_sheet_test.rs"]
mod ui_sheet_test;
