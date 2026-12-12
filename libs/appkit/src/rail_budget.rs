//! The rail's quick buttons within the room of the window (feature `azul`): the rules are in [`crate::rail_budget_rules`].
//!
//! An app builds its sidebar with every quick button it could offer and hands it to [`fit`]; on a phone the buttons the window has no room
//! for are dropped from the top of the group, and the layout asks the engine's recorded height queries, so a resize that crosses a step
//! builds it again. A desktop's rail keeps them all: its buttons are small and its windows are tall.

use azul::{callbacks::LayoutCallbackInfo, widgets::Sidebar};

pub use crate::rail_budget_rules::RailNote;
use crate::rail_budget_rules::{fit as fit_slice, left_out, quick_budget_from_queries, QUICK_STEPS_DP};

/// How many quick buttons the window of this layout holds. All six height questions are asked every time, so all six are recorded and the
/// layout runs again when a resize crosses any of them.
#[must_use]
pub fn quick_budget(info: &LayoutCallbackInfo) -> usize {
    quick_budget_from_queries(QUICK_STEPS_DP.map(|from| info.window_height_less_than(from)))
}

/// `sidebar` with its quick group cut to what a phone's window holds: the `fixed` first buttons are the app's own (they stay), of the others
/// the last ones stay. One line on stderr, `[<app>] rail: ...`, when the number left out changes.
#[must_use]
pub fn fit(sidebar: Sidebar, fixed: usize, phone: bool, app: &str, note: &RailNote, info: &LayoutCallbackInfo) -> Sidebar {
    if !phone {
        return sidebar;
    }
    fit_to(sidebar, fixed, quick_budget(info), app, note)
}

/// [`fit`] for a window that holds `budget` buttons.
#[must_use]
pub fn fit_to(sidebar: Sidebar, fixed: usize, budget: usize, app: &str, note: &RailNote) -> Sidebar {
    let all = sidebar.quick_access.as_slice().to_vec();
    let out = left_out(all.len(), fixed, budget);
    if note.changed(out) {
        eprintln!("[{app}] rail: the window holds {budget} quick buttons, {out} of {} are left out (the first of the group)", all.len());
    }
    if out == 0 {
        return sidebar;
    }
    let mut kept = all[..fixed.min(all.len())].to_vec();
    kept.extend_from_slice(fit_slice(&all[fixed.min(all.len())..], 0, budget.saturating_sub(fixed)));
    sidebar.with_quick_access(kept)
}

#[cfg(test)]
#[path = "rail_budget_test.rs"]
mod rail_budget_test;
