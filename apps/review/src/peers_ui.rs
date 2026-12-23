//! What the window shows of a review with others: the bars that ask something (who else reviews this project, are the six digits the same, may
//! somebody drive this screen) or say that somebody does, the strip with who is in the session and where, and the settings.
//!
//! The state is `peers::Glue`'s; this builds the DOM from it and answers its keys.

use azul::{
    callbacks::{SegmentedOnChangeCallbackType, TextInputOnFocusLostCallbackType},
    dom::{AccessibilityInfo, AccessibilityRole},
    prelude::*,
    str::String as AzString,
    widgets::{Segmented, SegmentedState, TextInput, TextInputState},
};
use azul_appkit::{
    l10n::{label, labels, t, t_args, Arg},
    ui as kit,
};
use azul_review_link::{
    access::{ScreenId, TrustGroup},
    link::Millis,
    pairing::format_code,
    session::{Answer, Lead, Member, Question, Who},
    session_frame::Hold,
};

use crate::{
    ids,
    peers::{ensure_timer, file_words, go_to, save, who_words, with_peers, Glue, Room, Status},
    AppState,
};

/// The category of the settings page (its place in the list the kit is given at the start).
pub const CATEGORY: usize = 3;

const KEY: &str = "display: flex; flex-direction: row; align-items: center; justify-content: center; height: 26px; padding: 0px 10px; \
                   font-size: 12px; border-radius: 6px; border: 1px solid system:separator; background: transparent; color: system:text; \
                   cursor: pointer; flex-shrink: 0;";
const KEY_PRIMARY: &str = "display: flex; flex-direction: row; align-items: center; justify-content: center; height: 26px; padding: 0px 10px; \
                           font-size: 12px; border-radius: 6px; border: 1px solid system:accent; background: system:accent; \
                           color: system:accent-text; cursor: pointer; flex-shrink: 0;";
const BAR: &str = "display: flex; flex-direction: row; align-items: center; gap: 10px; flex-wrap: wrap; padding: 7px 14px; flex-shrink: 0; \
                   border-left: 4px solid system:accent; border-bottom: 1px solid system:separator; background: system:control-background; \
                   font-size: 13px;";
const STRIP: &str = "display: flex; flex-direction: row; align-items: center; gap: 8px; flex-wrap: wrap; padding: 5px 14px; flex-shrink: 0; \
                     border-bottom: 1px solid system:separator; font-size: 12px;";
const LINE: &str = "display: flex; flex-direction: row; align-items: center; gap: 10px; padding: 8px 0px 0px 0px; font-size: 13px;";
/// How many of the computers nearby the settings list.
const MAX_LISTED: usize = 16;
const CODE: &str = "font-family: monospace; font-size: 20px; font-weight: 700; letter-spacing: 2px;";

/// What a key does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Join(String),
    NotNow(String),
    Answer(String, Answer),
    Claim(bool),
    /// Is the board wanted that somebody offers?
    TakeBoard(bool),
    SendBoard(String),
    StopBoard,
    TakeBack,
    Choose(String),
    GoThere(String),
    Follow(Option<String>),
    ShowThere(String),
    Drive(String),
    Release,
    Leave,
    Forget(String),
}

struct ActTag {
    app: RefAny,
    act: Act,
}

