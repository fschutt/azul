//! The pages around a call, on the system's ground: the start page (a new meeting, a code, the next meetings and the rooms), the
//! lobby (this side's picture, the switches, the name, Join) and a room's page (its chat, and at the side who is in it, its codes
//! and its link). Each has one row at the top, the window's title bar too: back, what the page is, its few buttons.

use azul::{
    callbacks::ButtonOnClickCallbackType,
    prelude::*,
    str::String as AzString,
    widgets::{Button, TextInput},
};
use azul_appkit::l10n::{label, t, t_args, Arg};

use super::{kit, open_room_view, row_click, MeetState, RowClick, Stage};
use crate::{
    call_layout::Rect,
    call_ui::{self, Popup},
    ids,
    tiles::{Tile, TileKind},
    ui::{self, Actions, CallView, LobbyView, RoomPage, RoomRow, TileView, UiScreen, WaitingView, PAGE, PROBLEM_LINE, SECONDARY},
    ui_call::{self, Window},
    ui_frame,
    ui_parts::{self as parts, face, glyph, pill, PAGE_GROUND},
};

/// The height of the row at the top.
const HEAD: f32 = 60.0;

/// The row at the top: `left` and `right` of the room the OS's window controls take.
fn head(window: &Window, left: Vec<Dom>, right: Vec<Dom>) -> Dom {
    let side = |items: Vec<Dom>, css: &str| {
        let mut row = Dom::create_div()
            .with_css(format!("display: flex; flex-direction: row; align-items: center; gap: 8px; min-width: 0px; {css}").as_str());
        for item in items {
            row.add_child(item);
        }
        row
    };
    let mut head = Dom::create_div().with_css(
        format!(
            "position: relative; display: flex; flex-direction: row; align-items: center; flex-shrink: 0; height: {HEAD:.0}px; box-sizing: \
             border-box; padding: 0px {:.0}px 0px {:.0}px; gap: 12px;",
            window.right + 12.0,
            window.left + 12.0
        )
        .as_str(),
    );
    if !window.phone {
        head.add_child(
            Dom::create_div()
                .with_css("position: absolute; left: 0px; top: 0px; width: 100%; height: 100%; -azul-app-region: drag;"),
        );
    }
    head.with_child(side(left, "flex-grow: 1;")).with_child(side(right, "flex-shrink: 0;"))
}

/// A page: the row at the top, what must be said (`said`), the content.
fn sheet(view: &CallView, data: &RefAny, actions: &Actions, head: Dom, content: Dom) -> Dom {
    let mut page = Dom::create_div().with_css(PAGE).with_child(head);
    // a meeting made here says itself that no service answers
    let local = view.waiting.as_ref().is_some_and(|w| w.local) && !ui::camera_refused(view) && !ui::mic_refused(view);
    if let Some(bar) = ui::notice_bar(view, data, actions).filter(|_| !local) {
        page.add_child(bar);
    }
    page.with_child(content)
}

/// A round button on a page.
fn page_button(id: AzString, icon: &str, name: &str, data: &RefAny, callback: ButtonOnClickCallbackType) -> Dom {
    parts::icon_button(&PAGE_GROUND, PAGE_GROUND.ink, id, icon, name, data, callback)
}

/// Back to the page before.
fn back(data: &RefAny, id: AzString, callback: ButtonOnClickCallbackType) -> Dom {
    page_button(id, "arrow_back", &t("azmeet-back"), data, callback)
}

/// The title of a page.
fn title(words: &str) -> Dom {
    ui::text(words, "font-size: 1.25rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; min-width: 0px;")
}

/// The gear.
fn gear(data: &RefAny, actions: &Actions) -> Dom {
    page_button(ids::SETTINGS_BUTTON, "settings", &t("azmeet-settings"), data, actions.settings)
}

/// The row of a plain page, with Back and its title: the direct call, the settings.
#[must_use]
pub(crate) fn titled(window: &Window, data: &RefAny, id: AzString, words: &str, on_back: ButtonOnClickCallbackType) -> Dom {
    head(window, vec![back(data, id, on_back), title(words)], Vec::new())
}

