//! AzMeet's files in the Azlin data tree (azlin-appkit's data root: `--data-dir`, `$AZLIN_DATA`,
//! else `<data dir>/Azlin`), keyed as the user's S3 bucket will be (user ruling: meeting data =
//! files in a per-meeting folder):
//!
//! - `meet/settings.json`: azlin-appkit's settings file, which the kit (`azul_appkit::ui::Kit`)
//!   reads at start and writes - the app theme and mode, and AzMeet's values ([`Prefs`]): the
//!   meeting server (`server`), the name others see (`name`), the video quality (`quality`), the
//!   devices (`microphone`, `speaker`, `camera`), `mirror`, `join_muted`, `join_camera_off`, `notifications`, `relays_only`;
//! - `meet/rooms.json`: the rooms this device is in (`roomlist.rs`);
//! - `meet/<meeting>/meeting.json`: the meeting - its key, link, meeting server, when this side
//!   joined, who was there;
//! - `meet/<meeting>/chat.jsonl`: the room's chat as read here, one JSON object per line: the
//!   user's own record of it (the meeting server keeps it only as ciphertext).
//!
//! The settings are read once at start (before the window exists) and written by the kit; every
//! other write runs on an azul Thread through azlin-storage's `LocalDrive` (an `S3Drive` later),
//! never in a callback.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

use azul::{
    callbacks::WriteBackCallbackType,
    file::FilePath,
    prelude::*,
    task::{Thread, ThreadId, ThreadReceiveMsg, ThreadReceiver, ThreadSender, ThreadWriteBackMsg},
};
use azul_appkit::settings::AppSettings;
use azul_pim::write_queue::{run_batch, BatchResult, CloseHold, MainClose, Write, WriteQueue};
use azul_storage::{Drive, DriveError, LocalDrive};
use serde::{Deserialize, Serialize};

use crate::{chatroom::RoomMessage, roomlist::RoomIndex};

/// AzMeet's folder in the data tree.
pub const APP_FOLDER: &str = "meet";
/// The settings values AzMeet keeps besides the theme and the mode.
pub const SERVER: &str = "server";
/// The iroh relay picked in the settings: `default`, `azlin` or a relay's address.
pub const RELAY: &str = "relay";
pub const NAME: &str = "name";
pub const QUALITY: &str = "quality";
pub const MICROPHONE: &str = "microphone";
pub const SPEAKER: &str = "speaker";
pub const CAMERA: &str = "camera";
pub const MIRROR: &str = "mirror";
pub const JOIN_MUTED: &str = "join_muted";
/// "Let others transcribe my voice": a switch, off until the person turns it on.
pub const TRANSCRIBE_ME: &str = "transcribe_me";
/// The rooms the question "Let the others transcribe your voice?" was asked in, comma-separated, each with its answer in front:
/// `+room` for yes, `-room` for not now (a room is asked once).
pub const TRANSCRIBE_ASKED: &str = "transcribe_asked";
/// The most rooms the list remembers (the newest); a room that fell off is asked again.
pub const MAX_ASKED: usize = 200;
pub const JOIN_CAMERA_OFF: &str = "join_camera_off";
/// The system is told of a direct call, of who asks to join and of messages while the window is behind another.
pub const NOTIFICATIONS: &str = "notifications";
/// The recent direct calls, as JSON (`direct.rs`): kept on this device's data, never sent.
pub const DIRECT_CALLS: &str = "direct_calls";
/// "Without IP addresses" was chosen on the direct-call screen: this computer is connected through relays only.
pub const RELAYS_ONLY: &str = "relays_only";
/// The longest meeting folder name.
const MAX_FOLDER: usize = 64;
/// The video qualities as the settings file names them, in the settings' order (automatic up to
/// 720p, data saver up to 360p, low up to 180p).
pub const QUALITY_NAMES: [&str; 3] = ["automatic", "data-saver", "low"];
/// The cameras as the settings file names them, in the settings' order (by facing: there is no
/// camera list).
pub const CAMERA_NAMES: [&str; 3] = ["front", "back", "external"];

/// What AzMeet remembers besides the app theme and the mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prefs {
    /// The meeting server that answered last.
    pub server: Option<String>,
    /// The iroh relay picked in Settings > Meetings (`rooms::relay_setting`); `None` leaves it
    /// to the shared config. Read at start and when the meetings service changes (`relay_for`).
    pub relay: Option<String>,
    /// The name others see, as typed in the waiting room or the settings.
    pub name: Option<String>,
    /// The video quality: an index into [`QUALITY_NAMES`].
    pub quality: usize,
    /// The microphone picked, by name; `None`: the system's default.
    pub microphone: Option<String>,
    /// The speaker picked, by name; `None`: the system's default.
    pub speaker: Option<String>,
    /// The camera picked: an index into [`CAMERA_NAMES`].
    pub camera: usize,
    /// This side's own picture is shown mirrored, as in a mirror (what the others get never is).
    pub mirror: bool,
    /// A meeting is joined with the microphone off: the waiting room's switch starts off.
    pub join_muted: bool,
    /// A meeting is joined with the camera off: the waiting room's switch starts off.
    pub join_camera_off: bool,
    /// Calls, people asking to join and messages are system notifications while the window is behind another.
    pub notifications: bool,
    /// The recent direct calls, as `direct::recents_to_text` writes them; `None`: none yet.
    pub direct_calls: Option<String>,
    /// "Without IP addresses" (`direct::AddressForm`): every connection goes through relays.
    pub relays_only: bool,
    /// The others may transcribe this side's voice (the setting "Let others transcribe my voice").
    pub transcribe_me: bool,
    /// The rooms in which the question was asked with the answer in front (`+room`, `-room`), oldest first.
    pub transcribe_asked: Vec<String>,
}

