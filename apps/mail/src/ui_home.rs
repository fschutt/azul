//! The band of the Home tab, the same three rows as in the other document apps (`azul_appkit::home_band`).
//!
//! ```text
//! +-----------------------------------+----------+
//! | Inbox 3:16msg                     | [Ne][Re] |  row 1: where the person is, small
//! | Offer for Q4                      | [Ar][De] |  row 2: the subject of the open message, big
//! | (search) Search, or type /        |          |  row 3: the search and command bar (`ui_bar`)
//! +-----------------------------------+----------+
//! ```
//!
//! Row 2 says the name of the folder while no message is open. The four buttons at the side are one
//! size, two over two: New, Reply, Archive, Delete. A line that starts with "/" in the bar is a
//! command, so Forward and the others are there (`mail_commands`).
//!
//! On a phone the band is the whole tab. On a desktop the groups of the Home tab follow it.
//!
//! The sync and the unread mail are the rail's status slot on a phone, so nothing under the list says
//! them again. What the last command had to say ([`notice`]) is one quiet line over the list while it
//! holds.

use azul::{callbacks::ButtonOnClickCallbackType, prelude::*};
use azul_appkit::{
    command_bar,
    edit_line::band_button,
    edit_line_rules::counter,
    home_band::{HomeBand, Row, LEAD_PX},
};

use crate::{
    ids, ui_bar, ui_location,
    ui_main::{self, Action},
    MailApp,
};

/// The four buttons of the band: the icon, the name (a key of the resources) and the command.
pub(crate) static GRID: [(&str, &str, Action); 4] = [
    ("edit", "azmail-cmd-new-mail", Action::NewMail),
    ("reply", "azmail-cmd-reply", Action::Reply),
    ("archive", "azmail-cmd-archive", Action::Archive),
    ("delete", "azmail-cmd-delete", Action::Delete),
];

/// What the big line says: the subject of the open message, else the name of the shown folder.
#[must_use]
pub(crate) fn big_line(subject: Option<&str>, folder: &str) -> String {
    match subject.map(str::trim) {
        Some(subject) if !subject.is_empty() => subject.to_string(),
        _ => folder.to_string(),
    }
}

/// Row 1, where the person is. With a message open it says the folder and the message's place in it as the
/// counter of the band, "Inbox 3:16msg" (message 3 of 16): row 2 is the subject. With none open row 2 is the
/// folder, so row 1 says the mailbox, "ada@example.org". `position` is the message's place (counted from 1)
/// and the number of messages.
#[must_use]
pub(crate) fn where_text(mailbox: Option<&str>, folder: &str, position: Option<(usize, usize)>) -> String {
    match position {
        Some((at, of)) if at >= 1 && at <= of => format!("{folder} {}", counter(at, of, "msg")),
        _ => mailbox.unwrap_or(folder).to_string(),
    }
}

/// The band. `width` is the width the ribbon is laid out in, in pixels: the popup of the bar is as wide as it.
pub(crate) fn band(s: &MailApp, app: &RefAny, phone: bool, width: f32) -> Dom {
    // the contacts are no message: the head names them, though a message is still open under them
    let open = s.open.as_ref().filter(|_| s.module == 0);
    let position = open
        .and_then(|o| s.view.iter().position(|e| e.uid == o.entry.uid))
        .map(|i| (i + 1, s.view.len()));
    let folder = ui_location::folder_name(s);
    let place = where_text(ui_location::mailbox_name(s).as_deref(), &folder, position);
    let subject = open.and_then(|o| o.view.as_ref()).map(|v| v.subject.as_str());
    let big = big_line(subject, &folder);

    let buttons = GRID
        .iter()
        .map(|&(icon, name, action)| {
            // a command that needs a message is idle while there is none, and says why
            let reason = ui_bar::answer_blocked(s, action);
            band_button(
                icon,
                name,
                ui_main::action_ref(app, action),
                ui_main::on_action as ButtonOnClickCallbackType,
                None,
                reason,
                phone,
            )
        })
        .collect();
    let band = HomeBand::create(
        ids::HOME_BAND.as_str(),
        Row::Text(place),
        Row::Text(big),
        command_bar::command_bar::<MailApp>(app, s, width),
    )
    .with_buttons(buttons)
    .with_phone(phone);
    if phone {
        band.dom()
    } else {
        band.with_width(LEAD_PX).dom()
    }
}

/// What the last command had to say, as one quiet line over the list: `None` while it has nothing.
pub(crate) fn notice(s: &MailApp) -> Option<Dom> {
    (!s.notice.is_empty()).then(|| {
        Dom::create_span_with_text(s.notice.as_str())
            .with_css("padding: 4px 12px; font-size: 0.75rem; color: system:secondary-text; flex-shrink: 0; user-select: text;")
    })
}

#[cfg(test)]
#[path = "ui_home_test.rs"]
mod ui_home_test;
