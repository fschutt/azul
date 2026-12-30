//! The panels at the side of a call: the chat, the people, the tools, the statistics. They are dark in every theme and mode, as the
//! stage beside them is, and speak in its typeface.

use azul::{
    prelude::*,
    str::String as AzString,
};
use azul_appkit::l10n::{label, t, t_args, Arg};

use crate::{
    call_layout::Rect,
    call_ui::{self, About},
    ids,
    ui::{self, Actions, CallView, PanelView, PersonView},
    ui_parts::{self as parts, face, glyph, icon_button, small_pill, AMBER, AMBER_INK, INK, QUIET, STAGE_GROUND},
};

/// A column that scrolls.
const SCROLL: &str = "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; overflow-y: auto; padding: 4px 16px 16px 16px; \
                      scrollbar-color: #5c6167 #1f2226; -azul-scrollbar-button: #1f2226;";

/// The panel that is open, in its box: a card beside the tiles, a sheet (`sheet`) over a small window.
#[must_use]
pub(crate) fn panel(view: &CallView, data: &RefAny, actions: &Actions, r: Rect, sheet: bool) -> Dom {
    let (title, content) = match view.panel {
        PanelView::People => (t_args("azmeet-people-title", &[("count", Arg::from(view.people.len()))]), people(view, data, actions)),
        PanelView::Tools => (t("azmeet-tools"), tools(view, data, actions)),
        PanelView::Statistics => (t("azmeet-tab-statistics"), ui::statistics(&STAGE_GROUND, view)),
        PanelView::Chat | PanelView::Closed => (t("azmeet-tab-chat"), ui::chat(&STAGE_GROUND, view, data, actions)),
    };
    let (radius, motion) = if sheet { ("20px 20px 0px 0px", "azmove-sheet") } else { ("18px", "azmove-side") };
    Dom::create_div()
        .with_id(ids::PANEL)
        .with_css(
            format!(
                "{} display: flex; flex-direction: column; overflow: hidden; border-radius: {radius}; background: {}; color: {INK}; \
                 -azul-animation-in: {motion} 200ms ease-out;",
                parts::at(r),
                parts::PANEL
            )
            .as_str(),
        )
        .with_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; align-items: center; flex-shrink: 0; height: 60px; padding: 0px 8px 0px 18px;")
                .with_child(ui::text(&title, "font-size: 1.125rem; flex-grow: 1; min-width: 0px; white-space: nowrap;"))
                .with_child(icon_button(&STAGE_GROUND, INK, ids::PANEL_SHUT, "close", &t("azmeet-close"), data, call_ui::on_shut_panel)),
        )
        .with_child(content)
}

/// Everyone in the call, the hands first: who they are, what they do, the pin; the safety codes when asked for, in a direct call the
/// safety words with each of them; the devices that ask to join.
fn people(view: &CallView, data: &RefAny, actions: &Actions) -> Dom {
    let mut list = Dom::create_div().with_css(SCROLL).with_id(ids::PEOPLE);
    if !view.knocks.is_empty() {
        list.add_child(ui::knocks_dom(&STAGE_GROUND, &view.knocks, data, actions));
    }
    let (up, down): (Vec<&PersonView>, Vec<&PersonView>) = view.people.iter().partition(|p| p.hand);
    for person in up.into_iter().chain(down) {
        list.add_child(person_row(view, person, data));
    }
    let direct = view.people.iter().any(|person| person.words.is_some());
    let codes = t(match (direct, view.call.codes) {
        (true, true) => "azmeet-words-hide",
        (true, false) => "azmeet-words-show",
        (false, true) => "azmeet-codes-hide",
        (false, false) => "azmeet-codes-show",
    });
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px;")
        .with_child(list)
        .with_child(
            Dom::create_div()
                .with_css(
                    format!("display: flex; flex-direction: row; flex-shrink: 0; padding: 10px 16px; border-top: 1px solid {};", STAGE_GROUND.line)
                        .as_str(),
                )
                .with_child(small_pill(&STAGE_GROUND, ids::CODES, &codes, false, data, call_ui::on_codes)),
        )
}

