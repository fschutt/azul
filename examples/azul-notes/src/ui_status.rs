//! The footer line of the frame: the status of the window - how many pages, how long the open one
//! is, whether it is saved, or the notice of the last problem. The command line of the wireframe:
//! idle it says the status. The search over the pages is the sidebar's (its header: `ui_sidebar`),
//! so that a phone's drawer holds the field and its results together.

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

/// Whether the status says something is wrong: the line is drawn in the danger colour.
#[must_use]
pub(crate) fn is_error(status: &Status) -> bool {
    matches!(status, Status::Error(_))
}

/// Whether the footer has nothing to say. A phone has no standing status line (the sidebar holds the
/// counts): its footer speaks only when there is a notice or a save failed.
#[must_use]
pub(crate) fn is_silent(phone: bool, notice: &str, status: &Status) -> bool {
    phone && notice.is_empty() && !is_error(status)
}

/// The footer: the notice of the last problem, else the status.
pub(crate) fn footer(s: &AppState) -> Dom {
    if is_silent(s.phone, &s.notice, &s.status) {
        return Dom::create_div();
    }
    let said = if s.notice.is_empty() { status_text(s) } else { s.notice.clone() };
    let ink = if is_error(&s.status) { "system:danger" } else { "system:secondary-text" };
    Dom::create_div()
        .with_id(ids::FOOTER)
        .with_css(
            "display: flex; flex-direction: row; align-items: center; flex-shrink: 0; min-height: 2rem; \
             padding: 2px 12px; box-sizing: border-box; width: 100%; border-top: 1px solid system:separator;",
        )
        .with_child(Dom::create_span_with_text(said).with_css(format!(
            "flex-shrink: 1; min-width: 0px; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; \
             font-size: 0.75rem; color: {ink};"
        )))
}

#[cfg(test)]
#[path = "ui_status_test.rs"]
mod ui_status_test;
