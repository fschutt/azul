//! What the window tells the person as a notification of the system, besides the alerts of the
//! monitor: a runner that wants to join, a server that does not answer.
//!
//! The model decides what is told and when (`mesh::notify_due` for the requests, the silence of a
//! machine in `ws_deploy`); the state only collects the notices in [`Ws::outbox`], and the window posts them
//! after an answer was put in. A notice holds words, never an address, a path or a key, and its id
//! is the id of what it is about, so that a second post of the same thing replaces the first.

use azul::prelude::*;
use azworkspace_core::{admin_model::Workspace, words::Words};

/// What a notice is about: each kind has its switch in the settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum About {
    /// Something is wrong: an alert, or a server that does not answer.
    Trouble,
    /// A runner wants to join.
    Joining,
}

/// Whether the person wants notices of this kind.
#[must_use]
pub(crate) const fn is_wanted(workspace: &Workspace, about: About) -> bool {
    match about {
        About::Trouble => workspace.monitor.settings.tell,
        About::Joining => workspace.networks.notify_requests,
    }
}

/// One notice for the system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Outgoing {
    pub(crate) about: About,
    /// What the notice is about: a second post with this id replaces the first.
    pub(crate) id: String,
    pub(crate) title: Words,
    pub(crate) body: Words,
}

/// Tells the system. Where notifications are not there or not allowed, nothing happens here: the screens carry the same
/// news in their own lines.
pub(crate) fn post(info: &mut CallbackInfo, notice: &Outgoing) {
    let title = crate::ws_look::say(&notice.title);
    let body = crate::ws_look::say(&notice.body);
    info.post_notification(azul::notification::Notification::create(notice.id.clone(), title).with_body(body));
}
