//! A phone's Home tab: tiny rows instead of the Outlook ribbon, and no footer under the list.
//!
//! ```text
//! +------------------------------------+------+
//! | ada@example.org / Inbox            |[Re]  |  a small line for the context
//! | Offer for Q4                  [pen]|  [Fw]|  one big line: the open message's subject
//! | [ Search Inbox ........... ]       |[Ar]  |  (the folder's name while none is open),
//! +------------------------------------+[De]--+  the pen writes a new message
//! ```
//!
//! At the right are the four commands used most, two over two: Reply, Forward, Archive, Delete.
//! At the bottom of the band is the search of the folder. A line that starts with "/" is a command
//! (`mail_commands`), not a search.
//!
//! The sync and the unread mail are the rail's status slot, so nothing under the list says them
//! again. What the last command had to say ([`notice`]) is one quiet line over the list while it
//! holds.
//!
//! The band is the tab's location block (`RibbonTab::with_location`). It is as tall as the band of
//! every tab, and the chevron folds it away with the others.

use azul::{
    callbacks::{TextInputOnTextInputCallbackType, TextInputOnVirtualKeyDownCallbackType, ToolbarOnEventCallbackType},
    dom::VirtualKeyCode,
    prelude::*,
    str::String as AzString,
    widgets::{OnTextInputReturn, TextInput, TextInputState, TextInputValid, Toolbar, ToolbarEvent, ToolbarEventKind, ToolbarItem},
};
use azul_appkit::l10n::{label, t_args, Arg};

use crate::mail_commands::{self, Line, Outcome};

use crate::{
    ids, ui_location,
    ui_main::{self, Action},
    with_app, MailApp,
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

/// The band: the context line, the big line with its pen, the search and the four commands.
pub(crate) fn band(s: &MailApp, app: &RefAny) -> Dom {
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
    let search = TextInput::create_search()
        .with_text(s.line.as_str())
        .with_placeholder(t_args("azmail-search-folder", &[("folder", Arg::from(folder))]))
        .with_on_text_input(app.clone(), on_search as TextInputOnTextInputCallbackType)
        .with_on_virtual_key_down(app.clone(), on_key as TextInputOnVirtualKeyDownCallbackType)
        .dom()
        .with_id(ids::SEARCH);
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

/// The part of what the line holds that searches the folder: the text of a search, nothing for a
/// command or an empty line.
#[must_use]
pub(crate) fn search_of(line: &str) -> String {
    match mail_commands::parse(line) {
        Line::Search(text) => text.to_string(),
        Line::Empty | Line::Command { .. } => String::new(),
    }
}

/// The line changed: the folder is searched with the part that is a search, from its top, and a
/// "/" command waits for Enter.
extern "C" fn on_search(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let line = state.get_text().as_str().to_string();
    let update = with_app(&mut data, |s, _| {
        let search = search_of(&line);
        s.line = line;
        if s.search != search {
            s.search = search;
            s.first_row = 0;
            s.selection = azul::widgets::ListSelection::create();
            s.rebuild_view();
        }
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing);
    OnTextInputReturn {
        update,
        valid: TextInputValid::Yes,
    }
}

/// Enter in the line runs the "/" command it holds, on the open message; an unknown name says so.
extern "C" fn on_key(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    let enter = matches!(key, Some(VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter));
    let line = state.get_text().as_str().to_string();
    let Line::Command { name, .. } = mail_commands::parse(&line) else {
        return OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes };
    };
    if !enter || name.is_empty() {
        return OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes };
    }
    info.stop_propagation();
    let Some((command, _arguments)) = mail_commands::resolve(name) else {
        let update = with_app(&mut data, |s, _| {
            s.notice = t_args("azmail-command-unknown", &[("name", Arg::from(name))]);
            Update::RefreshDom
        })
        .unwrap_or(Update::DoNothing);
        return OnTextInputReturn { update, valid: TextInputValid::Yes };
    };
    // the line is spent: the command runs on the open message
    let _ = with_app(&mut data, |s, _| {
        s.line.clear();
        s.search.clear();
    });
    let update = match command.outcome {
        Outcome::Do(action) => ui_main::run_action(&mut data, &mut info, action),
    };
    OnTextInputReturn {
        update: if matches!(update, Update::DoNothing) { Update::RefreshDom } else { update },
        valid: TextInputValid::Yes,
    }
}

#[cfg(test)]
#[path = "ui_phone_home_test.rs"]
mod ui_phone_home_test;
