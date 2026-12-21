//! AzChat's window on azul's widget family. The frame is `ui_frame` (azul's `AppFrame`): the sidebar with the conversations
//! (`ui_sidebar`), the ribbon whose first tab, File, names the conversation and whose Home tab holds the band (`ui_ribbon`,
//! `ui_band`), the message pane with the composer (`ui_messages`, `ui_composer`), the thread in the Preview (`ui_thread`), the
//! footer (`ui_status`). The screens that REPLACE the message pane while they are open (a new conversation, join by link, the
//! people, a report, the storage) are `ui_screens`. What the plain model decides is `nav.rs` and azlin-chat-core; what a command does
//! is `actions.rs`.
//!
//! This file keeps the state, the start, the layout, the settings page, the keys and the callbacks of the window.
//!
//! On stdout, for scripts and the log of a scenario run (the scenarios themselves ask the state op, `e2e_ops.rs`):
//! `AZCHAT_IDENTITY <device> <keyring|file|session>`, `AZCHAT_LOADED <spaces>`, `AZCHAT_OPEN <space>`, `AZCHAT_SENT <id>`,
//! `AZCHAT_THREAD <root>`, `AZCHAT_REACTED <id> <name>`, `AZCHAT_EDITED <id>`, `AZCHAT_DELETED <id>`, `AZCHAT_CALL <link>`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

use azul::{
    callbacks::{
        SwitchOnToggleCallbackType, TextInputOnFocusLostCallbackType, TextInputOnTextInputCallbackType, TimerCallbackInfo,
        TimerCallbackReturn,
    },
    dom::{DomId, DomNodeId, NodeId, ScrollIntoViewOptions},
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
    space::{Index, Space, SpaceKind, SpaceState},
    store::Store,
};
use azul_directory::{Directory, EmptyDirectory};
use azul_room_core::{
    crypto::Identity,
    entry::Entry,
    identity::Source,
};

use crate::{
    actions::{self, Action},
    ids,
    nav::SpaceRow,
    net::Net,
    ui_frame,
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
pub static SHORTCUTS: [Shortcut; 6] = [
    Shortcut::new("azchat-chat", "Mod+N", "azchat-new-conversation"),
    Shortcut::new("azchat-chat", "Enter", "azchat-shortcut-send"),
    Shortcut::new("azchat-chat", "Escape", "azchat-shortcut-cancel"),
    Shortcut::new("azchat-chat", "Alt+Up / Alt+Down", "azchat-shortcut-next-conversation"),
    Shortcut::new("azchat-chat", "Mod+Shift+M", "azchat-shortcut-mute"),
    Shortcut::new("azchat-shortcut-panes", "F6 / Shift+F6", "azchat-shortcut-panes-next"),
];

/// The app's category of the settings page (said by `azchat-category-chat`).
static APP_CATEGORIES: [&str; 1] = ["Chat"];

/// Why a report is made (the words are `azchat-reason-<n>`).
pub(crate) const REPORT_REASONS: usize = 4;

/// The newest messages a conversation lists at first (and the step "Show earlier messages" takes).
pub(crate) const PAGE_ROWS: usize = 300;

/// How long after the window is rebuilt the list is scrolled: the new rows have their place by then.
const SCROLL_DELAY_MS: u64 = 40;

const ROOT: DomId = DomId { inner: 0 };

/// Where the message list is scrolled to once the window is rebuilt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ScrollTo {
    /// The newest message: a conversation opened, a message was sent.
    End,
    /// The row at this place of the list: a search hit.
    Row(usize),
}

// ==== State ====

/// The form of a new conversation.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NewForm {
    pub kind: SpaceKind,
    pub name: String,
    /// The people picked from the company directory.
    pub picked: BTreeSet<String>,
    pub query: String,
}

/// The report of a message.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ReportForm {
    pub message: String,
    pub sender: String,
    pub reason: usize,
    pub block: bool,
}

