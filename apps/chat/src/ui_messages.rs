//! The message pane: the open conversation's messages one under the other, the newest at the bottom, over the composer
//! (`ui_composer`). A run of messages of one writer shares one name line, a new day has its heading, and the line "N new messages"
//! stands over the first message the person has not read.
//!
//! A message is clickable on its text: it is chosen, and the toolbar stands under it (reply, react, edit, delete, copy, report). What
//! hangs on a message (a call card, the reaction chips, the line that opens its thread) is clickable on its own and never inside the
//! text's click. The same block draws a message in the thread (`ui_thread`).
//!
//! The list is scrolled to its end when a conversation opens or a message is sent (`ui::scroll_later`). It lists the newest
//! `ChatApp::visible` messages; "Show earlier messages" lists more (up to the limit).
//!
//! The sizes of the text written here are in `rem`, never in px.

use azul::{
    callbacks::ButtonOnClickCallbackType,
    dom::{AccessibilityInfo, AccessibilityRole},
    prelude::*,
    shells::ShellEmptyState,
    str::String as AzString,
    widgets::{Avatar, AvatarSize, Button, ButtonType},
};
use azul_appkit::{
    l10n::{label, t, t_args, Arg},
    pieces::{block, clickable_as, column, flex_row, text},
};
use azul_chat_core::{
    limits,
    log::Message,
    space::{Space, SpaceState},
};
use azul_room_core::entry::Attachment;

use crate::{
    actions::{self, Action, MsgAction},
    ids,
    nav,
    ui::{self, ChatApp},
    ui_band, ui_composer,
};

/// Where a message is drawn: in the list, or in the thread beside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pane {
    Main,
    Thread,
}

const ROW_CSS: &str = "display: flex; flex-direction: row; align-items: flex-start; padding: 2px 12px; min-width: 0px;";
const AVATAR_COL: &str = "flex-shrink: 0; width: 36px; margin-right: 10px; padding-top: 2px;";
const BODY_COL: &str = "display: flex; flex-direction: column; flex-grow: 1; flex-shrink: 1; min-width: 0px;";
const SECONDARY: &str = "font-size: 0.75rem; color: system:secondary-text;";
const CHOSEN_BG: &str = "background-color: var(--az-accent-soft, #e1e6e1);";
const MENTION_BG: &str = "background-color: rgba(255, 196, 0, 0.14);";
const OUTLINE: &str = "border: 1px solid rgba(128, 128, 128, 0.4);";

// ==== Buttons ====

/// A button of an icon alone (the words are its name for a screen reader and its tooltip).
pub(crate) fn icon_button(icon: &str, words: &str, id: AzString, data: RefAny, callback: ButtonOnClickCallbackType) -> Dom {
    Button::create("")
        .with_icon(icon)
        .with_on_click(data, callback)
        .dom()
        .with_id(id)
        .with_accessibility_assign(AccessibilityInfo::named(t(words).as_str(), AccessibilityRole::PushButton))
}

/// A button with words.
pub(crate) fn word_button(words: &str, id: AzString, data: RefAny, callback: ButtonOnClickCallbackType, kind: ButtonType) -> Dom {
    Button::create(label(words)).with_button_type(kind).with_on_click(data, callback).dom().with_id(id)
}

/// A button of the window's own commands.
pub(crate) fn action_button(app: &RefAny, words: &str, id: AzString, action: Action, kind: ButtonType) -> Dom {
    word_button(words, id, actions::action_ref(app, action), actions::on_action as ButtonOnClickCallbackType, kind)
}

fn tool(app: &RefAny, m: &Message, icon: &str, words: &str, id: AzString, action: MsgAction) -> Dom {
    icon_button(icon, words, id, actions::msg_ref(app, &m.id, action), actions::on_message_action as ButtonOnClickCallbackType)
}

// ==== The pane ====

/// The body of the window while a conversation is the main view.
pub(crate) fn conversation(s: &ChatApp, app: &RefAny) -> Dom {
    let Some(space) = s.current_space() else {
        return no_conversation(app);
    };
    let mut parts = Vec::new();
    if space.state == SpaceState::Request {
        parts.push(request_bar(s, app, space));
    }
    if ui_band::needle(&s.query).is_empty() {
        parts.push(list(s, app));
    } else {
        parts.push(search_results(s, app));
    }
    if space.state == SpaceState::Active {
        parts.push(ui_composer::composer(s, app, space));
    }
    column("flex-grow: 1; min-height: 0px; min-width: 0px;", parts).with_id(ids::CONVERSATION)
}