impl Default for Prefs {
    /// Nothing remembered: automatic quality, the system's devices, the front camera, the own
    /// picture mirrored, the microphone and the camera on in the waiting room.
    fn default() -> Self {
        Prefs {
            server: None,
            relay: None,
            name: None,
            quality: 0,
            microphone: None,
            speaker: None,
            camera: 0,
            mirror: true,
            join_muted: false,
            join_camera_off: false,
            notifications: true,
            direct_calls: None,
            relays_only: false,
            transcribe_me: false,
            transcribe_asked: Vec::new(),
        }
    }
}

/// The index of `value` in `names` (case-insensitive), else 0.
fn index_of(value: Option<&str>, names: &[&str]) -> usize {
    value
        .and_then(|v| names.iter().position(|n| n.eq_ignore_ascii_case(v.trim())))
        .unwrap_or(0)
}

impl Prefs {
    /// What `settings` remember; an unknown quality or camera is the first, an empty name or
    /// device none, a switch that does not read is its default.
    #[must_use]
    pub fn read(settings: &AppSettings) -> Prefs {
        let text = |key: &str| {
            settings
                .get(key)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        };
        let defaults = Prefs::default();
        Prefs {
            server: text(SERVER),
            relay: text(RELAY),
            name: text(NAME),
            quality: index_of(settings.get(QUALITY), &QUALITY_NAMES),
            microphone: text(MICROPHONE),
            speaker: text(SPEAKER),
            camera: index_of(settings.get(CAMERA), &CAMERA_NAMES),
            mirror: settings.get_bool(MIRROR, defaults.mirror),
            join_muted: settings.get_bool(JOIN_MUTED, defaults.join_muted),
            join_camera_off: settings.get_bool(JOIN_CAMERA_OFF, defaults.join_camera_off),
            notifications: settings.get_bool(NOTIFICATIONS, defaults.notifications),
            direct_calls: text(DIRECT_CALLS),
            relays_only: settings.get_bool(RELAYS_ONLY, defaults.relays_only),
            transcribe_me: settings.get_bool(TRANSCRIBE_ME, defaults.transcribe_me),
            transcribe_asked: asked_rooms(settings.get(TRANSCRIBE_ASKED).unwrap_or("")),
        }
    }

    /// Writes these into `settings` (a missing server, relay, name or device is removed).
    pub fn write(&self, settings: &mut AppSettings) {
        for (key, value) in [
            (SERVER, &self.server),
            (RELAY, &self.relay),
            (NAME, &self.name),
            (MICROPHONE, &self.microphone),
            (SPEAKER, &self.speaker),
            (DIRECT_CALLS, &self.direct_calls),
        ] {
            match value {
                Some(value) => settings.set(key, value),
                None => {
                    settings.values.remove(key);
                }
            }
        }
        settings.set(QUALITY, QUALITY_NAMES[self.quality.min(QUALITY_NAMES.len() - 1)]);
        settings.set(CAMERA, CAMERA_NAMES[self.camera.min(CAMERA_NAMES.len() - 1)]);
        settings.set_bool(MIRROR, self.mirror);
        settings.set_bool(JOIN_MUTED, self.join_muted);
        settings.set_bool(JOIN_CAMERA_OFF, self.join_camera_off);
        settings.set_bool(NOTIFICATIONS, self.notifications);
        settings.set_bool(RELAYS_ONLY, self.relays_only);
        settings.set_bool(TRANSCRIBE_ME, self.transcribe_me);
        let asked: Vec<&String> = self.transcribe_asked.iter().rev().take(MAX_ASKED).collect::<Vec<_>>().into_iter().rev().collect();
        if asked.is_empty() {
            settings.values.remove(TRANSCRIBE_ASKED);
        } else {
            settings.set(TRANSCRIBE_ASKED, &asked.iter().map(|room| room.as_str()).collect::<Vec<_>>().join(","));
        }
    }
}

/// The entries of a `transcribe_asked` line (`+room`, `-room`): a room's id has no comma; entries without an answer in front, empty
/// ones and more than [`MAX_ASKED`] are left out (the newest are kept).
#[must_use]
pub fn asked_rooms(line: &str) -> Vec<String> {
    let rooms: Vec<String> = line
        .split(',')
        .map(str::trim)
        .filter(|room| room.len() > 1 && (room.starts_with('+') || room.starts_with('-')))
        .map(str::to_string)
        .collect();
    let skip = rooms.len().saturating_sub(MAX_ASKED);
    rooms.into_iter().skip(skip).collect()
}

/// `meet/settings.json`.
#[must_use]
pub fn settings_key() -> String {
    azul_appkit::data::app_key(APP_FOLDER, azul_appkit::settings::SETTINGS_FILE)
}

/// `meet/rooms.json`.
#[must_use]
pub fn index_key() -> String {
    azul_appkit::data::app_key(APP_FOLDER, crate::roomlist::INDEX_FILE)
}

/// What stands for the room of a direct call, which has none: the name of the folder of its recordings and its transcript. No room has this
/// name (a room's begins with a letter or a digit).
pub const DIRECT_CALLS_ROOM: &str = "_direct-calls";

/// The folder of meeting `meeting` (its room id): `meet/<meeting>/`, every
/// character but a letter, a digit, `-` and `_` an underscore, at most 64 of them; `None` for a
/// meeting without a name.
#[must_use]
pub fn meeting_folder(meeting: &str) -> Option<String> {
    let meeting = meeting.trim();
    if meeting.is_empty() {
        return None;
    }
    let safe: String = meeting
        .chars()
        .take(MAX_FOLDER)
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    Some(azul_appkit::data::app_prefix(&format!("{APP_FOLDER}/{safe}")))
}

/// `meet/<meeting>/chat.jsonl`.
#[must_use]
pub fn chat_key(meeting: &str) -> Option<String> {
    meeting_folder(meeting).map(|folder| format!("{folder}chat.jsonl"))
}

/// `meet/<meeting>/meeting.json`.
#[must_use]
pub fn meeting_key(meeting: &str) -> Option<String> {
    meeting_folder(meeting).map(|folder| format!("{folder}meeting.json"))
}

