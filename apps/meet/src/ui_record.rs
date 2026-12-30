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

/// The height of the mark at the normal text size; the window's own controls stand beside it.
const MARK: f32 = 40.0;
/// A window narrower than this has the words of a line over its buttons: the German question about somebody with a
/// long name needs more than two lines beside them.
const NARROW: f32 = 960.0;
/// The words of a line: two lines of text have room in it, and grow with the system's text size.
const WORDS: &str = "font-size: 0.875rem; line-height: 1.2; min-width: 0px; overflow: hidden; overflow-wrap: anywhere;";
/// How high those two lines are at the normal text size, px.
const TWO_LINES: f32 = 34.0;
/// So many times the normal size the text of the strip gets at most: the strip is there for the whole call and leaves room for it, and the
/// letters of a button fit into it.
const LARGEST: f32 = 2.0;

/// What " and 12 more." takes behind the names, px.
const AND_MORE: f32 = 128.0;
/// The room at each end of a line, px.
const SIDE: f32 = 12.0;
/// What a button takes in a line besides its words, px: its padding, the gap before it, and that its letters are a little larger.
const KEY: f32 = 56.0;

/// How many times its normal size the text of the strip is in `window`.
fn text_of(window: &Window) -> f32 {
    window.text.clamp(1.0, LARGEST)
}

/// Whether the words of a line stand over its buttons in `window`.
fn is_narrow(window: &Window) -> bool {
    window.w < NARROW * text_of(window)
}

/// How high the mark is in `window`.
fn mark_height(window: &Window) -> f32 {
    MARK.max(TWO_LINES * text_of(window) + 6.0)
}

/// How high a line without a button is.
fn plain_height(window: &Window) -> f32 {
    TWO_LINES * text_of(window) + 10.0
}

/// How high a line with buttons is in `window`.
fn line_height(window: &Window) -> f32 {
    if is_narrow(window) {
        TWO_LINES * text_of(window) + 54.0
    } else {
        plain_height(window)
    }
}

/// How much of `window` the strip takes; 0 while nobody records.
#[must_use]
pub(crate) fn height(rec: &View, window: &Window) -> f32 {
    if !rec.runs {
        return 0.0;
    }
    let keys = line_height(window);
    let of = |there: bool, height: f32| if there { height } else { 0.0 };
    mark_height(window) + of(!rec.asks.is_empty(), keys) + of(!rec.inside.is_empty(), keys) + of(!rec.leaving.is_empty(), plain_height(window))
}

/// The window under the strip: what the pages, the tiles and the menus have. The strip stands beside the window's controls instead of them.
#[must_use]
pub(crate) fn below(rec: &View, window: &Window) -> Window {
    let taken = height(rec, window);
    if taken == 0.0 {
        return *window;
    }
    Window { h: (window.h - taken).max(0.0), left: 0.0, right: 0.0, ..*window }
}

/// How much text has room in a line of the mark in `window`, beside its own controls and the red dot: px of text at the normal size.
fn line_width(window: &Window) -> f32 {
    (window.w - window.left.max(SIDE) - window.right.max(SIDE) - 26.0) / text_of(window)
}

/// How much text has room in a line with `buttons` in `window`, beside them, or above them in a narrow window ([`line`]): px of text at
/// the normal size.
fn words_width(window: &Window, buttons: &[&str]) -> f32 {
    let text = text_of(window);
    let all = window.w - 2.0 * SIDE;
    if is_narrow(window) {
        return all / text;
    }
    (all - buttons.iter().map(|button| KEY + text * width_of(button)).sum::<f32>()) / text
}

/// How many times its normal size the text of `buttons` is in `window`. Over each other the words have the whole width and the buttons have
/// one row: their letters grow as far as that row holds them, and it must hold both answers.
fn buttons_text(window: &Window, buttons: &[&str]) -> f32 {
    let text = text_of(window);
    let words: f32 = buttons.iter().map(|button| width_of(button)).sum();
    if words == 0.0 || !is_narrow(window) {
        return text;
    }
    // (36: the padding of a button and the gap beside it)
    ((window.w - 2.0 * SIDE - 36.0 * buttons.len() as f32) / words).clamp(1.0, text)
}

/// How wide `c` is at most in the words, px. They are 14 px high. A name is another person's text: what it takes more than is counted here
/// pushes the id behind it out of the strip. Measured in the usual fonts of a window (San Francisco, Helvetica, Arial, Verdana, Tahoma,
/// DejaVu Sans, Noto Sans) and rounded up.
fn widest(c: char) -> f32 {
    match c {
        ' ' | NO_BREAK | ',' | '.' | '\'' | 'i' | 'j' | 'l' => 5.0,
        'f' | 'r' | 't' | 'I' | '(' | ')' | '[' | ']' | ':' | ';' | '!' => 7.0,
        'm' | 'w' | 'M' | 'O' | 'Q' | 'W' => 16.0,
        'a'..='z' | '0'..='9' | '"' | '-' | '/' => 9.0,
        'A'..='Z' => 11.0,
        // the other signs of a keyboard, letters with accents, Greek, Cyrillic
        '#'..='\u{17f}' | '\u{370}'..='\u{45f}' => 16.0,
        // no sign of these alphabets is wider than one and a half times its height
        '\u{180}'..='\u{5ff}'
        | '\u{606}'..='\u{6dc}'
        | '\u{6de}'..='\u{aff}'
        | '\u{e00}'..='\u{eff}'
        | '\u{10a0}'..='\u{11ff}'
        | '\u{1e00}'..='\u{1eff}'
        | '\u{2010}'..='\u{2027}'
        | '\u{3000}'..='\u{a4cf}'
        | '\u{ac00}'..='\u{d7ff}'
        | '\u{f900}'..='\u{faff}'
        | '\u{fe00}'..='\u{fe0f}'
        | '\u{fe70}'..='\u{ffef}'
        | '\u{1f1e6}'..='\u{1f1ff}'
        | '\u{20000}'..='\u{3ffff}' => 21.0,
        // three times: the other alphabets, pictures
        '\u{600}'..='\u{1fff}' | '\u{a4d0}'..='\u{abff}' | '\u{1f300}'..='\u{1faff}' => 42.0,
        // seven times: U+FDFD, a whole sentence in one sign
        _ => 98.0,
    }
}

