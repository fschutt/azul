//! The Sending tab of Mail (and what comes with it): the one place the window finds the state, the
//! buttons, the work, the sheets and the typed texts of its parts. Each part has its own file
//! (`ws_port25`); this file holds what they share and routes to them.
//!
//! - [`MailUi`]: what the parts know, read from the workspace folder at the start.
//! - [`MailDrafts`] and [`MailField`]: the texts typed on the tab. The secrets among them (a key
//!   pasted for a provider) are in memory only and print as `***`.
//! - [`MailAct`], [`Job`] and [`Answer`]: a button, a piece of work on a worker and what it found.
//! - [`MailSheet`]: the sheets that lie over the tab.

use std::path::Path;

use azul::prelude::*;
use azworkspace_core::{limits::Limits, mail_relay};

use crate::{
    ws::Ws,
    ws_actions::{Act, Effect},
    ws_jobs::{Next, WsResult},
    ws_lines::Line,
    ws_mail_relay::{self, RelayAct, RelayUi},
    ws_mail_reputation::{self, RepAct, RepUi},
    ws_port25::{self, Port25Act, Port25Ui},
    ws_sign_out::Kind,
};

/// What the parts of the tab know.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct MailUi {
    pub(crate) port25: Port25Ui,
    pub(crate) relay: RelayUi,
    pub(crate) rep: RepUi,
}

impl MailUi {
    /// The state of a window that opens on `dir`: what an earlier run saved.
    pub(crate) fn open(dir: &Path) -> MailUi {
        MailUi { port25: Port25Ui::open(dir), relay: RelayUi::open(dir), rep: RepUi::default() }
    }
}

/// A text field of the tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MailField {
    /// What the server is for, in the ticket.
    Purpose,
    /// The name of the customer, in the ticket.
    ContactName,
    /// How many messages a day, in the ticket.
    Volume,
    /// The key (a token) pasted for a provider. Secret.
    Token,
    /// The application key of OVHcloud.
    OvhApp,
    /// The application secret of OVHcloud. Secret.
    OvhSecret,
    /// The consumer key of OVHcloud. Secret.
    OvhConsumer,
    /// The region of the OVHcloud account.
    OvhRegion,
    /// The host of "My own relay".
    RelayHost,
    /// The user name at the relay.
    RelayUser,
    /// The key or password at the relay. Secret.
    RelaySecret,
}

/// The texts typed on the tab. Nothing of it is saved by typing.
#[derive(Clone, Default)]
pub(crate) struct MailDrafts {
    pub(crate) purpose: String,
    pub(crate) contact: String,
    pub(crate) volume: String,
    pub(crate) token: String,
    pub(crate) ovh_app: String,
    pub(crate) ovh_secret: String,
    pub(crate) ovh_consumer: String,
    pub(crate) ovh_region: String,
    pub(crate) relay_host: String,
    pub(crate) relay_user: String,
    pub(crate) relay_secret: String,
}

impl std::fmt::Debug for MailDrafts {
    /// The secrets print as `***`, whether they are filled or not.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MailDrafts")
            .field("purpose", &self.purpose)
            .field("contact", &self.contact)
            .field("volume", &self.volume)
            .field("token", &"***")
            .field("ovh_app", &self.ovh_app)
            .field("ovh_secret", &"***")
            .field("ovh_consumer", &"***")
            .field("ovh_region", &self.ovh_region)
            .field("relay_host", &self.relay_host)
            .field("relay_user", &self.relay_user)
            .field("relay_secret", &"***")
            .finish()
    }
}

impl MailDrafts {
    /// The draft of `field`.
    #[cfg(test)]
    pub(crate) fn get(&self, field: MailField) -> &str {
        match field {
            MailField::Purpose => &self.purpose,
            MailField::ContactName => &self.contact,
            MailField::Volume => &self.volume,
            MailField::Token => &self.token,
            MailField::OvhApp => &self.ovh_app,
            MailField::OvhSecret => &self.ovh_secret,
            MailField::OvhConsumer => &self.ovh_consumer,
            MailField::OvhRegion => &self.ovh_region,
            MailField::RelayHost => &self.relay_host,
            MailField::RelayUser => &self.relay_user,
            MailField::RelaySecret => &self.relay_secret,
        }
    }

    /// Keeps `text` as the draft of `field`, cut to what the field may hold.
    pub(crate) fn set(&mut self, field: MailField, text: &str) {
        let (slot, max) = match field {
            MailField::Purpose => (&mut self.purpose, 200),
            MailField::ContactName => (&mut self.contact, 80),
            MailField::Volume => (&mut self.volume, 7),
            MailField::Token => (&mut self.token, 256),
            MailField::OvhApp => (&mut self.ovh_app, 256),
            MailField::OvhSecret => (&mut self.ovh_secret, 256),
            MailField::OvhConsumer => (&mut self.ovh_consumer, 256),
            MailField::OvhRegion => (&mut self.ovh_region, 8),
            MailField::RelayHost => (&mut self.relay_host, 253),
            MailField::RelayUser => (&mut self.relay_user, mail_relay::MAX_USER_CHARS),
            MailField::RelaySecret => (&mut self.relay_secret, mail_relay::MAX_SECRET_CHARS),
        };
        *slot = azworkspace_core::limits::cap_text(text, max, "azworkspace-limit-name").0;
    }

    /// Forgets what was typed for a relay.
    pub(crate) fn clear_relay(&mut self) {
        self.relay_secret.clear();
        self.relay_host.clear();
        self.relay_user.clear();
    }
}

