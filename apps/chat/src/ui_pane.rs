//! The pane at the right: the people of the conversation, the ones who are here first; what a search found; the pinned messages. A thread
//! takes its place (`ui_thread`). On a phone the people come over the messages and a search has a page of its own.

use azul::{dom::AccessibilityRole, prelude::*};
use azul_appkit::{
    l10n::{t, t_args, t_text, Arg},
    pieces::clickable_as,
};
use azul_chat_core::{log::Message, space::Person};

use crate::{
    actions::{self, Action, MsgAction},
    ids,
    look::{div, face, face_with_dot, icon, icon_button, words},
    nav,
    over::MenuOf,
    ui::{self, ChatApp, Side},
    ui_head,
    ui_messages::{brief, close},
    ui_thread,
};

/// The most people the pane lists.
const MAX_PEOPLE: usize = 400;
/// The most devices listed one by one that are not accepted: anybody with the link can add more.
const MAX_NOT_ACCEPTED: usize = 5;
/// The most people that are asked for one by one whether they are here before the pane says the rest as a number.
const MAX_HITS: usize = 60;

/// What stands beside the messages on a desktop: the thread, a search, the pinned messages, or the people.
pub(crate) fn beside(s: &ChatApp, app: &RefAny) -> Option<Dom> {
    if !s.query.trim().is_empty() {
        return Some(div("c-pane wide", vec![found(s, app)]));
    }
    if let Some(thread) = ui_thread::pane(s, app) {
        return Some(thread);
    }
    s.shows_people().then(|| div("c-pane", people_or_pins_inside(s, app)))
}

/// The people (or the pinned messages) as a phone's drawer shows them.
pub(crate) fn people_or_pins(s: &ChatApp, app: &RefAny) -> Dom {
    div("c-pane", people_or_pins_inside(s, app)).with_css("width: 100%;")
}

fn people_or_pins_inside(s: &ChatApp, app: &RefAny) -> Vec<Dom> {
    match s.side {
        Side::Pins => vec![pane_head(app, "azchat-pins"), pins(s, app)],
        Side::People => vec![people(s, app)],
    }
}

fn pane_head(app: &RefAny, key: &str) -> Dom {
    div("c-panehead", vec![words("c-grow", t(key)), close(app, ids::SIDE_CLOSE, Action::CloseSide)])
}

// ==== The people ====

fn people(s: &ChatApp, app: &RefAny) -> Dom {
    let Some(space) = s.current_space() else { return Dom::create_div() };
    let mut sorted: Vec<&Person> = space.people.iter().take(MAX_PEOPLE).collect();
    sorted.sort_by_key(|p| s.name_of(&p.device).unwrap_or_default().to_lowercase());
    let (here, away): (Vec<&Person>, Vec<&Person>) = sorted.into_iter().partition(|p| s.is_here(&p.device));
    let mut rows = Vec::new();
    if s.phone {
        rows.push(tool_rows(s, app));
    }
    let mut index = 0;
    for (key, group, on) in [("azchat-here", here, true), ("azchat-away", away, false)] {
        if group.is_empty() {
            continue;
        }
        rows.push(words("c-group", format!("{} — {}", t(key), group.len())));
        for p in group {
            rows.push(person(s, app, p, on, index));
            index += 1;
        }
    }
    if space.people.len() > MAX_PEOPLE {
        rows.push(words("c-group", t_args("azchat-people-more", &[("count", Arg::from(space.people.len() - MAX_PEOPLE))])));
    }
    rows.extend(not_accepted(s, &space.id));
    div("c-panelist", rows).with_id(ids::PEOPLE)
}

/// The devices conversation `room` lists as members and this app does not accept, each with its reason.
fn not_accepted(s: &ChatApp, room: &str) -> Option<Dom> {
    let devices = s.net.not_accepted(room);
    if devices.is_empty() {
        return None;
    }
    let mut rows = vec![words("c-group", format!("{} — {}", t("azmeet-not-accepted"), devices.len()))];
    for refusal in devices.iter().take(MAX_NOT_ACCEPTED) {
        let name = if refusal.name.is_empty() { t("azchat-someone") } else { refusal.name.clone() };
        rows.push(words("c-person away", format!("{name}: {}", t_text(&refusal.why.text()))));
    }
    Some(div("", rows).with_id(ids::NOT_ACCEPTED))
}

/// What a desktop's header holds and a phone's has no room for.
fn tool_rows(s: &ChatApp, app: &RefAny) -> Dom {
    let muted = s.current_space().is_some_and(|sp| sp.muted);
    div(
        "",
        vec![
            crate::ui_over::entry(app, "videocam", "azchat-call-video", "", Action::Call(true)),
            crate::ui_over::entry(app, "push_pin", "azchat-pins", "", Action::TogglePins),
            if muted {
                crate::ui_over::entry(app, "notifications_off", "azchat-unmute", "", Action::ToggleMute)
            } else {
                crate::ui_over::entry(app, "notifications", "azchat-mute", "", Action::ToggleMute)
            },
            crate::ui_over::entry(app, "person_add", "azchat-invite", "", Action::ShowMembers),
        ],
    )
}