/// What the main view shows: the conversation, or the screen that replaces it.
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
    /// Segments waiting to be copied.
    pub waiting: usize,
    /// When the last copy finished, ms; 0 for never.
    pub last_ms: u64,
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
    /// The message the toolbar is under.
    pub chosen: Option<String>,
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
    /// Where the line of the new messages stands in the open conversation: how far it was read when it was opened.
    pub(crate) line: Marker,
    pub query: String,
    pub(crate) reading: Reading,
    pub reaction_picker: bool,
    pub confirm_delete: Option<String>,
    /// The people's screen asks whether the conversation is left.
    pub(crate) confirm_leave: bool,
    /// The sidebar's three sections: requests, channels, direct messages.
    pub nav_open: [bool; 3],
    pub notice: String,
    pub link_copied: bool,
    /// The folder of the team drive on this computer, where AzDrive keeps it in sync (`AZCHAT_DRIVE_DIR`): a file inside it is
    /// shared by its link, not copied into the message.
    pub drive_dir: Option<PathBuf>,
    pub(crate) backup: BackupState,
    pub notifications: bool,
    /// The screen `--screen` asked for, applied once the conversations are loaded.
    pub start_screen: String,
    /// The time of the scenes: fixed, so a picture is the same every time (`None`: the clock).
    pub fixed_now: Option<u64>,
    /// The time the last record of this device was written with: the next one is later (a reaction put on and taken back, an edit
    /// and the next edit are ordered by their time, so two of them in one tick of the clock must not share it).
    pub(crate) last_stamp: u64,
    /// The offset of the local time zone, seconds east of UTC.
    pub offset_secs: i64,
    pub(crate) form: FormFactor,
    pub(crate) phone: bool,
    pub(crate) form_seen: Option<bool>,
    pub(crate) sidebar: SidebarState,
    pub(crate) preview_open: bool,
    pub(crate) preview_size: f32,
    pub(crate) ribbon_tab: usize,
    pub(crate) keyring_step: Option<crate::identity::KeyringStep>,
    /// The gate in front of the keyring: closed at the start, opened by the person's Unlock. Until then the keyring is not asked.
    pub(crate) gate: azul_storage::keyring::KeyringGate,
    /// The newest top-level messages the open conversation lists.
    pub visible: usize,
    /// Where the list is scrolled to after the next rebuild.
    pub(crate) scroll: Option<ScrollTo>,
    /// The field that takes the keys after the next rebuild.
    pub(crate) focus: Option<AzString>,
}

/// The time now, milliseconds since 1970.
pub(crate) fn wall_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// The offset of the local time zone now, seconds east of UTC.
fn local_offset_secs() -> i64 {
    use chrono::Offset;
    i64::from(chrono::Local::now().offset().fix().local_minus_utc())
}

/// What the layout asks of the state once per frame: the sidebar's rows, the open conversation's facts.
pub(crate) struct Facts {
    pub requests: Vec<SpaceRow>,
    pub channels: Vec<SpaceRow>,
    pub direct: Vec<SpaceRow>,
    /// Unread messages over every conversation that is not muted.
    pub unread: usize,
}

impl Facts {
    pub(crate) fn of(s: &ChatApp) -> Facts {
        let row = |sp: &Space| {
            let unread = s.logs.get(&sp.id).map(|l| l.unread(&sp.read, &s.me)).unwrap_or_default();
            SpaceRow {
                id: sp.id.clone(),
                title: sp.shown_title(&s.me),
                kind: sp.kind,
                unread: unread.count,
                mentions: unread.mentions,
                muted: sp.muted,
            }
        };
        let list = |state: SpaceState, kinds: &[SpaceKind]| -> Vec<SpaceRow> {
            s.index.listed(state, kinds, &s.me).into_iter().map(row).collect()
        };
        let requests = list(SpaceState::Request, &[SpaceKind::Channel, SpaceKind::Direct, SpaceKind::Group]);
        let channels = list(SpaceState::Active, &[SpaceKind::Channel]);
        let direct = list(SpaceState::Active, &[SpaceKind::Direct, SpaceKind::Group]);
        let unread = channels.iter().chain(direct.iter()).filter(|r| !r.muted).map(|r| r.unread).sum();
        Facts { requests, channels, direct, unread }
    }
}

