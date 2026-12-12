//! The window's sidebar (azul's `Sidebar`): the rooms - a chat room's or a meeting's row, its unread
//! count, the open one selected - and under them the people of the open room or of the call (a pie
//! for who is here). What the sidebar shows and what its tags mean is `nav.rs`; this file turns it
//! into widgets and runs what the sidebar reports.
//!
//! Collapsed it is the 18 px rail: the rooms that need attention (the open one, the ones with unread
//! messages) as navigation buttons at the top, the quick-access buttons of where the user is at the
//! bottom (the one most used last, nearest the thumb), the status slot (a pie for how strong the link
//! is, one for the battery) and the toggle. On a phone the drawer pushes the window aside, and
//! choosing a room closes it. Help is the settings.

use super::*;

use azul::{
    callbacks::SidebarOnEventCallbackType,
    widgets::{
        PieTone, Sidebar, SidebarEvent, SidebarEventKind, SidebarQuickAction, SidebarQuickState, SidebarRow,
        SidebarSection, SidebarStatus, SidebarSurface,
    },
};
use azul_appkit::l10n::label;

use crate::{
    nav::{self, NavRow, NavTarget, Presence, Quick, QuickState, Tone, Where},
    ui::{CallView, SheetView, UiScreen},
    ui_frame,
};

/// The sidebar of the window now.
pub(crate) fn sidebar(view: &CallView, app: &RefAny) -> Sidebar {
    let rooms: Vec<nav::RoomEntry> = view
        .lobby
        .as_ref()
        .map(|lobby| {
            lobby
                .rooms
                .iter()
                .map(|room| nav::RoomEntry {
                    title: room.title.clone(),
                    chat: room.chat,
                    unread: room.unread,
                    selected: view.selected_room.as_deref() == Some(room.room.as_str()),
                    // what the rail's button and a long press say: the room, how many are unread, its facts
                    detail: room_say(room),
                })
                .collect()
        })
        .unwrap_or_default();
    let left_out = nav::rooms_left_out(rooms.len());
    if left_out > 0 {
        eprintln!("[azmeet] the sidebar lists {} rooms: {left_out} more are left out", nav::MAX_ROOM_ROWS);
    }
    let people = people_entries(view);
    let plan = nav::plan(&nav::NavInput {
        rooms: &rooms,
        people: &people,
        rooms_title: t("azmeet-sidebar-rooms"),
        people_title: t("azmeet-sidebar-people"),
        no_rooms: t("azmeet-none-yet"),
    });
    let sections: Vec<SidebarSection> = plan
        .iter()
        .map(|section| {
            SidebarSection::create(section.title.as_str())
                .with_rows(section.rows.iter().map(sidebar_row).collect::<Vec<_>>())
        })
        .collect();
    let mut sidebar = Sidebar::create()
        .with_sections(sections)
        .with_quick_access(quick_actions(view))
        .with_help(label("azmeet-settings"))
        .with_label(label("azmeet-sidebar-label"))
        .with_state(view.frame.sidebar)
        .with_surface(SidebarSurface::Theme)
        .with_form(view.frame.form)
        .with_dom_id(ids::SIDEBAR)
        .with_on_event(app.clone(), on_sidebar as SidebarOnEventCallbackType);
    for status in statuses(view) {
        sidebar = sidebar.with_status(status);
    }
    sidebar
}

/// What a room's row says besides its title: the unread count and its facts, one line.
fn room_say(room: &crate::ui::RoomRow) -> String {
    let unread = if room.unread > 0 {
        t_args("azmeet-unread", &[("count", Arg::from(room.unread))])
    } else {
        String::new()
    };
    [room.title.clone(), unread, room.detail.clone()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" \u{b7} ")
}

