//! The messages of the open conversation, the newest at the bottom. A run of one writer shares one name line, a new day has its line, and
//! a red line stands over the first message the person has not read. While the pointer is on a message its tools stand at its corner
//! (`tool_bar.rs`); the rest is behind "more", behind the other mouse button and, on a phone, behind a long press.
//!
//! Only the rows around what is seen are built (`list_window.rs`): one room over them and one under them stand for the others.

use azul::{
    css::EventFilter as Events,
    dom::{AccessibilityInfo, AccessibilityRole, TabIndex},
    prelude::*,
    str::String as AzString,
};
use azul_appkit::{
    l10n::{t, t_args, t_text, Arg},
    pieces::{clickable_as, selectable, text},
};
use azul_chat_core::{
    limits,
    log::Message,
    space::{Space, SpaceKind},
};
use azul_room_core::{
    entry::Attachment,
    posting::{RoomLine, WayOut},
};

use crate::{
    actions::{self, Action, MsgAction},
    ids,
    look::{self, button, button_with, div, face, icon, icon_button, tone_of, words},
    nav::{self, RowPlan, Run},
    pictures::{self, shown_size},
    ui::{self, ChatApp, NewKind},
    voice,
};

/// Where a message is drawn: in the list, or in the thread beside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pane {
    Main,
    Thread,
}

// ==== What stands where no conversation does ====

fn empty(name: &str, key: &str, below: Dom, id: AzString) -> Dom {
    let glyph = Dom::create_icon(AzString::from(name)).with_class("c-emptyic");
    div("c-empty", vec![glyph, words("c-emptyname", t(key)), below]).with_id(id)
}

/// The window while the device's key waits for the person: the keyring has not been asked yet.
pub(crate) fn locked(app: &RefAny) -> Dom {
    empty("lock", "azchat-locked", button(app, "azchat-unlock", "go", ids::UNLOCK, Action::Unlock), ids::LOCKED)
}

pub(crate) fn nothing_open(s: &ChatApp, app: &RefAny) -> Dom {
    let ways = div(
        "c-buttons",
        vec![
            button(app, "azchat-new-team", "go", ids::START_TEAM, Action::New(NewKind::Team)),
            button(app, "azchat-new-message", "", ids::START_MESSAGE, Action::New(NewKind::Message)),
            button(app, "azchat-join-by-link", "", ids::START_JOIN, Action::JoinByLink),
        ],
    );
    let mut parts = Vec::new();
    if s.phone {
        parts.push(div("c-head", crate::ui_head::drawer_button(s, app)));
    }
    parts.push(empty("forum", "azchat-none-open", ways, ids::EMPTY));
    parts.push(crate::ui_composer::notice(s));
    div("c-main", parts)
}

/// The bar over a message request: nothing can be sent until it is accepted.
pub(crate) fn request_bar(s: &ChatApp, app: &RefAny, space: &Space) -> Dom {
    div(
        "c-ask",
        vec![
            words("c-asktitle", t_args("azchat-request-from", &[("name", Arg::from(s.title_of(space)))])),
            div(
                "c-buttons",
                vec![
                    button(app, "azchat-request-accept", "go", ids::REQUEST_ACCEPT, Action::AcceptRequest),
                    button(app, "azchat-request-delete", "", ids::REQUEST_DELETE, Action::DeleteRequest),
                    button(app, "azchat-request-block", "stop", ids::REQUEST_BLOCK, Action::BlockRequest),
                ],
            ),
        ],
    )
    .with_id(ids::REQUEST_BAR)
}

/// Under a direct message with a blocked person, in the composer's place.
pub(crate) fn blocked_bar(s: &ChatApp, app: &RefAny, space: &Space) -> Dom {
    let mut inside = vec![words("c-asktitle", t("azchat-blocked"))];
    if let Some(person) = space.people.iter().find(|p| p.device != s.me) {
        let undo = button(app, "azchat-unblock", "", ids::UNBLOCK_NOW, Action::Unblock(person.device.clone()));
        inside.push(div("c-buttons", vec![undo]));
    }
    div("c-ask", inside).with_id(ids::BLOCKED_BAR)
}

