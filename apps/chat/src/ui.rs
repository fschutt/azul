//! AzChat's window. The frame is `ui_frame`: the teams at the left edge (`ui_rail`), the channels beside them with the person's own
//! strip at the foot (`ui_channels`), the open conversation (`ui_head`, `ui_messages`, `ui_composer`), the pane at the right with the
//! people, a thread, a search or the pinned messages (`ui_pane`, `ui_thread`). What lies over it all is `ui_over` (menus, the jump
//! field, questions) and the dialogs of `ui_screens` (a new team, channel or message, a link, a report). What it looks like is
//! `look.rs`. What the plain model decides is `nav.rs`, `list_window.rs` and azlin-chat-core; what a command does is `actions.rs`.
//!
//! This file keeps the state, the start, the layout, the settings page, the keys and the callbacks of the window.
//!
//! On stdout, for scripts and the log of a scenario run (the scenarios themselves ask the state op, `e2e_ops.rs`):
//! `AZCHAT_IDENTITY <device> <keyring|file|session>`, `AZCHAT_LOADED <spaces>`, `AZCHAT_OPEN <space>`, `AZCHAT_SENT <id>`,
//! `AZCHAT_THREAD <root>`, `AZCHAT_REACTED <id> <name>`, `AZCHAT_EDITED <id>`, `AZCHAT_DELETED <id>`, `AZCHAT_CALL <link>`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;

use azul::{
    callbacks::{
        SwitchOnToggleCallbackType, TextInputOnFocusLostCallbackType, TextInputOnTextInputCallbackType, TimerCallbackInfo,
        TimerCallbackReturn,
    },
    dom::{DomId, DomNodeId, LifecycleEvent, NodeId, ScrollIntoViewOptions},
    prelude::*,
    str::String as AzString,
    time::{Duration, SystemTimeDiff},
    widgets::{FormFactor, OnTextInputReturn, SidebarState, Switch, TextInput, TextInputState, TextInputValid},
};
use azul_appkit::{
    about::AboutInfo,
    args::{AppArgs, AppSpec},
    form::{form_from_env, initial_sidebar, touch_platform},
    l10n::{label, t, t_args, Arg},
    one_program,
    pieces::column,
    settings::AppSettings,
    shortcuts::Shortcut,
    ui::{self as kit, AppSection},
};
use azul_chat_core::{
    backup::HistoryKey,
    limits,
    log::{Log, Marker, Message},
    people::Contact,
    record::Record,
    sample::{self, Sample},
    space::{read_chat_link, Index, Mark, Space, SpaceKind, SpaceState, Team},
    store::Store,
};
use azul_directory::{Directory, EmptyDirectory};
use azul_pim::write_queue::{CloseHold, MainClose};
use azul_room_core::{
    crypto::Identity,
    entry::Entry,
    identity::Source,
    posting::Standing,
};

use crate::{
    backup_run::{self, LastCopy},
    actions::{self, Action},
    clock::Clock,
    ids,
    list_window::{ListWindow, Want},
    nav::SpaceRow,
    net::Net,
    over::Over,
    pictures::Pictures,
    ui_frame, ui_messages,
};

// ==== The app's facts ====

pub const SCREENS: [&str; 6] = ["conversation", "new", "join", "members", "storage", "settings"];

pub const SPEC: AppSpec = AppSpec {
    name: "AzChat",
    binary: "AzChat",
    summary: "team chat: channels, direct messages and groups, end-to-end encrypted",
    screens: &SCREENS,
    files_help: "",
};

/// What the item is called that starts AzChat at login (Settings, General).
pub(crate) const LOGIN_ITEM: azul_appkit::login_item::Names =
    azul_appkit::login_item::Names { label: "io.azlin.chat", entry: "io.azlin.chat", script: "AzChat" };

pub const ABOUT: AboutInfo = AboutInfo {
    name: "AzChat",
    version: env!("CARGO_PKG_VERSION"),
    // The About page says it by `azchat-about-summary` (l10n).
    summary: "Team chat with channels, direct messages and groups. End-to-end encrypted, peer to peer, kept on your devices and \
              backed up to your team drive when you are signed in. Part of the Azlin apps, built with azul.",
    license: "MIT",
    app_folder: "chat",
};

/// The keys (the group and what each does are keys of the resources).
pub static SHORTCUTS: [Shortcut; 12] = [
    Shortcut::new("azchat-chat", "Mod+K", "azchat-jump"),
    Shortcut::new("azchat-chat", "Mod+N", "azchat-new-message"),
    Shortcut::new("azchat-chat", "Mod+F", "azchat-search-placeholder"),
    Shortcut::new("azchat-chat", "Enter", "azchat-shortcut-send"),
    Shortcut::new("azchat-chat", "Shift+Enter", "azchat-shortcut-line"),
    Shortcut::new("azchat-chat", "Up", "azchat-shortcut-edit-last"),
    Shortcut::new("azchat-chat", "Escape", "azchat-shortcut-cancel"),
    Shortcut::new("azchat-chat", "Alt+Up / Alt+Down", "azchat-shortcut-next-conversation"),
    Shortcut::new("azchat-chat", "Alt+Shift+Up / Alt+Shift+Down", "azchat-shortcut-next-unread"),
    Shortcut::new("azchat-chat", "Mod+Shift+M", "azchat-shortcut-mute"),
    Shortcut::new("azchat-shortcut-panes", "Mod+U", "azchat-people"),
    Shortcut::new("azchat-shortcut-panes", "F6 / Shift+F6", "azchat-shortcut-panes-next"),
];

/// The app's category of the settings page (said by `azchat-category-chat`).
static APP_CATEGORIES: [&str; 1] = ["Chat"];

/// Why a report is made (the words are `azchat-reason-<n>`).
pub(crate) const REPORT_REASONS: usize = 4;

/// How long after the window is rebuilt the list is scrolled: the new rows have their place by then.
const SCROLL_DELAY_MS: u64 = 40;

const ROOT: DomId = DomId { inner: 0 };

/// Where the message list is scrolled to once the window is rebuilt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ScrollTo {
    /// The newest message: a conversation opened, a message was sent.
    End,
    /// The row at this place of the list: a search hit, a pinned message, the message an answer quotes.
    Row(usize),
    /// The line over the first new message.
    Line,
}

// ==== State ====

/// What the form makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NewKind {
    Team,
    /// A text channel of the team that is shown; a loose one where none is.
    Channel,
    Voice,
    /// A direct message: one person, or a group when several are picked.
    Message,
}

/// The form of a new team, channel or message.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NewForm {
    pub kind: NewKind,
    pub name: String,
    /// The people picked from the company directory.
    pub picked: BTreeSet<String>,
    pub query: String,
}

impl NewForm {
    pub(crate) fn of(kind: NewKind) -> NewForm {
        NewForm { kind, name: String::new(), picked: BTreeSet::new(), query: String::new() }
    }
}

/// The report of a message.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ReportForm {
    pub message: String,
    pub sender: String,
    pub reason: usize,
    pub block: bool,
}

/// What the right pane shows when no thread and no search is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    People,
    Pins,
}

/// What the window is about: the conversation, or a dialog over it (`Storage` is a page in its place).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Reading {
    Conversation,
    New(NewForm),
    Join(String),
    Members,
    Report(ReportForm),
    Storage,
}

/// Whether the team drive backup runs, and what it last did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct BackupState {
    /// A team drive is signed in.
    pub signed_in: bool,
    /// The person turned the backup on (it is on by default while a drive is signed in).
    pub on: bool,
    /// The segments written since the last copy ([`ChatApp::keep`]).
    pub waiting: usize,
    /// The conversations of which something could not be written on this device yet: it is in no copy.
    pub unkept: usize,
    /// How the last copy ended.
    pub last: LastCopy,
    /// Raised with the drive's folder and with the key ([`BackupState::forget_copy`]): what a thread of before says is about another copy.
    pub turn: u64,
    /// The history key is here (kept in the keyring, or made from the identity file).
    pub has_key: bool,
    /// A copy or a restore runs.
    pub busy: bool,
    /// The person is typing the key of another device: the text so far (none: not asking).
    pub entering: Option<String>,
    /// The key is written out on the storage screen (it is hidden until the person asks).
    pub reveal: bool,
}

