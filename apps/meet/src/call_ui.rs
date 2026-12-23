//! What the call's window keeps besides the call itself: the menu that is open, the pinned person, the raised hand, the reactions
//! that fly by, the controls that fade while nobody moves, and the callbacks of the controls that change them.
//!
//! A raised hand travels with the microphone's state (`audio::PeerState::hand`), a reaction as a message of its own
//! (`audio::Control::Reaction`), both over the connections of the call. The clock of all this is [`tick`], which the chat's timer
//! calls four times a second.

use std::collections::VecDeque;

use azul::window::WindowFrame;

use super::*;
use crate::tiles::{Tile, TileKind};

/// How long a reaction is shown.
pub(crate) const REACTION_MS: u64 = 5_000;
/// The most reactions shown at once.
pub(crate) const REACTIONS_SHOWN: usize = 6;
/// The controls fade when the pointer rested this long.
pub(crate) const IDLE_MS: u64 = 4_000;
/// The microphone's level from which this side counts as speaking, and how long after it.
const VOICE_LEVEL: f32 = 0.06;
const VOICE_HOLD_MS: u64 = 700;

/// The menu that is open over the stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Popup {
    Mic,
    /// The speakers alone (the lobby; in a call they stand under the microphones).
    Speaker,
    Camera,
    /// Which display is shared, on a computer with more than one.
    Share,
    React,
    More,
    Details,
}

/// A reaction of the menu: its icon, its colour, the key of its name. The wire carries its place in the list: add at the end.
pub(crate) struct Reaction {
    pub icon: &'static str,
    pub colour: &'static str,
    pub name: &'static str,
}

const fn reaction(icon: &'static str, colour: &'static str, name: &'static str) -> Reaction {
    Reaction { icon, colour, name }
}

pub(crate) static REACTIONS: [Reaction; 7] = [
    reaction("thumb_up", "#f3c14b", "azmeet-react-yes"),
    reaction("favorite", "#f0707f", "azmeet-react-heart"),
    reaction("celebration", "#c79bf2", "azmeet-react-hooray"),
    reaction("sentiment_very_satisfied", "#f3c14b", "azmeet-react-laugh"),
    reaction("sentiment_very_dissatisfied", "#8fb8f0", "azmeet-react-sad"),
    reaction("local_fire_department", "#f28a4b", "azmeet-react-fire"),
    reaction("thumb_down", "#c2a06a", "azmeet-react-no"),
];

/// A reaction on its way over the stage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Flying {
    /// Whose it is; empty for this side's own.
    pub who: String,
    pub kind: usize,
    pub at: u64,
    /// Told apart from the same reaction a moment ago.
    pub serial: u64,
}

/// What a scenario shows that no stream brings (`e2e_ops`): who speaks, made-up pictures of cameras and of a shared screen.
#[derive(Default)]
pub(crate) struct Staged {
    pub speaking: BTreeSet<u64>,
    pub pictures: BTreeMap<Tile, ImageRef>,
}

/// See the module's words.
#[derive(Default)]
pub(crate) struct CallUi {
    pub popup: Option<Popup>,
    /// The tile under the pointer: it offers its pin.
    pub hover: Option<Tile>,
    /// The person on the stage by choice.
    pub pinned: Option<u64>,
    pub hand: bool,
    pub reactions: VecDeque<Flying>,
    serial: u64,
    /// The tiles there was no room for at the last layout: they ask for no stream.
    pub hidden: BTreeSet<Tile>,
    /// Where the person wants this side's own tile: in the corner, in the grid; and where it was at the last layout.
    pub corner: Option<bool>,
    pub floats: bool,
    /// The controls are faded: they take no click, the next one only brings them back.
    pub idle: bool,
    /// When the pointer moved last over the call, or a key was pressed after it had; `None` until it moved.
    moved_at: Option<u64>,
    /// A computer's pointer rests on the rows of the controls, or the Tab key goes through them: they stay.
    on_controls: bool,
    /// The people panel shows the safety codes.
    pub codes: bool,
    /// The start page's form for a meeting at a set time is open.
    pub scheduling: bool,
    /// The room page's facts (people, codes, link) stand at its side; `None`: as the window's form has it.
    pub facts: Option<bool>,
    pub fullscreen: bool,
    /// The window as it was before the whole screen.
    frame_before: Option<WindowFrame>,
    /// The safety words of a direct call: in its details, once the line that says them is closed.
    pub words: String,
    /// The displays to choose from while the menu of them is open: the native id, the name.
    pub displays: Vec<(u32, String)>,
    /// The knocks put aside here ([`knock_key`]) until the call is left or the device asks again.
    pub refused: BTreeSet<String>,
    /// The room "Leave room" was pressed in once: it asks there.
    pub leaving: Option<String>,
    /// The chat was opened: its newest line comes into view (`chat_end`).
    pub to_newest: bool,
    spoke_at: Option<u64>,
    /// What the window showed at the last tick: who speaks, the minute, how many captions.
    seen: (Vec<u64>, u64, usize),
    pub staged: Staged,
}

