//! What AzMeet's window shows, by screen, and what they share: the view model ([`CallView`], which the app makes from its state,
//! `lib.rs` `snapshot`), the callbacks they wire ([`Actions`]), the words of the switches, the chat, the people asking to join, the
//! sound check, the direct-call page and the settings. The call is `ui_call`'s, the start page, the lobby and a room's page are
//! `ui_home`'s, the panels of a call `ui_panels`', and `ui_frame` puts a screen in the window.
//!
//! The settings are azlin-appkit's page: AzMeet's categories first ([`APP_CATEGORIES`]), then the kit's.

use azul::{
    audio::AudioConfig,
    callbacks::{
        ButtonOnClickCallbackType, CallbackType, CheckBoxOnToggleCallbackType,
        DropDownOnChoiceChangeCallbackType, SegmentedOnChangeCallbackType,
        TextInputOnFocusLostCallbackType, TextInputOnTextInputCallbackType,
        TextInputOnVirtualKeyDownCallbackType,
    },
    image::ImageRef,
    prelude::*,
    str::String as AzString,
    vec::StringVec,
    widgets::{Badge, Button, ButtonType, DropDown, LevelMeter, MicrophoneWidget, Segmented},
    window::PlatformCapability,
};
use azul_appkit::{
    help::with_help,
    l10n::{self, and_list, label, t, t_args, t_text, Arg},
    ui::{self as kit, AppSection},
};
use azul_room_core::posting::{RoomLine, Standing, WayOut};

use crate::{
    ids,
    device_state::DeviceState,
    direct,
    nav,
    tiles::{self, TileKind},
    ui_parts::{Ground, PAGE_GROUND},
};

// ==== The view model: what the window shows, made by the app from its state ====

/// Which screen the window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UiScreen {
    /// The start screen: new meeting, join with a link, the meeting server, "Your rooms".
    Lobby,
    /// A room outside a call: its chat, its members and their safety codes.
    Room,
    /// A meeting found or made, not joined yet: the preview and "Join now".
    Waiting,
    Call,
    Settings,
    /// Settings > Meetings > "Direct call...": this computer's address, the Call field, the
    /// recent calls.
    Direct,
}

/// One tile: a participant's camera or shared screen.
#[derive(Debug, Clone)]
pub(crate) struct TileView {
    /// This side's own camera or screen (a local preview).
    pub me: bool,
    /// Whose picture it is: its key and kind.
    pub tile: tiles::Tile,
    pub name: String,
    /// The marker of the image node a remote stream's pictures go into (`tile_marker`); `None`
    /// while no stream of it arrives (the tile shows the person's initials).
    pub marker: Option<String>,
    pub muted: bool,
    pub speaking: bool,
    /// Their hand is up.
    pub hand: bool,
    /// A made-up picture a scenario shows in place of the stream.
    pub still: Option<ImageRef>,
}

impl TileView {
    /// Camera or shared screen.
    pub(crate) const fn kind(&self) -> TileKind {
        self.tile.kind
    }

    /// The tile is filled by a picture (else it is the person's round face, or words, on a ground).
    pub(crate) fn shows_picture(&self, view: &CallView) -> bool {
        self.still.is_some()
            || self.kind() == TileKind::Screen
            || if self.me { view.cam && !camera_refused(view) } else { self.marker.is_some() }
    }
}

/// One row of the people panel.
#[derive(Debug, Clone)]
pub(crate) struct PersonView {
    /// The person's key in the call, once they are connected: what a pin names.
    pub key: Option<u64>,
    /// Their hand is up.
    pub hand: bool,
    pub name: String,
    /// This side (shown as "<name> (you)").
    pub me: bool,
    /// "connected", "connecting", "you" ...
    pub status: String,
    pub muted: bool,
    pub deafened: bool,
    pub speaking: bool,
    /// The safety code of the person's device (CRYPTO.md section 3), when known.
    pub code: Option<String>,
    /// In a direct call: the safety words between this side and the person, in blocks (`code_blocks::words_text`).
    pub words: Option<String>,
    /// The user compared it and marked the device verified.
    pub verified: bool,
    /// Whether the person is here (in the call) or on the way into it; `None`: waiting.
    pub presence: Option<nav::Presence>,
}

/// One message of the chat panel.
#[derive(Debug, Clone)]
pub(crate) struct ChatLine {
    pub name: String,
    pub text: String,
    pub mine: bool,
    /// Where this side's own message stands.
    pub standing: Standing,
    /// When it was written, ms since 1970, and as the window says it: "21:14", "20 Dec, 21:14".
    pub at: u64,
    pub when: String,
}

/// How long one person's messages stand under one name and one time.
const GROUP_MS: u64 = 5 * 60_000;

/// Whether `line` begins a group after `before`: somebody else, or the same person a while later.
#[must_use]
pub(crate) fn begins_group(before: Option<&ChatLine>, line: &ChatLine) -> bool {
    before.is_none_or(|b| {
        (b.mine, b.standing) != (line.mine, line.standing)
            || (!line.mine && b.name != line.name)
            || line.at.abs_diff(b.at) >= GROUP_MS
    })
}

/// A room of the start screen's "Your rooms".
#[derive(Debug, Clone)]
pub(crate) struct RoomRow {
    /// The room id: the row's button opens its view.
    pub room: String,
    /// A chat room (else a meeting).
    pub chat: bool,
    /// "Chat room xq4-8kd-2nm", "xq4-8kd-2nm" (a meeting is its code alone).
    pub title: String,
    /// "3 members · Fri 9 Oct 2026, 16:00-17:00 · starts in 2 h".
    pub detail: String,
    /// The start of a meeting that is not over yet, seconds since 1970: the start page lists it first.
    pub next: Option<u64>,
    pub unread: usize,
}

/// A member, or a device knocking, as a room's lists show it.
#[derive(Debug, Clone)]
pub(crate) struct MemberRow {
    /// The room of the list (the row's buttons name it).
    pub room: String,
    pub device: String,
    pub name: String,
    /// Its safety code: what two people compare.
    pub code: String,
    pub verified: bool,
    /// This device.
    pub me: bool,
}

/// The room view: a room outside a call.
#[derive(Debug, Clone)]
pub(crate) struct RoomPage {
    /// "Chat room xq4-8kd-2nm".
    pub title: String,
    /// When a meeting is: "Fri 9 Oct 2026, 16:00-17:00 · starts in 2 h".
    pub times: Option<String>,
    /// The link others join with (with its invite secret).
    pub link: String,
    pub copied: bool,
    /// This device's safety code.
    pub my_code: String,
    /// Where this device stands: "End-to-end encrypted: ...", "Waiting for a member ...".
    pub status: String,
    pub members: Vec<MemberRow>,
    pub knocks: Vec<MemberRow>,
    /// This device is a member: "Join call" works.
    pub can_call: bool,
    /// Who is listed as a member and not accepted by this app, and why.
    pub not_accepted: Vec<(String, String)>,
    /// What is told of the messages this device cannot read.
    pub unopened: Vec<String>,
    /// "Room key 3, on the devices of 2 members"
    pub key_line: String,
    /// The notes of the room: whether they are being written, how it went, and their first lines.
    pub notes: crate::write_notes::View,
    /// The recordings of the room on this device, the newest first.
    pub recordings: Vec<crate::record_run::Kept>,
}

/// One section of the statistics panel: a title and its lines.
#[derive(Debug, Clone)]
pub(crate) struct StatSection {
    pub title: String,
    pub lines: Vec<String>,
}

/// What the side panel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PanelView {
    People,
    Chat,
    Tools,
    Statistics,
    Closed,
}

/// The start screen's form.
#[derive(Debug, Clone)]
pub(crate) struct LobbyView {
    pub opening: bool,
    /// The meetings service answered its last check. The start screen says only when it did
    /// not; its address and status are in Settings > Meetings.
    pub server_ok: bool,
    /// The meetings service is being asked for the first time (the window opened first).
    pub server_pending: bool,
    /// No meetings service is set at all.
    pub server_unset: bool,
    pub join_text: String,
    /// The "Schedule" form: the start (local time) and the minutes.
    pub schedule_start: String,
    pub schedule_minutes: String,
    /// The rooms this device is in, the newest first.
    pub rooms: Vec<RoomRow>,
    /// This device's identity is loaded: rooms can be made and joined.
    pub identity_ready: bool,
    /// The identity is not loaded and the keyring was not asked: the start reads nothing, and the
    /// person's "Unlock key" does.
    pub key_waiting: bool,
}

/// The meeting the waiting room is about.
#[derive(Debug, Clone)]
pub(crate) struct WaitingView {
    /// The meeting's code (`abc-defg-hij`); empty when the meeting server gave none.
    pub code: String,
    /// The link others join with.
    pub link: String,
    /// "Copy link" was clicked.
    pub copied: bool,
    /// This side just made the meeting: "Start meeting" rather than "Join now".
    pub created: bool,
    /// Who is in the meeting already (the meeting server's list, read every 2 seconds while
    /// waiting); `None` until the first answer.
    pub people: Option<Vec<String>>,
    /// When the meeting is: "Fri 9 Oct 2026, 16:00-17:00 · starts in 25 min".
    pub times: Option<String>,
    /// Joined with only the code: `Some(false)` "Ask to join", `Some(true)` asked, waiting to be
    /// let in; `None` with the link.
    pub knock: Option<bool>,
    /// The meeting was made here because no meetings service answered: the waiting room says
    /// so and offers "Retry".
    pub local: bool,
}

/// What the settings sections and the device pickers show.
#[derive(Debug, Clone)]
pub(crate) struct SettingsView {
    pub mics: Vec<String>,
    pub mic_choice: usize,
    /// The microphone that is captured, by name; empty: the system's own.
    pub mic_name: String,
    pub speakers: Vec<String>,
    pub speaker_choice: usize,
    pub cameras: Vec<String>,
    pub camera_choice: usize,
    /// `QUALITY_LABELS` index.
    pub quality: usize,
    /// This side's own picture is mirrored.
    pub mirror: bool,
    /// A meeting is joined with the microphone off, with the camera off.
    pub join_muted: bool,
    pub join_camera_off: bool,
    /// Calls, people asking to join and messages are system notifications.
    pub notifications: bool,
    /// The meetings service in use, or "none set": shown while it cannot be changed.
    pub server: String,
    /// The meetings service field as typed, what its last check said, whether it answered,
    /// whether none is set.
    pub server_text: String,
    pub server_status: String,
    pub server_ok: bool,
    pub server_unset: bool,
    /// The meetings service and the relay may be changed: outside a meeting, the waiting room
    /// and a room view (a new relay binds the iroh endpoint anew, which would cut every peer off).
    pub server_editable: bool,
    /// The relay picked: an index into `rooms::RelayChoice::ALL` ("Custom" also while its
    /// address is still being typed).
    pub relay_choice: usize,
    /// Whether Azlin's own relay answers: it is offered then.
    pub azlin_relay: crate::rooms::AzlinRelay,
    /// No relay is used this run (`--relay off`, or a meetings service on this computer).
    pub relay_off: bool,
    /// The custom relay field as typed, and why what was typed is no relay address.
    pub relay_text: String,
    pub relay_status: String,
    /// The relay in use in words, shown while it cannot be changed.
    pub relay_shown: String,
    pub name: String,
    /// Where a meeting's files (its recording, later) go: `<data root>/meet/<meeting>/`, or why
    /// none are kept.
    pub recordings: String,
    /// This device: its safety code and where its key lives.
    pub identity: String,
    /// The On-device AI page's state (azlin-appkit `ai_page`): the models, their downloads, the two settings.
    pub ai: RefAny,
    /// "Let others transcribe my voice".
    pub transcribe_me: bool,
}