/// The button that Enter in `field` presses.
pub(crate) fn enter(field: MailField) -> Option<Act> {
    match field {
        MailField::Token | MailField::OvhApp | MailField::OvhSecret | MailField::OvhConsumer | MailField::OvhRegion => Some(ws_port25::act(Port25Act::SaveKey)),
        MailField::RelayHost | MailField::RelayUser | MailField::RelaySecret => Some(ws_mail_relay::act(RelayAct::Test)),
        MailField::Purpose | MailField::ContactName | MailField::Volume => None,
    }
}

/// A button of the tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MailAct {
    Port25(Port25Act),
    Relay(RelayAct),
    Reputation(RepAct),
}

/// The sheets that lie over the tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MailSheet {
    /// "Send this ticket for me": the key, the preview, the answer.
    Ticket,
    /// "Send through a relay": which relay, its login, the test, the switch.
    Relay,
}

/// The name of a sheet for the state op.
pub(crate) fn name(sheet: &MailSheet) -> &'static str {
    match sheet {
        MailSheet::Ticket => ws_port25::sheet_name(),
        MailSheet::Relay => ws_mail_relay::sheet_name(),
    }
}

/// The title (a key) and the content of a sheet.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: &MailSheet) -> (&'static str, Dom) {
    match sheet {
        MailSheet::Ticket => ("azworkspace-port25-send-title", ws_port25::sheet(ws, app)),
        MailSheet::Relay => ("azworkspace-relay-sheet-title", ws_mail_relay::sheet(ws, app)),
    }
}

/// A piece of work of the tab.
#[derive(Clone)]
pub(crate) enum Job {
    Port25(ws_port25::Job),
    Relay(ws_mail_relay::Job),
    Reputation(ws_mail_reputation::Job),
}

impl Job {
    /// What it does, as far as a sign-out goes.
    pub(crate) const fn kind(&self) -> Kind {
        match self {
            Job::Port25(ws_port25::Job::Keep { .. }) | Job::Relay(ws_mail_relay::Job::Keep { .. }) => Kind::Writes,
            Job::Port25(ws_port25::Job::Probe { .. } | ws_port25::Job::KeyLook { .. }) | Job::Relay(ws_mail_relay::Job::Test { .. }) | Job::Reputation(ws_mail_reputation::Job::Look { .. }) => Kind::Looks,
            Job::Port25(ws_port25::Job::KeySave { .. } | ws_port25::Job::KeyForget { .. } | ws_port25::Job::Send { .. }) | Job::Relay(ws_mail_relay::Job::SwitchOn { .. } | ws_mail_relay::Job::SwitchOff { .. }) => Kind::Changes,
        }
    }
}

/// What a piece of work found.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    Port25(ws_port25::Answer),
    Relay(ws_mail_relay::Answer),
    Reputation(ws_mail_reputation::Answer),
}

/// Runs `job`. Blocking.
pub(crate) fn run(job: Job, limits: &Limits, emit: &mut dyn FnMut(WsResult)) -> Answer {
    match job {
        Job::Port25(job) => Answer::Port25(ws_port25::run(job, limits, emit)),
        Job::Relay(job) => Answer::Relay(ws_mail_relay::run(job, limits)),
        Job::Reputation(job) => Answer::Reputation(ws_mail_reputation::run(job, limits, emit)),
    }
}

/// Work was dropped before it began.
pub(crate) fn never_began(ws: &mut Ws, job: &Job) {
    match job {
        Job::Relay(job) => ws_mail_relay::never_began(ws, job),
        Job::Port25(_) | Job::Reputation(_) => {}
    }
}

/// Puts an answer into the state.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    match answer {
        Answer::Port25(answer) => ws_port25::apply(ws, answer),
        Answer::Relay(answer) => ws_mail_relay::apply(ws, answer),
        Answer::Reputation(answer) => ws_mail_reputation::apply(ws, answer),
    }
}

/// `act` on the state.
pub(crate) fn reduce(ws: &mut Ws, act: MailAct, out: &mut Vec<Effect>) {
    match act {
        MailAct::Port25(act) => ws_port25::reduce(ws, act, out),
        MailAct::Relay(act) => ws_mail_relay::reduce(ws, act, out),
        MailAct::Reputation(act) => ws_mail_reputation::reduce(ws, act, out),
    }
}

/// The sheet `sheet` was closed, by one of its buttons or by the dialog: what was typed in it is
/// forgotten, the keys first.
pub(crate) fn closed(ws: &mut Ws, sheet: &MailSheet) {
    match sheet {
        MailSheet::Ticket => ws_port25::closed(ws),
        MailSheet::Relay => ws_mail_relay::closed(ws),
    }
}

/// The act the timer runs now, if one is due.
pub(crate) fn due(ws: &Ws, now: u64) -> Option<Act> {
    // The probe goes through the SSH of a server: a key in the key store waits for the person.
    if ws.servers_wait_for_keys() {
        return None;
    }
    ws_port25::due(ws, now).then(|| ws_port25::act(Port25Act::Probe))
}

/// The lines of the tab among the lines of the window.
pub(crate) fn lines(ws: &Ws) -> Vec<Line> {
    ws_port25::lines(ws)
}

/// What the state op shows of the tab.
pub(crate) fn state_json(ws: &Ws) -> serde_json::Value {
    serde_json::json!({ "port25": ws_port25::state_json(ws), "relay": ws_mail_relay::state_json(ws), "reputation": ws_mail_reputation::state_json(ws) })
}

#[cfg(test)]
#[path = "ws_mail_work_test.rs"]
mod ws_mail_work_test;
