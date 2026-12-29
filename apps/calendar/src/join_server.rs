//! The meeting server that an event names. An `.ics` file is written by whoever sent it, so the
//! server in it is the sender's choice: joining there tells that server this computer's network
//! address and the lasting number of its device. AzMeet goes there without a question only when the
//! person uses that server already.

use azul::{
    callbacks::ModalOnCloseCallbackType,
    prelude::*,
    widgets::{Button, ButtonType, Modal, ModalState},
};
use azul_appkit::l10n::{label, t_args, Arg};

use crate::{ids, meet_rooms, meeting::JoinAt, settings, CalState};

/// The servers the person agreed to, the last one first, apart by spaces.
const AGREED_KEY: &str = "joined_servers=";
/// How many of them are kept: the settings file is short (`settings::MAX_BYTES`).
const AGREED_KEPT: usize = 8;
/// The longest host and port: a DNS name has at most 253 characters.
const MAX_HOST: usize = 260;

/// How a server is reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scheme {
    Https,
    /// Everybody on the way reads along.
    Http,
}

/// A server without the path: `https://meet.example.com`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Origin {
    scheme: Scheme,
    /// The host and the port as written, in lower case.
    host: String,
}

impl Origin {
    /// The origin of a meeting server's address; `None` for anything else.
    fn of(server: &str) -> Option<Origin> {
        let server = meet_rooms::normalize_server(server)?.to_ascii_lowercase();
        let (scheme, rest) = server.split_once("://")?;
        let scheme = match scheme {
            "https" => Scheme::Https,
            "http" => Scheme::Http,
            _ => return None,
        };
        let host = rest.split('/').next().filter(|host| host.len() <= MAX_HOST)?;
        Some(Origin { scheme, host: host.to_string() })
    }

    /// Whether it is this computer, which no network lies in front of.
    fn is_this_computer(&self) -> bool {
        ["localhost", "127.0.0.1", "[::1]"]
            .iter()
            .any(|name| self.host.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with(':')))
    }

    /// As the settings keep it.
    fn text(&self) -> String {
        let scheme = match self.scheme {
            Scheme::Https => "https",
            Scheme::Http => "http",
        };
        format!("{scheme}://{}", self.host)
    }
}

/// What the server that an event names is to this person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Named {
    /// The own server, one the person agreed to, or none: AzMeet starts and goes there, to the address
    /// that was looked at and to no other.
    Known(JoinAt),
    /// Another server: the person is asked first.
    Unknown(Origin),
    /// A server without encryption that is not this computer: AzMeet does not start.
    Open(Origin),
    /// An address that no server has, with a longer host than there is (`https://meet.example.com:000...0443`, which
    /// a program can still read): AzMeet does not start.
    Unusable,
}

/// What `named`, the server of an event, is to a person whose meeting server is `own` and whose
/// settings are `settings_text`.
pub(crate) fn check(named: &str, own: &str, settings_text: &str) -> Named {
    // No address at all: AzMeet takes the own server.
    let Some(address) = meet_rooms::normalize_server(named) else {
        return Named::Known(JoinAt::OwnServer);
    };
    let Some(origin) = Origin::of(&address) else {
        return Named::Unusable;
    };
    if Origin::of(own).as_ref() == Some(&origin) || agreed(settings_text).contains(&origin) {
        return Named::Known(JoinAt::Server(address));
    }
    match origin.scheme {
        Scheme::Http if !origin.is_this_computer() => Named::Open(origin),
        Scheme::Http | Scheme::Https => Named::Unknown(origin),
    }
}

/// The servers the person agreed to.
fn agreed(settings_text: &str) -> Vec<Origin> {
    let kept = settings::value(settings_text, AGREED_KEY).unwrap_or_default();
    kept.split_ascii_whitespace().filter_map(Origin::of).collect()
}

/// The settings line with `origin` as the last server the person agreed to.
fn agreed_line(settings_text: &str, origin: &Origin) -> String {
    let before = agreed(settings_text).into_iter().filter(|kept| kept != origin);
    let all: Vec<String> = std::iter::once(origin.clone()).chain(before).take(AGREED_KEPT).map(|kept| kept.text()).collect();
    settings::line(AGREED_KEY, &all.join(" "))
}

/// The question that is open: the event to join and the server it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Asked {
    pub(crate) event: String,
    pub(crate) server: Origin,
}

/// The message for a server without encryption.
pub(crate) fn refusal(server: &Origin) -> azul_appkit::l10n::Text {
    crate::l10n::say("azcalendar-join-open-server", &[("host", Arg::from(server.host.as_str()))])
}

/// The dialog that asks about the server of a meeting, while it is open.
pub(crate) fn dialog(s: &CalState, app: &RefAny) -> Option<Dom> {
    let asked = s.join_asked.as_ref()?;
    let question = t_args("azcalendar-join-other-server", &[("host", Arg::from(asked.server.host.as_str()))]);
    let buttons = Dom::create_div()
        .with_css("display: flex; flex-direction: row; justify-content: flex-end; margin-top: 14px;")
        .with_child(
            Button::create(label("kit-button-cancel"))
                .with_on_click(app.clone(), on_cancel)
                .dom()
                .with_id(ids::JOIN_CANCEL)
                .with_css("flex-shrink: 0; margin-right: 8px;"),
        )
        .with_child(
            Button::with_type(label("azcalendar-join-meeting"), ButtonType::Primary)
                .with_on_click(app.clone(), on_join)
                .dom()
                .with_id(ids::JOIN_OTHER_SERVER)
                .with_css("flex-shrink: 0;"),
        );
    let body = Dom::create_div()
        .with_css("display: flex; flex-direction: column; width: 100%; max-width: 420px; min-width: 0px;")
        .with_child(Dom::create_span_with_text(question.as_str()).with_css("font-size: 0.875rem;"))
        .with_child(buttons);
    Some(
        Modal::create(body)
            .with_title(label("azcalendar-sheet-join").as_str())
            .with_open(true)
            .with_on_close(app.clone(), on_close as ModalOnCloseCallbackType)
            .dom(),
    )
}

/// The person agrees to the server the dialog names: it is kept, and `join_meeting` looks at the
/// event again, so a server that changed meanwhile is asked about too. The event to join.
pub(crate) fn agree(s: &mut CalState) -> Option<String> {
    let asked = s.join_asked.take()?;
    let line = agreed_line(&s.settings_text, &asked.server);
    s.save_setting(&line);
    Some(asked.event)
}

extern "C" fn on_join(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let event = data.downcast_mut::<CalState>().and_then(|mut s| agree(&mut s));
    match event {
        Some(event) => crate::join_meeting(&mut data, &mut info, &event),
        None => Update::DoNothing,
    }
}

extern "C" fn on_cancel(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut s) = data.downcast_mut::<CalState>() else {
        return Update::DoNothing;
    };
    s.join_asked = None;
    Update::RefreshDom
}

/// The close box or Escape: as Cancel.
extern "C" fn on_close(data: RefAny, info: CallbackInfo, _state: ModalState) -> Update {
    on_cancel(data, info)
}

#[cfg(test)]
#[path = "join_server_test.rs"]
mod join_server_test;
