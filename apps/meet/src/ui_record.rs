//! The window's part of a recording: the red mark that nobody can miss while somebody records, the question whether one's own voice may be
//! in it, and the way out of it. The state is `record.rs`'s, made into a [`View`](crate::record_run::View).

use azul_appkit::l10n::label;

use super::*;

use crate::{
    call_ui::About,
    record_run,
    ui::{self, CallView},
    ui_parts::{glyph, small_pill, STAGE_GROUND},
};

const LINE: &str = "display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; gap: 8px; padding: 4px 8px 4px 12px;";
const WORDS: &str = "font-size: 0.9375rem; min-width: 0px; overflow-wrap: anywhere;";
/// The height of the mark and of the transcript's banner under it.
pub(crate) const MARK_STEP: f32 = 40.0;

/// The mark at the top of a call. It has no way to shut it: it goes when the recording ends.
#[must_use]
pub(crate) fn mark(view: &CallView, width: f32, top: f32) -> Option<Dom> {
    let rec = &view.recording;
    if rec.mark.is_empty() {
        return None;
    }
    let mut words = t_args("azmeet-record-mark", &[("names", Arg::from(rec.mark.as_str()))]);
    if !rec.missing.is_empty() {
        words = format!("{words} {}", t_args("azmeet-record-missing", &[("names", Arg::from(rec.missing.as_str()))]));
    }
    let w = (width - 24.0).min((width * 0.42).max(300.0)).max(0.0);
    Some(
        Dom::create_div()
            .with_css(
                format!(
                    "position: absolute; left: {:.0}px; top: {top:.0}px; width: {w:.0}px; min-height: 32px; display: flex; flex-direction: row; \
                     align-items: center; justify-content: center; gap: 8px; box-sizing: border-box; padding: 4px 14px; border-radius: 16px; \
                     background: #7d1f1a; color: #ffffff;",
                    (width - w) / 2.0
                )
                .as_str(),
            )
            .with_child(glyph("fiber_manual_record", 18, "color: #ffffff;"))
            .with_child(ui::text(&words, "font-size: 0.8125rem; min-width: 0px; overflow-wrap: anywhere;").with_id(ids::RECORD_MARK)),
    )
}

/// The question of each person who records, and for a voice that is in a recording the way out.
pub(crate) fn rows(view: &CallView, data: &RefAny) -> Vec<Dom> {
    let rec = &view.recording;
    let about = |key: u64| RefAny::new(About { app: data.clone(), what: key });
    let mut rows = Vec::new();
    for (key, name) in &rec.asks {
        let who = about(*key);
        rows.push(
            Dom::create_div()
                .with_css(LINE)
                .with_child(ui::text(&t_args("azmeet-record-ask", &[("name", Arg::from(name.as_str()))]), WORDS).with_id(ids::RECORD_ASK))
                .with_child(small_pill(&STAGE_GROUND, ids::RECORD_YES, &t("azmeet-record-yes"), false, &who, record_run::on_yes))
                .with_child(small_pill(&STAGE_GROUND, ids::RECORD_NO, &t("azmeet-record-no"), false, &who, record_run::on_no)),
        );
    }
    for (key, name) in &rec.inside {
        rows.push(
            Dom::create_div()
                .with_css(LINE)
                .with_child(ui::text(&t_args("azmeet-record-inside", &[("name", Arg::from(name.as_str()))]), WORDS))
                .with_child(small_pill(&STAGE_GROUND, ids::RECORD_OUT, &t("azmeet-record-out"), false, &about(*key), record_run::on_no)),
        );
    }
    rows
}

/// The recordings of a room on its page, each with its day and "Open". `None` while there is none.
#[must_use]
pub(crate) fn shelf(page: &ui::RoomPage, data: &RefAny) -> Option<Dom> {
    if page.recordings.is_empty() {
        return None;
    }
    let mut list = Dom::create_div()
        .with_id(ids::RECORD_SHELF)
        .with_css("display: flex; flex-direction: column; gap: 4px; padding: 4px 14px;")
        .with_child(ui::text(&t("azmeet-record-title"), "font-size: 0.875rem; font-weight: bold;"));
    for kept in &page.recordings {
        let about = RefAny::new(About { app: data.clone(), what: kept.path.clone() });
        let name = AzString::from(format!("{}: {}", t("azmeet-open"), kept.title));
        list.add_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; align-items: center; gap: 8px;")
                .with_child(ui::text(&kept.title, "font-size: 0.875rem; flex-grow: 1; min-width: 0px;"))
                .with_child(Button::create(label("azmeet-open")).with_on_click(about, record_run::on_open).dom().with_accessibility_name(name)),
        );
    }
    Some(list)
}
