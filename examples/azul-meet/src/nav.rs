//! What the sidebar shows, what the rail's quick-access buttons are, and the numbers of the status
//! slot: the pure part of `ui_sidebar.rs`, so that the rules are tested without a window.
//!
//! The sidebar is the rooms (a chat room's or a meeting's row with its unread count, the open one
//! selected) and under them the people of the open room or of the call (a pie for who is here); the
//! rail keeps what needs attention (the open room and the rooms with unread messages) and what is
//! quick, by where the user is: on the start screen New chat room and New meeting, in a room Join
//! call, in the waiting room the camera and the microphone, in a call the microphone nearest the
//! thumb; the status slot says how strong the link is (a pie) and how full the battery is.

/// The most rooms the sidebar lists; a device in more says so in the log and keeps the newest.
pub(crate) const MAX_ROOM_ROWS: usize = 200;
/// The most people the sidebar lists.
pub(crate) const MAX_PERSON_ROWS: usize = 100;
/// The most rooms the 18 px rail shows as buttons (the open one and the ones with unread messages);
/// the others are in the drawer.
pub(crate) const MAX_RAIL_ROOMS: usize = 6;

/// What a row of the sidebar stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NavTarget {
    /// The room at this index of the list the window shows: a click opens it.
    Room(usize),
    /// The person at this index of the people list.
    Person(usize),
}

/// The tag of the line that stands in for an empty list of rooms: it names no target.
pub(crate) const NO_ROOMS_TAG: usize = 0;

const ROOM_BASE: usize = 1_000;
const PERSON_BASE: usize = 1_000_000;

/// The tag a row carries for `target`.
#[must_use]
pub(crate) const fn tag_of(target: NavTarget) -> usize {
    match target {
        NavTarget::Room(i) => ROOM_BASE + i,
        NavTarget::Person(i) => PERSON_BASE + i,
    }
}

/// What `tag` stands for; `None` for a tag no row has.
#[must_use]
pub(crate) const fn target_of(tag: usize) -> Option<NavTarget> {
    if tag >= PERSON_BASE {
        Some(NavTarget::Person(tag - PERSON_BASE))
    } else if tag >= ROOM_BASE {
        Some(NavTarget::Room(tag - ROOM_BASE))
    } else {
        None
    }
}

/// Whether a person is here: in the call (connected) or on their way into it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Presence {
    Here,
    Connecting,
}

/// One row of the plan.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct NavRow {
    pub label: String,
    pub tag: usize,
    pub icon: &'static str,
    /// The unread count ("3", "99+"); empty: none.
    pub badge: String,
    pub selected: bool,
    /// Whether the row is a button of the 18 px rail.
    pub in_rail: bool,
    pub presence: Option<Presence>,
    /// What the rail's button and a long press say besides the label; empty: the label.
    pub detail: String,
}

/// One section of the plan.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct NavSection {
    pub title: String,
    pub rows: Vec<NavRow>,
}

/// A room as the plan is made from it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RoomEntry {
    pub title: String,
    /// A chat room (else a meeting).
    pub chat: bool,
    pub unread: usize,
    pub selected: bool,
    pub detail: String,
}

/// A person as the plan is made from it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PersonEntry {
    pub name: String,
    pub presence: Option<Presence>,
    pub detail: String,
}

/// What the plan is made from.
#[derive(Debug, Clone)]
pub(crate) struct NavInput<'a> {
    pub rooms: &'a [RoomEntry],
    pub people: &'a [PersonEntry],
    /// The section titles (resolved by the caller).
    pub rooms_title: String,
    pub people_title: String,
    /// What the rooms' section says while there is no room ("None yet.").
    pub no_rooms: String,
}

/// "3", and "99+" for what is more than a badge holds.
#[must_use]
pub(crate) fn unread_badge(count: usize) -> String {
    match count {
        0 => String::new(),
        1..=99 => count.to_string(),
        _ => String::from("99+"),
    }
}

/// How many rooms past [`MAX_ROOM_ROWS`] the sidebar leaves out.
#[must_use]
pub(crate) const fn rooms_left_out(count: usize) -> usize {
    count.saturating_sub(MAX_ROOM_ROWS)
}

