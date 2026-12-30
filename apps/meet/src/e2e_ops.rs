//! AzMeet's ops for the scenario files and the debug server: the rooms, the people and the call a
//! phone cannot be started with (it has no command line, and a scenario has no meeting server). The
//! same scenario file runs on a desktop and on a phone. They exist only where the debug server does:
//! a scenario or a request names them.
//!
//! - `azmeet_load_sample`: three rooms (a meeting "Release night" with two unread messages, the chat
//!   rooms "Design" and "Support") with Anna and Bernd in them and a few messages, into the rooms this
//!   device is in (`ChatRoom::sample`: no keys, no server: nothing leaves the device). Waits (pending)
//!   until this device's identity is loaded.
//! - `azmeet_open_room` `{"room": "release-night"}`: the room's view, without the network the real
//!   opening starts; `{"room": "none"}` leaves it. With `"live": true` the real opening and leaving
//!   of any room of this device (what a click on its row does), for the scripts that run two apps.
//! - `azmeet_demo_call` `{"room": "release-night"}`: the call screen of that room with Anna and Bernd
//!   as participants (their tiles show their initials: no stream arrives), their connections direct
//!   (the status slot's link pie), nothing announced, no endpoint bound.
//! - `azmeet_demo_direct` `{"people": ["Carl", "Zoë"], "recording": false}`: the call screen of a direct call with up to four others
//!   who call themselves so, with their safety words; with `recording` they all record. Without `people` the call is over, and the
//!   page for direct calls shows with these calls in its list. With `"relay": "https://relay.example.com"` the question about a relay
//!   that is not known here stands over that page. Nobody is connected and no endpoint is bound.
//! - `azmeet_form` `{"form": "phone" | "desktop" | "auto"}`: the layout the window has, so that one computer shows both.
//! - `azmeet_panel` `{"panel": "chat" | "people" | "tools" | "statistics" | "closed"}`: the panel at the side of a call.
//! - `azmeet_stage`: what goes on in the demo call, every field optional: `people` (that many others), `cameras` (names, or "all":
//!   made-up pictures), `screen` (who shares), `speaking`, `muted`, `hands` (names; "me" is this side), `pinned` (a name, or ""),
//!   `view` ("speaker" | "gallery"), `menu` ("mic" | "camera" | "share" | "react" | "more" | "details" | "none"), `react` (`[name,
//!   kind]`), `captions` (`[[name, text]]`), `knock` (a name), `denied` (devices the system refuses), `idle` (the controls faded),
//!   `scheduling` and `facts` (the start page's form, a room's facts).
//! - `azmeet_reset`: back to the state of a start for the next scenario test, one process running a
//!   whole file: the call left, no room open, no settings, no direct-call page, no panel
//!   and no menu (the sample rooms and the form stay).
//! - `azmeet_call_report`: what this participant saw of the call, as JSON (`call_proof.rs`): who is
//!   connected and over which path, the pictures and the audio of each origin (count, size, pitch,
//!   level), mute and camera state, the bytes of each connection, and when each first happened. A
//!   proof run of two to four processes asks every one of them; it changes nothing.
//! - `azmeet_transcript` `{"agreed": ["Anna"], "me": false, "writing": true, "problem": false}`: the
//!   transcript of the demo call as the window shows it: who let the others transcribe their voice
//!   (the call's own people by name; `me` is this device's setting), whether this device writes, and
//!   whether no recognizer takes the call's sound. No stream is started and no sound is given to
//!   anything.
//! - `azmeet_write_notes` `{"room": "release-night"}`: the room view's "Write notes" on a made-up
//!   transcript and the room's chat (a run keeps no files): the notes are written on a thread and the
//!   view says so and shows their first lines.

use super::*;

use azul::error::CustomE2eOpResult;

pub const OP_LOAD_SAMPLE: &str = "azmeet_load_sample";
pub const OP_OPEN_ROOM: &str = "azmeet_open_room";
pub const OP_DEMO_CALL: &str = "azmeet_demo_call";
pub const OP_DEMO_DIRECT: &str = "azmeet_demo_direct";
pub const OP_FORM: &str = "azmeet_form";
pub const OP_STAGE: &str = "azmeet_stage";
pub const OP_PANEL: &str = "azmeet_panel";
pub const OP_RESET: &str = "azmeet_reset";
pub const OP_CALL_REPORT: &str = "azmeet_call_report";
pub const OP_TRANSCRIPT: &str = "azmeet_transcript";
pub const OP_WRITE_NOTES: &str = "azmeet_write_notes";

