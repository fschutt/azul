//! What lies over the window (`over.rs`): the menus, the signs, the jump field, the questions. A menu stands beside what was clicked; on a
//! phone it is a sheet at the foot. A click beside it puts it away.

use azul::{
    callbacks::{TextInputOnTextInputCallbackType, TextInputOnVirtualKeyDownCallbackType},
    dom::{AccessibilityRole, VirtualKeyCode},
    prelude::*,
    widgets::{OnTextInputReturn, TextInputState, TextInputValid},
};
use azul_appkit::{
    l10n::t,
    pieces::clickable_as,
};
use azul_chat_core::space::{SpaceKind, SpaceState};

use crate::{
    actions::{self, Action, MsgAction},
    field, ids,
    look::{button, button_with, count, div, face, icon, words},
    nav::{self, MOODS},
    over::{placed, At, MenuOf, Over, EDGE},
    ui::{self, ChatApp, Facts, NewKind},
    ui_messages::{brief, sign},
};

/// How wide a menu is, and how tall one of its rows (px): what its place is reckoned with.
const MENU: (f32, f32) = (232.0, 34.0);
/// The signs stand six in a row, 38 px each.
const SIGNS: (f32, f32) = (244.0, 38.0);
/// The rows of the jump field.
const JUMP_ROWS: usize = 9;

/// A row of a menu.
struct Item {
    icon: &'static str,
    key: &'static str,
    danger: bool,
    act: Act,
}

enum Act {
    Window(Action),
    Message(String, MsgAction),
}

fn item(icon: &'static str, key: &'static str, action: Action) -> Item {
    Item { icon, key, danger: false, act: Act::Window(action) }
}

fn danger(icon: &'static str, key: &'static str, action: Action) -> Item {
    Item { danger: true, ..item(icon, key, action) }
}

/// A row that runs `action`: of a menu, or of a pane.
pub(crate) fn entry(app: &RefAny, glyph: &str, key: &str, class: &str, action: Action) -> Dom {
    let row = div(&format!("c-item {class}"), vec![icon(glyph), words("c-grow", t(key))]).with_id(ids::item(key));
    clickable_as(row, key, AccessibilityRole::MenuItem, actions::action_ref(app, action), actions::on_action)
}

fn row(app: &RefAny, item: Item) -> Dom {
    let class = if item.danger { "red" } else { "" };
    match item.act {
        Act::Window(action) => entry(app, item.icon, item.key, class, action),
        Act::Message(id, action) => {
            let row = div(&format!("c-item {class}"), vec![icon(item.icon), words("c-grow", t(item.key))]).with_id(ids::item(item.key));
            clickable_as(row, item.key, AccessibilityRole::MenuItem, actions::msg_ref(app, &id, action), actions::on_message_action)
        }
    }
}

/// The rows of a menu, in groups.
fn items(s: &ChatApp, of: &MenuOf) -> Vec<Vec<Item>> {
    match of {
        MenuOf::Add => vec![vec![
            item("group", "azchat-new-team", Action::New(NewKind::Team)),
            item("link", "azchat-join-by-link", Action::JoinByLink),
            item("chat_bubble", "azchat-new-message", Action::New(NewKind::Message)),
        ]],
        MenuOf::Team => {
            let home = s.team.clone().unwrap_or_default();
            vec![
                vec![
                    item("person_add", "azchat-invite", Action::ShowMembers),
                    item("tag", "azchat-new-channel", Action::New(NewKind::Channel)),
                    item("volume_up", "azchat-new-voice", Action::New(NewKind::Voice)),
                ],
                vec![item("done_all", "azchat-mark-read", Action::ReadTeam)],
                vec![danger("logout", "azchat-leave-team", Action::Leave(home))],
            ]
        }
        MenuOf::Row(id) => row_items(s, id),
        MenuOf::Voice(room) => vec![
            vec![item("call", "azchat-join-call", Action::JoinVoice(room.clone()))],
            vec![danger("delete", "azchat-remove-channel", Action::RemoveChannel(room.clone()))],
        ],
        MenuOf::Me => {
            let mut rows =
                vec![item("settings", "azchat-settings", Action::Settings), item("cloud_sync", "azchat-storage-title", Action::OpenStorage)];
            // (a phone has no keys to name)
            if !s.phone {
                rows.push(item("keyboard", "azchat-help", Action::Shortcuts));
            }
            vec![rows]
        }
        MenuOf::Person(device) => {
            if *device == s.me {
                return vec![vec![item("settings", "azchat-settings", Action::Settings)]];
            }
            let block = if s.index.is_blocked(device) {
                item("block", "azchat-unblock", Action::Unblock(device.clone()))
            } else {
                danger("block", "azchat-block", Action::Block(device.clone()))
            };
            vec![vec![item("chat_bubble", "azchat-write-to", Action::WriteTo(device.clone()))], vec![block]]
        }
        MenuOf::Message(id) => message_items(s, id),
    }
}

