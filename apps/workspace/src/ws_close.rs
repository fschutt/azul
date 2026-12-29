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

use crate::{model, ws_access::LastSave, ws_jobs::WsJob, ws_sign_out::Kind, Manager};

/// The kinds of work that only look at something in one of their calls, by the key of the words of that call. The words are asked only for
/// jobs that hold other calls too ([`holds`]).
static LOOKS: &[&str] = &[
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
    "azworkspace-busy-zone-check",
    "azworkspace-busy-zone-list",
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
        | WsJob::Password(_)
        | WsJob::Proof(_)
        | WsJob::Runs(_)
        | WsJob::Ci(_)
        | WsJob::Watch(_)
        | WsJob::Times(_) => false,
        // A key that is made has to come to its place.
        WsJob::Site(job) => job.is_change(),
        WsJob::Access(job) => job.takes(),
        // the timer looks at names and orders without words
        WsJob::Buy(job) => match job.kind() {
            Kind::Changes | Kind::Writes => true,
            Kind::Looks => false,
        },
        WsJob::Pages(job) if job.kind() == Kind::Looks => false,
        _ => !words.is_some_and(|words| LOOKS.contains(&words)),
    }
}

/// Whether the last thing that was told is that all went well: then the window may go without somebody reading it.
pub(crate) fn went_well(key: &str) -> bool {
    let own = key.strip_prefix("azworkspace-").unwrap_or(key);
    let of_pages = ["pages-done-", "databases-done-"].iter().any(|start| own.starts_with(start));
    of_pages || key.ends_with("-done") || key.contains("-fix-done-") || (key.ends_with("-saved") && !key.ends_with("-not-saved"))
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
    /// Work, and a change from before it that could not be written.
    WorkUnsaved(Words),
}

pub(crate) fn held(m: &Manager) -> Held {
    let failed = match &m.ws.access_ui.last_save {
        LastSave::Kept => None,
        LastSave::Failed { why, .. } => Some(why.clone()),
    };
    match (works(m), m.ws.saving || m.ws.save_again, failed) {
        (true, _, Some(why)) => Held::WorkUnsaved(why),
        (true, _, None) => Held::Work,
        (false, true, _) => Held::Saving,
        (false, false, Some(why)) => Held::Unsaved(why),
        (false, false, None) => Held::Nothing,
    }
}

/// Whether work on the servers runs that must not stop in the middle.
pub(crate) fn works_on_servers(ws: &crate::ws::Ws) -> bool {
    (ws.running > 0 && ws.holds) || ws.fleet_ui.run.as_ref().is_some_and(|run| run.running)
}

/// Whether work runs that a closed window would stop in the middle.
pub(crate) fn works(m: &Manager) -> bool {
    let install = m.wizard.step == model::Step::Installing && !m.wizard.progress.finished;
    works_on_servers(&m.ws) || install || m.changing
}

/// The timer: the work is done and written, and the window was to close then. A password that is shown once, a question or bad news keep it
/// open: the person has to see them.
pub(crate) fn due(m: &mut Manager) -> bool {
    let held = held(m);
    if held == Held::Nothing {
        // what the question was about is over
        m.closing.asking = false;
    }
    if !m.closing.after {
        return false;
    }
    let unsaved = match held {
        Held::Work | Held::WorkUnsaved(_) | Held::Saving => return false,
        Held::Unsaved(_) => true,
        Held::Nothing => false,
    };
    let to_read = unsaved || crate::ws_sheet::is_open(&m.ws) || m.ws.zone_ui.to_read() || [&m.ws.notice, &m.ws.aside].into_iter().flatten().any(|words| !went_well(&words.key)) || m.wizard.progress.failed > 0 || m.apps_failed;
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
        Held::WorkUnsaved(why) => (text("azworkspace-close-question"), AzString::from(format!("{} {}", t("azworkspace-close-text"), crate::ws_look::say(why))), text("azworkspace-close-after")),
        Held::Nothing | Held::Work | Held::Saving => (text("azworkspace-close-question"), text("azworkspace-close-text"), text("azworkspace-close-after")),
    };
    CloseGuard::create(content, AzString::from("AzWorkspace"))
        .with_question(question, under)
        .with_labels(after, text("azworkspace-close-now"), text("azworkspace-close-stay"))
        .with_dirty(!m.closing.now && held != Held::Nothing)
        .with_asking(m.closing.asking && asks(&held))
        .with_on_event(app.clone(), on_guard as CloseGuardOnEventCallbackType)
        .dom()
}

/// Whether there is something to ask. A save takes a moment: the window goes when it is done.
fn asks(held: &Held) -> bool {
    match held {
        Held::Work | Held::Unsaved(_) | Held::WorkUnsaved(_) => true,
        Held::Nothing | Held::Saving => false,
    }
}

/// What an answer changes, with what the window holds.
pub(crate) fn answered(closing: &mut Closing, held: &Held, kind: CloseGuardEventKind) {
    closing.asking = kind == CloseGuardEventKind::Ask && asks(held);
    match kind {
        // Pressed again while "When it is done" stands: that stays until "Stay".
        CloseGuardEventKind::Ask => closing.after |= !asks(held),
        CloseGuardEventKind::Save => closing.after = true,
        CloseGuardEventKind::Discard => closing.now = true,
        CloseGuardEventKind::Cancel => closing.after = false,
    }
}

/// "Save and close": what could not be written is tried once more, now.
pub(crate) fn save_first(m: &mut Manager, kind: CloseGuardEventKind) -> Option<WsJob> {
    let is_unsaved = matches!(held(m), Held::Unsaved(_) | Held::WorkUnsaved(_));
    (is_unsaved && kind == CloseGuardEventKind::Save).then(|| m.ws.take_save()).flatten()
}

extern "C" fn on_guard(mut data: RefAny, mut info: CallbackInfo, event: CloseGuardEvent) -> Update {
    let app = data.clone();
    let Some(mut m) = data.downcast_mut::<Manager>() else { return Update::DoNothing };
    let held = held(&m);
    answered(&mut m.closing, &held, event.kind);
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
