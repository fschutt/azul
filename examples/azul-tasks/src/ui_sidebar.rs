//! The main window's sidebar (azul's `Sidebar`): a search field and "New list" in its header, the
//! smart lists (Today, Upcoming, Scheduled, Flagged, All, Completed), the user's lists in their groups
//! and the tags, each with its count. What the sidebar shows and what its tags mean is `nav.rs`; this
//! file turns it into widgets and runs what the sidebar reports.
//!
//! Collapsed it is the 18 px rail: the smart lists, the lists and the groups as the navigation icons at
//! the top (a list's icon wears its color), the quick-access buttons at the bottom - search, flag,
//! complete and, last, nearest the thumb, New task - then the status slot (a pie for the save state, a
//! badge for the overdue tasks) and the toggle. On a phone the open sidebar is a drawer that pushes the
//! list aside, and choosing a list closes it.

use azul::{
    callbacks::{ButtonOnClickCallbackType, SidebarOnEventCallbackType},
    css::ColorU,
    prelude::*,
    widgets::{
        Sidebar, SidebarEvent, SidebarEventKind, SidebarQuickAction, SidebarQuickState, SidebarRow, SidebarSection,
        SidebarState, SidebarSurface,
    },
};
use azul_appkit::{
    command_bar::command_bar,
    form::after_choice,
    l10n::{label, t},
};
use chrono::NaiveDateTime;

use crate::{
    chrome::{self, Command},
    ids,
    nav::{self, NavTarget, QuickState},
    state::Tasks,
    ui_status, with_tasks,
    views::{self, NavEntry, Smart, View},
};

/// What a smart list counts: the open tasks it holds; Completed shows none (it only grows).
fn smart_input(s: &Tasks, smart: Smart, today: chrono::NaiveDate) -> nav::SmartInput {
    nav::SmartInput {
        label: smart.label(),
        icon: smart.icon(),
        count: if smart == Smart::Completed {
            0
        } else {
            views::smart_count(smart, &s.tasks, today)
        },
    }
}

/// Every list and group as the plan reads them, in the order the app keeps them; `dark` picks the
/// color a list's icon wears.
fn list_entries(s: &Tasks, dark: bool) -> Vec<nav::ListEntry> {
    let input = |i: usize| {
        let list = &s.lists[i];
        nav::ListInput {
            index: i,
            name: list.name.clone(),
            open: views::list_count(&list.id, &s.tasks),
            color: list.color.hex(dark).to_string(),
        }
    };
    views::nav_entries(&s.lists)
        .into_iter()
        .map(|entry| match entry {
            NavEntry::List(i) => nav::ListEntry::List(input(i)),
            NavEntry::Group { name, lists } => {
                let members: Vec<nav::ListInput> = lists.iter().map(|&i| input(i)).collect();
                let open = members.iter().map(|m| m.open).sum();
                nav::ListEntry::Group { name, open, members }
            }
        })
        .collect()
}

/// Which row of the sidebar the shown view is.
fn shown_of(s: &Tasks, tags: &[(String, usize)]) -> nav::Shown {
    match &s.view {
        View::Smart(smart) => nav::Shown::Smart(Smart::ALL.iter().position(|x| x == smart).unwrap_or(0)),
        View::List(id) => s.list_index(id).map_or(nav::Shown::Search, nav::Shown::List),
        View::Tag(tag) => tags
            .iter()
            .position(|(t, _)| t.eq_ignore_ascii_case(tag))
            .map_or(nav::Shown::Search, nav::Shown::Tag),
        View::Search(_) => nav::Shown::Search,
    }
}

/// The sidebar's sections now (a callback asks for the same ones the layout drew).
#[must_use]
pub fn sections_of(s: &Tasks, now: NaiveDateTime, dark: bool) -> Vec<nav::NavSection> {
    let today = now.date();
    let smart: Vec<nav::SmartInput> = Smart::ALL.iter().map(|&smart| smart_input(s, smart, today)).collect();
    let lists = list_entries(s, dark);
    let tags = views::tags(&s.tasks);
    let shown = shown_of(s, &tags);
    let words = nav::Words {
        smart_lists: t("aztasks-smart-lists"),
        lists: t("aztasks-my-lists"),
        tags: t("aztasks-tags"),
    };
    nav::plan(&nav::NavInput {
        words: &words,
        smart: &smart,
        lists: &lists,
        tags: &tags,
        shown,
        folded: &s.folded_groups,
        groups_open: s.nav_open,
    })
}