/// What the pane says while there is no conversation.
/// The body of the window while the device's key waits for the person: the keyring has not been asked yet.
pub(crate) fn locked(app: &RefAny) -> Dom {
    let empty = ShellEmptyState::create(label("azchat-locked"))
        .with_icon("lock")
        .with_detail(label("azchat-locked-detail"))
        .with_action_label(label("azchat-unlock"))
        .with_on_action(actions::action_ref(app, Action::Unlock), actions::on_action as ButtonOnClickCallbackType)
        .dom();
    column("flex-grow: 1; min-height: 0px; justify-content: center;", vec![empty]).with_id(ids::LOCKED)
}

fn no_conversation(app: &RefAny) -> Dom {
    let empty = ShellEmptyState::create(label("azchat-none-open"))
        .with_icon("forum")
        .with_detail(label("azchat-none-open-detail"))
        .with_action_label(label("azchat-new-conversation"))
        .with_on_action(actions::action_ref(app, Action::NewConversation), actions::on_action as ButtonOnClickCallbackType)
        .dom();
    column("flex-grow: 1; min-height: 0px; justify-content: center;", vec![empty]).with_id(ids::EMPTY)
}

/// The bar over a message request: the stranger's first words are below it, nothing can be sent until it is accepted.
fn request_bar(s: &ChatApp, app: &RefAny, space: &Space) -> Dom {
    let who = space.shown_title(&s.me);
    column(
        "padding: 10px 12px; flex-shrink: 0; background-color: var(--az-accent-soft, #e1e6e1);",
        vec![
            block("font-size: 0.875rem; font-weight: 600;", text(t_args("azchat-request-from", &[("name", Arg::from(who))]))),
            block(&format!("{SECONDARY} margin: 2px 0px 8px 0px;"), text(t("azchat-request-note"))),
            flex_row(
                "gap: 0.5rem; flex-wrap: wrap;",
                vec![
                    action_button(app, "azchat-request-accept", ids::REQUEST_ACCEPT, Action::AcceptRequest, ButtonType::Primary),
                    action_button(app, "azchat-request-delete", ids::REQUEST_DELETE, Action::DeleteRequest, ButtonType::Default),
                    action_button(app, "azchat-request-block", ids::REQUEST_BLOCK, Action::BlockRequest, ButtonType::Danger),
                ],
            ),
        ],
    )
    .with_id(ids::REQUEST_BAR)
}

/// The messages of the open conversation.
fn list(s: &ChatApp, app: &RefAny) -> Dom {
    let msgs: Vec<&Message> = s.current_log().map(|l| l.top_level(s.visible)).unwrap_or_default();
    let marker = s.read_marker();
    let rows = nav::plan_rows(&msgs, &marker, &s.me, s.offset_secs);
    let today = nav::day_of(s.now_ms(), s.offset_secs);
    let mut children: Vec<Dom> = Vec::new();
    if msgs.len() >= s.visible && s.visible < limits::MAX_LISTED {
        children.push(
            flex_row(
                "justify-content: center; padding: 8px 0px;",
                vec![action_button(app, "azchat-load-earlier", ids::LOAD_EARLIER, Action::LoadEarlier, ButtonType::Default)],
            ),
        );
    }
    if msgs.is_empty() {
        children.push(
            ShellEmptyState::create(label("azchat-no-messages"))
                .with_icon("forum")
                .with_detail(label("azchat-no-messages-detail"))
                .dom(),
        );
    }
    for (m, plan) in msgs.iter().zip(rows.iter()) {
        if let Some(day) = plan.day {
            children.push(day_heading(day, today));
        }
        if let Some(count) = plan.unread_line {
            children.push(unread_line(count));
        }
        children.push(message_block(s, app, m, plan.head, Pane::Main, plan.index));
    }
    children.push(Dom::create_div().with_css("height: 8px; flex-shrink: 0;").with_id(ids::MESSAGES_END));
    column("flex-grow: 1; min-height: 0px; min-width: 0px; overflow-y: auto; padding: 4px 0px;", children).with_id(ids::MESSAGES)
}

fn day_heading(day: i64, today: i64) -> Dom {
    flex_row(
        "justify-content: center; padding: 12px 12px 4px 12px; font-size: 0.75rem; font-weight: 600; color: system:secondary-text;",
        vec![text(ui::day_text(day, today))],
    )
}

fn unread_line(count: usize) -> Dom {
    flex_row(
        "justify-content: center; margin: 6px 12px; padding-top: 4px; border-top: 1px solid var(--az-accent, #2f6fdb); \
         font-size: 0.75rem; font-weight: 600; color: var(--az-accent, #2f6fdb);",
        vec![text(t_args("azchat-new-messages", &[("count", Arg::from(count))]))],
    )
    .with_id(ids::UNREAD_LINE)
}

