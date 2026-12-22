//! The message window on a phone: the engine's pushed view over the inbox, full screen, with the
//! parts of a phone's mail writer.
//!
//! ```text
//! +----------------------------------+
//! | <-               [+] [S] [x] [>]  |  Close, then Attach, Save draft, Discard and Send
//! | info bar (no account, Azlin)     |
//! | To       [ token field      ] [v]|  [v] shows Cc and Bcc
//! | Cc       [ token field          ]|
//! | Bcc      [ token field          ]|
//! | From     ada@example.org         |
//! | Subject  [ text field           ]|
//! | the text of the message          |
//! | (on its paper, as high as it can)|
//! | B  I  U  list  1.  link          |  the formatting, above the keyboard
//! +----------------------------------+
//! ```
//!
//! There is no title bar and no ribbon: the subject is the title, and the system's BACK (or the
//! arrow) is the window's close request, which asks "Save changes?" when the mail was edited.
//! Every tool is one `Toolbar` tool, so the tools of a row are as tall as each other and each is
//! named for a screen reader. What a tool does is the desktop window's own action
//! (`ComposeAction`), so there is one place that sends, saves and formats.

use azul::{
    callbacks::ToolbarOnEventCallbackType,
    prelude::*,
    str::String as AzString,
    widgets::{RichBlockKind, RichFormat, Toolbar, ToolbarEvent, ToolbarEventKind, ToolbarItem},
};
use azul_appkit::l10n::label;

use super::{
    address_input, attachments_row, azlin_bar, compose_ref, crypt_bar, editor_dom, field_input, link_bar, local_bar,
    refused_bar, run_compose_action, send_label, status_bar, target_of, with_compose, Compose, ComposeAction, ComposeField, ComposeStatus,
};
use crate::ids;

/// How far the link and attachment rows keep from the window's left edge: the header rows' side padding.
const ROW_INSET: u32 = 12;

/// The ids of the tools, what a `ToolbarEvent` carries back.
const TOOL_BACK: &str = "back";
const TOOL_ATTACH: &str = "attach";
const TOOL_SAVE: &str = "save";
const TOOL_DISCARD: &str = "discard";
const TOOL_SEND: &str = "send";
const TOOL_BOLD: &str = "bold";
const TOOL_ITALIC: &str = "italic";
const TOOL_UNDERLINE: &str = "underline";
const TOOL_BULLETS: &str = "bullets";
const TOOL_NUMBERING: &str = "numbering";
const TOOL_LINK: &str = "link";
const TOOL_RECIPIENTS: &str = "recipients";
const TOOL_SIGN: &str = "sign";
const TOOL_ENCRYPT: &str = "encrypt";

/// The action a tool stands for; `None` for an id that is none of them.
#[must_use]
pub(crate) fn action_of(tool: &str) -> Option<ComposeAction> {
    Some(match tool {
        TOOL_BACK => ComposeAction::Back,
        TOOL_ATTACH => ComposeAction::AttachFile,
        TOOL_SAVE => ComposeAction::Save,
        TOOL_DISCARD => ComposeAction::Discard,
        TOOL_SEND => ComposeAction::Send,
        TOOL_BOLD => ComposeAction::Bold,
        TOOL_ITALIC => ComposeAction::Italic,
        TOOL_UNDERLINE => ComposeAction::Underline,
        TOOL_BULLETS => ComposeAction::Bullets,
        TOOL_NUMBERING => ComposeAction::Numbering,
        TOOL_LINK => ComposeAction::ToggleLink,
        TOOL_RECIPIENTS => ComposeAction::ToggleRecipients,
        TOOL_SIGN => ComposeAction::ToggleSign,
        TOOL_ENCRYPT => ComposeAction::ToggleEncrypt,
        _ => return None,
    })
}

/// Whether the Cc and Bcc rows show: asked for with the tool, and always while one holds a
/// recipient (a reply to all starts with them).
#[must_use]
pub(crate) fn shows_more_recipients(open: bool, cc: &str, bcc: &str, cc_typed: &str, bcc_typed: &str) -> bool {
    open || [cc, bcc, cc_typed, bcc_typed].iter().any(|line| !line.trim().is_empty())
}