/// The search and command bar, as wide as `width`.
fn search(data: &RefAny, width: f32) -> Dom {
    Dom::create_div()
        .with_css(format!("width: {width:.0}px; flex-shrink: 1; min-width: 0px;").as_str())
        .with_child(crate::commands::bar_dom(data, width))
}

// ---- the start page ----

/// The start page.
#[must_use]
pub(crate) fn start(view: &CallView, data: &RefAny, actions: &Actions, window: &Window) -> Dom {
    let phone = window.phone;
    let mark = Dom::create_div()
        .with_css(
            "display: flex; flex-direction: row; align-items: center; justify-content: center; flex-shrink: 0; width: 34px; height: 34px; \
             margin: 0px 4px 0px 6px; border-radius: 10px; background: system:accent; color: system:accent-text;",
        )
        .with_child(glyph("videocam", 21, ""));
    let mut left = vec![mark, title("AzMeet")];
    let mut right = Vec::new();
    if !phone && window.w >= 720.0 {
        left.push(Dom::create_div().with_css("width: 16px; flex-shrink: 0;"));
        left.push(search(data, (window.w * 0.36).clamp(200.0, 460.0)));
        right.push(
            ui::text(
                &format!("{} \u{b7} {}", view.call.clock, view.call.day),
                "font-size: 0.9375rem; color: system:secondary-text; white-space: nowrap; margin-right: 4px;",
            )
            .with_id(ids::CLOCK),
        );
    }
    right.push(gear(data, actions));
    let mut body = Dom::create_div().with_css(if phone {
        "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; overflow-y: auto; padding: 8px 16px 24px 16px; gap: 20px;"
    } else {
        "display: flex; flex-direction: row; flex-wrap: wrap; justify-content: center; align-items: flex-start; align-content: flex-start; \
         flex-grow: 1; min-height: 0px; overflow-y: auto; padding: 56px 32px 32px 32px; gap: 40px 72px;"
    });
    if let Some(lobby) = &view.lobby {
        if phone {
            body.add_child(search(data, window.w - 32.0).with_css("flex-shrink: 0;"));
        }
        body.add_child(begin(view, lobby, data, actions, phone));
        body.add_child(rooms(lobby, data, phone));
    }
    sheet(view, data, actions, head(window, left, right), body).with_id(ids::START)
}

/// A quiet button of words under the large ones.
fn link(id: AzString, icon: &str, words: &str, data: &RefAny, callback: ButtonOnClickCallbackType) -> Dom {
    azul_appkit::edit_line::plain_key(
        "display: flex; flex-direction: row; align-items: center; gap: 12px; flex-shrink: 0; height: 44px; padding: 0px 14px; margin: 0px; \
         border: none; border-radius: 22px; background: transparent; color: system:text; :hover { background: system:control-background; } \
         :focus-visible { outline: 2px solid system:accent; }",
        AzString::from(words),
        data.clone(),
        callback,
        vec![glyph(icon, 20, "color: system:secondary-text;"), ui::text(words, "font-size: 0.9375rem; white-space: nowrap;")],
    )
    .with_id(id)
}