/// How wide `text` is at most, px.
fn width_of(text: &str) -> f32 {
    text.chars().map(widest).sum()
}

/// `name` in `room` px, cut in front of the id behind it ([`direct::with_id`]) and never in the id. An id that somebody wrote into their
/// name themselves does not stand there: the name ends before its first bracket. No line breaks inside it: where a line has no room for
/// the id, the name does not show without it either.
fn fitted(name: &str, room: f32) -> String {
    let (front, id) = direct::split_at_id(name).map_or((name, String::new()), |(own, id)| (direct::before_brackets(own), format!(" {id}")));
    let mut words = String::from(front);
    if front.len() + id.len() < name.len() || width_of(front) + width_of(&id) > room {
        words = words.trim_end().trim_end_matches('\u{2026}').to_string();
        while !words.is_empty() && width_of(&words) + widest('\u{2026}') + width_of(&id) > room {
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

/// The question whether this side's voice may be in the recording of `name`, `room` px wide.
fn ask_words(name: &str, room: f32) -> String {
    t_args("azmeet-record-ask", &[("name", Arg::from(fitted(name, room)))])
}

/// [`WORDS`], and the height of two lines in `window`.
fn words_css(window: &Window) -> String {
    format!("{WORDS} max-height: {:.0}px;", TWO_LINES * text_of(window))
}

/// The words of a line as they show. A screen reader says `all`, with every name in it and none cut.
fn words(window: &Window, shown: &str, all: &str) -> Dom {
    ui::text(shown, &words_css(window)).with_accessibility_info(AccessibilityInfo::named(AzString::from(all), AccessibilityRole::StaticText))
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
                "display: flex; flex-direction: row; align-items: center; justify-content: center; gap: 8px; box-sizing: border-box; height: {:.0}px; \
                 flex-shrink: 0; padding: 0px {:.0}px 0px {:.0}px; -azul-app-region: drag;",
                mark_height(window),
                window.right.max(12.0),
                window.left.max(12.0)
            )
            .as_str(),
        )
        .with_child(glyph("fiber_manual_record", 18, "color: #ffffff; flex-shrink: 0;"))
        .with_child(ui::text(&mark_words(rec, |names| some_of(names, line_px)), &words_css(window)).with_id(ids::RECORD_MARK).with_accessibility_info(said));
    let mut strip = Dom::create_div()
        .with_css(
            format!(
                "display: flex; flex-direction: column; box-sizing: border-box; width: 100%; height: {:.0}px; flex-shrink: 0; overflow: hidden; \
                 background: #7d1f1a; color: #ffffff; --azul-text-scale-max: {LARGEST};",
                height(rec, window)
            )
            .as_str(),
        )
        .with_child(mark);
    let about = |keys: Vec<u64>| RefAny::new(About { app: data.clone(), what: keys });
    // One question at a time: the next one comes with the answer.
    if let Some((key, name)) = rec.asks.first() {
        let who = about(vec![*key]);
        let (yes, no) = (t("azmeet-record-yes"), t("azmeet-record-no"));
        let shown = ask_words(name, words_width(window, &[&yes, &no]));
        let all = t_args("azmeet-record-ask", &[("name", Arg::from(name.as_str()))]);
        strip.add_child(line(
            window,
            words(window, &shown, &all).with_id(ids::RECORD_ASK),
            &[&yes, &no],
            vec![
                small_pill(&STAGE_GROUND, ids::RECORD_YES, &yes, false, &who, record_run::on_yes),
                small_pill(&STAGE_GROUND, ids::RECORD_NO, &no, false, &who, record_run::on_no),
            ],
        ));
    }
    let recorders = |key: &str, names: &[String], room: f32| {
        let with = |names: String| t_args(key, &[("names", Arg::from(names))]);
        words(window, &with(some_of(names, room)), &with(and_list(names.to_vec())))
    };
    if !rec.inside.is_empty() {
        let out = t("azmeet-record-out");
        strip.add_child(line(
            window,
            recorders("azmeet-record-inside", &rec.inside, words_width(window, &[&out])),
            &[&out],
            vec![small_pill(&STAGE_GROUND, ids::RECORD_OUT, &out, false, &about(rec.inside_of.clone()), record_run::on_no)],
        ));
    }
    if !rec.leaving.is_empty() {
        strip.add_child(line(window, recorders("azmeet-record-leaving", &rec.leaving, words_width(window, &[])), &[], Vec::new()));
    }
    Some(strip)
}

/// Words and their buttons in `window`, side by side, or the words above. `labels`: the words of the buttons.
fn line(window: &Window, words: Dom, labels: &[&str], buttons: Vec<Dom>) -> Dom {
    let (height, direction) = match (buttons.is_empty(), is_narrow(window)) {
        (true, _) => (plain_height(window), "row"),
        (false, true) => (line_height(window), "column"),
        (false, false) => (line_height(window), "row"),
    };
    let row = "display: flex; flex-direction: row; align-items: center; justify-content: center; gap: 8px; flex-shrink: 0;";
    let mut keys = Dom::create_div().with_css(format!("{row} --azul-text-scale-max: {};", buttons_text(window, labels)).as_str());
    for button in buttons {
        keys.add_child(button);
    }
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