/// The whole window below the system's bars: the tools, the header fields, the text and the
/// formatting.
pub(crate) fn column(s: &crate::MailApp, c: &Compose, app: &RefAny, azlin: bool) -> Dom {
    let mut column = Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; min-width: 0px;")
        .with_child(top_tools(c, app));
    if c.is_local() {
        column.add_child(local_bar(c));
    } else if azlin {
        column.add_child(azlin_bar(c));
    }
    if let Some(bar) = refused_bar(c) {
        column.add_child(bar);
    }
    if let Some(bar) = crypt_bar(s, c, app) {
        column.add_child(bar);
    }
    column.add_child(fields(c, app));
    if c.show_link {
        column.add_child(link_bar(c, app, ROW_INSET));
    }
    if !c.attachments.is_empty() {
        column.add_child(attachments_row(c, app, ROW_INSET));
    }
    column.add_child(editor_dom(c, app));
    // what Save and Send did, or why they could not: a line only while there is something to say
    if !matches!(c.status, ComposeStatus::Editing) {
        column.add_child(status_bar(c));
    }
    column.add_child(bottom_tools(c, app));
    column
}

/// Close at the left; Attach, Save draft, Discard and Send at the right (Send never goes into the
/// "more" menu).
fn top_tools(c: &Compose, app: &RefAny) -> Dom {
    let send_label = send_label(c);
    let items = vec![
        ToolbarItem::create_button(AzString::from(TOOL_BACK), label("azmail-compose-close"), AzString::from("arrow_back")),
        ToolbarItem::create_spacer(),
        ToolbarItem::create_toggle(AzString::from(TOOL_ENCRYPT), label("azmail-crypt-encrypt"), AzString::from("lock"), c.crypt.encrypt),
        ToolbarItem::create_toggle(AzString::from(TOOL_SIGN), label("azmail-crypt-sign"), AzString::from("draw"), c.crypt.sign),
        ToolbarItem::create_button(
            AzString::from(TOOL_ATTACH),
            label("azmail-compose-attach"),
            AzString::from("attach_file"),
        ),
        ToolbarItem::create_button(
            AzString::from(TOOL_SAVE),
            label("azmail-compose-save-draft"),
            AzString::from("save"),
        ),
        ToolbarItem::create_button(
            AzString::from(TOOL_DISCARD),
            label("azmail-compose-discard"),
            AzString::from("delete"),
        ),
        ToolbarItem::create_button(AzString::from(TOOL_SEND), label(send_label), AzString::from("send"))
            .with_never_overflow(true),
    ];
    let toolbar = c
        .fit_top
        .apply(Toolbar::create(label("azmail-compose-tools")).with_items(items))
        .with_on_event(compose_ref(app, c.id), on_top_tool as ToolbarOnEventCallbackType)
        .dom()
        .with_id(ids::COMPOSE_TOOLS);
    Dom::create_div()
        .with_css("flex-shrink: 0; min-width: 0px; padding: 0px 4px; border-bottom: 1px solid system:separator;")
        .with_child(toolbar)
}

/// The formatting of the text at the caret: Bold, Italic, Underline, Bullets, Numbering, Link.
fn bottom_tools(c: &Compose, app: &RefAny) -> Dom {
    let body = &c.body;
    let toggle = |id: &str, name: &str, icon: &str, on: bool| {
        ToolbarItem::create_toggle(AzString::from(id), label(name), AzString::from(icon), on)
    };
    let items = vec![
        toggle(TOOL_BOLD, "azmail-compose-bold", "format_bold", body.is_current_format(RichFormat::Bold)),
        toggle(TOOL_ITALIC, "azmail-compose-italic", "format_italic", body.is_current_format(RichFormat::Italic)),
        toggle(
            TOOL_UNDERLINE,
            "azmail-compose-underline",
            "format_underlined",
            body.is_current_format(RichFormat::Underline),
        ),
        ToolbarItem::create_separator(),
        toggle(
            TOOL_BULLETS,
            "azmail-compose-bullets",
            "format_list_bulleted",
            body.is_current_kind(RichBlockKind::Bullet(0)),
        ),
        toggle(
            TOOL_NUMBERING,
            "azmail-compose-numbering",
            "format_list_numbered",
            body.is_current_kind(RichBlockKind::Numbered(0)),
        ),
        ToolbarItem::create_separator(),
        toggle(TOOL_LINK, "azmail-compose-link", "link", c.show_link),
    ];
    let toolbar = c
        .fit_bottom
        .apply(Toolbar::create(label("azmail-compose-formatting")).with_items(items))
        .with_on_event(compose_ref(app, c.id), on_formatting_tool as ToolbarOnEventCallbackType)
        .dom()
        .with_id(ids::COMPOSE_FORMAT);
    Dom::create_div()
        .with_css("flex-shrink: 0; min-width: 0px; padding: 0px 4px; border-top: 1px solid system:separator;")
        .with_child(toolbar)
}