/// The sections of the sidebar: the rooms, then the people of the open room or the call (a section
/// of its own only while there are people). A room is a button of the rail while it is the open one
/// or has unread messages, as long as the rail has room ([`MAX_RAIL_ROOMS`]); people never are.
#[must_use]
pub(crate) fn plan(input: &NavInput<'_>) -> Vec<NavSection> {
    let mut on_rail = 0usize;
    let rooms = input
        .rooms
        .iter()
        .take(MAX_ROOM_ROWS)
        .enumerate()
        .map(|(i, room)| {
            let wanted = room.selected || room.unread > 0;
            let in_rail = wanted && on_rail < MAX_RAIL_ROOMS;
            if in_rail {
                on_rail += 1;
            }
            NavRow {
                label: room.title.clone(),
                tag: tag_of(NavTarget::Room(i)),
                icon: if room.chat { "forum" } else { "videocam" },
                badge: unread_badge(room.unread),
                selected: room.selected,
                in_rail,
                presence: None,
                detail: room.detail.clone(),
            }
        })
        .collect();
    let mut rooms: Vec<NavRow> = rooms;
    if rooms.is_empty() {
        // a muted line, not a button: its tag names nothing, a press on it does nothing
        rooms.push(NavRow {
            label: input.no_rooms.clone(),
            tag: NO_ROOMS_TAG,
            icon: "",
            badge: String::new(),
            selected: false,
            in_rail: false,
            presence: None,
            detail: String::new(),
        });
    }
    let mut sections = vec![NavSection {
        title: input.rooms_title.clone(),
        rows: rooms,
    }];
    if !input.people.is_empty() {
        sections.push(NavSection {
            title: input.people_title.clone(),
            rows: input
                .people
                .iter()
                .take(MAX_PERSON_ROWS)
                .enumerate()
                .map(|(i, person)| NavRow {
                    label: person.name.clone(),
                    tag: tag_of(NavTarget::Person(i)),
                    icon: "person",
                    badge: String::new(),
                    selected: false,
                    in_rail: false,
                    presence: person.presence,
                    detail: person.detail.clone(),
                })
                .collect(),
        });
    }
    sections
}

// ---- the rail's quick-access buttons ----

/// A quick-access button of the rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Quick {
    NewChat,
    NewMeeting,
    JoinCall,
    Mic,
    Camera,
    Share,
    Leave,
}

/// How a button stands: a plain one, a toggle off or on, one that cannot be used now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuickState {
    Plain,
    Off,
    On,
    Disabled,
}

/// Where the user is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Where {
    /// The start screen (no room open).
    Start,
    /// A room's view; `can_call`: this device is a member, so "Join call" works.
    Room { can_call: bool },
    /// The waiting room of a meeting.
    Waiting,
    /// In a call.
    Call,
}

/// What the rail is made from.
#[derive(Debug, Clone, Copy)]
pub(crate) struct QuickInput {
    pub at: Where,
    pub mic: bool,
    pub cam: bool,
    pub sharing: bool,
}

/// One button of the rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct QuickPlan {
    pub quick: Quick,
    pub state: QuickState,
    /// The key of the button's name and its icon.
    pub label: &'static str,
    pub icon: &'static str,
}

/// The key of the name of a button and its icon; `on` is whether a device button is on now.
#[must_use]
pub(crate) fn face(quick: Quick, on: bool) -> (&'static str, &'static str) {
    match quick {
        Quick::NewChat => ("azmeet-new-chat-room", "chat"),
        Quick::NewMeeting => ("azmeet-new-meeting", "video_call"),
        Quick::JoinCall => ("azmeet-join-call", "call"),
        Quick::Mic if on => ("azmeet-mute", "mic"),
        Quick::Mic => ("azmeet-unmute", "mic_off"),
        Quick::Camera if on => ("azmeet-stop-video", "videocam"),
        Quick::Camera => ("azmeet-start-video", "videocam_off"),
        Quick::Share if on => ("azmeet-stop-sharing", "stop_screen_share"),
        Quick::Share => ("azmeet-share-screen", "screen_share"),
        Quick::Leave => ("azmeet-leave", "call_end"),
    }
}