/// Everything the window shows.
#[derive(Debug, Clone)]
pub(crate) struct CallView {
    /// The room view of the open room.
    pub room_page: Option<RoomPage>,
    /// The devices knocking at the call's room (the people panel lets them in).
    pub knocks: Vec<MemberRow>,
    /// Over the chat: "End-to-end encrypted".
    pub chat_note: String,
    /// The room of the chat and what it says over the message field.
    pub chat_lines_over: (String, Vec<RoomLine>),
    pub screen: UiScreen,
    /// One line under the title: what the meeting server said, why nothing can be reached.
    pub notice: String,
    pub name: String,
    pub lobby: Option<LobbyView>,
    pub waiting: Option<WaitingView>,
    pub stage: Option<TileView>,
    pub tiles: Vec<TileView>,
    pub panel: PanelView,
    pub people: Vec<PersonView>,
    pub chat: Vec<ChatLine>,
    pub chat_unread: u32,
    pub chat_draft: String,
    pub stats: Vec<StatSection>,
    /// The meeting's link (empty outside a meeting-server room) and whether it was copied.
    pub link: String,
    pub copied: bool,
    pub mic: bool,
    pub cam: bool,
    pub screen_on: bool,
    pub deafened: bool,
    /// A call goes on, whatever screen shows (the settings stand over it).
    pub in_call: bool,
    /// The camera is on, but nobody shows it, so nothing is encoded or sent.
    pub cam_culled: bool,
    pub speaker_view: bool,
    /// The microphone is the test tone, so no `MicrophoneWidget` is mounted.
    pub tone_mic: bool,
    /// The camera and the screen share are test patterns, so no capture widget is mounted.
    pub pattern_video: bool,
    /// What this device's camera does: a refusal is told on the own tile (which mounts no capture widget then), and every trouble on the
    /// tile, on its button and in its menu.
    pub camera: DeviceState,
    /// What this device's microphone does: a refusal is told on the level meter, every trouble on its button and in its menu.
    pub microphone: DeviceState,
    /// A still of the test pattern: this side's own camera tile and the waiting room's preview
    /// show it where a camera would show its picture.
    pub pattern_still: Option<ImageRef>,
    /// This side's own camera is shown mirrored.
    pub mirror: bool,
    /// The renditions of the camera and of the screen someone shows: one capture consumer each.
    pub camera_renditions: Vec<u16>,
    pub screen_renditions: Vec<u16>,
    pub mic_level: f32,
    /// Show the "Drop a video packet" button (`AZMEET_TEST_PATTERN=1`).
    pub video_debug: bool,
    /// What the sound check does now, and how the last one ended (empty while none did).
    pub sound_check: SoundCheckState,
    pub sound_check_note: String,
    pub settings: SettingsView,
    /// The direct-call screen.
    pub direct: DirectView,
    /// A direct call coming in: the prompt over every screen.
    pub incoming: Option<IncomingView>,
    /// What the window keeps besides: the form it is laid out for.
    pub frame: FrameView,
    /// What the call's window keeps besides the call: the menu that is open, the pin, the hand, the reactions.
    pub call: StageView,
    pub room_title: Option<String>,
    /// How strong the link is (the status slot's pie).
    pub link_strength: nav::Strength,
    /// The transcript of the call: the button, the banner, the question of the room.
    pub transcribe: crate::transcribe::View,
    /// Who records, and what this person said to it.
    pub recording: crate::record_run::View,
}

/// The battery, for the statistics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BatteryView {
    pub percent: u8,
    pub charging: bool,
}

/// The form of the window.
#[derive(Debug, Clone)]
pub(crate) struct FrameView {
    /// Desktop or phone: `AZMEET_FORM`, else asked of the window.
    pub form: azul::widgets::FormFactor,
}

/// What the call's window keeps besides the call (`call_ui::CallUi`), and what the start page and a room's page have open.
#[derive(Debug, Clone, Default)]
pub(crate) struct StageView {
    pub popup: Option<crate::call_ui::Popup>,
    pub hover: Option<tiles::Tile>,
    pub pinned: Option<u64>,
    pub hand: bool,
    pub reactions: Vec<crate::call_ui::Flying>,
    /// The last lines of the transcript this device writes: who, what.
    pub captions: Vec<(String, String)>,
    /// The controls are faded.
    pub idle: bool,
    /// The people panel shows the safety codes, in a direct call the safety words.
    pub codes: bool,
    pub fullscreen: bool,
    /// The time: "21:14".
    pub clock: String,
    /// The day: "Mon 21 Dec".
    pub day: String,
    /// The start page's form for a meeting at a set time is open.
    pub scheduling: bool,
    /// The room page's facts stand at its side.
    pub facts: bool,
    /// The displays to choose from, and the one that is shared.
    pub displays: Vec<(u32, String)>,
    pub share_display: Option<u32>,
    /// "Leave room" was pressed once: it asks.
    pub leaving: bool,
}

/// The direct-call screen's facts (`direct_call::view`).
#[derive(Debug, Clone, Default)]
pub(crate) struct DirectView {
    /// This computer's address in the form chosen, and how a caller gets here by it.
    pub address: direct::OwnAddress,
    /// Why the form cannot be changed now (a key of the texts): its name stands there instead of the switch.
    pub form_fixed: Option<&'static str>,
    /// "Copy" was clicked for it.
    pub copied: bool,
    /// The Call field as typed.
    pub call_text: String,
    /// A call is being made: Cancel stands where Call stood.
    pub calling: bool,
    /// The line under the Call field: dialing, ringing with the safety words, or how the last
    /// call ended; empty for nothing.
    pub status: String,
    /// The recent direct calls, newest first.
    pub recents: Vec<RecentRow>,
    /// The recordings of the direct calls on this device, the newest first.
    pub recordings: Vec<crate::record_run::Kept>,
    /// The notes from the transcript of the direct calls.
    pub notes: crate::write_notes::View,
}

/// One recent direct call.
#[derive(Debug, Clone)]
pub(crate) struct RecentRow {
    pub name: String,
    /// What "Call" dials again.
    pub address: String,
    /// When, as people say it.
    pub when: String,
    /// This side called.
    pub outgoing: bool,
}

/// The prompt of a direct call coming in, of one more person whom somebody in the call brings in, or of a relay that is not known here.
#[derive(Debug, Clone)]
pub(crate) struct IncomingView {
    pub name: String,
    /// The safety words, in blocks that part between blocks only (`code_blocks::words_text`); empty when a relay is asked about.
    pub words: String,
    pub comes: Comes,
    /// What the buttons answer.
    pub question: crate::direct::Question,
}

/// How the person of the prompt comes to this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Comes {
    /// They call.
    Calls,
    /// Somebody in the call, by this name, brings them in.
    BroughtBy(String),
    /// This computer wants to connect to them, through this relay, which is not known here.
    UsesRelay(String),
    /// The same for an address that has no name yet: the one of the view is empty.
    AddressUsesRelay(String),
}

impl IncomingView {
    /// The line that says what is asked: "Ben calls you directly", "Carl uses the relay relay.example.com. ...".
    pub(crate) fn headline(&self) -> String {
        match &self.comes {
            Comes::Calls => t_args("azmeet-direct-calls-you", &[("name", Arg::from(self.name.as_str()))]),
            Comes::BroughtBy(by) => {
                t_args("azmeet-direct-brings", &[("by", Arg::from(by.as_str())), ("name", Arg::from(self.name.as_str()))])
            }
            Comes::UsesRelay(relay) => {
                t_args("azmeet-direct-uses-relay", &[("name", Arg::from(self.name.as_str())), ("relay", Arg::from(relay.as_str()))])
            }
            Comes::AddressUsesRelay(relay) => t_args("azmeet-direct-address-uses-relay", &[("relay", Arg::from(relay.as_str()))]),
        }
    }

    /// The title of the dialog and of the notification.
    pub(crate) fn title(&self) -> &'static str {
        match self.comes {
            Comes::Calls => "azmeet-incoming-title",
            Comes::BroughtBy(_) | Comes::UsesRelay(_) | Comes::AddressUsesRelay(_) => "azmeet-direct-title",
        }
    }
}

/// What the sound check does now, as its buttons say it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SoundCheckState {
    Idle,
    /// Recording the test clip; the button counts the seconds down.
    Recording { seconds_left: u64 },
    PlayingClip,
    PlayingChime,
}

impl SoundCheckState {
    /// The microphone is recorded: it is mounted (and its meter shown) even while muted.
    pub(crate) fn records(self) -> bool {
        matches!(self, SoundCheckState::Recording { .. })
    }
}