fn row_items(s: &ChatApp, id: &str) -> Vec<Vec<Item>> {
    let Some(sp) = s.index.find(id) else { return Vec::new() };
    if sp.state == SpaceState::Request {
        return vec![vec![item("chat_bubble", "azchat-open", Action::Open(id.to_string()))]];
    }
    let mut groups = vec![vec![
        item("done_all", "azchat-mark-read", Action::ReadRow(id.to_string())),
        if sp.pinned {
            item("push_pin", "azchat-unpin-row", Action::PinRow(id.to_string()))
        } else {
            item("push_pin", "azchat-pin-row", Action::PinRow(id.to_string()))
        },
        if sp.muted {
            item("notifications", "azchat-unmute", Action::MuteRow(id.to_string()))
        } else {
            item("notifications_off", "azchat-mute", Action::MuteRow(id.to_string()))
        },
    ]];
    let of_team = !sp.team.is_empty() && s.index.team(&sp.team).is_some();
    if !of_team {
        groups.insert(0, vec![item("person_add", "azchat-invite", Action::InviteTo(id.to_string()))]);
    }
    if of_team && sp.id != sp.team {
        groups.push(vec![danger("delete", "azchat-remove-channel", Action::RemoveChannel(id.to_string()))]);
    } else if !of_team {
        groups.push(vec![danger("logout", "azchat-leave", Action::Leave(id.to_string()))]);
    }
    groups
}

fn message_items(s: &ChatApp, id: &str) -> Vec<Vec<Item>> {
    let Some(log) = s.current_log() else { return Vec::new() };
    let Some(m) = log.get(id) else { return Vec::new() };
    let of = |icon: &'static str, key: &'static str, action: MsgAction| Item { icon, key, danger: false, act: Act::Message(id.to_string(), action) };
    let mine = m.sender == s.me;
    let mut first = vec![of("add_reaction", "azchat-tool-react", MsgAction::ReactionPicker)];
    // an answer of a thread is answered in its thread
    if m.reply_to.is_none() {
        first.push(of("reply", "azchat-tool-quote", MsgAction::Quote));
    }
    first.push(of("forum", "azchat-tool-reply", MsgAction::Thread));
    let mut second = Vec::new();
    if !m.text.is_empty() {
        second.push(of("content_copy", "azchat-tool-copy", MsgAction::Copy));
    }
    second.push(if log.is_pinned(id) { of("push_pin", "azchat-tool-unpin", MsgAction::Pin) } else { of("push_pin", "azchat-tool-pin", MsgAction::Pin) });
    if mine && m.call.is_none() && !m.text.is_empty() {
        second.push(of("edit", "azchat-tool-edit", MsgAction::Edit));
    }
    let last = if mine {
        of("delete", "azchat-tool-delete", MsgAction::AskDelete)
    } else {
        of("flag", "azchat-tool-report", MsgAction::Report)
    };
    vec![first, second, vec![Item { danger: true, ..last }]]
}

