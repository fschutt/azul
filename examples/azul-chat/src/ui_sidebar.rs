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
    widgets::{
        PieTone, Sidebar, SidebarEvent, SidebarEventKind, SidebarQuickAction, SidebarQuickState, SidebarRow, SidebarSection,
        SidebarStatus, SidebarSurface,
    },
};
use azul_appkit::{
    l10n::{label, t, t_args, Arg},
    ui as kit,
};

use crate::{
    actions::{self, Action},
    ids,
    nav::{self, NavRow, Quick},
    ui::{self, ChatApp, Facts},
};

/// The sidebar of the window now.
pub(crate) fn sidebar(s: &ChatApp, app: &RefAny, facts: &Facts) -> Sidebar {
    let words = nav::Words {
        requests: t("azchat-section-requests"),
        channels: t("azchat-section-channels"),
        direct: t("azchat-section-direct"),
    };
    let plan = nav::plan(&nav::NavInput {
        words: &words,
        requests: &facts.requests,
        channels: &facts.channels,
        direct: &facts.direct,
        selected: s.current.as_deref(),
        open: s.nav_open,
    });
    let sections: Vec<SidebarSection> = plan
        .iter()
        .map(|section| {
            SidebarSection::create(section.title.as_str())
                .with_rows(section.rows.iter().map(sidebar_row).collect::<Vec<_>>())
                .with_collapsible(section.open)
        })
        .collect();
    let mut sidebar = Sidebar::create()
        .with_sections(sections)
        .with_quick_access(quick_actions())
        .with_help(label("azchat-help"))
        .with_label(label("azchat-conversations"))
        .with_state(s.sidebar)
        .with_surface(SidebarSurface::Theme)
        .with_form(s.form)
        .with_dom_id(ids::SIDEBAR)
        .with_on_event(app.clone(), on_sidebar as SidebarOnEventCallbackType);
    for status in statuses(s, facts) {
        sidebar = sidebar.with_status(status);
    }
    sidebar
}

/// A row of the plan as a row of the sidebar.
fn sidebar_row(row: &NavRow) -> SidebarRow {
    let mut built = SidebarRow::create(row.label.as_str())
        .with_icon(row.icon)
        .with_tag(row.tag)
        .with_selected(row.selected)
        .with_in_rail(row.in_rail);
    if !row.badge.is_empty() {
        built = built.with_badge(row.badge.as_str());
    }
    built
}

// ---- the status slot ----

/// What the status slot holds: the backup to the team drive, when one is signed in (a tap says how many segments wait).
fn statuses(s: &ChatApp, facts: &Facts) -> Vec<SidebarStatus> {
    let mut out = Vec::new();
    if s.backup.signed_in && s.backup.on {
        let (text, tone, detail) = if s.backup.waiting > 0 {
            (
                s.backup.waiting.to_string(),
                PieTone::Warning,
                t_args("azchat-backup-waiting", &[("count", Arg::from(s.backup.waiting))]),
            )
        } else {
            (t("azchat-status-backup-ok"), PieTone::Accent, t("azchat-backup-up-to-date"))
        };
        out.push(SidebarStatus::badge(t("azchat-status-backup-label"), text, tone).with_detail(detail));
    }
    if facts.unread > 0 && s.sidebar != azul::widgets::SidebarState::Expanded {
        out.push(
            SidebarStatus::badge(t("azchat-status-unread-label"), facts.unread.min(99).to_string(), PieTone::Accent)
                .with_detail(t_args("azchat-status-unread", &[("count", Arg::from(facts.unread))])),
        );
    }
    out
}

// ---- the quick-access buttons ----

/// The rail's quick-access buttons: join by link, then the new conversation nearest the thumb.
fn quick_actions() -> Vec<SidebarQuickAction> {
    nav::quick_plan()
        .into_iter()
        .map(|plan| SidebarQuickAction::create(label(plan.label), plan.icon).with_tag(nav::quick_tag(plan.quick)).with_state(SidebarQuickState::Plain))
        .collect()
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
