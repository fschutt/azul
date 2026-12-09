//! The debug server's ops of AzChat: a phone has no command line (`--sample`), a scenario file cannot tell the app that someone wrote
//! to it and cannot read what the window holds besides the words on it. They exist only where the debug server does: a shipped build
//! has no server to call them.
//!
//! - `azchat_load_sample`: fills the app with the sample (the people, the conversations, their messages at a fixed time), as
//!   `--sample` does; `#general` is open;
//! - `azchat_open` (`index`: the place in the sidebar, requests first, 0 the first): opens that conversation, as a tap on its row;
//! - `azchat_show_tab` (`index`: 0 File, 1 Home, 2 View): shows that ribbon tab, as a tap on its header does (a phone's headers are
//!   icons: a scenario has no text to tap them by);
//! - `azchat_incoming` (`from`: the device id of a person of the sample, `text`): a message of that person arrives in the open
//!   conversation, as a peer's record does;
//! - `azchat_link`: the invite link of the open conversation (a proof run hands it to the second device);
//! - `azchat_state`: what the window holds, as JSON (`snapshot.rs`).

use azul::{error::CustomE2eOpResult, json::Json, prelude::*, str::String as AzString, time::SystemTimeDiff, widgets::SidebarState};
use azul_chat_core::{backup::HistoryKey, log::Log, record::Record, space::{SpaceKind, SpaceState}};
use azul_room_core::entry::Entry;

use crate::{
    snapshot::{quoted, Snapshot},
    ui::{self, ChatApp, Reading},
    ui_ribbon,
};

/// The op that loads the sample.
pub const LOAD_SAMPLE: &str = "azchat_load_sample";
/// The op that opens a conversation.
pub const OPEN: &str = "azchat_open";
/// The op that shows a ribbon tab.
pub const SHOW_TAB: &str = "azchat_show_tab";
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
static OPS: [Op; 7] = [
    Op {
        name: LOAD_SAMPLE,
        summary: "fill the app with the sample conversations",
        description: "Loads the people, the conversations and the messages of the sample at a fixed time, as --sample does. The \
                      channel general is open.",
        args: "[]",
    },
    Op {
        name: OPEN,
        summary: "open a conversation of the sidebar",
        description: "index: the place of the conversation in the sidebar, requests first (0 is the first). The conversation \
                      opens as a tap on its row opens it.",
        args: r#"[{"name":"index","type":"number"}]"#,
    },
    Op {
        name: SHOW_TAB,
        summary: "show a tab of the ribbon (0 File, 1 Home, 2 View)",
        description: "index: the tab, as a tap on its header shows it. A phone's headers are icons with no text a scenario can \
                      tap them by.",
        args: r#"[{"name":"index","type":"number"}]"#,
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
        summary: "what the window holds: the conversation, the list, the thread, the composer, the sidebar",
        description: "Answers one JSON object: spaces, current, kind, listed, unread, reading (conversation, new, join, members, \
                      report or storage), thread, thread_answers, chosen, editing, draft, query, sidebar, tab, notice, \
                      settings, backup_waiting, backup, live, peers, phone. A scenario reads one with assert_response and a path such as \
                      result.reading.",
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

/// The place in the list the op's arguments ask for (none: 0).
fn index_of(args: &str) -> usize {
    number_of(args, "index")
}

/// The text argument `key` (none: empty).
fn text_of(args: &str, key: &str) -> String {
    argument(args, key)
        .and_then(|value| value.as_string().into_option())
        .map(|text| text.as_str().to_string())
        .unwrap_or_default()
}

/// How the state op says the sidebar stands.
const fn sidebar_word(state: SidebarState) -> &'static str {
    match state {
        SidebarState::Expanded => "expanded",
        SidebarState::Rail => "rail",
        SidebarState::Handle => "handle",
    }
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
        current: space.map(|sp| sp.shown_title(&s.me)).unwrap_or_default(),
        kind: match space {
            None => "",
            Some(sp) if sp.state == SpaceState::Request => "request",
            Some(sp) => match sp.kind {
                SpaceKind::Channel => "channel",
                SpaceKind::Direct => "direct",
                SpaceKind::Group => "group",
            },
        },
        listed: log.map_or(0, |l| l.top_level(s.visible).len()),
        unread: facts.unread,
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
        chosen: text_of_message(&s.chosen),
        editing: s.editing.is_some(),
        draft: s.draft.clone(),
        query: s.query.clone(),
        sidebar: sidebar_word(s.sidebar),
        tab: s.ribbon_tab,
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
    s.logs.entry(room.clone()).or_insert_with(Log::new).apply(&record);
    if let Some(sp) = s.index.find_mut(&room) {
        sp.active = sp.active.max(record.entry.ts);
    }
    Ok(id)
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
            STATE => return reply(&snapshot_of(s).to_json()),
            LINK => {
                return reply(&match s.current_space().map(|sp| sp.link.clone()).filter(|link| !link.is_empty()) {
                    Some(link) => format!("{{\"success\":true,\"link\":{}}}", quoted(&link)),
                    None => failure("the open conversation has no link"),
                })
            }
            LOAD_SAMPLE => {
                ui::load_sample(s);
                format!("{{\"success\":true,\"spaces\":{}}}", s.index.spaces.len())
            }
            OPEN => {
                let facts = ui::Facts::of(s);
                let ids: Vec<String> = facts.requests.iter().chain(facts.channels.iter()).chain(facts.direct.iter()).map(|r| r.id.clone()).collect();
                match ids.get(index_of(args.as_str())) {
                    Some(id) => {
                        s.mark_read();
                        s.open(id);
                        s.close_drawer();
                        "{\"success\":true}".to_string()
                    }
                    None => failure("no such conversation"),
                }
            }
            SHOW_TAB => {
                s.ribbon_tab = index_of(args.as_str()).min(ui_ribbon::TAB_COUNT - 1);
                format!("{{\"success\":true,\"tab\":{}}}", s.ribbon_tab)
            }
            BACKUP => match text_of(args.as_str(), "stage").as_str() {
                stage @ ("none" | "choose" | "ready") => {
                    s.backup.signed_in = stage != "none";
                    s.backup.has_key = stage == "ready";
                    s.backup.waiting = if stage == "ready" { number_of(args.as_str(), "waiting") } else { 0 };
                    s.backup.last_ms = if stage == "ready" { s.now_ms().saturating_sub(12 * 60_000) } else { 0 };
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
    app.downcast_ref::<ChatApp>().is_some_and(|s| s.scroll.is_some())
}

extern "C" fn on_rebuild(_data: RefAny, _info: TimerCallbackInfo) -> TimerCallbackReturn {
    TimerCallbackReturn::terminate_and_refresh_dom()
}

#[cfg(test)]
#[path = "e2e_ops_test.rs"]
mod e2e_ops_test;