/// A new meeting, the code of one, and what else begins here.
fn begin(view: &CallView, lobby: &LobbyView, data: &RefAny, actions: &Actions, phone: bool) -> Dom {
    let width = if phone { "width: 100%;" } else { "width: 400px;" };
    let mut card = Dom::create_div()
        .with_css(format!("display: flex; flex-direction: column; flex-shrink: 0; {width} min-width: 0px; box-sizing: border-box;").as_str())
        .with_child(pill(
            &PAGE_GROUND,
            ids::NEW_MEETING,
            Some("video_call"),
            &t(if lobby.opening { "azmeet-please-wait" } else { "azmeet-new-meeting" }),
            true,
            "height: 56px; border-radius: 28px; width: 100%;",
            data,
            ui_frame::go_new_meeting,
        ));
    let field = parts::round_field(&PAGE_GROUND, TextInput::create(), 48)
        .with_text(lobby.join_text.as_str())
        .with_placeholder(label("azmeet-join-placeholder"))
        .with_accessibility_name(label("azmeet-join-with"))
        .with_on_text_input(data.clone(), actions.join_text)
        .dom()
        .with_css(format!("{} margin-right: 0px;", ui::ROW_FIELD).as_str())
        .with_id(ids::JOIN_FIELD);
    card.add_child(
        Dom::create_div()
            .with_css("display: flex; flex-direction: row; align-items: center; gap: 10px; margin: 16px 0px 10px 0px; min-width: 0px;")
            .with_child(field)
            .with_child(pill(&PAGE_GROUND, ids::JOIN, None, &t("azmeet-join"), false, "height: 48px; border-radius: 24px;", data, actions.join)),
    );
    card.add_child(link(ids::NEW_CHAT_ROOM, "chat", &t("azmeet-new-chat-room"), data, ui_frame::go_new_chat_room));
    card.add_child(link(ids::SCHEDULING, "event", &t("azmeet-schedule-label"), data, call_ui::on_scheduling));
    if view.call.scheduling {
        card.add_child(schedule(lobby, data, actions));
    }
    card.add_child(link(ids::DIRECT_OPEN, "phone_in_talk", &t("azmeet-direct-title"), data, ui_frame::go_direct_call));
    if let Some(problem) = ui::server_problem(lobby) {
        card.add_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; align-items: center; flex-wrap: wrap; gap: 8px; margin: 14px 0px 0px 14px; min-width: 0px;")
                .with_child(ui::text(&problem, &format!("flex-grow: 1; flex-basis: 8rem; min-width: 0px; {PROBLEM_LINE}")))
                .with_child(
                    Button::create(label("azmeet-connection-settings"))
                        .with_on_click(data.clone(), actions.connection_settings)
                        .dom()
                        .with_id(ids::CONNECTION_SETTINGS)
                        .with_css("flex-shrink: 1; max-width: 100%;"),
                ),
        );
    }
    if lobby.key_waiting {
        card.add_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; align-items: center; flex-wrap: wrap; gap: 8px; margin: 14px 0px 0px 14px; min-width: 0px;")
                .with_child(ui::text(&t("azmeet-key-waiting"), &format!("flex-grow: 1; flex-basis: 8rem; min-width: 0px; {SECONDARY}")))
                .with_child(
                    Button::create(label("azmeet-key-unlock"))
                        .with_on_click(data.clone(), actions.unlock_key)
                        .dom()
                        .with_id(ids::UNLOCK_KEY)
                        .with_css("flex-shrink: 1; max-width: 100%;"),
                ),
        );
    } else if !lobby.identity_ready {
        card.add_child(ui::text(&t("azmeet-loading-key"), &format!("margin: 14px 0px 0px 14px; {SECONDARY}")));
    }
    card
}

/// The form of a meeting at a set time.
fn schedule(lobby: &LobbyView, data: &RefAny, actions: &Actions) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; gap: 8px; padding: 4px 0px 10px 46px; min-width: 0px;")
        .with_child(
            parts::round_field(&PAGE_GROUND, TextInput::create(), 40)
                .with_text(lobby.schedule_start.as_str())
                .with_placeholder(crate::rooms::START_FORM)
                .with_accessibility_name(label("azmeet-starts"))
                .with_on_text_input(data.clone(), actions.schedule_start)
                .dom()
                .with_css(format!("{} flex-basis: 9rem; min-width: 11rem; margin-right: 0px;", ui::ROW_FIELD).as_str())
                .with_id(ids::SCHEDULE_START),
        )
        .with_child(
            parts::round_field(&PAGE_GROUND, TextInput::create(), 40)
                .with_text(lobby.schedule_minutes.as_str())
                .with_placeholder(label("azmeet-minutes"))
                .with_accessibility_name(label("azmeet-minutes"))
                .with_on_text_input(data.clone(), actions.schedule_minutes)
                .dom()
                .with_css("width: 72px; flex-grow: 0; flex-shrink: 0;")
                .with_id(ids::SCHEDULE_MINUTES),
        )
        .with_child(ui::text(&t("azmeet-minutes"), SECONDARY))
        .with_child(pill(&PAGE_GROUND, ids::SCHEDULE, None, &t("azmeet-schedule"), false, "height: 40px; border-radius: 20px;", data, actions.schedule))
}

