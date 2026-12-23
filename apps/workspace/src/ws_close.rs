//! The question before the window closes while work runs that must not stop in the middle: an install, an update of the servers, a page
//! or a password on its way to them. Work that only looks at something is no reason to ask.
//!
//! "When it is done" closes the window by itself after the work, "Close now" at once, "Stay" leaves it open. The guard is azul's
//! `CloseGuard`; a phone has no close button and does not get it.

use azul::{
    callbacks::CloseGuardOnEventCallbackType,
    prelude::*,
    str::String as AzString,
    widgets::{CloseGuard, CloseGuardEvent, CloseGuardEventKind},
};
use azul_appkit::l10n::t;
use azworkspace_core::words::Words;

use crate::{model, ws_access::LastSave, ws_jobs::WsJob, Manager};

/// The kinds of work that only look at something in one of their calls, by the key of the words of that call. The words are asked only for
/// jobs that hold other calls too ([`holds`]).
static LOOKS: [&str; 29] = [
    "azworkspace-busy-audit",
    "azworkspace-busy-file-read",
    "azworkspace-busy-fleet-adopt",
    "azworkspace-busy-fleet-look",
    "azworkspace-busy-groups-read",
    "azworkspace-busy-mesh-look",
    "azworkspace-busy-move-test",
    "azworkspace-busy-pageconnect-find",
    "azworkspace-busy-pageconnect-look",
    "azworkspace-busy-pages-look",
    "azworkspace-busy-port25",
    "azworkspace-busy-reputation",
    "azworkspace-busy-requests",
    "azworkspace-busy-requests-read",
    "azworkspace-busy-server-find",
    "azworkspace-busy-store-look",
    "azworkspace-busy-sync",
    "azworkspace-buy-busy-check",
    "azworkspace-buy-busy-look",
    "azworkspace-move-busy-check",
    "azworkspace-move-busy-look",
    "azworkspace-move-busy-open",
    "azworkspace-move-busy-paste",
    "azworkspace-move-busy-verify",
    "azworkspace-relay-busy-test",
    "azworkspace-upgrade-busy-look",
    "azworkspace-vmp-busy-look",
    "azworkspace-vmp-busy-open",
    "azworkspace-vmp-busy-watch",
];

/// Whether a job that changes something must not be cut off. What nobody wrote down here holds the window: a new job is asked about, not
/// stopped in the middle. `words` are the ones of the foot, for a job that a person or the timer started.
pub(crate) fn holds(job: &WsJob, words: Option<&str>) -> bool {
    match job {
        WsJob::Discover { .. }
        | WsJob::Identify { .. }
        | WsJob::Available { .. }
        | WsJob::Wait { .. }
        | WsJob::CfCheck { .. }
        | WsJob::Look { .. }
        | WsJob::ApplyLink { .. }
        | WsJob::ScanHostKey { .. }
        | WsJob::HostCheck { .. }
        | WsJob::Health { .. }
        | WsJob::TestMail { .. }
        | WsJob::Releases { .. }
        | WsJob::Facts { .. }
        | WsJob::LookInstall { .. }
        | WsJob::Login(_)
        | WsJob::Runs(_)
        | WsJob::Times(_) => false,
        // A key that is made has to come to its place.
        WsJob::Site(job) => job.is_change(),
        WsJob::Access(job) => job.takes(),
        _ => !words.is_some_and(|words| LOOKS.contains(&words)),
    }
}

/// Whether the last thing that was told is that all went well: then the window may go without somebody reading it.
fn went_well(key: &str) -> bool {
    key.ends_with("-done") || key.contains("-fix-done-") || (key.ends_with("-saved") && !key.ends_with("-not-saved"))
}

/// What the window holds of the question.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Closing {
    /// The question is open.
    pub(crate) asking: bool,
    /// "When it is done" was pressed.
    pub(crate) after: bool,
    /// "Close now" was pressed: nothing holds the window any more.
    pub(crate) now: bool,
}

