//! The footer line of the frame: it exists only while there is a notice of the last problem or a save
//! failed; the status it then shows is the pages, the open page's words and the save state. The search over the pages is the
//! bar in the third row of the Home band (`ui_location`).

use azul::prelude::*;
use azul_appkit::l10n::{t, t_args, Arg};

use crate::{ids, model, AppState, Status};

/// The status line: pages, the open page's words, the save state (`·` between).
#[must_use]
pub(crate) fn status_text(s: &AppState) -> String {
    let counts = s.library.counts();
    let mut parts = vec![t_args("aznotes-status-pages", &[("count", Arg::from(counts.all))])];
    if let Some(note) = s.open_note() {
        parts.push(model::status_text(note));
    }
    let saved = s.status.label();
    parts.push(if saved.is_empty() { t("aznotes-status-saved") } else { saved });
    parts.join(" \u{b7} ")
}

/// Whether the status says something is wrong: the line is drawn in the danger color.
#[must_use]
pub(crate) fn is_error(status: &Status) -> bool {
    matches!(status, Status::Error(_))
}

/// Whether the footer is absent. No window has a standing status line: the footer speaks only when there is a notice or a save
/// failed.
#[must_use]
pub(crate) fn is_silent(notice: &str, status: &Status) -> bool {
    notice.is_empty() && !is_error(status)
}

/// The footer: the notice of the last problem, else the status of the failed save.
pub(crate) fn footer(s: &AppState) -> Dom {
    // A page that is open with others says who is there, or what is wrong with it.
    let others = s.open.as_deref().and_then(|id| s.shared.status(id));
    let said = match others {
        Some(words) if is_silent(&s.notice, &s.status) => words,
        None if is_silent(&s.notice, &s.status) => return Dom::create_div(),
        _ if s.notice.is_empty() => status_text(s),
        _ => s.notice.clone(),
    };
    let ink = if is_error(&s.status) { "system:danger" } else { "system:secondary-text" };
    Dom::create_div()
        .with_id(ids::FOOTER)
        .with_css(
            "display: flex; flex-direction: row; align-items: center; flex-shrink: 0; min-height: 2rem; \
             padding: 4px 12px; box-sizing: border-box; width: 100%; border-top: 1px solid system:separator;",
        )
        .with_child(Dom::create_span_with_text(said).with_css(format!(
            "flex-shrink: 1; min-width: 0px; overflow-wrap: anywhere; font-size: 0.8125rem; color: {ink};"
        )))
}

#[cfg(test)]
#[path = "ui_status_test.rs"]
mod ui_status_test;
