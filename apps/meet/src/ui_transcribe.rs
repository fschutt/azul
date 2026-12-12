//! The window's part of the transcript: the question of a room, the banner of the call, the Preview's own button, and the words of
//! the call bar's button. The state is `transcribe.rs`'s; what is built here is made from its [`View`](crate::transcribe::View).

use super::*;

use azul::widgets::{Button, ButtonType};
use azul_appkit::l10n::label;

use crate::ui::{self, Actions, CallView};

/// A line under the tabs, a few of them one over the other.
const LINE: &str = "display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; gap: 8px; padding: 4px 8px 4px 12px;";
/// The banner: what is on, and whose voices.
const BANNER: &str = "font-size: 0.8125rem; font-weight: bold; min-width: 0px; overflow-wrap: anywhere;";
/// A line that says what is wrong.
const PROBLEM: &str = "font-size: 0.8125rem; color: system:secondary-text; min-width: 0px; overflow-wrap: anywhere;";

/// The words of the button: what it does now.
#[must_use]
pub(crate) fn button_words(on: bool) -> String {
    t(if on { "azmeet-transcribe-stop" } else { "azmeet-transcribe-start" })
}

/// The lines the notice bar adds in a call: the question of the room (once), the banner, why nothing is written, and that the file
/// is full. Nothing when there is nothing to say.
pub(crate) fn rows(view: &CallView, data: &RefAny, actions: &Actions) -> Vec<Dom> {
    let tr = &view.transcribe;
    let mut rows = Vec::new();
    if tr.ask {
        rows.push(
            Dom::create_div()
                .with_id(ids::TRANSCRIBE_ASK)
                .with_css(LINE)
                .with_child(ui::text(&t("azmeet-transcribe-ask"), BANNER))
                .with_child(
                    Button::with_type(label("azmeet-transcribe-allow"), ButtonType::Primary)
                        .with_on_click(data.clone(), actions.transcribe_allow)
                        .dom()
                        .with_id(ids::TRANSCRIBE_ALLOW),
                )
                .with_child(
                    Button::create(label("azmeet-transcribe-decline"))
                        .with_on_click(data.clone(), actions.transcribe_decline)
                        .dom()
                        .with_id(ids::TRANSCRIBE_DECLINE),
                ),
        );
    }
    if !tr.banner.is_empty() {
        rows.push(Dom::create_div().with_css(LINE).with_child(ui::text(&tr.banner, BANNER).with_id(ids::TRANSCRIBE_BANNER)));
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

/// The Preview's part in a call (behind a small button of its header): the same button as the call bar's, and a few words on
/// where the file goes.
pub(crate) fn detail(view: &CallView, data: &RefAny, actions: &Actions) -> Dom {
    let tr = &view.transcribe;
    let mut column = Dom::create_div()
        .with_css("display: flex; flex-direction: column; gap: 8px; max-width: 360px; padding: 8px 14px;")
        .with_child(ui::text(&t("azmeet-transcribe-detail"), ui::SECONDARY))
        .with_child(
            Button::with_type(label(if tr.on { "azmeet-transcribe-stop" } else { "azmeet-transcribe-start" }), if tr.on {
                ButtonType::Default
            } else {
                ButtonType::Primary
            })
            .with_on_click(data.clone(), actions.transcribe)
            .dom()
            .with_id(ids::TRANSCRIBE_PREVIEW),
        );
    if !tr.problem.is_empty() {
        column = column.with_child(ui::text(&tr.problem, PROBLEM));
    }
    column
}

/// The notice bar of the window with the transcript's lines under its own: `bar` is the notice bar as it was (or nothing).
pub(crate) fn with_rows(bar: Option<Dom>, view: &CallView, data: &RefAny, actions: &Actions) -> Option<Dom> {
    let rows = rows(view, data, actions);
    if rows.is_empty() {
        return bar;
    }
    let mut column = Dom::create_div().with_css("display: flex; flex-direction: column; flex-shrink: 0;");
    if let Some(bar) = bar {
        column = column.with_child(bar);
    }
    for row in rows {
        column = column.with_child(row);
    }
    Some(column)
}

#[cfg(test)]
#[path = "ui_transcribe_test.rs"]
mod ui_transcribe_test;