// ==== One message ====

/// The words a screen reader says for a message.
fn spoken(s: &ChatApp, m: &Message, name: &str) -> String {
    let time = ui::clock_text(m.ts, s.offset_secs);
    if m.deleted {
        format!("{name}, {time}: {}", t("azchat-deleted"))
    } else if m.call.is_some() {
        t_args("azchat-call-started", &[("name", Arg::from(name.to_string()))])
    } else {
        format!("{name}, {time}: {}", m.text)
    }
}

/// One message of the list or of the thread: the avatar (the first of a run), the name and the time, the text, what hangs on it.
pub(crate) fn message_block(s: &ChatApp, app: &RefAny, m: &Message, head: bool, pane: Pane, index: usize) -> Dom {
    let chosen = s.chosen.as_deref() == Some(m.id.as_str());
    let name = s.shown_name(m);
    let mut content: Vec<Dom> = Vec::new();
    if head {
        content.push(head_line(s, m, &name));
    }
    if m.call.is_none() {
        content.push(body_text(m));
    }
    if !m.deleted {
        if m.call.is_none() && s.is_unsent(&m.id) {
            content.push(block(SECONDARY, text(t("azchat-sending"))));
        }
    }
    // the root of a thread, drawn at the top of its pane, is no target: its tools are in the list
    let interactive = !(pane == Pane::Thread && index == 0) && m.call.is_none();
    let text_block = column("min-width: 0px;", content);
    let text_block = if interactive {
        clickable_as(
            text_block,
            &spoken(s, m, &name),
            AccessibilityRole::ListItem,
            actions::msg_ref(app, &m.id, MsgAction::Choose),
            actions::on_message_action,
        )
    } else {
        text_block
    };
    let mut body = vec![text_block];
    // the files hang under the text: each is a target of its own, never inside the text's click
    if !m.deleted {
        for (i, file) in m.files.iter().enumerate() {
            body.push(file_row(app, m, file, i));
        }
    }
    if m.call.is_some() {
        body.push(call_card(app, m, &name, index));
    }
    if !m.deleted {
        let chips: Vec<Dom> = m
            .reactions
            .iter()
            .filter(|(_, who)| !who.is_empty())
            .enumerate()
            .map(|(i, (reaction, who))| chip(app, m, reaction, who.len(), who.contains(&s.me), ids::reaction_chip(pane == Pane::Thread, index, i)))
            .collect();
        if !chips.is_empty() {
            body.push(flex_row("flex-wrap: wrap; margin-top: 4px;", chips));
        }
    }
    if pane == Pane::Main {
        if let Some(log) = s.current_log() {
            let count = log.reply_count(&m.id);
            if count > 0 {
                body.push(thread_link(s, app, m, count, log.last_reply(&m.id), index));
            }
        }
    }
    if chosen && interactive {
        body.push(tools(s, app, m, pane));
    }
    let avatar = if head {
        Avatar::create(AzString::from(nav::initials(&name).as_str())).with_size(AvatarSize::Small).dom()
    } else {
        Dom::create_div()
    };
    let shade = if chosen {
        CHOSEN_BG
    } else if m.mentions.contains(&s.me) && !m.deleted {
        MENTION_BG
    } else {
        ""
    };
    let id = if pane == Pane::Main { ids::message_row(index) } else { ids::thread_row(index) };
    Dom::create_div()
        .with_css(format!("{ROW_CSS} {shade}"))
        .with_child(Dom::create_div().with_css(AVATAR_COL).with_child(avatar))
        .with_child(column(BODY_COL, body))
        .with_id(id)
}

fn head_line(s: &ChatApp, m: &Message, name: &str) -> Dom {
    flex_row(
        "align-items: baseline;",
        vec![
            block("font-size: 0.875rem; font-weight: 700;", text(name)),
            block(&format!("{SECONDARY} margin-left: 8px;"), text(ui::clock_text(m.ts, s.offset_secs))),
        ],
    )
}

fn body_text(m: &Message) -> Dom {
    if m.deleted {
        return block("font-size: 0.9375rem; font-style: italic; color: system:secondary-text;", text(t("azchat-deleted")));
    }
    let mut kids: Vec<Dom> = Vec::new();
    if !m.text.is_empty() {
        kids.push(text(m.text.as_str()));
    }
    if m.edited.is_some() {
        kids.push(text(t("azchat-edited")).with_css(format!("{SECONDARY} margin-left: 6px;")));
    }
    Dom::create_div().with_css("font-size: 0.9375rem; overflow-wrap: anywhere;").with_children(DomVec::from_vec(kids))
}

