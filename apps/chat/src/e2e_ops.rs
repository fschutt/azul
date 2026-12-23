//! The debug server's ops of AzChat: a phone has no command line (`--sample`), a scenario file cannot tell the app that someone wrote
//! to it and cannot read what the window holds besides the words on it. They exist only where the debug server does: a shipped build
//! has no server to call them.
//!
//! - `azchat_load_sample`: fills the app with the sample (the people, the conversations, their messages at a fixed time), as
//!   `--sample` does; `#general` is open. With `empty: true` there is nobody and nothing: the first start;
//! - `azchat_open` (`title`: a channel's name, the people of a direct message): opens that conversation, as a tap on its row;
//! - `azchat_incoming` (`from`: the device id of a person of the sample, `text`): a message of that person arrives in the open
//!   conversation, as a peer's record does;
//! - `azchat_typing` (`from`): that person writes in the open conversation, until the next message of theirs;
//! - `azchat_record` (`ms`): a voice message of that length is being recorded, a tone in the microphone's place;
//! - `azchat_fill` (`count`): so many messages more stand in the open conversation (the long list), with `pictures: true` every sixth with
//!   a picture, with `thread: true` as answers in the open thread;
//! - `azchat_on_phone`: the window sits on a Pixel 8 (its bars, its cutout) and draws under the bars as a phone's build does;
//! - `azchat_link`: the invite link of the open conversation (a proof run hands it to the second device);
//! - `azchat_state`: what the window holds, as JSON (`snapshot.rs`).

use azul::{error::CustomE2eOpResult, json::Json, prelude::*, str::String as AzString, time::SystemTimeDiff, widgets::SidebarState};
use azul_chat_core::{backup::HistoryKey, limits, record::Record, space::{SpaceKind, SpaceState}};
use azul_room_core::entry::{Attachment, Entry};

use crate::{
    backup_run::LastCopy,
    over::Over,
    snapshot::{quoted, Snapshot},
    ui::{self, ChatApp, Reading, Side},
};

/// The op that loads the sample.
pub const LOAD_SAMPLE: &str = "azchat_load_sample";
/// The op that opens a conversation.
pub const OPEN: &str = "azchat_open";
/// The op that puts the window on a phone.
pub const ON_PHONE: &str = "azchat_on_phone";
/// The op that has somebody write.
pub const TYPING: &str = "azchat_typing";
/// The op that records a tone.
pub const RECORD: &str = "azchat_record";
/// The op that makes a long conversation.
pub const FILL: &str = "azchat_fill";
/// The op that delivers a message of someone else.
pub const INCOMING: &str = "azchat_incoming";
/// The op that reports the window's state.
pub const STATE: &str = "azchat_state";
/// The op that sets where the backup stands.
pub const BACKUP: &str = "azchat_backup";
/// The op that tells the invite link of the open conversation.
pub const LINK: &str = "azchat_link";

/// The history key the sample shows (a fixed one: a picture is the same every time).
const SAMPLE_HISTORY_KEY: [u8; 32] = [
    0x3f, 0x9a, 0x12, 0xbc, 0x0d, 0x4e, 0x5f, 0x60, 0x71, 0x82, 0x93, 0xa4, 0xb5, 0xc6, 0xd7, 0xe8, 0xf9, 0x0a, 0x1b, 0x2c, 0x3d,
    0x4e, 0x5f, 0x60, 0x71, 0x82, 0x93, 0xa4, 0xb5, 0xc6, 0xd7, 0xe8,
];

/// What the server lists of an op: its name, what it does, and its arguments (`args` is the JSON of the list). No quote or backslash
/// stands in these texts: they go into the definition as they are.
struct Op {
    name: &'static str,
    summary: &'static str,
    description: &'static str,
    args: &'static str,
}