/// The app's callbacks the window wires (all live in `lib.rs`).
pub(crate) struct Actions {
    pub mic: ButtonOnClickCallbackType,
    pub cam: ButtonOnClickCallbackType,
    pub share: ButtonOnClickCallbackType,
    pub deafen: ButtonOnClickCallbackType,
    pub view: ButtonOnClickCallbackType,
    pub leave: ButtonOnClickCallbackType,
    /// The gear: the settings page.
    pub settings: ButtonOnClickCallbackType,
    pub copy_link: ButtonOnClickCallbackType,
    pub drop_packet: ButtonOnClickCallbackType,
    pub chat_text: TextInputOnTextInputCallbackType,
    pub chat_key: TextInputOnVirtualKeyDownCallbackType,
    pub chat_send: ButtonOnClickCallbackType,
    /// The chat field lost the focus (a click on Send): the draft as the field holds it.
    pub chat_blur: TextInputOnFocusLostCallbackType,
    pub name_text: TextInputOnTextInputCallbackType,
    /// The name field lost the focus: the name is written.
    pub name_blur: TextInputOnFocusLostCallbackType,
    pub server_text: TextInputOnTextInputCallbackType,
    pub server_key: TextInputOnVirtualKeyDownCallbackType,
    pub server_blur: TextInputOnFocusLostCallbackType,
    pub join_text: TextInputOnTextInputCallbackType,
    pub join: ButtonOnClickCallbackType,
    /// The waiting room's "Join now" / "Start meeting", and its Back.
    pub join_now: ButtonOnClickCallbackType,
    pub waiting_back: ButtonOnClickCallbackType,
    /// A meeting made here: ask the meetings service again.
    pub preview_retry: ButtonOnClickCallbackType,
    pub mic_choice: DropDownOnChoiceChangeCallbackType,
    pub speaker_choice: DropDownOnChoiceChangeCallbackType,
    pub camera_choice: DropDownOnChoiceChangeCallbackType,
    pub quality: DropDownOnChoiceChangeCallbackType,
    pub mirror: CheckBoxOnToggleCallbackType,
    pub join_muted: CheckBoxOnToggleCallbackType,
    pub join_camera_off: CheckBoxOnToggleCallbackType,
    pub notifications: CheckBoxOnToggleCallbackType,
    /// A key pressed anywhere in the window (the kit's keys, then the call's shortcuts).
    pub key: CallbackType,
    /// The system answered a permission request (the camera, the microphone).
    pub permission: CallbackType,
    /// "Open settings" beside a refused camera and a refused microphone: the system's page of that permission.
    pub open_camera_settings: ButtonOnClickCallbackType,
    pub open_microphone_settings: ButtonOnClickCallbackType,
    /// The keyring answered (a window event): this device's identity.
    pub keyring: CallbackType,
    /// The start screen: Retry (the meeting server), "New chat room", "Schedule" and its fields.
    pub retry_server: ButtonOnClickCallbackType,
    pub schedule: ButtonOnClickCallbackType,
    pub schedule_start: TextInputOnTextInputCallbackType,
    pub schedule_minutes: TextInputOnTextInputCallbackType,
    /// The room view: Back, "Leave room", "Copy link" ("Join call" is `ui_frame::go_room_call`).
    pub room_back: ButtonOnClickCallbackType,
    pub room_leave: ButtonOnClickCallbackType,
    pub room_copy: ButtonOnClickCallbackType,
    /// "Admit" beside a knock, "Verified" beside a member (`RowClick`: `<room> <device>`).
    pub admit: ButtonOnClickCallbackType,
    pub verify: ButtonOnClickCallbackType,
    /// A button of the lines over the message field.
    pub way_out: ButtonOnClickCallbackType,
    /// The sound check: "Test speakers" and "Record a test clip" (a click while it records or
    /// plays the clip back stops it).
    pub test_speakers: ButtonOnClickCallbackType,
    pub test_mic: ButtonOnClickCallbackType,
    /// The start screen's "Connection settings": Settings > Meetings.
    pub connection_settings: ButtonOnClickCallbackType,
    /// The start screen's "Unlock key": the keyring is asked for it.
    pub unlock_key: ButtonOnClickCallbackType,
    /// Settings > Meetings: the relay's choice, and the custom relay's field.
    pub relay_choice: DropDownOnChoiceChangeCallbackType,
    pub relay_text: TextInputOnTextInputCallbackType,
    pub relay_key: TextInputOnVirtualKeyDownCallbackType,
    pub relay_blur: TextInputOnFocusLostCallbackType,
    /// Direct calls: Settings > Meetings' "Direct call...", the screen's Back, the address form
    /// and Copy, the Call field, Call, a recent call's Call (`RowClick`: its address), Cancel,
    /// and the prompt's Accept and Decline.
    pub direct_open: ButtonOnClickCallbackType,
    pub direct_back: ButtonOnClickCallbackType,
    pub direct_form: SegmentedOnChangeCallbackType,
    pub direct_copy: ButtonOnClickCallbackType,
    pub direct_text: TextInputOnTextInputCallbackType,
    pub direct_call: ButtonOnClickCallbackType,
    pub direct_recent: ButtonOnClickCallbackType,
    pub direct_cancel: ButtonOnClickCallbackType,
    pub direct_accept: ButtonOnClickCallbackType,
    pub direct_decline: ButtonOnClickCallbackType,
    /// The transcript: the button of the bar and of the tools, the answers to the room's question, the setting "Let others
    /// transcribe my voice", and the room view's "Write notes".
    pub transcribe: ButtonOnClickCallbackType,
    pub transcribe_allow: ButtonOnClickCallbackType,
    pub transcribe_decline: ButtonOnClickCallbackType,
    pub transcribe_me: CheckBoxOnToggleCallbackType,
    pub write_notes: ButtonOnClickCallbackType,
}

// ==== Styles: structure and the few colours of their own (video tiles are dark in both modes) ====

/// The window's body: the screen fills it. Its colours are `ui_frame`'s: the system's, or the stage's in a call.
pub(crate) const BODY: &str = "display: flex; flex-direction: column; height: 100%; margin: 0px; font-family: sans-serif;";
/// A screen that fills the window: a column.
pub(crate) const PAGE: &str = "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px;";
/// The line that says what the meeting server said.
pub(crate) const TOP_BAR: &str = "display: flex; flex-direction: row; align-items: center; justify-content: center; padding: 2px 16px;";
/// The notice in it.
pub(crate) const NOTICE: &str = "min-width: 0px; padding-right: 8px; font-size: 0.8125rem; color: \
                      system:secondary-text; text-align: center;";
/// A side-panel column that scrolls.
pub(crate) const PANEL_SCROLL: &str = "display: flex; flex-direction: column; flex-grow: 1; min-height: \
                            0px; overflow-y: auto; padding: 8px;";
/// A secondary line of text.
pub(crate) const SECONDARY: &str = "font-size: 0.75rem; color: system:secondary-text;";
/// A section title in a side panel or a column.
pub(crate) const SECTION_TITLE: &str = "font-size: 0.75rem; font-weight: bold; color: \
                             system:secondary-text; margin: 10px 0px 4px 0px;";
/// One line of the statistics: wraps, never widens the panel.
const STAT_LINE: &str = "font-size: 0.75rem; padding: 1px 0px; min-width: 0px;";
/// A row of controls.
pub(crate) const ROW: &str = "display: flex; flex-direction: row; align-items: center; min-width: 0px;";
/// A field of a settings row (and of the waiting room's card): as wide as its place up to a comfortable length. A phone stacks the
/// row's label over its control and shrink-wraps the control, so a field was as wide as what it held ("Guest" in a box of five
/// letters, the service's address cut at its last character).
pub(crate) const FIELD_WIDTH: &str = "width: 100%; max-width: 480px; box-sizing: border-box; min-width: 0px;";
/// A field that fills its row from a zero basis, so its width never follows what is typed.
pub(crate) const ROW_FIELD: &str = "flex-grow: 1; flex-shrink: 1; flex-basis: 0px; min-width: 0px; \
                         margin-right: 6px;";
/// The start screen's card, beside the device preview (under it in a narrow window).
pub(crate) const CARD: &str = "display: flex; flex-direction: column; flex-grow: 0; flex-shrink: 1; \
                    flex-basis: 380px; min-width: 280px; max-width: 440px; margin: 0px 12px;";
/// The body of a page whose cards stand side by side, one over the other in a narrow window.
pub(crate) const WAITING_BODY: &str = "display: flex; flex-direction: row; flex-wrap: wrap; justify-content: \
                            center; align-items: flex-start; flex-grow: 1; min-height: 0px; \
                            overflow-y: auto; padding: 24px 16px;";
/// A button's data for a row (a room of the list, a member, a knock): the app and the row's key.
fn row_data(data: &RefAny, key: String) -> RefAny {
    RefAny::new(crate::RowClick {
        app: data.clone(),
        key,
    })
}

/// A DOM id of `prefix` and the first `len` characters of `key` (a room id, a device id).
fn keyed_id(prefix: &str, key: &str, len: usize) -> AzString {
    let tail: String = key.chars().take(len).collect();
    AzString::from(format!("{prefix}{tail}").as_str())
}

/// How many characters of a device id its buttons' ids carry.
const DEVICE_ID_CHARS: usize = 16;

/// The camera the screen shows is refused by the system (the own tile says so).
pub(crate) fn camera_refused(view: &CallView) -> bool {
    view.cam && !view.pattern_video && view.camera == DeviceState::NotAllowed
}

/// The microphone whose level the screen shows is refused by the system (the meter says so).
pub(crate) fn mic_refused(view: &CallView) -> bool {
    view.microphone == DeviceState::NotAllowed && !view.tone_mic && (view.mic || view.sound_check.records())
}

/// The line over the screen: what the meeting server said, why nothing can be reached; a refusal of
/// the camera or the microphone puts "Open settings" before it (a refused permission is not asked
/// again: the system's page is the way back). `None` when there is nothing to say.
pub(crate) fn notice_bar(view: &CallView, data: &RefAny, actions: &Actions) -> Option<Dom> {
    let open = if camera_refused(view) {
        Some(actions.open_camera_settings)
    } else if mic_refused(view) {
        Some(actions.open_microphone_settings)
    } else {
        None
    };
    // the start screen says that no meetings service is set on its own line, beside the button that sets it
    let said_below = view.lobby.as_ref().is_some_and(|lobby| lobby.server_unset)
        && view.notice == l10n::t_text(&crate::data_tree::no_server_notice());
    let notice = if said_below { "" } else { view.notice.as_str() };
    if notice.is_empty() && open.is_none() {
        return None;
    }
    let mut bar = Dom::create_div()
        .with_id(ids::NOTICE_BAR)
        .with_css(TOP_BAR)
        .with_child(text(notice, &format!("{NOTICE} user-select: text;")));
    if let Some(callback) = open {
        bar = bar.with_child(
            Button::create(label("azmeet-open-settings"))
                .with_on_click(data.clone(), callback)
                .dom()
                .with_id(ids::PERMISSION_SETTINGS)
                .with_css("flex-shrink: 0; margin-right: 4px;"),
        );
    }
    Some(bar)
}

/// A `<span>` of `s` in `css`.
pub(crate) fn text(s: &str, css: &str) -> Dom {
    Dom::create_span_with_text(s).with_css(css)
}

/// Words with a name on one line of a narrow place, in `css`. The name gives way there (an ellipsis). The id that stands behind a name
/// in a direct call has a box of its own, which does not.
pub(crate) fn name_line(words: &str, css: &str) -> Dom {
    let gives_way = format!("{css} white-space: nowrap; overflow: hidden; text-overflow: ellipsis; min-width: 0px;");
    let Some((name, from_id)) = crate::direct::split_at_id(words) else {
        return text(words, &gives_way);
    };
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: baseline; gap: 4px; min-width: 0px;")
        .with_child(text(name, &gives_way))
        .with_child(text(from_id, &format!("{css} white-space: nowrap; flex-shrink: 0;")))
}

/// A strings vector.
fn strings(items: &[String]) -> StringVec {
    StringVec::from_vec(items.iter().map(|s| AzString::from(s.as_str())).collect())
}

// ==== The tiles' names ====

/// A tile's DOM id, for scripts: `__azmeet_tile_me_camera`, `__azmeet_tile_ben_screen` (the name
/// in lower case, every other character an underscore; [`ids::TILE_PREFIX`]).
pub(crate) fn tile_id(t: &TileView) -> String {
    let who = if t.me {
        String::from("me")
    } else {
        id_of(&t.name)
    };
    let kind = match t.kind() {
        TileKind::Camera => "camera",
        TileKind::Screen => "screen",
    };
    format!("{}{who}_{kind}", ids::TILE_PREFIX)
}

