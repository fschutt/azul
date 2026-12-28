//! The main window's sidebar (azul's `Sidebar`): the library (All notes, Pinned,
//! Trash), the notebooks as a tree, the PAGES of the shown section and the tags. What the sidebar
//! shows and what its tags mean is `nav.rs`; this file turns it into widgets and runs what the
//! sidebar reports.
//!
//! Collapsed it is the 18 px rail: the library and the top-level notebooks at the top (the
//! navigation), the quick-access buttons at the bottom - the page's formatting from
//! `azul_appkit::flow` (undo, heading, list, bold) and AzNotes' own, search and, last, nearest the
//! thumb, New page - then the status slot (a pie for the save state) and the toggle. A tap on a
//! navigation icon of the rail shows that section's pages in the open sidebar; on a phone the open
//! sidebar is a drawer that pushes the page aside, and choosing a PAGE closes it. A phone's closed
//! sidebar is the bar at the foot: while a page is open it holds what the page is written with.

use azul::{
    callbacks::SidebarOnEventCallbackType,
    prelude::*,
    widgets::{Sidebar, SidebarEvent, SidebarEventKind, SidebarQuickAction, SidebarState, SidebarSurface, SidebarToolPlace},
};
use azul_appkit::{
    flow::{self, Quick},
    form::after_choice,
    l10n::{t, t_args, Arg},
    sidebar::{self as kit_sidebar, Place},
    sidebar_rules::{Plan, Row, Section, Status as Indicator, Tone, Tool, User},
    ui as kit,
};

use crate::{
    actions::{self, Action},
    editor, ids, jobs,
    model::{NotebookNode, Query, Scope},
    nav::{self, NavTarget, OwnQuick, Shown},
    ui, ui_frame, with_state, AppState, Sheet, Status,
};

/// The formatting buttons of the rail, top to bottom (flow's: the most used last).
static FORMAT_QUICK: [Quick; 5] = [Quick::Undo, Quick::Heading, Quick::Checklist, Quick::Bullets, Quick::Bold];

/// Whether the tool with this tag stands in a phone's bar while a page is open, one for each of its four slots; the others stand in the
/// drawer.
fn in_the_bar(tag: usize) -> bool {
    matches!(Quick::of_tag(tag), Some(Quick::Undo | Quick::Checklist | Quick::Bold))
        || matches!(nav::own_quick_of(tag), Some(OwnQuick::NewPage))
}