/// The most rooms the start page lists.
const ROOMS_MAX: usize = 200;

/// The next meetings by their start, then the other rooms, newest first.
#[must_use]
pub(crate) fn in_order(rooms: &[RoomRow]) -> (Vec<&RoomRow>, Vec<&RoomRow>) {
    let (mut next, rest): (Vec<&RoomRow>, Vec<&RoomRow>) = rooms.iter().take(ROOMS_MAX).partition(|r| r.next.is_some());
    next.sort_by_key(|r| r.next);
    (next, rest)
}

fn rooms(lobby: &LobbyView, data: &RefAny, phone: bool) -> Dom {
    let width = if phone { "width: 100%;" } else { "width: 440px;" };
    let mut column = Dom::create_div()
        .with_id(ids::ROOMS)
        .with_css(format!("display: flex; flex-direction: column; flex-shrink: 0; {width} min-width: 0px; box-sizing: border-box;").as_str());
    let (next, rest) = in_order(&lobby.rooms);
    let heading = |words: &str| ui::text(words, "font-size: 0.875rem; color: system:secondary-text; padding: 6px 12px; flex-shrink: 0;");
    if next.is_empty() && rest.is_empty() {
        return column.with_child(heading(&t("azmeet-no-meetings")));
    }
    for (words, rows) in [("azmeet-next-meetings", next), ("azmeet-sidebar-rooms", rest)] {
        if rows.is_empty() {
            continue;
        }
        column.add_child(heading(&t(words)));
        for room in rows {
            column.add_child(room_row(room, data));
        }
        column.add_child(Dom::create_div().with_css("height: 14px; flex-shrink: 0;"));
    }
    column
}

/// A room of the list: it opens its page.
fn room_row(room: &RoomRow, data: &RefAny) -> Dom {
    let tint = parts::tint_of(&room.title);
    let mut children = vec![
        Dom::create_div()
            .with_css(
                format!(
                    "display: flex; flex-direction: row; align-items: center; justify-content: center; flex-shrink: 0; width: 42px; height: \
                     42px; border-radius: 21px; background: {}; color: #ffffff;",
                    tint.face
                )
                .as_str(),
            )
            .with_child(glyph(if room.chat { "forum" } else { "videocam" }, 21, "")),
        Dom::create_div()
            .with_css("display: flex; flex-direction: column; flex-grow: 1; min-width: 0px;")
            .with_child(ui::text(&room.title, "font-size: 1rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis;"))
            .with_child(ui::text(&room.detail, "font-size: 0.8125rem; color: system:secondary-text; overflow-wrap: anywhere;")),
    ];
    if room.unread > 0 {
        children.push(
            Dom::create_div()
                .with_css(
                    "display: flex; flex-direction: row; align-items: center; justify-content: center; flex-shrink: 0; min-width: 22px; \
                     height: 22px; padding: 0px 6px; box-sizing: border-box; border-radius: 11px; background: system:accent; color: \
                     system:accent-text;",
                )
                .with_accessibility_name(AzString::from(t_args("azmeet-unread", &[("count", Arg::from(room.unread))]).as_str()))
                .with_child(ui::text(&crate::nav::badge(room.unread), "font-size: 0.75rem;")),
        );
    }
    azul_appkit::edit_line::plain_key(
        "display: flex; flex-direction: row; align-items: center; gap: 14px; flex-shrink: 0; min-height: 60px; padding: 8px 12px; margin: \
         0px; border: none; border-radius: 16px; box-sizing: border-box; background: transparent; color: system:text; text-align: left; \
         :hover { background: system:control-background; } :focus-visible { outline: 2px solid system:accent; }",
        AzString::from(room.title.as_str()),
        RefAny::new(RowClick { app: data.clone(), key: room.room.clone() }),
        on_open_room,
        children,
    )
    .with_id(AzString::from(format!("{}{}", ids::ROOM_PREFIX, room.room).as_str()))
}