/// What a click beside the thing puts away.
fn catcher(app: &RefAny, dim: bool) -> Dom {
    let dom = div(if dim { "c-over dim" } else { "c-over" }, Vec::new());
    clickable_as(dom, "azchat-close", AccessibilityRole::PushButton, actions::action_ref(app, Action::CloseOver), actions::on_action)
}

/// `inside` in a box beside `at`, or in a phone's sheet.
fn box_at(s: &ChatApp, inside: Vec<Dom>, at: At, width: f32, height: f32) -> Dom {
    if s.phone {
        let mut all = vec![div("p-grip", Vec::new())];
        all.extend(inside);
        return div("p-sheet", all);
    }
    let (x, y) = placed(at, width, height, s.window);
    // (`height` is reckoned at the ordinary text size: with a larger one the box is taller. One that has no room below stands on the
    // window's lower edge and grows upwards; what is taller than its room scrolls)
    let lower = y + height + EDGE >= s.window.1;
    let (stands, room) = if lower { (format!("bottom: {EDGE:.0}px"), s.window.1 - 2.0 * EDGE) } else { (format!("top: {y:.0}px"), s.window.1 - y - EDGE) };
    div("c-box", inside).with_css(format!(
        "left: {x:.0}px; {stands}; width: {width}px; max-height: {room:.0}px; overflow-y: auto; scrollbar-width: thin; box-sizing: border-box;"
    ))
}

/// What lies over the window now, over the shade that catches the click beside it.
pub(crate) fn over(s: &ChatApp, app: &RefAny, facts: &Facts) -> Vec<Dom> {
    match &s.over {
        Over::Nothing => Vec::new(),
        Over::Menu { of, at } => {
            let groups = items(s, of);
            let rows: usize = groups.iter().map(Vec::len).sum();
            let height = rows as f32 * MENU.1 + groups.len() as f32 * 11.0 + 4.0;
            let mut inside = Vec::new();
            if let (true, MenuOf::Message(id)) = (s.phone, of) {
                inside.push(quick_signs(app, id));
            }
            for (i, group) in groups.into_iter().enumerate() {
                if i > 0 {
                    inside.push(div("c-itemline", Vec::new()));
                }
                inside.extend(group.into_iter().map(|item| row(app, item)));
            }
            vec![catcher(app, s.phone), box_at(s, inside, *at, MENU.0, height).with_id(ids::MENU)]
        }
        Over::React { message, at } => {
            let picks = signs(|i, name| {
                (actions::msg_ref(app, message, MsgAction::React(name.to_string())), actions::on_message_action, ids::picker_reaction(i))
            });
            vec![catcher(app, s.phone), box_at(s, vec![picks], *at, SIGNS.0, signs_height()).with_id(ids::SIGNS)]
        }
        Over::Signs { at, .. } => {
            let picks = signs(|i, _| (actions::action_ref(app, Action::PutSign(i)), actions::on_action, ids::picker_reaction(i)));
            // over the button, not over the field: the field is what the sign goes into
            let above = At { x: at.x - SIGNS.0 / 2.0, y: at.y - signs_height() - 46.0 };
            vec![catcher(app, s.phone), box_at(s, vec![picks], above, SIGNS.0, signs_height()).with_id(ids::SIGNS)]
        }
        Over::Jump { query, row } => vec![catcher(app, true), jump(s, app, facts, query, *row)],
        Over::Delete(id) => {
            let said = s.current_log().and_then(|l| l.get(id)).map(brief).unwrap_or_default();
            let yes = button_with("azchat-delete", "stop", ids::DELETE_NOW, actions::msg_ref(app, id, MsgAction::Delete), actions::on_message_action);
            vec![catcher(app, true), question(s, app, "azchat-delete-ask", &said, ids::DELETE_KEEP, yes).with_id(ids::DELETE_CONFIRM)]
        }
        Over::Leave(id) => {
            let name = match (s.index.team(id), s.index.find(id)) {
                (Some(team), _) => team.name.clone(),
                (None, Some(sp)) => s.title_of(sp),
                (None, None) => String::new(),
            };
            let ask = if s.index.team(id).is_some() { "azchat-leave-team" } else { "azchat-leave" };
            let yes = button(app, ask, "stop", ids::LEAVE_NOW, Action::LeaveNow);
            vec![catcher(app, true), question(s, app, "azchat-leave-ask", &name, ids::LEAVE_KEEP, yes).with_id(ids::DIALOG)]
        }
        Over::RemoveChannel(room) => {
            let voice = s.current_team().and_then(|team| team.voice.iter().find(|v| v.id == *room)).map(|v| v.name.clone());
            let name = voice.or_else(|| s.index.find(room).map(|sp| s.title_of(sp))).unwrap_or_default();
            let yes = button(app, "azchat-remove-channel", "stop", ids::REMOVE_NOW, Action::RemoveChannelNow);
            vec![catcher(app, true), question(s, app, "azchat-remove-channel-ask", &name, ids::REMOVE_KEEP, yes).with_id(ids::DIALOG)]
        }
    }
}