/// The most others `azmeet_stage` puts into the demo call.
const MAX_PEOPLE: usize = 60;

/// The names of the others in the demo call: the sample room's own, then more.
static NAMES: [&str; 16] =
    ["Anna", "Bernd", "Carla", "Dario", "Elif", "Farid", "Greta", "Hugo", "Ines", "Jonas", "Kira", "Luis", "Mona", "Nils", "Olga", "Paul"];

/// The endpoint ids of the others in the demo direct call: the public keys of the secret keys of 32 bytes 2, 3, 4 and 1.
static IDS: [&str; 4] = [
    "8139770ea87d175f56a35466c34c7ecccb8d8a91b4ee37a25df60f5b8fc9b394",
    "ed4928c628d1c2c6eae90338905995612959273a5c63f93636c14614ac8737d1",
    "ca93ac1705187071d67b83c7ff0efe8108e8ec4530575d7726879333dbdabe7c",
    "8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c",
];

/// The ops and what `list_app_ops` says of them.
static OPS: [(&str, &str); 11] = [
    (OP_LOAD_SAMPLE, "put five sample rooms (two meetings and three chat rooms, with made-up people and messages) into the rooms of this device"),
    (OP_OPEN_ROOM, "open a room's view: {\"room\": \"release-night|design|support|none\", \"live\": false}"),
    (OP_DEMO_CALL, "show the call screen of a sample room with its people as participants: {\"room\": \"release-night\"}"),
    (OP_DEMO_DIRECT, "show a direct call with these people, or without any the page with the recent calls, and the question about a relay over it: {\"people\": [\"Carl\"], \"recording\": false, \"relay\": \"\"}"),
    (OP_FORM, "the layout the window has: {\"form\": \"phone|desktop|auto\"}"),
    (OP_STAGE, "what goes on in the demo call: {\"people\": 6, \"cameras\": [\"Anna\"], \"screen\": \"Bernd\", \"speaking\": [], \"muted\": [], \"hands\": [], \"pinned\": \"\", \"menu\": \"more\", \"react\": [\"Anna\", 0], \"captions\": [[\"Anna\", \"Hello\"]], \"knock\": \"Cleo\", \"denied\": [\"microphone\"], \"idle\": false}"),
    (OP_PANEL, "the panel at the side of a call: {\"panel\": \"chat|people|tools|statistics|closed\"}"),
    (OP_RESET, "leave the call, the room, the settings and the sheet: the state of a start (the sample rooms stay)"),
    (OP_CALL_REPORT, "what this participant saw of the call: the peers, their pictures and audio, mute and camera state, bytes and times (read only)"),
    (OP_TRANSCRIPT, "the transcript of the demo call as the window shows it: {\"agreed\": [\"Anna\"], \"me\": false, \"writing\": true, \"problem\": false}"),
    (OP_WRITE_NOTES, "write the notes of a sample room from a made-up transcript and its chat: {\"room\": \"release-night\"}"),
];

/// What was said in the sample meeting, as `transcript.jsonl` has it: made up, with the cues the key sentences pick by.
const SAMPLE_TRANSCRIPT: &str = concat!(
    r#"{"t0_us":2000000,"t1_us":7000000,"speaker":"Anna","text":"We decided to publish the release on Thursday after the sizes check."}"#,
    "\n",
    r#"{"t0_us":8000000,"t1_us":12000000,"speaker":"Bernd","text":"I will check the sizes and send the report before the tag."}"#,
    "\n",
    r#"{"t0_us":13000000,"t1_us":17000000,"speaker":"Dario","text":"I'll look into the website deploy that is queued behind it."}"#,
    "\n",
    r#"{"t0_us":18000000,"t1_us":21000000,"speaker":"Carla","text":"Are the release notes already in the shared folder?"}"#,
    "\n",
    r#"{"t0_us":22000000,"t1_us":26000000,"speaker":"Anna","text":"Not sure yet whether the font change blocks the deploy."}"#,
    "\n",
    r#"{"t0_us":27000000,"t1_us":31000000,"speaker":"Bernd","text":"Let's go with the plain Thursday date and tell everyone today."}"#,
    "\n",
);