/// A room of the list opens; a call or a lobby is left first.
extern "C" fn on_open_room(data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, id)) = row_click(data) else {
        return Update::DoNothing;
    };
    let Some(mut s) = app.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    if s.room.as_ref().is_none_or(|r| r.stage != Stage::Start) {
        return Update::DoNothing;
    }
    s.direct.open = false;
    kit::close_settings(&s.kit);
    open_room_view(&mut s, &id, false);
    Update::RefreshDom
}

// ---- the lobby ----

/// The lobby of a meeting found or made: this side's picture with its switches, the devices, and beside it who is there, the name
/// and Join.
#[must_use]
pub(crate) fn lobby(view: &CallView, data: &RefAny, actions: &Actions, window: &Window) -> Dom {
    // the picture and the column beside it need this much; a narrower window has them one under the other, as a phone
    let phone = window.phone || window.w < 64.0 + 280.0 + 56.0 + 340.0;
    let words = view.room_title.clone().unwrap_or_default();
    let head = head(window, vec![back(data, ids::WAITING_BACK, actions.waiting_back), title(&words)], vec![gear(data, actions)]);
    // the picture leaves room for the switches of the devices under it and for the column beside it
    // (a computer's narrow window has that column under it, down to Join)
    let under = if phone && !window.phone { 260.0 } else { 0.0 };
    let free_h = (window.h - HEAD - 150.0 - under).max(120.0);
    let free_w = if phone { window.w - 32.0 } else { (window.w - 64.0 - 56.0 - 340.0).max(280.0) };
    let w = free_w.min(780.0).min(free_h * 16.0 / 9.0);
    let picture = Rect::new(0.0, 0.0, w, if phone { (w * 0.95).min(free_h) } else { w * 9.0 / 16.0 });
    let body = Dom::create_div()
        .with_css(
            format!(
                "display: flex; flex-direction: {}; align-items: center; justify-content: {}; flex-grow: 1; min-height: 0px; overflow-y: auto; \
                 gap: {}; padding: 8px {}px 24px {}px;",
                if phone { "column" } else { "row" },
                if phone { "flex-start" } else { "center" },
                if phone { "18px" } else { "56px" },
                if phone { 16 } else { 32 },
                if phone { 16 } else { 32 },
            )
            .as_str(),
        )
        .with_child(preview(view, data, actions, picture))
        .with_child(join(view, data, actions, phone, window.phone));
    let page = sheet(view, data, actions, head, body).with_id(ids::WAITING).with_css(parts::CALL_FACE);
    if view.call.popup.is_some() {
        // a click anywhere shuts the open list
        page.with_callback(EventFilter::Hover(HoverEventFilter::Click), data.clone(), call_ui::on_shut_menu)
    } else {
        page
    }
}

/// This side's camera as a tile with the two switches on it, the devices and the sound check under it.
fn preview(view: &CallView, data: &RefAny, actions: &Actions, r: Rect) -> Dom {
    let me = TileView {
        tile: Tile { key: 0, kind: TileKind::Camera },
        me: true,
        name: view.name.clone(),
        marker: None,
        muted: !view.mic,
        speaking: false,
        hand: false,
        still: None,
    };
    let tint = parts::tint_of(&me.name);
    let ground = if me.shows_picture(view) {
        String::from("background: #000000;")
    } else {
        format!("background: radial-gradient(ellipse farthest-side at 58% 66%, {} 0%, {} 100%);", tint.middle, tint.edge)
    };
    let tile = Dom::create_div()
        .with_id(ids::PREVIEW)
        .with_css(
            format!(
                "position: relative; width: {:.0}px; height: {:.0}px; flex-shrink: 0; overflow: hidden; border-radius: 20px; {ground} color: \
                 #ffffff; display: flex; flex-direction: column; align-items: center; justify-content: center;",
                r.w, r.h
            )
            .as_str(),
        )
        .with_child(ui_call::own_picture(view, &me, data, r))
        .with_child(ui::text(
            &ui::person_name(&view.name),
            "position: absolute; left: 20px; top: 16px; font-size: 1rem; color: #ffffff; white-space: nowrap;",
        ))
        .with_child(
            Dom::create_div()
                .with_css(
                    format!(
                        "position: absolute; left: 0px; bottom: 18px; width: {:.0}px; display: flex; flex-direction: row; align-items: center; \
                         justify-content: center; gap: 16px;",
                        r.w
                    )
                    .as_str(),
                )
                .with_child(ui_call::mic_key(view, 56.0).dom(data, actions.mic))
                .with_child(ui_call::cam_key(view, 56.0).dom(data, actions.cam)),
        );
    let mut column = Dom::create_div()
        .with_css(
            format!(
                "display: flex; flex-direction: column; align-items: center; flex-shrink: 0; width: {:.0}px; gap: 14px; min-width: 0px;",
                r.w
            )
            .as_str(),
        )
        .with_child(tile);
    let listening = view.mic || view.sound_check.records();
    if listening && !view.tone_mic {
        column.add_child(ui::microphone(view, data));
    }
    if listening || view.microphone == crate::device_state::DeviceState::NotAllowed {
        column.add_child(Dom::create_div().with_css("width: 100%; max-width: 360px;").with_child(ui::level_meter(view, data)));
    }
    column
        .with_child(chips(view, data, actions))
        .with_child(ui::sound_check(Some(&PAGE_GROUND), view, data, actions))
}