/// Every notebook, depth first, as the plan reads it: what a click on notebook `i` names.
#[must_use]
pub(crate) fn notebook_rows(s: &AppState) -> Vec<nav::NotebookRow> {
    fn walk(nodes: &[NotebookNode], depth: usize, out: &mut Vec<nav::NotebookRow>) {
        for node in nodes {
            out.push(nav::NotebookRow {
                path: node.path.clone(),
                name: node.name.clone(),
                count: node.count,
                depth,
                has_children: !node.children.is_empty(),
            });
            walk(&node.children, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    walk(&s.library.notebook_tree(), 0, &mut out);
    out
}

/// The notes (their places in the library) the pages section lists, in its order: those of the
/// shown section, or, while something is searched for, every page that holds the words.
#[must_use]
pub(crate) fn pages_listed(s: &AppState) -> Vec<usize> {
    if s.query.search.trim().is_empty() {
        s.library.matching(&s.query)
    } else {
        s.library.matching(&Query {
            scope: Scope::All,
            ..s.query.clone()
        })
    }
}

/// The title of the pages section: where the pages are from.
fn pages_title(s: &AppState) -> String {
    if !s.query.search.trim().is_empty() {
        return t_args("aznotes-pages-search", &[("query", Arg::from(s.query.search.trim()))]);
    }
    match &s.query.scope {
        Scope::All => t("aznotes-pages-all"),
        Scope::Pinned => t("aznotes-pages-pinned"),
        Scope::Trash => t("aznotes-pages-trash"),
        Scope::Notebook(path) => t_args("aznotes-pages-in", &[("name", Arg::from(crate::model::notebook_name(path)))]),
        Scope::Tag(tag) => t_args("aznotes-pages-tagged", &[("tag", Arg::from(tag.as_str()))]),
    }
}

/// The words of the sidebar in the window's language; `listed` is how many pages the section holds.
fn words(s: &AppState, listed: usize) -> nav::Words {
    nav::Words {
        all: t("aznotes-all-notes"),
        pinned: t("aznotes-pinned"),
        trash: t("aznotes-trash"),
        notebooks: t("aznotes-notebooks"),
        tags: t("aznotes-tags"),
        pages: pages_title(s),
        no_pages: t("aznotes-no-pages"),
        more_pages: t_args("aznotes-more-pages", &[("count", Arg::from(listed.saturating_sub(nav::MAX_PAGES)))]),
    }
}

/// Which row of the sidebar the shown scope is.
fn shown_of(scope: &Scope, notebooks: &[nav::NotebookRow], tags: &[(String, usize)]) -> Shown {
    match scope {
        Scope::All => Shown::All,
        Scope::Pinned => Shown::Pinned,
        Scope::Trash => Shown::Trash,
        // a notebook that is gone (its last page moved away) is no row: the library's
        Scope::Notebook(path) => notebooks.iter().position(|n| &n.path == path).map_or(Shown::All, Shown::Notebook),
        Scope::Tag(tag) => tags
            .iter()
            .position(|(t, _)| t.eq_ignore_ascii_case(tag))
            .map_or(Shown::All, Shown::Tag),
    }
}

/// The sidebar's sections now (a callback asks for the same ones the layout drew).
#[must_use]
pub(crate) fn sections_of(s: &AppState) -> Vec<nav::NavSection> {
    let notebooks = notebook_rows(s);
    let tags = s.library.tags();
    let listed = pages_listed(s);
    // one past the limit: the plan says how many are left out
    let pages: Vec<nav::PageRow> = listed
        .iter()
        .take(nav::MAX_PAGES + 1)
        .map(|&i| {
            let note = &s.library.notes[i];
            nav::PageRow {
                title: note.shown_title(),
                pinned: note.meta.pinned,
            }
        })
        .collect();
    let open_page = s
        .open
        .as_deref()
        .and_then(|id| listed.iter().take(nav::MAX_PAGES).position(|&i| s.library.notes[i].id == id));
    let counts = s.library.counts();
    nav::plan(&nav::NavInput {
        words: &words(s, listed.len()),
        counts: (counts.all, counts.pinned, counts.trash),
        notebooks: &notebooks,
        tags: &tags,
        shown: shown_of(&s.query.scope, &notebooks, &tags),
        pages: &pages,
        open_page,
        expanded: &s.nav.expanded,
        groups_open: s.nav.groups_open,
        phone: s.phone,
    })
}

/// The sidebar of the window now: the app's plan, built by the one builder of the Azlin apps (`azul_appkit::sidebar`).
pub(crate) fn sidebar(s: &AppState, app: &RefAny) -> Sidebar {
    let plan = Plan {
        label: "aznotes-notebooks-pages".to_string(),
        dom_id: ids::SIDEBAR.as_str().to_string(),
        sections: sections_of(s).iter().map(|plan| section(plan, !writes_on_a_phone(s))).collect(),
        // the page's formatting buttons are the flow editor's own widgets (`flow::quick_access`), which a plan cannot say: all the
        // rail's buttons are added below
        tools: Vec::new(),
        statuses: statuses(s),
        // the page of the keys: a phone has no keyboard to name them for
        help: if s.phone { String::new() } else { "aznotes-help".to_string() },
        user: User::default(),
    };
    let place = Place { state: s.sidebar, form: s.form, surface: SidebarSurface::Theme };
    kit_sidebar::build(&plan, &place, app, on_sidebar as SidebarOnEventCallbackType).with_quick_access(quick_actions(s))
}

/// Whether a page is open on a phone: the bar at its foot then holds what the page is written with, and the library stands in the drawer.
fn writes_on_a_phone(s: &AppState) -> bool {
    s.phone && s.open.is_some()
}

/// A section of the app's plan as a section of the sidebar's. `closed`: its rows stand in the closed sidebar too, where the plan says so.
fn section(plan: &nav::NavSection, closed: bool) -> Section {
    let rows = plan.rows.iter().map(|plan| Row { in_rail: plan.in_rail && closed, ..row(plan) }).collect();
    // a title row opens and closes its section; the library has none (`open` is `None`)
    Section { title: plan.title.clone(), rows, open: plan.open, ..Section::default() }
}

/// A row of the app's plan as a row of the sidebar's.
fn row(row: &nav::NavRow) -> Row {
    Row {
        tag: row.tag,
        depth: row.depth,
        label: row.label.clone(),
        icon: row.icon,
        badge: row.badge.clone(),
        disclosure: row.disclosure,
        selected: row.selected,
        in_rail: row.in_rail,
        ..Row::default()
    }
}

// ---- the status slot ----

/// The pie of the save state: how far it is and what that means.
#[must_use]
pub(crate) fn save_pie(status: &Status) -> (f32, Tone) {
    match status {
        Status::Idle | Status::Saved => (1.0, Tone::Good),
        Status::Editing | Status::Saving => (0.5, Tone::Busy),
        Status::Error(_) => (1.0, Tone::Danger),
    }
}

/// What the window shows of the pages around the text: the sidebar's rows, the open page's title, the save state, the notice.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Around {
    sections: Vec<nav::NavSection>,
    title: Option<String>,
    pie: (f32, Tone),
    notice: String,
}

/// [`Around`] as the state has it now.
pub(crate) fn around(s: &AppState) -> Around {
    Around {
        sections: sections_of(s),
        title: s.open_note().map(crate::model::Note::shown_title),
        pie: save_pie(&s.status),
        notice: s.notice.clone(),
    }
}

/// Whether the window shows something else around the text than the state has.
pub(crate) fn is_outdated(s: &AppState) -> bool {
    s.around.as_ref() != Some(&around(s))
}

/// [`is_outdated`] but for the save state: while a person types on, only what a click means has to be right (a row
/// is chosen by its place).
pub(crate) fn has_other_rows(s: &AppState) -> bool {
    let now = around(s);
    s.around.as_ref().is_none_or(|shown| Around { pie: now.pie, ..shown.clone() } != now)
}

/// What the status slot holds: the save state's pie. The slot is the app's data: nothing here is the
/// widget's.
fn statuses(s: &AppState) -> Vec<Indicator> {
    let (fraction, tone) = save_pie(&s.status);
    let line = match &s.status {
        Status::Idle => t("aznotes-status-saved"),
        other => other.label(),
    };
    // the state is its own name: "Saved", "Saving..."
    vec![Indicator::pie(line.clone(), fraction, tone).with_detail(line)]
}

// ---- the quick-access buttons ----

/// The rail's buttons of AzNotes' own: search and, last, nearest the thumb, New page.
fn own_tools() -> Vec<Tool> {
    nav::OWN_QUICK
        .iter()
        .map(|&own| {
            let (text, icon) = match own {
                OwnQuick::Search => ("aznotes-search-pages", "search"),
                OwnQuick::NewPage => ("aznotes-new-page", "note_add"),
            };
            Tool::plain(nav::own_quick_tag(own), text, icon)
        })
        .collect()
}

/// The rail's buttons: the page's formatting (azlin-appkit's flow editor: their state is the caret's;
/// all of them wait while no page is open), then AzNotes' own - search and, last, nearest the thumb,
/// New page.
fn quick_actions(s: &AppState) -> Vec<SidebarQuickAction> {
    let editor = s.open.as_ref().map(|_| &s.editor);
    let mut out = flow::quick_access(editor, &flow::with_redo(&FORMAT_QUICK, flow::quick_state(Quick::Redo, editor)));
    out.extend(kit_sidebar::tools(&own_tools()));
    if writes_on_a_phone(s) {
        for tool in &mut out {
            tool.place = if in_the_bar(tool.tag) { SidebarToolPlace::Rail } else { SidebarToolPlace::Zone };
        }
    }
    out
}

// ---- what the sidebar reports ----

/// The scope a library row, a notebook or a tag stands for; `None` for a page or a row that is gone.
fn scope_of(s: &AppState, target: NavTarget) -> Option<Scope> {
    match target {
        NavTarget::All => Some(Scope::All),
        NavTarget::Pinned => Some(Scope::Pinned),
        NavTarget::Trash => Some(Scope::Trash),
        NavTarget::Notebook(i) => notebook_rows(s).get(i).map(|n| Scope::Notebook(n.path.clone())),
        NavTarget::Tag(i) => s.library.tags().get(i).map(|(tag, _)| Scope::Tag(tag.clone())),
        NavTarget::Page(_) => None,
    }
}

/// The id of the page at place `i` of the pages the section lists.
fn page_id(s: &AppState, i: usize) -> Option<String> {
    pages_listed(s).get(i).map(|&n| s.library.notes[n].id.clone())
}

/// Every report of the sidebar: a row, a triangle, a section's title, the toggle, Help, a
/// quick-access button, a long press on a page.
extern "C" fn on_sidebar(mut data: RefAny, mut info: CallbackInfo, event: SidebarEvent) -> Update {
    with_state(&mut data, &mut info, |s, info, app| {
        let phone = ui_frame::phone_now(s);
        match event.kind {
            SidebarEventKind::RowClicked => match nav::target_of(event.tag) {
                Some(NavTarget::Page(i)) => {
                    let Some(id) = page_id(s, i) else {
                        return Update::DoNothing;
                    };
                    // a page is chosen to be read: File's page (the settings) gives way
                    kit::close_settings(&s.kit);
                    jobs::open_note(info, app, s, &id);
                    s.notice.clear();
                    // the page is what the phone shows now: the drawer gives way to it
                    s.sidebar = after_choice(s.sidebar, phone);
                }
                Some(target) => {
                    let Some(scope) = scope_of(s, target) else {
                        return Update::DoNothing;
                    };
                    s.query.search.clear();
                    println!("AZNOTES_SCOPE {}", scope.label());
                    ui::show_scope(info, app, s, scope);
                    // a phone's drawer shows the chosen section's pages now: the notebooks fold away
                    if phone {
                        s.nav.groups_open[0] = false;
                    }
                    // an icon of the rail asks for the pages of its section: the sidebar opens to show them
                    if s.sidebar == SidebarState::Rail {
                        s.sidebar = SidebarState::Expanded;
                    }
                }
                None => return Update::DoNothing,
            },
            SidebarEventKind::RowToggled => {
                let Some(NavTarget::Notebook(i)) = nav::target_of(event.tag) else {
                    return Update::DoNothing;
                };
                let Some(path) = notebook_rows(s).get(i).map(|n| n.path.clone()) else {
                    return Update::DoNothing;
                };
                if event.expand {
                    s.nav.expanded.insert(path);
                } else {
                    s.nav.expanded.remove(&path);
                }
            }
            SidebarEventKind::SectionToggled => {
                let Some(group) = nav::group_of(&sections_of(s), event.index) else {
                    return Update::DoNothing;
                };
                s.nav.groups_open[group] = event.expand;
            }
            // the toggle, the 16 px handle, a swipe from the rail, a tap on the pushed-aside page
            SidebarEventKind::StateChanged => s.sidebar = event.state,
            SidebarEventKind::HelpClicked => {
                kit::open_settings(&s.kit, Some("Shortcuts"));
                println!("AZNOTES_SCREEN settings");
                s.sidebar = after_choice(s.sidebar, phone);
            }
            SidebarEventKind::QuickAction => {
                // the page's formatting (azlin-appkit's flow editor), else a button of AzNotes' own
                if let Some(quick) = Quick::of_tag(event.tag) {
                    if s.open.is_none() {
                        return Update::DoNothing;
                    }
                    editor::run_quick(s, info, quick);
                    return Update::RefreshDom;
                }
                match nav::own_quick_of(event.tag) {
                    Some(OwnQuick::Search) => return actions::run_on(s, info, app, Action::Palette),
                    Some(OwnQuick::NewPage) => return actions::run_on(s, info, app, Action::NewPage),
                    None => return Update::DoNothing,
                }
            }
            // a long press on a page: the page opens and the phone's sheet offers what to do with it
            SidebarEventKind::RowLongPressed => {
                if !phone {
                    return Update::DoNothing;
                }
                match nav::target_of(event.tag) {
                    Some(NavTarget::Page(i)) => {
                        let Some(id) = page_id(s, i) else {
                            return Update::DoNothing;
                        };
                        jobs::open_note(info, app, s, &id);
                        s.sheet = Some(Sheet::Page(id));
                    }
                    // a notebook: its sheet offers a new notebook inside it, a new name and the Trash
                    Some(NavTarget::Notebook(i)) => {
                        let Some(path) = notebook_rows(s).get(i).map(|n| n.path.clone()) else {
                            return Update::DoNothing;
                        };
                        s.sheet = Some(Sheet::Notebook(path));
                    }
                    _ => return Update::DoNothing,
                }
            }
            // a right click on a page of a desktop's sidebar: the page opens and the menu offers what a long press offers a phone
            SidebarEventKind::RowMenuRequested => {
                if phone {
                    return Update::DoNothing;
                }
                match nav::target_of(event.tag) {
                    Some(NavTarget::Page(i)) => {
                        let Some(id) = page_id(s, i) else {
                            return Update::DoNothing;
                        };
                        jobs::open_note(info, app, s, &id);
                        let (trashed, pinned) = s.library.get(&id).map_or((false, false), |note| (note.is_trashed(), note.meta.pinned));
                        info.open_menu(azul::menu::Menu::create(crate::ui_sheet::page_menu_items(app, trashed, pinned)));
                    }
                    Some(NavTarget::Notebook(i)) => {
                        let Some(path) = notebook_rows(s).get(i).map(|n| n.path.clone()) else {
                            return Update::DoNothing;
                        };
                        info.open_menu(azul::menu::Menu::create(crate::ui_sheet::notebook_menu_items(app, &path)));
                    }
                    _ => return Update::DoNothing,
                }
            }
            // nothing here is dragged onto a row (a page moves by Move to...): no row takes a drop; the tools zone is not used
            SidebarEventKind::RowDropped
            | SidebarEventKind::RowStatusClicked
            | SidebarEventKind::RowCollabToggled
            | SidebarEventKind::ToolGroupToggled
            | SidebarEventKind::UserSettingsClicked
            | SidebarEventKind::UserSignOutClicked => {
                return Update::DoNothing;
            }
        }
        Update::RefreshDom
    })
}

#[cfg(test)]
#[path = "ui_sidebar_test.rs"]
mod ui_sidebar_test;