impl CallUi {
    /// The call is over: nothing of it stays open, up or pinned.
    pub(crate) fn leave(&mut self) {
        self.popup = None;
        self.hover = None;
        self.pinned = None;
        self.hand = false;
        self.reactions.clear();
        self.hidden.clear();
        self.idle = false;
        self.moved_at = None;
        self.on_controls = false;
        self.spoke_at = None;
        self.refused.clear();
        self.displays.clear();
        self.words.clear();
        self.staged = Staged::default();
    }

    /// Shows the reaction `kind` of `who` (empty: this side). False for a kind this version does not know.
    pub(crate) fn react(&mut self, who: String, kind: u8, now: u64) -> bool {
        let kind = usize::from(kind);
        if kind >= REACTIONS.len() {
            return false;
        }
        self.serial += 1;
        while self.reactions.len() >= REACTIONS_SHOWN {
            self.reactions.pop_front();
        }
        self.reactions.push_back(Flying { who, kind, at: now, serial: self.serial });
        true
    }

    /// The pointer moved, a key was pressed: the controls are shown. True when they were faded.
    pub(crate) fn wake(&mut self, now: u64) -> bool {
        self.moved_at = Some(now);
        std::mem::take(&mut self.idle)
    }

    /// The pointer moved to `y` in a window of the height `h`; true when that brings the controls back. A finger (a phone's, or one
    /// with its press: `pressed`) brings them back with its tap alone (`on_wake`): the press must not land on a button nobody saw.
    fn moved(&mut self, now: u64, phone: bool, pressed: bool, y: f32, h: f32) -> bool {
        if self.idle && (phone || pressed) {
            return false;
        }
        self.on_controls = !phone && (y < crate::ui_call::TOP || y > h - crate::ui_call::BOTTOM);
        self.wake(now)
    }

    /// A key was pressed; true when that brings the controls back. `tab`: the focus goes from control to control, so they stay until
    /// the pointer moves again: Enter must not press one nobody sees. Keys alone never start the fading.
    pub(crate) fn key(&mut self, now: u64, tab: bool) -> bool {
        self.on_controls |= tab;
        if self.moved_at.is_none() {
            return false;
        }
        self.wake(now)
    }

    /// Fades the controls when the pointer rested [`IDLE_MS`] beside them and nothing is open; true when that changed.
    fn rest(&mut self, now: u64, busy: bool) -> bool {
        let rested = self.moved_at.is_some_and(|at| now.saturating_sub(at) >= IDLE_MS);
        let idle = !busy && !self.on_controls && self.popup.is_none() && rested;
        idle != std::mem::replace(&mut self.idle, idle)
    }

    /// The controls as a scenario wants them: faded as after a rest, or there.
    pub(crate) fn stage_idle(&mut self, idle: bool) {
        self.idle = idle;
        self.on_controls = false;
        self.moved_at = idle.then_some(0);
    }

    /// The frame a click on "Full screen" gives the window that has `now`: the whole screen, or what it had before it (a maximized
    /// window is maximized again).
    fn next_frame(&mut self, now: WindowFrame) -> WindowFrame {
        if now == WindowFrame::Fullscreen {
            return self.frame_before.take().unwrap_or(WindowFrame::Normal);
        }
        self.frame_before = Some(now);
        WindowFrame::Fullscreen
    }

    /// Lets go of the reactions that had their time; true when one went.
    fn expire(&mut self, now: u64) -> bool {
        let before = self.reactions.len();
        self.reactions.retain(|r| now.saturating_sub(r.at) < REACTION_MS);
        before != self.reactions.len()
    }
}