/// One line of `chat.jsonl`.
#[derive(Serialize)]
struct ChatLine<'a> {
    id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    seq: Option<u64>,
    name: &'a str,
    text: &'a str,
    mine: bool,
    ts: u64,
    /// The device that wrote it: a record of another device under the same id is another message.
    #[serde(skip_serializing_if = "str::is_empty")]
    sender: &'a str,
    /// This device's message that had not left it: a later visit sends it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    unsent: bool,
}

/// The chat as `chat.jsonl`: one `{"id", "seq", "name", "text", "mine", "ts"}` object per message,
/// oldest first, every line ending in a newline. The id lets a later visit list a message the
/// meeting server still has once.
#[must_use]
pub fn chat_lines(messages: &[RoomMessage]) -> String {
    chat_file(messages, |_| false)
}

/// [`chat_lines`] with the messages that have not left this device marked (`"unsent": true`).
#[must_use]
pub fn chat_file(messages: &[RoomMessage], is_unsent: impl Fn(&RoomMessage) -> bool) -> String {
    let mut out = String::new();
    for m in messages {
        let line = ChatLine {
            id: &m.id,
            seq: m.seq,
            name: &m.name,
            text: &m.text,
            mine: m.mine,
            ts: m.ts,
            sender: if m.mine { "" } else { &m.sender },
            unsent: is_unsent(m),
        };
        if let Ok(json) = serde_json::to_string(&line) {
            out.push_str(&json);
            out.push('\n');
        }
    }
    out
}

/// The messages of a `chat.jsonl` (see [`chat_lines`]), oldest first: this side's (`mine`) sent
/// by the device `me`, the others' by the device in the line (none in a file from before: an empty sender, they are only listed).
/// A line from before the ids gets one from its place; a line that is no such object is skipped.
#[must_use]
pub fn parse_chat(text: &str, me: &str) -> Vec<RoomMessage> {
    #[derive(Deserialize)]
    struct Line {
        #[serde(default)]
        id: String,
        #[serde(default)]
        seq: Option<u64>,
        name: String,
        text: String,
        #[serde(default)]
        mine: bool,
        #[serde(default)]
        ts: u64,
        #[serde(default)]
        sender: String,
    }
    text.lines()
        .filter_map(|line| serde_json::from_str::<Line>(line.trim()).ok())
        .enumerate()
        .map(|(i, l)| RoomMessage {
            id: if l.id.is_empty() {
                format!("earlier-{i}")
            } else {
                l.id
            },
            seq: l.seq,
            sender: if l.mine { me.to_string() } else { l.sender },
            name: l.name,
            text: l.text,
            ts: l.ts,
            mine: l.mine,
        })
        .collect()
}

/// The ids of the messages of a `chat.jsonl` that had not left this device when it was written.
#[must_use]
pub fn unsent_ids(text: &str) -> std::collections::BTreeSet<String> {
    #[derive(Deserialize)]
    struct Line {
        #[serde(default)]
        id: String,
        #[serde(default)]
        unsent: bool,
    }
    text.lines()
        .filter_map(|line| serde_json::from_str::<Line>(line.trim()).ok())
        .filter(|l| l.unsent && !l.id.is_empty())
        .map(|l| l.id)
        .collect()
}

/// A file of an earlier run.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Read<T> {
    /// There is none.
    New,
    Here(T),
    Unread(Unread),
}

/// A file that is there and does not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unread {
    pub key: String,
    pub why: String,
    pub aside: Aside,
}

/// Where a file that does not read is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Aside {
    /// Beside its place, under this key: the next write does not take its place.
    At(String),
    /// Where it was.
    InPlace,
}

impl Read<String> {
    /// The text; none of a file that is new or does not read.
    #[must_use]
    pub fn text(self) -> Option<String> {
        match self {
            Read::Here(text) => Some(text),
            Read::New | Read::Unread(_) => None,
        }
    }
}

/// The files of an earlier run that neither read nor move aside. What belongs there is not written over them: it waits, and the files of
/// a meeting and the list of the rooms are looked at again now and then ([`Blocked::again`]).
#[derive(Debug, Default)]
pub struct Blocked {
    index: Option<Unread>,
    /// The list of the rooms is being read again.
    index_read: bool,
    /// By the meeting they belong to.
    rooms: BTreeMap<String, Unread>,
    /// When they were looked at again (ms).
    looked_at: u64,
}

/// What of [`Blocked`] is read again now.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Again {
    pub index: bool,
    pub rooms: Vec<String>,
}

impl Blocked {
    /// `meet/rooms.json` was read.
    pub fn read_index(&mut self, index: &Read<RoomIndex>) {
        self.index_read = false;
        self.index = in_place(index).cloned();
    }

    /// The files of `meeting` were read.
    pub fn read(&mut self, meeting: &str, files: &[&Read<String>]) {
        match files.iter().find_map(|read| in_place(read)) {
            Some(unread) => self.rooms.insert(meeting.to_string(), unread.clone()),
            None => self.rooms.remove(meeting),
        };
    }

    /// Whether `meet/rooms.json` is not to be written.
    #[must_use]
    pub fn has_index(&self) -> bool {
        self.index.is_some()
    }

    /// Whether the files of `meeting` are not to be written.
    #[must_use]
    pub fn has_room(&self, meeting: &str) -> bool {
        self.rooms.contains_key(meeting)
    }

    /// One of them, for the line of the window.
    #[must_use]
    pub fn first(&self) -> Option<&Unread> {
        self.index.as_ref().or_else(|| self.rooms.values().next())
    }

    /// What to look at again at `now` (ms).
    pub fn again(&mut self, now: u64) -> Again {
        if self.first().is_none() || now.saturating_sub(self.looked_at) < RETRY_MS {
            return Again::default();
        }
        self.looked_at = now;
        let index = self.has_index() && !self.index_read;
        self.index_read |= index;
        Again { index, rooms: self.rooms.keys().cloned().collect() }
    }
}

