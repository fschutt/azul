//! The one path from an app's sidebar plan to azul's `Sidebar` (feature `azul`). The plan is plain data
//! ([`crate::sidebar_rules`]); this file is the only place that turns it into widgets, for every Azlin app.
//!
//! ```ignore
//! let sidebar = kit::sidebar::build(&plan, &Place { state: s.sidebar, form: s.form, surface: SidebarSurface::Theme }, app, on_sidebar);
//! ```
//!
//! What a plan cannot say because it is a `Dom` (a header slot, a status with its own popover) the app adds to the
//! `Sidebar` that [`build`] returns. What the sidebar reports is the app's to run; [`after_report`] is the part every
//! app does the same way: the toggle's state is kept, and a choice closes a phone's drawer.
//!
//! The rules of every app's sidebar:
//!
//! - No app draws a sidebar of its own. The app says what is in it as a `Plan`, this file builds the widget, and the
//!   widget alone decides where each part stands: the window's controls, the header slot, the sections, the tools, Help,
//!   the account at the foot, the status slot (six at most), the toggle.
//! - A special need of one app becomes a field of the shared plan, never a fork.
//! - A control shows a text or an icon, never both. Labels are short: no subtitles, no sentences.
//! - Only a top-level row with an icon is a button of the rail; sub pages and deeper tree rows are not in it.
//! - On a desktop the sidebar is the full height of the window, on the left. On a phone the rail stays and the drawer
//!   pushes the page aside; the account is in the drawer, not on the rail.
//! - The document apps have the shared tab ribbon beside it. AzWorkspace has no tabs: it has two sidebars, one above the other
//!   (it adds azul's `SidebarSectionLayout::Stacked` to what [`build`] returns), the areas and the pages of the open area.
//! - An app writes no colour of its own for the chrome: `system:` keywords and [`SidebarSurface`].

use azul::{
    callbacks::{RefAny, SidebarOnEventCallbackType},
    prelude::*,
    widgets::{
        FormFactor, PieTone, Sidebar, SidebarCollab, SidebarEvent, SidebarEventKind, SidebarQuickAction, SidebarQuickState,
        SidebarRow, SidebarRowMark, SidebarSection, SidebarState, SidebarStatus, SidebarSurface, SidebarToolPlace, SidebarUser,
    },
};

use crate::{
    docs_ui::pie_tone,
    form::after_choice,
    l10n::label,
    sidebar_rules::{Plan, Row, Section, Status, Tool, ToolPlace, ToolState, User},
};

/// Where and how the sidebar stands in the window now: the app's state, not its content.
#[derive(Debug, Clone, Copy)]
pub struct Place {
    /// Expanded, the rail or the handle.
    pub state: SidebarState,
    /// A phone's or a desktop's.
    pub form: FormFactor,
    /// What it is painted with.
    pub surface: SidebarSurface,
}

/// A row of the plan as a row of the sidebar.
#[must_use]
pub fn row(plan: &Row) -> SidebarRow {
    let mut built = SidebarRow::create(plan.label.as_str())
        .with_tag(plan.tag)
        .with_selected(plan.selected)
        .with_in_rail(plan.in_rail)
        .with_accepts_drops(plan.accepts_drops)
        .with_quiet(plan.quiet);
    if !plan.icon.is_empty() {
        built = built.with_icon(plan.icon);
    }
    if plan.depth > 0 {
        built = built.with_depth(plan.depth);
    }
    if !plan.badge.is_empty() {
        built = built.with_badge(plan.badge.as_str());
    }
    if !plan.tooltip.is_empty() {
        built = built.with_tooltip(plan.tooltip.as_str());
    }
    if !plan.dom_id.is_empty() {
        built = built.with_dom_id(plan.dom_id.as_str());
    }
    if let Some(open) = plan.disclosure {
        built = built.with_disclosure(open);
    }
    if let Some(checked) = plan.mark {
        built = built.with_mark(if checked { SidebarRowMark::Checked } else { SidebarRowMark::Unchecked });
    }
    if let Some((r, g, b)) = plan.tint {
        built = built.with_tint(ColorU::rgb(r, g, b));
    }
    if let Some(pie) = plan.pie {
        built = built.with_pie(pie.fraction, pie_tone(pie.tone));
    }
    if let Some(on) = plan.collab {
        built = built.with_collab(if on { SidebarCollab::On } else { SidebarCollab::Off });
    }
    if let Some(glyph) = &plan.glyph {
        built = built.with_status(glyph.icon, glyph.tip.as_str());
    }
    built
}

/// The rows of a plan as rows of the sidebar.
#[must_use]
pub fn rows(plan: &[Row]) -> Vec<SidebarRow> {
    plan.iter().map(row).collect()
}