/// A person of the call.
fn person_row(view: &CallView, person: &PersonView, data: &RefAny) -> Dom {
    let mut column = Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-width: 0px;")
        .with_child(ui::text(&ui::shown_name(&person.name, person.me), "font-size: 0.9375rem;"));
    if !person.me && person.presence != Some(crate::nav::Presence::Here) {
        // (it can have the name of a relay in it, one long word)
        column.add_child(ui::text(&person.status, &format!("{} overflow-wrap: anywhere;", STAGE_GROUND.note())));
    }
    let code = person.code.as_ref().filter(|_| view.call.codes);
    if let Some(code) = code {
        column.add_child(crate::code_blocks::labelled(&STAGE_GROUND, code));
    }
    let room = if code.is_some() { "padding: 8px 0px;" } else { "" };
    let mut row = Dom::create_div()
        .with_css(format!("display: flex; flex-direction: row; align-items: center; gap: 12px; min-height: 52px; flex-shrink: 0; {room}").as_str())
        .with_child(face(&person.name, 36.0))
        .with_child(column);
    let sign = |icon: &str, name: &str, css: &str| {
        parts::with_tip(glyph(icon, 20, css).with_accessibility_name(label(name)), &t(name), false)
    };
    if person.verified {
        row.add_child(sign("verified_user", "azmeet-badge-verified", &format!("color: {};", STAGE_GROUND.accent)));
    }
    if person.hand {
        row.add_child(sign(
            "back_hand",
            "azmeet-hand-up",
            &format!("background: {AMBER}; color: {AMBER_INK}; padding: 4px; border-radius: 14px;"),
        ));
    }
    if person.deafened {
        row.add_child(sign("volume_off", "azmeet-badge-deafened", &format!("color: {QUIET};")));
    }
    if person.muted {
        row.add_child(sign("mic_off", "azmeet-tile-muted", &format!("color: {QUIET};")));
    } else if person.speaking {
        row.add_child(sign("graphic_eq", "azmeet-badge-speaking", &format!("color: {};", STAGE_GROUND.accent)));
    }
    if !person.me {
        let name = t_args("azmeet-report", &[("name", Arg::from(ui::person_name(&person.name)))]);
        let who = call_ui::Reported { name: person.name.clone(), code: person.code.clone().unwrap_or_default() };
        let about = RefAny::new(About { app: data.clone(), what: who });
        let id = AzString::from(format!("{}{}", ids::REPORT_PREFIX, ui::id_of(&person.name)).as_str());
        row.add_child(icon_button(&STAGE_GROUND, QUIET, id, "flag", &name, &about, call_ui::on_report));
    }
    if let Some(key) = person.key.filter(|_| !person.me) {
        let pinned = view.call.pinned == Some(key);
        let name = t_args(if pinned { "azmeet-unpin" } else { "azmeet-pin" }, &[("name", Arg::from(ui::person_name(&person.name)))]);
        let about = RefAny::new(About { app: data.clone(), what: call_ui::camera_of(key) });
        let id = AzString::from(format!("{}{}", ids::PIN_PREFIX, ui::id_of(&person.name)).as_str());
        let ink = if pinned { STAGE_GROUND.accent } else { QUIET };
        row.add_child(icon_button(&STAGE_GROUND, ink, id, "push_pin", &name, &about, call_ui::on_pin));
    }
    let Some(words) = person.words.as_ref().filter(|_| view.call.codes) else {
        return row;
    };
    // (four words side by side need the whole width of the panel)
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-shrink: 0; padding-bottom: 10px;")
        .with_child(row)
        .with_child(crate::code_blocks::labelled_words(&STAGE_GROUND, words))
}

/// A tool of the call: its name, what it does and its button.
fn tool(icon: &str, name: &str, detail: &str, action: Option<Dom>) -> Dom {
    let mut row = Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; gap: 14px; padding: 12px 0px; flex-shrink: 0;")
        .with_child(glyph(icon, 24, &format!("color: {};", STAGE_GROUND.accent)));
    let mut words = Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-width: 0px;")
        .with_child(ui::text(name, "font-size: 0.9375rem;"));
    if !detail.is_empty() {
        words.add_child(ui::text(detail, &format!("{} overflow-wrap: anywhere;", STAGE_GROUND.note())));
    }
    row.add_child(words);
    if let Some(action) = action {
        row.add_child(action);
    }
    row
}

/// The transcript, the notes, the sound check, the statistics.
fn tools(view: &CallView, data: &RefAny, actions: &Actions) -> Dom {
    let tr = &view.transcribe;
    let words = t(if tr.on { "azmeet-transcribe-stop" } else { "azmeet-transcribe-start" });
    let transcript = small_pill(&STAGE_GROUND, ids::TRANSCRIBE_PREVIEW, &words, !tr.on, data, actions.transcribe);
    let open = small_pill(&STAGE_GROUND, ids::STATISTICS_BUTTON, &t("azmeet-open"), false, data, call_ui::on_statistics_panel);
    let note = if tr.problem.is_empty() { t("azmeet-transcribe-detail") } else { tr.problem.clone() };
    Dom::create_div()
        .with_css(SCROLL)
        .with_id(ids::TOOLS)
        .with_child(tool("subtitles", &t("azmeet-transcribe-title"), &note, Some(transcript)))
        .with_child(tool("edit_note", &t("azmeet-notes"), &t("azmeet-notes-after-call"), None))
        .with_child(tool("volume_up", &t("azmeet-sound-check"), "", None))
        .with_child(ui::sound_check(Some(&STAGE_GROUND), view, data, actions))
        .with_child(tool("query_stats", &t("azmeet-tab-statistics"), "", Some(open)))
}