/// What the conversation says over the message field, and the button that helps. None: nothing.
pub(crate) fn room_lines(s: &ChatApp, app: &RefAny) -> Option<Dom> {
    let lines = s.net.lines(s.current.as_deref()?);
    if lines.is_empty() {
        return None;
    }
    let line = |line: RoomLine| {
        let class = if line.way_out.is_some() { "c-warn c-grow" } else { "c-time c-grow" };
        let mut parts = vec![words(class, t_text(&line.text))];
        parts.extend(line.way_out.map(|way| button(app, way.key(), "", way_id(way), Action::TakeWay(way))));
        div("c-buttons", parts)
    };
    Some(div("c-foot", lines.into_iter().map(line).collect()).with_id(ids::ROOM_LINES))
}

fn way_id(way: WayOut) -> AzString {
    match way {
        WayOut::SendAgain => ids::SEND_AGAIN,
        WayOut::RegisterAgain => ids::REGISTER_AGAIN,
    }
}

// ==== The list ====

/// How tall a row that is not built may be, px: its lines at the width of the list, and what hangs on it.
pub(crate) fn guess_height(m: &Message, width: f32) -> f32 {
    let per_line = ((width - 100.0) / 7.4).max(12.0);
    let lines: f32 = m.text.split('\n').map(|l| (l.len() as f32 / per_line).ceil().max(1.0)).sum();
    let mut height = 4.0 + if m.text.is_empty() { 0.0 } else { lines * 20.6 };
    for file in &m.files {
        height += if file.ms > 0 {
            54.0
        } else if pictures::is_picture(&file.name) {
            f32::from(236_u16) + 10.0
        } else {
            64.0
        };
    }
    height + if m.reactions.is_empty() { 0.0 } else { 34.0 } + if m.call.is_some() { 60.0 } else { 0.0 } + 14.0
}

/// The rows from `from` to `to` (not with it) of the list.
fn rows(s: &ChatApp, app: &RefAny, messages: &[&Message], plans: &[RowPlan], from: usize, to: usize) -> Vec<Dom> {
    let today = nav::day_of(s.now_ms(), s.clock.offset(s.now_ms()));
    let mut out = Vec::with_capacity(to.saturating_sub(from) + 8);
    for (m, plan) in messages.iter().zip(plans).skip(from).take(to.saturating_sub(from)) {
        if let Some(day) = plan.day {
            let line = || div("c-dayline", Vec::new());
            out.push(div("c-day", vec![line(), words("c-dayname", ui::day_text(day, today)), line()]));
        }
        if plan.unread_line.is_some() {
            out.push(div("c-new", vec![div("c-newline", Vec::new()), words("c-newtag", t("azchat-new"))]).with_id(ids::UNREAD_LINE));
        }
        out.push(message(s, app, m, plan.head, Pane::Main, plan.index));
    }
    out
}

/// The rows from `from` to `to` as a document of their own, to be measured.
pub(crate) fn measured(s: &ChatApp, app: &RefAny, from: usize, to: usize) -> Dom {
    let messages: Vec<&Message> = s.current_log().map(|l| l.top_level(limits::MAX_LISTED)).unwrap_or_default();
    let plans = nav::plan_rows(&messages, &s.read_marker(), &s.me, s.clock.offsets());
    let mut inside: Vec<Dom> = (from == 0).then(|| beginning(s)).into_iter().collect();
    inside.extend(rows(s, app, &messages, &plans, from, to));
    let list = div("c-list", inside).with_css("padding: 0px; overflow-y: visible; flex-grow: 0;");
    div(if s.phone { "c-root p-root" } else { "c-root" }, vec![list]).with_css("height: auto;").with_component_css(look::sheet(s.dark))
}