/// The people the sidebar lists: the call's while there is one, else the open room's members.
fn people_entries(view: &CallView) -> Vec<nav::PersonEntry> {
    match view.screen {
        UiScreen::Call => view
            .people
            .iter()
            .map(|p| nav::PersonEntry {
                name: crate::ui::shown_name(&p.name, p.me),
                presence: p.presence,
                detail: p.status.clone(),
            })
            .collect(),
        UiScreen::Room => view
            .room_page
            .as_ref()
            .map(|page| {
                page.members
                    .iter()
                    .map(|m| nav::PersonEntry {
                        name: crate::ui::shown_name(&m.name, m.me),
                        presence: None,
                        detail: String::new(),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// A row of the plan as a row of the sidebar.
fn sidebar_row(row: &NavRow) -> SidebarRow {
    let mut built = SidebarRow::create(row.label.as_str())
        .with_tag(row.tag)
        .with_selected(row.selected)
        .with_in_rail(row.in_rail);
    if !row.icon.is_empty() {
        built = built.with_icon(row.icon);
    }
    if !row.badge.is_empty() {
        built = built.with_badge(row.badge.as_str());
    }
    if !row.detail.is_empty() {
        built = built.with_tooltip(row.detail.as_str());
    }
    match row.presence {
        // a pie for who is here: a whole one for the connected, a half one on their way
        Some(Presence::Here) => built.with_pie(1.0, PieTone::Good),
        Some(Presence::Connecting) => built.with_pie(0.5, PieTone::Busy),
        None => built,
    }
}

// ---- the status slot ----

/// The pie's tone for what a number means.
#[must_use]
pub(crate) const fn pie_tone(tone: Tone) -> PieTone {
    match tone {
        Tone::Good => PieTone::Good,
        Tone::Busy => PieTone::Busy,
        Tone::Warning => PieTone::Warning,
        Tone::Danger => PieTone::Danger,
    }
}

/// What the status slot holds: how strong the link is, and the battery where the device has one.
fn statuses(view: &CallView) -> Vec<SidebarStatus> {
    let link = view.link_strength;
    let mut out = Vec::new();
    // the link's strength is the call's: out of one it is not 0 %, it is not a thing to measure
    if view.screen == UiScreen::Call {
        out.push(
            SidebarStatus::create(t("azmeet-status-link"), link.percent as f32 / 100.0, pie_tone(link.tone))
                .with_text(format!("{} %", link.percent).as_str())
                .with_detail(t_args("azmeet-status-link-detail", &[("percent", Arg::from(link.percent))]).as_str()),
        );
    }
    if let Some(b) = view.battery {
        let tone = nav::battery_tone(b.percent, b.charging, b.low_power);
        let detail = t_args(
            if b.charging { "azmeet-status-battery-charging" } else { "azmeet-status-battery-detail" },
            &[("percent", Arg::from(u32::from(b.percent)))],
        );
        out.push(
            SidebarStatus::create(t("azmeet-status-battery"), f32::from(b.percent) / 100.0, pie_tone(tone))
                .with_text(format!("{} %", b.percent).as_str())
                .with_detail(detail.as_str()),
        );
    }
    out
}

// ---- the quick-access buttons ----

/// Where the user is, for the rail.
fn place_of(view: &CallView) -> Where {
    match view.screen {
        UiScreen::Call => Where::Call,
        UiScreen::Waiting => Where::Waiting,
        UiScreen::Room => Where::Room {
            can_call: view.room_page.as_ref().is_some_and(|p| p.can_call),
        },
        UiScreen::Lobby | UiScreen::Direct | UiScreen::Settings => Where::Start,
    }
}

/// The rail's quick-access buttons for where the user is.
fn quick_actions(view: &CallView) -> Vec<SidebarQuickAction> {
    nav::quick_plan(nav::QuickInput {
        at: place_of(view),
        mic: view.mic,
        cam: view.cam,
        sharing: view.screen_on,
    })
    .into_iter()
    .map(|plan| {
        SidebarQuickAction::create(label(plan.label), plan.icon)
            .with_tag(nav::quick_tag(plan.quick))
            .with_state(match plan.state {
                QuickState::Plain => SidebarQuickState::Plain,
                QuickState::Off => SidebarQuickState::Off,
                QuickState::On => SidebarQuickState::On,
                QuickState::Disabled => SidebarQuickState::Disabled,
            })
    })
    .collect()
}

// ---- what the sidebar reports ----

/// The room at `index` of the sidebar's list: the rooms this device is in, newest first, as the
/// window listed them.
fn room_at(s: &MeetState, index: usize) -> Option<String> {
    let me = s.identity.as_ref()?;
    s.index
        .rooms_of(me.device())
        .into_iter()
        .nth(index)
        .map(|entry| entry.room.clone())
}

/// Every report of the sidebar: a room chosen, the toggle, Help, a quick-access button.
extern "C" fn on_sidebar(mut data: RefAny, info: CallbackInfo, event: SidebarEvent) -> Update {
    if event.kind == SidebarEventKind::QuickAction {
        return match nav::quick_of(event.tag) {
            Some(Quick::NewChat) => ui_frame::go_new_chat_room(data, info),
            Some(Quick::NewMeeting) => ui_frame::go_new_meeting(data, info),
            Some(Quick::JoinCall) => ui_frame::go_room_call(data, info),
            Some(Quick::Mic) => mic_toggle(data, info),
            Some(Quick::Camera) => cam_toggle(data, info),
            Some(Quick::Share) => screen_toggle(data, info),
            Some(Quick::Leave) => on_leave(data, info),
            None => Update::DoNothing,
        };
    }
    if event.kind == SidebarEventKind::HelpClicked {
        if let Some(mut s) = data.downcast_mut::<MeetState>() {
            let phone = ui_frame::phone_now(s.form, s.window_width);
            s.sidebar = ui_frame::after_choice(s.sidebar, phone);
        }
        return on_settings_open(data, info);
    }
    let Some(mut s) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    let phone = ui_frame::phone_now(s.form, s.window_width);
    match event.kind {
        SidebarEventKind::RowClicked => match nav::target_of(event.tag) {
            Some(NavTarget::Room(index)) => {
                // the rooms are for the start and the room views: a call or a waiting room is left first
                let Some(id) = room_at(&s, index).filter(|_| s.room.as_ref().is_some_and(|r| r.stage == Stage::Start)) else {
                    return Update::DoNothing;
                };
                s.direct.open = false;
                kit::close_settings(&s.kit);
                open_room_view(&mut s, &id, false);
                s.sidebar = ui_frame::after_choice(s.sidebar, phone);
            }
            _ => return Update::DoNothing,
        },
        // a room pressed and held: its sheet (Open, Join call, Copy link, Leave room)
        SidebarEventKind::RowLongPressed => match nav::target_of(event.tag) {
            Some(NavTarget::Room(index)) if phone => {
                let Some(id) = room_at(&s, index) else {
                    return Update::DoNothing;
                };
                s.sheet = Some(SheetView::Room(id));
            }
            _ => return Update::DoNothing,
        },
        // the toggle, the 16 px handle, a swipe from the rail, a tap on the pushed-aside view
        SidebarEventKind::StateChanged => s.sidebar = event.state,
        _ => return Update::DoNothing,
    }
    Update::RefreshDom
}
