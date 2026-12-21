//! The commands of AzMeet's search and command bar: row 3 of the Home tab (azlin-appkit's `command_bar`).
//!
//! A leading `/` in the bar lists these commands. A command runs through the app's own action: the same callback as the button
//! of the ribbon, so the two cannot drift apart. The bar calls [`BarHost::run`] while the window's state is borrowed, and the callbacks
//! borrow it again, so a command is queued and a timer runs it a moment later ([`queue`]).
//!
//! The bar's search looks through the rooms of this device: a room is found by its title or by a line of its chat, and showing a
//! hit opens that room. The search only counts the rooms while it is typed; Enter opens the first, then the next. While a call runs
//! the search finds nothing: a room view would replace the call.

use azul::callbacks::ButtonOnClickCallbackType;
use azul_appkit::command_bar::{Args, BarHost, BarState, Command, Reply, SearchStatus};

use super::*;

/// The numbers of the commands: what [`BarHost::run`] is given.
pub(crate) mod action {
    pub const NEW_CHAT: usize = 0;
    pub const NEW_MEETING: usize = 1;
    pub const JOIN: usize = 2;
    pub const LEAVE: usize = 3;
    pub const MIC: usize = 4;
    pub const CAMERA: usize = 5;
    pub const SHARE: usize = 6;
    pub const COPY_LINK: usize = 7;
    pub const SETTINGS: usize = 8;
    pub const DIRECT_CALL: usize = 9;
    pub const CONNECTION_SETTINGS: usize = 10;
}

/// The commands, in the order the popup lists them.
pub(crate) static COMMANDS: [Command; 11] = [
    Command::new("new chat", action::NEW_CHAT)
        .icon("add_comment")
        .title("azmeet-cmd-new-chat")
        .aliases(&["new room"]),
    Command::new("new meeting", action::NEW_MEETING).icon("video_call").title("azmeet-cmd-new-meeting"),
    Command::new("join", action::JOIN)
        .icon("login")
        .title("azmeet-cmd-join")
        .args(Args::Required("<link or code>")),
    Command::new("leave", action::LEAVE).icon("call_end").title("azmeet-cmd-leave").keywords(&["hang up"]),
    Command::new("mic", action::MIC)
        .icon("mic")
        .title("azmeet-cmd-mic")
        .aliases(&["mute", "unmute"])
        .keywords(&["microphone"]),
    Command::new("camera", action::CAMERA).icon("videocam").title("azmeet-cmd-camera").keywords(&["video"]),
    Command::new("share", action::SHARE).icon("screen_share").title("azmeet-cmd-share").keywords(&["screen"]),
    Command::new("copy link", action::COPY_LINK).icon("link").title("azmeet-cmd-copy-link").keywords(&["invite"]),
    Command::new("settings", action::SETTINGS).icon("settings").title("azmeet-cmd-settings"),
    Command::new("direct call", action::DIRECT_CALL).icon("phone_in_talk").title("azmeet-cmd-direct-call"),
    Command::new("connection settings", action::CONNECTION_SETTINGS)
        .icon("settings_ethernet")
        .title("azmeet-cmd-connection-settings")
        .keywords(&["server", "relay"]),
];

/// The ribbon's Home tab: the one that holds the bar.
pub(crate) const HOME_TAB: usize = 1;

/// The bar for the Home tab, built from the window's state; an empty DOM when the state cannot be read.
pub(crate) fn bar_dom(app: &RefAny, width: f32) -> Dom {
    let mut app_ref = app.clone();
    let dom = match app_ref.downcast_ref::<MeetState>() {
        Some(state) => azul_appkit::command_bar::command_bar::<MeetState>(app, &state, width),
        None => Dom::create_div(),
    };
    dom
}

/// What a command needs to run: a call, a room, or nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Needs {
    Nothing,
    Call,
    Room,
}

/// What the command of `action` needs.
pub(crate) const fn needs(action: usize) -> Needs {
    match action {
        action::LEAVE | action::MIC | action::CAMERA | action::SHARE => Needs::Call,
        action::COPY_LINK => Needs::Room,
        _ => Needs::Nothing,
    }
}

