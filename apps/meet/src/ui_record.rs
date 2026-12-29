//! The window's part of a recording: the red strip that nobody can miss while somebody records, with the question whether one's own voice may
//! be in it, and the way out of it. It stands above every page, the settings too, and takes its height from them, so that nothing lies over
//! it. The state is `record.rs`'s, made into a [`View`](crate::record_run::View).

use azul::{
    dom::{AccessibilityInfo, AccessibilityRole},
    widgets::ButtonType,
};
use azul_appkit::l10n::{and_list, label};

use super::*;

use crate::{
    call_ui::About,
    code_blocks::NO_BREAK,
    direct,
    record_run::{self, View},
    ui,
    ui_call::Window,
    ui_parts::{glyph, small_pill, STAGE_GROUND},
};

/// The height of the mark; the window's own controls stand beside it.
const MARK: f32 = 40.0;
/// A window narrower than this has the words of a line over its buttons.
const NARROW: f32 = 640.0;
/// The words of a line: two lines of text have room in it.
const WORDS: &str = "font-size: 0.875rem; line-height: 1.2; min-width: 0px; max-height: 34px; overflow: hidden; overflow-wrap: anywhere;";

/// What a letter of the words takes of a line, px. They are 14 px high.
const LETTER: f32 = 8.0;
/// What " and 12 more." takes behind the names, px.
const AND_MORE: f32 = 16.0 * LETTER;

/// How high a line without a button is.
const PLAIN: f32 = 44.0;

/// How high a line with buttons is in a window `width` wide.
const fn line_height(width: f32) -> f32 {
    if width < NARROW {
        88.0
    } else {
        PLAIN
    }
}

/// How much of the window the strip takes; 0 while nobody records.
#[must_use]
pub(crate) fn height(rec: &View, width: f32) -> f32 {
    if !rec.runs {
        return 0.0;
    }
    let keys = line_height(width);
    let of = |there: bool, height: f32| if there { height } else { 0.0 };
    MARK + of(!rec.asks.is_empty(), keys) + of(!rec.inside.is_empty(), keys) + of(!rec.leaving.is_empty(), PLAIN)
}

/// The window under the strip: what the pages, the tiles and the menus have. The strip stands beside the window's controls instead of them.
#[must_use]
pub(crate) fn below(rec: &View, window: &Window) -> Window {
    let taken = height(rec, window.w);
    if taken == 0.0 {
        return *window;
    }
    Window { h: (window.h - taken).max(0.0), left: 0.0, right: 0.0, ..*window }
}

/// How wide the words of the mark are in `window`: beside its own controls and the red dot.
fn line_width(window: &Window) -> f32 {
    window.w - window.left.max(12.0) - window.right.max(12.0) - 26.0
}

/// How wide `text` is, px, as far as the letters say it: a Chinese letter and a picture take the room of two.
fn width_of(text: &str) -> f32 {
    text.chars().map(|c| if c < '\u{1100}' { LETTER } else { 2.0 * LETTER }).sum()
}

/// `name` in `room` px, cut in front of the id behind it ([`direct::with_id`]) and never in the id. No line breaks inside it: where a
/// line has no room for the id, the name does not show without it either.
fn fitted(name: &str, room: f32) -> String {
    let (front, id) = direct::split_at_id(name).map_or((name, String::new()), |(front, id)| (front, format!(" {id}")));
    let mut words = String::from(front);
    if width_of(name) > room {
        words = words.trim_end_matches('\u{2026}').to_string();
        while !words.is_empty() && width_of(&words) + width_of(&id) + 2.0 * LETTER > room {
            words.pop();
        }
        words = format!("{}\u{2026}", words.trim_end());
    }
    format!("{words}{id}").replace(' ', &NO_BREAK.to_string())
}