fn signs_height() -> f32 {
    MOODS.len().div_ceil(6) as f32 * SIGNS.1 + 14.0
}

type Pick = (RefAny, azul::callbacks::CallbackType, azul::str::String);

fn signs(pick: impl Fn(usize, &str) -> Pick) -> Dom {
    let all = MOODS
        .iter()
        .enumerate()
        .map(|(i, mood)| {
            let (data, callback, id) = pick(i, mood.name);
            clickable_as(div("c-moodpick", vec![sign(mood)]).with_id(id), mood.words, AccessibilityRole::PushButton, data, callback)
        })
        .collect();
    div("c-moods", all)
}

/// The first signs in one row over a message's sheet on a phone.
fn quick_signs(app: &RefAny, id: &str) -> Dom {
    let all = MOODS
        .iter()
        .take(6)
        .enumerate()
        .map(|(i, mood)| {
            let data = actions::msg_ref(app, id, MsgAction::React(mood.name.to_string()));
            clickable_as(div("c-moodpick", vec![sign(mood)]).with_id(ids::picker_reaction(i)), mood.words, AccessibilityRole::PushButton, data, actions::on_message_action)
                .with_css("width: 48px; height: 48px;")
        })
        .collect();
    div("c-moods", all).with_css("justify-content: space-between; margin: 0px 6px 8px 6px;")
}

/// A box in the middle of the window, `width` wide where there is room.
pub(crate) fn dialog_box(s: &ChatApp, width: f32, top: f32, inside: Vec<Dom>) -> Dom {
    let width = width.min(s.window.0 - 24.0);
    let left = ((s.window.0 - width) / 2.0).max(12.0);
    let tall = (s.window.1 - top - 24.0).max(120.0);
    div("c-dialog", inside).with_css(format!("left: {left:.0}px; top: {top:.0}px; width: {width:.0}px; max-height: {tall:.0}px; box-sizing: border-box;"))
}

fn question(s: &ChatApp, app: &RefAny, key: &str, about: &str, keep: azul::str::String, yes: Dom) -> Dom {
    let mut body = Vec::new();
    if !about.is_empty() {
        body.push(words("c-text", about).with_css("max-height: 120px; overflow: hidden;"));
    }
    body.push(div("c-answers", vec![button(app, "azchat-cancel", "", keep, Action::CloseOver), yes]));
    dialog_box(s, 420.0, (s.window.1 * 0.3).min(240.0), vec![words("c-dialoghead", t(key)), div("c-dialogbody", body)])
}

// ==== The jump field ====