/// The ops, in the order the server lists them.
static OPS: [Op; 10] = [
    Op {
        name: ON_PHONE,
        summary: "put the window on a simulated Pixel 8",
        description: "The window gets the bars and the cutout of a Pixel 8 and draws under them, as the build for a phone does.",
        args: "[]",
    },
    Op {
        name: LOAD_SAMPLE,
        summary: "fill the app with the sample conversations",
        description: "Loads the people, the conversations and the messages of the sample at a fixed time, as --sample does. The \
                      channel general is open.",
        args: "[]",
    },
    Op {
        name: OPEN,
        summary: "open a conversation",
        description: "title: a channel's name, or the people of a direct message as the column says them. The conversation opens \
                      as a tap on its row opens it.",
        args: r#"[{"name":"title","type":"string"}]"#,
    },
    Op {
        name: TYPING,
        summary: "a person writes in the open conversation",
        description: "from: the device id of a person of the sample. The line under the composer says so until their next message.",
        args: r#"[{"name":"from","type":"string"}]"#,
    },
    Op {
        name: RECORD,
        summary: "a voice message is being recorded",
        description: "ms: how long it is so far. A tone stands in the microphone's place, through the same path.",
        args: r#"[{"name":"ms","type":"number"}]"#,
    },
    Op {
        name: FILL,
        summary: "put many messages before those of the open conversation",
        description: "count: how many (at most 20000), of the people of the sample, one every few minutes.",
        args: r#"[{"name":"count","type":"number"}]"#,
    },
    Op {
        name: INCOMING,
        summary: "a message of another person arrives in the open conversation",
        description: "from: the device id of a person of the sample (dev-anna, dev-bernd, dev-chiara, dev-dmitri). text: what \
                      they wrote. The message is listed and counts as unread when the conversation is not the open one.",
        args: r#"[{"name":"from","type":"string"},{"name":"text","type":"string"}]"#,
    },
    Op {
        name: BACKUP,
        summary: "set where the team drive backup stands",
        description: "stage: none (no team drive), choose (a drive and no key yet) or ready (a key; waiting: the segments waiting, \
                      default 0). The drive of the sample is a fake: nothing is copied.",
        args: r#"[{"name":"stage","type":"string"},{"name":"waiting","type":"number"}]"#,
    },
    Op {
        name: LINK,
        summary: "the invite link of the open conversation",
        description: "Answers {success, link}: the link a person sends to another to join the open conversation. The debug server \
                      is the only place that shows it outside the window.",
        args: "[]",
    },
    Op {
        name: STATE,
        summary: "what the window holds: the conversation, the list, the thread, the composer",
        description: "Answers one JSON object: spaces, team, current, kind, listed, built, first, at_end, filled, thread_at_end, last, last_quotes, blocked, hovered, unread, reading \
                      (conversation, new, join, members, report or storage), thread, thread_answers, over, side, pinned, editing, \
                      quoting, recording, mic, sound, draft, query, channels, notice, settings, backup_waiting, backup, live, peers, \
                      here, writes, frame_us, layout_us, phone. A scenario reads one with assert_response and a path such as result.reading.",
        args: "[]",
    },
];

/// The definition the server lists for an op.
fn definition(op: &Op) -> Json {
    let text = format!(
        "{{\"name\":\"{}\",\"summary\":\"{}\",\"description\":\"{}\",\"args\":{},\"examples\":[]}}",
        op.name, op.summary, op.description, op.args
    );
    Json::parse(AzString::from(text.as_str())).into_result().unwrap_or_else(|_| Json::null())
}

/// Adds the debug server's ops to `config`.
pub fn register_ops(config: &mut AppConfig) {
    for op in &OPS {
        config.add_e2e_command(AzString::from(op.name), definition(op), on_op);
    }
}

/// The argument `key` of an op, as the JSON value the server passed (none: the text is no JSON, or holds no such key).
fn argument(args: &str, key: &str) -> Option<Json> {
    Json::parse(AzString::from(args)).into_result().ok()?.get_key(key).into_option()
}

/// The number argument `key` (none, or no number, or a negative one: 0).
fn number_of(args: &str, key: &str) -> usize {
    argument(args, key)
        .and_then(|value| value.as_int().into_option())
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(0)
}

/// The text argument `key` (none: empty).
fn text_of(args: &str, key: &str) -> String {
    argument(args, key)
        .and_then(|value| value.as_string().into_option())
        .map(|text| text.as_str().to_string())
        .unwrap_or_default()
}