/// [`SAMPLE_TRANSCRIPT`] in `language`.
fn sample_transcript(language: &str) -> String {
    let german = if azul_appkit::sample::is_german(language) { crate::sample_de::GERMAN } else { &[] };
    german.iter().fold(SAMPLE_TRANSCRIPT.to_string(), |text, (english, said)| text.replace(&format!("\"{english}\""), &format!("\"{said}\"")))
}

/// A sample room: its id (the op's name for it), code, kind, the people besides this device (device
/// id, name), the lines (the member who wrote it: 0 is this device, 1.. the people), the unread count.
/// The names and the talk are made up.
struct SampleRoom {
    id: &'static str,
    code: &'static str,
    kind: chatroom::RoomKind,
    people: &'static [(&'static str, &'static str)],
    lines: &'static [(usize, &'static str)],
    unread: usize,
}

static SAMPLE: [SampleRoom; 5] = [
    SampleRoom {
        id: "release-night",
        code: "4k7-29q",
        kind: chatroom::RoomKind::Meeting,
        people: &[("sample-anna", "Anna"), ("sample-bernd", "Bernd"), ("sample-carla", "Carla"), ("sample-dario", "Dario")],
        lines: &[
            (1, "Is the gate green?"),
            (0, "Run #7 is out."),
            (2, "Great, publishing next."),
            (1, "Check the sizes first."),
            (3, "Sizes look fine: 34 MB, down from 36."),
            (4, "The release notes are in the shared folder."),
            (0, "Thanks, Dario. Tagging now."),
            (2, "The website deploy is queued behind it."),
            (1, "I will watch the status page."),
        ],
        unread: 2,
    },
    SampleRoom {
        id: "design",
        code: "xq4-8kd",
        kind: chatroom::RoomKind::Chat,
        people: &[("sample-anna", "Anna"), ("sample-carla", "Carla"), ("sample-elif", "Elif")],
        lines: &[
            (1, "New icons are in the folder."),
            (0, "Thanks, looking now."),
            (3, "The rail icons need a 24 px version too."),
            (2, "I can export those tonight."),
            (0, "Perfect."),
        ],
        unread: 0,
    },
    SampleRoom {
        id: "support",
        code: "m2n-77x",
        kind: chatroom::RoomKind::Chat,
        people: &[("sample-bernd", "Bernd"), ("sample-carla", "Carla"), ("sample-dario", "Dario")],
        lines: &[
            (3, "A customer cannot join by link."),
            (1, "Which version?"),
            (0, "I will ask."),
            (2, "Last time it was an old Android build."),
            (0, "Asked. Waiting for the answer."),
        ],
        unread: 0,
    },
    SampleRoom {
        id: "engineering",
        code: "r6t-3hc",
        kind: chatroom::RoomKind::Chat,
        people: &[("sample-bernd", "Bernd"), ("sample-dario", "Dario"), ("sample-elif", "Elif")],
        lines: &[
            (1, "CI is green on all four platforms."),
            (2, "The nightly took 41 minutes."),
            (0, "Better than last week."),
            (3, "I trimmed the font cache step."),
            (1, "Nice, merging it."),
        ],
        unread: 0,
    },
    SampleRoom {
        id: "all-hands",
        code: "w8d-5pn",
        kind: chatroom::RoomKind::Meeting,
        people: &[
            ("sample-anna", "Anna"),
            ("sample-bernd", "Bernd"),
            ("sample-carla", "Carla"),
            ("sample-dario", "Dario"),
            ("sample-elif", "Elif"),
        ],
        lines: &[
            (1, "Monday 10:00, Studio B."),
            (0, "I will join from my phone."),
            (2, "The slides are in the folder."),
        ],
        unread: 0,
    },
];

/// The description `list_app_ops` shows for an op.
#[must_use]
pub fn op_def(name: &str, summary: &str) -> String {
    serde_json::json!({
        "name": name,
        "summary": summary,
        "description": summary,
        "args": [],
        "examples": [],
    })
    .to_string()
}

/// Adds the ops to `config`.
pub fn register_ops(config: &mut AppConfig) {
    for (name, summary) in OPS {
        let json = Json::parse(AzString::from(op_def(name, summary).as_str()))
            .into_result()
            .unwrap_or_else(|_| Json::null());
        config.add_e2e_command(AzString::from(name), json, on_op);
    }
}

fn answer(json: &serde_json::Value) -> CustomE2eOpResult {
    CustomE2eOpResult {
        handled: true,
        json: AzString::from(json.to_string().as_str()),
    }
}

