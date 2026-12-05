//! The main window's sidebar (azul's `Sidebar`): a search field, the library (All notes, Pinned,
//! Trash), the notebooks as a tree, the PAGES of the shown section and the tags. What the sidebar
//! shows and what its tags mean is `nav.rs`; this file turns it into widgets and runs what the
//! sidebar reports.
//!
//! Collapsed it is the 18 px rail: the library and the top-level notebooks at the top (the
//! navigation), the quick-access buttons at the bottom - the page's formatting from
//! `azul_appkit::flow` (undo, heading, list, bold) and AzNotes' own, search and, last, nearest the
//! thumb, New page - then the status slot (a pie for the save state) and the toggle. A tap on a
//! navigation icon of the rail shows that section's pages in the open sidebar; on a phone the open
//! sidebar is a drawer that pushes the page aside, and choosing a PAGE closes it.

use azul::{
    callbacks::{SidebarOnEventCallbackType, TextInputOnTextInputCallbackType},
    prelude::*,
    widgets::{
        OnTextInputReturn, PieTone, Sidebar, SidebarEvent, SidebarEventKind, SidebarQuickAction, SidebarRow,
        SidebarSection, SidebarState, SidebarStatus, SidebarSurface, TextInput, TextInputState, TextInputValid,
    },
};
use azul_appkit::{
    flow::{self, Quick},
    form::after_choice,
    l10n::{label, t, t_args, Arg},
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
                title: note.display_title().to_string(),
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
    })
}

/// The sidebar of the window now.
pub(crate) fn sidebar(s: &AppState, app: &RefAny) -> Sidebar {
    let sections: Vec<SidebarSection> = sections_of(s).iter().map(section).collect();
    let mut sidebar = Sidebar::create()
        .with_header(search_header(s, app))
        .with_sections(sections)
        .with_quick_access(quick_actions(s))
        .with_help(label("aznotes-help"))
        .with_label(label("aznotes-notebooks-pages"))
        .with_state(s.sidebar)
        .with_surface(SidebarSurface::Theme)
        .with_form(s.form)
        .with_dom_id(ids::SIDEBAR)
        .with_on_event(app.clone(), on_sidebar as SidebarOnEventCallbackType);
    for status in statuses(s) {
        sidebar = sidebar.with_status(status);
    }
    sidebar
}

/// A section of the plan as a section of the sidebar.
fn section(plan: &nav::NavSection) -> SidebarSection {
    let mut built = SidebarSection::create(plan.title.as_str())
        .with_rows(plan.rows.iter().map(sidebar_row).collect::<Vec<_>>());
    // a title row opens and closes its section; the library has none
    if let Some(open) = plan.open {
        built = built.with_collapsible(open);
    }
    built
}

/// A row of the plan as a row of the sidebar.
fn sidebar_row(row: &nav::NavRow) -> SidebarRow {
    let mut built = SidebarRow::create(row.label.as_str())
        .with_tag(row.tag)
        .with_depth(row.depth)
        .with_selected(row.selected)
        .with_in_rail(row.in_rail);
    if !row.icon.is_empty() {
        built = built.with_icon(row.icon);
    }
    if !row.badge.is_empty() {
        built = built.with_badge(row.badge.as_str());
    }
    if let Some(open) = row.disclosure {
        built = built.with_disclosure(open);
    }
    built
}

// ---- the search field in the sidebar's header ----

/// The search over the pages: the field over the rows, so that a phone's drawer holds it with its
/// results (the rail drops the header).
fn search_header(s: &AppState, app: &RefAny) -> Dom {
    TextInput::create_search()
        .with_text(s.query.search.as_str())
        .with_placeholder(label("aznotes-search"))
        .with_accessibility_name(label("aznotes-search"))
        .with_on_text_input(app.clone(), on_search as TextInputOnTextInputCallbackType)
        .dom()
        .with_id(ids::SEARCH)
        .with_css("margin: 4px 8px 8px 8px;")
}

/// The search field changed: the pages the sidebar lists follow it.
extern "C" fn on_search(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let text = state.get_text().as_str().to_string();
    let update = with_state(&mut data, &mut info, |s, _, _| {
        s.query.search = text;
        Update::RefreshDom
    });
    OnTextInputReturn {
        update,
        valid: TextInputValid::Yes,
    }
}

// ---- the status slot ----

/// The pie of the save state: how far it is and what that means.
#[must_use]
pub(crate) fn save_pie(status: &Status) -> (f32, PieTone) {
    match status {
        Status::Idle | Status::Saved => (1.0, PieTone::Good),
        Status::Editing | Status::Saving => (0.5, PieTone::Busy),
        Status::Error(_) => (1.0, PieTone::Danger),
    }
}

/// What the status slot holds: the save state's pie. The slot is the app's data: nothing here is the
/// widget's.
fn statuses(s: &AppState) -> Vec<SidebarStatus> {
    let (fraction, tone) = save_pie(&s.status);
    let line = match &s.status {
        Status::Idle => t("aznotes-status-saved"),
        other => other.label(),
    };
    vec![SidebarStatus::create(t("aznotes-status-save"), fraction, tone)
        .with_text(line.as_str())
        .with_detail(line.as_str())]
}

// ---- the quick-access buttons ----

/// The rail's buttons: the page's formatting (azul-appkit's flow editor: their state is the caret's;
/// all of them wait while no page is open), then AzNotes' own - search and, last, nearest the thumb,
/// New page.
fn quick_actions(s: &AppState) -> Vec<SidebarQuickAction> {
    let editor = s.open.as_ref().map(|_| &s.editor);
    let mut out = flow::quick_access(editor, &FORMAT_QUICK);
    for &own in &nav::OWN_QUICK {
        let (text, icon) = match own {
            OwnQuick::Search => ("aznotes-search-pages", "search"),
            OwnQuick::NewPage => ("aznotes-new-page", "note_add"),
        };
        out.push(SidebarQuickAction::create(label(text), icon).with_tag(nav::own_quick_tag(own)));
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
                // the page's formatting (azul-appkit's flow editor), else a button of AzNotes' own
                if let Some(quick) = Quick::of_tag(event.tag) {
                    if s.open.is_none() {
                        return Update::DoNothing;
                    }
                    editor::run_quick(s, info, quick);
                    return Update::RefreshDom;
                }
                match nav::own_quick_of(event.tag) {
                    Some(OwnQuick::Search) => return actions::run_on(s, info, app, Action::ShowSidebar),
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
                        let trashed = s.library.get(&id).is_some_and(crate::model::Note::is_trashed);
                        info.open_menu(azul::menu::Menu::create(crate::ui_sheet::page_menu_items(app, trashed)));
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
            // nothing here is dragged onto a row (a page moves by Move to...): no row takes a drop
            SidebarEventKind::RowDropped | SidebarEventKind::RowStatusClicked | SidebarEventKind::RowCollabToggled => {
                return Update::DoNothing;
            }
        }
        Update::RefreshDom
    })
}

#[cfg(test)]
#[path = "ui_sidebar_test.rs"]
mod ui_sidebar_test;