/// The state of the window, as `azchat_state` answers it.
pub(crate) fn snapshot_of(s: &ChatApp) -> Snapshot {
    let facts = ui::Facts::of(s);
    let space = s.current_space();
    let log = s.current_log();
    let text_of_message = |id: &Option<String>| {
        id.as_deref().and_then(|id| log.and_then(|l| l.get(id))).map(|m| m.text.clone()).unwrap_or_default()
    };
    Snapshot {
        phone: s.phone,
        spaces: s.index.spaces.len(),
        team: s.current_team().map(|t| t.name.clone()).unwrap_or_default(),
        current: space.map(|sp| s.title_of(sp)).unwrap_or_default(),
        kind: match space {
            None => "",
            Some(sp) if sp.state == SpaceState::Request => "request",
            Some(sp) => match sp.kind {
                SpaceKind::Channel => "channel",
                SpaceKind::Direct => "direct",
                SpaceKind::Group => "group",
            },
        },
        listed: log.map_or(0, |l| l.top_level(limits::MAX_LISTED).len()),
        built: s.win.end.saturating_sub(s.win.first),
        first: s.win.first,
        at_end: s.at_end,
        filled: true,
        thread_at_end: true,
        last: log.and_then(|l| l.messages().last()).map(|m| if m.deleted { String::from("(deleted)") } else { m.text.clone() }).unwrap_or_default(),
        last_quotes: log.and_then(|l| l.messages().last()).is_some_and(|m| m.quote.is_some()),
        blocked: s.index.blocked.len(),
        hovered: text_of_message(&s.hover.as_ref().map(|h| h.id.clone())),
        unread: facts.unread(),
        reading: match &s.reading {
            Reading::Conversation => "conversation",
            Reading::New(_) => "new",
            Reading::Join(_) => "join",
            Reading::Members => "members",
            Reading::Report(_) => "report",
            Reading::Storage => "storage",
        },
        thread: text_of_message(&s.thread),
        thread_answers: s.thread.as_deref().and_then(|id| log.map(|l| l.reply_count(id))).unwrap_or(0),
        over: match &s.over {
            Over::Nothing => "nothing",
            Over::Menu { .. } => "menu",
            Over::React { .. } => "react",
            Over::Signs { .. } => "signs",
            Over::Jump { .. } => "jump",
            Over::Delete(_) => "delete",
            Over::Leave(_) => "leave",
            Over::RemoveChannel(_) => "remove-channel",
        },
        side: if !s.query.trim().is_empty() {
            "search"
        } else if s.thread.is_some() {
            "thread"
        } else if s.side == Side::Pins {
            "pins"
        } else if s.shows_people() || s.people_over {
            "people"
        } else {
            "none"
        },
        pinned: log.map_or(0, |l| l.pinned().len()),
        editing: s.editing.is_some(),
        quoting: s.quote.is_some(),
        recording: s.voice.recording.as_ref().map_or(0, crate::voice_run::Recording::length_ms),
        mic: s.mic_on,
        sound: s.sound_on,
        draft: s.draft.clone(),
        query: s.query.clone(),
        channels: s.sidebar == SidebarState::Expanded,
        notice: s.notice.clone(),
        settings: azul_appkit::ui::settings_open(&s.kit),
        backup_waiting: s.backup.waiting,
        backup: if !s.backup.signed_in {
            "off"
        } else if s.backup.busy {
            "busy"
        } else if s.backup.has_key {
            "ready"
        } else {
            "choose"
        },
        live: s.net.live_count(),
        peers: s.net.peer_count(),
        here: space.map_or(0, |sp| sp.people.iter().filter(|p| p.device != s.me && s.is_here(&p.device)).count()),
        writes: s.who_types().len(),
        frame_us: 0,
        layout_us: 0,
    }
}

/// `{"success":false,"error":"..."}`.
fn failure(why: &str) -> String {
    format!("{{\"success\":false,\"error\":{}}}", quoted(why))
}

/// A message of `from` arrives in the open conversation.
fn deliver(s: &mut ChatApp, from: &str, text: &str) -> Result<String, String> {
    let room = s.current.clone().ok_or_else(|| "no conversation is open".to_string())?;
    let name = s
        .index
        .find(&room)
        .and_then(|sp| sp.people.iter().find(|p| p.device == from))
        .map(|p| p.name.clone())
        .ok_or_else(|| format!("{from} is not in the open conversation"))?;
    let mut entry = Entry::message(text, None, s.now_ms()).limited().ok_or_else(|| "nothing to deliver".to_string())?;
    entry.name = name;
    let id = azul_room_core::crypto::new_message_id().map_err(|e| e.to_string())?;
    let record = Record { id: id.clone(), sender: from.to_string(), entry };
    s.logs.entry(room.clone()).or_default().apply(&record);
    s.typing.retain(|(r, d, _)| *r != room || d != from);
    if let Some(sp) = s.index.find_mut(&room) {
        sp.active = sp.active.max(record.entry.ts);
    }
    let at_end = s.at_end;
    crate::engine::follow(s, true, at_end);
    Ok(id)
}