/// Why a command that needs a call or a room cannot run, a key of the resources. `None` when it can.
pub(crate) fn unavailable_why(action: usize, in_call: bool, has_room: bool, can_share: bool) -> Option<&'static str> {
    match needs(action) {
        Needs::Call if !in_call => Some("azmeet-needs-call"),
        Needs::Room if !has_room => Some("azmeet-needs-room"),
        _ if action == action::SHARE && !can_share => Some("azmeet-share-unavailable"),
        _ => None,
    }
}

/// A command waiting for the timer: its number and what was typed after its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Queued {
    pub action: usize,
    pub args: String,
}

/// The callback of the button that runs `action` too.
fn callback_of(action: usize) -> Option<ButtonOnClickCallbackType> {
    let callback: ButtonOnClickCallbackType = match action {
        action::NEW_CHAT => data_tree::on_new_chat_room,
        action::NEW_MEETING => data_tree::on_new_meeting,
        action::LEAVE => room_view::on_leave,
        action::MIC => room_view::mic_toggle,
        action::CAMERA => room_view::cam_toggle,
        action::SHARE => room_view::screen_toggle,
        action::COPY_LINK => data_tree::on_copy_link,
        action::SETTINGS => controls::on_settings_open,
        action::DIRECT_CALL => direct_call::on_open,
        action::CONNECTION_SETTINGS => controls::on_connection_settings,
        _ => return None,
    };
    Some(callback)
}

/// The callback of `action` where the window is: with a room's view open its own link is the one that is copied, the call has none.
pub(crate) fn callback_in(action: usize, room_view: bool) -> Option<ButtonOnClickCallbackType> {
    if room_view && action == action::COPY_LINK {
        return Some(room_view::on_room_copy);
    }
    callback_of(action)
}

/// Whether a room's view is open (outside a call).
fn room_view_open(data: &mut RefAny) -> bool {
    data.downcast_ref::<MeetState>().is_some_and(|s| s.open_room.is_some())
}

/// Queues the command and arms the timer that runs it.
fn queue(s: &mut MeetState, info: &mut CallbackInfo, app: &RefAny, action: usize, args: &str) {
    s.queued_commands.push(Queued { action, args: args.trim().to_string() });
    let get_time = info.get_system_time_fn();
    info.add_timer(
        TimerId::unique(),
        Timer::create(app.clone(), on_queued, get_time)
            .with_delay(Duration::System(SystemTimeDiff::from_millis(1)))
            .with_interval(Duration::System(SystemTimeDiff::from_millis(1))),
    );
}

/// The timer: the window's state is free now. Runs what was queued, once.
extern "C" fn on_queued(mut data: RefAny, info: TimerCallbackInfo) -> TimerCallbackReturn {
    let queued = match data.downcast_mut::<MeetState>() {
        Some(mut s) => std::mem::take(&mut s.queued_commands),
        None => Vec::new(),
    };
    let mut refresh = false;
    for command in queued {
        let mut callback_info = info.callback_info;
        let update = if command.action == action::JOIN {
            data_tree::begin_join(&mut data, &mut callback_info, &command.args, false)
        } else if let Some(callback) = callback_in(command.action, room_view_open(&mut data)) {
            callback(data.clone(), callback_info)
        } else {
            Update::DoNothing
        };
        refresh |= !matches!(update, Update::DoNothing);
    }
    if refresh {
        TimerCallbackReturn::terminate_and_refresh_dom()
    } else {
        TimerCallbackReturn::terminate_unchanged()
    }
}

/// The newest lines of a room's chat the search looks through.
pub(crate) const SEARCH_LINES_PER_ROOM: usize = 500;

/// The most rooms one search looks through.
pub(crate) const SEARCH_ROOMS_MAX: usize = 2000;

/// A room as the search sees it: its id, its title and the newest lines of its chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Searchable {
    pub id: String,
    pub title: String,
    pub lines: Vec<String>,
}

/// The positions of the rooms `needle` finds, in the order of `rooms`: by the title or by a line of the chat. Case does not matter.
/// Nothing is found for an empty needle.
#[must_use]
pub(crate) fn matching(rooms: &[Searchable], needle: &str) -> Vec<usize> {
    let needle = needle.trim().to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    rooms
        .iter()
        .enumerate()
        .filter(|(_, room)| {
            room.title.to_lowercase().contains(&needle) || room.lines.iter().any(|line| line.to_lowercase().contains(&needle))
        })
        .map(|(at, _)| at)
        .collect()
}