/// `name` as a part of a DOM id: lower case, every character but a letter or digit an underscore.
pub(crate) fn id_of(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' })
        .collect()
}

/// Another person's name as the window shows it: as they gave it, the nameless one's
/// ([`crate::chatroom::GUEST`]) in the window's language.
pub(crate) fn person_name(name: &str) -> String {
    if name == crate::chatroom::GUEST {
        t("azmeet-guest")
    } else {
        name.to_string()
    }
}

/// A person's name as the window shows it: this side's own with "(you)" after it.
pub(crate) fn shown_name(name: &str, me: bool) -> String {
    let name = person_name(name);
    if me {
        t_args("azmeet-you-name", &[("name", Arg::from(name))])
    } else {
        name
    }
}

/// The name on a tile: "Ada", "You", "Ada's screen", "Your screen".
pub(crate) fn tile_name(t: &TileView) -> String {
    match t.kind() {
        TileKind::Camera if t.me => l10n::t("azmeet-you"),
        TileKind::Camera => person_name(&t.name),
        TileKind::Screen if t.me => l10n::t("azmeet-your-screen"),
        TileKind::Screen => t_args("azmeet-their-screen", &[("name", Arg::from(person_name(&t.name)))]),
    }
}

/// What a screen reader reads of a tile: "Ada", "Ada · muted", "Ada's screen", "Your screen".
pub(crate) fn tile_label(t: &TileView) -> String {
    let mut label = match t.kind() {
        TileKind::Camera => shown_name(&t.name, t.me),
        TileKind::Screen if t.me => l10n::t("azmeet-your-screen"),
        TileKind::Screen => t_args("azmeet-their-screen", &[("name", Arg::from(person_name(&t.name)))]),
    };
    if t.muted && t.kind() == TileKind::Camera {
        label.push_str(" · ");
        label.push_str(&l10n::t("azmeet-tile-muted"));
    }
    label
}

// ==== The people, the chat, the statistics ====

/// A person's row: the initials, the name and what lies under it.
pub(crate) const PERSON_ROW: &str =
    "display: flex; flex-direction: row; align-items: center; padding: 4px 0px;";
/// The name column of a person's row.
pub(crate) const PERSON_TEXT: &str = "display: flex; flex-direction: column; flex-grow: 1; min-width: 0px; \
                           margin-left: 8px;";

/// A device asking to join, on `g`: its name, its safety code (compare it before letting it in), "Admit", and a cross that puts it
/// aside.
pub(crate) fn knock_row(g: &Ground, k: &MemberRow, data: &RefAny, actions: &Actions) -> Dom {
    let row = row_data(data, format!("{} {}", k.room, k.device));
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; gap: 4px; padding: 4px 0px;")
        .with_child(crate::ui_parts::face(&k.name, 34.0))
        .with_child(
            Dom::create_div()
                .with_css(PERSON_TEXT)
                .with_child(text(&person_name(&k.name), "font-size: 0.9375rem;"))
                .with_child(crate::code_blocks::labelled(g, &k.code)),
        )
        .with_child(crate::ui_parts::small_pill(
            g,
            keyed_id(ids::ADMIT_PREFIX, &k.device, DEVICE_ID_CHARS),
            &t("azmeet-admit"),
            true,
            &row,
            actions.admit,
        ))
        .with_child(crate::ui_parts::icon_button(
            g,
            g.ink,
            keyed_id(ids::REFUSE_PREFIX, &k.device, DEVICE_ID_CHARS),
            "close",
            &t("azmeet-dismiss"),
            &row,
            crate::call_ui::on_refuse,
        ))
}

/// A member of the room view's list: its name, its safety code, and "verified" or the button
/// that marks it so once the user compared the code.
pub(crate) fn member_row(m: &MemberRow, data: &RefAny, actions: &Actions) -> Dom {
    let mut column = Dom::create_div()
        .with_css(PERSON_TEXT)
        .with_child(text(&shown_name(&m.name, m.me), "font-size: 0.875rem;"))
        .with_child(crate::code_blocks::labelled(&PAGE_GROUND, &m.code));
    if !m.me && !m.verified {
        // under the code it is about, not beside it: the words are long in German
        column = column.with_child(
            Button::create(label("azmeet-mark-verified"))
                .with_on_click(row_data(data, format!("{} {}", m.room, m.device)), actions.verify)
                .dom()
                .with_id(keyed_id(ids::VERIFY_PREFIX, &m.device, DEVICE_ID_CHARS))
                .with_css("flex-shrink: 0; align-self: flex-start; margin-top: 2px;"),
        );
    }
    let mut row = Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: flex-start; padding: 6px 0px;")
        .with_child(crate::ui_parts::face(&m.name, 32.0))
        .with_child(column);
    if m.verified {
        row = row.with_child(Badge::create(label("azmeet-badge-verified")).dom().with_css("flex-shrink: 0;"));
    }
    row
}

/// The chat on `g`: the messages, oldest first, over the field and its Send button. What one person wrote in a row stands under one
/// name and one time.
pub(crate) fn chat(g: &Ground, view: &CallView, data: &RefAny, actions: &Actions) -> Dom {
    let mut messages = Dom::create_div()
        .with_css(
            format!(
                "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; overflow-y: auto; padding: 4px 18px 12px 18px; {}",
                g.bars
            )
            .as_str(),
        )
        .with_id(ids::CHAT_MESSAGES);
    let newest = view.chat.len().saturating_sub(1);
    if !view.chat_note.is_empty() {
        messages = messages.with_child(text(&view.chat_note, &format!("{} margin-bottom: 6px;", g.note())));
    }
    if view.chat.is_empty() {
        messages = messages.with_child(text(&t("azmeet-no-messages"), &g.note()));
    }
    let mut before: Option<&ChatLine> = None;
    for (i, line) in view.chat.iter().enumerate() {
        let mut row = Dom::create_div().with_css("display: flex; flex-direction: column; flex-shrink: 0; padding-top: 4px; min-width: 0px;");
        // a line keeps its node while others follow it: the newest one is mounted once, when it comes
        row = row.with_key(AzString::from(format!("azmeet_chat_line_{i}_{}", line.at).as_str()));
        if i == newest {
            row = row.with_callback(
                EventFilter::Component(ComponentEventFilter::AfterMount),
                data.clone(),
                crate::controls::on_newest_line,
            );
        }
        if begins_group(before, line) {
            let who = match (line.mine, line.standing) {
                (true, Standing::OnItsWay) => t("azmeet-you-sending"),
                (true, Standing::NotSent(_)) => format!("{} · {}", t("azmeet-you"), t("azmeet-not-sent")),
                (true, Standing::Sent) => t("azmeet-you"),
                (false, _) => person_name(&line.name),
            };
            row = row.with_child(
                Dom::create_div()
                    .with_css("display: flex; flex-direction: row; align-items: baseline; gap: 8px; margin-top: 10px; min-width: 0px;")
                    .with_child(text(&who, "font-size: 0.875rem; font-weight: bold; min-width: 0px; overflow-wrap: anywhere;"))
                    .with_child(text(&line.when, &format!("font-size: 0.75rem; color: {}; white-space: nowrap; flex-shrink: 0;", g.quiet))),
            );
        }
        messages = messages.with_child(row.with_child(text(&line.text, "font-size: 0.9375rem; overflow-wrap: anywhere; user-select: text;")));
        before = Some(line);
    }
    let field = crate::ui_parts::round_field(g, TextInput::create(), 42)
        .with_text(view.chat_draft.as_str())
        .with_placeholder(label("azmeet-message-everyone"))
        .with_on_text_input(data.clone(), actions.chat_text)
        .with_on_virtual_key_down(data.clone(), actions.chat_key)
        .with_on_focus_lost(data.clone(), actions.chat_blur)
        .dom()
        .with_css(ROW_FIELD)
        .with_id(ids::CHAT_FIELD);
    let send = crate::ui_parts::icon_button(g, g.accent, ids::CHAT_SEND, "send", &t("azmeet-send"), data, actions.chat_send);
    let mut talk = Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px;")
        .with_child(messages);
    if let Some(lines) = room_lines(g, &view.chat_lines_over, data, actions) {
        talk = talk.with_child(lines);
    }
    talk.with_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; align-items: center; flex-shrink: 0; padding: 8px 8px 12px 16px;")
                .with_child(field)
                .with_child(send),
        )
}

/// The statistics: one titled section per subject, every line wrapping inside the panel.
pub(crate) fn statistics(g: &Ground, view: &CallView) -> Dom {
    let mut panel = Dom::create_div()
        .with_css(format!("{PANEL_SCROLL} {} user-select: text;", g.bars).as_str())
        .with_id(ids::STATISTICS);
    for section in &view.stats {
        panel = panel.with_child(text(&section.title, &g.heading()));
        if section.lines.is_empty() {
            panel = panel.with_child(text(&t("azmeet-nothing-yet"), &g.note()));
        }
        for line in &section.lines {
            panel = panel.with_child(text(line, STAT_LINE));
        }
    }
    panel
}

/// A link and its button ("Copy link", "Share link" on a phone, `share`): the link gives way (an ellipsis), the button keeps its
/// one line.
pub(crate) fn link_row_with(
    link: &str,
    copied: bool,
    data: &RefAny,
    action: ButtonOnClickCallbackType,
    id: AzString,
    share: bool,
) -> Dom {
    Dom::create_div()
        .with_css(ROW)
        .with_child(text(
            link,
            "font-size: 0.75rem; flex-grow: 1; min-width: 0px; overflow: hidden; white-space: \
             nowrap; text-overflow: ellipsis; user-select: text;",
        ))
        .with_child(
            Button::create(label(crate::share::link_button_key(copied, share)))
                .with_on_click(data.clone(), action)
                .dom()
                .with_id(id)
                .with_css("flex-shrink: 0;"),
        )
}