fn who(who: &Who) -> [(&'static str, Arg); 1] {
    [("who", Arg::from(who_words(who)))]
}

/// A key with the words `key`; `whom`: what a reader is told besides (whose screen it is about).
fn button(id: &str, words: &str, primary: bool, whom: Option<&Who>, app: &RefAny, act: Act) -> Dom {
    let words = AzString::from(words);
    let name = whom.map_or_else(|| words.clone(), |w| AzString::from(format!("{}: {}", words.as_str(), who_words(w))));
    Dom::create_node(NodeType::Button)
        .with_css(if primary { KEY_PRIMARY } else { KEY })
        .with_accessibility_name(name)
        .with_callback(EventFilter::Hover(HoverEventFilter::Click), RefAny::new(ActTag { app: app.clone(), act }), on_act)
        .with_id(AzString::from(format!("__azreview_peers-{id}")))
        .with_child(Dom::create_span_with_text(words.as_str()))
}

fn bar(id: &str, words: &str) -> Dom {
    Dom::create_div()
        .with_id(AzString::from(format!("__azreview_peers-bar-{id}")))
        .with_accessibility_info(AccessibilityInfo::named(AzString::from(words), AccessibilityRole::Grouping))
        .with_css(BAR)
        .with_child(Dom::create_span_with_text(words).with_css("font-weight: 600; flex-grow: 1;"))
}

// ==== the bars ====

/// The bars over the pages, and the strip: at most who drives this screen, one question, and who is there.
#[must_use]
pub fn bars(s: &AppState, app: &RefAny) -> Vec<Dom> {
    let Ok(g) = s.peers.try_borrow() else {
        return Vec::new();
    };
    let Some(room) = g.room() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(driver) = room.driver_of(ScreenId::MAIN) {
        out.push(
            bar("driven", &t_args("azreview-peers-driven", &who(&driver)))
                .with_css("background: system:accent; color: system:accent-text;")
                .with_child(button("take-back", &t("azreview-peers-take-back"), false, None, app, Act::TakeBack).with_css("background: system:control-background;")),
        );
    }
    let question = room.questions().into_iter().next();
    if let Some(question) = &question {
        out.push(question_bar(question, room, app));
    } else if let Some(n) = room.offer() {
        // (one at a time: the next one is offered when this one is answered)
        let id = n.who.id.clone();
        out.push(
            bar("nearby", &t_args("azreview-peers-nearby", &who(&n.who)))
                .with_child(button("join", &t("azreview-peers-join"), true, Some(&n.who), app, Act::Join(id.clone())))
                .with_child(button("not-now", &t("azreview-peers-not-now"), false, Some(&n.who), app, Act::NotNow(id))),
        );
    }
    let members = room.members();
    if !members.is_empty() || g.said().is_some() {
        let has_board = s.wb.try_borrow().is_ok_and(|glue| !glue.panel.wb.board.is_empty());
        out.push(strip(&g, room, &members, has_board, app));
    }
    out
}

/// A size in words: megabytes with one place, and nothing smaller than 0.1.
fn size_words(bytes: u32) -> String {
    format!("{:.1} MB", (f64::from(bytes) / 1_000_000.0).max(0.1))
}

fn question_bar(question: &Question, room: &Room, app: &RefAny) -> Dom {
    let digits = |code: u32| Dom::create_span_with_text(format_code(code).as_str()).with_id("__azreview_peers-code").with_css(CODE);
    match question {
        Question::Join { who: w, known: true, .. } => {
            // a person that was here before: the key is the same, there is nothing to compare
            let mine = room.known().iter().any(|r| r.peer == w.id && r.group == TrustGroup::MyDevices);
            let yes = if mine { Answer::Mine } else { Answer::Person };
            bar("ask", &t_args("azreview-peers-asks", &who(w)))
                .with_child(button("yes", &t("azreview-peers-let-in"), true, Some(w), app, Act::Answer(w.id.clone(), yes)))
                .with_child(button("no", &t("azreview-peers-decline"), false, Some(w), app, Act::Answer(w.id.clone(), Answer::No)))
        }
        Question::Join { who: w, code, .. } => bar("code", &t_args("azreview-peers-same-code", &who(w)))
            .with_child(digits(*code))
            .with_child(button("mine", &t("azreview-peers-same-mine"), true, Some(w), app, Act::Answer(w.id.clone(), Answer::Mine)))
            .with_child(button("person", &t("azreview-peers-same-person"), true, Some(w), app, Act::Answer(w.id.clone(), Answer::Person)))
            .with_child(button("no", &t("azreview-peers-decline"), false, Some(w), app, Act::Answer(w.id.clone(), Answer::No))),
        Question::Waiting { who: w, code } => {
            let mut b = bar("waiting", &t_args("azreview-peers-waiting", &who(w)));
            if let Some(code) = code {
                b.add_child(digits(*code));
            }
            b.with_child(button("cancel", &t("azreview-peers-cancel"), false, Some(w), app, Act::Answer(w.id.clone(), Answer::No)))
        }
        Question::Claim { who: w, .. } => bar("claim", &t_args("azreview-peers-claims", &who(w)))
            .with_child(button("claim-yes", &t("azreview-peers-allow"), true, Some(w), app, Act::Claim(true)))
            .with_child(button("claim-no", &t("azreview-peers-decline"), false, Some(w), app, Act::Claim(false))),
        Question::Gift { who: w, name, size } => {
            let args = [("who", Arg::from(who_words(w))), ("name", Arg::from(name.clone())), ("size", Arg::from(size_words(*size)))];
            bar("board", &t_args("azreview-peers-board-offer", &args))
                .with_child(button("board-yes", &t("azreview-peers-board-open"), true, Some(w), app, Act::TakeBoard(true)))
                .with_child(button("board-no", &t("azreview-peers-decline"), false, Some(w), app, Act::TakeBoard(false)))
        }
    }
}

// ==== the strip ====

/// Where a member is, in words: the file's name and its page.
fn place_words(m: &Member) -> String {
    match m.screens.first().filter(|s| !s.file.is_empty()) {
        Some(at) => {
            t_args("azreview-peers-place", &[("file", Arg::from(file_words(&at.file))), ("page", Arg::from(at.page.saturating_add(1)))])
        }
        None => t("azreview-peers-no-place"),
    }
}

/// Who is in the session and where, and the keys for the one that is chosen.
fn strip(g: &Glue, room: &Room, members: &[Member], has_board: bool, app: &RefAny) -> Dom {
    let mut strip = Dom::create_div()
        .with_id(ids::PEERS_STRIP)
        .with_accessibility_info(AccessibilityInfo::named(label("azreview-category-session"), AccessibilityRole::Grouping))
        .with_css(STRIP);
    let chosen = g.chosen();
    for (i, m) in members.iter().enumerate() {
        let on = chosen.as_ref() == Some(&m.who.id);
        let words = format!("{} \u{00b7} {}", if m.who.user.is_empty() { who_words(&m.who) } else { m.who.user.clone() }, place_words(m));
        strip.add_child(
            button(&format!("member-{i}"), &words, false, Some(&m.who), app, Act::Choose(m.who.id.clone()))
                .with_css(if on { "border: 1px solid system:accent; font-weight: 600;" } else { "border: 1px solid transparent;" }),
        );
    }
    if let Some(m) = members.iter().find(|m| Some(&m.who.id) == chosen.as_ref()) {
        for key in member_keys(room, m, app) {
            strip.add_child(key);
        }
        if has_board && room.giving().is_none() {
            strip.add_child(button("send-board", &t("azreview-peers-board-send"), false, Some(&m.who), app, Act::SendBoard(m.who.id.clone())));
        }
    }
    // a board that is under way
    let way = |id: &str, words: String| Dom::create_span_with_text(words.as_str()).with_id(AzString::from(format!("__azreview_peers-{id}")));
    if let Some((_, percent)) = room.giving() {
        let words = percent.map_or_else(|| t("azreview-peers-board-offered"), |p| t_args("azreview-peers-board-going", &[("percent", Arg::from(u32::from(p)))]));
        strip.add_child(way("board-going", words));
        strip.add_child(button("board-stop", &t("azreview-peers-cancel"), false, None, app, Act::StopBoard));
    }
    if let Some((_, percent)) = room.getting() {
        strip.add_child(way("board-coming", t_args("azreview-peers-board-coming", &[("percent", Arg::from(u32::from(percent)))])));
    }
    if let Some(said) = g.said() {
        strip.add_child(Dom::create_span_with_text(said).with_id(ids::PEERS_SAID).with_css("color: system:secondary-text;"));
    }
    if !members.is_empty() {
        strip.add_child(Dom::create_div().with_css("flex-grow: 1;"));
        strip.add_child(button("leave", &t("azreview-peers-leave"), false, None, app, Act::Leave));
    }
    strip
}

/// What can be done with the member `m` now.
fn member_keys(room: &Room, m: &Member, app: &RefAny) -> Vec<Dom> {
    let id = m.who.id.clone();
    let key = |name: &str, text: &str, act: Act| button(name, &t(text), false, Some(&m.who), app, act);
    match room.lead() {
        Lead::Held { id: led, .. } if *led == id => {
            return vec![
                Dom::create_span_with_text(t_args("azreview-peers-you-drive", &who(&m.who)).as_str()).with_css("color: system:accent; font-weight: 600;"),
                key("release", "azreview-peers-release", Act::Release),
            ];
        }
        Lead::Asked { id: led, .. } if *led == id => {
            return vec![
                Dom::create_span_with_text(t_args("azreview-peers-waiting", &who(&m.who)).as_str()).with_css("color: system:secondary-text;"),
                key("release", "azreview-peers-cancel", Act::Release),
            ];
        }
        _ => {}
    }
    let mut keys = Vec::new();
    if room.following().is_some_and(|(f, _)| f == id) {
        keys.push(key("unfollow", "azreview-peers-unfollow", Act::Follow(None)));
    } else if m.screens.iter().any(|s| !s.file.is_empty()) {
        keys.push(key("go", "azreview-peers-go", Act::GoThere(id.clone())));
        keys.push(key("follow", "azreview-peers-follow", Act::Follow(Some(id.clone()))));
    }
    let free = m.screens.first().is_some_and(|s| s.hold != Hold::Another);
    if free {
        if m.lets_us {
            keys.push(key("show", "azreview-peers-show", Act::ShowThere(id.clone())));
        }
        keys.push(key("drive", "azreview-peers-drive", Act::Drive(id)));
    }
    keys
}

// ==== the keys ====

/// What the window does besides after a key.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct After {
    /// It goes to this file and page.
    pub go: Option<(String, u32)>,
    /// What is kept changed.
    pub save: bool,
}

