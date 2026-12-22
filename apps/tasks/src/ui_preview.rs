//! The task in azul's `Preview`: the task ITSELF - its check box, its title, a line of what it is - and
//! nothing else. What the old reading pane piled into one column is behind small (?) buttons in the
//! Preview's header (`nav::DETAILS`): the schedule (due day and time, repeat, reminder), the steps, the
//! notes, the properties (priority, flag, list, tags) and the files. With several tasks selected the
//! Preview holds the commands for them, with a list's settings open it holds those; with nothing chosen
//! it says what to do.
//!
//! On a desktop the Preview is docked at the right of the list; on a phone it is the bottom pane (four
//! detents, a tap on its grip toggles the peek and the half), open while a task is chosen, and the
//! SELECTION and the Preview follow the task at the TOP EDGE of the list while the list scrolls
//! (`list::on_list_scrolled`, `Tasks::scrolled`); a tap holds them until the list is scrolled on. The
//! View tab's switch hides it for good.
//!
//! The sizes of the text written here are in `rem`, never in px: a system text size that the engine
//! applies at the root reaches them without a line of this file changing.

use azul::{
    callbacks::PreviewOnEventCallbackType,
    prelude::*,
    shells::ShellEmptyState,
    widgets::{Preview, PreviewDetail, PreviewEvent, PreviewEventKind},
};
use azul_appkit::{
    l10n::{label, t, t_args, Arg},
    shell::titled_pane,
};
use chrono::NaiveDateTime;

use crate::{
    chrome::{self, Command},
    detail, ids, listedit,
    nav::{self, DetailKind},
    state::Tasks,
};

/// The widest or tallest a Preview is taken to be from what a drag reported, px.
pub const PREVIEW_SIZE_MAX: f32 = 4_000.0;

/// A pane size a drag reported, held to what the app keeps: a number that is no size is 0 (the
/// widget's default), a size beyond [`PREVIEW_SIZE_MAX`] is the limit.
#[must_use]
pub fn clamped_preview_size(size: f32) -> f32 {
    if size.is_finite() && size > 0.0 {
        size.min(PREVIEW_SIZE_MAX)
    } else {
        0.0
    }
}

/// The Preview of the window now; `None` where it has none (the View tab switched it off: the body is
/// the whole window).
pub fn preview(s: &Tasks, app: &RefAny, now: NaiveDateTime) -> Option<Preview> {
    if !s.show_preview {
        return None;
    }
    let open = nav::preview_open(s.show_preview, s.phone, s.selection.len(), s.editing_list.is_some());
    // the (?) buttons belong to the one task in the pane
    let one_task = s.editing_list.is_none() && s.selection.len() <= 1;
    let buttons = if one_task && s.selected_task().is_some() { nav::DETAILS.len() } else { 0 };
    let mut preview = titled_pane(Preview::create(Dom::create_div(), pane(s, app, now)), &title(s), buttons, s.phone)
        .with_size(clamped_preview_size(s.preview_size))
        .with_form(s.form)
        .with_dom_id(ids::PREVIEW)
        .with_open(open)
        .with_on_event(app.clone(), on_preview as PreviewOnEventCallbackType);
    if one_task {
        if let Some(task) = s.selected_task() {
            let today = now.date();
            for row in &nav::DETAILS {
                let content = match row.kind {
                    DetailKind::Schedule => detail::schedule_dom(s, app, task, today),
                    DetailKind::Steps => detail::steps_dom(s, app, task),
                    DetailKind::Notes => detail::notes_dom(s, app, task),
                    DetailKind::Organize => detail::organize_dom(s, app, task),
                    DetailKind::Files => detail::files_dom(app, task, today),
                };
                preview = preview.with_detail(PreviewDetail::create(label(row.label), content).with_icon(row.icon));
            }
        }
    }
    Some(preview)
}

/// The Preview's title: what the pane shows - a task, the selection, a list's settings.
fn title(s: &Tasks) -> String {
    if s.editing_list.is_some() {
        t("aztasks-list-settings")
    } else if s.selection.len() > 1 {
        t_args("aztasks-selected", &[("count", Arg::from(s.selection.len()))])
    } else {
        t("aztasks-preview-title")
    }
}

/// The pane: a list's settings, the commands for the selection, the one task, or the empty state.
fn pane(s: &Tasks, app: &RefAny, now: NaiveDateTime) -> Dom {
    if let Some(list) = &s.editing_list {
        listedit::pane(s, app, list)
    } else if s.selection.len() > 1 {
        listedit::bulk(s, app)
    } else if let Some(task) = s.selected_task() {
        detail::task_pane(s, app, task, now)
    } else {
        ShellEmptyState::create(label("aztasks-no-task-selected"))
            .with_icon("checklist")
            .dom()
    }
}

/// The pane's size as a drag reports it: kept for the next build. The foot row "Collapse" closes the pane as the View tab's
/// Preview switch does (the pane is shown, so the command hides it).
extern "C" fn on_preview(mut data: RefAny, mut info: CallbackInfo, event: PreviewEvent) -> Update {
    if event.kind == PreviewEventKind::Collapsed {
        return crate::with_tasks(&mut data, &mut info, |info, app, s| {
            chrome::run(info, app, s, Command::TogglePreview);
        });
    }
    let Some(mut s) = data.downcast_mut::<Tasks>() else {
        return Update::DoNothing;
    };
    s.preview_size = clamped_preview_size(event.size);
    // while the pane is dragged the widget moves it; a rebuild is for where it settled
    if event.kind == PreviewEventKind::Settled {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

#[cfg(test)]
#[path = "ui_preview_test.rs"]
mod ui_preview_test;