/// The app's state.
pub struct ChatApp {
    pub kit: RefAny,
    pub data_root: PathBuf,
    /// This program alone writes there; from the start on until the window is up, which keeps it then.
    pub holder: Option<one_program::Holder>,
    pub sample: bool,
    /// The name others see.
    pub name: String,
    /// This device's id.
    pub me: String,
    pub identity: Option<Identity>,
    pub identity_source: Option<Source>,
    pub store: Option<Store>,
    /// The conversations kept up to date with the meeting service.
    pub(crate) net: Net,
    /// The iroh endpoint of the peer to peer connections (`peer_link`).
    pub(crate) peer: crate::peer_link::Peer,
    /// The key the backup is sealed under (`backup_run`).
    pub(crate) history: Option<HistoryKey>,
    pub index: Index,
    /// The conversations that are read into memory.
    pub logs: HashMap<String, Log>,
    pub directory: Box<dyn Directory>,
    /// The conversation shown.
    pub current: Option<String>,
    /// The message whose thread is open.
    pub thread: Option<String>,
    /// The message the list jumped to: it is lit.
    pub hit: Option<String>,
    /// The message the pointer is on: the tools stand at it.
    pub(crate) hover: Option<crate::tool_bar::Hover>,
    /// The message the keys are on; none: the last one.
    pub(crate) lit: Option<String>,
    /// The message the composer's text answers (it is quoted).
    pub quote: Option<String>,
    /// The team whose channels are listed; none for the direct messages.
    pub team: Option<String>,
    /// The conversation last open in a team (or, under the empty id, among the direct messages).
    pub(crate) last_open: HashMap<String, String>,
    /// The open thread is to be scrolled to its last answer once the window is built.
    pub(crate) thread_to_end: bool,
    /// The people are shown in a window that is too narrow to have them there by itself.
    pub(crate) people_narrow: bool,
    /// Whether the microphone was on when the sound was switched off: it is then what it is again.
    pub(crate) mic_before: bool,
    /// The message the composer edits.
    pub editing: Option<String>,
    pub draft: String,
    pub thread_draft: String,
    /// What the composer held before a message was edited in it: it is there again after the edit.
    pub(crate) before_edit: String,
    /// What was typed and not sent, while another conversation (or another thread) is open: by the conversation's id, and by the id
    /// of the message a thread is about.
    pub(crate) drafts: HashMap<String, String>,
    /// The state changed the text of the composer, of the thread's field or of the search: the live fields are set to it.
    pub(crate) fields_changed: bool,
    /// The records of this device that have not left it, by conversation (their ids are kept in the store).
    pub(crate) unsent: BTreeMap<String, Vec<Record>>,
    /// Records that could not be written on this device, by conversation (none: the list of the conversations could not): they are tried
    /// again every minute and with the next one.
    pub(crate) unkept: BTreeMap<String, Unkept>,
    /// A close while something is unkept: it is asked about once.
    pub(crate) close: CloseHold,
    /// Where the line of the new messages stands in the open conversation: how far it was read when it was opened.
    pub(crate) line: Marker,
    pub query: String,
    /// A phone's search field is open (a desktop's always is).
    pub(crate) search_open: bool,
    /// How tall the composer's field is, px: it grows with its text.
    pub(crate) draft_height: f32,
    pub(crate) thread_height: f32,
    pub(crate) reading: Reading,
    pub(crate) over: Over,
    /// The sections of the channel column that are folded.
    pub(crate) folded: BTreeSet<&'static str>,
    pub notice: String,
    pub link_copied: bool,
    /// The copy that the clipboard has not answered yet.
    pub(crate) copying: azul_appkit::copying::Copying<actions::Copied>,
    /// The folder of the team drive on this computer, where AzDrive keeps it in sync (`AZCHAT_DRIVE_DIR`): a file inside it is
    /// shared by its link, not copied into the message.
    pub drive_dir: Option<PathBuf>,
    /// What is typed in the field of that folder, until it is left: no copy goes into half a path.
    pub(crate) drive_typed: Option<String>,
    pub(crate) backup: BackupState,
    pub notifications: bool,
    /// The screen `--screen` asked for, applied once the conversations are loaded.
    pub start_screen: String,
    /// The time of the scenes: fixed, so a picture is the same every time (`None`: the clock).
    pub fixed_now: Option<u64>,
    /// The time the last record of this device was written with: the next one is later (a reaction put on and taken back, an edit
    /// and the next edit are ordered by their time, so two of them in one tick of the clock must not share it).
    pub(crate) last_stamp: u64,
    pub(crate) clock: Clock,
    pub(crate) form: FormFactor,
    pub(crate) phone: bool,
    pub(crate) form_seen: Option<bool>,
    pub(crate) sidebar: SidebarState,
    /// The people's pane is open (a desktop's: a phone opens it over the messages, `people_over`).
    pub(crate) people_open: bool,
    pub(crate) people_over: bool,
    pub(crate) side: Side,
    /// What the last layout saw: the dark mode, and the window's size.
    pub(crate) dark: bool,
    pub(crate) window: (f32, f32),
    pub(crate) pictures: Pictures,
    /// This device's own picture (base64), told to each conversation.
    pub(crate) own_face: Option<String>,
    /// The people who are here now, by device.
    pub(crate) present: BTreeSet<String>,
    /// Who writes just now: the conversation, the device, and until when that is believed (ms).
    pub(crate) typing: Vec<(String, String, u64)>,
    /// When this device last said that its person writes (ms).
    pub(crate) said_typing: u64,
    /// Who is in a voice channel, by its room: their devices in the conversations (an empty one: somebody not known here).
    pub(crate) in_voice: BTreeMap<String, Vec<String>>,
    /// Calls and voice channels are entered with the microphone on, and with the sound on (the sound of the notifications too).
    pub(crate) mic_on: bool,
    pub(crate) sound_on: bool,
    pub(crate) voice: crate::voice_run::VoiceDesk,
    pub(crate) keyring_step: Option<crate::identity::KeyringStep>,
    /// Conversations of an earlier run are kept on this device: they wait for the person's Unlock.
    pub(crate) kept: bool,
    /// The open form asks for the person's name: there was none when it opened (`my_name.rs`).
    pub(crate) asks_name: bool,
    /// What the person asked for before the device's key was here: it is done once it is.
    pub(crate) then: Option<Action>,
    /// The gate in front of the keyring: closed at the start, opened by the person's Unlock. Until then the keyring is not asked.
    pub(crate) gate: azul_storage::keyring::KeyringGate,
    /// The rows of the message list that are built.
    pub(crate) win: ListWindow,
    /// The list stands at its end; the line of the new messages is above what is seen.
    pub(crate) at_end: bool,
    pub(crate) line_above: bool,
    /// The list is on its way to its end: how often it may still be sent there.
    pub(crate) end_tries: u8,
    /// Where the list is scrolled to after the next rebuild.
    pub(crate) scroll: Option<ScrollTo>,
    /// The field that takes the keys after the next rebuild.
    pub(crate) focus: Option<AzString>,
}

/// Records of a conversation that are not on the disk (none: only the list of the conversations is not), and the words for why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Unkept {
    pub(crate) records: Vec<Record>,
    pub(crate) why: String,
}

/// Whether records are on this device's disk.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Kept {
    /// They are.
    Whole,
    /// They are not; why.
    Not(String),
    /// This run keeps nothing (the sample, a device without a key).
    NoStore,
}

/// The time now, milliseconds since 1970.
pub(crate) fn wall_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// What the layout asks of the state once per frame: every conversation as a row.
pub(crate) struct Facts {
    /// Requests first, then the channels of each team in their order, then the direct messages, the newest first.
    pub rows: Vec<SpaceRow>,
}

impl Facts {
    pub(crate) fn of(s: &ChatApp) -> Facts {
        let row = |sp: &Space| {
            let unread = s.logs.get(&sp.id).map(|l| l.unread(&sp.read, &s.me)).unwrap_or_default();
            SpaceRow {
                id: sp.id.clone(),
                title: s.title_of(sp),
                kind: sp.kind,
                team: if s.index.team(&sp.team).is_some() { sp.team.clone() } else { String::new() },
                request: sp.state == SpaceState::Request,
                unread: unread.count,
                mentions: unread.mentions,
                muted: sp.muted,
                pinned: sp.pinned,
            }
        };
        let every = [SpaceKind::Channel, SpaceKind::Direct, SpaceKind::Group];
        let mut rows: Vec<SpaceRow> = s.index.listed(SpaceState::Request, &every, &s.me).into_iter().map(row).collect();
        for team in &s.index.teams {
            rows.extend(s.index.channels_of(&team.id).into_iter().map(row));
        }
        let loose = |kinds: &[SpaceKind]| -> Vec<SpaceRow> {
            let known = |sp: &&Space| sp.team.is_empty() || s.index.team(&sp.team).is_none();
            s.index.listed(SpaceState::Active, kinds, &s.me).into_iter().filter(known).map(row).collect()
        };
        rows.extend(loose(&[SpaceKind::Channel]));
        rows.extend(loose(&[SpaceKind::Direct, SpaceKind::Group]));
        Facts { rows }
    }

    /// The rows of the column: the channels of `team`, or everything that is of no team.
    pub(crate) fn column<'a>(&'a self, team: Option<&'a str>) -> impl Iterator<Item = &'a SpaceRow> {
        self.rows.iter().filter(move |r| r.team == team.unwrap_or_default())
    }

    /// The unread messages of a column that is not muted, and what of them is to the person.
    pub(crate) fn unread_in(&self, team: Option<&str>) -> (usize, usize) {
        self.column(team).fold((0, 0), |(all, mine), r| (all + if r.muted { 0 } else { r.unread }, mine + r.count()))
    }

    /// Unread messages over every conversation that is not muted; a request is none.
    pub(crate) fn unread(&self) -> usize {
        self.rows.iter().filter(|r| !r.muted && !r.request).map(|r| r.unread).sum()
    }
}