/// A section of the plan as a section of the sidebar.
#[must_use]
pub fn section(plan: &Section) -> SidebarSection {
    let mut built = SidebarSection::create(plan.title.as_str()).with_rows(rows(&plan.rows));
    if !plan.dom_id.is_empty() {
        built = built.with_dom_id(plan.dom_id.as_str());
    }
    if let Some(glyph) = &plan.glyph {
        built = built.with_status(glyph.icon, glyph.tip.as_str());
    }
    match plan.open {
        Some(open) => built.with_collapsible(open),
        None => built,
    }
}

/// azul's state of a tool.
#[must_use]
pub const fn tool_state(state: ToolState) -> SidebarQuickState {
    match state {
        ToolState::Plain => SidebarQuickState::Plain,
        ToolState::Off => SidebarQuickState::Off,
        ToolState::On => SidebarQuickState::On,
        ToolState::Disabled => SidebarQuickState::Disabled,
    }
}

/// azul's place of a tool.
#[must_use]
pub const fn tool_place(place: ToolPlace) -> SidebarToolPlace {
    match place {
        ToolPlace::Rail => SidebarToolPlace::Rail,
        ToolPlace::Zone => SidebarToolPlace::Zone,
        ToolPlace::Both => SidebarToolPlace::Both,
    }
}

/// A tool of the plan as a quick button of the sidebar.
#[must_use]
pub fn tool(plan: &Tool) -> SidebarQuickAction {
    let mut built = SidebarQuickAction::create(label(&plan.label), plan.icon)
        .with_tag(plan.tag)
        .with_state(tool_state(plan.state))
        .with_place(tool_place(plan.place));
    if !plan.group.is_empty() {
        built = built.with_group(plan.group.as_str());
    }
    if let Some((r, g, b, a)) = plan.swatch {
        built = built.with_swatch(ColorU { r, g, b, a });
    }
    built
}

/// The tools of a plan as the quick buttons of the sidebar.
#[must_use]
pub fn tools(plan: &[Tool]) -> Vec<SidebarQuickAction> {
    plan.iter().map(tool).collect()
}

/// An indicator of the plan as one of the status slot.
#[must_use]
pub fn status(plan: &Status) -> SidebarStatus {
    let tone: PieTone = pie_tone(plan.tone);
    let mut built = match plan.pie {
        Some(fraction) => {
            let pie = SidebarStatus::create(plan.label.as_str(), fraction, tone);
            if plan.text.is_empty() {
                pie
            } else {
                pie.with_text(plan.text.as_str())
            }
        }
        None => SidebarStatus::badge(plan.label.as_str(), plan.text.as_str(), tone),
    };
    if !plan.detail.is_empty() {
        built = built.with_detail(plan.detail.as_str());
    }
    built
}

/// The account of the plan as the user area of the sidebar.
#[must_use]
pub fn user(plan: &User) -> SidebarUser {
    SidebarUser::create(plan.label.as_str())
        .with_settings(plan.settings.as_str())
        .with_sign_out(plan.sign_out.as_str())
}

/// The whole sidebar of `plan`, standing as `place` says, reporting to `on_event` with the app's `data`.
#[must_use]
pub fn build(plan: &Plan, place: &Place, data: &RefAny, on_event: SidebarOnEventCallbackType) -> Sidebar {
    let mut sidebar = Sidebar::create()
        .with_sections(plan.sections.iter().map(section).collect::<Vec<_>>())
        .with_state(place.state)
        .with_surface(place.surface)
        .with_form(place.form)
        .with_on_event(data.clone(), on_event);
    if !plan.tools.is_empty() {
        sidebar = sidebar.with_quick_access(tools(&plan.tools));
    }
    if !plan.help.is_empty() {
        sidebar = sidebar.with_help(label(&plan.help));
    }
    if !plan.label.is_empty() {
        sidebar = sidebar.with_label(label(&plan.label));
    }
    if !plan.dom_id.is_empty() {
        sidebar = sidebar.with_dom_id(plan.dom_id.as_str());
    }
    if !plan.user.is_empty() {
        sidebar = sidebar.with_user(user(&plan.user));
    }
    for indicator in &plan.statuses {
        sidebar = sidebar.with_status(status(indicator));
    }
    sidebar
}

/// The sidebar's state after `event`, for the part every app does the same way: the toggle (and the handle, a swipe, a tap on
/// the pushed-aside view) sets the state it reports; a row, Help, a tool or the settings of the user area is a choice, which
/// closes a phone's drawer; anything else leaves the state as it is.
#[must_use]
pub fn after_report(state: SidebarState, event: &SidebarEvent, phone: bool) -> SidebarState {
    match event.kind {
        SidebarEventKind::StateChanged => event.state,
        SidebarEventKind::RowClicked
        | SidebarEventKind::HelpClicked
        | SidebarEventKind::QuickAction
        | SidebarEventKind::UserSettingsClicked
        | SidebarEventKind::UserSignOutClicked => after_choice(state, phone),
        _ => state,
    }
}

#[cfg(test)]
#[path = "sidebar_test.rs"]
mod sidebar_test;