/// The messages of the open conversation, with what stands over them.
pub(crate) fn list(s: &ChatApp, app: &RefAny) -> Dom {
    let messages: Vec<&Message> = s.current_log().map(|l| l.top_level(limits::MAX_LISTED)).unwrap_or_default();
    let plans = nav::plan_rows(&messages, &s.read_marker(), &s.me, s.clock.offsets());
    let gap = |height: f32| Dom::create_div().with_class("c-gap").with_css(format!("height: {height}px;"));
    let (first, end) = (s.win.first.min(messages.len()), s.win.end.min(messages.len()));
    // a conversation that does not fill the window stands at its foot: the room over it takes what is left
    let room = gap(s.win.top).with_id(ids::MESSAGES_START_ROOM);
    let mut children = vec![if first == 0 { room.with_class("fill") } else { room }, gap(0.0).with_id(ids::MESSAGES_START)];
    if first == 0 {
        children.push(beginning(s));
    }
    children.extend(rows(s, app, &messages, &plans, first, end));
    children.push(gap(0.0).with_id(ids::MESSAGES_BUILT_END));
    let below: f32 = messages[end..].iter().map(|m| guess_height(m, s.list_width())).sum();
    children.push(gap(below));
    children.push(gap(14.0).with_id(ids::MESSAGES_END));
    let list = div("c-list", children)
        .with_id(ids::MESSAGES)
        .with_accessibility_info(AccessibilityInfo::named(t("azchat-messages"), AccessibilityRole::List))
        .with_callback(Events::Hover(HoverEventFilter::Scroll), app.clone(), ui::on_list_scroll)
        .with_callback(Events::Hover(HoverEventFilter::ScrollEnd), app.clone(), ui::on_list_scroll);
    let mut parts = vec![list];
    let new = plans.iter().find_map(|p| p.unread_line);
    if let Some(count) = new.filter(|_| s.line_above) {
        parts.push(since(s, app, count));
    }
    if !s.at_end {
        let unread = s.current_space().and_then(|sp| s.current_log().map(|l| l.unread(&sp.read, &s.me).count)).unwrap_or(0);
        let words_of = if unread > 0 { t_args("azchat-new-messages", &[("count", Arg::from(unread))]) } else { t("azchat-latest") };
        let pill = clickable_as(
            div("c-latest", vec![icon("arrow_downward"), text(words_of)]).with_id(ids::LATEST),
            "azchat-latest",
            AccessibilityRole::PushButton,
            actions::action_ref(app, Action::Latest),
            actions::on_action,
        );
        parts.push(div("c-pillbar", vec![pill]).with_css("bottom: 10px;"));
    }
    parts.extend(crate::tool_bar::bar(s, app, false));
    div("c-talk", parts).with_callback(Events::Hover(HoverEventFilter::MouseLeave), app.clone(), crate::tool_bar::on_left)
}

/// Over the list when the first new message is above what is seen: it leads there, or reads everything.
fn since(s: &ChatApp, app: &RefAny, count: usize) -> Dom {
    let row = s.line_row().and_then(|row| s.current_log().and_then(|l| l.top_level(limits::MAX_LISTED).get(row).map(|m| m.ts)));
    let mut said = t_args("azchat-new-messages", &[("count", Arg::from(count))]);
    if let Some(ts) = row {
        said = format!("{said} · {}", ui::clock_text(ts, s.clock.offset(ts)));
    }
    let go = clickable_as(
        words("c-sincego c-grow", said).with_id(ids::SINCE),
        "azchat-to-new",
        AccessibilityRole::PushButton,
        actions::action_ref(app, Action::ToLine),
        actions::on_action,
    );
    let read = clickable_as(
        words("c-sincego", t("azchat-mark-read")).with_id(ids::SINCE_READ),
        "azchat-mark-read",
        AccessibilityRole::PushButton,
        actions::action_ref(app, Action::MarkRead),
        actions::on_action,
    );
    div("c-since", vec![go, read])
}