/// What a closed window would lose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Held {
    Nothing,
    /// Work that would stop in the middle.
    Work,
    /// A change on its way to the disk.
    Saving,
    /// A change that could not be written, and why.
    Unsaved(Words),
}

pub(crate) fn held(m: &Manager) -> Held {
    if works(m) {
        return Held::Work;
    }
    if m.ws.saving || m.ws.save_again {
        return Held::Saving;
    }
    match &m.ws.access_ui.last_save {
        LastSave::Kept => Held::Nothing,
        LastSave::Failed { why, .. } => Held::Unsaved(why.clone()),
    }
}

/// Whether work runs that a closed window would stop in the middle.
pub(crate) fn works(m: &Manager) -> bool {
    let servers = m.ws.running > 0 && m.ws.holds;
    let updates = m.ws.fleet_ui.run.as_ref().is_some_and(|run| run.running);
    let install = m.wizard.step == model::Step::Installing && !m.wizard.progress.finished;
    servers || updates || install || m.changing
}

/// The timer: the work is done and written, and the window was to close then. A password that is shown once, a question or bad news keep it
/// open: the person has to see them.
pub(crate) fn due(m: &mut Manager) -> bool {
    if !m.closing.after {
        return false;
    }
    let unsaved = match held(m) {
        Held::Work | Held::Saving => return false,
        Held::Unsaved(_) => true,
        Held::Nothing => false,
    };
    let to_read = unsaved || crate::ws_sheet::is_open(&m.ws) || m.ws.notice.as_ref().is_some_and(|words| !went_well(&words.key)) || m.wizard.progress.failed > 0 || m.apps_failed;
    if to_read {
        m.closing.after = false;
    }
    !to_read
}

/// Puts the guard around the content of a desktop window.
pub(crate) fn guarded(m: &Manager, app: &RefAny, content: Dom) -> Dom {
    let text = |key: &str| AzString::from(t(key));
    let held = held(m);
    let (question, under, after) = match &held {
        Held::Unsaved(why) => (text("azworkspace-close-unsaved"), AzString::from(crate::ws_look::say(why)), text("azworkspace-close-save")),
        Held::Nothing | Held::Work | Held::Saving => (text("azworkspace-close-question"), text("azworkspace-close-text"), text("azworkspace-close-after")),
    };
    CloseGuard::create(content, AzString::from("AzWorkspace"))
        .with_question(question, under)
        .with_labels(after, text("azworkspace-close-now"), text("azworkspace-close-stay"))
        .with_dirty(!m.closing.now && held != Held::Nothing)
        .with_asking(m.closing.asking)
        .with_on_event(app.clone(), on_guard as CloseGuardOnEventCallbackType)
        .dom()
}

/// What an answer changes.
pub(crate) fn answered(closing: &mut Closing, kind: CloseGuardEventKind) {
    closing.asking = kind == CloseGuardEventKind::Ask;
    match kind {
        CloseGuardEventKind::Ask => {}
        CloseGuardEventKind::Save => closing.after = true,
        CloseGuardEventKind::Discard => closing.now = true,
        CloseGuardEventKind::Cancel => closing.after = false,
    }
}

/// "Save and close": what could not be written is tried once more, now.
pub(crate) fn save_first(m: &mut Manager, kind: CloseGuardEventKind) -> Option<WsJob> {
    let is_unsaved = matches!(held(m), Held::Unsaved(_));
    (is_unsaved && kind == CloseGuardEventKind::Save).then(|| m.ws.take_save()).flatten()
}

extern "C" fn on_guard(mut data: RefAny, mut info: CallbackInfo, event: CloseGuardEvent) -> Update {
    let app = data.clone();
    let Some(mut m) = data.downcast_mut::<Manager>() else { return Update::DoNothing };
    answered(&mut m.closing, event.kind);
    let save = save_first(&mut m, event.kind);
    let limits = m.ws.limits.clone();
    drop(m);
    if let Some(job) = save {
        crate::ws_jobs::spawn(&mut info, &app, job, limits);
    }
    Update::RefreshDom
}

#[cfg(test)]
#[path = "ws_close_test.rs"]
mod ws_close_test;
