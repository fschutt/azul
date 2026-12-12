//! The window's sidebar (azul's `Sidebar`): the ERP's modules as sections, the pages of a module as
//! its rows (the views' menu: Register, Categories, Locations, ...) with the number of records they
//! list as badges. What the sidebar shows and what its tags mean is `nav.rs`; this file turns it
//! into widgets and runs what the sidebar reports.
//!
//! Collapsed it is the 18 px rail: the pages' icons at the top, the quick-access buttons (CSV
//! import, CSV export, and New last, nearest the thumb) at the bottom, then the status slot - a pie
//! for what is saved, a badge for what is overdue - and the toggle. On a phone the drawer pushes
//! the window aside, and choosing a page closes it.

use azul::{
    callbacks::{ButtonOnClickCallbackType, SidebarOnEventCallbackType, TextInputOnTextInputCallbackType},
    prelude::*,
    widgets::{
        Button, OnTextInputReturn, PieTone, Sidebar, SidebarEvent, SidebarEventKind, SidebarQuickAction,
        SidebarRow, SidebarSection, SidebarState, SidebarStatus, SidebarSurface, TextInput, TextInputState,
        TextInputValid,
    },
};
use azul_appkit::{
    l10n::{self, label, t, t_args, Arg},
    ui as kit,
};

use super::{apply_action, frame, share, with_erp, Erp};
use crate::{
    ids, nav, reports,
    views::{
        generic,
        spec::{ActionKind, ActionSpec},
        Params, View, ViewKind,
    },
};

/// How many rows a table of the database has, as the sidebar counts them: the asset pages from the
/// register, the others from the counts read after the sign-in. `None` for a page that is no list
/// and for a table not counted (yet).
fn count_of(s: &Erp, view: Option<&View>) -> Option<usize> {
    let view = view?;
    if let Some(kind) = view.kind_of_records() {
        return Some(s.state.book.count(kind));
    }
    if view.kind != ViewKind::Table {
        return None;
    }
    generic::table_of(&s.state.catalog, view).and_then(|table| s.counts.get(&table).copied())
}

/// The groups of the ERP as the sidebar lists them now: each group the signed-in user may see (it
/// shows when at least one of its pages does), its pages with the number of records they list. The
/// filter box keeps the pages whose words contain what is typed (all pages of a group whose own
/// words do) and opens every group that has one.
pub(crate) fn modules(s: &Erp) -> Vec<nav::Module> {
    let state = &s.state;
    let catalog = &state.catalog;
    let current = catalog.page_of(&state.views, &state.page);
    let filter = s.filter.trim().to_lowercase();
    let mut modules = Vec::new();
    for (group_at, page_ids) in catalog.visible_groups(&state.views, s.access.permissions()) {
        let Some(group) = catalog.groups.get(group_at) else {
            continue;
        };
        let title = l10n::named(crate::ABOUT.name, "group", &group.id);
        let group_matches = filter.is_empty() || title.to_lowercase().contains(&filter);
        let mut pages = Vec::new();
        let mut current_in = None;
        for page_at in page_ids {
            let Some(page) = catalog.pages.get(page_at) else {
                continue;
            };
            let label = state.labels.get(&page.key);
            if !group_matches && !label.to_lowercase().contains(&filter) {
                continue;
            }
            let view = page.view.as_deref().and_then(|id| state.views.view(id));
            if current == Some(page_at) {
                current_in = Some(pages.len());
            }
            pages.push(nav::Page {
                id: page.view.clone().unwrap_or_default(),
                path: page.path.clone(),
                label,
                icon: nav::icon_of(&page.key, view.map(|v| v.kind)),
                count: count_of(s, view),
            });
        }
        if pages.is_empty() {
            continue;
        }
        modules.push(nav::Module {
            id: group.id.clone(),
            title,
            pages,
            current: current_in,
            open: !filter.is_empty() || s.open_groups.contains(&group.id),
        });
    }
    modules
}

/// The group of the page the window shows opens when the page changes: a link, Back, a row of
/// another group. A group the user closed stays closed until the page changes again.
pub(crate) fn open_group_of_page(s: &mut Erp) {
    if s.groups_page == s.state.page {
        return;
    }
    s.groups_page = s.state.page.clone();
    let catalog = &s.state.catalog;
    let group = catalog
        .page_of(&s.state.views, &s.state.page)
        .and_then(|at| catalog.pages.get(at))
        .and_then(|page| catalog.groups.get(page.group))
        .map(|group| group.id.clone());
    if let Some(id) = group {
        s.open_groups.insert(id);
    }
}