/// What tells a knock at `room` apart: a device that asks again makes a new record.
pub(crate) fn knock_key(room: &str, knock: &chatroom::Member) -> String {
    format!("{room} {} {}", knock.device, knock.ts)
}

/// Whether this side speaks: the microphone is on and gave more than a whisper a moment ago.
pub(crate) fn i_speak(s: &MeetState, now: u64) -> bool {
    s.call.staged.speaking.contains(&s.me)
        || (s.mic_on && !s.tone_mic && s.call.spoke_at.is_some_and(|at| now.saturating_sub(at) <= VOICE_HOLD_MS))
}

/// Whether the peer `key` speaks.
pub(crate) fn speaks(s: &MeetState, key: u64, now: u64) -> bool {
    s.speaker.is_speaking(key, now) || s.call.staged.speaking.contains(&key)
}

/// Four times a second: what the call's window shows that no event brings. True when it changed.
pub(crate) fn tick(s: &mut MeetState) -> bool {
    let now = now_ms(s);
    // The clock of the start page and of the call shows the minute.
    let minute = wall_ms() / 60_000;
    let in_call = ui_screen(s) == ui::UiScreen::Call;
    let mut changed = device_state::tick(s);
    let mut speaking = Vec::new();
    if in_call {
        if s.mic_level >= VOICE_LEVEL {
            s.call.spoke_at = Some(now);
        }
        speaking.extend(s.remotes.iter().map(|r| r.key).filter(|key| speaks(s, *key, now)));
        if i_speak(s, now) {
            speaking.push(s.me);
        }
        changed |= s.call.expire(now);
        let phone = ui_frame::phone_now(s.form, s.window_width);
        let busy = phone && s.panel != SidePanel::Closed;
        changed |= s.call.rest(now, busy);
    }
    // a knock that is gone (let in, or its device stopped asking) is forgotten
    if !s.call.refused.is_empty() {
        let standing: BTreeSet<String> = s.chats.iter().flat_map(|(id, chat)| chat.knocks().map(move |k| knock_key(id, k))).collect();
        s.call.refused.retain(|key| standing.contains(key));
    }
    let seen = (speaking, minute, s.transcription.captions().len());
    if seen != s.call.seen {
        s.call.seen = seen;
        changed = true;
    }
    changed
}

/// The tiles change place and size: until they are laid out again the new boxes' heights count, and what this side asks for is
/// asked again.
pub(crate) fn tiles_moved(s: &mut MeetState) {
    for r in s.remotes.iter_mut() {
        r.tile_height = [None; 2];
        r.tile_px = [None; 2];
    }
    network_changed(s, false);
}

/// Runs `change` on the state and builds the window again.
fn with(data: &mut RefAny, change: impl FnOnce(&mut MeetState)) -> Update {
    let Some(mut s) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    change(&mut s);
    Update::RefreshDom
}

/// Opens the menu `popup`, or shuts it when it is the open one.
fn toggle(data: &mut RefAny, popup: Popup) -> Update {
    with(data, |s| s.call.popup = if s.call.popup == Some(popup) { None } else { Some(popup) })
}

pub(crate) extern "C" fn on_mic_menu(mut data: RefAny, _info: CallbackInfo) -> Update {
    toggle(&mut data, Popup::Mic)
}

pub(crate) extern "C" fn on_speaker_menu(mut data: RefAny, _info: CallbackInfo) -> Update {
    toggle(&mut data, Popup::Speaker)
}

pub(crate) extern "C" fn on_camera_menu(mut data: RefAny, _info: CallbackInfo) -> Update {
    toggle(&mut data, Popup::Camera)
}

pub(crate) extern "C" fn on_react_menu(mut data: RefAny, _info: CallbackInfo) -> Update {
    toggle(&mut data, Popup::React)
}

pub(crate) extern "C" fn on_more_menu(mut data: RefAny, _info: CallbackInfo) -> Update {
    toggle(&mut data, Popup::More)
}

pub(crate) extern "C" fn on_details(mut data: RefAny, _info: CallbackInfo) -> Update {
    toggle(&mut data, Popup::Details)
}