/// The file, when it neither reads nor moved aside.
fn in_place<T>(read: &Read<T>) -> Option<&Unread> {
    match read {
        Read::Unread(unread) => match unread.aside {
            Aside::InPlace => Some(unread),
            Aside::At(_) => None,
        },
        Read::New | Read::Here(_) => None,
    }
}

/// What was not written and is not in the queue.
#[must_use]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum HeldBack {
    #[default]
    Nothing,
    /// The file of an earlier visit is being read.
    Reading,
    /// The last sentence of the transcript is not a line yet.
    Finishing,
    /// So many files of an earlier visit are [`Blocked`].
    Blocked(usize),
}

impl HeldBack {
    /// How many files are not written because of it.
    #[must_use]
    pub fn count(self) -> usize {
        match self {
            HeldBack::Nothing => 0,
            HeldBack::Reading | HeldBack::Finishing => 1,
            HeldBack::Blocked(count) => count,
        }
    }
}

/// What became of a close that somebody asked for, while the window is still there.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    Nobody,
    /// The window goes once everything is on the disk.
    Saving,
    /// So many files are not on the disk: the next close goes without them.
    Told(usize),
}

/// The text of `key`: what waits to be written is newer than what the disk has.
pub fn read_text(drive: &LocalDrive, key: &str, waiting: Option<String>) -> Read<String> {
    if let Some(text) = waiting {
        return Read::Here(text);
    }
    match drive.get(key) {
        Ok(bytes) => Read::Here(String::from_utf8_lossy(&bytes).into_owned()),
        Err(DriveError::NotFound { .. }) => Read::New,
        Err(e) => Read::Unread(Unread { key: key.to_string(), why: e.to_string(), aside: Aside::InPlace }),
    }
}

/// The most files that are kept beside one that is written anew.
const MAX_ASIDE: usize = 100;

/// `meet/rooms.json` becomes `meet/rooms.json-1.unread`.
fn set_aside(drive: &LocalDrive, key: &str) -> Aside {
    for n in 1..=MAX_ASIDE {
        let to = format!("{key}-{n}.unread");
        match drive.rename(key, &to) {
            Ok(()) => return Aside::At(to),
            // the drive refuses a name that is taken
            Err(DriveError::InvalidKey { .. }) => {}
            Err(e) => {
                eprintln!("[azmeet] {key} stays where it is: {e}");
                return Aside::InPlace;
            }
        }
    }
    Aside::InPlace
}

/// `read`, with a file that does not read put beside its place.
fn kept_aside<T>(drive: &LocalDrive, read: Read<T>) -> Read<T> {
    match read {
        Read::Unread(unread) => {
            eprintln!("[azmeet] {}: {}", unread.key, unread.why);
            let aside = set_aside(drive, &unread.key);
            Read::Unread(Unread { aside, ..unread })
        }
        Read::New | Read::Here(_) => read,
    }
}

/// `meet/rooms.json` as it was at start, read once before the window opens. One that does not read is kept beside: it is the only list
/// of the rooms and their invites.
pub fn load_index(root: &Path) -> Read<RoomIndex> {
    let drive = LocalDrive::new(root.to_path_buf());
    let key = index_key();
    let index = match read_text(&drive, &key, None) {
        Read::Here(text) => match RoomIndex::parse(&text) {
            (index, None) => Read::Here(index),
            (_, Some(why)) => Read::Unread(Unread { key, why, aside: Aside::InPlace }),
        },
        Read::New => Read::New,
        Read::Unread(unread) => Read::Unread(unread),
    };
    kept_aside(&drive, index)
}

/// The people an earlier `meeting.json` lists (none for a file that does not read).
#[must_use]
pub fn record_people(text: &str) -> Vec<String> {
    #[derive(Deserialize)]
    struct People {
        #[serde(default)]
        people: Vec<String>,
    }
    serde_json::from_str::<People>(text)
        .map(|p| p.people)
        .unwrap_or_default()
}

/// What `meeting.json` says about a meeting.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct MeetingRecord {
    /// The room id.
    pub meeting: String,
    /// The link others join with, without its invite secret (the file is the user's, but a link
    /// with the secret lets in whoever reads it).
    pub link: String,
    /// The meeting server.
    pub server: String,
    /// When this side joined, seconds since 1970.
    pub joined: u64,
    /// Everyone this side met in the call, this side first.
    pub people: Vec<String>,
}

impl MeetingRecord {
    /// The record as pretty JSON with a trailing newline.
    #[must_use]
    pub fn to_json(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).unwrap_or_else(|_| String::from("{}"));
        text.push('\n');
        text
    }

    /// Adds `name` to the people met, once.
    pub fn met(&mut self, name: &str) -> bool {
        let name = name.trim();
        if name.is_empty() || self.people.iter().any(|p| p == name) {
            return false;
        }
        self.people.push(name.to_string());
        true
    }
}

// ==== Reading at start, writing on a Thread ====

/// The data root: `--data-dir`, `$AZLIN_DATA`, else `<data dir>/Azlin` (azlin-appkit's rule).
#[must_use]
pub fn data_root(flag: Option<&Path>) -> PathBuf {
    let os_dir = FilePath::get_data_dir()
        .into_option()
        .map(|dir| PathBuf::from(dir.inner.as_str()))
        .filter(|p| !p.as_os_str().is_empty());
    azul_appkit::data::data_root(
        flag,
        std::env::var(azul_appkit::data::DATA_VAR).ok().as_deref(),
        os_dir,
    )
}