impl ChatApp {
    pub(crate) fn new(kit_ref: RefAny, args: &AppArgs) -> ChatApp {
        let mut k = kit_ref.clone();
        let mut setting = |key: &str, off: &str| k.downcast_ref::<kit::Kit>().is_none_or(|kit| kit.settings.get(key) != Some(off));
        let (people_open, mic_on, sound_on) = (setting("people", "off"), setting("mic", "off"), setting("sound", "off"));
        let (data_root, name, collapsed, notifications) = match k.downcast_ref::<kit::Kit>() {
            Some(kit) => (
                kit.data_root.clone(),
                kit.settings.get("name").unwrap_or("").to_string(),
                kit.settings.get("sidebar") == Some("rail"),
                kit.settings.get("notifications") != Some("off"),
            ),
            None => (PathBuf::from("."), String::new(), false, true),
        };
        let form = form_from_env("AZCHAT_FORM");
        let (drive_setting, backup_on) = match k.downcast_ref::<kit::Kit>() {
            Some(kit) => (kit.settings.get("drive_dir").unwrap_or("").to_string(), kit.settings.get("backup") != Some("off")),
            None => (String::new(), true),
        };
        // the variable outranks the settings
        let drive_dir = std::env::var_os("AZCHAT_DRIVE_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| Some(drive_setting).filter(|d| !d.trim().is_empty()).map(PathBuf::from));
        let kept = data_root.join("chat").is_dir();
        ChatApp {
            kit: kit_ref,
            data_root,
            holder: None,
            sample: args.sample,
            name,
            me: String::new(),
            identity: None,
            identity_source: None,
            store: None,
            net: Net::new(""),
            peer: crate::peer_link::Peer::default(),
            history: None,
            index: Index::default(),
            logs: HashMap::new(),
            directory: Box::new(EmptyDirectory),
            current: None,
            thread: None,
            hit: None,
            hover: None,
            lit: None,
            quote: None,
            team: None,
            last_open: HashMap::new(),
            thread_to_end: false,
            people_narrow: false,
            mic_before: true,
            editing: None,
            draft: String::new(),
            thread_draft: String::new(),
            before_edit: String::new(),
            drafts: HashMap::new(),
            fields_changed: false,
            unsent: BTreeMap::new(),
            unkept: BTreeMap::new(),
            close: CloseHold::default(),
            line: Marker::default(),
            query: String::new(),
            search_open: false,
            draft_height: 0.0,
            thread_height: 0.0,
            reading: Reading::Conversation,
            over: Over::Nothing,
            folded: BTreeSet::new(),
            notice: String::new(),
            link_copied: false,
            copying: azul_appkit::copying::Copying::default(),
            drive_dir,
            drive_typed: None,
            backup: BackupState { on: backup_on, ..BackupState::default() },
            notifications,
            start_screen: args.screen.clone().unwrap_or_default(),
            fixed_now: None,
            last_stamp: 0,
            clock: Clock::Local,
            form,
            phone: form == FormFactor::Phone,
            form_seen: Some(azul_appkit::form::starts_as_phone(form, touch_platform())),
            sidebar: initial_sidebar(form, touch_platform(), collapsed),
            people_open,
            people_over: false,
            side: Side::People,
            dark: false,
            window: (1280.0, 800.0),
            pictures: Pictures::default(),
            own_face: None,
            present: BTreeSet::new(),
            typing: Vec::new(),
            said_typing: 0,
            in_voice: BTreeMap::new(),
            mic_on,
            sound_on,
            voice: crate::voice_run::VoiceDesk::default(),
            keyring_step: None,
            kept,
            asks_name: false,
            then: None,
            gate: azul_storage::keyring::KeyringGate::closed(),
            win: ListWindow::at_end(),
            at_end: true,
            line_above: false,
            end_tries: 0,
            scroll: None,
            focus: None,
        }
    }

    /// The device's key was not read yet: the keyring is not asked at the start, so the store is closed until the person does
    /// something that needs it. A window that holds conversations already (the scenes' sample) has nothing to wait for.
    pub(crate) fn waits_for_key(&self) -> bool {
        self.identity.is_none() && !self.sample && self.index.spaces.is_empty()
    }

    /// A dialog is open over the conversation.
    pub(crate) fn dialog_open(&self) -> bool {
        !matches!(self.reading, Reading::Conversation | Reading::Storage)
    }

    /// The window shows Unlock and nothing else: there are conversations on this device, and their key was not read yet. On a first
    /// start there is nothing to unlock: the key is made with the first conversation (`then`).
    pub(crate) fn locked(&self) -> bool {
        self.kept && self.keyring_step.is_none() && self.waits_for_key()
    }

    pub(crate) fn now_ms(&self) -> u64 {
        self.fixed_now.unwrap_or_else(wall_ms)
    }

    pub(crate) fn current_space(&self) -> Option<&Space> {
        self.current.as_deref().and_then(|id| self.index.find(id))
    }

    pub(crate) fn current_log(&self) -> Option<&Log> {
        self.current.as_deref().and_then(|id| self.logs.get(id))
    }

    /// What a conversation is called: a channel by its name, one without a name by the others in it, and one nobody has named yet as a
    /// new one.
    pub(crate) fn title_of(&self, sp: &Space) -> String {
        let title = sp.shown_title(&self.me);
        if title.is_empty() {
            t("azchat-no-name")
        } else {
            title
        }
    }

    /// The name of a message's writer, as the conversation knows them now; the name the message carries otherwise.
    pub(crate) fn shown_name(&self, m: &Message) -> String {
        self.name_of(&m.sender).unwrap_or_else(|| {
            let (name, _) = limits::cap_name(&m.name);
            if name.is_empty() {
                t("azchat-someone")
            } else {
                name
            }
        })
    }

    /// The name of a person of the open conversation, by their device; this device's own.
    pub(crate) fn name_of(&self, device: &str) -> Option<String> {
        if device == self.me {
            return Some(if self.name.is_empty() { t("azchat-you") } else { self.name.clone() });
        }
        let person = self.current_space()?.people.iter().find(|p| p.device == device)?;
        (!person.name.is_empty()).then(|| person.name.clone())
    }

    /// Whether a person is here now.
    pub(crate) fn is_here(&self, device: &str) -> bool {
        device == self.me || self.present.contains(device)
    }

    /// Somebody writes in conversation `room`. Whether the window shows it anew.
    pub(crate) fn sees_typing(&mut self, room: String, device: String, now: u64) -> bool {
        let until = now + crate::net::TYPING_FOR_MS;
        if let Some(known) = self.typing.iter_mut().find(|(r, d, _)| *r == room && *d == device) {
            known.2 = until;
            return false;
        }
        let shown = self.current.as_ref() == Some(&room);
        self.typing.push((room, device, until));
        shown
    }

    /// Who is here, who still writes, who is in the voice channels that are shown. Whether that changed what the window shows.
    pub(crate) fn look_around(&mut self, now: u64) -> bool {
        if self.sample || self.fixed_now.is_some() {
            return false;
        }
        let writing = self.typing.len();
        self.typing.retain(|(_, _, until)| *until > now);
        let rooms: Vec<(String, String)> =
            self.current_team().map(|t| t.voice.iter().map(|v| (v.id.clone(), v.link.clone())).collect()).unwrap_or_default();
        self.net.watch_voice(&rooms);
        let present = self.net.present(now);
        let home = self.team.as_deref().and_then(|t| self.index.find(t));
        let devices: Vec<String> = home.map(|sp| sp.people.iter().map(|p| p.device.clone()).collect()).unwrap_or_default();
        let in_voice = self.net.in_voice(&devices);
        let changed = writing != self.typing.len() || present != self.present || in_voice != self.in_voice;
        self.present = present;
        self.in_voice = in_voice;
        changed
    }

    pub(crate) fn current_team(&self) -> Option<&Team> {
        self.team.as_deref().and_then(|id| self.index.team(id))
    }

    /// The names of the others who write in the open conversation now.
    pub(crate) fn who_types(&self) -> Vec<String> {
        let Some(room) = self.current.as_deref() else { return Vec::new() };
        self.typing
            .iter()
            .filter(|(r, device, _)| r == room && *device != self.me && !self.index.is_blocked(device))
            .filter_map(|(_, device, _)| self.name_of(device))
            .collect()
    }

    /// What the window asks of the system now: a phone's or a desktop's (the engine's answer, kept for the event handlers).
    pub(crate) fn set_phone(&mut self, phone: bool) {
        self.phone = phone;
        azul_appkit::shell::follow_form_factor(&mut self.form_seen, &mut self.sidebar, phone);
    }

    /// A phone's drawer gives way to what was chosen in it (a desktop's sidebar stays).
    pub(crate) fn close_drawer(&mut self) {
        self.sidebar = azul_appkit::form::after_choice(self.sidebar, self.phone);
    }

    /// Opens a conversation: it is read (its unread line stands over the first new message), the thread and the chosen message close.
    /// What was typed into the one before and not sent is kept for its next visit; what was typed into this one is there again.
    pub(crate) fn open(&mut self, id: &str) {
        let Some((line, team)) = self.index.find(id).map(|sp| (sp.read.clone(), sp.team.clone())) else { return };
        self.end_edit();
        self.voice.drop_recording();
        self.show_thread(None);
        if let Some(before) = self.current.clone() {
            let text = std::mem::take(&mut self.draft);
            self.keep_draft(&before, text);
        }
        self.draft = self.drafts.remove(id).unwrap_or_default();
        self.current = Some(id.to_string());
        self.reading = Reading::Conversation;
        self.hit = None;
        self.hover = None;
        self.lit = None;
        self.quote = None;
        self.over = Over::Nothing;
        self.side = Side::People;
        self.query.clear();
        self.team = Some(team).filter(|t| self.index.team(t).is_some());
        self.last_open.insert(self.team.clone().unwrap_or_default(), id.to_string());
        self.fields_changed = true;
        self.focus = (!self.phone).then_some(ids::COMPOSER_FIELD);
        self.win = ListWindow::at_end();
        self.at_end = true;
        self.line_above = false;
        self.scroll = Some(ScrollTo::End);
        self.end_tries = END_TRIES;
        self.keep_read();
        self.line = line;
        crate::engine::track(self, id, false);
        println!("AZCHAT_OPEN {id}");
    }

    /// The text typed into the conversation (or the thread) `id` is kept for its next visit; a blank one is not.
    fn keep_draft(&mut self, id: &str, text: String) {
        if text.trim().is_empty() {
            self.drafts.remove(id);
        } else {
            self.drafts.insert(id.to_string(), text);
        }
    }

    /// Opens the thread of message `root` (none: closes it). An answer begun in the thread before stays with that thread.
    pub(crate) fn show_thread(&mut self, root: Option<String>) {
        if self.thread == root {
            return;
        }
        if let Some(before) = self.thread.take() {
            let text = std::mem::take(&mut self.thread_draft);
            self.keep_draft(&before, text);
        }
        self.thread_draft = root.as_ref().and_then(|id| self.drafts.remove(id)).unwrap_or_default();
        self.thread_to_end = root.is_some();
        self.thread = root;
        self.fields_changed = true;
    }

    /// The edit in the composer ends (sent, given up, or the conversation is left): what was typed before it is there again.
    pub(crate) fn end_edit(&mut self) {
        if self.editing.take().is_some() {
            self.draft = std::mem::take(&mut self.before_edit);
            self.fields_changed = true;
        }
    }

    /// Everything of the open conversation is read; the line of the new messages goes (the person left it, sent into it, or asked).
    pub(crate) fn mark_read(&mut self) {
        self.keep_read();
        self.line = self.current_space().map(|s| s.read.clone()).unwrap_or_default();
    }

    /// The row of the first new message, if the list has one.
    pub(crate) fn line_row(&self) -> Option<usize> {
        let log = self.current_log()?;
        let line = &self.line;
        // nothing new: the list is not gone through for it
        if log.unread(line, &self.me).count == 0 {
            return None;
        }
        log.top_level(limits::MAX_LISTED)
            .iter()
            .position(|m| (m.ts, m.id.as_str()) > (line.ts, line.id.as_str()) && m.sender != self.me && !m.deleted)
    }

    /// Moves the read marker of the open conversation to its end and keeps it, so that a restart does not count what was read as new.
    /// The line of the new messages stays where it is.
    pub(crate) fn keep_read(&mut self) {
        let Some(id) = self.current.clone() else { return };
        let now = self.now_ms();
        let Some(end) = self.logs.get(&id).map(|log| log.marker_at_end(now)) else { return };
        let Some(sp) = self.index.find_mut(&id) else { return };
        match sp.read_to(end, now) {
            Mark::Moved => actions::save_index(self),
            Mark::Stays => {}
        }
    }

    /// Whether the person reads the open conversation now: it is what the window shows, and the window is in front.
    pub(crate) fn is_reading(&self, room: &str, window_in_front: bool) -> bool {
        window_in_front
            && self.current.as_deref() == Some(room)
            && matches!(self.reading, Reading::Conversation)
            && self.query.trim().is_empty()
            && !kit::settings_open(&self.kit)
    }

    /// The open conversation is left for another: it is read, unless the person had scrolled up and new messages came below. Those stay
    /// new: nobody saw them.
    pub(crate) fn leave_behind(&mut self) {
        if self.at_end {
            self.mark_read();
        }
    }

    /// Whether nobody but this person is in the open conversation, as the service says, and it needs an invitation: a channel of a team
    /// fills by itself.
    pub(crate) fn is_alone(&self) -> bool {
        let Some(sp) = self.current_space() else { return false };
        let fills = !sp.team.is_empty() && sp.team != sp.id;
        !fills && self.net.was_read(&sp.id) && self.net.people(&sp.id).iter().all(|p| p.device == self.me)
    }

    /// Whether something is to be scrolled or to get the focus once the window is built (`scroll_later`).
    pub(crate) fn wants_scroll(&self) -> bool {
        self.scroll.is_some() || self.focus.is_some() || self.thread_to_end
    }

    /// Where the line of the new messages stands: it goes when the conversation is left (`mark_read`).
    pub(crate) fn read_marker(&self) -> Marker {
        self.line.clone()
    }

    /// Writes an entry into the open conversation.
    pub(crate) fn write(&mut self, entry: Entry) -> Option<String> {
        let room = self.current.clone()?;
        self.write_in(&room, entry)
    }

    /// Writes an entry into conversation `room`: applied to its log at once (it is on its way), kept in the store.
    pub(crate) fn write_in(&mut self, room: &str, entry: Entry) -> Option<String> {
        let room = room.to_string();
        let mut entry = entry.limited()?;
        let now = next_stamp(self.now_ms(), self.last_stamp);
        self.last_stamp = now;
        entry.ts = now;
        entry.name = self.name_for_records();
        // A conversation kept up to date with the service dates and numbers what it sends (the room's clock): that record is the one
        // that is listed and kept, and it goes out as soon as the room holds a key. Without one the record stays on this device.
        let sent = self.identity.as_ref().and_then(|me| self.net.send(&room, me, entry.clone(), now));
        // one that is not kept up to date now (there is a limit) or was closed: it goes out once it is again (`engine::send_unsent`)
        let goes_out = sent.is_some() || self.identity.is_some() && self.net.enabled() && self.has_way_out(&room);
        let record = match sent {
            Some(sent) => Record::of(&sent),
            None => Record { id: azul_room_core::crypto::new_message_id().ok()?, sender: self.me.clone(), entry },
        };
        let id = record.id.clone();
        if goes_out {
            self.unsent.entry(room.clone()).or_default().push(record.clone());
            self.keep_unsent();
        }
        self.logs.entry(room.clone()).or_default().apply(&record);
        let said = matches!(record.entry.kind, azul_room_core::entry::Kind::Msg | azul_room_core::entry::Kind::Call);
        if let Some(sp) = self.index.find_mut(&room) {
            sp.heard([&record]);
        }
        // what it could not write waits in `unkept`, and the window says why
        let _kept = self.keep(&room, std::slice::from_ref(&record));
        if said && record.entry.to.is_none() && self.current.as_deref() == Some(room.as_str()) {
            self.win = ListWindow::at_end();
            self.at_end = true;
            self.scroll = Some(ScrollTo::End);
            self.end_tries = END_TRIES;
        }
        Some(id)
    }

    /// Whether what is written into `room` can reach others at all: its link names the room and holds the key to it.
    fn has_way_out(&self, room: &str) -> bool {
        self.index.find(room).and_then(|sp| read_chat_link(&sp.link)).is_some_and(|(_, secret)| secret.is_some())
    }

    /// The ids of what has not left this device are kept: a restart sends it (`engine::send_unsent`).
    pub(crate) fn keep_unsent(&mut self) {
        let Some(store) = self.store.as_ref() else { return };
        let ids: BTreeMap<String, Vec<String>> =
            self.unsent.iter().map(|(room, records)| (room.clone(), records.iter().map(|r| r.id.clone()).collect())).collect();
        if let Err(e) = store.write_unsent(&ids) {
            self.notice = t_args("azchat-store-failed", &[("why", Arg::from(e.to_string()))]);
        }
    }

    /// Whether this device's record `id` of the open conversation has not left it yet.
    pub(crate) fn is_unsent(&self, id: &str) -> bool {
        self.current.as_ref().and_then(|room| self.unsent.get(room)).is_some_and(|records| records.iter().any(|r| r.id == id))
    }

    /// What a message that has not left this device says.
    pub(crate) fn unsent_word(&self, id: &str) -> &'static str {
        let room = self.current.as_deref().unwrap_or_default();
        match self.net.standing(room, id) {
            Standing::NotSent(_) => "azmeet-not-sent",
            Standing::OnItsWay | Standing::Sent => "azchat-sending",
        }
    }