/// The facts of the open room: how this device stands in it, when it is, and its link
/// with "Copy link" ("Share link" on a phone, `share`), then Write notes and Leave room (in red).
pub(crate) fn room_facts(page: &RoomPage, data: &RefAny, actions: &Actions, share: bool, leaving: bool) -> Dom {
    let mut facts = Dom::create_div()
        .with_css("display: flex; flex-direction: column; gap: 6px; padding: 8px 14px; min-width: 0px;")
        .with_child(text(&page.status, "font-size: 0.875rem; overflow-wrap: anywhere;"));
    if let Some(times) = &page.times {
        facts = facts.with_child(text(times, "font-size: 0.8125rem;").with_id(ids::MEETING_TIMES));
    }
    let mut buttons = Dom::create_div().with_css("display: flex; flex-direction: row; flex-wrap: wrap; gap: 8px; margin-top: 4px;");
    buttons = buttons.with_child(notes_button(&page.notes, data, actions));
    // Leaving a room is for good (its chat goes with it): it asks.
    if leaving {
        buttons = buttons
            .with_child(text(&t("azmeet-leave-room-ask"), "font-size: 0.875rem; width: 100%; overflow-wrap: anywhere;"))
            .with_child(
                Button::with_type(label("azmeet-leave-room"), ButtonType::Danger)
                    .with_on_click(data.clone(), actions.room_leave)
                    .dom()
                    .with_id(ids::ROOM_LEAVE_NOW),
            )
            .with_child(
                Button::create(label("azmeet-direct-cancel"))
                    .with_on_click(data.clone(), crate::call_ui::on_leaving)
                    .dom(),
            );
    } else {
        buttons = buttons.with_child(
            Button::create(label("azmeet-leave-room"))
                .with_on_click(data.clone(), crate::call_ui::on_leaving)
                .dom()
                .with_id(ids::ROOM_LEAVE),
        );
    }
    let facts = facts
        .with_child(link_row_with(&page.link, page.copied, data, actions.room_copy, ids::ROOM_COPY, share))
        .with_child(buttons);
    with_notes(facts, &page.notes)
}

/// "Write notes". The notes are written after a call: while one is live, or while a run goes on, the button is off and says why.
fn notes_button(notes: &crate::write_notes::View, data: &RefAny, actions: &Actions) -> Dom {
    let mut button = Button::create(label("azmeet-write-notes")).with_on_click(data.clone(), actions.write_notes);
    if notes.blocked {
        button = button.with_disabled(label("azmeet-notes-after-call"));
    } else if notes.busy {
        button = button.with_disabled(label("azmeet-notes-writing"));
    }
    button.dom().with_id(ids::WRITE_NOTES)
}

/// `facts` with how the notes went, and their first lines.
fn with_notes(mut facts: Dom, notes: &crate::write_notes::View) -> Dom {
    if !notes.status.is_empty() {
        facts = facts.with_child(text(&notes.status, "font-size: 0.8125rem; overflow-wrap: anywhere;").with_id(ids::NOTES_STATUS));
    }
    if !notes.sent.is_empty() {
        facts = facts.with_child(text(&notes.sent, "font-size: 0.8125rem; overflow-wrap: anywhere;").with_id(ids::NOTES_SENT));
    }
    if !notes.problem.is_empty() {
        facts = facts.with_child(text(&notes.problem, "font-size: 0.8125rem; overflow-wrap: anywhere; user-select: text;").with_id(ids::NOTES_PROBLEM));
    }
    if !notes.excerpt.is_empty() {
        let mut excerpt = Dom::create_div()
            .with_id(ids::NOTES_EXCERPT)
            .with_css("display: flex; flex-direction: column; gap: 2px; padding-top: 4px; user-select: text;");
        for line in &notes.excerpt {
            let (words, look) = crate::write_notes::shown(line);
            excerpt = excerpt.with_child(text(&words, &format!("font-size: 0.8125rem; overflow-wrap: anywhere; {look}")));
        }
        facts = facts.with_child(excerpt);
    }
    facts
}

/// Behind the participants' (?): the room's members with their safety codes ("Mark verified") and,
/// when there are any, the devices asking to join ("Admit").
pub(crate) fn participants(page: &RoomPage, data: &RefAny, actions: &Actions) -> Dom {
    let mut members = Dom::create_div()
        .with_css("display: flex; flex-direction: column; max-width: 360px;")
        .with_id(ids::MEMBERS)
        .with_child(text(
            &t_args("azmeet-members-count", &[("count", Arg::from(page.members.len().to_string()))]),
            SECTION_TITLE,
        ));
    for m in &page.members {
        members = members.with_child(member_row(m, data, actions));
    }
    if !page.not_accepted.is_empty() {
        members = members.with_child(not_accepted_dom(&page.not_accepted));
    }
    if !page.knocks.is_empty() {
        members = members.with_child(knocks_dom(&PAGE_GROUND, &page.knocks, data, actions));
    }
    members
}

/// The most devices listed one by one that are not accepted: anybody with the link can add more.
const MAX_NOT_ACCEPTED: usize = 5;

/// The devices listed as members that this app does not accept, each with its reason.
fn not_accepted_dom(devices: &[(String, String)]) -> Dom {
    let mut list = Dom::create_div()
        .with_css("display: flex; flex-direction: column; gap: 4px; padding-top: 8px;")
        .with_id(ids::NOT_ACCEPTED)
        .with_child(text(&format!("{} · {}", t("azmeet-not-accepted"), devices.len()), SECTION_TITLE));
    for (name, why) in devices.iter().take(MAX_NOT_ACCEPTED) {
        list = list.with_child(text(&format!("{} · {why}", person_name(name)), SECONDARY));
    }
    list
}

/// What a room says over its message field, and the button that helps.
fn room_lines(g: &Ground, (room, lines): &(String, Vec<RoomLine>), data: &RefAny, actions: &Actions) -> Option<Dom> {
    if lines.is_empty() {
        return None;
    }
    let mut over = Dom::create_div()
        .with_css("display: flex; flex-direction: column; gap: 6px; flex-shrink: 0; padding: 4px 18px;")
        .with_id(ids::ROOM_LINES);
    for line in lines {
        let mut row = Dom::create_div()
            .with_css("display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; gap: 8px;")
            .with_child(text(&t_text(&line.text), &format!("{} min-width: 0px; overflow-wrap: anywhere;", g.note())));
        if let Some(way) = line.way_out {
            row = row.with_child(
                Button::create(label(way.key()))
                    .with_on_click(RefAny::new(crate::room_view::WayClick { app: data.clone(), room: room.clone(), way }), actions.way_out)
                    .dom()
                    .with_id(way_id(way))
                    .with_css("flex-shrink: 0;"),
            );
        }
        over = over.with_child(row);
    }
    Some(over)
}

fn way_id(way: WayOut) -> AzString {
    match way {
        WayOut::SendAgain => ids::SEND_AGAIN,
        WayOut::RegisterAgain => ids::REGISTER_AGAIN,
    }
}

/// The devices asking to join, each with its safety code and "Admit".
pub(crate) fn knocks_dom(g: &Ground, knocks: &[MemberRow], data: &RefAny, actions: &Actions) -> Dom {
    let mut list = Dom::create_div()
        .with_css("display: flex; flex-direction: column; ")
        .with_id(ids::KNOCKS)
        .with_child(text(&t("azmeet-asking-to-join"), &g.heading()));
    for k in knocks {
        list = list.with_child(knock_row(g, k, data, actions));
    }
    list
}

/// Behind the security (?): this device's safety code and how the room's key stands.
pub(crate) fn security(page: &RoomPage) -> Dom {
    let mut facts = Dom::create_div()
        .with_css("display: flex; flex-direction: column; gap: 4px; max-width: 360px;")
        .with_child(text(&t("azmeet-your-safety-code"), SECTION_TITLE))
        .with_child(
            crate::code_blocks::code_dom(&page.my_code, crate::code_blocks::OWN_REM, true).with_id(ids::MY_CODE),
        )
        .with_child(text(&t("azmeet-compare-codes"), SECONDARY))
        .with_child(text(&page.key_line, SECONDARY));
    for line in &page.unopened {
        facts = facts.with_child(text(line, SECONDARY));
    }
    facts
}

/// The microphone: a capture widget with no picture, 1 px.
pub(crate) fn microphone(view: &CallView, data: &RefAny) -> Dom {
    let device = view.settings.mic_name.as_str();
    MicrophoneWidget::create(AudioConfig {
        sample_rate: crate::MIC_RATE,
        channels: 1,
    })
    .with_device(AzString::from(device))
    .with_on_frame(data.clone(), crate::mic_on_frame)
    .dom()
    .with_css("width: 1px; height: 1px; overflow: hidden;")
    // another microphone is another node: the capture of the one before ends with its node
    .with_key(AzString::from(format!("azmeet-microphone-{device}")))
}

/// The capture widgets of the call that goes on behind the settings, 1 px and unseen: the widgets of the call's own screen are not
/// there then, and without these the others heard and saw nothing while this side was shown as unmuted. Nothing outside a call, and
/// no second microphone while the settings' sound check has its own.
pub(crate) fn media_behind(view: &CallView, data: &RefAny) -> Vec<Dom> {
    if !view.in_call || view.screen != UiScreen::Settings {
        return Vec::new();
    }
    let mut media = Vec::new();
    if view.mic && !view.tone_mic && !view.sound_check.records() {
        media.push(microphone(view, data));
    }
    let mut hidden = |kind: TileKind| {
        let tile = TileView {
            tile: tiles::Tile { key: 0, kind },
            me: true,
            name: view.name.clone(),
            marker: None,
            muted: !view.mic,
            speaking: false,
            hand: false,
            still: None,
        };
        media.push(
            Dom::create_div()
                .with_css("position: absolute; top: 0px; left: 0px; width: 1px; height: 1px; overflow: hidden;")
                .with_child(crate::ui_call::own_picture(view, &tile, data, crate::call_layout::Rect::new(0.0, 0.0, 1.0, 1.0))),
        );
    };
    if view.cam && !view.pattern_video && !camera_refused(view) {
        hidden(TileKind::Camera);
    }
    if view.screen_on && !view.pattern_video {
        hidden(TileKind::Screen);
    }
    media
}

/// "Mic level" and the bar that moves with it (ten times a second at most); a refused microphone
/// says so instead.
pub(crate) fn level_meter(view: &CallView, data: &RefAny) -> Dom {
    if mic_refused(view) {
        return Dom::create_div()
            .with_css(ROW)
            .with_child(text(&t("azmeet-mic-denied"), SECONDARY));
    }
    Dom::create_div()
        .with_css(ROW)
        .with_child(text(
            &t("azmeet-mic-level"),
            "font-size: 0.75rem; margin-right: 8px; white-space: nowrap;",
        ))
        .with_child(
            LevelMeter::create(view.mic_level)
                .with_accessibility_name(label("azmeet-microphone-level"))
                .dom()
                .with_css("flex-grow: 1; min-width: 40px;")
                .with_callback(
                    EventFilter::Component(ComponentEventFilter::AfterMount),
                    data.clone(),
                    crate::meter_mounted,
                )
                .with_callback(
                    EventFilter::Component(ComponentEventFilter::BeforeUnmount),
                    data.clone(),
                    crate::meter_unmounted,
                ),
        )
}

// ==== The controls bar ====

/// The microphone switch's label: what a click does.
pub(crate) fn mic_label(on: bool) -> String {
    t(if on { "azmeet-mute" } else { "azmeet-unmute" })
}

/// The camera switch's label: what a click does (and that nobody sees a camera that is on).
pub(crate) fn cam_label(on: bool, culled: bool) -> String {
    t(match (on, culled) {
        (true, true) => "azmeet-stop-video-unseen",
        (true, false) => "azmeet-stop-video",
        (false, _) => "azmeet-start-video",
    })
}

