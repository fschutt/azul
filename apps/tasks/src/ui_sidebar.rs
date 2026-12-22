//! The main window's sidebar (azul's `Sidebar`): the smart lists (Today, Upcoming, Scheduled, Flagged,
//! All, Completed), the user's lists in their groups with the row "New list" last, and the tags, each
//! with its count. What the sidebar shows and what its tags mean is `nav.rs`; this
//! file turns it into widgets and runs what the sidebar reports.
//!
//! Collapsed it is the 18 px rail: the smart lists, the lists and the groups as the navigation icons at
//! the top (a list's icon wears its color), the quick-access buttons at the bottom - search, flag,
//! complete and, last, nearest the thumb, New task - then the status slot (a pie for the save state, a
//! badge for the overdue tasks) and the toggle. On a phone the open sidebar is a drawer that pushes the
//! list aside, and choosing a list closes it.

use azul::{
    callbacks::SidebarOnEventCallbackType,
    prelude::*,
    widgets::{Sidebar, SidebarEvent, SidebarEventKind, SidebarState, SidebarSurface},
};
use azul_appkit::{
    form::after_choice,
    l10n::t,
    sidebar::{self as kit_sidebar, Place},
    sidebar_rules::{Plan, Row, Section, Tool, ToolState, User},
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
        new_list: t("aztasks-cmd-new-list"),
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

/// The sidebar of the window now: the app's plan, built by the one builder of the Azlin apps (`azul_appkit::sidebar`).
pub fn sidebar(s: &Tasks, app: &RefAny, now: NaiveDateTime, dark: bool) -> Sidebar {
    let plan = Plan {
        label: "aztasks-lists".to_string(),
        dom_id: ids::SIDEBAR.as_str().to_string(),
        sections: sections_of(s, now, dark).iter().map(section).collect(),
        tools: tools(s),
        // the save pie of a failed write holds a popover (a `Dom`), which a plan's status cannot say: the statuses are added below
        statuses: Vec::new(),
        // (Help is the page of the keys: a phone has none)
        help: if s.phone { String::new() } else { "aztasks-help".to_string() },
        user: User::default(),
    };
    let place = Place { state: s.sidebar, form: s.form, surface: SidebarSurface::Theme };
    let mut sidebar = kit_sidebar::build(&plan, &place, app, on_sidebar as SidebarOnEventCallbackType);
    for status in ui_status::statuses(s, app, now) {
        sidebar = sidebar.with_status(status);
    }
    sidebar
}

/// A section of the app's plan as a section of the sidebar's.
fn section(plan: &nav::NavSection) -> Section {
    Section::folding(plan.title.as_str(), plan.rows.iter().map(row).collect(), plan.open)
}

/// A row of the app's plan as a row of the sidebar's.
fn row(row: &nav::NavRow) -> Row {
    // the last row of the lists is a command at the foot of them, not a list: its label is in the ink of the icons
    let new_list = nav::target_of(row.tag) == Some(NavTarget::NewList);
    Row {
        tag: row.tag,
        depth: row.depth,
        label: row.label.clone(),
        icon: row.icon,
        badge: row.badge.clone(),
        dom_id: if new_list { ids::NEW_LIST.as_str().to_string() } else { String::new() },
        disclosure: row.disclosure,
        selected: row.selected,
        in_rail: row.in_rail,
        tint: row.tint,
        // a list, a tag and the smart lists that date, flag or complete take tasks dropped on them (`nav::drop_effect`)
        accepts_drops: nav::accepts_drops(row.tag),
        quiet: new_list,
        ..Row::default()
    }
}

// ---- the quick-access buttons ----

/// The rail's buttons: search, flag, complete and, last, nearest the thumb, New task. Flag and Complete
/// act on the selected task and wait while none is selected.
fn tools(s: &Tasks) -> Vec<Tool> {
    let one = s.selected_task();
    let plan = nav::quick_plan(nav::QuickInput {
        selected: one.is_some(),
        flagged: one.is_some_and(|t| t.flagged),
        done: one.is_some_and(|t| t.is_done()),
    });
    plan.into_iter()
        .map(|button| {
            Tool::plain(nav::quick_tag(button.quick), button.label, button.icon).in_state(match button.state {
                QuickState::Plain => ToolState::Plain,
                QuickState::Off => ToolState::Off,
                QuickState::On => ToolState::On,
                QuickState::Disabled => ToolState::Disabled,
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
                // the last row of the lists makes a list (it closes a phone's drawer itself)
                Some(NavTarget::NewList) => chrome::run(info, app, s, Command::NewList),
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
            | SidebarEventKind::ToolGroupToggled
            | SidebarEventKind::UserSettingsClicked
            | SidebarEventKind::UserSignOutClicked => {}
        }
    })
}

#[cfg(test)]
#[path = "ui_sidebar_test.rs"]
mod ui_sidebar_test;
