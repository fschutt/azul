//! The main window's sidebar (azul's `Sidebar`): every account's folder tree as a section (its
//! address the title, the unread counts as badges, a triangle for a folder with folders under
//! it), Local Folders, then the four module buttons. What the sidebar shows and what its tags
//! mean is `nav.rs`; this file turns it into widgets and runs what the sidebar reports.
//!
//! Collapsed it is the 18 px rail: the shown mailbox's top-level folders and the module buttons at
//! the top, the quick-access buttons (the app's own: Send / Receive, flag, read, and Compose
//! last, nearest the thumb) at the bottom, then the status slot - a pie for the Send / Receive
//! that runs or came to its end, a badge for the unread mail - and the toggle. On a phone the
//! drawer pushes the window aside, and choosing a folder closes it.

use azul::{
    callbacks::SidebarOnEventCallbackType,
    prelude::*,
    widgets::{Sidebar, SidebarEvent, SidebarEventKind, SidebarState, SidebarSurface, StatusBarSyncKind},
};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    sidebar::{self as kit_sidebar, Place},
    sidebar_rules::{Plan, Row, Section, Status, Tone, Tool, ToolState, User},
};

use crate::{
    folders::Role,
    listing,
    nav::{self, NavRow, NavTarget, Quick, QuickState},
    ids, ui_backstage, ui_frame,
    ui_main::{self, Action},
    with_app, MailApp, SyncState,
};

/// The sidebar of the window now: the app's plan, built by the one builder of the Azlin apps (`azul_appkit::sidebar`).
pub(crate) fn sidebar(s: &MailApp, app: &RefAny) -> Sidebar {
    let place = Place { state: s.sidebar, form: s.form, surface: SidebarSurface::Theme };
    kit_sidebar::build(&plan(s), &place, app, on_sidebar as SidebarOnEventCallbackType)
}

/// What the sidebar holds.
fn plan(s: &MailApp) -> Plan {
    let accounts: Vec<String> = s.accounts.iter().map(|a| a.email.clone()).collect();
    let local = s.local_visible().then(|| (s.local_index(), listing::local_folders()));
    let inbox_unread = s.current.and_then(|i| s.folders.get(i)).map_or(0, |list| {
        list.iter()
            .filter(|f| f.role == Role::Inbox)
            .map(|f| f.unread)
            .sum()
    });
    let sections: Vec<Section> = nav::plan(&nav::NavInput {
        accounts: &accounts,
        local,
        folders: &s.folders,
        current: s.current,
        folder: s.folder.as_deref(),
        groups_open: &s.groups_open,
        closed: &s.closed_folders,
        module: s.module,
        module_labels: [
            t("azmail-module-mail"),
            t("azmail-module-calendar"),
            t("azmail-module-contacts"),
            t("azmail-module-tasks"),
        ],
        inbox_unread,
    })
    .iter()
    .map(|section| {
        let rows: Vec<Row> = section.rows.iter().map(row).collect();
        // a mailbox's title row opens and closes its tree; the module buttons have no title
        if section.mailbox.is_some() {
            Section::folding(section.title.as_str(), rows, section.open)
        } else {
            Section::fixed(section.title.as_str(), rows)
        }
    })
    .collect();
    Plan {
        label: "azmail-module-mail".to_string(),
        dom_id: ids::FOLDER_PANE.as_str().to_string(),
        sections,
        tools: tools(s),
        statuses: statuses(s),
        help: "azmail-file-help".to_string(),
        user: User::default(),
    }
}

/// A row of the app's plan as a row of the sidebar's.
fn row(row: &NavRow) -> Row {
    Row {
        tag: row.tag,
        depth: row.depth,
        label: row.label.clone(),
        icon: row.icon,
        badge: if row.unread > 0 { row.unread.to_string() } else { String::new() },
        disclosure: row.disclosure,
        selected: row.selected,
        in_rail: row.in_rail,
        ..Row::default()
    }
}

// ---- the status slot ----