/// `count` messages before the ones of the open conversation, of every length a person writes. How many it lists then.
pub(crate) fn fill(s: &mut ChatApp, count: usize, pictures: bool) -> Option<usize> {
    const WORDS: [&str; 6] = [
        "Fine with me.",
        "The build is green again, the cause was a stale cache on one of the machines.",
        "Can somebody look at the second picture? The corner looks a little too dark to me, and the text on it is hard to read.",
        "Done.",
        "I moved the meeting to eleven so that everybody can come. If that does not work for you, say so here and we find another time; \
         the room is free until noon, and after that on the ground floor.",
        "See https://azlin.io for the notes.",
    ];
    let room = s.current.clone()?;
    let people: Vec<(String, String)> = s.index.find(&room)?.people.iter().map(|p| (p.device.clone(), p.name.clone())).collect();
    let picture: Vec<Attachment> = azul_chat_core::sample::file("harbour.jpg")
        .map(|bytes| Attachment {
            name: String::from("harbour.jpg"),
            size: bytes.len() as u64,
            data: azul_pim::data_uri::encode_base64(bytes),
            ..Attachment::default()
        })
        .into_iter()
        .collect();
    let log = s.logs.entry(room).or_default();
    let first = log.messages().next().map_or(1_700_000_000_000, |m| m.ts);
    for i in 0..count {
        let (device, name) = people.get(i / 3 % people.len().max(1))?;
        let mut entry = Entry::message(WORDS[i * 7 % WORDS.len()], None, first - (count - i) as u64 * 180_000);
        entry.name = name.clone();
        if pictures && i % 6 == 0 {
            entry.files = picture.clone();
        }
        log.apply(&Record { id: format!("fill{i:06}"), sender: device.clone(), entry });
    }
    let listed = log.top_level(limits::MAX_LISTED).len();
    s.win = crate::list_window::ListWindow::at_end();
    s.scroll = Some(ui::ScrollTo::End);
    Some(listed)
}

/// `count` answers more stand in the open thread.
fn fill_thread(s: &mut ChatApp, count: usize) {
    let (Some(room), Some(root)) = (s.current.clone(), s.thread.clone()) else { return };
    let me = s.me.clone();
    let log = s.logs.entry(room).or_default();
    let last = log.thread(&root).last().map_or(0, |m| m.ts);
    for i in 0..count {
        let entry = Entry::message(&format!("Answer {i}"), Some(&root), last + 1 + i as u64);
        log.apply(&Record { id: format!("answer{i:06}"), sender: me.clone(), entry });
    }
    s.thread_to_end = true;
}

/// Whether `key` is `true` in the op's arguments.
fn is_set(json: &str, key: &str) -> bool {
    json.split_once(&format!("\"{key}\"")).is_some_and(|(_, rest)| rest.trim_start_matches([':', ' ']).starts_with("true"))
}