impl ChatApp {
    pub(crate) fn new(kit_ref: RefAny, args: &AppArgs) -> ChatApp {
        let mut k = kit_ref.clone();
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
        ChatApp {
            kit: kit_ref,
            data_root,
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
            chosen: None,
            editing: None,
            draft: String::new(),
            thread_draft: String::new(),
            before_edit: String::new(),
            drafts: HashMap::new(),
            fields_changed: false,
            unsent: BTreeMap::new(),
            line: Marker::default(),
            query: String::new(),
            reading: Reading::Conversation,
            reaction_picker: false,
            confirm_delete: None,
            confirm_leave: false,
            nav_open: [true, true, true],
            notice: String::new(),
            link_copied: false,
            drive_dir,
            backup: BackupState { on: backup_on, ..BackupState::default() },
            notifications,
            start_screen: args.screen.clone().unwrap_or_default(),
            fixed_now: None,
            last_stamp: 0,
            offset_secs: local_offset_secs(),
            form,
            phone: form == FormFactor::Phone,
            form_seen: Some(azul_appkit::form::starts_as_phone(form, touch_platform())),
            sidebar: initial_sidebar(form, touch_platform(), collapsed),
            preview_open: true,
            preview_size: 0.0,
            ribbon_tab: 1,
            keyring_step: None,
            gate: azul_storage::keyring::KeyringGate::closed(),
            visible: PAGE_ROWS,
            scroll: None,
            focus: None,
        }
    }