/// The pie of a Send / Receive in state `kind`: how far it is and what that means; `None` with no
/// account (nothing is connected, there is nothing to say). `percent` is the running one's.
#[must_use]
pub(crate) fn sync_pie(kind: StatusBarSyncKind, percent: Option<f32>) -> Option<(f32, Tone)> {
    match kind {
        StatusBarSyncKind::Syncing => {
            let fraction = percent.filter(|p| p.is_finite()).map_or(0.5, |p| (p / 100.0).clamp(0.0, 1.0));
            Some((fraction, Tone::Busy))
        }
        StatusBarSyncKind::Connected => Some((1.0, Tone::Good)),
        StatusBarSyncKind::Error => Some((1.0, Tone::Danger)),
        StatusBarSyncKind::Offline => None,
    }
}

/// The short text beside the pie in the expanded sidebar ("42 %", "Up to date"): the long line is
/// the popover's detail. Empty with no pie.
#[must_use]
pub(crate) fn sync_text(kind: StatusBarSyncKind, percent: Option<f32>) -> String {
    match kind {
        StatusBarSyncKind::Syncing => percent
            .filter(|p| p.is_finite())
            .map_or_else(String::new, |p| format!("{:.0} %", p.clamp(0.0, 100.0))),
        StatusBarSyncKind::Connected => t("azmail-sidebar-up-to-date"),
        StatusBarSyncKind::Error => t("azmail-sidebar-failed"),
        StatusBarSyncKind::Offline => String::new(),
    }
}

/// The unread mail of every mailbox's Inbox (the slot's badge).
#[must_use]
pub(crate) fn unread_total(s: &MailApp) -> usize {
    s.folders
        .iter()
        .flat_map(|list| list.iter())
        .filter(|f| f.role == Role::Inbox)
        .map(|f| f.unread)
        .sum()
}

/// What the status slot holds: the Send / Receive's pie and the unread badge. The slot is the app's
/// data: nothing here is the widget's.
fn statuses(s: &MailApp) -> Vec<Status> {
    let mut out = Vec::new();
    let (line, kind) = ui_main::sync_line(&s.sync, s.accounts.is_empty(), || ui_main::up_to_date(s));
    let percent = match &s.sync {
        SyncState::Running { percent, .. } => Some(*percent),
        _ => None,
    };
    if let Some(hint) = ui_main::keys_waiting_line(s) {
        out.push(Status::pie(t("azmail-tab-send-receive"), 0.0, Tone::Busy).with_detail(hint.as_str()));
    } else if let Some((fraction, tone)) = sync_pie(kind, percent) {
        out.push(
            Status::pie(t("azmail-tab-send-receive"), fraction, tone)
                .with_text(sync_text(kind, percent).as_str())
                .with_detail(line.as_str()),
        );
    }
    let unread = unread_total(s);
    if unread > 0 {
        out.push(
            Status::badge(t("azmail-sidebar-unread"), unread.to_string(), Tone::Accent)
                .with_detail(t_args("azmail-status-unread", &[("count", Arg::from(unread))])),
        );
    }
    out
}

// ---- the quick-access buttons ----

/// The quick-access state the selection gives: whether the first selected message is flagged and
/// unread (`None`: no message selected), and whether a Send / Receive runs.
fn quick_input(s: &MailApp) -> nav::QuickInput {
    let selected = ui_main::selected_uids(s);
    let first = selected
        .first()
        .and_then(|uid| s.entries.iter().find(|e| e.uid == *uid));
    nav::QuickInput {
        flagged: first.map(|e| s.flags.is_flagged(e)),
        unread: first.map(|e| !s.flags.is_read(e)),
        syncing: matches!(s.sync, SyncState::Running { .. }),
    }
}

/// The rail's quick-access buttons: Send / Receive, flag, read, then Compose nearest the thumb. A phone has Compose in its band's
/// quadrant (the pencil), and its rail is too short for the navigation and four tools: its rail leaves Compose out.
fn tools(s: &MailApp) -> Vec<Tool> {
    let phone = ui_frame::phone_now(s);
    nav::quick_plan(quick_input(s))
        .into_iter()
        .filter(|plan| !(phone && plan.quick == nav::Quick::Compose))
        .map(|plan| {
            Tool::plain(nav::quick_tag(plan.quick), plan.label, plan.icon).in_state(match plan.state {
                QuickState::Plain => ToolState::Plain,
                QuickState::Off => ToolState::Off,
                QuickState::On => ToolState::On,
                QuickState::Disabled => ToolState::Disabled,
            })
        })
        .collect()
}