/// A device's name as a chip has room for it.
#[must_use]
fn short(name: &str) -> String {
    const CHARS: usize = 22;
    if name.chars().count() <= CHARS {
        return name.to_string();
    }
    let cut: String = name.chars().take(CHARS - 1).collect();
    format!("{}\u{2026}", cut.trim_end())
}

/// The microphone, the speaker and the camera in use, each a chip that opens the list to choose from.
fn chips(view: &CallView, data: &RefAny, actions: &Actions) -> Dom {
    let s = &view.settings;
    let name = |names: &[String], chosen: usize| names.get(chosen).or_else(|| names.first()).cloned().unwrap_or_default();
    let chip = |id: AzString, icon: &str, words: String, what: &str, popup: Popup, open: ButtonOnClickCallbackType, menu: fn(&CallView, &RefAny, &Actions) -> Vec<Dom>| {
        let shown = view.call.popup == Some(popup);
        let key = azul_appkit::edit_line::plain_toggle(
            &format!(
                "display: flex; flex-direction: row; align-items: center; gap: 8px; height: 38px; padding: 0px 14px; margin: \
                 0px; border: 1px solid {}; border-radius: 19px; box-sizing: border-box; background: {}; color: {}; :hover {{ background: \
                 {}; }} :focus-visible {{ outline: 2px solid {}; }}",
                PAGE_GROUND.line,
                if shown { PAGE_GROUND.field } else { "transparent" },
                PAGE_GROUND.ink,
                PAGE_GROUND.field,
                PAGE_GROUND.accent
            ),
            AzString::from(format!("{}: {words}", t(what)).as_str()),
            Some(shown),
            data.clone(),
            open,
            vec![
                glyph(icon, 19, &format!("color: {};", PAGE_GROUND.quiet)),
                ui::text(&short(&words), "font-size: 0.875rem; white-space: nowrap;"),
                glyph(if shown { "expand_more" } else { "expand_less" }, 18, &format!("color: {};", PAGE_GROUND.quiet)),
            ],
        )
        .with_id(id);
        let mut place = Dom::create_div().with_css("position: relative; flex-shrink: 0;").with_child(key);
        if shown {
            let mut plate = Dom::create_div()
                .with_id(ids::MENU)
                .with_css(format!("position: absolute; left: 0px; bottom: 46px; width: 280px; max-height: 320px; {}", parts::MENU_CSS).as_str());
            for row in menu(view, data, actions) {
                plate.add_child(row);
            }
            place.add_child(plate);
        }
        place
    };
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; justify-content: center; gap: 10px;")
        .with_child(chip(ids::MIC_MENU, "mic", name(&s.mics, s.mic_choice), "azmeet-microphone", Popup::Mic, call_ui::on_mic_menu, ui_call::microphones))
        .with_child(chip(
            ids::SPEAKER_MENU,
            "volume_up",
            name(&s.speakers, s.speaker_choice),
            "azmeet-speaker",
            Popup::Speaker,
            call_ui::on_speaker_menu,
            ui_call::speakers,
        ))
        .with_child(chip(ids::CAM_MENU, "videocam", name(&s.cameras, s.camera_choice), "azmeet-camera", Popup::Camera, call_ui::on_camera_menu, ui_call::camera_menu))
}