impl MeetState {
    /// The rooms of this device as the search sees them, newest first as the list shows them. The count of rooms and the lines of a
    /// chat are capped ([`SEARCH_ROOMS_MAX`], [`SEARCH_LINES_PER_ROOM`]).
    fn searchable_rooms(&self) -> Vec<Searchable> {
        let Some(me) = &self.identity else {
            return Vec::new();
        };
        let entries = self.index.rooms_of(me.device());
        if entries.len() > SEARCH_ROOMS_MAX {
            eprintln!("[azmeet] the search looks through {SEARCH_ROOMS_MAX} of {} rooms", entries.len());
        }
        entries
            .into_iter()
            .take(SEARCH_ROOMS_MAX)
            .map(|entry| {
                let row = room_row(self, entry);
                let lines = self.chats.get(&entry.room).map_or_else(Vec::new, |chat| {
                    let all = chat.messages();
                    let from = all.len().saturating_sub(SEARCH_LINES_PER_ROOM);
                    all[from..].iter().map(|message| message.text.clone()).collect()
                });
                Searchable { id: row.room, title: row.title, lines }
            })
            .collect()
    }

    /// Shows the hit `at` of the last search: the room's view opens.
    fn show_hit(&mut self, at: usize) {
        // hits found before a call was entered: a call is not left for a room
        if self.room.as_ref().is_some_and(|room| room.stage != Stage::Start) {
            return;
        }
        let Some(id) = self.search_hits.get(at).cloned() else {
            return;
        };
        self.search_shown = Some(at);
        if self.open_room.as_deref() != Some(id.as_str()) {
            room_view::open_room_view(self, &id, false);
        }
    }

    /// What the bar's counter says.
    fn search_status(&self) -> SearchStatus {
        SearchStatus { total: self.search_hits.len(), current: self.search_shown.map_or(0, |at| at + 1) }
    }
}

impl BarHost for MeetState {
    fn bar(&self) -> &BarState {
        &self.bar
    }

    fn bar_mut(&mut self) -> &mut BarState {
        &mut self.bar
    }

    fn commands(&self) -> &'static [Command] {
        &COMMANDS
    }

    fn scope(&self) -> &'static str {
        "azmeet-bar-scope"
    }

    fn phone(&self) -> bool {
        ui_frame::phone_now(self.form, self.window_width)
    }

    fn search(&mut self, _info: &mut CallbackInfo, _app: &RefAny, needle: &str) -> SearchStatus {
        let in_call = self.room.as_ref().is_some_and(|room| room.stage == Stage::InRoom);
        let rooms = if in_call { Vec::new() } else { self.searchable_rooms() };
        self.search_hits = matching(&rooms, needle).into_iter().filter_map(|at| rooms.get(at).map(|room| room.id.clone())).collect();
        self.search_shown = None;
        self.search_status()
    }

    fn step(&mut self, _info: &mut CallbackInfo, _app: &RefAny, forward: bool) -> SearchStatus {
        let count = self.search_hits.len();
        if count > 0 {
            let next = match (self.search_shown, forward) {
                (None, true) => 0,
                (None, false) => count - 1,
                (Some(at), true) => (at + 1) % count,
                (Some(at), false) => (at + count - 1) % count,
            };
            self.show_hit(next);
        }
        self.search_status()
    }

    fn run(&mut self, info: &mut CallbackInfo, app: &RefAny, command: &Command, args: &str) -> Reply {
        if command.action == action::JOIN && args.trim().is_empty() {
            return Reply::BadArgument(String::from("azmeet-cmd-join-needs-a-link"));
        }
        queue(self, info, app, command.action, args);
        Reply::Done
    }

    fn reveal(&mut self, _info: &mut CallbackInfo, _app: &RefAny) -> bool {
        // Ctrl / Cmd + F: the Home tab holds the bar
        let changed = self.ribbon_tab != HOME_TAB;
        self.ribbon_tab = HOME_TAB;
        changed
    }

    fn unavailable(&self, command: &Command) -> Option<String> {
        let in_call = self.room.as_ref().is_some_and(|room| room.stage == Stage::InRoom);
        let has_room = self.open_room.is_some() || in_call;
        unavailable_why(command.action, in_call, has_room, ui::can_share_screen()).map(String::from)
    }
}

#[cfg(test)]
#[path = "commands_test.rs"]
mod commands_test;
