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
//! - `azmeet_sheet` `{"for": "file" | "room" | "none"}`: the phone's action sheet (File's items, or the
//!   open room's).
//! - `azmeet_panel` `{"panel": "chat" | "people" | "statistics" | "closed"}`: what the Preview shows in
//!   a call (the View tab's buttons, which sit under the sidebar's own "People" for a text search).
//! - `azmeet_reset`: back to the state of a start for the next scenario test, one process running a
//!   whole file: the call left, no room open, no settings, no direct-call page, no sheet, the first
//!   tab, the chat in the Preview, the sidebar as a start has it (the sample rooms stay).
//! - `azmeet_tab` `{"index": 0..3}`: shows a tab of the ribbon (File, Home, Call, View): the tab
//!   strip's words are icons on a phone, and a scenario names a tab by its place, not by its looks.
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
pub const OP_SHEET: &str = "azmeet_sheet";
pub const OP_TAB: &str = "azmeet_tab";
pub const OP_PANEL: &str = "azmeet_panel";
pub const OP_RESET: &str = "azmeet_reset";
pub const OP_CALL_REPORT: &str = "azmeet_call_report";
pub const OP_TRANSCRIPT: &str = "azmeet_transcript";
pub const OP_WRITE_NOTES: &str = "azmeet_write_notes";

/// How many tabs the ribbon has: File, Home, Call, View.
pub(crate) const TAB_COUNT: u64 = 4;

/// The ops and what `list_app_ops` says of them.
static OPS: [(&str, &str); 10] = [
    (OP_LOAD_SAMPLE, "put five sample rooms (two meetings and three chat rooms, with made-up people and messages) into the rooms of this device"),
    (OP_OPEN_ROOM, "open a room's view: {\"room\": \"release-night|design|support|none\", \"live\": false}"),
    (OP_DEMO_CALL, "show the call screen of a sample room with its people as participants: {\"room\": \"release-night\"}"),
    (OP_SHEET, "open the phone's action sheet: {\"for\": \"file|room|none\"}"),
    (OP_TAB, "show a tab of the ribbon: {\"index\": 0|1|2|3} (File, Home, Call, View)"),
    (OP_PANEL, "what the Preview shows in a call: {\"panel\": \"chat|people|statistics|closed\"}"),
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

/// The state of a start, for the next test of a scenario file (they run in one process): no call, no
/// room open, no settings, no direct-call page, no sheet, the first tab, the chat in the Preview, the
/// sidebar and the Preview as a start has them. The rooms stay.
fn reset(s: &mut MeetState) {
    if let Some(room) = s.room.as_mut() {
        room.stage = Stage::Start;
        // a lookup a test left running (its answer is ignored now: the stage is not Opening) must not hold the next one
        room.busy = false;
        room.room_id.clear();
        room.code.clear();
        room.link.clear();
        room.peers.clear();
    }
    s.remotes.clear();
    s.open_room = None;
    s.direct.open = false;
    azul_appkit::ui::close_settings(&s.kit);
    s.sheet = None;
    s.panel = SidePanel::Chat;
    s.ribbon_tab = 0;
    s.show_preview = true;
    s.room_copied = false;
    s.notice = Text::default();
    s.asked_link = None;
    s.transcription = transcribe::Transcription::new();
    s.transcribe_me = false;
    s.transcribe_answers = transcribe::Answers::default();
    s.notes.clear();
    s.sidebar = ui_frame::initial_sidebar(s.form, ui_frame::touch_platform());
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
    let mut added = 0;
    for (order, sample) in SAMPLE.iter().enumerate() {
        if s.chats.contains_key(sample.id) {
            continue;
        }
        let mut members: Vec<(&str, &str)> = vec![(me.as_str(), s.name.as_str())];
        members.extend(sample.people.iter().copied());
        let chat = chatroom::ChatRoom::sample(sample.id, sample.code, sample.kind, &me, &members, sample.lines, sample.unread);
        s.index.upsert(roomlist::RoomEntry {
            room: sample.id.to_string(),
            code: sample.code.to_string(),
            kind: sample.kind.as_str().to_string(),
            server: String::new(),
            starts_at: None,
            ends_at: None,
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
                answer(&serde_json::json!({ "success": true, "pending": true }))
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
        OP_SHEET => match text("for").as_str() {
            "none" => {
                s.sheet = None;
                answer(&serde_json::json!({ "success": true }))
            }
            "file" => {
                s.sheet = Some(ui::SheetView::File);
                answer(&serde_json::json!({ "success": true }))
            }
            "room" => match s.open_room.clone().or_else(|| sample_of("release-night").map(|r| r.id.to_string())) {
                Some(id) => {
                    s.sheet = Some(ui::SheetView::Room(id));
                    answer(&serde_json::json!({ "success": true }))
                }
                None => failed("no room is open"),
            },
            _ => failed("a sheet is for file, room or none"),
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
                    let inputs = write_notes::Inputs::Texts { transcript: SAMPLE_TRANSCRIPT.to_string(), chat: Some(chat) };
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
            None => failed("a panel is chat, people, statistics or closed"),
        },
        OP_TAB => match args.get("index").and_then(serde_json::Value::as_u64) {
            Some(index) if index < TAB_COUNT => {
                s.ribbon_tab = index as usize;
                answer(&serde_json::json!({ "success": true, "index": index }))
            }
            _ => failed("a tab is 0 (File), 1 (Home), 2 (Call) or 3 (View)"),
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
