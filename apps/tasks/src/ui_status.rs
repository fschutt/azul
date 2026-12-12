//! The footer line of the frame - the command bar of the wireframe, idle: it says the status of the
//! window (what is due, how many tasks are open) and ends in the save state as the kit's floppy disk
//! with a green, yellow or red dot, not as a word - and the status slot of the sidebar: the save
//! state as a pie (a tap gives a short popover; where a write failed it holds "Retry") and the
//! overdue tasks as a badge.

use azul::{
    callbacks::ButtonOnClickCallbackType,
    prelude::*,
    widgets::{ButtonType, PieTone, SidebarStatus},
};
use azul_appkit::{
    docs::DocSync,
    docs_ui::save_icon,
    l10n::{label, t, t_args, Arg},
};
use chrono::NaiveDateTime;

use crate::{
    ids,
    state::Tasks,
    views::{self, Smart},
};

/// How the changes stand: read, being written, not written (some failed), or saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveState {
    /// The files are not read yet.
    Reading,
    /// This many writes are waiting or on their way.
    Saving(usize),
    /// This many writes failed (the retry writes them again).
    Failed(usize),
    Saved,
}

/// The save state from the write queue: `failures` writes that failed, `waiting` queued or in flight,
/// `files` file jobs running (attachments, moves), `loaded` whether the files were read.
#[must_use]
pub fn save_state_of(loaded: bool, failures: usize, waiting: usize, files: usize) -> SaveState {
    if failures > 0 {
        SaveState::Failed(failures)
    } else if waiting > 0 || files > 0 {
        SaveState::Saving(waiting.max(1))
    } else if !loaded {
        SaveState::Reading
    } else {
        SaveState::Saved
    }
}

/// The save state of the window now.
#[must_use]
pub fn save_state(s: &Tasks) -> SaveState {
    save_state_of(
        s.loaded,
        s.queue.failures().len(),
        s.queue.pending() + s.queue.in_flight(),
        s.files.running,
    )
}

/// The pie of a save state: how far it is and what that means.
#[must_use]
pub fn save_pie(state: SaveState) -> (f32, PieTone) {
    match state {
        SaveState::Saved => (1.0, PieTone::Good),
        SaveState::Saving(_) | SaveState::Reading => (0.5, PieTone::Busy),
        SaveState::Failed(_) => (1.0, PieTone::Danger),
    }
}

/// What a save state says, in the window's language.
#[must_use]
pub fn save_text(state: SaveState) -> String {
    match state {
        SaveState::Reading => t("aztasks-status-reading"),
        SaveState::Saving(n) => t_args("aztasks-status-saving", &[("count", Arg::from(n))]),
        SaveState::Failed(n) => t_args("aztasks-status-not-saved", &[("count", Arg::from(n))]),
        SaveState::Saved => t("aztasks-status-saved"),
    }
}

/// The words the status line adds for a save state. A saved or a saving state is the icon's to say. Only what the icon cannot say
/// stays in words: that the files are being read, and how many writes failed, with the way to try again.
#[must_use]
pub fn save_words(state: SaveState) -> Option<String> {
    match state {
        SaveState::Reading | SaveState::Failed(_) => Some(save_text(state)),
        SaveState::Saving(_) | SaveState::Saved => None,
    }
}

/// The save state as the kit's icon says it. While the files are read there is no state to show yet.
#[must_use]
pub fn sync_of(state: SaveState) -> Option<DocSync> {
    match state {
        SaveState::Reading => None,
        SaveState::Saving(_) => Some(DocSync::Saving),
        SaveState::Failed(_) => Some(DocSync::Failed),
        SaveState::Saved => Some(DocSync::Saved),
    }
}