/// One header row: its name at the left, the field, and what stands at its end.
fn row(name: &str, field: Dom, end: Option<Dom>) -> Dom {
    let mut row = Dom::create_div()
        .with_css(
            "display: flex; flex-direction: row; align-items: center; flex-shrink: 0; min-height: 48px; \
             min-width: 0px; padding: 0px 12px; border-bottom: 1px solid system:separator;",
        )
        .with_child(
            Dom::create_span_with_text(label(name))
                .with_css("width: 4.5rem; flex-shrink: 0; font-size: 0.8125rem; color: system:secondary-text;"),
        )
        .with_child(field.with_css("flex-grow: 1; min-width: 0px;"));
    if let Some(end) = end {
        row.add_child(end);
    }
    row
}

/// To, Cc and Bcc (the last two when asked for), From, Subject.
fn fields(c: &Compose, app: &RefAny) -> Dom {
    let more = shows_more_recipients(c.recipients_open, &c.cc, &c.bcc, &c.cc_typed, &c.bcc_typed);
    let recipients = Toolbar::create(label("azmail-compose-more-recipients"))
        .with_item(ToolbarItem::create_toggle(
            AzString::from(TOOL_RECIPIENTS),
            label("azmail-compose-more-recipients"),
            AzString::from(if more { "expand_less" } else { "expand_more" }),
            more,
        ))
        .with_on_event(compose_ref(app, c.id), on_recipients_tool as ToolbarOnEventCallbackType)
        .dom();
    let mut fields = Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-shrink: 0; min-width: 0px;")
        .with_child(row(
            "azmail-compose-label-to",
            address_input(app, c, ComposeField::To, ids::COMPOSE_TO),
            Some(recipients),
        ));
    if more {
        fields.add_child(row(
            "azmail-compose-label-cc",
            address_input(app, c, ComposeField::Cc, ids::COMPOSE_CC),
            None,
        ));
        fields.add_child(row(
            "azmail-compose-label-bcc",
            address_input(app, c, ComposeField::Bcc, ids::COMPOSE_BCC),
            None,
        ));
    }
    // The address the mail leaves from: typed without an account, else the account's, read only.
    let from = if c.is_local() {
        super::field_widget(app, c.id, ComposeField::From, &c.from)
            .with_placeholder(label(super::FROM_PLACEHOLDER))
            .dom()
            .with_id(ids::COMPOSE_FROM)
    } else {
        Dom::create_span_with_text(c.from.as_str()).with_css("font-size: 0.8125rem;")
    };
    fields.add_child(row("azmail-compose-from", from, None));
    fields.add_child(row(
        "azmail-compose-label-subject",
        field_input(app, c.id, ComposeField::Subject, &c.subject, ids::COMPOSE_SUBJECT),
        None,
    ));
    fields
}

/// The bars of the window: each keeps its own measure, and a one-tool bar keeps none.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Bar {
    Top,
    Formatting,
    Recipients,
}

/// A tool of the top bar: its action runs, and the bar's measure is kept.
extern "C" fn on_top_tool(mut data: RefAny, mut info: CallbackInfo, event: ToolbarEvent) -> Update {
    on_tool(&mut data, &mut info, &event, Bar::Top)
}

/// A tool of the formatting bar.
extern "C" fn on_formatting_tool(mut data: RefAny, mut info: CallbackInfo, event: ToolbarEvent) -> Update {
    on_tool(&mut data, &mut info, &event, Bar::Formatting)
}

/// The tool that opens the Cc and Bcc rows.
extern "C" fn on_recipients_tool(mut data: RefAny, mut info: CallbackInfo, event: ToolbarEvent) -> Update {
    on_tool(&mut data, &mut info, &event, Bar::Recipients)
}

fn on_tool(data: &mut RefAny, info: &mut CallbackInfo, event: &ToolbarEvent, bar: Bar) -> Update {
    let Some((mut app, id)) = target_of(data) else {
        return Update::DoNothing;
    };
    if event.kind == ToolbarEventKind::Resize {
        // the bar measured itself: it is built again to fit when that changed (a bar of one tool has no overflow)
        let changed = with_compose(&mut app, id, |s, at, _| {
            let c = &mut s.composes[at];
            match bar {
                Bar::Top => c.fit_top.take(event),
                Bar::Formatting => c.fit_bottom.take(event),
                Bar::Recipients => false,
            }
        })
        .unwrap_or(false);
        return if changed { Update::RefreshDom } else { Update::DoNothing };
    }
    match action_of(event.id.as_str()) {
        Some(action) => run_compose_action(&mut app, info, id, action),
        None => Update::DoNothing,
    }
}

#[cfg(test)]
#[path = "ui_compose_phone_test.rs"]
mod ui_compose_phone_test;
