//! The window's part of the transcript: the question of a room, the banner of the call that says whose voices are written down, the
//! words of the button. The state is `transcribe.rs`'s; what is built here is made from its [`View`](crate::transcribe::View).

use super::*;

use crate::{
    ui::{self, Actions, CallView},
    ui_parts::{small_pill, STAGE_GROUND},
};

/// A line under the tabs, a few of them one over the other.
const LINE: &str = "display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; gap: 8px; padding: 4px 8px 4px 12px;";
/// The question.
const QUESTION: &str = "font-size: 0.9375rem; min-width: 0px; overflow-wrap: anywhere;";
/// A line that says what is wrong.
const PROBLEM: &str = "font-size: 0.8125rem; color: #b4b8bd; min-width: 0px; overflow-wrap: anywhere;";

/// The words of the button: what it does now.
#[must_use]
pub(crate) fn button_words(on: bool) -> String {
    t(if on { "azmeet-captions-off" } else { "azmeet-captions-on" })
}

/// What the call asks or says of the transcript: the question of the room (once), why nothing is written, and that the file is
/// full. Nothing when there is nothing to say.
pub(crate) fn rows(view: &CallView, data: &RefAny, actions: &Actions) -> Vec<Dom> {
    let tr = &view.transcribe;
    let mut rows = Vec::new();
    if tr.ask {
        rows.push(
            Dom::create_div()
                .with_id(ids::TRANSCRIBE_ASK)
                .with_css(LINE)
                .with_child(ui::text(&t("azmeet-transcribe-ask"), QUESTION))
                .with_child(small_pill(
                    &STAGE_GROUND,
                    ids::TRANSCRIBE_ALLOW,
                    &t("azmeet-transcribe-allow"),
                    true,
                    data,
                    actions.transcribe_allow,
                ))
                .with_child(small_pill(
                    &STAGE_GROUND,
                    ids::TRANSCRIBE_DECLINE,
                    &t("azmeet-transcribe-decline"),
                    false,
                    data,
                    actions.transcribe_decline,
                )),
        );
    }
    if !tr.problem.is_empty() {
        rows.push(Dom::create_div().with_css(LINE).with_child(ui::text(&tr.problem, PROBLEM).with_id(ids::TRANSCRIBE_PROBLEM)));
    }
    if tr.full {
        rows.push(
            Dom::create_div()
                .with_css(LINE)
                .with_child(ui::text(&t("azmeet-transcribe-full"), PROBLEM).with_id(ids::TRANSCRIBE_FULL)),
        );
    }
    rows
}

/// The banner in the top row of a call: that transcription is on and whose voices are in it. `None` while nobody's is.
#[must_use]
pub(crate) fn banner(view: &CallView, width: f32, top: f32) -> Option<Dom> {
    let words = view.transcribe.banner.as_str();
    if words.is_empty() {
        return None;
    }
    let w = (width - 24.0).min((width * 0.42).max(300.0)).max(0.0);
    Some(
        Dom::create_div()
            .with_css(
                format!(
                    "position: absolute; left: {:.0}px; top: {top:.0}px; width: {w:.0}px; min-height: 32px; display: flex; flex-direction: row; \
                     align-items: center; justify-content: center; gap: 8px; box-sizing: border-box; padding: 4px 14px; border-radius: 16px; \
                     background: #26292d; color: #eceef0;",
                    (width - w) / 2.0
                )
                .as_str(),
            )
            .with_child(crate::ui_parts::glyph("closed_caption", 18, "color: #a8c9ff;"))
            .with_child(ui::text(words, "font-size: 0.8125rem; min-width: 0px; overflow-wrap: anywhere;").with_id(ids::TRANSCRIBE_BANNER)),
    )
}

#[cfg(test)]
#[path = "ui_transcribe_test.rs"]
mod ui_transcribe_test;
