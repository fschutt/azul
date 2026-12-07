//! The status bar's part of the background jobs of AzWriter, and what the app does when one is stopped from the outside.
//!
//! The board of the kit (`AppState::board`) lists the jobs that run: the opening of a Word file (`crate::opening`) and the writing of a
//! Word file (`crate::exporting`). The status bar shows the one in front with its Cancel button. The Cancel button and the repaint
//! timer of the board tell the app through ONE function, [`on_stopped`], which hands the job to whoever started it.

use azul::{
    callbacks::{CallbackInfo, RefAny},
    widgets::StatusBarSegment,
};
use azul_appkit::{
    job::{JobId, Stop},
    job_ui,
    l10n::label,
};

use crate::{app::AppState, exporting, model::DocumentModel, opening};

/// The part of the app the board's timer and the Cancel button tell.
#[must_use]
pub fn job_hooks(app: &RefAny) -> job_ui::Hooks {
    job_ui::Hooks { app: app.clone(), on_stopped }
}

/// The status bar's part of the jobs: the line of the job in front with its Cancel button, and the reason the shown document is
/// read-only while its file opens. Empty when nothing runs. The status bar adds it with one line.
#[must_use]
pub fn job_segments(app: &RefAny, st: &AppState) -> Vec<StatusBarSegment> {
    let mut segments = job_ui::segments(&st.board, Some(job_hooks(app)));
    if st.doc().is_some_and(DocumentModel::is_read_only) {
        segments.push(StatusBarSegment::create(label("azwriter-read-only-opening")));
    }
    segments
}

/// A job was stopped from the outside (Cancel, the time budget). Its work may run on to its end; nobody waits for it and its result is
/// ignored.
pub fn on_stopped(app: &mut RefAny, _info: &mut CallbackInfo, job: JobId, stop: Stop) {
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return;
    };
    let st = &mut *guard;
    if !opening::stopped(st, job, stop) {
        exporting::stopped(st, job, stop);
    }
}