fn failed(why: &str) -> CustomE2eOpResult {
    answer(&serde_json::json!({ "success": false, "error": why }))
}

/// The state of a start, for the next test of a scenario file (they run in one process): no call, no room open, no settings, no
/// direct-call page, no panel, no menu. The rooms and the form stay.
fn reset(s: &mut MeetState) {
    s.recordings.forget_theirs();
    s.direct.end_call();
    s.direct.held = None;
    if let Some(room) = s.room.as_mut() {
        room.stage = Stage::Start;
        room.direct = false;
        // a lookup a test left running (its answer is ignored now: the stage is not Opening) must not hold the next one
        room.busy = false;
        room.entry = None;
        room.room_id.clear();
        room.code.clear();
        room.link.clear();
        room.peers.clear();
    }
    s.remotes.clear();
    for chat in s.chats.values_mut() {
        chat.sample_knock("sample-knock", "");
    }
    s.open_room = None;
    s.direct.open = false;
    azul_appkit::ui::close_settings(&s.kit);
    s.call.leave();
    s.call.corner = None;
    s.call.scheduling = false;
    s.call.facts = None;
    s.call.codes = false;
    s.call.leaving = None;
    s.panel = SidePanel::Closed;
    s.view = ViewMode::Grid;
    s.mic_on = false;
    s.cam_on = false;
    s.deafened = false;
    s.camera_denied = false;
    s.mic_denied = false;
    s.room_copied = false;
    s.notice = Text::default();
    s.asked_link = None;
    s.transcription = transcribe::Transcription::new();
    s.transcribe_me = false;
    s.transcribe_answers = transcribe::Answers::default();
    s.notes.clear();
}

/// The transcript of the demo call as the window shows it: the people called `agreed` let the others transcribe their voice, this
/// device's own voice too when `me`, this device writes when `writing`, and `problem` says that no recognizer takes the sound. No
/// stream runs. The names of the people that are in the call and agreed are returned.
fn show_transcript(s: &mut MeetState, agreed: &[String], me: bool, writing: bool, problem: bool) -> Vec<String> {
    let keys: Vec<(u64, String)> = s.remotes.iter().map(|r| (r.key, name_of(s, r.key))).collect();
    let mut found = Vec::new();
    for (key, name) in keys {
        let yes = agreed.iter().any(|a| a.eq_ignore_ascii_case(&name));
        s.transcription.peer_consent(
            key,
            if yes { transcript::KIND_TRANSCRIPTION_ON } else { transcript::KIND_TRANSCRIPTION_OFF },
        );
        if yes {
            found.push(name);
        }
    }
    s.transcribe_me = me;
    transcribe::sync_consent(s);
    s.transcription.show(writing, problem);
    found
}

/// The panel an op names.
fn panel_of(name: &str) -> Option<SidePanel> {
    match name {
        "chat" => Some(SidePanel::Chat),
        "people" => Some(SidePanel::People),
        "tools" => Some(SidePanel::Tools),
        "statistics" => Some(SidePanel::Statistics),
        "closed" => Some(SidePanel::Closed),
        _ => None,
    }
}

/// The sample room an op names.
fn sample_of(id: &str) -> Option<&'static SampleRoom> {
    SAMPLE.iter().find(|r| r.id == id)
}

/// The sample rooms into this device's rooms; how many were added. `None` until the identity is
/// loaded (the rooms are this device's: its id is on every entry).
fn load_sample(s: &mut MeetState) -> Option<usize> {
    let me = s.identity.as_ref()?.device().to_string();
    let language = azul_appkit::l10n::locale();
    let mut added = 0;
    for (order, sample) in SAMPLE.iter().enumerate() {
        if s.chats.contains_key(sample.id) {
            continue;
        }
        let mut members: Vec<(&str, &str)> = vec![(me.as_str(), s.name.as_str())];
        members.extend(sample.people.iter().copied());
        let next = (sample.kind == chatroom::RoomKind::Meeting).then(|| {
            let quarter = (wall_ms() / 900_000 + 2) * 900;
            let starts = quarter + if order == 0 { 0 } else { 86_400 };
            (starts, starts + 2_700)
        });
        let said: Vec<(usize, String)> =
            sample.lines.iter().map(|(who, line)| (*who, azul_appkit::sample::content(&language, line, crate::sample_de::GERMAN))).collect();
        let lines: Vec<(usize, &str)> = said.iter().map(|(who, line)| (*who, line.as_str())).collect();
        let mut chat = chatroom::ChatRoom::sample(sample.id, sample.code, sample.kind, &me, &members, &lines, sample.unread);
        // the talk of the last hour: a message every four minutes, the newest a moment ago
        let (now, count) = (wall_ms(), sample.lines.len() as u64);
        chat.sample_times((0..count).map(|n| now.saturating_sub((count - n) * 240_000)));
        s.index.upsert(roomlist::RoomEntry {
            room: sample.id.to_string(),
            code: sample.code.to_string(),
            kind: sample.kind.as_str().to_string(),
            server: String::new(),
            // the first meeting is in a while, the other tomorrow: what the start page lists first
            starts_at: next.map(|(starts, _)| starts),
            ends_at: next.map(|(_, ends)| ends),
            device: me.clone(),
            invite: None,
            member: true,
            read_seq: chat.read_seq,
            departed: BTreeMap::new(),
            // the first is the newest: the list is newest first
            joined: 1_700_000_000 + (SAMPLE.len() - order) as u64,
        });
        s.chats.insert(sample.id.to_string(), chat);
        added += 1;
    }
    Some(added)
}