/// The settings saved last time (the defaults without a file), read once before the window
/// opens - no callback waits on it.
#[must_use]
pub fn load_settings(root: &Path) -> AppSettings {
    let key = settings_key();
    match LocalDrive::new(root.to_path_buf()).get(&key) {
        Ok(bytes) => {
            let (settings, problem) = AppSettings::parse(&String::from_utf8_lossy(&bytes));
            if let Some(problem) = problem {
                eprintln!("[azmeet] {key}: {problem}");
            }
            settings
        }
        Err(_) => AppSettings::default(),
    }
}

/// A file to write into the data tree.
pub struct File {
    pub key: String,
    pub bytes: Vec<u8>,
    /// Told once it is on the disk: the number of this write goes there (the newest counts, an older one of the same file is in it).
    pub written: Option<Told>,
}

/// Where the number of a write goes once it is on the disk, and the number.
pub type Told = (Arc<AtomicU64>, u64);

impl From<(String, Vec<u8>)> for File {
    fn from((key, bytes): (String, Vec<u8>)) -> File {
        File { key, bytes, written: None }
    }
}

/// A write that gives no answer for so long (a folder on a network that is gone) no longer holds the window.
const HANGS_MS: u64 = 10_000;
/// How long a person who was told what is not saved is taken to mean it with the next close.
const TOLD_MS: u64 = 60_000;
/// What did not land is tried again after so long.
const RETRY_MS: u64 = 30_000;

/// The files on their way into the data tree: one batch at a time, so an older save never lands over a newer one. What did not land is
/// kept and tried again ([`Files::retry`], and with the next write), and the window closes once everything landed ([`Files::close`]).
#[derive(Debug, Default)]
pub struct Files {
    queue: WriteQueue,
    /// The batch on its way, for who reads one of its files meanwhile ([`Files::waiting`]).
    flying: Vec<Write>,
    hold: CloseHold,
    /// When the person was told what is not saved (ms), and how many files that were.
    told_at: u64,
    told_of: usize,
    /// Since when a close waits without an answer of the disk (ms).
    waits_since: Option<u64>,
    /// When what did not land was tried again (ms).
    tried_at: u64,
    /// Who is told of a file, by its key.
    told: BTreeMap<String, Told>,
    missing: Missing,
}

/// The files that did not land, as the last batch left it: a try that runs changes nothing.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub enum Missing {
    #[default]
    Nothing,
    Files { count: usize, why: String },
}

/// What a batch changed of [`Files::missing`].
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Landed {
    Same,
    Changed,
}

/// The files of a meeting that wait to be written: they are newer than the disk's.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Waiting {
    pub chat: Option<String>,
    pub record: Option<String>,
    pub transcript: Option<String>,
}

/// A batch on the save thread, and with `result` on its way back.
pub struct Batch {
    writes: Vec<Write>,
    told: BTreeMap<String, Told>,
    pub result: BatchResult,
}

impl Files {
    /// Queues `files`: a file queued again replaces its older bytes. What did not land before goes again, in front.
    pub fn put(&mut self, files: Vec<File>) {
        self.queue.retry();
        for File { key, bytes, written } in files {
            match written {
                Some(told) => self.told.insert(key.clone(), told),
                None => self.told.remove(&key),
            };
            self.queue.put(key, bytes);
        }
    }

    /// The next batch, unless one is on its way or nothing waits.
    pub fn take(&mut self) -> Option<Batch> {
        let writes = self.queue.take()?;
        self.flying.clone_from(&writes);
        Some(Batch { writes, told: std::mem::take(&mut self.told), result: BatchResult::default() })
    }

    /// A batch came back.
    pub fn finish(&mut self, batch: Batch) -> Landed {
        let Batch { told, result, .. } = batch;
        for (key, (written, number)) in told {
            if result.done.contains(&key) {
                written.fetch_max(number, Ordering::AcqRel);
            } else {
                self.told.entry(key).or_insert((written, number));
            }
        }
        self.queue.finish(result.failed);
        self.flying.clear();
        let failures = self.queue.failures();
        let missing = match failures.first() {
            None => Missing::Nothing,
            Some((_, why)) => Missing::Files { count: failures.len(), why: why.clone() },
        };
        if missing == self.missing {
            Landed::Same
        } else {
            self.missing = missing;
            Landed::Changed
        }
    }

    /// The window is asked to close at `now` (ms): what did not land is tried once more, then the person is told, then it closes
    /// without.
    pub fn close(&mut self, now: u64, held_back: HeldBack) -> MainClose {
        let _news = self.told_ends(now, held_back);
        if !self.hold.told {
            self.queue.retry();
        }
        let waits = self.waits(held_back);
        let step = match (waits && self.hangs(now), self.hold.told) {
            (true, true) => MainClose::Close,
            (true, false) => {
                self.hold = CloseHold { closing: false, told: true };
                MainClose::Tell
            }
            (false, _) => self.hold.request(waits, self.stays(held_back)),
        };
        self.stepped(step, now, held_back);
        step
    }

    /// After a batch, and at every look at the clock: what becomes of a close that waits. The person who was told already is not held a
    /// second time; who hears nothing from the disk for [`HANGS_MS`] is told.
    pub fn held(&mut self, now: u64, held_back: HeldBack) -> Option<MainClose> {
        let knew = self.hold.told;
        let waits = self.waits(held_back);
        let step = if self.hold.closing && waits && self.hangs(now) {
            self.hold = CloseHold { closing: false, told: true };
            MainClose::Tell
        } else {
            self.hold.landed(waits, self.stays(held_back))?
        };
        let step = match step {
            MainClose::Tell if knew => MainClose::Close,
            MainClose::Tell | MainClose::Close | MainClose::Wait => step,
        };
        self.stepped(step, now, held_back);
        Some(step)
    }

    /// What the person was told no longer holds: everything landed, or they went on for so long that what came since is news.
    pub fn told_ends(&mut self, now: u64, held_back: HeldBack) -> Landed {
        let landed = self.open() == 0 && held_back.count() == 0;
        if landed && !self.hold.closing {
            self.waits_since = None;
        }
        if self.hold.told && (landed || now.saturating_sub(self.told_at) > TOLD_MS) {
            self.hold.told = false;
            Landed::Changed
        } else {
            Landed::Same
        }
    }