/// `names` in a sentence whose lines are `line` px wide. If one line does not hold them all, it is the first ones and how many there are
/// besides: "Ada, Carl (1398f62c6d) and 2 more". One name stands there at least. The strip has two lines for a sentence ([`WORDS`]): what
/// comes before the names takes the first at most, and the names and the number fit on the second.
fn some_of(names: &[String], line: f32) -> String {
    let all = and_list(names.iter().map(|name| fitted(name, line)).collect());
    if names.len() < 2 || width_of(&all) <= line {
        return all;
    }
    let mut shown: Vec<String> = Vec::new();
    let mut room = line - AND_MORE;
    for name in names {
        let name = fitted(name, line - AND_MORE);
        if !shown.is_empty() && width_of(&name) > room {
            break;
        }
        room -= width_of(&name) + width_of(", ");
        shown.push(name);
    }
    let more = names.len() - shown.len();
    if more > 0 {
        shown.push(t_args("azmeet-record-more", &[("count", Arg::from(more))]));
    }
    and_list(shown)
}

/// What the mark says, with `names` for the people in it.
fn mark_words(rec: &View, names: impl Fn(&[String]) -> String) -> String {
    let mut words = t_args("azmeet-record-mark", &[("names", Arg::from(names(&rec.mark)))]);
    if !rec.unaware.is_empty() {
        words = format!("{words} {}", t_args("azmeet-record-unaware", &[("names", Arg::from(names(&rec.unaware)))]));
    }
    if !rec.missing.is_empty() {
        words = format!("{words} {}", t_args("azmeet-record-missing", &[("names", Arg::from(names(&rec.missing)))]));
    }
    if rec.keeps_some {
        words = format!("{words} {}", t("azmeet-record-kept"));
    }
    if let Some(key) = rec.own.key() {
        words = format!("{words} {}", t(key));
    }
    words
}

/// The strip. It has no way to shut it: it goes when the recording ends.
#[must_use]
pub(crate) fn strip(rec: &View, data: &RefAny, window: &Window) -> Option<Dom> {
    if !rec.runs {
        return None;
    }
    let line_px = line_width(window);
    // a screen reader says it when it comes and when it changes, with everybody in it
    let all = mark_words(rec, |names| and_list(names.to_vec()));
    let said = AccessibilityInfo { is_live_region: true, ..AccessibilityInfo::named(AzString::from(all.as_str()), AccessibilityRole::StaticText) };
    let mark = Dom::create_div()
        .with_css(
            format!(
                "display: flex; flex-direction: row; align-items: center; justify-content: center; gap: 8px; box-sizing: border-box; height: {MARK:.0}px; \
                 flex-shrink: 0; padding: 0px {:.0}px 0px {:.0}px; -azul-app-region: drag;",
                window.right.max(12.0),
                window.left.max(12.0)
            )
            .as_str(),
        )
        .with_child(glyph("fiber_manual_record", 18, "color: #ffffff; flex-shrink: 0;"))
        .with_child(ui::text(&mark_words(rec, |names| some_of(names, line_px)), WORDS).with_id(ids::RECORD_MARK).with_accessibility_info(said));
    let mut strip = Dom::create_div()
        .with_css(
            format!(
                "display: flex; flex-direction: column; box-sizing: border-box; width: 100%; height: {:.0}px; flex-shrink: 0; overflow: hidden; \
                 background: #7d1f1a; color: #ffffff;",
                height(rec, window.w)
            )
            .as_str(),
        )
        .with_child(mark);
    let keys = line_height(window.w);
    let about = |keys: Vec<u64>| RefAny::new(About { app: data.clone(), what: keys });
    // One question at a time: the next one comes with the answer.
    if let Some((key, name)) = rec.asks.first() {
        let who = about(vec![*key]);
        strip.add_child(line(
            keys,
            ui::text(&t_args("azmeet-record-ask", &[("name", Arg::from(name.as_str()))]), WORDS).with_id(ids::RECORD_ASK),
            vec![
                small_pill(&STAGE_GROUND, ids::RECORD_YES, &t("azmeet-record-yes"), false, &who, record_run::on_yes),
                small_pill(&STAGE_GROUND, ids::RECORD_NO, &t("azmeet-record-no"), false, &who, record_run::on_no),
            ],
        ));
    }
    if !rec.inside.is_empty() {
        strip.add_child(line(
            keys,
            ui::text(&t_args("azmeet-record-inside", &[("names", Arg::from(some_of(&rec.inside, line_px)))]), WORDS),
            vec![small_pill(&STAGE_GROUND, ids::RECORD_OUT, &t("azmeet-record-out"), false, &about(rec.inside_of.clone()), record_run::on_no)],
        ));
    }
    if !rec.leaving.is_empty() {
        strip.add_child(line(PLAIN, ui::text(&t_args("azmeet-record-leaving", &[("names", Arg::from(some_of(&rec.leaving, line_px)))]), WORDS), Vec::new()));
    }
    Some(strip)
}