/// The rail's buttons for `input`, in the order they are drawn: the last is nearest the thumb.
#[must_use]
pub(crate) fn quick_plan(input: QuickInput) -> Vec<QuickPlan> {
    let make = |quick: Quick, state: QuickState, on: bool| {
        let (label, icon) = face(quick, on);
        QuickPlan { quick, state, label, icon }
    };
    let toggle = |on: bool| if on { QuickState::On } else { QuickState::Off };
    match input.at {
        Where::Start => vec![
            make(Quick::NewChat, QuickState::Plain, false),
            make(Quick::NewMeeting, QuickState::Plain, false),
        ],
        Where::Room { can_call } => vec![
            make(Quick::NewChat, QuickState::Plain, false),
            make(
                Quick::JoinCall,
                if can_call { QuickState::Plain } else { QuickState::Disabled },
                false,
            ),
        ],
        Where::Waiting => vec![
            make(Quick::Camera, toggle(input.cam), input.cam),
            make(Quick::Mic, toggle(input.mic), input.mic),
        ],
        Where::Call => vec![
            make(Quick::Leave, QuickState::Plain, false),
            make(Quick::Share, toggle(input.sharing), input.sharing),
            make(Quick::Camera, toggle(input.cam), input.cam),
            make(Quick::Mic, toggle(input.mic), input.mic),
        ],
    }
}

/// The tag of a quick-access button.
#[must_use]
pub(crate) const fn quick_tag(quick: Quick) -> usize {
    quick as usize
}

/// The button a tag stands for.
#[must_use]
pub(crate) const fn quick_of(tag: usize) -> Option<Quick> {
    match tag {
        0 => Some(Quick::NewChat),
        1 => Some(Quick::NewMeeting),
        2 => Some(Quick::JoinCall),
        3 => Some(Quick::Mic),
        4 => Some(Quick::Camera),
        5 => Some(Quick::Share),
        6 => Some(Quick::Leave),
        _ => None,
    }
}

// ---- the status slot ----

/// What a pie of the status slot means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tone {
    Good,
    Busy,
    Warning,
    Danger,
}

/// One connection to another device, from the last statistics: direct (else through a relay) and
/// its round trip in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PathSample {
    pub direct: bool,
    pub rtt_ms: f64,
}

/// How the meeting server stands, for a link with no call to measure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ServerState {
    /// None is set.
    Unset,
    /// Being asked.
    Asking,
    /// Asked and silent.
    Silent,
    /// Answers.
    Answering,
}

/// How strong the link is, 0 to 100, and what that means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Strength {
    pub percent: u32,
    pub tone: Tone,
}

/// The score of one connection: a direct one with a short round trip is whole, a relayed or slow
/// one is worth less.
#[must_use]
pub(crate) fn path_score(path: PathSample) -> u32 {
    let rtt = if path.rtt_ms.is_finite() && path.rtt_ms >= 0.0 { path.rtt_ms } else { 1_000.0 };
    match (path.direct, rtt) {
        (true, r) if r <= 80.0 => 100,
        (true, r) if r <= 200.0 => 85,
        (true, _) => 60,
        (false, r) if r <= 150.0 => 60,
        (false, r) if r <= 300.0 => 45,
        (false, _) => 25,
    }
}

/// The link: in a call the mean of the connections to the other people, else the meeting server's
/// answer.
#[must_use]
pub(crate) fn link_strength(paths: &[PathSample], server: ServerState) -> Strength {
    let (percent, tone) = if paths.is_empty() {
        match server {
            ServerState::Answering => (100, Tone::Good),
            ServerState::Asking => (50, Tone::Busy),
            ServerState::Silent => (0, Tone::Danger),
            ServerState::Unset => (0, Tone::Warning),
        }
    } else {
        let total: u32 = paths.iter().map(|p| path_score(*p)).sum();
        let count = u32::try_from(paths.len()).unwrap_or(u32::MAX).max(1);
        let mean = total / count;
        let tone = if mean >= 70 {
            Tone::Good
        } else if mean >= 40 {
            Tone::Warning
        } else {
            Tone::Danger
        };
        (mean, tone)
    };
    Strength { percent, tone }
}

/// The pie of a battery: what its level means (a charging one is fine at any level).
#[must_use]
pub(crate) fn battery_tone(percent: u8, charging: bool, low_power: bool) -> Tone {
    if charging {
        Tone::Good
    } else if percent < 15 {
        Tone::Danger
    } else if percent < 30 || low_power {
        Tone::Warning
    } else {
        Tone::Good
    }
}

#[cfg(test)]
#[path = "nav_test.rs"]
mod nav_test;