/// The sidebar of the window now.
pub fn sidebar(s: &Tasks, app: &RefAny, now: NaiveDateTime, dark: bool, window_width: f32) -> Sidebar {
    let sections: Vec<SidebarSection> = sections_of(s, now, dark).iter().map(section).collect();
    let mut sidebar = Sidebar::create()
        .with_header(header(s, app, window_width))
        .with_sections(sections)
        .with_quick_access(quick_actions(s))
        .with_help(label("aztasks-help"))
        .with_label(label("aztasks-lists"))
        .with_state(s.sidebar)
        .with_surface(SidebarSurface::Theme)
        .with_form(s.form)
        .with_dom_id(ids::SIDEBAR)
        .with_on_event(app.clone(), on_sidebar as SidebarOnEventCallbackType);
    for status in ui_status::statuses(s, app, now) {
        sidebar = sidebar.with_status(status);
    }
    sidebar
}

/// A section of the plan as a section of the sidebar.
fn section(plan: &nav::NavSection) -> SidebarSection {
    SidebarSection::create(plan.title.as_str())
        .with_rows(plan.rows.iter().map(sidebar_row).collect::<Vec<_>>())
        .with_collapsible(plan.open)
}

/// A row of the plan as a row of the sidebar.
fn sidebar_row(row: &nav::NavRow) -> SidebarRow {
    let mut built = SidebarRow::create(row.label.as_str())
        .with_tag(row.tag)
        .with_depth(row.depth)
        .with_selected(row.selected)
        .with_in_rail(row.in_rail)
        // a list, a tag and the smart lists that date, flag or complete take tasks dropped on them (`nav::drop_effect`)
        .with_accepts_drops(nav::accepts_drops(row.tag));
    if !row.icon.is_empty() {
        built = built.with_icon(row.icon);
    }
    if !row.badge.is_empty() {
        built = built.with_badge(row.badge.as_str());
    }
    if let Some(open) = row.disclosure {
        built = built.with_disclosure(open);
    }
    if let Some((r, g, b)) = row.tint {
        built = built.with_tint(ColorU::rgb(r, g, b));
    }
    built
}

// ---- the header: the bar and New list ----

/// The bar (the search over the tasks and the commands, azul-appkit's `command_bar`) and "New list", over the
/// rows (the rail drops the header). The bar stands here until the Home band has a third row for it.
fn header(s: &Tasks, app: &RefAny, window_width: f32) -> Dom {
    let new_list = Button::create(label("aztasks-cmd-new-list"))
        .with_icon("playlist_add")
        .with_on_click(app.clone(), on_new_list as ButtonOnClickCallbackType)
        .dom()
        .with_id(ids::NEW_LIST);
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; padding: 8px; gap: 6px;")
        .with_child(command_bar::<Tasks>(app, s, window_width))
        .with_child(new_list)
}

extern "C" fn on_new_list(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_tasks(&mut data, &mut info, |info, app, s| chrome::run(info, app, s, Command::NewList))
}

// ---- the quick-access buttons ----

/// The rail's buttons: search, flag, complete and, last, nearest the thumb, New task. Flag and Complete
/// act on the selected task and wait while none is selected.
fn quick_actions(s: &Tasks) -> Vec<SidebarQuickAction> {
    let one = s.selected_task();
    let plan = nav::quick_plan(nav::QuickInput {
        selected: one.is_some(),
        flagged: one.is_some_and(|t| t.flagged),
        done: one.is_some_and(|t| t.is_done()),
    });
    plan.into_iter()
        .map(|button| {
            SidebarQuickAction::create(label(button.label), button.icon)
                .with_tag(nav::quick_tag(button.quick))
                .with_state(match button.state {
                    QuickState::Plain => SidebarQuickState::Plain,
                    QuickState::Off => SidebarQuickState::Off,
                    QuickState::On => SidebarQuickState::On,
                    QuickState::Disabled => SidebarQuickState::Disabled,
                })
        })
        .collect()
}