    pub(crate) fn name_for_records(&self) -> String {
        if self.name.is_empty() {
            t("azchat-default-name")
        } else {
            self.name.clone()
        }
    }

    /// Keeps records in the store (the sample keeps nothing), and what could not be written before with them. A store that cannot write
    /// says so in the window for as long as it is so (`ui_composer::said`).
    pub(crate) fn keep(&mut self, room: &str, records: &[Record]) -> Kept {
        let mut all = self.unkept.remove(room).map(|left| left.records).unwrap_or_default();
        all.extend_from_slice(records);
        let kept = self.write_down(room, &all);
        let left = match &kept {
            Kept::Whole | Kept::NoStore => None,
            Kept::Not(why) => Some(Unkept { records: all, why: why.clone() }),
        };
        if let Some(left) = left {
            self.unkept.insert(room.to_string(), left);
        }
        self.unkept_changed();
        kept
    }

    /// [`ChatApp::unkept`] has another length.
    pub(crate) fn unkept_changed(&mut self) {
        self.backup.unkept = self.unkept.len();
        if self.unkept.is_empty() {
            self.close.told = false;
        }
    }

    /// Writes `records`. The window waits for it, so it is one file: what a message changes in the list of the conversations comes from
    /// the messages again at the next start ([`Space::heard`]).
    pub(crate) fn write_down(&mut self, room: &str, records: &[Record]) -> Kept {
        let Some(store) = self.store.as_mut() else { return Kept::NoStore };
        match store.append(room, records) {
            Ok(segments) => {
                self.backup.waiting += segments;
                Kept::Whole
            }
            Err(e) => Kept::Not(t_args("azchat-store-failed", &[("why", Arg::from(e.to_string()))])),
        }
    }

    /// What could not be written is tried again.
    pub(crate) fn keep_again(&mut self) {
        for room in self.unkept.keys().cloned().collect::<Vec<String>>() {
            // what still does not land stays in `unkept`
            let _still = self.keep(&room, &[]);
        }
    }

    /// The window is asked to close: what could not be written is tried once more, then the person is told, and the next close goes
    /// without it.
    pub(crate) fn close_step(&mut self) -> MainClose {
        self.keep_again();
        // the store writes here, not on a thread: nothing is on its way
        self.close.request(false, self.unkept.len())
    }