/// Who is in the meeting, the name others see, Join, and the meeting's code and link; `under`: it stands under the picture, not
/// beside it; `share`: a phone's "Share link".
fn join(view: &CallView, data: &RefAny, actions: &Actions, under: bool, share: bool) -> Dom {
    let waiting = view.waiting.as_ref();
    let created = waiting.is_some_and(|w| w.created);
    let knock = waiting.and_then(|w| w.knock);
    let center = "text-align: center;";
    let mut column = Dom::create_div()
        .with_css(
            format!(
                "display: flex; flex-direction: column; align-items: stretch; flex-shrink: 0; {} gap: 14px; min-width: 0px;",
                if under { "width: 100%; max-width: 420px;" } else { "width: 340px;" }
            )
            .as_str(),
        )
        .with_child(ui::text(
            &t(if created { "azmeet-meeting-ready" } else { "azmeet-ready-to-join" }),
            &format!("font-size: 1.75rem; {center}"),
        ));
    if let Some(times) = waiting.and_then(|w| w.times.as_ref()) {
        column.add_child(ui::text(times, &format!("font-size: 0.9375rem; {center}")).with_id(ids::MEETING_TIMES));
    }
    if let Some(people) = waiting.and_then(|w| w.people.as_ref()) {
        column.add_child(who_is_here(people));
    }
    if knock.is_some() {
        column.add_child(ui::text(&t("azmeet-joined-with-code"), &format!("{SECONDARY} {center}")));
    }
    column.add_child(ui::name_field(&view.name, data, actions).with_css("max-width: 100%;"));
    let words = ui::waiting_button_label(created, knock);
    let big = "height: 54px; border-radius: 27px; width: 100%;";
    column.add_child(if knock == Some(true) {
        ui::text(&words, &format!("font-size: 0.9375rem; padding: 14px 0px; {center}")).with_id(ids::JOIN_NOW)
    } else {
        pill(&PAGE_GROUND, ids::JOIN_NOW, None, &words, true, big, data, actions.join_now)
    });
    if let Some(w) = waiting {
        if w.local {
            column.add_child(ui::text(&t("azmeet-local-meeting"), &format!("{SECONDARY} {center}")).with_id(ids::LOCAL_MEETING));
            column.add_child(pill(&PAGE_GROUND, ids::SERVICE_RETRY, None, &t("azmeet-retry"), false, "", data, actions.preview_retry));
        }
        column.add_child(facts(w, data, actions, share));
    }
    column
}

/// The faces of who is there already, and [`ui::who_is_here`].
fn who_is_here(people: &[String]) -> Dom {
    let mut row = Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; justify-content: center; gap: 6px; min-width: 0px;")
        .with_id(ids::WHO_IS_HERE);
    for name in people.iter().take(ui::FACES) {
        row.add_child(face(name, 30.0));
    }
    row.with_child(ui::text(&ui::who_is_here(people), "font-size: 0.9375rem; color: system:secondary-text; min-width: 0px;"))
}

/// The meeting's code, and its link with its button.
fn facts(w: &WaitingView, data: &RefAny, actions: &Actions, share: bool) -> Dom {
    let code = if w.code.is_empty() { w.link.as_str() } else { w.code.as_str() };
    let name = t(crate::share::link_button_key(w.copied, share));
    let icon = if w.copied { "check" } else if share { "share" } else { "content_copy" };
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; justify-content: center; gap: 10px; min-width: 0px;")
        .with_child(
            ui::text(code, "font-size: 1rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; min-width: 0px; user-select: text;")
                .with_id(ids::MEETING_CODE),
        )
        .with_child(pill(&PAGE_GROUND, ids::COPY_LINK, Some(icon), &name, false, "height: 38px; border-radius: 19px; padding: 0px 16px;", data, actions.copy_link))
}

// ---- a room's page ----