/// "Share screen": sharing stops, or starts with the one display there is; a computer with more of them asks which.
pub(crate) extern "C" fn on_share(mut data: RefAny, info: CallbackInfo) -> Update {
    if !ui::can_share_screen() {
        return Update::DoNothing;
    }
    let monitors = info.get_monitors();
    let displays: Vec<(u32, String)> = monitors
        .as_ref()
        .iter()
        .enumerate()
        .map(|(i, m)| (m.native_id, display_name(i, m.monitor_name.clone().into_option().as_ref().map(|n| n.as_str()), m.size.width, m.size.height)))
        .collect();
    let ask = with(&mut data, |s| {
        s.call.popup = None;
        s.share_display = None;
        if !s.screen_on && displays.len() > 1 {
            s.call.displays = displays;
            s.call.popup = Some(Popup::Share);
        }
    });
    let asked = data.downcast_ref::<MeetState>().is_some_and(|s| s.call.popup == Some(Popup::Share));
    if asked {
        ask
    } else {
        screen_toggle(data, info)
    }
}

/// "Screen 2, DELL U2720Q (3840 x 2160)".
fn display_name(index: usize, name: Option<&str>, w: isize, h: isize) -> String {
    let number = t_args("azmeet-display", &[("number", Arg::from(index + 1))]);
    match name.map(str::trim).filter(|n| !n.is_empty()) {
        Some(name) => format!("{number}, {name} ({w} \u{d7} {h})"),
        None => format!("{number} ({w} \u{d7} {h})"),
    }
}

/// A display chosen in the menu: it is shared.
pub(crate) extern "C" fn on_display(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some((mut app, id)) = data.downcast_ref::<About<u32>>().map(|a| (a.app.clone(), a.what)) else {
        return Update::DoNothing;
    };
    with(&mut app, |s| {
        s.call.popup = None;
        s.share_display = Some(id);
        s.screen_on = false;
    });
    screen_toggle(app, info)
}

/// "Dismiss" beside a device that asks to join: this knock is put aside on this device (another member can still admit it).
pub(crate) extern "C" fn on_refuse(data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, key)) = row_click(data) else {
        return Update::DoNothing;
    };
    with(&mut app, |s| {
        let knock = key.split_once(' ').and_then(|(room, device)| {
            let chat = s.chats.get(room)?;
            chat.knocks().find(|k| k.device == device).map(|k| knock_key(room, k))
        });
        s.call.refused.extend(knock);
    })
}

/// The line of the service was read: it goes.
pub(crate) extern "C" fn on_shut_notice(mut data: RefAny, _info: CallbackInfo) -> Update {
    with(&mut data, |s| s.notice = Text::default())
}

/// "Leave room" asks first; this opens and shuts the question.
pub(crate) extern "C" fn on_leaving(mut data: RefAny, _info: CallbackInfo) -> Update {
    with(&mut data, |s| s.call.leaving = if s.call.leaving == s.open_room { None } else { s.open_room.clone() })
}

/// A click beside the menu shuts it.
pub(crate) extern "C" fn on_shut_menu(mut data: RefAny, _info: CallbackInfo) -> Update {
    with(&mut data, |s| s.call.popup = None)
}

/// Opens the panel `panel` at the side, or shuts it when it is the open one.
fn panel(data: &mut RefAny, panel: SidePanel) -> Update {
    with(data, |s| {
        let next = if s.panel == panel { SidePanel::Closed } else { panel };
        s.call.popup = None;
        set_panel(s, next);
        tiles_moved(s);
    })
}

pub(crate) extern "C" fn on_chat_panel(mut data: RefAny, _info: CallbackInfo) -> Update {
    panel(&mut data, SidePanel::Chat)
}

pub(crate) extern "C" fn on_people_panel(mut data: RefAny, _info: CallbackInfo) -> Update {
    panel(&mut data, SidePanel::People)
}

pub(crate) extern "C" fn on_tools_panel(mut data: RefAny, _info: CallbackInfo) -> Update {
    panel(&mut data, SidePanel::Tools)
}

pub(crate) extern "C" fn on_statistics_panel(mut data: RefAny, _info: CallbackInfo) -> Update {
    panel(&mut data, SidePanel::Statistics)
}