/// The room's view, as `open_room_view` leaves it, without binding an endpoint or announcing anything.
fn open_room(s: &mut MeetState, id: &str) -> bool {
    let Some(chat) = s.chats.get_mut(id) else {
        return false;
    };
    chat.mark_read();
    s.open_room = Some(id.to_string());
    s.room_copied = false;
    s.notice = Text::default();
    true
}

/// The call screen of the sample room `sample`: the room's session in the call stage, its people as
/// connected participants.
fn demo_call(s: &mut MeetState, sample: &SampleRoom) -> bool {
    let Some(chat) = s.chats.get(sample.id) else {
        return false;
    };
    let (code, link) = (chat.code.clone(), chat.link(rooms::APP_LINK_PREFIX));
    let Some(room) = s.room.as_mut() else {
        return false;
    };
    room.stage = Stage::InRoom;
    room.room_id = sample.id.to_string();
    room.code = code;
    room.link = link;
    room.created = false;
    room.peers = sample
        .people
        .iter()
        .map(|(device, name)| rooms::PeerRecord {
            node_id: format!("node-{device}"),
            ticket: String::new(),
            name: (*name).to_string(),
            device: Some((*device).to_string()),
            sig: None,
            chat_only: false,
        })
        .collect();
    s.open_room = None;
    s.remotes = sample
        .people
        .iter()
        .enumerate()
        .map(|(i, (device, _))| {
            let mut remote = Remote::new(i as u64 + 1, format!("node-{device}"));
            // a direct connection, 24 ms: the status slot's link pie
            remote.path = Some((true, 24.0));
            remote
        })
        .collect();
    true
}

/// An endpoint that only reads ids: it has no protocol name, so it is not bound.
fn reader() -> IrohEndpoint {
    IrohEndpoint::bind(IrohConfig::create(AzString::from_const_str("")))
}

/// A direct call with people who call themselves `names`, as many as there are [`IDS`]; they all record when `recording`. How many are in it.
fn demo_direct(s: &mut MeetState, names: &[String], recording: bool) -> Option<usize> {
    reset(s);
    s.room.as_mut()?.enter_direct();
    s.direct.in_call = true;
    let reader = reader();
    for (handle, (id, name)) in (1u64..).zip(IDS.iter().zip(names)) {
        let who = crate::reachable::Reachable::in_address(&reader, id)?;
        direct_call::show_person(s, handle, direct::Person { who, name: chatroom::clean_name(name) });
        let mut remote = Remote::new(handle, (*id).to_string());
        remote.path = Some((true, 24.0));
        s.remotes.push(remote);
    }
    if recording {
        for key in s.remotes.iter().map(|r| r.key).collect::<Vec<u64>>() {
            record_run::on_message(s, key, &crate::record::encode(crate::record::Word::Started(1)));
        }
    }
    Some(s.remotes.len())
}

/// The page for direct calls after the demo call.
fn show_recent(s: &mut MeetState) {
    reset(s);
    s.direct.open = true;
}

/// That page, and over it the question about the relay at `url`: the first person of the demo call has it in their address.
fn show_relay_question(s: &mut MeetState, url: &str) {
    show_recent(s);
    s.direct.held = crate::reachable::Reachable::in_address(&reader(), IDS[0])
        .map(|who| direct::Held { who, relay: relays::UnknownRelay::shown(url) });
}