    /// The people the picker lists: the company directory's, and everybody who is in a conversation with this device.
    pub(crate) fn contacts(&self) -> Vec<Contact> {
        let mut out = azul_chat_core::people::contacts(self.directory.as_ref(), &self.me);
        let mut known: HashSet<String> = out.iter().map(|c| c.id.clone()).collect();
        for sp in self.index.spaces.iter().filter(|sp| sp.state == SpaceState::Active) {
            for p in sp.people.iter().filter(|p| p.device != self.me && !p.name.is_empty() && !self.index.is_blocked(&p.device)) {
                if known.insert(p.device.clone()) {
                    out.push(Contact { id: p.device.clone(), name: p.name.clone(), reachable: true });
                }
            }
        }
        out.sort_by_key(|c| c.name.to_lowercase());
        out
    }

    /// Before a layout: the list's window fits the list as it is, the pictures it shows are decoded, the blocked are hidden.
    fn prepare(&mut self) {
        for log in self.logs.values_mut() {
            log.hide(&self.index.blocked);
        }
        self.pictures.begin();
        let list_width = self.list_width();
        let ChatApp { logs, current, win, pictures, me, own_face, index, .. } = self;
        if let Some(face) = own_face {
            pictures.keep_face(me, face);
        }
        let Some(room) = current.as_deref() else { return };
        for sp in index.spaces.iter().filter(|sp| sp.id == room || sp.kind != SpaceKind::Channel) {
            let Some(log) = logs.get(&sp.id) else { continue };
            for p in sp.people.iter().filter(|p| p.device != *me) {
                if let Some(face) = log.places().face(&p.device) {
                    pictures.keep_face(&p.device, face);
                }
            }
        }
        let Some(log) = logs.get(room) else { return };
        let rows = log.top_level(limits::MAX_LISTED);
        win.fit(rows.len(), |i| rows[i].id.as_str(), |i| ui_messages::guess_height(rows[i], list_width));
        // the newest first: they are what is looked at
        for m in rows[win.first..win.end].iter().rev() {
            pictures.keep_files(&m.id, &m.files);
        }
    }

    /// How wide the message list is about (for the guesses of rows that are not built).
    pub(crate) fn list_width(&self) -> f32 {
        let (width, _) = self.window;
        if self.phone {
            return width;
        }
        let pane = if self.thread.is_some() || !self.query.trim().is_empty() {
            380.0
        } else if self.shows_people() {
            244.0
        } else {
            0.0
        };
        (width - 312.0 - pane).max(200.0)
    }

    /// Whether the people (or the pinned messages) stand at the right: asked for, and there is room.
    pub(crate) fn shows_people(&self) -> bool {
        // a narrow window keeps its room for the messages until the people are asked for
        let people = if self.window.0 >= 1_000.0 { self.people_open } else { self.people_narrow };
        !self.phone && self.current.is_some() && (self.side == Side::Pins || people)
    }
}

/// Fills the app with the sample (the scenes and `--sample`): the people, the conversations and their messages, at the fixed time of
/// the scenes.
pub(crate) fn load_sample(s: &mut ChatApp) {
    let now = SAMPLE_NOW_MS;
    let Sample { me, people, mut index, mut records } = sample::sample(now);
    let language = azul_appkit::l10n::locale();
    let say = |text: &mut String| azul_appkit::sample::say(&language, text, crate::sample_de::GERMAN);
    for space in &mut index.spaces {
        say(&mut space.title);
        say(&mut space.topic);
    }
    for record in records.values_mut().flatten() {
        say(&mut record.entry.text);
        say(&mut record.entry.title);
        record.entry.files.iter_mut().for_each(|file| say(&mut file.name));
    }
    s.me = me.device;
    if s.name.is_empty() {
        s.name = me.name;
    }
    s.index = index;
    s.logs.clear();
    for (room, recs) in &records {
        let mut log = Log::new();
        // the people's pictures, and the bytes of the files that came inside a message
        for (i, p) in people.iter().enumerate() {
            if let Some(face) = sample::face(&p.device) {
                let entry = Entry::face(azul_pim::data_uri::encode_base64(face), face.len() as u64, 1);
                log.apply(&Record { id: format!("face{i}"), sender: p.device.clone(), entry });
            }
        }
        for r in recs {
            let mut r = r.clone();
            for file in &mut r.entry.files {
                if let Some(bytes) = sample::file(&file.name) {
                    file.data = azul_pim::data_uri::encode_base64(bytes);
                }
            }
            log.apply(&r);
        }
        s.logs.insert(room.clone(), log);
    }
    s.own_face = sample::face(sample::ME).map(azul_pim::data_uri::encode_base64);
    s.present = sample::ONLINE.iter().map(|d| (*d).to_string()).collect();
    s.in_voice.clear();
    for (room, who) in sample::in_voice() {
        s.in_voice.entry(room).or_default().push(who.to_string());
    }
    s.fixed_now = Some(now);
    s.clock = Clock::Fixed(0);
    let home = sample::room_id(1);
    s.line = s.index.find(&home).map(|sp| sp.read.clone()).unwrap_or_default();
    s.team = Some(home.clone());
    s.current = Some(home);
    s.reading = Reading::Conversation;
    s.win = ListWindow::at_end();
    s.scroll = Some(ScrollTo::End);
    s.end_tries = END_TRIES;
    println!("AZCHAT_LOADED {}", s.index.spaces.len());
}

/// The sample before anybody wrote: the window of a first start.
pub(crate) fn empty_sample(s: &mut ChatApp) {
    s.index = Index::default();
    s.logs.clear();
    s.present.clear();
    s.in_voice.clear();
    s.name.clear();
    s.identity = Identity::generate().ok();
    s.own_face = None;
    s.pictures.forget_face(&s.me);
    (s.team, s.current, s.scroll) = (None, None, None);
    s.line = Marker::default();
}

/// The time of the sample: 2027-01-15 10:40 UTC (a Friday).
pub(crate) const SAMPLE_NOW_MS: u64 = 1_800_009_600_000;

// ==== Words ====

/// The time of day of a message, `10:42`, in the local time zone.
pub(crate) fn clock_text(ts_ms: u64, offset_secs: i64) -> String {
    let secs = (ts_ms / 1000) as i64 + offset_secs;
    let day_secs = secs.rem_euclid(86_400);
    format!("{:02}:{:02}", day_secs / 3600, (day_secs % 3600) / 60)
}

/// The heading of a day: Today, Yesterday, the weekday inside a week, the date after it.
pub(crate) fn day_text(day: i64, today: i64) -> String {
    use chrono::{Datelike, NaiveDate};
    match today - day {
        0 => t("azchat-today"),
        1 => t("azchat-yesterday"),
        _ => {
            let date = NaiveDate::from_num_days_from_ce_opt((day + 719_163) as i32);
            match date {
                Some(d) if (2..7).contains(&(today - day)) => azul_appkit::l10n::date_text(
                    azul_appkit::l10n::DateStyle::Weekday,
                    d.year(),
                    d.month(),
                    d.day(),
                    d.weekday().num_days_from_monday(),
                ),
                Some(d) => azul_appkit::l10n::date_text(
                    azul_appkit::l10n::DateStyle::Date,
                    d.year(),
                    d.month(),
                    d.day(),
                    d.weekday().num_days_from_monday(),
                ),
                None => String::new(),
            }
        }
    }
}

// ==== The start ====

/// The app's start: switches, the kit (settings, data root), the window.
pub fn start() {
    let args = match AppArgs::from_env(&SPEC) {
        Ok(a) => a,
        Err(message) => {
            println!("{message}");
            std::process::exit(if message.contains("USAGE") { 0 } else { 2 });
        }
    };
    let kit_ref = kit::create_kit(SPEC, ABOUT, &SHORTCUTS, &APP_CATEGORIES, args.clone());
    if args.screen.as_deref() == Some("settings") {
        kit::open_settings(&kit_ref, None);
    }
    let mut app = ChatApp::new(kit_ref.clone(), &args);
    let mut config = kit::app_config(&kit_ref);
    let _words = crate::l10n::register(&mut config);
    if !app.sample {
        app.holder = one_program::hold_or_end("AzChat", &app.data_root, "chat");
    }
    crate::e2e_ops::register_ops(&mut config);
    // The phone's layout asked for on a desktop (`AZCHAT_FORM=phone`: the scenarios and the pictures) is a phone's window.
    let (size, minimum) = if app.form == FormFactor::Phone {
        ((411.0, 760.0), (320.0, 480.0))
    } else {
        ((1280.0, 800.0), (800.0, 520.0))
    };
    // a phone's window draws under the system bars: the tab strip takes the status bar's place (`azul_appkit::shell`)
    let window = azul_appkit::shell::for_the_phone(kit::window_options(&kit_ref, layout, size, minimum, on_window_created));
    azlin_app_identity::this_app!().create_app(RefAny::new(app), config).run(window);
}

/// The app's life: on a phone the system lets the app look for messages now and then while it is not on the screen
/// (`azul_appkit::background`). The next tick of the clock (`net_http.rs`) asks the service.
extern "C" fn on_lifecycle(mut data: RefAny, info: CallbackInfo) -> Update {
    if let Some(mut s) = data.downcast_mut::<ChatApp>() {
        match info.get_lifecycle_event().into_option() {
            Some(LifecycleEvent::Paused) => {
                let brief = azul_appkit::background::sleeps(&s.kit);
                s.net.set_brief(brief);
            }
            Some(LifecycleEvent::Resumed) => s.net.set_brief(false),
            Some(LifecycleEvent::CheckNow) => s.net.look_now(),
            _ => {}
        }
    };
    Update::DoNothing
}