pub(crate) extern "C" fn on_shut_panel(mut data: RefAny, _info: CallbackInfo) -> Update {
    with(&mut data, |s| {
        set_panel(s, SidePanel::Closed);
        tiles_moved(s);
    })
}

/// The people panel shows the safety codes, or not.
pub(crate) extern "C" fn on_codes(mut data: RefAny, _info: CallbackInfo) -> Update {
    with(&mut data, |s| s.call.codes = !s.call.codes)
}

/// The hand goes up or down; the others see it with this side's next state.
pub(crate) extern "C" fn on_hand(mut data: RefAny, _info: CallbackInfo) -> Update {
    with(&mut data, |s| {
        s.call.hand = !s.call.hand;
        s.call.popup = None;
        send_state_to_all(s);
    })
}

/// This side's own tile goes from the corner into the grid, or back.
pub(crate) extern "C" fn on_own(mut data: RefAny, _info: CallbackInfo) -> Update {
    with(&mut data, |s| {
        s.call.corner = Some(!s.call.floats);
        s.call.popup = None;
        tiles_moved(s);
    })
}

/// The settings page from a menu of the call: the menu shuts.
pub(crate) extern "C" fn on_call_settings(mut data: RefAny, info: CallbackInfo) -> Update {
    with(&mut data, |s| s.call.popup = None);
    on_settings_open(data, info)
}

/// The whole screen for the call, or the window again.
pub(crate) extern "C" fn on_fullscreen(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let mut window = info.get_current_window_state();
    let now = window.flags.frame;
    let full = now != WindowFrame::Fullscreen;
    let update = with(&mut data, |s| {
        s.call.fullscreen = full;
        s.call.popup = None;
        window.flags.frame = s.call.next_frame(now);
    });
    info.modify_window_state(window);
    update
}

/// The window again, when the call that is left had the whole screen.
pub(crate) fn leave_fullscreen(s: &mut MeetState, info: &mut CallbackInfo) {
    if std::mem::take(&mut s.call.fullscreen) {
        let mut window = info.get_current_window_state();
        window.flags.frame = s.call.next_frame(WindowFrame::Fullscreen);
        info.modify_window_state(window);
    }
}

/// The pointer moves over the call: the controls come back.
pub(crate) extern "C" fn on_move(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some(mut s) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    let now = now_ms(&s);
    let phone = ui_frame::phone_now(s.form, s.window_width);
    let pressed = info.get_current_mouse_state().left_down;
    let y = info.get_cursor_position().into_option().map_or(0.0, |at| at.y);
    let h = info.get_current_window_state().size.dimensions.height;
    if s.call.moved(now, phone, pressed, y, h) {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// The pointer left the window: it rests on no control.
pub(crate) extern "C" fn on_move_out(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(mut s) = data.downcast_mut::<MeetState>() {
        s.call.on_controls = false;
    }
    Update::DoNothing
}

/// A tap while the controls are faded: it brings them back and does nothing else.
pub(crate) extern "C" fn on_wake(mut data: RefAny, _info: CallbackInfo) -> Update {
    with(&mut data, |s| {
        let now = now_ms(s);
        s.call.wake(now);
    })
}

/// The start page's form for a meeting at a set time.
pub(crate) extern "C" fn on_scheduling(mut data: RefAny, _info: CallbackInfo) -> Update {
    with(&mut data, |s| {
        s.call.scheduling = !s.call.scheduling;
        // the form opens with the next full hour, also where a start of an earlier look is over: a date is easier changed than typed
        let now = azul_storage::time::now_unix();
        // (the offset of that hour: summer time may begin with it)
        let offset = crate::data_tree::local_offset_at(now + 3600);
        let over = |start: &str| start.trim().is_empty() || crate::rooms::parse_local_start(start, offset).is_some_and(|at| at <= now);
        if let Some(room) = s.room.as_mut().filter(|room| s.call.scheduling && over(&room.schedule_start)) {
            room.schedule_start = crate::rooms::next_full_hour(now, offset);
        }
    })
}

/// The room page's facts at its side, or the conversation alone.
pub(crate) extern "C" fn on_facts(mut data: RefAny, _info: CallbackInfo) -> Update {
    with(&mut data, |s| {
        let phone = ui_frame::phone_now(s.form, s.window_width);
        s.call.facts = Some(!s.call.facts.unwrap_or(!phone));
    })
}

// ---- a row or a tile that names what it is about ----

/// The app and what the button is about.
pub(crate) struct About<T> {
    pub app: RefAny,
    pub what: T,
}

/// Which list a device is picked from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Device {
    Microphone(usize),
    Speaker(usize),
    Camera(usize),
}

/// A device picked in a menu of the bar.
pub(crate) extern "C" fn on_device(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some((mut app, device)) = data.downcast_ref::<About<Device>>().map(|a| (a.app.clone(), a.what)) else {
        return Update::DoNothing;
    };
    with(&mut app, |s| s.call.popup = None);
    match device {
        Device::Microphone(index) => on_mic_choice(app, info, index),
        Device::Speaker(index) => on_speaker_choice(app, info, index),
        Device::Camera(index) => on_camera_choice(app, info, index),
    }
}

/// "Mirror my video" in the camera's menu.
pub(crate) extern "C" fn on_mirror_row(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut s) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    let mirror = !s.mirror;
    s.mirror = mirror;
    remember(&mut s, |prefs| prefs.mirror = mirror);
    save_prefs(&mut s, &mut info);
    Update::RefreshDom
}