/// Plays a key on the session at `now`.
pub fn play(g: &mut Glue, now: Millis, act: &Act) -> After {
    let mut after = After::default();
    match act {
        Act::Choose(id) => g.choose(id),
        Act::Forget(id) => {
            g.forget(id);
            after.save = true;
        }
        act => g.with_room(|room, _| match act {
            Act::Join(id) => room.join(now, id),
            Act::NotNow(id) => room.not_now(id),
            Act::Answer(id, answer) => room.answer(now, id, *answer),
            Act::Claim(yes) => room.answer_claim(now, *yes),
            Act::TakeBoard(yes) => room.answer_gift(now, *yes),
            Act::StopBoard => room.stop_giving(now),
            Act::TakeBack => room.take_back(now, ScreenId::MAIN),
            Act::GoThere(id) => {
                after.go = room.members().iter().find(|m| m.who.id == *id).and_then(|m| m.screens.first()).filter(|s| !s.file.is_empty()).map(|s| (s.file.clone(), s.page));
            }
            Act::Follow(whom) => room.follow(whom.as_deref().map(|id| (id, ScreenId::MAIN))),
            Act::ShowThere(id) => {
                let _sent = room.show_there(now, id, ScreenId::MAIN);
            }
            Act::Drive(id) => room.claim(now, id, ScreenId::MAIN),
            Act::Release => room.release(now),
            Act::Leave => room.leave(now),
            // (the window does this one: the board has to be written first)
            Act::SendBoard(_) | Act::Choose(_) | Act::Forget(_) => {}
        }),
    }
    if matches!(act, Act::TakeBack | Act::Leave | Act::Follow(_) | Act::GoThere(_)) {
        g.own_way();
    }
    after
}