    /// Whoever joins a call does not want the window to close any more.
    pub fn stay_open(&mut self) {
        self.hold.closing = false;
        self.waits_since = None;
    }

    /// What the window says about a close.
    pub fn asked(&self) -> Asked {
        match (self.hold.closing, self.hold.told) {
            (true, _) => Asked::Saving,
            (false, true) => Asked::Told(self.told_of),
            (false, false) => Asked::Nobody,
        }
    }

    fn stepped(&mut self, step: MainClose, now: u64, held_back: HeldBack) {
        // A write that hangs still does: the next close goes past it, also the one that the engine asks when the app shuts its window.
        let since = self.waits_since.filter(|_| self.waits(held_back));
        match step {
            MainClose::Wait => self.waits_since = self.waits_since.or(Some(now)),
            MainClose::Tell => {
                self.waits_since = since;
                self.told_at = now;
                self.told_of = (self.open() + held_back.count()).max(1);
            }
            MainClose::Close => self.waits_since = since,
        }
    }

    /// Something is on its way.
    fn waits(&self, held_back: HeldBack) -> bool {
        !self.queue.is_idle()
            || match held_back {
                HeldBack::Reading | HeldBack::Finishing => true,
                HeldBack::Nothing | HeldBack::Blocked(_) => false,
            }
    }

    /// How many files do not land.
    fn stays(&self, held_back: HeldBack) -> usize {
        self.queue.failures().len()
            + match held_back {
                HeldBack::Blocked(count) => count,
                HeldBack::Nothing | HeldBack::Reading | HeldBack::Finishing => 0,
            }
    }

    fn hangs(&self, now: u64) -> bool {
        self.waits_since.is_some_and(|since| now.saturating_sub(since) >= HANGS_MS)
    }

    /// What did not land goes again, so often. Answers whether there is something to start.
    pub fn retry(&mut self, now: u64) -> bool {
        if !self.queue.is_idle() || self.queue.failures().is_empty() || now.saturating_sub(self.tried_at) < RETRY_MS {
            return false;
        }
        self.tried_at = now;
        self.queue.retry();
        true
    }

    pub fn missing(&self) -> &Missing {
        &self.missing
    }

    /// How many files are not on the disk: they wait, are on their way or did not land.
    #[must_use]
    pub fn open(&self) -> usize {
        self.queue.pending() + self.queue.in_flight() + self.queue.failures().len()
    }

    /// The text of `key` that is not on the disk yet.
    fn waiting(&self, key: &str) -> Option<String> {
        let write = self.queue.waiting(key).or_else(|| self.flying.iter().find(|w| w.key() == key))?;
        match write {
            Write::Put { bytes, .. } => Some(String::from_utf8_lossy(bytes).into_owned()),
            Write::Delete { .. } => Some(String::new()),
        }
    }

    /// The files of `meeting` that are not on the disk yet.
    #[must_use]
    pub fn waiting_of(&self, meeting: &str) -> Waiting {
        let text = |key: Option<String>| key.and_then(|key| self.waiting(&key));
        Waiting {
            chat: text(chat_key(meeting)),
            record: text(meeting_key(meeting)),
            transcript: text(crate::notes::transcript_key(meeting)),
        }
    }

    /// Starts the next batch on an azul Thread; `on_saved(app, Batch, info)` gets it back on the UI thread.
    pub fn start(&mut self, info: &mut CallbackInfo, root: &Path, app: &RefAny, on_saved: WriteBackCallbackType) {
        let Some(batch) = self.take() else {
            return;
        };
        let init = RefAny::new(SaveInit { root: root.to_path_buf(), batch: Some(batch), on_saved });
        info.add_thread(ThreadId::unique(), Thread::create(init, app.clone(), save_thread));
    }
}

/// What the save thread needs: where, what, whom to tell.
struct SaveInit {
    root: PathBuf,
    batch: Option<Batch>,
    on_saved: WriteBackCallbackType,
}

/// Writes a batch into the data tree at `root`. Blocking: the save thread calls it.
pub fn write(root: &Path, mut batch: Batch) -> Batch {
    batch.result = run_batch(&LocalDrive::new(root.to_path_buf()), std::mem::take(&mut batch.writes));
    batch
}

extern "C" fn save_thread(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some((root, batch, on_saved)) = init.downcast_mut::<SaveInit>().and_then(|mut i| Some((i.root.clone(), i.batch.take()?, i.on_saved))) else {
        return;
    };
    let batch = write(&root, batch);
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(on_saved, RefAny::new(Some(batch)))));
}

/// What a meeting's files held when this side came back to it, read on an azul Thread: the
/// meeting (its folder name), its `chat.jsonl`, its `meeting.json` and its `transcript.jsonl`.
#[derive(Clone)]
pub struct Earlier {
    pub meeting: String,
    pub chat: Read<String>,
    pub record: Read<String>,
    pub transcript: Read<String>,
}

/// Reads the three files of `meeting`. Blocking: the read thread calls it.
pub fn read_earlier(root: &Path, meeting: &str, waiting: Waiting) -> Earlier {
    let drive = LocalDrive::new(root.to_path_buf());
    let read = |key: Option<String>, waiting: Option<String>| {
        key.map_or(Read::New, |key| kept_aside(&drive, read_text(&drive, &key, waiting)))
    };
    let Waiting { chat, record, transcript } = waiting;
    Earlier {
        meeting: meeting.to_string(),
        chat: read(chat_key(meeting), chat),
        record: read(meeting_key(meeting), record),
        transcript: read(crate::notes::transcript_key(meeting), transcript),
    }
}

/// What the read thread needs: where, which meeting, whom to tell.
struct ReadInit {
    root: PathBuf,
    meeting: String,
    waiting: Waiting,
    on_read: WriteBackCallbackType,
}

