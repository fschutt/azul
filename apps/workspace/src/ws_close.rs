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

use crate::{model, Manager};

/// The work that changes a server or this computer, by the key of the words that the foot shows while it runs.
static BREAKS: [&str; 24] = [
    "azworkspace-busy-databases-give",
    "azworkspace-busy-databases-take",
    "azworkspace-busy-drive",
    "azworkspace-busy-file-push",
    "azworkspace-busy-first-login",
    "azworkspace-busy-fix",
    "azworkspace-busy-fleet-back",
    "azworkspace-busy-fleet-list",
    "azworkspace-busy-fleet-update",
    "azworkspace-busy-install",
    "azworkspace-busy-mailbox",
    "azworkspace-busy-mesh",
    "azworkspace-busy-move",
    "azworkspace-busy-network",
    "azworkspace-busy-pageconnect-step",
    "azworkspace-busy-pages-deploy",
    "azworkspace-busy-pages-memory",
    "azworkspace-busy-pages-pin",
    "azworkspace-busy-pages-remove",
    "azworkspace-busy-pages-rollout",
    "azworkspace-busy-password",
    "azworkspace-busy-program",
    "azworkspace-busy-rotate",
    "azworkspace-busy-save",
];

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

/// Whether work runs that a closed window would stop in the middle.
pub(crate) fn runs(m: &Manager) -> bool {
    let servers = m.ws.running > 0 && m.ws.busy.as_ref().is_some_and(|busy| BREAKS.contains(&busy.words.key.as_str()));
    let updates = m.ws.fleet_ui.run.as_ref().is_some_and(|run| run.running);
    let install = m.wizard.step == model::Step::Installing && !m.wizard.progress.finished;
    servers || updates || install
}

/// The timer: the work is done, and the window was to close then.
pub(crate) fn due(m: &Manager) -> bool {
    m.closing.after && !runs(m)
}

/// Puts the guard around the content of a desktop window.
pub(crate) fn guarded(m: &Manager, app: &RefAny, content: Dom) -> Dom {
    let text = |key: &str| AzString::from(t(key));
    CloseGuard::create(content, AzString::from("AzWorkspace"))
        .with_question(text("azworkspace-close-question"), text("azworkspace-close-text"))
        .with_labels(text("azworkspace-close-after"), text("azworkspace-close-now"), text("azworkspace-close-stay"))
        .with_dirty(!m.closing.now && runs(m))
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

extern "C" fn on_guard(mut data: RefAny, _info: CallbackInfo, event: CloseGuardEvent) -> Update {
    let Some(mut m) = data.downcast_mut::<Manager>() else { return Update::DoNothing };
    answered(&mut m.closing, event.kind);
    Update::RefreshDom
}

#[cfg(test)]
#[path = "ws_close_test.rs"]
mod ws_close_test;