/// Whether this system can capture a screen to share (`PlatformCapability::screen_capture`).
pub(crate) fn can_share_screen() -> bool {
    PlatformCapability::screen_capture().available
}

/// A line that says something is wrong: flat's accent; flora's clay stone (its colour for a
/// problem, by day and by night).
pub(crate) const PROBLEM_LINE: &str = "font-size: 0.8125rem; color: system:accent; @theme(flora) { color: \
                            #7E4A42; @media (prefers-color-scheme: dark) { color: #B3837A; } }";

/// What the start screen says about the meetings service: nothing while it answers, else one
/// short line. The address, its check and Retry are in Settings > Meetings.
pub(crate) fn server_problem(lobby: &LobbyView) -> Option<String> {
    if lobby.server_unset {
        Some(t("azmeet-lobby-no-server"))
    } else if lobby.server_ok || lobby.server_pending {
        None
    } else {
        Some(t("azmeet-lobby-server-silent"))
    }
}

// ==== The waiting room ====

/// "Join now", or "Start meeting" for a meeting this side just made.
pub(crate) fn join_label(created: bool) -> String {
    t(if created { "azmeet-start-meeting" } else { "azmeet-join-now" })
}

/// The waiting room's button: [`join_label`], or with only the meeting's code (`knock`) "Ask to
/// join", and once asked "Waiting for admission...".
pub(crate) fn waiting_button_label(created: bool, knock: Option<bool>) -> String {
    match knock {
        Some(false) => t("azmeet-ask-to-join"),
        Some(true) => t("azmeet-waiting-let-in"),
        None => join_label(created),
    }
}

/// The most people the waiting room shows by face before "and N others".
pub(crate) const FACES: usize = 4;

/// Who is in the meeting already, as the waiting room says it: "No one else is here yet", "Ada
/// is in this meeting", "Ada and Ben are ...", "Ada, Ben and Cleo are ...", "Ada, Ben, Cleo and
/// 2 others are ...".
pub(crate) fn who_is_here(people: &[String]) -> String {
    let people: Vec<String> = people.iter().map(|name| person_name(name)).collect();
    let people = people.as_slice();
    let count = people.len();
    match people {
        [] => t("azmeet-nobody-here"),
        [one] => t_args("azmeet-one-here", &[("name", Arg::from(one))]),
        _ if count <= FACES => t_args("azmeet-many-here", &[("names", Arg::from(and_list(people.to_vec())))]),
        _ => {
            let mut names = people[..FACES - 1].to_vec();
            names.push(t_args("azmeet-others", &[("count", Arg::from((count - (FACES - 1)).to_string()))]));
            t_args("azmeet-many-here", &[("names", Arg::from(and_list(names)))])
        }
    }
}

/// The name others see (the waiting room, the settings' Meetings): taken as typed, written when
/// the field is left.
pub(crate) fn name_field(name: &str, data: &RefAny, actions: &Actions) -> Dom {
    crate::ui_parts::round_field(&PAGE_GROUND, TextInput::create(), 48)
        .with_text(name)
        .with_placeholder(label("azmeet-your-name"))
        .with_on_text_input(data.clone(), actions.name_text)
        .with_on_focus_lost(data.clone(), actions.name_blur)
        .dom()
        .with_css(FIELD_WIDTH)
        .with_id(ids::NAME)
}

// ==== The sound check ====

/// "Record a test clip", and while it runs what it does (a click then stops it).
pub(crate) fn record_label(state: SoundCheckState) -> String {
    match state {
        SoundCheckState::Recording { seconds_left } => t_args(
            "azmeet-test-mic-recording",
            &[("seconds", Arg::from(seconds_left.to_string()))],
        ),
        SoundCheckState::PlayingClip => t("azmeet-test-mic-playing"),
        SoundCheckState::Idle | SoundCheckState::PlayingChime => t("azmeet-test-mic"),
    }
}

/// "Test speakers", and while its sound plays that it does.
pub(crate) fn speakers_label(state: SoundCheckState) -> String {
    match state {
        SoundCheckState::PlayingChime => t("azmeet-test-speakers-playing"),
        _ => t("azmeet-test-speakers"),
    }
}

/// The line under the sound check's buttons: how the last check ended.
pub(crate) fn sound_check_note(outcome: crate::soundcheck::Outcome) -> String {
    use crate::soundcheck::Outcome;
    match outcome {
        Outcome::None => String::new(),
        Outcome::PlayedClip => t("azmeet-test-mic-done"),
        Outcome::PlayedChime => t("azmeet-test-speakers-done"),
        Outcome::Quiet => t("azmeet-test-mic-quiet"),
        Outcome::NoMicrophone => t("azmeet-test-mic-none"),
    }
}

/// The sound check: "Test speakers" and "Record a test clip" side by side, the line about the
/// last check under them. Each is primary while it runs.
/// On a page or in a call (`g`) the buttons are round-ended; the settings (`None`) have the theme's.
pub(crate) fn sound_check(g: Option<&Ground>, view: &CallView, data: &RefAny, actions: &Actions) -> Dom {
    let state = view.sound_check;
    let speakers_busy = state == SoundCheckState::PlayingChime;
    let mic_busy = matches!(state, SoundCheckState::Recording { .. } | SoundCheckState::PlayingClip);
    let button = |id: AzString, words: String, busy: bool, action: ButtonOnClickCallbackType| match g {
        Some(g) => crate::ui_parts::small_pill(g, id, &words, busy, data, action),
        None => Button::with_type(AzString::from(words), if busy { ButtonType::Primary } else { ButtonType::Default })
            .with_on_click(data.clone(), action)
            .dom()
            .with_id(id),
    };
    let mut check = Dom::create_div()
        .with_css("display: flex; flex-direction: column; min-width: 0px;")
        .with_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; gap: 8px; min-width: 0px;")
                .with_child(button(ids::TEST_SPEAKERS, speakers_label(state), speakers_busy, actions.test_speakers))
                .with_child(button(ids::TEST_MIC, record_label(state), mic_busy, actions.test_mic)),
        );
    if !view.sound_check_note.is_empty() {
        let note = g.map_or_else(|| SECONDARY.to_string(), Ground::note);
        check = check.with_child(text(&view.sound_check_note, &format!("margin-top: 4px; {note}")));
    }
    check
}

// ==== Direct calls ====

/// The size of one QR module on the direct-call screen, px.
const QR_MODULE: usize = 3;

/// The direct-call screen: this computer's address (as text to copy and as a QR code, in the
/// form chosen), the Call field, what the call does, the recent calls, Back.
pub(crate) fn direct_screen(view: &CallView, data: &RefAny, actions: &Actions) -> Dom {
    let d = &view.direct;
    let (chosen, note) = match d.address.reach {
        direct::Reach::Direct => (0, "azmeet-direct-with-addresses-note"),
        direct::Reach::ThroughRelay | direct::Reach::RelayAwaited => (1, "azmeet-direct-without-addresses-note"),
        direct::Reach::NoRelay => (1, "azmeet-direct-needs-relay"),
    };
    let address = match d.address.reach {
        direct::Reach::RelayAwaited => t("azmeet-direct-relay-awaited"),
        direct::Reach::Direct | direct::Reach::ThroughRelay | direct::Reach::NoRelay => d.address.text.clone(),
    };
    let forms = [t("azmeet-direct-with-addresses"), t("azmeet-direct-without-addresses")];
    let form = match d.form_fixed {
        None => Segmented::create(strings(&forms))
            .with_selected_index(chosen)
            .with_on_change(data.clone(), actions.direct_form)
            .dom()
            .with_id(ids::DIRECT_FORM),
        Some(why) => Dom::create_div()
            .with_css("display: flex; flex-direction: column;")
            .with_child(text(&forms[chosen], "font-size: 0.9375rem;"))
            .with_child(text(&t(why), &format!("white-space: normal; {SECONDARY}"))),
    };
    let mut card = Dom::create_div()
        .with_css(CARD)
        .with_id(ids::DIRECT)
        .with_child(with_help(text(&t("azmeet-direct-your-address"), SECTION_TITLE), "azmeet-direct-intro"))
        .with_child(form)
        .with_child(text(
            &t(note),
            &format!("margin: 4px 0px 6px 0px; white-space: normal; {SECONDARY}"),
        ))
        .with_child(
            Dom::create_div()
                .with_css(ROW)
                .with_child(
                    text(
                        &address,
                        "font-size: 0.75rem; flex-grow: 1; min-width: 0px; overflow: hidden; white-space: \
                         nowrap; text-overflow: ellipsis; margin-right: 6px;",
                    )
                    .with_id(ids::DIRECT_ADDRESS),
                )
                .with_child(
                    Button::create(label(if d.copied { "azmeet-copied" } else { "azmeet-direct-copy" }))
                        .with_on_click(data.clone(), actions.direct_copy)
                        .dom()
                        .with_id(ids::DIRECT_COPY)
                        .with_css("flex-shrink: 0;"),
                ),
        );
    // The QR code of the address, when there is one and it fits (a long ticket does not: its text is there).
    let symbol = Some(d.address.text.as_bytes()).filter(|address| !address.is_empty()).map(azul_appkit::qr::QrCode::encode);
    if let Some(Ok(symbol)) = symbol {
        card = card.with_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; justify-content: center; margin: 10px 0px;")
                .with_child(kit::qr_dom(&symbol, QR_MODULE)),
        );
    }
    let action = if d.calling {
        Button::create(label("azmeet-direct-cancel"))
            .with_on_click(data.clone(), actions.direct_cancel)
            .dom()
            .with_id(ids::DIRECT_CANCEL)
    } else {
        Button::with_type(label("azmeet-direct-call"), ButtonType::Primary)
            .with_on_click(data.clone(), actions.direct_call)
            .dom()
            .with_id(ids::DIRECT_CALL)
    };
    card = card
        .with_child(text(&t("azmeet-direct-call-someone"), SECTION_TITLE))
        .with_child(
            Dom::create_div()
                .with_css(ROW)
                .with_child(
                    TextInput::create()
                        .with_text(d.call_text.as_str())
                        .with_placeholder(label("azmeet-direct-address-placeholder"))
                        .with_accessibility_name(label("azmeet-direct-call-someone"))
                        .with_on_text_input(data.clone(), actions.direct_text)
                        .dom()
                        .with_css(ROW_FIELD)
                        .with_id(ids::DIRECT_FIELD),
                )
                .with_child(action.with_css("flex-shrink: 0;")),
        );
    if !d.status.is_empty() {
        card = card.with_child(
            text(&d.status, &format!("margin-top: 6px; white-space: normal; {SECONDARY}"))
                .with_id(ids::DIRECT_STATUS),
        );
    }
    if !d.recents.is_empty() {
        let mut list = Dom::create_div()
            .with_css("display: flex; flex-direction: column; margin-top: 8px; min-width: 0px;")
            .with_id(ids::DIRECT_RECENTS)
            .with_child(text(&t("azmeet-direct-recent"), SECTION_TITLE));
        for (index, recent) in d.recents.iter().enumerate() {
            let line = t_args(
                if recent.outgoing { "azmeet-direct-called" } else { "azmeet-direct-was-called" },
                &[("name", Arg::from(recent.name.as_str())), ("when", Arg::from(recent.when.as_str()))],
            );
            list = list.with_child(
                Dom::create_div()
                    .with_css(PERSON_ROW)
                    .with_child(text(&line, "font-size: 0.8125rem; flex-grow: 1; min-width: 0px;"))
                    .with_child(
                        Button::create(label("azmeet-direct-call"))
                            .with_on_click(row_data(data, recent.address.clone()), actions.direct_recent)
                            .dom()
                            .with_id(AzString::from(format!("{}{index}", ids::DIRECT_RECENT_PREFIX).as_str()))
                            .with_css("flex-shrink: 0;"),
                    ),
            );
        }
        card = card.with_child(list);
    }
    if let Some(shelf) = crate::ui_record::shelf(&d.recordings, data) {
        card = card.with_child(shelf);
    }
    // Before the first direct call there is nothing to write notes from.
    if !d.recents.is_empty() {
        let transcript = Dom::create_div()
            .with_css("display: flex; flex-direction: column; align-items: flex-start; gap: 6px; margin-top: 8px; min-width: 0px;")
            .with_child(text(&t("azmeet-transcribe-title"), SECTION_TITLE))
            .with_child(notes_button(&d.notes, data, actions));
        card = card.with_child(with_notes(transcript, &d.notes));
    }
    Dom::create_div()
        .with_css(PAGE)
        .with_child(Dom::create_div().with_css(WAITING_BODY).with_child(card))
}