/// Runs on the worker thread: reads the meeting's files from the data tree and hands them
/// back as an [`Earlier`].
extern "C" fn read_thread(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some((root, meeting, waiting, on_read)) = init
        .downcast_ref::<ReadInit>()
        .map(|i| (i.root.clone(), i.meeting.clone(), i.waiting.clone(), i.on_read))
    else {
        return;
    };
    let earlier = read_earlier(&root, &meeting, waiting);
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(
        on_read,
        RefAny::new(earlier),
    )));
}

/// Reads meeting `meeting`'s files from the data tree at `root` on an azul Thread (never here), but for the ones that are still
/// `waiting` to be written there; `on_read(reply_to, Earlier, info)` gets them on the UI thread.
pub fn read_meeting(
    info: &mut CallbackInfo,
    root: &Path,
    meeting: &str,
    waiting: Waiting,
    reply_to: RefAny,
    on_read: WriteBackCallbackType,
) {
    let init = RefAny::new(ReadInit {
        root: root.to_path_buf(),
        meeting: meeting.to_string(),
        waiting,
        on_read,
    });
    info.add_thread(ThreadId::unique(), Thread::create(init, reply_to, read_thread));
}

struct IndexInit {
    root: PathBuf,
    on_read: WriteBackCallbackType,
}

extern "C" fn index_thread(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some((root, on_read)) = init.downcast_ref::<IndexInit>().map(|i| (i.root.clone(), i.on_read)) else {
        return;
    };
    let index = load_index(&root);
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(on_read, RefAny::new(index))));
}

/// Reads `meet/rooms.json` again on an azul Thread; `on_read(reply_to, Read<RoomIndex>, info)` gets it on the UI thread.
pub fn read_index_again(info: &mut CallbackInfo, root: &Path, reply_to: RefAny, on_read: WriteBackCallbackType) {
    let init = RefAny::new(IndexInit { root: root.to_path_buf(), on_read });
    info.add_thread(ThreadId::unique(), Thread::create(init, reply_to, index_thread));
}

#[cfg(test)]
#[path = "store_files_test.rs"]
mod store_files_test;

#[cfg(test)]
mod tests {
    use super::*;

    fn message(name: &str, text: &str, mine: bool) -> RoomMessage {
        RoomMessage {
            id: format!("{:0>32}", name.len() + text.len()),
            seq: Some(7),
            sender: String::from(if mine { "me" } else { "them" }),
            name: name.to_string(),
            text: text.to_string(),
            ts: 1_760_000_000_000,
            mine,
        }
    }

    #[test]
    fn the_settings_and_a_meeting_live_in_the_meet_folder() {
        assert_eq!(settings_key(), "meet/settings.json");
        assert_eq!(index_key(), "meet/rooms.json");
        assert_eq!(meeting_folder("abc-defg-hij").as_deref(), Some("meet/abc-defg-hij/"));
        assert_eq!(chat_key("abc-defg-hij").as_deref(), Some("meet/abc-defg-hij/chat.jsonl"));
        assert_eq!(
            meeting_key("abc-defg-hij").as_deref(),
            Some("meet/abc-defg-hij/meeting.json")
        );
    }

    #[test]
    fn a_meeting_folder_is_one_safe_segment_or_none() {
        assert_eq!(meeting_folder("../../etc").as_deref(), Some("meet/______etc/"));
        assert_eq!(meeting_folder("a b/c").as_deref(), Some("meet/a_b_c/"));
        assert_eq!(meeting_folder("   "), None);
        assert_eq!(meeting_folder(""), None);
        let long = "x".repeat(200);
        assert_eq!(meeting_folder(&long).map(|f| f.len()), Some("meet/".len() + 64 + 1));
    }