/// The sidebar of the window now. Expanded it lists every group; the rail lists the pages of the
/// group the window is in (an icon each): a rail of 83 buttons would be no rail.
pub(crate) fn sidebar(s: &Erp, app: &RefAny) -> Sidebar {
    let rail = s.sidebar != SidebarState::Expanded;
    let sections: Vec<SidebarSection> = nav::plan(&modules(s))
        .iter()
        .filter(|section| !rail || section.current)
        .map(|section| {
            SidebarSection::create(section.title.as_str())
                .with_rows(section.rows.iter().map(sidebar_row).collect::<Vec<_>>())
                // a group's title row opens and closes its pages
                .with_collapsible(section.open)
        })
        .collect();
    let mut sidebar = Sidebar::create()
        .with_sections(sections)
        .with_header(filter_box(s, app))
        .with_quick_access(quick_actions(s))
        .with_help(label("azerp-help"))
        .with_label(label("azerp-modules"))
        .with_state(s.sidebar)
        .with_surface(SidebarSurface::Theme)
        .with_form(frame::form_for(s.phone))
        .with_dom_id(ids::SIDEBAR)
        .with_on_event(app.clone(), on_sidebar as SidebarOnEventCallbackType);
    for status in statuses(s) {
        sidebar = sidebar.with_status(status);
    }
    sidebar
}

/// The slot over the rows: the filter box and, for the signed-in user, the sign-out button. The
/// rail drops it.
fn filter_box(s: &Erp, app: &RefAny) -> Dom {
    let input = TextInput::create_search()
        .with_text(s.filter.as_str())
        .with_placeholder(t("azerp-sidebar-filter"))
        .with_accessibility_name(t("azerp-sidebar-filter"))
        .with_on_text_input(app.clone(), on_filter as TextInputOnTextInputCallbackType)
        .dom()
        .with_id(ids::SIDEBAR_FILTER);
    let out = Button::create(t("azerp-sign-out"))
        .with_icon("logout")
        .with_on_click(app.clone(), on_sign_out as ButtonOnClickCallbackType)
        .dom()
        .with_id(ids::SIGN_OUT);
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; padding: 8px; gap: 6px;")
        .with_child(input)
        .with_child(out)
}

/// A keystroke in the filter box: the pages it keeps are listed at once.
extern "C" fn on_filter(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let text = state.get_text().as_str().to_string();
    let capped: String = text.chars().take(nav::FILTER_CHARS).collect();
    if capped.len() < text.len() {
        println!("AZERP_CAPPED filter {} {}", text.chars().count(), nav::FILTER_CHARS);
    }
    if let Some(mut s) = data.downcast_mut::<Erp>() {
        s.filter = capped;
    }
    OnTextInputReturn { update: Update::RefreshDom, valid: TextInputValid::Yes }
}

/// "Sign out": the login screen, nothing of the session kept.
extern "C" fn on_sign_out(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_erp(&mut data, &mut info, |s, _| {
        s.access.sign_out();
        s.filter.clear();
        println!("AZERP_SIGNED_OUT");
    })
}

/// A row of the plan as a row of the sidebar.
fn sidebar_row(row: &nav::NavRow) -> SidebarRow {
    let mut built = SidebarRow::create(row.label.as_str())
        .with_icon(row.icon)
        .with_tag(row.tag)
        .with_selected(row.selected);
    if !row.dom_id.is_empty() {
        built = built.with_dom_id(row.dom_id.as_str());
    }
    if !row.badge.is_empty() {
        built = built.with_badge(row.badge.clone());
    }
    built
}

// ---- the status slot ----

/// What is overdue: check-outs past their due day and services past theirs.
#[must_use]
pub(crate) fn overdue(s: &Erp) -> (usize, usize) {
    let today = s.state.today;
    let checkouts = reports::overdue_checkouts(&s.state.book, today).len();
    let services = reports::maintenance_due(&s.state.book, today, 0)
        .iter()
        .filter(|d| d.overdue)
        .count();
    (checkouts, services)
}

/// What the status slot holds: the writes' pie and the overdue badge. The slot is the app's data:
/// nothing here is the widget's.
fn statuses(s: &Erp) -> Vec<SidebarStatus> {
    let mut out = Vec::new();
    let writing = s.state.queue.pending() + s.in_flight.len();
    let sync = if writing == 0 {
        SidebarStatus::create(t("azerp-sync"), 1.0, PieTone::Good)
            .with_text(t("azerp-sync-saved").as_str())
            .with_detail(t("azerp-sync-saved-detail").as_str())
    } else {
        SidebarStatus::create(t("azerp-sync"), 0.5, PieTone::Busy)
            .with_text(t("azerp-sync-saving").as_str())
            .with_detail(t_args("azerp-status-saving", &[("count", Arg::from(writing))]).as_str())
    };
    out.push(sync);
    let (checkouts, services) = overdue(s);
    if checkouts + services > 0 {
        out.push(
            SidebarStatus::badge(
                t("azerp-overdue"),
                (checkouts + services).to_string(),
                PieTone::Danger,
            )
            .with_detail(
                t_args(
                    "azerp-overdue-detail",
                    &[
                        ("checkouts", Arg::from(checkouts)),
                        ("services", Arg::from(services)),
                    ],
                )
                .as_str(),
            ),
        );
    }
    out
}