/// What stands over the first message of a conversation: what it is.
fn beginning(s: &ChatApp) -> Dom {
    let Some(space) = s.current_space() else { return Dom::create_div() };
    let title = s.title_of(space);
    let channel = space.kind == SpaceKind::Channel;
    let sign = if channel { "tag" } else { "alternate_email" };
    let mut parts = vec![div("c-startic", vec![icon(sign)]), words("c-startname", if channel { format!("#{title}") } else { title })];
    if !space.topic.is_empty() {
        parts.push(words("c-time", space.topic.as_str()).with_css("margin-left: 0px;"));
    }
    div("c-start", parts)
}

// ==== One message ====

/// The words a screen reader says for a message.
fn spoken(s: &ChatApp, m: &Message, name: &str) -> String {
    let time = ui::clock_text(m.ts, s.clock.offset(m.ts));
    let said = if m.deleted {
        t("azchat-deleted")
    } else if m.call.is_some() {
        t("azchat-call")
    } else if let Some(file) = m.files.iter().find(|f| f.ms > 0) {
        format!("{} {}", t("azchat-voice-message"), nav::length_text(u64::from(file.ms)))
    } else {
        m.text.clone()
    };
    format!("{name}, {time}: {said}")
}

/// One message of the list or of the thread: the face, the name and the time of the first of a run, the text, what hangs on it.
pub(crate) fn message(s: &ChatApp, app: &RefAny, m: &Message, head: bool, pane: Pane, index: usize) -> Dom {
    let name = s.shown_name(m);
    let thread = pane == Pane::Thread;
    let time = ui::clock_text(m.ts, s.clock.offset(m.ts));
    let mut said: Vec<Dom> = Vec::new();
    let quote = m.quote.as_ref().filter(|_| !m.deleted).map(|id| quoted(s, app, id, index));
    let quotes = quote.is_some();
    said.extend(quote);
    if head {
        let mut line = vec![text(name.as_str()).with_class("c-name").with_class(format!("c-ink{}", tone_of(&m.sender))), text(time.as_str()).with_class("c-time")];
        if s.is_unsent(&m.id) {
            line.push(words("c-time", t(s.unsent_word(&m.id))));
        }
        if s.current_log().is_some_and(|l| l.is_pinned(&m.id)) {
            line.push(icon("push_pin").with_css("font-size: 13px; margin-left: 6px;"));
        }
        said.push(div("c-who", line));
    }
    if m.deleted {
        said.push(words("c-text gone", t("azchat-deleted")));
    } else {
        if !m.text.is_empty() {
            said.push(body(s, app, m, !head && s.is_unsent(&m.id)));
        }
        for (i, file) in m.files.iter().enumerate() {
            said.push(attachment(s, app, m, file, i, index));
        }
        if m.call.is_some() {
            said.push(call_card(app, m, index));
        }
        let pills = pills(s, app, m, thread, index);
        if !pills.is_empty() {
            said.push(div("c-pills", pills));
        }
        if !thread {
            let answers = s.current_log().map_or(0, |l| l.reply_count(&m.id));
            if answers > 0 {
                said.push(thread_link(s, app, m, answers, index));
            }
        }
    }
    let gutter = if head {
        let face = face(s.pictures.face(&m.sender), &name, &m.sender, 40);
        div("c-gut", vec![if quotes { face.with_css("margin-top: 22px;") } else { face }])
    } else {
        div("c-gut", Vec::new())
    };
    let mut class = String::from("c-msg");
    if head {
        class.push_str(" head");
    }
    if s.hit.as_deref() == Some(m.id.as_str()) {
        class.push_str(" hit");
    } else if m.mentions.contains(&s.me) && !m.deleted {
        class.push_str(" me");
    }
    let live = !m.deleted && s.current_space().is_some_and(|sp| sp.state == azul_chat_core::space::SpaceState::Active);
    let id = if thread { ids::thread_row(index) } else { ids::message_row(index) };
    let mut row = div(&class, vec![gutter, div("c-said", said)]).with_id(id).with_accessibility_info(AccessibilityInfo::named(spoken(s, m, &name), AccessibilityRole::ListItem));
    if live {
        let last = || s.current_log().and_then(|l| l.latest()).is_some_and(|last| last.id == m.id);
        let lit = !thread && s.lit.as_deref().map_or_else(last, |lit| lit == m.id);
        let more = actions::msg_ref(app, &m.id, MsgAction::More);
        row = row
            // the list is one stop of the Tab key: the message the keys are on (`actions::on_row_key`), the last one at first
            .with_tab_index(if lit { TabIndex::Auto } else { TabIndex::NoKeyboardFocus })
            .with_callback(Events::Focus(FocusEventFilter::VirtualKeyDown), more.clone(), actions::on_row_key)
            .with_callback(Events::Hover(HoverEventFilter::RightMouseUp), more.clone(), actions::on_message_action)
            .with_callback(Events::Hover(HoverEventFilter::LongPress), more, actions::on_message_action);
    }
    if live && !s.phone {
        let here = actions::msg_ref(app, &m.id, if thread { MsgAction::HoverInThread } else { MsgAction::Hover });
        row = row.with_callback(Events::Hover(HoverEventFilter::MouseEnter), here, crate::tool_bar::on_row_entered);
    }
    row
}