/// A file of a message: a tap saves it (or says where it is in the team drive).
fn file_row(app: &RefAny, m: &Message, file: &Attachment, index: usize) -> Dom {
    let size = if file.size > 0 { nav::size_text(file.size) } else { String::new() };
    let row = flex_row(
        &format!("align-self: flex-start; max-width: 100%; margin-top: 4px; padding: 4px 10px; border-radius: 6px; {OUTLINE}"),
        vec![
            Dom::create_icon(AzString::from("attach_file")).with_css("font-size: 18px; flex-shrink: 0; margin-right: 6px;"),
            block("font-size: 0.8125rem; overflow-wrap: anywhere;", text(file.name.as_str())),
            block(&format!("{SECONDARY} margin-left: 8px; flex-shrink: 0;"), text(size)),
        ],
    );
    clickable_as(
        row,
        &t_args("azchat-file-save", &[("name", Arg::from(file.name.clone()))]),
        AccessibilityRole::PushButton,
        actions::msg_ref(app, &m.id, MsgAction::OpenFile(index)),
        actions::on_message_action,
    )
}

fn call_card(app: &RefAny, m: &Message, name: &str, index: usize) -> Dom {
    flex_row(
        &format!("align-self: flex-start; margin-top: 2px; padding: 6px 10px; border-radius: 8px; {OUTLINE}"),
        vec![
            Dom::create_icon(AzString::from("call")).with_css("font-size: 20px; flex-shrink: 0; margin-right: 8px;"),
            block("font-size: 0.875rem; margin-right: 12px;", text(t_args("azchat-call-started", &[("name", Arg::from(name.to_string()))]))),
            word_button(
                "azchat-join-call",
                ids::call_join(index),
                actions::msg_ref(app, &m.id, MsgAction::OpenCall),
                actions::on_message_action as ButtonOnClickCallbackType,
                ButtonType::Primary,
            ),
        ],
    )
}

fn chip(app: &RefAny, m: &Message, reaction: &str, count: usize, mine: bool, id: AzString) -> Dom {
    let (icon, words) = nav::reaction_look(reaction);
    let spoken = t_args(
        "azchat-reaction-chip",
        &[("reaction", Arg::from(t(words))), ("count", Arg::from(count))],
    );
    let shade = if mine { CHOSEN_BG } else { "" };
    let inner = flex_row(
        &format!("padding: 2px 8px; margin: 2px 4px 0px 0px; border-radius: 10px; font-size: 0.75rem; {OUTLINE} {shade}"),
        vec![
            Dom::create_icon(AzString::from(icon)).with_css("font-size: 14px; margin-right: 4px;"),
            text(count.to_string()),
        ],
    );
    clickable_as(
        inner.with_id(id),
        &spoken,
        AccessibilityRole::PushButton,
        actions::msg_ref(app, &m.id, MsgAction::React(reaction.to_string())),
        actions::on_message_action,
    )
}

fn thread_link(s: &ChatApp, app: &RefAny, m: &Message, count: usize, last: Option<&Message>, index: usize) -> Dom {
    let words = t_args("azchat-replies", &[("count", Arg::from(count))]);
    let mut parts = vec![
        Dom::create_icon(AzString::from("forum")).with_css("font-size: 16px; margin-right: 6px; color: var(--az-accent, #2f6fdb);"),
        block("font-size: 0.8125rem; font-weight: 600; color: var(--az-accent, #2f6fdb);", text(words.as_str())),
    ];
    if let Some(last) = last {
        let when = t_args("azchat-last-reply", &[("time", Arg::from(ui::clock_text(last.ts, s.offset_secs)))]);
        parts.push(block(&format!("{SECONDARY} margin-left: 8px;"), text(when)));
    }
    clickable_as(
        flex_row("align-self: flex-start; margin-top: 4px; padding: 2px 0px;", parts).with_id(ids::thread_link(index)),
        &words,
        AccessibilityRole::Link,
        actions::msg_ref(app, &m.id, MsgAction::Thread),
        actions::on_message_action,
    )
}

