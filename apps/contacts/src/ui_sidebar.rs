//! The window's sidebar (azul's `Sidebar`): the address books - All contacts, Favorites, Possible
//! duplicates and Recently added, each with its count - and the groups with their members. What the
//! sidebar shows and what its tags mean is `nav.rs`; this file turns it into widgets and runs what
//! the sidebar reports.
//!
//! Collapsed it is the 18 px rail: the smart lists as navigation icons at the top, the quick-access
//! buttons (Call, Edit and New contact last, nearest the thumb) at the bottom and the toggle. On a phone the drawer pushes the
//! window aside, and choosing a list closes it.

use azul::{
    callbacks::SidebarOnEventCallbackType,
    prelude::*,
    widgets::{Sidebar, SidebarEvent, SidebarEventKind, SidebarSurface},
};
use azul_appkit::{
    l10n::t,
    sidebar::{self as kit_sidebar, Place},
    sidebar_rules::{Plan, Row, Section, Tool, ToolState, User},
    ui as kit,
};

use crate::{
    actions::{self, Action},
    book, ids,
    nav::{self, NavRow, NavTarget, Quick, QuickState, Shown},
    ui::{self, ContactsApp, Facts, Reading},
};

/// The sidebar of the window now: the app's plan, built by the one builder of the Azlin apps (`azul_appkit::sidebar`).
pub(crate) fn sidebar(s: &ContactsApp, app: &RefAny, facts: &Facts) -> Sidebar {
    let place = Place { state: s.sidebar, form: s.form, surface: SidebarSurface::Theme };
    kit_sidebar::build(&plan(s, facts), &place, app, on_sidebar as SidebarOnEventCallbackType)
}

/// What the sidebar holds.
fn plan(s: &ContactsApp, facts: &Facts) -> Plan {
    let words = nav::Words {
        address_books: t("azcontacts-address-books"),
        groups: t("azcontacts-groups"),
        all: t("azcontacts-all-contacts"),
        favorites: t("azcontacts-favorites"),
        duplicates: t("azcontacts-possible-duplicates"),
        recent: t("azcontacts-recently-added"),
    };
    let sections = nav::plan(&nav::NavInput {
        words: &words,
        counts: facts.counts,
        groups: &facts.groups,
        shown: &s.shown,
        merge_open: matches!(s.reading, Reading::Merge(_)),
        sections_open: s.nav_open,
    })
    .iter()
    .map(|section| Section::folding(section.title.as_str(), section.rows.iter().map(row).collect(), section.open))
    .collect();
    Plan {
        label: "azcontacts-contacts-and-groups".to_string(),
        dom_id: ids::SIDEBAR.as_str().to_string(),
        sections,
        tools: tools(s),
        // the possible duplicates have a row of their own with their count
        statuses: Vec::new(),
        // the page of the keys: a phone has no keyboard to name them for
        help: if s.phone { String::new() } else { "azcontacts-help".to_string() },
        user: User::default(),
    }
}

/// A row of the app's plan as a row of the sidebar's.
fn row(row: &NavRow) -> Row {
    Row { tag: row.tag, label: row.label.clone(), icon: row.icon, badge: row.badge.clone(), selected: row.selected, in_rail: row.in_rail, ..Row::default() }
}

// ---- the quick-access buttons ----

/// The rail's quick-access buttons: Call, Edit, then New contact nearest the thumb.
fn tools(s: &ContactsApp) -> Vec<Tool> {
    let contact = s.at_hand().map(|i| &s.book[i]);
    let (has_phone, _) = s.reachable();
    let input = nav::QuickInput {
        selected: contact.is_some(),
        has_phone: has_phone && contact.is_some(),
    };
    nav::quick_plan(input)
        .into_iter()
        .map(|plan| {
            Tool::plain(nav::quick_tag(plan.quick), plan.label, plan.icon).in_state(match plan.state {
                QuickState::Plain => ToolState::Plain,
                QuickState::Disabled => ToolState::Disabled,
            })
        })
        .collect()
}

/// What a quick-access button runs.
#[must_use]
pub(crate) const fn quick_command(quick: Quick) -> Action {
    match quick {
        Quick::Call => Action::Call(0),
        Quick::Edit => Action::Edit,
        Quick::New => Action::New,
    }
}

// ---- what the sidebar reports ----

/// Every report of the sidebar: a smart list or a group chosen, a section's title, the toggle, Help,
/// a quick-access button.
extern "C" fn on_sidebar(mut data: RefAny, mut info: CallbackInfo, event: SidebarEvent) -> Update {
    if event.kind == SidebarEventKind::QuickAction {
        return match nav::quick_of(event.tag) {
            Some(quick) => actions::run(&mut data, &mut info, quick_command(quick)),
            None => Update::DoNothing,
        };
    }
    ui::with_app(&mut data, &mut info, |s, info, _| match event.kind {
        SidebarEventKind::RowClicked => {
            if choose(s, event.tag) {
                // a phone's drawer gives way to what was chosen in it
                s.close_drawer();
            }
        }
        SidebarEventKind::SectionToggled => {
            if let Some(open) = s.nav_open.get_mut(event.index) {
                *open = event.expand;
            }
        }
        SidebarEventKind::StateChanged => {
            s.sidebar = event.state;
            // a desktop remembers the sidebar open or shut to its rail; a phone's drawer is for now
            ui::remember_sidebar(s, info);
        }
        SidebarEventKind::HelpClicked => {
            kit::open_settings(&s.kit, Some("Shortcuts"));
            println!("AZCONTACTS_SCREEN settings");
        }
        _ => {}
    })
}

/// Shows what the row with `tag` stands for: a smart list or a group. `false` when the tag is none
/// of the window's.
fn choose(s: &mut ContactsApp, tag: usize) -> bool {
    match nav::target_of(tag) {
        Some(NavTarget::Smart(smart)) => {
            match smart.shown() {
                Some(shown) => ui::set_shown(s, shown),
                None => {
                    if ui::leave_reading(s) {
                        ui::open_duplicates(s);
                    }
                }
            }
            true
        }
        Some(NavTarget::Group(i)) => {
            let groups = book::group_counts(&s.book);
            match nav::group_name(&groups, i) {
                Some(name) => {
                    ui::set_shown(s, Shown::Group(name.to_string()));
                    true
                }
                None => false,
            }
        }
        None => false,
    }
}

#[cfg(test)]
#[path = "ui_sidebar_test.rs"]
mod ui_sidebar_test;