/// The status line: "5 due today · 1 overdue", "21 open" and, where the icon cannot say it, the save state ([`save_words`]); `·` between.
#[must_use]
pub fn status_text(s: &Tasks, now: NaiveDateTime) -> String {
    let (due_today, overdue) = views::summary(&s.tasks, now);
    let mut due = t_args("aztasks-status-due-today", &[("count", Arg::from(due_today))]);
    if overdue > 0 {
        due.push_str(" \u{b7} ");
        due.push_str(&t_args("aztasks-status-overdue", &[("count", Arg::from(overdue))]));
    }
    let open = views::smart_count(Smart::All, &s.tasks, now.date());
    let mut parts = vec![due, t_args("aztasks-status-open", &[("count", Arg::from(open))])];
    parts.extend(save_words(save_state(s)));
    parts.join(" \u{b7} ")
}

/// Whether the footer has nothing to say. A phone has no standing status line (the sidebar's slot holds
/// the save state and the overdue badge): its footer speaks only while a write is failing.
#[must_use]
pub fn is_silent(phone: bool, state: SaveState) -> bool {
    phone && !matches!(state, SaveState::Failed(_))
}

/// The footer: the status and the save icon at its end, in the danger ink while a write is failing.
pub fn footer(s: &Tasks, now: NaiveDateTime) -> Dom {
    if is_silent(s.phone, save_state(s)) {
        return Dom::create_div();
    }
    let ink = if matches!(save_state(s), SaveState::Failed(_)) {
        "system:danger"
    } else {
        "system:secondary-text"
    };
    let line = Dom::create_div()
        .with_id(ids::FOOTER)
        .with_css(
            "display: flex; flex-direction: row; align-items: center; gap: 8px; flex-shrink: 0; min-height: 2rem; \
             padding: 2px 12px; box-sizing: border-box; width: 100%; border-top: 1px solid system:separator;",
        )
        .with_child(Dom::create_span_with_text(status_text(s, now)).with_css(format!(
            "flex-shrink: 1; min-width: 0px; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; \
             font-size: 0.75rem; color: {ink};"
        )));
    match sync_of(save_state(s)) {
        Some(sync) => line.with_child(save_icon(sync)),
        None => line,
    }
}

/// What the sidebar's status slot holds: the save state's pie (where a write failed, its popover
/// holds Retry) and, while tasks are overdue, their count as a badge. The slot is the app's data: nothing
/// here is the widget's.
pub fn statuses(s: &Tasks, app: &RefAny, now: NaiveDateTime) -> Vec<SidebarStatus> {
    let state = save_state(s);
    let (fraction, tone) = save_pie(state);
    let line = save_text(state);
    let mut pie = SidebarStatus::create(t("aztasks-status-save"), fraction, tone)
        .with_text(line.as_str())
        .with_detail(line.as_str());
    if matches!(state, SaveState::Failed(_)) {
        pie = pie.with_popover(
            Dom::create_div()
                .with_css("display: flex; flex-direction: column; gap: 8px; max-width: 18rem;")
                .with_child(Dom::create_p_with_text(line.as_str()).with_css("margin: 0px; font-size: 0.75rem;"))
                .with_child(
                    Button::with_type(label("aztasks-retry"), ButtonType::Primary)
                        .with_on_click(app.clone(), on_retry as ButtonOnClickCallbackType)
                        .dom(),
                ),
        );
    }
    let mut out = vec![pie];
    let (_, overdue) = views::summary(&s.tasks, now);
    if overdue > 0 {
        out.push(
            SidebarStatus::badge(t("aztasks-overdue"), overdue.to_string(), PieTone::Danger)
                .with_detail(t_args("aztasks-status-overdue", &[("count", Arg::from(overdue))])),
        );
    }
    out
}

/// A failed write is tried again.
extern "C" fn on_retry(mut data: RefAny, mut info: CallbackInfo) -> Update {
    crate::with_tasks(&mut data, &mut info, |_info, _app, s| s.queue.retry())
}

#[cfg(test)]
#[path = "ui_status_test.rs"]
mod ui_status_test;
