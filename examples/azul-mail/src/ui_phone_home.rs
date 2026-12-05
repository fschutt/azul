//! A phone's Home tab: tiny rows instead of the Outlook ribbon, and no footer under the list.
//!
//! ```text
//! +------------------------------------+------+
//! | ada@example.org / Inbox - 1 of 16  |[Re]  |  row 1: a small line for the place
//! | Offer for Q4                  [pen]|  [Fw]|  row 2: one big line, the open message's subject
//! | [/ search ................. ]      |[Ar]  |  (the folder's name while none is open),
//! +------------------------------------+[De]--+  the pen writes a new message
//! ```
//!
//! At the right are the four commands used most, two over two: Reply, Forward, Archive, Delete.
//! Row 3 is the shared search and command bar (`ui_bar`): text searches the folder, a line that
//! starts with "/" is a command (`mail_commands`).
//!
//! The sync and the unread mail are the rail's status slot, so nothing under the list says them
//! again. What the last command had to say ([`notice`]) is one quiet line over the list while it
//! holds.
//!
//! The band is the tab's location block (`RibbonTab::with_location`). It is as tall as the band of
//! every tab, and the chevron folds it away with the others.

use azul::{
    callbacks::ToolbarOnEventCallbackType,
    prelude::*,
    str::String as AzString,
    widgets::{Toolbar, ToolbarEvent, ToolbarEventKind, ToolbarItem},
};
use azul_appkit::{command_bar, l10n::label};

use crate::{
    ui_location,
    ui_main::{self, Action},
    MailApp,
};

/// The ids of the tools, what a `ToolbarEvent` carries back.
const TOOL_NEW: &str = "new";
const TOOL_REPLY: &str = "reply";
const TOOL_FORWARD: &str = "forward";
const TOOL_ARCHIVE: &str = "archive";
const TOOL_DELETE: &str = "delete";

/// The command a tool runs; `None` for an id that is none of them.
#[must_use]
pub(crate) fn action_of(tool: &str) -> Option<Action> {
    Some(match tool {
        TOOL_NEW => Action::NewMail,
        TOOL_REPLY => Action::Reply,
        TOOL_FORWARD => Action::Forward,
        TOOL_ARCHIVE => Action::Archive,
        TOOL_DELETE => Action::Delete,
        _ => return None,
    })
}

/// What the big line says: the subject of the open message, else the name of the shown folder.
#[must_use]
pub(crate) fn big_line(subject: Option<&str>, folder: &str) -> String {
    match subject.map(str::trim) {
        Some(subject) if !subject.is_empty() => subject.to_string(),
        _ => folder.to_string(),
    }
}

/// The context line with the place of the open message in the list: "ada@example.org / Inbox - 3 of 16".
/// `position` is the message's place (counted from 1) and the number of messages.
#[must_use]
pub(crate) fn with_position(context: &str, position: Option<(usize, usize)>) -> String {
    match position {
        Some((at, of)) if at >= 1 && at <= of => format!("{context} - {at} of {of}"),
        _ => context.to_string(),
    }
}

/// The band: the context line, the big line with its pen, the bar and the four commands. `width` is
/// the width the ribbon is laid out in, px: the bar's popup is as wide as it.
pub(crate) fn band(s: &MailApp, app: &RefAny, width: f32) -> Dom {
    let position = s
        .open
        .as_ref()
        .and_then(|o| s.view.iter().position(|e| e.uid == o.entry.uid))
        .map(|i| (i + 1, s.view.len()));
    let place = with_position(&ui_location::context(s), position);
    let folder = ui_location::folder_name(s);
    let subject = s.open.as_ref().and_then(|o| o.view.as_ref()).map(|v| v.subject.as_str());
    let big = big_line(subject, &folder);

    let context = Dom::create_span_with_text(place).with_css(
        "font-family: monospace; font-size: 0.6875rem; color: system:secondary-text; white-space: nowrap; \
         overflow: hidden; text-overflow: ellipsis; min-height: 0.875rem;",
    );
    let line = Dom::create_span_with_text(big).with_css(
        "flex-grow: 1; min-width: 0px; font-size: 1.125rem; font-weight: bold; white-space: nowrap; \
         overflow: hidden; text-overflow: ellipsis;",
    );
    let pen = Toolbar::create(label("azmail-cmd-new-mail"))
        .with_item(ToolbarItem::create_button(
            AzString::from(TOOL_NEW),
            label("azmail-cmd-new-mail"),
            AzString::from("edit"),
        ))
        .with_on_event(app.clone(), on_tool as ToolbarOnEventCallbackType)
        .dom();
    let title = Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; min-width: 0px;")
        .with_child(line)
        .with_child(pen);
    // the bar's root grows; in a row of its own it grows along the band, not down it
    let search = Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-shrink: 0; min-width: 0px;")
        .with_child(command_bar::command_bar::<MailApp>(app, s, width));
    let left = Dom::create_div()
        .with_css("display: flex; flex-direction: column; justify-content: space-between; flex-grow: 1; min-width: 0px;")
        .with_child(context)
        .with_child(title)
        .with_child(search);
    Dom::create_div()
        .with_css(
            "display: flex; flex-direction: row; align-items: center; width: 100%; height: 100%; min-height: 0px; \
             box-sizing: border-box; padding: 2px 4px 2px 12px; gap: 8px;",
        )
        .with_child(left)
        .with_child(grid(app))
}

/// The four commands, two over two: each row one toolbar of two tools, so the tools of a row are
/// as tall as each other.
fn grid(app: &RefAny) -> Dom {
    let tools = |first: (&str, &str, &str), second: (&str, &str, &str)| {
        let item = |(id, name, icon): (&str, &str, &str)| {
            ToolbarItem::create_button(AzString::from(id), label(name), AzString::from(icon))
        };
        Toolbar::create(label("azmail-phone-commands"))
            .with_item(item(first))
            .with_item(item(second))
            .with_on_event(app.clone(), on_tool as ToolbarOnEventCallbackType)
            .dom()
    };
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-shrink: 0; justify-content: center;")
        .with_child(tools(
            (TOOL_REPLY, "azmail-cmd-reply", "reply"),
            (TOOL_FORWARD, "azmail-cmd-forward", "forward"),
        ))
        .with_child(tools(
            (TOOL_ARCHIVE, "azmail-cmd-archive", "archive"),
            (TOOL_DELETE, "azmail-cmd-delete", "delete"),
        ))
}

/// What the last command had to say, as one quiet line over the list: `None` while it has nothing.
pub(crate) fn notice(s: &MailApp) -> Option<Dom> {
    (!s.notice.is_empty()).then(|| {
        Dom::create_span_with_text(s.notice.as_str())
            .with_css("padding: 4px 12px; font-size: 0.75rem; color: system:secondary-text; flex-shrink: 0;")
    })
}

/// A tool of the band: the command runs on the open message.
extern "C" fn on_tool(mut data: RefAny, mut info: CallbackInfo, event: ToolbarEvent) -> Update {
    if event.kind != ToolbarEventKind::Activate {
        return Update::DoNothing;
    }
    match action_of(event.id.as_str()) {
        Some(action) => ui_main::run_action(&mut data, &mut info, action),
        None => Update::DoNothing,
    }
}

#[cfg(test)]
#[path = "ui_phone_home_test.rs"]
mod ui_phone_home_test;