/// Words and their buttons, `height` px: side by side, or the words above.
fn line(height: f32, words: Dom, buttons: Vec<Dom>) -> Dom {
    let row = "display: flex; flex-direction: row; align-items: center; justify-content: center; gap: 8px; flex-shrink: 0;";
    let mut keys = Dom::create_div().with_css(row);
    for button in buttons {
        keys.add_child(button);
    }
    let direction = if height > 50.0 { "column" } else { "row" };
    Dom::create_div()
        .with_css(
            format!(
                "display: flex; flex-direction: {direction}; align-items: center; justify-content: center; gap: 6px 12px; box-sizing: border-box; \
                 height: {height:.0}px; flex-shrink: 0; padding: 4px 12px;"
            )
            .as_str(),
        )
        .with_child(words)
        .with_child(keys)
}

/// The recordings of a room, or of the direct calls, on their page, each with its day, "Open" and "Delete", which asks. `None` while there is none.
#[must_use]
pub(crate) fn shelf(recordings: &[record_run::Kept], data: &RefAny) -> Option<Dom> {
    if recordings.is_empty() {
        return None;
    }
    let mut list = Dom::create_div()
        .with_id(ids::RECORD_SHELF)
        .with_css("display: flex; flex-direction: column; gap: 4px; padding: 4px 14px;")
        .with_child(ui::text(&t("azmeet-record-title"), "font-size: 0.875rem; font-weight: bold;"));
    for kept in recordings {
        let about = RefAny::new(About { app: data.clone(), what: kept.path.clone() });
        let name = AzString::from(format!("{}: {}", t("azmeet-open"), kept.title));
        let delete = AzString::from(format!("{}: {}", t("azmeet-record-delete"), kept.title));
        list.add_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; align-items: center; gap: 8px;")
                .with_child(ui::text(&kept.title, "font-size: 0.875rem; flex-grow: 1; min-width: 0px;"))
                .with_child(Button::create(label("azmeet-open")).with_on_click(about.clone(), record_run::on_open).dom().with_accessibility_name(name))
                .with_child(
                    Button::create(label("azmeet-record-delete")).with_on_click(about.clone(), record_run::on_delete).dom().with_accessibility_name(delete),
                ),
        );
        if !kept.note.is_empty() {
            list.add_child(ui::text(&kept.note, "font-size: 0.875rem; width: 100%; overflow-wrap: anywhere;"));
        }
        if kept.to_delete {
            list.add_child(
                Dom::create_div()
                    .with_css("display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; gap: 8px;")
                    .with_child(ui::text(&t("azmeet-record-delete-ask"), "font-size: 0.875rem; width: 100%; overflow-wrap: anywhere;"))
                    .with_child(
                        Button::with_type(label("azmeet-record-delete"), ButtonType::Danger)
                            .with_on_click(about.clone(), record_run::on_delete_now)
                            .dom()
                            .with_id(ids::RECORD_DELETE_NOW),
                    )
                    .with_child(Button::create(label("azmeet-direct-cancel")).with_on_click(about, record_run::on_delete_no).dom()),
            );
        }
    }
    Some(list)
}

#[cfg(test)]
#[path = "ui_record_test.rs"]
mod ui_record_test;