/// The line over an answer: whom and what it answers. A click goes there.
fn quoted(s: &ChatApp, app: &RefAny, id: &str, index: usize) -> Dom {
    let bend = div("c-bend", Vec::new());
    let Some(m) = s.current_log().and_then(|l| l.get(id).filter(|m| l.shows(m))) else {
        return div("c-quote", vec![bend, words("c-cut", t("azchat-quote-gone"))]);
    };
    let name = s.shown_name(m);
    let line = div(
        "c-quote",
        vec![
            bend,
            div("c-facebox", vec![face(s.pictures.face(&m.sender), &name, &m.sender, 16)]),
            words(&format!("c-quotename c-ink{}", tone_of(&m.sender)), name.as_str()),
            words("c-cut", brief(m)),
        ],
    )
    .with_id(ids::quote(index));
    clickable_as(line, &name, AccessibilityRole::Link, actions::msg_ref(app, &m.id, MsgAction::Jump), actions::on_message_action)
}

/// A message in one line.
pub(crate) fn brief(m: &Message) -> String {
    if m.deleted {
        return t("azchat-deleted");
    }
    if !m.text.is_empty() {
        return m.text.split_whitespace().take(40).collect::<Vec<_>>().join(" ");
    }
    match m.files.first() {
        Some(file) if file.ms > 0 => t("azchat-voice-message"),
        Some(file) => file.name.clone(),
        None => t("azchat-call"),
    }
}

/// What a link of a text carries.
struct WebLink {
    app: RefAny,
    address: String,
}

extern "C" fn on_link(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, address)) = data.downcast_ref::<WebLink>().map(|link| (link.app.clone(), link.address.clone())) else {
        return Update::DoNothing;
    };
    let Err(why) = azul_appkit::files::open_link(&address) else {
        return Update::DoNothing;
    };
    if let Some(mut s) = app.downcast_mut::<ChatApp>() {
        s.notice = why;
    }
    Update::RefreshDom
}