// ---- the quick-access buttons ----

/// Whether the action is the CSV import's page.
fn is_import(action: &ActionSpec) -> bool {
    matches!(&action.kind, ActionKind::Link(path) if path == crate::app::IMPORT)
}

/// Whether the action is the register's CSV export.
fn is_export(action: &ActionSpec) -> bool {
    matches!(&action.kind, ActionKind::Named(name) if name == "export_csv")
}

/// Whether the action makes a new record (the page's primary link).
fn is_new(action: &ActionSpec) -> bool {
    action.primary && matches!(action.kind, ActionKind::Link(_))
}

/// What the page has for the quick access: a form open over the page is the user's business, the
/// rail leaves the page's commands alone until it is closed.
fn quick_input(s: &Erp) -> nav::QuickInput {
    if s.state.form.is_some() {
        return nav::QuickInput::default();
    }
    let actions = super::page_actions(s);
    nav::QuickInput {
        has_new: actions.iter().any(is_new),
        has_import: actions.iter().any(is_import),
        has_export: actions.iter().any(is_export),
    }
}

/// The rail's quick-access buttons: CSV import, CSV export, then New nearest the thumb.
fn quick_actions(s: &Erp) -> Vec<SidebarQuickAction> {
    nav::quick_plan(quick_input(s))
        .into_iter()
        .map(|plan| {
            SidebarQuickAction::create(label(plan.label_key), plan.icon)
                .with_tag(nav::quick_tag(plan.quick))
        })
        .collect()
}

/// Runs what a quick-access button stands for: the page's own action of that kind; the key of the
/// file an export wrote, when it was one.
fn run_quick(s: &mut Erp, quick: nav::Quick) -> Option<String> {
    let actions = super::page_actions(s);
    let pick = actions.iter().find(|a| match quick {
        nav::Quick::New => is_new(a),
        nav::Quick::ImportCsv => is_import(a),
        nav::Quick::ExportCsv => is_export(a),
    });
    let kind = pick?.kind.clone();
    apply_action(s, &kind, &Params::new())
}

// ---- what the sidebar reports ----

/// Shows the page the row with `tag` stands for; `false` when the tag is none of the window's.
pub(crate) fn open_page(s: &mut Erp, tag: usize) -> bool {
    let (module, page) = nav::target(tag);
    let Some(path) = modules(s)
        .get(module)
        .and_then(|m| m.pages.get(page))
        .map(|p| p.path.clone())
    else {
        return false;
    };
    s.state.open(&path);
    println!("AZERP_PAGE {}", s.state.page);
    true
}

/// A group's title was pressed: its pages show or hide. The section's place in the expanded
/// sidebar is the group's place in [`modules`].
fn toggle_group(s: &mut Erp, section: usize, open: bool) {
    let Some(id) = modules(s).get(section).map(|m| m.id.clone()) else {
        return;
    };
    if open {
        s.open_groups.insert(id);
    } else {
        s.open_groups.remove(&id);
    }
}

/// Every report of the sidebar: a page chosen, a module's title, the toggle, Help, a
/// quick-access button.
extern "C" fn on_sidebar(mut data: RefAny, mut info: CallbackInfo, event: SidebarEvent) -> Update {
    with_erp(&mut data, &mut info, |s, info| {
        let phone = frame::phone_now(s);
        match event.kind {
            SidebarEventKind::RowClicked => {
                if open_page(s, event.tag) {
                    s.sidebar = frame::after_choice(s.sidebar, phone);
                }
            }
            SidebarEventKind::SectionToggled => toggle_group(s, event.index, event.expand),
            SidebarEventKind::StateChanged => s.sidebar = event.state,
            SidebarEventKind::HelpClicked => {
                kit::open_settings(&s.kit, Some("Shortcuts"));
                s.sidebar = frame::after_choice(s.sidebar, phone);
            }
            SidebarEventKind::QuickAction => {
                if let Some(quick) = nav::quick_of(event.tag) {
                    if let Some(key) = run_quick(s, quick) {
                        share::share_out(s, info, &key);
                    }
                }
            }
            _ => {}
        }
    })
}

#[cfg(test)]
#[path = "sidebar_test.rs"]
mod sidebar_test;
