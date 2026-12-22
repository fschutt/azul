//! The column beside the teams. For a team: its name with a menu, its text channels with the threads of the open one nested under it, its
//! voice channels with the people in them. For no team: the requests, the direct messages, and the channels that are of no team. Under
//! both the person's own strip.

use azul::{dom::AccessibilityRole, prelude::*, str::String as AzString};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces::{clickable_as, text},
};
use azul_chat_core::space::{SpaceKind, Team};

use crate::{
    actions::{self, Action, MsgAction},
    ids,
    look::{count, div, face, face_with_dot, icon, icon_button, words},
    nav::{SpaceRow, MAX_ROWS, MAX_THREADS},
    over::MenuOf,
    ui::{ChatApp, Facts, NewKind, Reading},
};

pub(crate) fn column(s: &ChatApp, app: &RefAny, facts: &Facts) -> Dom {
    let parts = match s.current_team() {
        Some(team) => {
            let head = div("c-teamhead", vec![words("c-grow c-cut", team.name.as_str()), icon("expand_more")]).with_id(ids::TEAM_MENU);
            let head = clickable_as(head, &team.name, AccessibilityRole::PushButton, actions::action_ref(app, Action::Menu(MenuOf::Team)), actions::on_action);
            vec![head, channels(s, app, facts, team)]
        }
        None => vec![
            div(
                "c-teamhead still",
                vec![
                    words("c-grow c-cut", t("azchat-section-direct")),
                    icon_button(app, "add", "azchat-new-message", "", ids::COLUMN_ADD, Action::New(NewKind::Message)),
                ],
            ),
            talks(s, app, facts),
        ],
    };
    div("c-column", parts).with_id(ids::COLUMN)
}

/// The heading of a section: a click folds it; a plus where something can be added.
fn section(s: &ChatApp, app: &RefAny, name: &'static str, key: &str, add: Option<Dom>) -> Dom {
    let chevron = if s.folded.contains(name) { "chevron_right" } else { "expand_more" };
    let title = clickable_as(
        div("c-sectname", vec![icon(chevron), text(t(key))]).with_id(ids::section(name)),
        key,
        AccessibilityRole::PushButton,
        actions::action_ref(app, Action::Fold(name)),
        actions::on_action,
    );
    let mut parts = vec![title];
    parts.extend(add);
    div("c-sect", parts)
}

fn channels(s: &ChatApp, app: &RefAny, facts: &Facts, team: &Team) -> Dom {
    let plus = |key: &str, id: &'static str, kind: NewKind| {
        Some(icon_button(app, "add", key, "small", AzString::from(format!("{}add-{id}", ids::PREFIX)), Action::New(kind)))
    };
    let mut out = vec![section(s, app, "text", "azchat-text-channels", plus("azchat-new-channel", "text", NewKind::Channel))];
    let folded = s.folded.contains("text");
    for (i, row) in facts.column(Some(&team.id)).take(MAX_ROWS).enumerate() {
        // a folded section still shows the open channel and the ones with something new
        if folded && s.current.as_ref() != Some(&row.id) && !row.is_new() {
            continue;
        }
        out.push(channel(s, app, row, i));
        if s.current.as_ref() == Some(&row.id) {
            threads(s, app, &mut out);
        }
    }
    out.push(section(s, app, "voice", "azchat-voice-channels", plus("azchat-new-voice", "voice", NewKind::Voice)));
    for (i, v) in team.voice.iter().enumerate() {
        let here = s.in_voice.get(&v.id).map(Vec::as_slice).unwrap_or_default();
        if s.folded.contains("voice") && here.is_empty() {
            continue;
        }
        let mut parts = vec![icon("volume_up"), words("c-grow c-cut", v.name.as_str())];
        if !here.is_empty() {
            parts.push(words("c-time", here.len().to_string()));
        }
        let row = div(if here.is_empty() { "c-row" } else { "c-row new" }, parts).with_id(ids::voice_row(i));
        out.push(with_menu(
            clickable_as(row, &v.name, AccessibilityRole::PushButton, actions::action_ref(app, Action::JoinVoice(v.id.clone())), actions::on_action),
            app,
            MenuOf::Voice(v.id.clone()),
        ));
        out.extend(here.iter().map(|device| person_inside(s, team, device)));
    }
    div("c-chans", out)
}

/// A person in a voice channel.
fn person_inside(s: &ChatApp, team: &Team, device: &str) -> Dom {
    let known = s.index.find(&team.id).and_then(|sp| sp.people.iter().find(|p| p.device == device)).map(|p| p.name.clone());
    let name = if device == s.me { s.name.clone() } else { known.unwrap_or_default() };
    let name = if name.is_empty() { t("azchat-someone") } else { name };
    div("c-inside", vec![div("c-facebox", vec![face(s.pictures.face(device), &name, device, 22)]), words("c-grow c-cut", name.as_str())])
}

/// `dom` with the menu `of` on the other mouse button (a long press on a phone).
fn with_menu(dom: Dom, app: &RefAny, of: MenuOf) -> Dom {
    let data = actions::action_ref(app, Action::Menu(of));
    dom.with_callback(EventFilter::Hover(HoverEventFilter::RightMouseUp), data.clone(), actions::on_action)
        .with_callback(EventFilter::Hover(HoverEventFilter::LongPress), data, actions::on_action)
}

/// What a row adds to its class: open, something new, muted.
fn state(s: &ChatApp, row: &SpaceRow) -> &'static str {
    if s.current.as_ref() == Some(&row.id) && !matches!(s.reading, Reading::Storage) {
        " on"
    } else if row.is_new() {
        " new"
    } else if row.muted {
        " quiet"
    } else {
        ""
    }
}