/// A direct call coming in: who calls, the safety words to read to each other, Accept and
/// Decline. One more person for the call: who brings them, Let in and Decline. A relay that is not known here: its name, Connect
/// once and Cancel.
pub(crate) fn incoming_prompt(call: &IncomingView, data: &RefAny, actions: &Actions) -> Dom {
    let answer = crate::direct_call::answer_data(data, &call.question);
    let (note, yes, no) = match call.comes {
        Comes::Calls => (Some("azmeet-direct-words-note"), "azmeet-direct-accept", "azmeet-direct-decline"),
        Comes::BroughtBy(_) => (Some("azmeet-direct-words-note-newcomer"), "azmeet-admit", "azmeet-direct-decline"),
        // (nobody is there yet to compare words with)
        Comes::UsesRelay(_) | Comes::AddressUsesRelay(_) => (None, "azmeet-direct-connect-once", "azmeet-direct-cancel"),
    };
    let mut asked = Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-width: 0px; margin-right: 8px;")
        .with_child(text(&call.headline(), "font-size: 0.9375rem; font-weight: bold; overflow-wrap: anywhere;"));
    if let Some(note) = note {
        asked.add_child(text(
            &t_args("azmeet-direct-words", &[("words", Arg::from(call.words.as_str()))]),
            "font-size: 0.8125rem; margin-top: 2px;",
        ));
        asked.add_child(text(&t(note), SECONDARY));
    }
    Dom::create_div()
        .with_css(
            "display: flex; flex-direction: row; align-items: center; flex-wrap: wrap; padding: 10px \
             14px; margin: 8px 12px 0px 12px; border-radius: 8px; background: \
             system:control-background; @theme(flora) { border-radius: 5px; }",
        )
        .with_id(ids::DIRECT_INCOMING)
        .with_child(asked)
        .with_child(
            Button::with_type(label(yes), ButtonType::Primary)
                .with_on_click(answer.clone(), actions.direct_accept)
                .dom()
                .with_id(ids::DIRECT_ACCEPT)
                .with_css("margin-right: 6px; flex-shrink: 0;"),
        )
        .with_child(
            Button::create(label(no))
                .with_on_click(answer, actions.direct_decline)
                .dom()
                .with_id(ids::DIRECT_DECLINE)
                .with_css("flex-shrink: 0;"),
        )
}

// ==== The settings: azlin-appkit's page with AzMeet's own categories ====

/// AzMeet's categories on the kit's settings page, before the kit's Appearance, Data, Shortcuts
/// and About: ids, shown as `azmeet-category-<name>` (`crate::l10n::word`).
pub(crate) const APP_CATEGORIES: [&str; 4] = ["Audio & Video", "Meetings", "Recording", "On-device AI"];

/// The video quality choices, in `Quality` order (keys of AzMeet's resources).
pub(crate) const QUALITY_LABELS: [&str; 3] = ["azmeet-quality-auto", "azmeet-quality-saver", "azmeet-quality-low"];

/// The settings: the kit's page (its Back and Escape close it), the main view of the frame.
pub(crate) fn settings(view: &CallView, data: &RefAny, kit_ref: &RefAny, actions: &Actions) -> Dom {
    Dom::create_div()
        .with_css(PAGE)
        .with_child(kit::settings_page(
            kit_ref,
            settings_sections(view, data, actions),
        ))
}

/// A check box of AzMeet's settings.
fn check(on: bool, id: AzString, data: &RefAny, action: CheckBoxOnToggleCallbackType) -> Dom {
    CheckBox::create(on)
        .with_on_toggle(data.clone(), action)
        .dom()
        .with_id(id)
}

/// AzMeet's own sections, one per [`APP_CATEGORIES`] entry.
fn settings_sections(view: &CallView, data: &RefAny, actions: &Actions) -> Vec<AppSection> {
    let s = &view.settings;
    let mut audio_video = Dom::create_div()
        .with_css("display: flex; flex-direction: column;")
        .with_child(kit::row(
            "azmeet-microphone",
            choice(&s.mics, s.mic_choice, "azmeet-microphone", data, actions.mic_choice),
        ))
        .with_child(kit::row(
            "azmeet-speaker",
            choice(&s.speakers, s.speaker_choice, "azmeet-speaker", data, actions.speaker_choice),
        ))
        .with_child(kit::row(
            "azmeet-camera",
            choice(&s.cameras, s.camera_choice, "azmeet-camera", data, actions.camera_choice),
        ))
        .with_child(kit::row(
            "azmeet-mirror",
            check(s.mirror, ids::MIRROR, data, actions.mirror),
        ))
        .with_child(kit::row(
            "azmeet-video-received",
            choice(
                &QUALITY_LABELS.map(t),
                s.quality,
                "azmeet-video-quality",
                data,
                actions.quality,
            ),
        ))
        .with_child(kit::row("azmeet-sound-check", sound_check(None, view, data, actions)));
    // The test clip needs the microphone even while it is muted (the call's widget is not
    // mounted while the settings show), and the meter shows that it hears something.
    if view.sound_check.records() {
        if !view.tone_mic {
            audio_video = audio_video.with_child(microphone(view, data));
        }
        audio_video = audio_video.with_child(kit::row("", level_meter(view, data)));
    }
    let meetings = Dom::create_div()
        .with_css("display: flex; flex-direction: column;")
        .with_child(kit::row("azmeet-your-name", name_field(&s.name, data, actions)))
        .with_child(kit::row(
            "azmeet-join-muted",
            check(s.join_muted, ids::JOIN_MUTED, data, actions.join_muted),
        ))
        .with_child(kit::row(
            "azmeet-join-camera-off",
            check(s.join_camera_off, ids::JOIN_CAMERA_OFF, data, actions.join_camera_off),
        ))
        .with_child(kit::row(
            "azmeet-notifications",
            check(s.notifications, ids::NOTIFICATIONS, data, actions.notifications),
        ))
        .with_child(kit::row("azmeet-meeting-server", connection_server(s, data, actions)))
        .with_child(kit::row("azmeet-relay", with_help(relay_row(s, data, actions), "azmeet-relay-note")))
        .with_child(kit::row(
            "azmeet-direct-title",
            with_help(
                Button::create(label("azmeet-direct-open"))
                    .with_on_click(data.clone(), actions.direct_open)
                    .dom()
                    .with_id(ids::DIRECT_OPEN),
                "azmeet-direct-note",
            ),
        ))
        .with_child(kit::row(
            "azmeet-device-safety-code",
            with_help(text(&s.identity, "font-size: 0.8125rem;"), "azmeet-encryption-note"),
        ));
    let recording = Dom::create_div()
        .with_css("display: flex; flex-direction: column;")
        .with_child(kit::row(
            "azmeet-recordings-go-to",
            text(&s.recordings, "font-size: 0.8125rem;"),
        ));
    // Above the models: whether the others may write down this side's voice (nothing leaves their devices).
    let ai = Dom::create_div()
        .with_css("display: flex; flex-direction: column;")
        .with_child(kit::row(
            "azmeet-transcribe-me",
            check(s.transcribe_me, ids::TRANSCRIBE_ME, data, actions.transcribe_me),
        ))
        .with_child(text(&t("azmeet-transcribe-me-warning"), "font-size: 0.8125rem; margin-bottom: 8px;"))
        .with_child(azul_appkit::ai_page::content(&s.ai));
    [audio_video, meetings, recording, ai]
        .into_iter()
        .enumerate()
        .map(|(category, content)| AppSection {
            category,
            title: crate::l10n::word("category", APP_CATEGORIES[category]),
            content,
        })
        .collect()
}

/// The meetings service: its field with Retry while it does not answer, and what its last
/// check said. Only its address while it cannot be changed (in a meeting or a room view).
fn connection_server(s: &SettingsView, data: &RefAny, actions: &Actions) -> Dom {
    if !s.server_editable {
        return Dom::create_div()
            .with_css("display: flex; flex-direction: column; min-width: 0px;")
            .with_child(text(&s.server, "font-size: 0.8125rem;"))
            .with_child(text(&t("azmeet-server-locked"), SECONDARY));
    }
    let field = TextInput::create()
        .with_text(s.server_text.as_str())
        .with_placeholder(azul_appkit::anchors::MEETINGS_SERVICE)
        .with_on_text_input(data.clone(), actions.server_text)
        .with_on_virtual_key_down(data.clone(), actions.server_key)
        .with_on_focus_lost(data.clone(), actions.server_blur)
        .dom()
        .with_css(ROW_FIELD)
        .with_id(ids::SERVER);
    let mut row = Dom::create_div().with_css(format!("{ROW} width: 100%;").as_str()).with_child(field);
    if !s.server_ok && !s.server_unset {
        row = row.with_child(
            Button::create(label("azmeet-retry"))
                .with_on_click(data.clone(), actions.retry_server)
                .dom()
                .with_id(ids::RETRY)
                .with_css("flex-shrink: 0;"),
        );
    }
    let status = if s.server_ok {
        format!("margin-top: 4px; {SECONDARY}")
    } else {
        format!("margin-top: 4px; {PROBLEM_LINE}")
    };
    Dom::create_div()
        .with_css(format!("display: flex; flex-direction: column; {FIELD_WIDTH}").as_str())
        .with_child(row)
        .with_child(text(&s.server_status, &status))
}