extern "C" fn on_act(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((app, act)) = data.downcast_ref::<ActTag>().map(|tag| (tag.app.clone(), tag.act.clone())) else {
        return Update::DoNothing;
    };
    if let Act::SendBoard(id) = &act {
        crate::peers::send_board(&app, &mut info, id);
        return Update::DoNothing;
    }
    let after = with_peers(&app, |g, _| {
        let now = g.now();
        play(g, now, &act)
    })
    .unwrap_or_default();
    if after.save {
        save(&app, &mut info);
    }
    if let Some((file, page)) = after.go {
        go_to(&app, &mut info, &file, page);
    }
    Update::RefreshDom
}

// ==== the settings ====

/// The labels of the switch, in the order of its values.
static SWITCH_LABELS: [&str; 2] = ["azreview-companion-off", "azreview-companion-on"];

fn status_text(status: &Status) -> String {
    match status {
        Status::Off => String::new(),
        Status::Starting => t("azreview-peers-status-starting"),
        Status::On(0) => t("azreview-peers-status-alone"),
        Status::On(n) => t_args("azreview-peers-status-on", &[("count", Arg::from(*n))]),
        Status::Failed(why) => t_args("azreview-peers-status-failed", &[("why", Arg::from(why.clone()))]),
    }
}

/// Settings > Review together: whether others may join, the name of this computer, and who was joined.
#[must_use]
pub fn settings_section(s: &AppState, app: &RefAny) -> kit::AppSection {
    let mut content = Dom::create_div().with_css("display: flex; flex-direction: column;");
    if let Ok(g) = s.peers.try_borrow() {
        content = content
            .with_child(kit::row(
                "azreview-peers-when",
                Segmented::create(labels(&SWITCH_LABELS))
                    .with_selected_index(usize::from(g.stored.enabled))
                    .with_on_change(app.clone(), on_switch as SegmentedOnChangeCallbackType)
                    .dom()
                    .with_id(ids::SETTING_PEERS),
            ))
            .with_child(kit::row(
                "azreview-peers-name",
                TextInput::create()
                    .with_text(AzString::from(g.stored.name.as_str()))
                    .with_placeholder(AzString::from(g.system_name()))
                    .with_accessibility_name(label("azreview-peers-name"))
                    .with_on_focus_lost(app.clone(), on_name as TextInputOnFocusLostCallbackType)
                    .dom()
                    .with_id(ids::PEERS_NAME)
                    .with_css("width: 220px; flex-grow: 0;"),
            ));
        if g.status() != Status::Off {
            content.add_child(
                Dom::create_span_with_text(status_text(&g.status()).as_str())
                    .with_id(ids::PEERS_STATUS)
                    .with_css("padding: 8px 0px 0px 0px; font-size: 11px; color: system:secondary-text;"),
            );
        }
        content.add_child(kit::note("azreview-peers-note"));
        // who is there now, for the one who said "Not now" or has seen no bar
        for (i, n) in g.room().map(Room::neighbours).unwrap_or_default().iter().take(MAX_LISTED).enumerate() {
            content.add_child(
                Dom::create_div()
                    .with_css(LINE)
                    .with_child(Dom::create_span_with_text(who_words(&n.who).as_str()).with_css("flex-grow: 1;"))
                    .with_child(button(&format!("join-{i}"), &t("azreview-peers-join"), false, Some(&n.who), app, Act::Join(n.who.id.clone()))),
            );
        }
        for (i, known) in g.stored.known.iter().enumerate() {
            let kind = t(if known.group == TrustGroup::MyDevices { "azreview-peers-mine" } else { "azreview-peers-person" });
            let name = if known.name.is_empty() { t("azreview-peers-somebody") } else { known.name.clone() };
            let whom = Who { id: known.peer.clone(), computer: name.clone(), user: String::new() };
            content.add_child(
                Dom::create_div()
                    .with_css(LINE)
                    .with_child(Dom::create_span_with_text(name.as_str()).with_css("flex-grow: 1;"))
                    .with_child(Dom::create_span_with_text(kind.as_str()).with_css("color: system:secondary-text;"))
                    .with_child(button(&format!("forget-{i}"), &t("azreview-peers-forget"), false, Some(&whom), app, Act::Forget(known.peer.clone()))),
            );
        }
    }
    kit::AppSection { category: CATEGORY, title: t("azreview-category-session"), content }
}

/// On: the endpoint is bound at the next look; off: everybody is told and nobody finds this computer.
extern "C" fn on_switch(data: RefAny, mut info: CallbackInfo, state: SegmentedState) -> Update {
    let on = state.selected_index == 1;
    if !with_peers(&data, |g, _| g.set_enabled(on)).unwrap_or(false) {
        return Update::DoNothing;
    }
    if on {
        ensure_timer(&data, &mut info, 16);
    }
    save(&data, &mut info);
    Update::RefreshDom
}

extern "C" fn on_name(data: RefAny, mut info: CallbackInfo, state: TextInputState) -> Update {
    if !with_peers(&data, |g, _| g.set_name(state.get_text().as_str())).unwrap_or(false) {
        return Update::DoNothing;
    }
    save(&data, &mut info);
    Update::RefreshDom
}

#[cfg(test)]
#[path = "peers_ui_test.rs"]
mod peers_ui_test;