/// The names an argument lists; "all" is everyone in the call.
fn names_in(s: &MeetState, args: &serde_json::Value, key: &str) -> Option<Vec<String>> {
    let value = args.get(key)?;
    if value.as_str() == Some("all") {
        return Some(s.remotes.iter().map(|r| remote_name(s, &r.node_id)).collect());
    }
    Some(value.as_array()?.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
}

/// Fills the demo call up to `count` others.
fn fill(s: &mut MeetState, count: usize) {
    let count = count.min(MAX_PEOPLE);
    let Some(room) = s.room.as_mut() else {
        return;
    };
    room.peers.truncate(count);
    while room.peers.len() < count {
        let i = room.peers.len();
        let round = i / NAMES.len();
        let name = NAMES[i % NAMES.len()];
        room.peers.push(rooms::PeerRecord {
            node_id: format!("node-more-{i}"),
            ticket: String::new(),
            name: if round == 0 { name.to_string() } else { format!("{name} {}", round + 1) },
            device: Some(format!("sample-more-{i}")),
            sig: None,
            chat_only: false,
        });
    }
    let nodes: Vec<String> = room.peers.iter().map(|p| p.node_id.clone()).collect();
    s.remotes.truncate(count);
    for (i, node) in nodes.into_iter().enumerate().skip(s.remotes.len()) {
        let mut remote = Remote::new(i as u64 + 1, node);
        remote.path = Some((true, 24.0));
        s.remotes.push(remote);
    }
}

/// What goes on in the demo call, as `args` has it (the module's words name the fields); how many others are in it.
fn stage(s: &mut MeetState, args: &serde_json::Value) -> Result<usize, &'static str> {
    let word = |key: &str| args.get(key).and_then(serde_json::Value::as_str);
    if let Some(count) = args.get("people").and_then(serde_json::Value::as_u64) {
        fill(s, usize::try_from(count).unwrap_or(MAX_PEOPLE));
    }
    let of = |s: &MeetState, name: &str| {
        if name == "me" {
            return Some(s.me);
        }
        s.remotes.iter().find(|r| remote_name(s, &r.node_id) == name).map(|r| r.key)
    };
    let key_of = |s: &MeetState, name: &str| of(s, name).ok_or("nobody of that name is in the call");
    if let Some(names) = names_in(s, args, "cameras") {
        s.call.staged.pictures.retain(|tile, _| tile.kind == tiles::TileKind::Screen);
        for (i, name) in names.iter().enumerate() {
            let key = key_of(s, name)?;
            if let Some(picture) = sample_picture::camera(i) {
                s.call.staged.pictures.insert(call_ui::camera_of(key), picture);
            }
        }
    }
    if let Some(name) = word("screen") {
        s.call.staged.pictures.retain(|tile, _| tile.kind == tiles::TileKind::Camera);
        for r in &mut s.remotes {
            r.sync = None;
        }
        if !name.is_empty() {
            let key = key_of(s, name)?;
            if let Some(r) = s.remotes.iter_mut().find(|r| r.key == key) {
                r.sync = Some(routes::Sync { sends_screen: true, ..routes::Sync::default() });
            }
            if let Some(picture) = sample_picture::screen() {
                s.call.staged.pictures.insert(tiles::Tile { key, kind: tiles::TileKind::Screen }, picture);
            }
        }
    }
    if let Some(names) = names_in(s, args, "speaking") {
        let keys = names.iter().map(|n| key_of(s, n)).collect::<Result<BTreeSet<u64>, _>>()?;
        s.call.staged.speaking = keys;
    }
    let (muted, hands) = (names_in(s, args, "muted"), names_in(s, args, "hands"));
    if muted.is_some() || hands.is_some() {
        let names: Vec<String> = s.remotes.iter().map(|r| remote_name(s, &r.node_id)).collect();
        for (r, name) in s.remotes.iter_mut().zip(&names) {
            let mut state = r.state.unwrap_or_default();
            if let Some(muted) = &muted {
                state.muted = muted.contains(name);
            }
            if let Some(hands) = &hands {
                state.hand = hands.contains(name);
            }
            r.state = Some(state);
        }
        if let Some(hands) = &hands {
            s.call.hand = hands.iter().any(|n| n == "me");
        }
    }
    if let Some(name) = word("pinned") {
        s.call.pinned = if name.is_empty() { None } else { Some(key_of(s, name)?) };
    }
    match word("view") {
        Some("speaker") => s.view = ViewMode::Speaker,
        Some("gallery") => s.view = ViewMode::Grid,
        Some(_) => return Err("a view is speaker or gallery"),
        None => {}
    }
    if let Some(menu) = word("menu") {
        s.call.popup = match menu {
            "none" => None,
            "mic" => Some(call_ui::Popup::Mic),
            "camera" => Some(call_ui::Popup::Camera),
            "share" => {
                s.call.displays = vec![(1, String::from("Screen 1 (2560 \u{d7} 1440)")), (2, String::from("Screen 2 (1920 \u{d7} 1080)"))];
                Some(call_ui::Popup::Share)
            }
            "react" => Some(call_ui::Popup::React),
            "more" => Some(call_ui::Popup::More),
            "details" => Some(call_ui::Popup::Details),
            _ => return Err("a menu is mic, camera, share, react, more, details or none"),
        };
    }
    if let Some(list) = args.get("react").and_then(serde_json::Value::as_array) {
        let who = list.first().and_then(serde_json::Value::as_str).unwrap_or_default().to_string();
        let kind = list.get(1).and_then(serde_json::Value::as_u64).and_then(|k| u8::try_from(k).ok()).unwrap_or(0);
        let now = now_ms(s);
        if !s.call.react(who, kind, now) {
            return Err("there is no such reaction");
        }
    }
    if let Some(lines) = args.get("captions").and_then(serde_json::Value::as_array) {
        s.transcription.show(true, false);
        for line in lines {
            let part = |i: usize| line.get(i).and_then(serde_json::Value::as_str).unwrap_or_default();
            s.transcription.caption(part(0), part(1));
        }
    }
    if let Some(name) = word("knock") {
        let id = call_room_id(s).or_else(|| s.open_room.clone()).ok_or("no room is open")?;
        if let Some(chat) = s.chats.get_mut(&id) {
            chat.sample_knock("sample-knock", name);
        }
    }
    if let Some(list) = names_in(s, args, "denied") {
        s.mic_denied = list.iter().any(|n| n == "microphone");
        s.camera_denied = list.iter().any(|n| n == "camera");
    }
    if let Some(idle) = args.get("idle").and_then(serde_json::Value::as_bool) {
        s.call.stage_idle(idle);
    }
    if let Some(open) = args.get("scheduling").and_then(serde_json::Value::as_bool) {
        s.call.scheduling = open;
    }
    if let Some(open) = args.get("facts").and_then(serde_json::Value::as_bool) {
        s.call.facts = Some(open);
    }
    Ok(s.remotes.len())
}