    /// The device's key waits for the person's Unlock: the keyring is not asked at the start, so the store is closed until then.
    /// A window that holds conversations already (the scenes' sample) has nothing to unlock.
    pub(crate) fn locked(&self) -> bool {
        self.identity.is_none() && self.keyring_step.is_none() && !self.sample && self.index.spaces.is_empty()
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

    /// The name of a person of the open conversation; the name a message carries otherwise.
    pub(crate) fn shown_name(&self, m: &Message) -> String {
        if m.sender == self.me {
            return t("azchat-you");
        }
        let (name, _) = limits::cap_name(&m.name);
        if name.is_empty() {
            t("azchat-someone")
        } else {
            name
        }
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
        let Some(line) = self.index.find(id).map(|sp| sp.read.clone()) else { return };
        self.end_edit();
        self.show_thread(None);
        if let Some(before) = self.current.clone() {
            let text = std::mem::take(&mut self.draft);
            self.keep_draft(&before, text);
        }
        self.draft = self.drafts.remove(id).unwrap_or_default();
        self.current = Some(id.to_string());
        self.reading = Reading::Conversation;
        self.chosen = None;
        self.reaction_picker = false;
        self.confirm_delete = None;
        self.confirm_leave = false;
        self.query.clear();
        self.fields_changed = true;
        self.focus = (!self.phone).then_some(ids::COMPOSER_FIELD);
        self.visible = PAGE_ROWS;
        self.scroll = Some(ScrollTo::End);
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

    /// Moves the read marker of the open conversation to its end and keeps it, so that a restart does not count what was read as new.
    /// The line of the new messages stays where it is.
    pub(crate) fn keep_read(&mut self) {
        let Some(id) = self.current.clone() else { return };
        let Some(end) = self.logs.get(&id).map(Log::marker_at_end) else { return };
        let Some(sp) = self.index.find_mut(&id) else { return };
        if (end.ts, end.id.as_str()) > (sp.read.ts, sp.read.id.as_str()) {
            sp.read = end;
            actions::save_index(self);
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

    /// Where the line of the new messages stands: it goes when the conversation is left (`mark_read`).
    pub(crate) fn read_marker(&self) -> Marker {
        self.line.clone()
    }

    /// Writes an entry into the open conversation: applied to its log at once (it is on its way), kept in the store.
    pub(crate) fn write(&mut self, entry: Entry) -> Option<String> {
        let room = self.current.clone()?;
        let mut entry = entry.limited()?;
        let now = next_stamp(self.now_ms(), self.last_stamp);
        self.last_stamp = now;
        entry.ts = now;
        entry.name = self.name_for_records();
        // A conversation kept up to date with the service dates and numbers what it sends (the room's clock): that record is the one
        // that is listed and kept, and it goes out as soon as the room holds a key. Without one the record stays on this device.
        let sent = self.identity.as_ref().and_then(|me| self.net.send(&room, me, entry.clone(), now));
        let goes_out = sent.is_some();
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
        if let Some(sp) = self.index.find_mut(&room) {
            sp.active = sp.active.max(record.entry.ts);
        }
        self.keep(&room, std::slice::from_ref(&record));
        if record.entry.kind == azul_room_core::entry::Kind::Msg && record.entry.to.is_none() {
            self.scroll = Some(ScrollTo::End);
        }
        Some(id)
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

    pub(crate) fn name_for_records(&self) -> String {
        if self.name.is_empty() {
            t("azchat-default-name")
        } else {
            self.name.clone()
        }
    }

    /// Keeps records in the store (the sample keeps nothing). A store that cannot write says so in the status line.
    pub(crate) fn keep(&mut self, room: &str, records: &[Record]) {
        let Some(store) = self.store.as_mut() else { return };
        match store.append(room, records) {
            Ok(_) => {
                if let Err(e) = store.write_index(&self.index) {
                    self.notice = t_args("azchat-store-failed", &[("why", Arg::from(e.to_string()))]);
                }
            }
            Err(e) => self.notice = t_args("azchat-store-failed", &[("why", Arg::from(e.to_string()))]),
        }
    }

    /// The people of the directory the picker lists.
    pub(crate) fn contacts(&self) -> Vec<Contact> {
        azul_chat_core::people::contacts(self.directory.as_ref(), &self.me)
    }
}

/// Fills the app with the sample (the scenes and `--sample`): the people, the conversations and their messages, at the fixed time of
/// the scenes.
pub(crate) fn load_sample(s: &mut ChatApp) {
    let now = SAMPLE_NOW_MS;
    let Sample { me, index, records, .. } = sample::sample(now);
    s.me = me.device;
    if s.name.is_empty() {
        s.name = me.name;
    }
    s.index = index;
    s.logs.clear();
    for (room, recs) in &records {
        let mut log = Log::new();
        for r in recs {
            log.apply(r);
        }
        s.logs.insert(room.clone(), log);
    }
    s.fixed_now = Some(now);
    s.offset_secs = 0;
    s.current = Some(sample::room_id(1));
    s.line = s.current_space().map(|sp| sp.read.clone()).unwrap_or_default();
    s.reading = Reading::Conversation;
    s.scroll = Some(ScrollTo::End);
    println!("AZCHAT_LOADED {}", s.index.spaces.len());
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
    let app = ChatApp::new(kit_ref.clone(), &args);
    let mut config = kit::app_config(&kit_ref);
    let _words = crate::l10n::register(&mut config);
    crate::e2e_ops::register_ops(&mut config);
    // The phone's layout asked for on a desktop (`AZCHAT_FORM=phone`: the scenarios and the pictures) is a phone's window.
    let (size, minimum) = if app.form == FormFactor::Phone {
        ((411.0, 760.0), (320.0, 480.0))
    } else {
        ((1280.0, 800.0), (800.0, 520.0))
    };
    // a phone's window draws under the system bars: the tab strip takes the status bar's place (`azul_appkit::shell`)
    let window = azul_appkit::shell::for_the_phone(kit::window_options(&kit_ref, layout, size, minimum, on_window_created));
    App::create(RefAny::new(app), config).run(window);
}

extern "C" fn on_window_created(mut data: RefAny, mut info: CallbackInfo) -> Update {
    crate::net_http::start_tick(&mut info, &data);
    crate::peer_link::start_pump(&mut info, &data);
    crate::backup_run::start_timer(&mut info, &data);
    azul_appkit::notice::watch::<ChatApp>(&data, &mut info);
    let Some(mut s) = data.downcast_mut::<ChatApp>() else {
        return Update::DoNothing;
    };
    kit::on_window_created(&s.kit, &mut info);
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
        "new" => Reading::New(NewForm { kind: SpaceKind::Channel, name: String::new(), picked: BTreeSet::new(), query: String::new() }),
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
    let _mode = info.get_mode();
    let app = data.clone();
    if let Some(mut s) = data.downcast_mut::<ChatApp>() {
        let phone = s.form.resolved() == FormFactor::Phone;
        s.set_phone(phone);
    }
    let Some(guard) = data.downcast_ref::<ChatApp>() else {
        return Dom::create_body();
    };
    let s = &*guard;
    Dom::create_body()
        .with_css(WINDOW_BODY_CSS)
        .with_child(ui_frame::window(s, &app, &info))
        .with_callback(EventFilter::Window(WindowEventFilter::VirtualKeyDown), app.clone(), on_key)
        .with_callback(EventFilter::Window(WindowEventFilter::WindowFocusReceived), app.clone(), on_window_in_front)
        .with_callback(EventFilter::Window(WindowEventFilter::KeyringResult), app, crate::identity::on_keyring_result)
}

/// The window comes to the front: what arrived in the open conversation meanwhile is read now (its line stays).
extern "C" fn on_window_in_front(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app_if(&mut data, &mut info, |s, _info, _| {
        let Some(room) = s.current.clone() else { return false };
        let before = s.current_space().map(|sp| sp.read.clone());
        if s.is_reading(&room, true) {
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
    }
    if changed {
        if guard.scroll.is_some() || guard.focus.is_some() {
            scroll_later(info, &handle);
        }
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// Scrolls the message list and moves the focus a moment after the window is rebuilt (`ChatApp::scroll`, `ChatApp::focus`).
pub(crate) fn scroll_later(info: &mut CallbackInfo, app: &RefAny) {
    let timer = Timer::create(app.clone(), on_scroll, info.get_system_time_fn())
        .with_delay(Duration::System(SystemTimeDiff::from_millis(SCROLL_DELAY_MS)));
    info.add_timer(TimerId::unique(), timer);
}

extern "C" fn on_scroll(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let (target, focus) = data.downcast_mut::<ChatApp>().map(|mut s| (s.scroll.take(), s.focus.take())).unwrap_or_default();
    if let Some(id) = focus {
        let node = info.callback_info.get_node_id_by_id_attribute(ROOT, id);
        if let Some(index) = node.into_raw().checked_sub(1) {
            info.callback_info.set_focus_to_node(ROOT, NodeId::create(index));
        }
    }
    let id = match target {
        Some(ScrollTo::End) => Some((ids::MESSAGES_END, ScrollIntoViewOptions::end())),
        Some(ScrollTo::Row(i)) => Some((ids::message_row(i), ScrollIntoViewOptions::nearest())),
        None => None,
    };
    if let Some((id, how)) = id {
        let node = info.callback_info.get_node_id_by_id_attribute(ROOT, id);
        if node.into_raw() != 0 {
            info.callback_info.scroll_node_into_view(DomNodeId { dom: ROOT, node }, how);
        }
    }
    TimerCallbackReturn::terminate_unchanged()
}

/// How near its end the message list is taken to be read to the end, px (the last message is in view).
const AT_END_PX: f32 = 80.0;

/// Whether the message list stands at its end (a list that is not there, or does not scroll, does).
pub(crate) fn list_at_end(info: &CallbackInfo) -> bool {
    let node = info.get_node_id_by_id_attribute(ROOT, ids::MESSAGES);
    let Some(index) = node.into_raw().checked_sub(1) else { return true };
    info.get_scroll_node_info(ROOT, NodeId::create(index))
        .into_option()
        .is_none_or(|list| at_end(list.current_offset.y, list.max_scroll_y))
}

fn at_end(offset: f32, furthest: f32) -> bool {
    furthest - offset <= AT_END_PX
}

pub(crate) fn remember_sidebar(s: &ChatApp, info: &mut CallbackInfo) {
    if !s.phone {
        kit::set_value(&s.kit, info, "sidebar", if s.sidebar == SidebarState::Expanded { "open" } else { "rail" });
    }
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
        (K::N, true, _, _) => actions::run(&mut data, &mut info, Action::NewConversation),
        (K::M, true, true, _) => actions::run(&mut data, &mut info, Action::ToggleMute),
        (K::Escape, false, _, _) => actions::run(&mut data, &mut info, Action::Escape),
        (K::Up, _, _, true) => actions::run(&mut data, &mut info, Action::StepConversation(false)),
        (K::Down, _, _, true) => actions::run(&mut data, &mut info, Action::StepConversation(true)),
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
    let backup_note = if !s.backup.signed_in {
        t("azchat-backup-not-signed-in")
    } else if s.backup.waiting > 0 {
        t_args("azchat-backup-waiting", &[("count", Arg::from(s.backup.waiting))])
    } else {
        t("azchat-backup-up-to-date")
    };
    vec![AppSection {
        category: 0,
        title: "azchat-settings-chat".to_string(),
        content: column(
            "",
            vec![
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
                        .with_text(s.drive_dir.as_ref().map(|d| d.display().to_string()).unwrap_or_default().as_str())
                        .with_placeholder(label("azchat-drive-dir-placeholder"))
                        .with_on_text_input(app.clone(), on_drive_dir_text as TextInputOnTextInputCallbackType)
                        .with_on_focus_lost(app.clone(), on_drive_dir_blur as TextInputOnFocusLostCallbackType)
                        .dom()
                        .with_css(crate::ui_screens::field_style())
                        .with_id(ids::SET_DRIVE_DIR),
                ),
                kit::row("azchat-set-notifications", switch(s.notifications, "azchat-set-notifications", ids::SET_NOTIFY, on_notify as SwitchOnToggleCallbackType)),
                kit::row("azchat-set-backup", switch(s.backup.on, "azchat-set-backup", ids::SET_BACKUP, on_backup as SwitchOnToggleCallbackType)),
                kit::note(&backup_note),
            ],
        ),
    }]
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
        s.name = limits::cap_name(state.get_text().as_str()).0;
    }
    typed()
}

/// The name field was left: the name is kept in the settings.
extern "C" fn on_name_blur(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> Update {
    with_app_if(&mut data, &mut info, |s, info, _| {
        s.name = limits::cap_name(state.get_text().as_str()).0;
        kit::set_value(&s.kit, info, "name", &s.name);
        let shown = s.name_for_records();
        s.net.rename(&shown);
        false
    })
}

extern "C" fn on_drive_dir_text(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<ChatApp>() {
        s.drive_dir = Some(state.get_text().as_str().trim().to_string()).filter(|d| !d.is_empty()).map(PathBuf::from);
    }
    typed()
}

/// The folder field was left: the folder is kept in the settings and the backup looks at it.
extern "C" fn on_drive_dir_blur(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> Update {
    with_app(&mut data, &mut info, |s, info, _| {
        let text = state.get_text().as_str().trim().to_string();
        s.drive_dir = Some(text.clone()).filter(|d| !d.is_empty()).map(PathBuf::from);
        kit::set_value(&s.kit, info, "drive_dir", &text);
        s.history = None;
        s.backup.has_key = false;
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