/// The relay choices as the settings list them.
pub(crate) fn relay_labels(offered: &[crate::rooms::RelayChoice]) -> Vec<String> {
    use crate::rooms::RelayChoice;
    offered
        .iter()
        .map(|choice| {
            t(match choice {
                RelayChoice::Default => "azmeet-relay-default",
                RelayChoice::Azlin => "azmeet-relay-azlin",
                RelayChoice::Custom => "azmeet-relay-custom",
            })
        })
        .collect()
}

/// The relay: n0's, a company's own or, when it answers, Azlin's, with the company relay's field under the
/// choice. Only the relay in use while it cannot be changed.
fn relay_row(s: &SettingsView, data: &RefAny, actions: &Actions) -> Dom {
    use crate::rooms::{AzlinRelay, RelayChoice};
    let column = Dom::create_div().with_css(format!("display: flex; flex-direction: column; {FIELD_WIDTH}").as_str());
    if !s.server_editable {
        return column.with_child(text(&s.relay_shown, "font-size: 0.8125rem;"));
    }
    let mut column = column.with_child(choice(
        &relay_labels(RelayChoice::offered(s.azlin_relay, s.relay_choice)),
        s.relay_choice,
        "azmeet-relay",
        data,
        actions.relay_choice,
    ));
    if s.relay_choice == RelayChoice::Custom.index() {
        column = column.with_child(
            TextInput::create()
                .with_text(s.relay_text.as_str())
                .with_placeholder(crate::rooms::RELAY_PLACEHOLDER)
                .with_on_text_input(data.clone(), actions.relay_text)
                .with_on_virtual_key_down(data.clone(), actions.relay_key)
                .with_on_focus_lost(data.clone(), actions.relay_blur)
                .dom()
                .with_css("margin-top: 4px; min-width: 0px;")
                .with_id(ids::RELAY_FIELD),
        );
    }
    if s.relay_choice == RelayChoice::Azlin.index() && s.azlin_relay == AzlinRelay::NotReachable {
        column = column.with_child(text(&t("azmeet-relay-silent"), &format!("margin-top: 4px; {PROBLEM_LINE}")));
    }
    if s.relay_off {
        column = column.with_child(text(&t("azmeet-relay-off"), &format!("margin-top: 4px; {SECONDARY}")));
    }
    if !s.relay_status.is_empty() {
        column = column.with_child(text(&s.relay_status, &format!("margin-top: 4px; {PROBLEM_LINE}")));
    }
    column
}

/// A drop-down of `choices` with `selected` chosen.
fn choice(
    choices: &[String],
    selected: usize,
    name: &str,
    data: &RefAny,
    action: DropDownOnChoiceChangeCallbackType,
) -> Dom {
    DropDown::create(strings(choices))
        .with_selected(selected.min(choices.len().saturating_sub(1)))
        .with_accessibility_name(label(name))
        .with_on_choice_change(data.clone(), action)
        .dom()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tile(name: &str, me: bool, kind: TileKind) -> TileView {
        TileView {
            tile: tiles::Tile { key: 1, kind },
            me,
            name: name.to_string(),
            marker: None,
            muted: false,
            speaking: false,
            hand: false,
            still: None,
        }
    }

    #[test]
    fn a_tile_id_names_the_person_and_the_picture() {
        assert_eq!(tile_id(&tile("Ada (you)", true, TileKind::Camera)), "__azmeet_tile_me_camera");
        assert_eq!(tile_id(&tile("Ben", false, TileKind::Screen)), "__azmeet_tile_ben_screen");
        assert_eq!(
            tile_id(&tile("Cleo M.", false, TileKind::Camera)),
            "__azmeet_tile_cleo_m__camera",
            "the app prefix, every character but a letter or digit an underscore"
        );
    }

    #[test]
    fn this_sides_tile_says_you_and_its_avatar_keeps_the_names_initials() {
        let _words = crate::l10n::in_english();
        let mut me = tile("Ada Lovelace", true, TileKind::Camera);
        me.muted = true;
        assert_eq!(tile_label(&me), "Ada Lovelace (you) · muted");
        assert_eq!(tile_label(&tile("Ada Lovelace", true, TileKind::Screen)), "Your screen");
        assert_eq!(azul_pim::initials::initials(&me.name), "AL", "the avatar reads the name, not the label (\"A(\")");
        assert_eq!(shown_name("Ben", false), "Ben");
    }

    #[test]
    fn a_tile_label_says_whose_screen_and_who_is_muted() {
        let _words = crate::l10n::in_english();
        let mut ada = tile("Ada", false, TileKind::Camera);
        ada.muted = true;
        assert_eq!(tile_label(&ada), "Ada · muted");
        assert_eq!(tile_label(&tile("Ben", false, TileKind::Screen)), "Ben's screen");
    }

    /// One person's messages stand under one name and one time, for a while.
    #[test]
    fn a_group_of_messages_ends_with_another_person_and_after_a_while() {
        let line = |name: &str, mine: bool, at: u64| ChatLine {
            name: name.to_string(),
            text: String::from("x"),
            mine,
            standing: Standing::Sent,
            at,
            when: String::new(),
        };
        let first = line("Ben", false, 1_000);
        assert!(begins_group(None, &first));
        assert!(!begins_group(Some(&first), &line("Ben", false, 60_000)));
        assert!(begins_group(Some(&first), &line("Ada", false, 60_000)));
        assert!(begins_group(Some(&first), &line("Ben", true, 60_000)), "this side's name can be the same");
        assert!(begins_group(Some(&first), &line("Ben", false, 1_000 + GROUP_MS)));
    }

    /// The waiting room says who is in the meeting already, as Meet's "No one else is here".
    #[test]
    fn the_waiting_room_says_who_is_in_the_meeting_already() {
        let _words = crate::l10n::in_english();
        let names = |list: &[&str]| list.iter().map(|n| n.to_string()).collect::<Vec<String>>();
        assert_eq!(who_is_here(&[]), "No one else is here yet");
        assert_eq!(who_is_here(&names(&["Ada"])), "Ada is in this meeting");
        assert_eq!(who_is_here(&names(&["Ada", "Ben"])), "Ada and Ben are in this meeting");
        assert_eq!(
            who_is_here(&names(&["Ada", "Ben", "Cleo", "Dan"])),
            "Ada, Ben, Cleo and Dan are in this meeting"
        );
        assert_eq!(
            who_is_here(&names(&["Ada", "Ben", "Cleo", "Dan", "Eve"])),
            "Ada, Ben, Cleo and 2 others are in this meeting"
        );
    }

    #[test]
    fn the_switches_say_what_a_click_does_and_the_join_button_who_made_the_meeting() {
        // The scripts click these words (two-clients.mjs: "Mute"; azmeet_e2e.py's waiting room).
        let _words = crate::l10n::in_english();
        assert_eq!((mic_label(true).as_str(), mic_label(false).as_str()), ("Mute", "Unmute"));
        assert_eq!(cam_label(true, false), "Stop video");
        assert_eq!(cam_label(false, true), "Start video", "an off camera is culled by nobody");
        assert!(cam_label(true, true).starts_with("Stop video"));
        assert_eq!((join_label(true).as_str(), join_label(false).as_str()), ("Start meeting", "Join now"));
    }

    /// With only a meeting's code a device knocks: the button says so, and once asked, that it
    /// waits (azmeet_e2e.py's crypto phase clicks "Ask to join").
    #[test]
    fn the_waiting_rooms_button_asks_to_join_with_only_the_code() {
        let _words = crate::l10n::in_english();
        assert_eq!(waiting_button_label(false, None), "Join now");
        assert_eq!(waiting_button_label(true, None), "Start meeting");
        assert_eq!(waiting_button_label(false, Some(false)), "Ask to join");
        assert_eq!(waiting_button_label(false, Some(true)), "Waiting to be let in...");
    }

    /// The sound check's buttons say what runs now; the line under them how the last one ended.
    #[test]
    fn the_sound_check_buttons_say_what_is_happening() {
        use crate::soundcheck::Outcome;
        let _words = crate::l10n::in_english();
        assert_eq!(record_label(SoundCheckState::Idle), "Record a test clip");
        assert_eq!(record_label(SoundCheckState::Recording { seconds_left: 2 }), "Recording... 2 s");
        assert_eq!(record_label(SoundCheckState::PlayingClip), "Playing recording...");
        assert_eq!(speakers_label(SoundCheckState::Idle), "Test speakers");
        assert_eq!(speakers_label(SoundCheckState::PlayingChime), "Playing a sound...");
        assert_eq!(sound_check_note(Outcome::None), "");
        assert_eq!(sound_check_note(Outcome::PlayedClip), "This is how the others hear you.");
        assert!(sound_check_note(Outcome::Quiet).starts_with("The microphone is silent."));
        assert!(sound_check_note(Outcome::NoMicrophone).starts_with("No sound from the microphone."));
        assert!(sound_check_note(Outcome::PlayedChime).starts_with("Nothing heard?"));
    }

    fn lobby(server_ok: bool, server_unset: bool) -> LobbyView {
        LobbyView {
            opening: false,
            server_ok,
            server_pending: false,
            server_unset,
            join_text: String::new(),
            schedule_start: String::new(),
            schedule_minutes: String::new(),
            rooms: Vec::new(),
            identity_ready: true,
            key_waiting: false,
        }
    }

    /// The start screen keeps the connection details in the settings: it names no address, it
    /// only says when the meetings service cannot be used.
    #[test]
    fn the_start_screen_only_says_when_the_meetings_service_cannot_be_used() {
        let _words = crate::l10n::in_english();
        assert_eq!(server_problem(&lobby(true, false)), None);
        let silent = server_problem(&lobby(false, false)).expect("a silent service is said");
        assert_eq!(silent, "The meeting server does not answer.");
        let unset = server_problem(&lobby(false, true)).expect("a missing service is said");
        assert_eq!(unset, "No meeting server is set.");
        assert!(!silent.contains("://") && !unset.contains("://"));
    }

    /// The relay choices as the settings list them, in `RelayChoice::ALL` order.
    #[test]
    fn the_relay_choices_say_whose_relays_they_are() {
        let _words = crate::l10n::in_english();
        assert_eq!(
            relay_labels(&crate::rooms::RelayChoice::ALL),
            vec![
                String::from("Default (n0's public relays)"),
                String::from("Custom"),
                String::from("Azlin (connect.azlin.io)"),
            ]
        );
    }

    /// A row's buttons carry the start of its key: the scripts find "Admit" by the device id.
    #[test]
    fn a_rows_button_id_carries_the_start_of_its_key() {
        let _words = crate::l10n::in_english();
        let device = "0123456789abcdef0123456789abcdef";
        assert_eq!(
            keyed_id(ids::ADMIT_PREFIX, device, DEVICE_ID_CHARS).as_str(),
            "__azmeet_admit_0123456789abcdef"
        );
    }
}