fn person(s: &ChatApp, app: &RefAny, p: &Person, here: bool, index: usize) -> Dom {
    let name = s.name_of(&p.device).unwrap_or_else(|| t("azchat-someone"));
    let picture = face_with_dot(face(s.pictures.face(&p.device), &name, &p.device, 32), here, true);
    let mut parts = vec![picture, words(&format!("c-personname c-grow c-cut c-ink{}", crate::look::tone_of(&p.device)), name.as_str())];
    if s.index.is_blocked(&p.device) {
        parts.push(icon("block").with_css("font-size: 16px;"));
    }
    let row = div(if here { "c-person" } else { "c-person away" }, parts).with_id(ids::member_row(index));
    let row = clickable_as(
        row,
        &name,
        AccessibilityRole::ListItem,
        actions::action_ref(app, Action::Menu(MenuOf::Person(p.device.clone()))),
        actions::on_action,
    );
    row
}

// ==== Messages in the pane ====

/// A message as the pane lists it: a click shows it in its place.
fn hit(s: &ChatApp, app: &RefAny, m: &Message, index: usize) -> Dom {
    let name = s.shown_name(m);
    let offset = s.clock.offset(m.ts);
    let today = nav::day_of(s.now_ms(), s.clock.offset(s.now_ms()));
    let when = format!("{}, {}", ui::day_text(nav::day_of(m.ts, offset), today), ui::clock_text(m.ts, offset));
    let said = div(
        "c-said",
        vec![
            div(
                "c-who",
                vec![words(&format!("c-name c-ink{}", crate::look::tone_of(&m.sender)), name.as_str()), words("c-time", when)],
            ),
            words("c-text", brief(m)),
        ],
    );
    let row = div("c-hit", vec![div("c-facebox", vec![face(s.pictures.face(&m.sender), &name, &m.sender, 32)]), said]).with_id(ids::hit_row(index));
    clickable_as(row, &format!("{name}: {}", brief(m)), AccessibilityRole::ListItem, actions::msg_ref(app, &m.id, MsgAction::Jump), actions::on_message_action)
}

fn pins(s: &ChatApp, app: &RefAny) -> Dom {
    let pinned: Vec<&Message> = s.current_log().map(azul_chat_core::log::Log::pinned).unwrap_or_default();
    if pinned.is_empty() {
        return none("push_pin", "azchat-pins-none").with_id(ids::PINS);
    }
    div("c-panelist flush", pinned.iter().enumerate().map(|(i, m)| hit(s, app, m, i)).collect()).with_id(ids::PINS)
}

fn none(glyph: &str, key: &str) -> Dom {
    let glyph = Dom::create_icon(azul::str::String::from(glyph)).with_class("c-emptyic");
    div("c-empty", vec![glyph, words("", t(key))])
}

/// What the search found in the open conversation, the newest first.
fn found(s: &ChatApp, app: &RefAny) -> Dom {
    let hits: Vec<&Message> = s.current_log().map(|l| l.search(s.query.trim())).unwrap_or_default();
    let mut head = vec![words("c-grow", t_args("azchat-search-count", &[("count", Arg::from(hits.len()))]))];
    // (a phone's search has its close in the field over this line)
    if !s.phone {
        head.push(close(app, ids::SEARCH_CLOSE, Action::CloseSearch));
    }
    let head = div("c-panehead", head);
    let list = if hits.is_empty() {
        none("search", "azchat-search-none")
    } else {
        div("c-panelist flush", hits.iter().take(MAX_HITS).enumerate().map(|(i, m)| hit(s, app, m, i)).collect())
    };
    div("c-side", vec![head, list]).with_css("flex-grow: 1; width: 100%;").with_id(ids::SEARCH_RESULTS)
}

/// A phone's search: the field at the top, what it finds under it.
pub(crate) fn search_page(s: &ChatApp, app: &RefAny) -> Option<Dom> {
    if !s.search_open {
        return None;
    }
    let field = ui_head::search(s, app).with_css("flex-grow: 1; height: 38px; margin: 0px 8px 0px 0px;");
    let head = div("c-head", vec![icon_button(app, "arrow_back", "azchat-back", "", ids::SEARCH_CLOSE, Action::CloseSearch), field]);
    let below = if s.query.trim().is_empty() { none("search", "azchat-search-placeholder") } else { found(s, app) };
    Some(div("p-page", [vec![head, below], crate::ui_composer::notice_words(s).into_iter().collect()].concat()))
}