fn jump(s: &ChatApp, app: &RefAny, facts: &Facts, query: &str, lit: usize) -> Dom {
    let input = field::line(s, query, "azchat-jump", 1.125)
        .with_on_text_input(app.clone(), on_jump_text as TextInputOnTextInputCallbackType)
        .with_on_virtual_key_down(app.clone(), on_jump_key as TextInputOnVirtualKeyDownCallbackType)
        .dom()
        .with_class("c-field")
        .with_callback(EventFilter::Focus(FocusEventFilter::VirtualKeyUp), app.clone(), on_jump_key_up)
        .with_id(ids::JUMP_FIELD);
    let found = nav::matching(&facts.rows, query);
    let mut rows: Vec<Dom> = Vec::new();
    for (i, r) in found.iter().take(JUMP_ROWS).enumerate() {
        let mut parts = vec![if r.kind == SpaceKind::Channel {
            icon("tag")
        } else {
            let device = s.index.find(&r.id).and_then(|sp| sp.people.iter().find(|p| p.device != s.me)).map(|p| p.device.clone()).unwrap_or_default();
            div("c-facebox", vec![face(s.pictures.face(&device), &r.title, &device, 22)]).with_css("margin-right: 8px;")
        }];
        parts.push(words("c-cut", r.title.as_str()));
        let team = s.index.team(&r.team).map(|t| t.name.clone()).unwrap_or_default();
        parts.push(words("c-grow c-cut c-time", team));
        parts.extend(count(r.count()));
        let class = match (i == lit, r.is_new()) {
            (true, true) => "c-row on new",
            (true, false) => "c-row on",
            (false, true) => "c-row new",
            (false, false) => "c-row",
        };
        rows.push(clickable_as(
            div(class, parts).with_id(ids::jump_row(i)),
            &r.title,
            AccessibilityRole::ListItem,
            actions::action_ref(app, Action::JumpGo(i)),
            actions::on_action,
        ));
    }
    if rows.is_empty() {
        rows.push(words("c-group", t("azchat-jump-none")));
    }
    let field = div("c-input", vec![input]).with_css("min-height: 48px; margin: 12px 12px 8px 12px;");
    let list = div("", rows).with_css("display: flex; flex-direction: column; padding: 0px 12px 12px 12px;");
    dialog_box(s, 560.0, (s.window.1 * 0.12).max(48.0), vec![field, list]).with_id(ids::JUMP)
}

extern "C" fn on_jump_text(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let mut update = Update::DoNothing;
    if let Some(mut s) = data.downcast_mut::<ChatApp>() {
        if let Over::Jump { query, row } = &mut s.over {
            *query = state.get_text().as_str().chars().take(64).collect();
            *row = 0;
            update = Update::RefreshDom;
        }
    }
    OnTextInputReturn { update, valid: TextInputValid::Yes }
}

/// Enter opens the row that is lit; Escape is the window's.
extern "C" fn on_jump_key(mut data: RefAny, mut info: CallbackInfo, _state: TextInputState) -> OnTextInputReturn {
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    let lit = match data.downcast_ref::<ChatApp>().map(|s| s.over.clone()) {
        Some(Over::Jump { row, .. }) => row,
        _ => return ui::typed(),
    };
    match key {
        Some(VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter) => {
            OnTextInputReturn { update: actions::run(&mut data, &mut info, Action::JumpGo(lit)), valid: TextInputValid::No }
        }
        _ => ui::typed(),
    }
}

/// Up and Down light the row above and below (`ui::released`: why they are heard when the key comes up).
extern "C" fn on_jump_key_up(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((key, false, false)) = ui::released(&info, &[VirtualKeyCode::Up, VirtualKeyCode::Down]) else { return Update::DoNothing };
    ui::with_app_if(&mut data, &mut info, |s, _info, _| light_row(s, key == VirtualKeyCode::Down))
}

/// Lights the next row of the jump field (or the one before). Whether there is one.
pub(crate) fn light_row(s: &mut ChatApp, down: bool) -> bool {
    let facts = Facts::of(s);
    let Over::Jump { query, row } = &mut s.over else { return false };
    let last = nav::matching(&facts.rows, query).len().min(JUMP_ROWS).saturating_sub(1);
    let next = if down { (*row + 1).min(last) } else { row.saturating_sub(1) };
    let moved = next != *row;
    *row = next;
    moved
}

/// The words of a menu's rows, by their keys.
#[cfg(test)]
pub(crate) fn keys_of(s: &ChatApp, of: &MenuOf) -> Vec<&'static str> {
    items(s, of).into_iter().flatten().map(|i| i.key).collect()
}