// ---- what the sidebar reports ----

/// The name of the group at place `k` of the groups as listed now.
fn group_name(s: &Tasks, k: usize) -> Option<String> {
    views::nav_entries(&s.lists)
        .into_iter()
        .filter_map(|entry| match entry {
            NavEntry::Group { name, .. } => Some(name),
            NavEntry::List(_) => None,
        })
        .nth(k)
}

/// Every report of the sidebar: a row, a triangle, a section's title, the toggle, Help, a
/// quick-access button.
extern "C" fn on_sidebar(mut data: RefAny, mut info: CallbackInfo, event: SidebarEvent) -> Update {
    with_tasks(&mut data, &mut info, |info, app, s| {
        let phone = s.phone;
        match event.kind {
            SidebarEventKind::RowClicked => match nav::target_of(event.tag) {
                Some(NavTarget::Smart(i)) => {
                    if let Some(&smart) = Smart::ALL.get(i) {
                        s.search.clear();
                        s.show(View::Smart(smart));
                        s.sidebar = after_choice(s.sidebar, phone);
                    }
                }
                Some(NavTarget::List(i)) => {
                    if let Some(list) = s.lists.get(i) {
                        let id = list.id.clone();
                        s.search.clear();
                        s.show(View::List(id));
                        s.sidebar = after_choice(s.sidebar, phone);
                    }
                }
                Some(NavTarget::Tag(i)) => {
                    if let Some((tag, _)) = views::tags(&s.tasks).get(i).cloned() {
                        s.search.clear();
                        s.show(View::Tag(tag));
                        s.sidebar = after_choice(s.sidebar, phone);
                    }
                }
                // a group folds and unfolds; its button of the rail opens the sidebar to show the
                // lists in it
                Some(NavTarget::Group(k)) => {
                    if let Some(name) = group_name(s, k) {
                        if s.sidebar == SidebarState::Rail {
                            s.folded_groups.remove(&name);
                            s.sidebar = SidebarState::Expanded;
                        } else if !s.folded_groups.remove(&name) {
                            s.folded_groups.insert(name);
                        }
                    }
                }
                None => {}
            },
            SidebarEventKind::RowToggled => {
                if let Some(NavTarget::Group(k)) = nav::target_of(event.tag) {
                    if let Some(name) = group_name(s, k) {
                        if event.expand {
                            s.folded_groups.remove(&name);
                        } else {
                            s.folded_groups.insert(name);
                        }
                    }
                }
            }
            SidebarEventKind::SectionToggled => {
                let sections = sections_of(s, crate::state::now(), false);
                if let Some(group) = nav::group_of(&sections, event.index) {
                    s.nav_open[group] = event.expand;
                }
            }
            // the toggle, the 16 px handle, a swipe from the rail, a tap on the pushed-aside list
            SidebarEventKind::StateChanged => s.sidebar = event.state,
            SidebarEventKind::HelpClicked => {
                chrome::run(info, app, s, Command::Shortcuts);
                s.sidebar = after_choice(s.sidebar, phone);
            }
            SidebarEventKind::QuickAction => match nav::quick_of(event.tag) {
                Some(nav::Quick::Search) => chrome::run(info, app, s, Command::Search),
                Some(nav::Quick::Flag) => chrome::run(info, app, s, Command::Flag),
                Some(nav::Quick::Complete) => chrome::run(info, app, s, Command::Complete),
                Some(nav::Quick::NewTask) => chrome::run(info, app, s, Command::NewTask),
                None => {}
            },
            // tasks dropped on a row: what the row stands for happens to them (`nav::drop_effect`)
            SidebarEventKind::RowDropped => {
                let effect = nav::drop_effect(nav::target_of(event.tag));
                let moves = s.apply_drop(effect, crate::state::now());
                crate::jobs::move_files(info, app, s, moves);
            }
            SidebarEventKind::RowLongPressed
            | SidebarEventKind::RowMenuRequested
            | SidebarEventKind::RowStatusClicked
            | SidebarEventKind::RowCollabToggled
            | SidebarEventKind::ToolGroupToggled => {}
        }
    })
}

#[cfg(test)]
#[path = "ui_sidebar_test.rs"]
mod ui_sidebar_test;