/// The text of a message: the mentions lit, the signs drawn, the web addresses to click.
fn body(s: &ChatApp, app: &RefAny, m: &Message, waits: bool) -> Dom {
    let people = s.current_space().map(|sp| sp.people.as_slice()).unwrap_or_default();
    let runs = nav::runs(&m.text, people);
    let marked = |i: Option<usize>| i.and_then(|i| runs.get(i)).is_some_and(|run| !matches!(run, Run::Text(_)));
    let mut parts: Vec<Dom> = runs
        .iter()
        .enumerate()
        .map(|(i, run)| match *run {
            Run::Text(t) => text(nav::with_firm_edges(t, marked(i.checked_sub(1)), marked(Some(i + 1)))),
            Run::At(name) => text(name).with_class("c-at"),
            Run::Mood(i) => sign(&nav::MOODS[i]),
            Run::Link(link) => clickable_as(
                text(link).with_css("color: inherit; text-decoration: underline; cursor: pointer;"),
                link,
                AccessibilityRole::Link,
                RefAny::new(WebLink { app: app.clone(), address: link.to_string() }),
                on_link,
            ),
        })
        .collect();
    if m.edited.is_some() {
        parts.push(text(t("azchat-edited")).with_class("c-note"));
    }
    if waits {
        parts.push(text(t(s.unsent_word(&m.id))).with_class("c-note"));
    }
    // spaces and tabs that say something (a table, a piece of code) stay as they are written
    let kept = m.text.contains("  ") || m.text.contains('\t') || m.text.contains("\n ");
    selectable(div(if kept { "c-text kept" } else { "c-text" }, parts))
}

/// A mood sign, drawn.
pub(crate) fn sign(mood: &nav::Mood) -> Dom {
    Dom::create_icon(AzString::from(mood.icon)).with_class("c-mood").with_css(format!("color: {};", mood.color))
}

fn pills(s: &ChatApp, app: &RefAny, m: &Message, thread: bool, index: usize) -> Vec<Dom> {
    let shown = |who: &std::collections::BTreeSet<String>| who.iter().filter(|d| !s.index.is_blocked(d)).count();
    m.reactions
        .iter()
        .map(|(name, who)| (name, who, shown(who)))
        .filter(|(_, _, count)| *count > 0)
        .enumerate()
        .map(|(i, (name, who, count))| {
            let mood = nav::reaction_look(name);
            let said = t_args("azchat-reaction-chip", &[("reaction", Arg::from(t(mood.words))), ("count", Arg::from(count))]);
            let names: Vec<String> = who.iter().filter(|d| !s.index.is_blocked(d)).take(8).filter_map(|d| s.name_of(d)).collect();
            let pill = div(
                if who.contains(&s.me) { "c-pill mine" } else { "c-pill" },
                vec![
                    Dom::create_icon(AzString::from(mood.icon)).with_class("c-pillic").with_css(format!("color: {};", mood.color)),
                    text(count.to_string()),
                ],
            )
            .with_id(ids::reaction_chip(thread, index, i));
            let pill = clickable_as(
                pill,
                &said,
                AccessibilityRole::PushButton,
                actions::msg_ref(app, &m.id, MsgAction::React(name.clone())),
                actions::on_message_action,
            );
            look::tipped(pill, names.join(", "))
        })
        .collect()
}

fn thread_link(s: &ChatApp, app: &RefAny, m: &Message, count: usize, index: usize) -> Dom {
    let said = t_args("azchat-replies", &[("count", Arg::from(count))]);
    let answers: Vec<&Message> = s.current_log().map(|l| l.thread(&m.id)).unwrap_or_default();
    let mut seen: Vec<&str> = Vec::new();
    let mut parts: Vec<Dom> = Vec::new();
    for a in answers.iter().rev() {
        if seen.len() < 3 && !seen.contains(&a.sender.as_str()) {
            seen.push(&a.sender);
            parts.push(div("c-facebox", vec![face(s.pictures.face(&a.sender), &s.shown_name(a), &a.sender, 22)]));
        }
    }
    parts.push(words("c-threadcount", said.as_str()));
    if let Some(last) = answers.last() {
        parts.push(words("c-threadlast", ui::clock_text(last.ts, s.clock.offset(last.ts))));
    }
    clickable_as(
        div("c-threadlink", parts).with_id(ids::thread_link(index)),
        &said,
        AccessibilityRole::Link,
        actions::msg_ref(app, &m.id, MsgAction::Thread),
        actions::on_message_action,
    )
}