/// A reaction of the menu: shown here and sent to everyone in the call.
pub(crate) extern "C" fn on_reaction(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, kind)) = data.downcast_ref::<About<u8>>().map(|a| (a.app.clone(), a.what)) else {
        return Update::DoNothing;
    };
    with(&mut app, |s| {
        let now = now_ms(s);
        s.call.popup = None;
        s.call.react(String::new(), kind, now);
        send_message_to(s, &all_peers(s), &audio::encode_reaction(kind));
    })
}

/// The tile a callback is about, and the app.
fn tile_of(data: &mut RefAny) -> Option<(RefAny, Tile)> {
    data.downcast_ref::<About<Tile>>().map(|a| (a.app.clone(), a.what))
}

pub(crate) extern "C" fn on_tile_enter(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, tile)) = tile_of(&mut data) else {
        return Update::DoNothing;
    };
    with(&mut app, |s| s.call.hover = Some(tile))
}

pub(crate) extern "C" fn on_tile_leave(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, tile)) = tile_of(&mut data) else {
        return Update::DoNothing;
    };
    let Some(mut s) = app.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    if s.call.hover != Some(tile) {
        return Update::DoNothing;
    }
    s.call.hover = None;
    Update::RefreshDom
}

/// Puts the person of a tile on the stage, or takes them off it.
pub(crate) fn pin(s: &mut MeetState, key: u64) {
    s.call.pinned = if s.call.pinned == Some(key) { None } else { Some(key) };
    tiles_moved(s);
}

pub(crate) extern "C" fn on_pin(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, tile)) = tile_of(&mut data) else {
        return Update::DoNothing;
    };
    with(&mut app, |s| pin(s, tile.key))
}

/// The tile a peer's camera has.
pub(crate) const fn camera_of(key: u64) -> Tile {
    Tile { key, kind: TileKind::Camera }
}

/// Who is reported: the name and the safety code of the device, where it is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reported {
    pub name: String,
    pub code: String,
}

/// What the email about a person of the call says.
pub(crate) fn report_of(s: &MeetState, who: &Reported) -> azul_appkit::abuse::Report {
    azul_appkit::abuse::Report {
        app: "AzMeet",
        room: crate::call_room_id(s).unwrap_or_default(),
        person: who.code.clone(),
        name: who.name.clone(),
        ..azul_appkit::abuse::Report::default()
    }
}

/// "Report" beside a person: an email to the address for abuse opens in the mail program ([`azul_appkit::abuse`]).
pub(crate) extern "C" fn on_report(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, who)) = data.downcast_ref::<About<Reported>>().map(|a| (a.app.clone(), a.what.clone())) else {
        return Update::DoNothing;
    };
    with(&mut app, |s| {
        let words = if azul_appkit::abuse::open(&report_of(s, &who)) { azul_appkit::abuse::OPENED_KEY } else { azul_appkit::abuse::NO_MAIL_KEY };
        s.notice = Phrase::new(words).arg("address", azul_appkit::abuse::ADDRESS).into();
    })
}

#[cfg(test)]
#[path = "call_ui_test.rs"]
mod call_ui_test;