fn row(s: &ChatApp, app: &RefAny, row: &SpaceRow, class: &str, mut parts: Vec<Dom>, i: usize) -> Dom {
    let state = state(s, row);
    if state == " new" {
        parts.push(div("c-mark", Vec::new()));
    }
    parts.push(words("c-grow c-cut", row.title.as_str()));
    if row.pinned {
        parts.push(icon("push_pin").with_css("font-size: 14px;"));
    }
    parts.extend(count(row.count()));
    let spoken = if row.unread > 0 {
        format!("{}, {}", row.title, t_args("azchat-status-unread", &[("count", Arg::from(row.unread))]))
    } else {
        row.title.clone()
    };
    let dom = div(&format!("{class}{state}"), parts).with_id(ids::row(i));
    let dom = clickable_as(dom, &spoken, AccessibilityRole::Link, actions::action_ref(app, Action::Open(row.id.clone())), actions::on_action);
    with_menu(dom, app, MenuOf::Row(row.id.clone()))
}

fn channel(s: &ChatApp, app: &RefAny, r: &SpaceRow, i: usize) -> Dom {
    row(s, app, r, "c-row", vec![icon("tag")], i)
}

/// The threads of the open channel, the one answered last first.
fn threads(s: &ChatApp, app: &RefAny, out: &mut Vec<Dom>) {
    let Some(log) = s.current_log() else { return };
    for (i, root) in log.threads(MAX_THREADS).into_iter().enumerate() {
        let title = if root.text.is_empty() { t("azchat-thread-title") } else { root.text.replace('\n', " ") };
        let on = s.thread.as_deref() == Some(root.id.as_str());
        let dom = div(
            if on { "c-sub on" } else { "c-sub" },
            vec![div(if i == 0 { "c-elbow" } else { "c-elbow more" }, Vec::new()), words("c-grow c-cut", title.as_str())],
        )
        .with_id(ids::thread_nested(i));
        out.push(clickable_as(dom, &title, AccessibilityRole::Link, actions::msg_ref(app, &root.id, MsgAction::Thread), actions::on_message_action));
    }
}

fn talks(s: &ChatApp, app: &RefAny, facts: &Facts) -> Dom {
    let jump = clickable_as(
        words("c-jump", t("azchat-jump")).with_id(ids::COLUMN_JUMP),
        "azchat-jump",
        AccessibilityRole::PushButton,
        actions::action_ref(app, Action::Jump),
        actions::on_action,
    );
    let mut out = vec![jump];
    let rows: Vec<(usize, &SpaceRow)> = facts.column(None).take(MAX_ROWS).enumerate().collect();
    let groups: [(&'static str, &str, fn(&SpaceRow) -> bool); 3] = [
        ("requests", "azchat-section-requests", |r| r.request),
        ("channels", "azchat-section-channels", |r| !r.request && r.kind == SpaceKind::Channel),
        ("direct", "azchat-section-direct", |r| !r.request && r.kind != SpaceKind::Channel),
    ];
    for (name, key, belongs) in groups {
        let here: Vec<&(usize, &SpaceRow)> = rows.iter().filter(|(_, r)| belongs(r)).collect();
        if here.is_empty() {
            continue;
        }
        out.push(section(s, app, name, key, None));
        if s.folded.contains(name) {
            continue;
        }
        for (i, r) in here {
            out.push(if r.kind == SpaceKind::Channel { channel(s, app, r, *i) } else { talk(s, app, r, *i) });
        }
    }
    div("c-chans", out)
}

/// A direct message or a group: the face of the other person, the first of several.
fn talk(s: &ChatApp, app: &RefAny, r: &SpaceRow, i: usize) -> Dom {
    let others: Vec<&str> = s
        .index
        .find(&r.id)
        .map(|sp| sp.people.iter().filter(|p| p.device != s.me).map(|p| p.device.as_str()).collect())
        .unwrap_or_default();
    let device = others.first().copied().unwrap_or(r.id.as_str());
    let picture = face(s.pictures.face(device), &r.title, device, 30);
    let here = others.iter().any(|d| s.is_here(d));
    row(s, app, r, "c-row talk", vec![face_with_dot(picture, here, false)], i)
}

/// The person's own strip: their picture, name and state, the microphone and the sound of calls, the settings.
pub(crate) fn me(s: &ChatApp, app: &RefAny) -> Dom {
    let name = if s.name.is_empty() { t("azchat-you") } else { s.name.clone() };
    let linked = s.net.enabled() || s.fixed_now.is_some();
    let state = t(if linked { "azchat-online" } else { "azchat-status-local" });
    let who = div(
        "c-mewho",
        vec![
            face_with_dot(face(s.pictures.face(&s.me), &name, &s.me, 32), linked, true),
            div("c-grow", vec![words("c-mename c-cut", name.as_str()), words("c-mestate c-cut", state)]),
        ],
    )
    .with_id(ids::ME_MENU);
    div(
        "c-me",
        vec![
            clickable_as(who, &name, AccessibilityRole::PushButton, actions::action_ref(app, Action::Menu(MenuOf::Me)), actions::on_action),
            if s.mic_on {
                icon_button(app, "mic", "azchat-mic-off", "", ids::ME_MIC, Action::ToggleMic)
            } else {
                icon_button(app, "mic_off", "azchat-mic-on", "red", ids::ME_MIC, Action::ToggleMic)
            },
            if s.sound_on {
                icon_button(app, "headphones", "azchat-sound-off", "", ids::ME_SOUND, Action::ToggleSound)
            } else {
                icon_button(app, "headset_off", "azchat-sound-on", "red", ids::ME_SOUND, Action::ToggleSound)
            },
            icon_button(app, "settings", "azchat-settings", "", ids::ME_SETTINGS, Action::Settings),
        ],
    )
    .with_id(ids::ME)
}