extern "C" fn on_op(mut data: RefAny, mut info: CallbackInfo, name: AzString, args: AzString) -> CustomE2eOpResult {
    let reply = |json: &str| CustomE2eOpResult { handled: true, json: AzString::from(json) };
    let app = data.clone();
    let answer = {
        let Some(mut guard) = data.downcast_mut::<ChatApp>() else {
            return reply(&failure("no app state"));
        };
        let s = &mut *guard;
        match name.as_str() {
            // a reading changes nothing: no rebuild
            STATE => {
                let timings = info.get_frame_timings();
                let state = Snapshot { frame_us: timings.frame_work_us, layout_us: timings.layout_us, filled: ui::list_is_filled(&info), thread_at_end: ui::thread_at_end(&info), ..snapshot_of(s) };
                return reply(&state.to_json());
            }
            LINK => {
                return reply(&match s.current_space().map(|sp| sp.link.clone()).filter(|link| !link.is_empty()) {
                    Some(link) => format!("{{\"success\":true,\"link\":{}}}", quoted(&link)),
                    None => failure("the open conversation has no link"),
                })
            }
            ON_PHONE => {
                azul_appkit::shell::put_on_phone(&mut info, azul::window::DisplayPreset::Pixel8);
                "{\"success\":true}".to_string()
            }
            LOAD_SAMPLE => {
                ui::load_sample(s);
                if is_set(args.as_str(), "empty") {
                    ui::empty_sample(s);
                }
                format!("{{\"success\":true,\"spaces\":{}}}", s.index.spaces.len())
            }
            OPEN => {
                let facts = ui::Facts::of(s);
                let title = text_of(args.as_str(), "title");
                match facts.rows.iter().find(|r| r.title == title).map(|r| r.id.clone()) {
                    Some(id) => {
                        s.mark_read();
                        s.open(&id);
                        s.close_drawer();
                        "{\"success\":true}".to_string()
                    }
                    None => failure("no such conversation"),
                }
            }
            TYPING => match s.current.clone() {
                Some(room) => {
                    s.typing.push((room, text_of(args.as_str(), "from"), u64::MAX));
                    "{\"success\":true}".to_string()
                }
                None => failure("no conversation is open"),
            },
            RECORD => {
                let ms = number_of(args.as_str(), "ms").min(60_000) as u64;
                s.voice.recording = Some(crate::voice_run::sample_recording(ms));
                let made = s.voice.recording.as_ref().map_or(0, crate::voice_run::Recording::length_ms);
                format!("{{\"success\":true,\"ms\":{made}}}")
            }
            FILL if is_set(args.as_str(), "thread") => {
                fill_thread(s, number_of(args.as_str(), "count").min(limits::MAX_LISTED));
                "{\"success\":true}".to_string()
            }
            FILL => match fill(s, number_of(args.as_str(), "count").min(limits::MAX_LISTED), is_set(args.as_str(), "pictures")) {
                Some(listed) => format!("{{\"success\":true,\"listed\":{listed}}}"),
                None => failure("no conversation is open"),
            },
            BACKUP => match text_of(args.as_str(), "stage").as_str() {
                stage @ ("none" | "choose" | "ready") => {
                    s.backup.signed_in = stage != "none";
                    s.backup.has_key = stage == "ready";
                    s.backup.waiting = if stage == "ready" { number_of(args.as_str(), "waiting") } else { 0 };
                    s.backup.last = if stage == "ready" { LastCopy::At { ms: s.now_ms().saturating_sub(12 * 60_000) } } else { LastCopy::NotLooked };
                    s.history = (stage == "ready").then(|| HistoryKey::from_bytes(SAMPLE_HISTORY_KEY));
                    format!("{{\"success\":true,\"stage\":{}}}", quoted(stage))
                }
                other => failure(&format!("no such stage: {other}")),
            },
            INCOMING => match deliver(s, &text_of(args.as_str(), "from"), &text_of(args.as_str(), "text")) {
                Ok(id) => format!("{{\"success\":true,\"id\":{}}}", quoted(&id)),
                Err(why) => failure(&why),
            },
            _ => return CustomE2eOpResult { handled: false, json: AzString::from("") },
        }
    };
    if guard_scroll(&app) {
        ui::scroll_later(&mut info, &app);
    }
    // the window is built again after the op: it has the conversation, the tab or the message only then
    let timer = Timer::create(app, on_rebuild, info.get_system_time_fn())
        .with_delay(azul::time::Duration::System(SystemTimeDiff::from_millis(1)));
    info.add_timer(TimerId::unique(), timer);
    reply(&answer)
}

/// Whether an op left the list to be scrolled (a conversation opened).
fn guard_scroll(app: &RefAny) -> bool {
    let mut app = app.clone();
    app.downcast_ref::<ChatApp>().is_some_and(|s| s.wants_scroll())
}

extern "C" fn on_rebuild(_data: RefAny, _info: TimerCallbackInfo) -> TimerCallbackReturn {
    TimerCallbackReturn::terminate_and_refresh_dom()
}

#[cfg(test)]
#[path = "e2e_ops_test.rs"]
mod e2e_ops_test;