/// What a quick-access button runs.
#[must_use]
pub(crate) const fn quick_command(quick: Quick) -> Action {
    match quick {
        Quick::SendReceive => Action::SendReceive,
        Quick::ToggleFlag => Action::ToggleFlag,
        Quick::ToggleRead => Action::ToggleRead,
        Quick::Compose => Action::NewMail,
    }
}

// ---- what the sidebar reports ----

/// Every report of the sidebar: a folder or a module chosen, a triangle, a mailbox's title, the
/// toggle, Help, a quick-access button.
extern "C" fn on_sidebar(mut data: RefAny, mut info: CallbackInfo, event: SidebarEvent) -> Update {
    if event.kind == SidebarEventKind::QuickAction {
        return match nav::quick_of(event.tag) {
            Some(quick) => ui_main::run_action(&mut data, &mut info, quick_command(quick)),
            None => Update::DoNothing,
        };
    }
    with_app(&mut data, |s, app| {
        let phone = ui_frame::phone_now(s);
        match event.kind {
            SidebarEventKind::RowClicked => {
                if !choose(s, event.tag) {
                    return Update::DoNothing;
                }
                // AzContacts may have changed it since: read every time it is opened.
                if s.module == crate::ui_contacts::MODULE {
                    crate::ui_contacts::read(s, &mut info, app);
                }
                s.sidebar = azul_appkit::form::after_choice(s.sidebar, phone);
            }
            SidebarEventKind::RowToggled => match nav::target_of(event.tag) {
                Some(NavTarget::Folder { mailbox, node }) => {
                    let Some(key) = s.folders.get(mailbox).and_then(|list| nav::key_at(list, node)) else {
                        return Update::DoNothing;
                    };
                    if event.expand {
                        s.closed_folders.remove(&(mailbox, key));
                    } else {
                        s.closed_folders.insert((mailbox, key));
                    }
                }
                _ => return Update::DoNothing,
            },
            SidebarEventKind::SectionToggled => {
                // the sections are the mailboxes, in order, then the module buttons
                let Some(open) = s.groups_open.get_mut(event.index + 1) else {
                    return Update::DoNothing;
                };
                *open = event.expand;
            }
            SidebarEventKind::StateChanged => {
                s.sidebar = event.state;
                // a desktop remembers the sidebar collapsed or open; a phone's drawer is for now
                if !phone {
                    s.nav_collapsed = event.state != SidebarState::Expanded;
                    ui_main::remember_nav(s, &mut info);
                }
            }
            SidebarEventKind::HelpClicked => {
                s.backstage = Some(ui_backstage::PAGE_HELP);
                s.sidebar = azul_appkit::form::after_choice(s.sidebar, phone);
            }
            _ => return Update::DoNothing,
        }
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// Shows what the row with `tag` stands for: a folder (its mailbox first) or a module. `false`
/// when the tag is none of the window's.
fn choose(s: &mut MailApp, tag: usize) -> bool {
    match nav::target_of(tag) {
        Some(NavTarget::Folder { mailbox, node }) => {
            let shown = mailbox < s.accounts.len() || (mailbox == s.local_index() && s.local_visible());
            if !shown {
                return false;
            }
            if s.current != Some(mailbox) {
                s.show_account(mailbox);
            }
            let Some(key) = s.folders.get(mailbox).and_then(|list| nav::key_at(list, node)) else {
                return false;
            };
            s.show_folder(&key);
            s.module = 0;
            s.scroll = nav::ListScroll::new();
            true
        }
        Some(NavTarget::Module(module)) => {
            s.module = module;
            true
        }
        None => false,
    }
}

#[cfg(test)]
#[path = "ui_sidebar_test.rs"]
mod ui_sidebar_test;
