//! The window's sidebar (azul's `Sidebar`): the conversations in three sections, requests, channels and direct messages, each row with
//! its unread badge. What the sidebar shows and what its tags mean is `nav.rs`; this file turns it into widgets and runs what the
//! sidebar reports.
//!
//! Collapsed it is the 18 px rail: the conversations with something unread and the open one, the quick buttons (join by link, new
//! conversation last, nearest the thumb), the status slot (the backup) and the toggle. On a phone the drawer pushes the window aside,
//! and choosing a conversation closes it.

use azul::{
    callbacks::SidebarOnEventCallbackType,
    prelude::*,
    widgets::{Sidebar, SidebarEvent, SidebarEventKind, SidebarState, SidebarSurface},
};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    sidebar::{self as kit_sidebar, Place},
    sidebar_rules::{Plan, Row, Section, Status, Tone, Tool, User},
    ui as kit,
};

use crate::{
    actions::{self, Action},
    ids,
    nav::{self, NavRow, Quick},
    ui::{self, ChatApp, Facts},
};

/// The sidebar of the window now: the app's plan, built by the one builder of the Azlin apps (`apps/SIDEBAR.md`).
pub(crate) fn sidebar(s: &ChatApp, app: &RefAny, facts: &Facts) -> Sidebar {
    let place = Place { state: s.sidebar, form: s.form, surface: SidebarSurface::Theme };
    kit_sidebar::build(&plan(s, facts), &place, app, on_sidebar as SidebarOnEventCallbackType)
}

/// What the sidebar holds.
fn plan(s: &ChatApp, facts: &Facts) -> Plan {
    let words = nav::Words {
        requests: t("azchat-section-requests"),
        channels: t("azchat-section-channels"),
        direct: t("azchat-section-direct"),
    };
    let sections = nav::plan(&nav::NavInput {
        words: &words,
        requests: &facts.requests,
        channels: &facts.channels,
        direct: &facts.direct,
        selected: s.current.as_deref(),
        open: s.nav_open,
    })
    .iter()
    .map(|section| Section::folding(section.title.as_str(), section.rows.iter().map(row).collect(), section.open))
    .collect();
    Plan {
        label: "azchat-conversations".to_string(),
        dom_id: ids::SIDEBAR.as_str().to_string(),
        sections,
        tools: tools(),
        statuses: statuses(s, facts),
        help: "azchat-help".to_string(),
        user: User::default(),
    }
}

/// A row of the app's plan as a row of the sidebar's.
fn row(row: &NavRow) -> Row {
    Row { tag: row.tag, label: row.label.clone(), icon: row.icon, badge: row.badge.clone(), selected: row.selected, in_rail: row.in_rail, ..Row::default() }
}

// ---- the status slot ----

/// What the status slot holds: the backup to the team drive, when one is signed in (a tap says how many segments wait).
fn statuses(s: &ChatApp, facts: &Facts) -> Vec<Status> {
    let mut out = Vec::new();
    if s.backup.signed_in && s.backup.on {
        let (text, tone, detail) = if s.backup.waiting > 0 {
            (
                s.backup.waiting.to_string(),
                Tone::Warning,
                t_args("azchat-backup-waiting", &[("count", Arg::from(s.backup.waiting))]),
            )
        } else {
            (t("azchat-status-backup-ok"), Tone::Accent, t("azchat-backup-up-to-date"))
        };
        out.push(Status::badge(t("azchat-status-backup-label"), text, tone).with_detail(detail));
    }
    if facts.unread > 0 && s.sidebar != SidebarState::Expanded {
        out.push(
            Status::badge(t("azchat-status-unread-label"), facts.unread.min(99).to_string(), Tone::Accent)
                .with_detail(t_args("azchat-status-unread", &[("count", Arg::from(facts.unread))])),
        );
    }
    out
}

// ---- the quick-access buttons ----

/// The rail's quick-access buttons: join by link, then the new conversation nearest the thumb.
fn tools() -> Vec<Tool> {
    nav::quick_plan().into_iter().map(|plan| Tool::plain(nav::quick_tag(plan.quick), plan.label, plan.icon)).collect()
}

/// What a quick-access button runs.
#[must_use]
pub(crate) const fn quick_command(quick: Quick) -> Action {
    match quick {
        Quick::New => Action::NewConversation,
        Quick::Join => Action::JoinByLink,
    }
}

// ---- what the sidebar reports ----

/// Every report of the sidebar: a conversation chosen, a section's title, the toggle, Help, a quick-access button.
extern "C" fn on_sidebar(mut data: RefAny, mut info: CallbackInfo, event: SidebarEvent) -> Update {
    if event.kind == SidebarEventKind::QuickAction {
        return match nav::quick_of(event.tag) {
            Some(quick) => actions::run(&mut data, &mut info, quick_command(quick)),
            None => Update::DoNothing,
        };
    }
    ui::with_app(&mut data, &mut info, |s, info, _| match event.kind {
        SidebarEventKind::RowClicked => {
            if let Some(id) = actions::conversation_of_tag(s, event.tag) {
                s.mark_read();
                s.open(&id);
                // a phone's drawer gives way to what was chosen in it
                s.close_drawer();
            }
        }
        SidebarEventKind::SectionToggled => {
            // the requests section is left out while there are none: the sidebar counts the sections it lists
            let skipped = usize::from(Facts::of(s).requests.is_empty());
            if let Some(open) = s.nav_open.get_mut(event.index + skipped) {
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
        }
        _ => {}
    })
}