/// The page of the open room: its chat, and at the side what it is.
#[must_use]
pub(crate) fn room(view: &CallView, data: &RefAny, actions: &Actions, window: &Window) -> Dom {
    let phone = window.phone;
    let Some(page) = &view.room_page else {
        return Dom::create_div().with_css(PAGE);
    };
    let mut words = Dom::create_div()
        .with_css("display: flex; flex-direction: column; min-width: 0px; flex-shrink: 1;")
        .with_child(title(&page.title));
    if let Some(times) = &page.times {
        words.add_child(ui::text(times, &format!("{SECONDARY} white-space: nowrap; overflow: hidden; text-overflow: ellipsis;")));
    }
    let left = vec![back(data, ids::BACK, actions.room_back), words];
    let mut right = Vec::new();
    if !phone && window.w >= 860.0 {
        right.push(search(data, (window.w * 0.26).clamp(180.0, 340.0)));
    }
    if page.can_call {
        let name = t("azmeet-join-call");
        right.push(pill(&PAGE_GROUND, ids::ROOM_CALL, Some("videocam"), &name, true, "height: 42px; padding: 0px 18px;", data, ui_frame::go_room_call));
    }
    right.push(page_button(ids::FACTS, "info_outline", &t("azmeet-details"), data, call_ui::on_facts));
    let mut talk = Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; flex-basis: 0px; max-width: 820px; min-width: 0px;");
    if !page.knocks.is_empty() && !view.call.facts {
        talk.add_child(Dom::create_div().with_css("padding: 0px 18px;").with_child(ui::knocks_dom(&PAGE_GROUND, &page.knocks, data, actions)));
    }
    let mut body = Dom::create_div()
        .with_css("position: relative; display: flex; flex-direction: row; justify-content: center; flex-grow: 1; min-height: 0px;")
        .with_child(talk.with_child(ui::chat(&PAGE_GROUND, view, data, actions)));
    if view.call.facts {
        body.add_child(room_side(page, data, actions, phone, view.call.leaving));
    }
    sheet(view, data, actions, head(window, left, right), body).with_id(ids::ROOM_VIEW)
}

/// What a room is: how this device stands in it, its link, the notes, who is in it, the codes.
fn room_side(page: &RoomPage, data: &RefAny, actions: &Actions, phone: bool, leaving: bool) -> Dom {
    let place = if phone {
        "position: absolute; left: 0px; top: 0px; width: 100%; height: 100%; background: system:window-background;"
    } else {
        "width: 348px; flex-shrink: 0; border-left: 1px solid system:separator;"
    };
    let pad = "padding: 4px 14px;";
    let side = Dom::create_div()
        .with_id(ids::ROOM_FACTS)
        .with_css(format!("display: flex; flex-direction: column; overflow-y: auto; box-sizing: border-box; {place}").as_str());
    let mut side = side.with_child(ui::room_facts(page, data, actions, phone, leaving));
    if let Some(shelf) = crate::ui_record::shelf(&page.recordings, data) {
        side.add_child(shelf);
    }
    side.with_child(Dom::create_div().with_css(pad).with_child(ui::participants(page, data, actions)))
        .with_child(Dom::create_div().with_css(pad).with_child(ui::security(page)))
}

/// The page of `view`'s screen, outside a call.
#[must_use]
pub(crate) fn page(view: &CallView, data: &RefAny, kit_ref: &RefAny, actions: &Actions, window: &Window) -> Dom {
    match view.screen {
        UiScreen::Room => room(view, data, actions, window),
        UiScreen::Waiting => lobby(view, data, actions, window),
        UiScreen::Direct => {
            let head = titled(window, data, ids::DIRECT_BACK, &t("azmeet-direct-title"), actions.direct_back);
            sheet(view, data, actions, head, ui::direct_screen(view, data, actions))
        }
        UiScreen::Settings => {
            let head = titled(window, data, ids::BACK, &t("azmeet-settings"), ui_frame::on_settings_back);
            sheet(view, data, actions, head, ui::settings(view, data, kit_ref, actions))
        }
        UiScreen::Lobby | UiScreen::Call => start(view, data, actions, window),
    }
}

#[cfg(test)]
#[path = "ui_home_test.rs"]
mod ui_home_test;