extern "C" fn on_window_created(mut data: RefAny, mut info: CallbackInfo) -> Update {
    info.set_lifecycle_handler(data.clone(), on_lifecycle);
    info.set_open_handler(data.clone(), crate::open::on_open);
    crate::net_http::start_tick(&mut info, &data);
    crate::peer_link::start_pump(&mut info, &data);
    crate::backup_run::start_timer(&mut info, &data);
    azul_appkit::notice::watch::<ChatApp>(&data, &mut info);
    let Some(mut s) = data.downcast_mut::<ChatApp>() else {
        return Update::DoNothing;
    };
    if let Some(holder) = s.holder.take() {
        one_program::watch(holder, &mut info);
    }
    kit::on_window_created(&s.kit, &mut info);
    azul_appkit::background::offer(&s.kit, &mut info);
    azul_appkit::at_login::offer(&s.kit, &mut info, LOGIN_ITEM);
    if s.sample {
        load_sample(&mut s);
        apply_start_screen(&mut s);
        drop(s);
        scroll_later(&mut info, &data);
        return Update::RefreshDom;
    }
    drop(s);
    crate::identity::load_identity(&mut data, &mut info);
    scroll_later(&mut info, &data);
    Update::RefreshDom
}

/// The screen `--screen` asked for, once the conversations are there.
pub(crate) fn apply_start_screen(s: &mut ChatApp) {
    s.reading = match s.start_screen.as_str() {
        "new" => Reading::New(NewForm::of(NewKind::Team)),
        "join" => Reading::Join(String::new()),
        "members" => Reading::Members,
        "storage" => Reading::Storage,
        _ => Reading::Conversation,
    };
}

// ==== The window ====

/// The body of the window: a column as tall as the window.
const WINDOW_BODY_CSS: &str = "display: flex; flex-direction: column; height: 100%; margin: 0px;";

extern "C" fn layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    // Reading the mode makes a light / dark switch rebuild the window; the layout's language says the words.
    let dark = matches!(info.get_mode(), azul::css::DarkLightMode::Dark);
    let app = data.clone();
    if let Some(mut s) = data.downcast_mut::<ChatApp>() {
        let phone = s.form.resolved() == FormFactor::Phone;
        s.set_phone(phone);
        s.dark = dark;
        s.window = (info.get_window_width(), info.get_window_height());
        s.prepare();
    }
    let Some(guard) = data.downcast_ref::<ChatApp>() else {
        return Dom::create_body();
    };
    let s = &*guard;
    Dom::create_body()
        .with_css(format!("{WINDOW_BODY_CSS} background: {};", crate::look::ground(dark, s.phone)))
        .with_child(ui_frame::window(s, &app, &info))
        .with_callback(EventFilter::Window(WindowEventFilter::VirtualKeyDown), app.clone(), on_key)
        .with_callback(EventFilter::Window(WindowEventFilter::VirtualKeyUp), app.clone(), on_key_up)
        .with_callback(EventFilter::Window(WindowEventFilter::WindowFocusReceived), app.clone(), on_window_in_front)
        .with_callback(EventFilter::Window(WindowEventFilter::CloseRequested), app.clone(), on_close_requested)
        .with_callback(EventFilter::Window(WindowEventFilter::CopyAnswered), app.clone(), on_copy_answer)
        .with_callback(EventFilter::Window(WindowEventFilter::KeyringResult), app, crate::identity::on_keyring_result)
}

extern "C" fn on_close_requested(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut s) = data.downcast_mut::<ChatApp>() else {
        return Update::DoNothing;
    };
    match s.close_step() {
        MainClose::Close => {
            // The key of the backup does not outlive the window on the clipboard.
            azul_appkit::secret_clipboard::forget_copied(&mut info);
            Update::DoNothing
        }
        MainClose::Wait | MainClose::Tell => {
            info.prevent_window_close();
            Update::RefreshDom
        }
    }
}

/// The clipboard has answered a copy of this window.
extern "C" fn on_copy_answer(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, _| actions::copy_answered(s, info))
}

/// The window comes to the front: what arrived in the open conversation meanwhile is read now (its line stays).
extern "C" fn on_window_in_front(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app_if(&mut data, &mut info, |s, _info, _| {
        let Some(room) = s.current.clone() else { return false };
        let before = s.current_space().map(|sp| sp.read.clone());
        if s.is_reading(&room, true) && s.at_end {
            s.keep_read();
        }
        s.current_space().map(|sp| sp.read.clone()) != before
    })
}

impl azul_appkit::notice::NoticeHost for ChatApp {
    fn notice(&self) -> &str {
        &self.notice
    }

    fn clear_notice(&mut self) {
        self.notice.clear();
    }

    fn say(&mut self, sentence: String) {
        self.notice = sentence;
    }
}

/// Runs `f` on the app's state; the window is rebuilt afterwards.
pub(crate) fn with_app(app: &mut RefAny, info: &mut CallbackInfo, f: impl FnOnce(&mut ChatApp, &mut CallbackInfo, &RefAny)) -> Update {
    with_app_if(app, info, |s, info, handle| {
        f(s, info, handle);
        true
    })
}