// ==== What a message carries ====

fn attachment(s: &ChatApp, app: &RefAny, m: &Message, file: &Attachment, i: usize, index: usize) -> Dom {
    if file.ms > 0 {
        return voice_pill(s, app, m, file, i, index);
    }
    let open = actions::msg_ref(app, &m.id, MsgAction::OpenFile(i));
    let name = t_args("azchat-file-save", &[("name", Arg::from(file.name.clone()))]);
    if let Some(shown) = s.pictures.file(&m.id, i) {
        // a phone, or a narrow pane: the picture is no wider than there is room
        let (w, h) = shown_size(shown.size, ((s.list_width() - 100.0).max(80.0) as u32, pictures::BOX.1));
        let picture = shown.image.as_ref().map_or_else(|| div("c-wait", Vec::new()), |image| Dom::create_image(image.clone()));
        let picture = picture.with_class("c-pic").with_css(format!("width: {w}px; height: {h}px;")).with_id(ids::file(index));
        return clickable_as(picture, &name, AccessibilityRole::PushButton, open, actions::on_message_action);
    }
    let size = if file.size > 0 { nav::size_text(file.size) } else { String::new() };
    let card = div(
        "c-card",
        vec![
            icon("description"),
            div("c-said", vec![words("c-cardname", file.name.as_str()), words("c-cardinfo", size)]).with_css("flex-grow: 0; margin-right: 18px;"),
            icon("download").with_css("font-size: 20px; margin-right: 0px;"),
        ],
    )
    .with_id(ids::file(index));
    clickable_as(card, &name, AccessibilityRole::PushButton, open, actions::on_message_action)
}

/// A voice message: the button, the picture of its loudness with what has played, its length.
fn voice_pill(s: &ChatApp, app: &RefAny, m: &Message, file: &Attachment, i: usize, index: usize) -> Dom {
    let at = s.voice.place_of(&m.id, i);
    let length = u64::from(file.ms);
    // as many bars as there is room for beside the button and the length
    let room = ((s.list_width() - 230.0) / 5.0).clamp(8.0, voice::BARS as f32) as usize;
    let bars = voice::bars(&file.wave, 28.0, room);
    let past = at.map_or(bars.len(), |ms| (ms * bars.len() as u64 / length.max(1)) as usize);
    let key = if at.is_some() { "azchat-voice-stop" } else { "azchat-voice-play" };
    let play = clickable_as(
        div("c-play", vec![icon(if at.is_some() { "pause" } else { "play_arrow" })]).with_id(ids::play(index)),
        key,
        AccessibilityRole::PushButton,
        actions::msg_ref(app, &m.id, MsgAction::Play(i)),
        actions::on_message_action,
    );
    let wave = bars
        .iter()
        .enumerate()
        .map(|(n, h)| div(if n < past { "c-peak past" } else { "c-peak" }, Vec::new()).with_css(format!("height: {h:.0}px;")))
        .collect();
    let left = at.map_or(length, |ms| length.saturating_sub(ms));
    div("c-voice", vec![play, div("c-wave", wave), words("c-long", nav::length_text(left))])
}

fn call_card(app: &RefAny, m: &Message, index: usize) -> Dom {
    div(
        "c-call",
        vec![
            icon("call"),
            words("", t("azchat-call")).with_css("font-weight: 600; margin-right: 18px;"),
            button_with(
                "azchat-join-call",
                "join low",
                ids::call_join(index),
                actions::msg_ref(app, &m.id, MsgAction::OpenCall),
                actions::on_message_action,
            ),
        ],
    )
}

/// The button that closes a pane.
pub(crate) fn close(app: &RefAny, id: AzString, action: Action) -> Dom {
    icon_button(app, "close", "azchat-close", "", id, action)
}