    #[test]
    fn the_chat_is_one_json_object_per_line_oldest_first() {
        let lines = chat_lines(&[
            message("Ada", "Hello \"Ben\"", true),
            message("Ben", "line one\nline two", false),
        ]);
        let parsed: Vec<serde_json::Value> = lines
            .lines()
            .map(|l| serde_json::from_str(l).expect("a JSON object per line"))
            .collect();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0]["name"], "Ada");
        assert_eq!(parsed[0]["text"], "Hello \"Ben\"");
        assert_eq!(parsed[0]["mine"], true);
        assert_eq!(parsed[0]["seq"], 7);
        assert_eq!(parsed[0]["id"].as_str().map(str::len), Some(32), "the message's id");
        assert_eq!(parsed[1]["text"], "line one\nline two", "a newline stays inside its line");
        assert!(lines.ends_with('\n'));
        assert_eq!(chat_lines(&[]), "");
    }

    #[test]
    fn a_chat_file_reads_back_as_the_messages_it_holds() {
        let messages = vec![
            message("Ada", "Hello \"Ben\"", true),
            message("Ben", "line one\nline two", false),
        ];
        let text = format!("{}not json\n\n{{\"name\": 3}}\n", chat_lines(&messages));
        let back = parse_chat(&text, "device-a");
        assert_eq!(back.len(), 2, "the broken lines are skipped: {back:?}");
        assert_eq!((back[0].sender.as_str(), back[0].mine, back[0].name.as_str()), ("device-a", true, "Ada"));
        assert_eq!(back[0].text, "Hello \"Ben\"");
        assert_eq!((back[0].id.as_str(), back[0].seq), (messages[0].id.as_str(), Some(7)));
        assert_eq!((back[1].sender.as_str(), back[1].mine, back[1].text.as_str()), ("them", false, "line one\nline two"));
        // A file from before the ids: each line gets one from its place.
        let old = parse_chat("{\"name\":\"Ada\",\"text\":\"hi\",\"mine\":true}\n", "device-a");
        assert_eq!((old[0].id.as_str(), old[0].seq), ("earlier-0", None));
    }

    #[test]
    fn a_message_that_had_not_left_is_marked_in_the_file_and_known_again() {
        let messages = [message("Ada", "sent", true), message("Ada", "waiting", true)];
        let text = chat_file(&messages, |m| m.text == "waiting");
        assert_eq!(text.matches("\"unsent\":true").count(), 1, "{text}");
        assert!(!chat_lines(&messages).contains("unsent"));
        assert_eq!(parse_chat(&text, "device-a").len(), 2, "both are listed");
        let waiting: Vec<String> = unsent_ids(&text).into_iter().collect();
        assert_eq!(waiting, vec![messages[1].id.clone()]);
        assert!(unsent_ids("{\"name\":\"Ada\",\"text\":\"hi\",\"mine\":true}\n").is_empty(), "a file from before");
    }

    #[test]
    fn an_earlier_record_says_who_was_there() {
        let mut record = MeetingRecord {
            meeting: String::from("abc"),
            people: vec![String::from("Ada")],
            ..MeetingRecord::default()
        };
        record.met("Ben");
        assert_eq!(record_people(&record.to_json()), vec!["Ada", "Ben"]);
        assert!(record_people("{").is_empty());
    }

    #[test]
    fn the_server_the_name_and_the_quality_are_remembered_in_the_settings_file() {
        let mut settings = AppSettings::default();
        assert_eq!(Prefs::read(&settings), Prefs::default());
        let prefs = Prefs {
            server: Some(String::from("https://meet.example.com")),
            name: Some(String::from("Ada")),
            quality: 2,
            ..Prefs::default()
        };
        prefs.write(&mut settings);
        assert_eq!(settings.get(SERVER), Some("https://meet.example.com"));
        assert_eq!(settings.get(NAME), Some("Ada"));
        assert_eq!(settings.get(QUALITY), Some("low"));
        let (back, problem) = AppSettings::parse(&settings.to_json());
        assert_eq!(problem, None);
        assert_eq!(Prefs::read(&back), prefs, "through the file and back");
        Prefs::default().write(&mut settings);
        assert_eq!(settings.get(SERVER), None, "no server, no line");
        assert_eq!(settings.get(QUALITY), Some("automatic"));
    }

    /// AzMeet's rooms (compiled without the kit too) and the shared config name the same Azlin
    /// relay.
    #[test]
    fn azmeet_and_the_shared_config_name_the_same_azlin_relay() {
        assert_eq!(crate::rooms::AZLIN_RELAY, azul_appkit::azlin_config::AZLIN_RELAY);
    }

    /// The relay picked in the settings is a line of the settings file; none, no line.
    #[test]
    fn the_relay_is_remembered_in_the_settings_file() {
        let mut settings = AppSettings::default();
        let prefs = Prefs {
            relay: Some(String::from("azlin")),
            ..Prefs::default()
        };
        prefs.write(&mut settings);
        assert_eq!(settings.get(RELAY), Some("azlin"));
        let (back, _) = AppSettings::parse(&settings.to_json());
        assert_eq!(Prefs::read(&back), prefs, "through the file and back");
        Prefs::default().write(&mut settings);
        assert_eq!(settings.get(RELAY), None);
    }

    #[test]
    fn the_devices_the_mirror_and_how_to_join_are_remembered_in_the_settings_file() {
        let fresh = Prefs::read(&AppSettings::default());
        assert!(fresh.mirror, "the own picture is mirrored until the user says otherwise");
        assert!(!fresh.join_muted && !fresh.join_camera_off, "the waiting room starts live");
        assert_eq!((fresh.microphone.as_deref(), fresh.camera), (None, 0));
        let prefs = Prefs {
            microphone: Some(String::from("USB Microphone")),
            speaker: Some(String::from("Headphones")),
            camera: 2,
            mirror: false,
            join_muted: true,
            join_camera_off: true,
            notifications: false,
            relays_only: true,
            ..Prefs::default()
        };
        let mut settings = AppSettings::default();
        prefs.write(&mut settings);
        assert_eq!(settings.get(CAMERA), Some("external"));
        assert_eq!(settings.get(MIRROR), Some("false"));
        assert_eq!(settings.get(JOIN_MUTED), Some("true"));
        let (back, _) = AppSettings::parse(&settings.to_json());
        assert_eq!(Prefs::read(&back), prefs, "through the file and back");
        // Back to the system's devices: the lines go.
        Prefs::default().write(&mut settings);
        assert_eq!(settings.get(MICROPHONE), None);
        assert_eq!(settings.get(SPEAKER), None);
        settings.set(CAMERA, "periscope");
        settings.set(MIRROR, "maybe");
        let odd = Prefs::read(&settings);
        assert_eq!((odd.camera, odd.mirror), (0, true), "what does not read is the default");
    }

    #[test]
    fn an_unknown_quality_or_a_blank_name_reads_as_the_default() {
        let mut settings = AppSettings::default();
        settings.set(QUALITY, "ultra");
        settings.set(NAME, "   ");
        settings.set(SERVER, "https://meet.example.com");
        let prefs = Prefs::read(&settings);
        assert_eq!(prefs.quality, 0);
        assert_eq!(prefs.name, None);
        assert_eq!(prefs.server.as_deref(), Some("https://meet.example.com"));
        settings.set(QUALITY, "data-saver");
        assert_eq!(Prefs::read(&settings).quality, 1);
    }

    #[test]
    fn a_meeting_record_lists_everyone_met_once() {
        let mut record = MeetingRecord {
            meeting: String::from("abc-defg-hij"),
            people: vec![String::from("Ada")],
            ..MeetingRecord::default()
        };
        assert!(record.met("Ben"));
        assert!(!record.met("Ben"), "once");
        assert!(!record.met("Ada"));
        assert_eq!(record.people, vec!["Ada", "Ben"]);
        let json: serde_json::Value = serde_json::from_str(&record.to_json()).unwrap();
        assert_eq!(json["meeting"], "abc-defg-hij");
        assert_eq!(json["people"][1], "Ben");
    }
}