/// [`with_app`] where `f` says whether anything changed: the window is rebuilt only then.
pub(crate) fn with_app_if(
    app: &mut RefAny,
    info: &mut CallbackInfo,
    f: impl FnOnce(&mut ChatApp, &mut CallbackInfo, &RefAny) -> bool,
) -> Update {
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<ChatApp>() else {
        return Update::DoNothing;
    };
    let changed = f(&mut guard, info, &handle);
    if std::mem::take(&mut guard.fields_changed) {
        actions::set_composer_text(info, ids::COMPOSER_FIELD, &guard.draft);
        actions::set_composer_text(info, ids::THREAD_FIELD, &guard.thread_draft);
        actions::set_composer_text(info, ids::SEARCH, &guard.query);
        fit_fields(&mut guard, info);
    }
    if changed {
        stay_at_end(&mut guard);
        if guard.wants_scroll() {
            scroll_later(info, &handle);
        }
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// The fields are as tall as what is in them. Whether one of them changed.
pub(crate) fn fit_fields(s: &mut ChatApp, info: &CallbackInfo) -> bool {
    let wide = |id: AzString| {
        let node = info.get_node_id_by_id_attribute(ROOT, id);
        (node.into_raw() != 0).then(|| info.get_node_size(DomNodeId { dom: ROOT, node }).into_option()).flatten().map(|size| size.width)
    };
    let before = (s.draft_height, s.thread_height);
    s.draft_height = wide(ids::COMPOSER_FIELD).map_or(0.0, |width| crate::field::height_for(info, &s.draft, width));
    s.thread_height = wide(ids::THREAD_FIELD).map_or(0.0, |width| crate::field::height_for(info, &s.thread_draft, width));
    before != (s.draft_height, s.thread_height)
}

/// A list that stands at its end stays there when the room for it changes (the composer grows, a pane opens).
pub(crate) fn stay_at_end(s: &mut ChatApp) {
    if s.at_end && s.scroll.is_none() && matches!(s.reading, Reading::Conversation) {
        s.scroll = Some(ScrollTo::End);
        s.end_tries = END_TRIES;
    }
}

/// Scrolls the message list and moves the focus a moment after the window is rebuilt (`ChatApp::scroll`, `ChatApp::focus`).
pub(crate) fn scroll_later(info: &mut CallbackInfo, app: &RefAny) {
    let timer = Timer::create(app.clone(), on_scroll, info.get_system_time_fn())
        .with_delay(Duration::System(SystemTimeDiff::from_millis(SCROLL_DELAY_MS)));
    info.add_timer(TimerId::unique(), timer);
}

extern "C" fn on_scroll(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let (target, focus, thread) =
        data.downcast_mut::<ChatApp>().map(|mut s| (s.scroll.take(), s.focus.take(), std::mem::take(&mut s.thread_to_end))).unwrap_or_default();
    if thread {
        let node = info.callback_info.get_node_id_by_id_attribute(ROOT, ids::THREAD_END);
        if node.into_raw() != 0 {
            info.callback_info.scroll_node_into_view(DomNodeId { dom: ROOT, node }, ScrollIntoViewOptions::end().with_instant());
        }
    }
    if let Some(id) = focus {
        let field = id == ids::COMPOSER_FIELD || id == ids::THREAD_FIELD;
        let node = info.callback_info.get_node_id_by_id_attribute(ROOT, id);
        if let Some(index) = node.into_raw().checked_sub(1) {
            info.callback_info.set_focus_to_node(ROOT, NodeId::create(index));
            if field {
                // what was put in the field (a name, a sign, a message to edit) is gone on with at its end
                info.callback_info.move_cursor_to_document_end(DomNodeId { dom: ROOT, node }, false);
            }
        }
    }
    let id = match target {
        Some(ScrollTo::End) => Some((ids::MESSAGES_END, ScrollIntoViewOptions::end())),
        Some(ScrollTo::Row(i)) => Some((ids::message_row(i), ScrollIntoViewOptions::center())),
        Some(ScrollTo::Line) => Some((ids::UNREAD_LINE, ScrollIntoViewOptions::center())),
        None => None,
    };
    if let Some((id, how)) = id {
        let node = info.callback_info.get_node_id_by_id_attribute(ROOT, id);
        if node.into_raw() != 0 {
            info.callback_info.scroll_node_into_view(DomNodeId { dom: ROOT, node }, how.with_instant());
        }
        look_later(&mut info.callback_info, &data);
    }
    TimerCallbackReturn::terminate_unchanged()
}

/// Looks at the list once a scroll or a rebuild has landed.
fn look_later(info: &mut CallbackInfo, app: &RefAny) {
    let look = Timer::create(app.clone(), on_look, info.get_system_time_fn())
        .with_delay(Duration::System(SystemTimeDiff::from_millis(SCROLL_DELAY_MS)));
    info.add_timer(TimerId::unique(), look);
}

/// How often a list that is to stand at its end is sent there: the rows that are built on the way are not as tall as they were guessed.
pub(crate) const END_TRIES: u8 = 6;

extern "C" fn on_look(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let app = data.clone();
    let info = &mut info.callback_info;
    let mut changed = false;
    if let Some(mut guard) = data.downcast_mut::<ChatApp>() {
        let s = &mut *guard;
        crate::tool_bar::follow(s, info);
        if s.end_tries > 0 && !list_at_end(info) {
            // on its way to the end: what lies between is not built
            s.end_tries -= 1;
            s.scroll = Some(ScrollTo::End);
            scroll_later(info, &app);
        } else {
            s.end_tries = 0;
            changed = tend_list(s, &app, info);
        }
    }
    if changed {
        TimerCallbackReturn::terminate_and_refresh_dom()
    } else {
        TimerCallbackReturn::terminate_unchanged()
    }
}

/// The place of the node `id` in the window, and its size.
pub(crate) fn place_of(info: &CallbackInfo, id: AzString) -> Option<(f32, f32)> {
    let node = info.get_node_id_by_id_attribute(ROOT, id);
    if node.into_raw() == 0 {
        return None;
    }
    let node = DomNodeId { dom: ROOT, node };
    let at = info.get_node_position(node).into_option()?;
    let size = info.get_node_size(node).into_option()?;
    Some((at.y, size.height))
}

/// Notes whether the list stands at its end and whether the line of the new messages is above what is seen. Whether that changed.
fn look_at_list(s: &mut ChatApp, info: &CallbackInfo) -> bool {
    let at_end = list_at_end(info);
    let list = place_of(info, ids::MESSAGES);
    let line_above = match (place_of(info, ids::UNREAD_LINE), list) {
        (Some((line, height)), Some((top, _))) => line + height < top + scrolled(info),
        // the line stands on a row that is not built: above, when the list has one at all
        _ => s.line_row().is_some_and(|row| row < s.win.first),
    };
    let changed = (at_end, line_above) != (s.at_end, s.line_above);
    s.at_end = at_end;
    s.win.follows = at_end;
    s.line_above = line_above;
    if at_end && s.current_space().is_some_and(|sp| s.current_log().is_some_and(|l| l.unread(&sp.read, &s.me).count > 0)) {
        s.keep_read();
        return true;
    }
    changed
}

/// Whether the rows that are built fill all that is seen of the list (a list that is shorter than its room does).
pub(crate) fn list_is_filled(info: &CallbackInfo) -> bool {
    let places = (place_of(info, ids::MESSAGES), place_of(info, ids::MESSAGES_START), place_of(info, ids::MESSAGES_BUILT_END));
    let (Some((top, view)), Some((start, _)), Some((end, _))) = places else { return false };
    let seen = top + scrolled(info);
    let whole = list_node(info).and_then(|node| info.get_scroll_node_info(ROOT, node).into_option()).is_none_or(|list| list.max_scroll_y <= 1.0);
    whole || (start <= seen + 1.0 && end + 16.0 >= seen + view)
}

/// How far the message list is scrolled, px.
pub(crate) fn scrolled(info: &CallbackInfo) -> f32 {
    list_node(info).and_then(|node| info.get_scroll_node_info(ROOT, node).into_option()).map_or(0.0, |list| list.current_offset.y)
}

fn list_node(info: &CallbackInfo) -> Option<NodeId> {
    info.get_node_id_by_id_attribute(ROOT, ids::MESSAGES).into_raw().checked_sub(1).map(NodeId::create)
}

/// The list was scrolled.
pub(crate) extern "C" fn on_list_scroll(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<ChatApp>() else { return Update::DoNothing };
    let s = &mut *guard;
    crate::tool_bar::hide(s, &mut info);
    // a list that is on its way to its end (`on_look`) is left alone until it is there
    if s.end_tries == 0 && tend_list(s, &app, &mut info) {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// Builds the rows where the edge of what is built comes near what is seen, so that what is seen stays where it is (`list_window.rs`).
/// While something was missing the list is looked at again after the rebuild. Whether the window is to be built again.
fn tend_list(s: &mut ChatApp, app: &RefAny, info: &mut CallbackInfo) -> bool {
    let list_id = info.get_node_id_by_id_attribute(ROOT, ids::MESSAGES);
    let Some(node) = list_node(info) else { return false };
    let Some(list) = info.get_scroll_node_info(ROOT, node).into_option() else { return false };
    let (Some((_, view)), Some((start, _)), Some((end, _))) =
        (place_of(info, ids::MESSAGES), place_of(info, ids::MESSAGES_START), place_of(info, ids::MESSAGES_BUILT_END))
    else {
        return false;
    };
    let shown = look_at_list(s, info);
    let (offset, built) = (list.current_offset.y, end - start);
    let width = s.list_width();
    // the rows are read anew for each step: the log is borrowed while the window changes
    macro_rules! with_rows {
        (|$rows:ident, $win:ident| $body:expr) => {{
            let ChatApp { logs, current, win: $win, .. } = &mut *s;
            let Some(log) = current.as_ref().and_then(|room| logs.get(room)) else { return shown };
            let $rows = log.top_level(limits::MAX_LISTED);
            if $win.end > $rows.len() {
                return shown;
            }
            $body
        }};
    }
    let guess = |m: &Message| ui_messages::guess_height(m, width);
    let caught_up = with_rows!(|rows, win| win.catch_up(offset, view, built, |i| rows[i].id.as_str(), |i| guess(rows[i])));
    if !caught_up {
        match s.win.want(offset, view, built) {
            Some(Want::Above(first)) => {
                // a jump needs more than a step: as many rows as reach over what is seen
                let first = with_rows!(|rows, win| win.reach_above(first, offset - view, |i| guess(rows[i])));
                // their pictures are measured as tall as they will be drawn: looked at first
                let ChatApp { logs, current, win, pictures, .. } = &mut *s;
                if let Some(log) = current.as_ref().and_then(|room| logs.get(room)) {
                    for m in log.top_level(limits::MAX_LISTED).iter().take(win.first).skip(first) {
                        pictures.keep_files(&m.id, &m.files);
                    }
                }
                let place = info.get_node_size(DomNodeId { dom: ROOT, node: list_id }).into_option().map_or(400.0, |size| size.width);
                let height = info.measure_dom(ui_messages::measured(s, app, first, s.win.first), LogicalSize::create(place, f32::INFINITY)).height;
                let wrong = with_rows!(|rows, win| win.extend_above(first, height, |i| rows[i].id.as_str()));
                if wrong != 0.0 {
                    info.scroll_to(ROOT, list_id, LogicalPosition::create(0.0, (offset + wrong).max(0.0)));
                }
            }
            Some(Want::Below(to)) => {
                let to = with_rows!(|rows, win| win.reach_below(to, built, offset + view * 2.0, |i| guess(rows[i])));
                let gone = |row: usize| place_of(info, ids::message_row(row)).map_or(0.0, |(y, _)| y - start);
                with_rows!(|rows, win| win.extend_below(to, |i| rows[i].id.as_str(), gone));
            }
            None => return shown,
        }
    }
    look_later(info, app);
    true
}

/// How near its end the message list is taken to be read to the end, px (the last message is in view).
const AT_END_PX: f32 = 80.0;

/// Whether the message list stands at its end (a list that is not there, or does not scroll, does).
pub(crate) fn list_at_end(info: &CallbackInfo) -> bool {
    stands_at_end(info, ids::MESSAGES)
}

/// The same for the answers of the open thread.
pub(crate) fn thread_at_end(info: &CallbackInfo) -> bool {
    stands_at_end(info, ids::THREAD)
}

fn stands_at_end(info: &CallbackInfo, list: AzString) -> bool {
    let node = info.get_node_id_by_id_attribute(ROOT, list);
    let Some(index) = node.into_raw().checked_sub(1) else { return true };
    info.get_scroll_node_info(ROOT, NodeId::create(index))
        .into_option()
        .is_none_or(|list| at_end(list.current_offset.y, list.max_scroll_y))
}

fn at_end(offset: f32, furthest: f32) -> bool {
    furthest - offset <= AT_END_PX
}

/// The window's keys: the kit's first, then the chat's.
extern "C" fn on_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(kit_ref) = data.downcast_ref::<ChatApp>().map(|s| s.kit.clone()) else {
        return Update::DoNothing;
    };
    if let Some(update) = kit::handle_key(&kit_ref, &mut info) {
        return update;
    }
    if kit::settings_open(&kit_ref) {
        return Update::DoNothing;
    }
    let Some(key) = info.get_current_keyboard_state().current_virtual_keycode.into_option() else {
        return Update::DoNothing;
    };
    let m = info.get_key_modifiers();
    let primary = m.primary_down();
    use azul::dom::VirtualKeyCode as K;
    match (key, primary, m.shift, m.alt) {
        (K::K, true, false, _) => actions::run(&mut data, &mut info, Action::Jump),
        (K::N, true, _, _) => actions::run(&mut data, &mut info, Action::New(NewKind::Message)),
        (K::F, true, _, _) => actions::run(&mut data, &mut info, Action::Find),
        (K::U, true, _, _) => actions::run(&mut data, &mut info, Action::TogglePeople),
        (K::M, true, true, _) => actions::run(&mut data, &mut info, Action::ToggleMute),
        (K::Escape, false, _, _) => actions::run(&mut data, &mut info, Action::Escape),
        _ => Update::DoNothing,
    }
}

/// The key among `wanted` that was held a moment ago and is not any more, and whether Shift and Alt were held with it. A text field
/// that has the focus keeps the arrow keys to itself when they go down; when they come up everybody hears it.
pub(crate) fn released(info: &CallbackInfo, wanted: &[azul::dom::VirtualKeyCode]) -> Option<(azul::dom::VirtualKeyCode, bool, bool)> {
    let before = info.get_previous_keyboard_state().into_option()?;
    let now = info.get_current_keyboard_state();
    let key = wanted.iter().copied().find(|key| before.pressed_virtual_keycodes.as_slice().contains(key))?;
    // Alt that goes up before the arrow ends the pair just as well
    let ended = !now.pressed_virtual_keycodes.as_slice().contains(&key) || (before.modifiers.alt && !now.modifiers.alt);
    ended.then_some((key, before.modifiers.shift, before.modifiers.alt))
}

/// Alt+Up and Alt+Down: the conversation before and after; with Shift the ones with something new.
extern "C" fn on_key_up(mut data: RefAny, mut info: CallbackInfo) -> Update {
    use azul::dom::VirtualKeyCode as K;
    match released(&info, &[K::Up, K::Down]) {
        Some((key, true, true)) => actions::run(&mut data, &mut info, Action::StepUnread(key == K::Down)),
        Some((key, false, true)) => actions::run(&mut data, &mut info, Action::StepConversation(key == K::Down)),
        _ => Update::DoNothing,
    }
}

// ==== The settings page ====

/// The settings page: the title row over the kit's page, the app's own sections first.
pub(crate) fn settings_page(s: &ChatApp, app: &RefAny) -> Dom {
    column(
        "flex-grow: 1; min-height: 0px;",
        vec![kit::title_row(SPEC.name), kit::settings_page_with_reload(&s.kit, settings_sections(s, app), app, reload_settings)],
    )
}

fn settings_sections(s: &ChatApp, app: &RefAny) -> Vec<AppSection> {
    let switch = |on: bool, name: &str, id: AzString, cb: SwitchOnToggleCallbackType| {
        Switch::create(on)
            .with_accessibility_name(label(name))
            .with_on_toggle(app.clone(), cb)
            .dom()
            .with_id(id)
    };
    let backup_note = match s.backup.standing() {
        backup_run::Standing::NoDrive => t("azchat-backup-not-signed-in"),
        backup_run::Standing::Whole => t("azchat-backup-up-to-date"),
        backup_run::Standing::Off
        | backup_run::Standing::NoKey
        | backup_run::Standing::NotLooked
        | backup_run::Standing::Failed(_)
        | backup_run::Standing::Unkept
        | backup_run::Standing::Behind(_)
        | backup_run::Standing::Unread(_) => crate::ui_screens::storage_words(&s.backup),
    };
    let mut rows = vec![
        kit::row(
            "azchat-set-name",
            TextInput::create()
                .with_text(s.name.as_str())
                .with_placeholder(label("azchat-name-placeholder"))
                .with_on_text_input(app.clone(), on_name_text as TextInputOnTextInputCallbackType)
                .with_on_focus_lost(app.clone(), on_name_blur as TextInputOnFocusLostCallbackType)
                .dom()
                .with_css(crate::ui_screens::field_style())
                .with_id(ids::SET_NAME),
        ),
        kit::row(
            "azchat-set-drive-dir",
            TextInput::create()
                .with_text(s.drive_typed.clone().or_else(|| s.drive_dir.as_ref().map(|d| d.display().to_string())).unwrap_or_default().as_str())
                .with_placeholder(label("azchat-drive-dir-placeholder"))
                .with_on_text_input(app.clone(), on_drive_dir_text as TextInputOnTextInputCallbackType)
                .with_on_focus_lost(app.clone(), on_drive_dir_blur as TextInputOnFocusLostCallbackType)
                .dom()
                .with_css(crate::ui_screens::field_style())
                .with_id(ids::SET_DRIVE_DIR),
        ),
        kit::row("azchat-set-face", face_row(s, app)),
        kit::row("azchat-set-notifications", switch(s.notifications, "azchat-set-notifications", ids::SET_NOTIFY, on_notify as SwitchOnToggleCallbackType)),
    ];
    rows.extend(azul_appkit::background::rows(&s.kit));
    rows.extend([
        kit::row("azchat-set-backup", switch(s.backup.on, "azchat-set-backup", ids::SET_BACKUP, on_backup as SwitchOnToggleCallbackType)),
        kit::note(&backup_note),
        blocked_rows(s, app),
    ]);
    vec![AppSection {
        category: 0,
        title: "azchat-settings-chat".to_string(),
        content: column("", rows),
    }]
}

/// The person's picture, and the ways to another one.
fn face_row(s: &ChatApp, app: &RefAny) -> Dom {
    let name = if s.name.is_empty() { t("azchat-you") } else { s.name.clone() };
    let press = |key: &str, id: AzString, action: Action| {
        azul::widgets::Button::create(label(key))
            .with_on_click(actions::action_ref(app, action), actions::on_action as azul::callbacks::ButtonOnClickCallbackType)
            .dom()
            .with_id(id)
    };
    let picture = crate::look::face(s.pictures.face(&s.me), &name, &s.me, 48)
        .with_css("display: flex; align-items: center; justify-content: center; border-radius: 50%; overflow: hidden; color: #ffffff; background: #2f7fc4;");
    let mut row = vec![picture, press("azchat-face-pick", ids::SET_FACE, Action::PickFace)];
    if s.own_face.is_some() {
        row.push(press("azchat-face-drop", ids::SET_FACE_DROP, Action::DropFace));
    }
    azul_appkit::pieces::flex_row("gap: 10px;", row)
}

/// The people this device blocked, each with the way back.
fn blocked_rows(s: &ChatApp, app: &RefAny) -> Dom {
    let name_of = |device: &str| {
        let known = s.index.spaces.iter().flat_map(|sp| sp.people.iter()).find(|p| p.device == device && !p.name.is_empty());
        known.map_or_else(|| t("azchat-someone"), |p| p.name.clone())
    };
    let rows: Vec<Dom> = s
        .index
        .blocked
        .iter()
        .enumerate()
        .map(|(i, device)| {
            let undo = azul::widgets::Button::create(label("azchat-unblock"))
                .with_on_click(actions::action_ref(app, Action::Unblock(device.clone())), actions::on_action as azul::callbacks::ButtonOnClickCallbackType)
                .dom()
                .with_id(ids::blocked(i));
            kit::row("azchat-blocked", azul_appkit::pieces::flex_row("gap: 10px;", vec![azul_appkit::pieces::text(name_of(device)), undo]))
        })
        .collect();
    column("", rows)
}

fn reload_settings(app: &mut RefAny, _info: &mut CallbackInfo, settings: &AppSettings) {
    if let Some(mut s) = app.downcast_mut::<ChatApp>() {
        s.name = settings.get("name").unwrap_or("").to_string();
        s.notifications = settings.get("notifications") != Some("off");
        let shown = s.name_for_records();
        s.net.rename(&shown);
    };
}

extern "C" fn on_name_text(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<ChatApp>() {
        crate::my_name::typed(&mut s, &state);
    }
    typed()
}

/// The name field was left: the name is kept in the settings.
extern "C" fn on_name_blur(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> Update {
    with_app_if(&mut data, &mut info, |s, info, _| {
        crate::my_name::typed(s, &state);
        crate::my_name::keep(s, info);
        false
    })
}

extern "C" fn on_drive_dir_text(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<ChatApp>() {
        s.drive_typed = Some(state.get_text().as_str().to_string());
    }
    typed()
}

/// The folder field was left: the folder is kept in the settings and the backup looks at it.
extern "C" fn on_drive_dir_blur(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> Update {
    with_app(&mut data, &mut info, |s, info, _| {
        let text = state.get_text().as_str().trim().to_string();
        s.drive_typed = None;
        s.drive_dir = Some(text.clone()).filter(|d| !d.is_empty()).map(PathBuf::from);
        kit::set_value(&s.kit, info, "drive_dir", &text);
        s.history = None;
        s.backup.has_key = false;
        s.backup.forget_copy();
        crate::identity::start_backup(s, info);
    })
}

extern "C" fn on_notify(mut data: RefAny, mut info: CallbackInfo, state: azul::widgets::SwitchState) -> Update {
    with_app(&mut data, &mut info, |s, info, _| {
        s.notifications = state.checked;
        kit::set_value(&s.kit, info, "notifications", if state.checked { "on" } else { "off" });
    })
}

pub(crate) extern "C" fn on_backup(mut data: RefAny, mut info: CallbackInfo, state: azul::widgets::SwitchState) -> Update {
    with_app(&mut data, &mut info, |s, info, _| {
        s.backup.on = state.checked;
        kit::set_value(&s.kit, info, "backup", if state.checked { "on" } else { "off" });
    })
}

// ==== Text fields ====

/// The time to write a record with: `now`, but never the time of the one before (`last`). The fold of a conversation orders the changes
/// of one person to one message by their time, so a double click that puts a reaction on and takes it back needs two different times.
pub(crate) fn next_stamp(now: u64, last: u64) -> u64 {
    now.max(last.saturating_add(1))
}

/// What a field answers while it is typed in.
pub(crate) fn typed() -> OnTextInputReturn {
    OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes }
}

#[cfg(test)]
#[path = "ui_test.rs"]
mod ui_test;