extern "C" fn on_op(mut data: RefAny, mut info: CallbackInfo, name: AzString, args: AzString) -> CustomE2eOpResult {
    let args: serde_json::Value = serde_json::from_str(args.as_str()).unwrap_or(serde_json::Value::Null);
    let text = |key: &str| args.get(key).and_then(|v| v.as_str()).unwrap_or_default().to_string();
    // A handle to the app for what runs on a thread: taken before the state is borrowed.
    let app = data.clone();
    let Some(mut s) = data.downcast_mut::<MeetState>() else {
        return failed("the app has no state");
    };
    let result = match name.as_str() {
        OP_LOAD_SAMPLE => match load_sample(&mut s) {
            Some(added) => answer(&serde_json::json!({ "success": true, "rooms": added })),
            // the identity comes from the keyring a moment after the start: asked again next turn. The start asks the
            // keyring for nothing, so this op is the person's Unlock for a scenario.
            None => {
                crate::device_identity::load_identity_with(&mut s, &mut info, true);
                // Nothing on the screen changed: no rebuild. One with every attempt kept the window without a page to hear the
                // keyring's answer, and the op waited for it in vain.
                return answer(&serde_json::json!({ "success": true, "pending": true }));
            }
        },
        OP_OPEN_ROOM => {
            let which = text("room");
            // `live`: the real opening (the endpoint bound, the room's chat kept up) of any room of this
            // device, as a click on its row does; else a look at a sample room without the network
            let live = args.get("live").and_then(serde_json::Value::as_bool).unwrap_or(false);
            if which == "none" {
                if live {
                    close_room_view(&mut s);
                } else {
                    s.open_room = None;
                }
                answer(&serde_json::json!({ "success": true }))
            } else if live && s.chats.contains_key(&which) {
                open_room_view(&mut s, &which, false);
                answer(&serde_json::json!({ "success": true, "room": which }))
            } else if !live && open_room(&mut s, &which) {
                answer(&serde_json::json!({ "success": true, "room": which }))
            } else {
                failed("there is no such room: load the sample first")
            }
        }
        OP_DEMO_CALL => {
            let which = if text("room").is_empty() { String::from("release-night") } else { text("room") };
            match sample_of(&which) {
                Some(sample) if demo_call(&mut s, sample) => answer(&serde_json::json!({ "success": true, "room": which })),
                _ => failed("there is no such sample room: load the sample first"),
            }
        }
        OP_DEMO_DIRECT => {
            let names = names_in(&s, &args, "people").unwrap_or_default();
            let relay = text("relay");
            if names.is_empty() {
                if relay.is_empty() {
                    show_recent(&mut s);
                } else {
                    show_relay_question(&mut s, &relay);
                }
                answer(&serde_json::json!({ "success": true, "people": 0 }))
            } else {
                let recording = args.get("recording").and_then(serde_json::Value::as_bool).unwrap_or(false);
                match demo_direct(&mut s, &names, recording) {
                    Some(shown) => answer(&serde_json::json!({ "success": true, "people": shown })),
                    None => failed("there is no session to show a call in"),
                }
            }
        }
        OP_FORM => match text("form").as_str() {
            form @ ("phone" | "desktop" | "auto") => {
                s.form = ui_frame::form_of(Some(form));
                answer(&serde_json::json!({ "success": true, "form": form }))
            }
            _ => failed("a form is phone, desktop or auto"),
        },
        OP_STAGE => match stage(&mut s, &args) {
            Ok(shown) => answer(&serde_json::json!({ "success": true, "people": shown })),
            Err(why) => failed(why),
        },
        OP_RESET => {
            reset(&mut s);
            answer(&serde_json::json!({ "success": true }))
        }
        // A read: nothing changed, so no rebuild of the window follows.
        OP_CALL_REPORT => {
            return answer(&serde_json::json!({ "success": true, "report": call_proof::report(&s) }));
        }
        OP_TRANSCRIPT => {
            let flag = |key: &str| args.get(key).and_then(serde_json::Value::as_bool).unwrap_or(false);
            let agreed: Vec<String> = args
                .get("agreed")
                .and_then(serde_json::Value::as_array)
                .map(|list| list.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            let found = show_transcript(&mut s, &agreed, flag("me"), flag("writing"), flag("problem"));
            let banner = transcribe::view(&s).banner;
            answer(&serde_json::json!({ "success": true, "agreed": found, "banner": banner }))
        }
        OP_WRITE_NOTES => {
            let which = if text("room").is_empty() { String::from("release-night") } else { text("room") };
            match s.chats.get(&which).map(|chat| store::chat_lines(chat.messages())) {
                Some(chat) => {
                    let inputs = write_notes::Inputs::Texts { transcript: sample_transcript(&azul_appkit::l10n::locale()), chat: Some(chat) };
                    // A scenario sends nothing to anyone: the notes are written on this device.
                    write_notes::begin(&mut s, &mut info, app, &which, Some(inputs), None);
                    answer(&serde_json::json!({ "success": true, "room": which }))
                }
                None => failed("there is no such room: load the sample first"),
            }
        }
        OP_PANEL => match panel_of(&text("panel")) {
            Some(panel) => {
                set_panel(&mut s, panel);
                answer(&serde_json::json!({ "success": true }))
            }
            None => failed("a panel is chat, people, tools, statistics or closed"),
        },
        _ => {
            return CustomE2eOpResult {
                handled: false,
                json: AzString::from(""),
            }
        }
    };
    drop(s);
    // The window is built again, now that the state has changed.
    let timer = Timer::create(data.clone(), on_rebuild, info.get_system_time_fn())
        .with_delay(Duration::System(SystemTimeDiff::from_millis(1)));
    info.add_timer(TimerId::unique(), timer);
    result
}

extern "C" fn on_rebuild(_data: RefAny, _info: TimerCallbackInfo) -> TimerCallbackReturn {
    TimerCallbackReturn::terminate_and_refresh_dom()
}

#[cfg(test)]
#[path = "e2e_ops_test.rs"]
mod e2e_ops_test;

#[cfg(test)]
#[path = "e2e_ops_transcript_test.rs"]
mod e2e_ops_transcript_test;