/// The toolbar under the chosen message: reply, react, edit and delete of one's own, copy, report of another's. The picker of the
/// reactions and the question "Delete this message?" take its place while they are open.
fn tools(s: &ChatApp, app: &RefAny, m: &Message, pane: Pane) -> Dom {
    let mine = m.sender == s.me;
    if s.confirm_delete.as_deref() == Some(m.id.as_str()) {
        return column(
            "margin-top: 4px;",
            vec![
                block("font-size: 0.8125rem; margin-bottom: 4px;", text(t("azchat-delete-ask"))),
                flex_row(
                    "gap: 0.5rem;",
                    vec![
                        word_button(
                            "azchat-delete",
                            ids::TOOL_DELETE,
                            actions::msg_ref(app, &m.id, MsgAction::Delete),
                            actions::on_message_action as ButtonOnClickCallbackType,
                            ButtonType::Danger,
                        ),
                        word_button(
                            "azchat-keep",
                            ids::DELETE_KEEP,
                            actions::msg_ref(app, &m.id, MsgAction::KeepMessage),
                            actions::on_message_action as ButtonOnClickCallbackType,
                            ButtonType::Default,
                        ),
                    ],
                ),
            ],
        )
        .with_id(ids::DELETE_CONFIRM);
    }
    let mut buttons: Vec<Dom> = Vec::new();
    if pane == Pane::Main {
        buttons.push(tool(app, m, "reply", "azchat-tool-reply", ids::TOOL_REPLY, MsgAction::Thread));
    }
    buttons.push(tool(app, m, "add_reaction", "azchat-tool-react", ids::TOOL_REACT, MsgAction::ReactionPicker));
    if mine {
        buttons.push(tool(app, m, "edit", "azchat-tool-edit", ids::TOOL_EDIT, MsgAction::Edit));
        buttons.push(tool(app, m, "delete", "azchat-tool-delete", ids::TOOL_DELETE, MsgAction::AskDelete));
    }
    buttons.push(tool(app, m, "content_copy", "azchat-tool-copy", ids::TOOL_COPY, MsgAction::Copy));
    if !mine {
        buttons.push(tool(app, m, "flag", "azchat-tool-report", ids::TOOL_REPORT, MsgAction::Report));
    }
    let mut rows = vec![flex_row("gap: 0.25rem; flex-wrap: wrap; margin-top: 4px;", buttons).with_id(ids::MESSAGE_TOOLS)];
    if s.reaction_picker {
        let picks: Vec<Dom> = nav::REACTIONS
            .iter()
            .enumerate()
            .map(|(i, (name, icon, words))| {
                icon_button(icon, words, ids::picker_reaction(i), actions::msg_ref(app, &m.id, MsgAction::React((*name).to_string())), actions::on_message_action as ButtonOnClickCallbackType)
            })
            .collect();
        rows.push(flex_row("gap: 0.25rem; flex-wrap: wrap; margin-top: 4px;", picks).with_id(ids::REACTIONS_PICKER));
    }
    column("", rows)
}

// ==== Search ====

/// What the search field found, instead of the list.
fn search_results(s: &ChatApp, app: &RefAny) -> Dom {
    let needle = ui_band::needle(&s.query);
    let hits: Vec<&Message> = s.current_log().map(|l| l.search(needle)).unwrap_or_default();
    if hits.is_empty() {
        let empty = ShellEmptyState::create(label("azchat-search-none")).with_icon("search").with_detail(label("azchat-search-none-detail")).dom();
        return column("flex-grow: 1; min-height: 0px; justify-content: center;", vec![empty]).with_id(ids::SEARCH_RESULTS);
    }
    let today = nav::day_of(s.now_ms(), s.offset_secs);
    let mut rows = vec![block(
        &format!("{SECONDARY} padding: 8px 12px;"),
        text(t_args("azchat-search-count", &[("count", Arg::from(hits.len()))])),
    )];
    for (i, m) in hits.iter().enumerate() {
        let name = s.shown_name(m);
        let when = format!("{}, {}", ui::day_text(nav::day_of(m.ts, s.offset_secs), today), ui::clock_text(m.ts, s.offset_secs));
        let inner = column(
            "padding: 6px 12px; min-width: 0px;",
            vec![
                flex_row(
                    "align-items: baseline;",
                    vec![
                        block("font-size: 0.875rem; font-weight: 700;", text(name.as_str())),
                        block(&format!("{SECONDARY} margin-left: 8px;"), text(when)),
                    ],
                ),
                block("font-size: 0.9375rem; overflow-wrap: anywhere;", text(m.text.as_str())),
            ],
        );
        rows.push(
            clickable_as(
                inner,
                &format!("{name}: {}", m.text),
                AccessibilityRole::ListItem,
                actions::msg_ref(app, &m.id, MsgAction::Jump),
                actions::on_message_action,
            )
            .with_id(ids::hit_row(i)),
        );
    }
    column("flex-grow: 1; min-height: 0px; min-width: 0px; overflow-y: auto;", rows).with_id(ids::SEARCH_RESULTS)
}
