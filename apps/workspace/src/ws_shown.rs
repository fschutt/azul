//! What the sidebar lists now. Who the person is says what is listed from the start (the table in `ws_nav`). Beside that, everything is listed
//! that there is something in, that needs a look, or that is open: the answer hides, it never forbids. "Show all" at the foot of the
//! sidebar lists every area there is.

use azul_appkit::{l10n::t, sidebar_rules::Row};
use azworkspace_core::{
    admin_model::Mailbox,
    checks::Level,
    groups::GroupKind,
    networks::NetworkKind,
    who::Who,
};

use crate::{
    ws::Ws,
    ws_lines::{self, Line, MailState, Place},
    ws_nav::{self, Section, View, SECTIONS},
};

/// Which areas the sidebar lists. It is a choice of the window and is not saved: who wants everything all the time says so in the settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Listed {
    /// The ones that fit the person.
    #[default]
    Fitting,
    All,
}

impl Listed {
    /// What a press on the row at the foot makes of it.
    pub(crate) const fn other(self) -> Listed {
        match self {
            Listed::Fitting => Listed::All,
            Listed::All => Listed::Fitting,
        }
    }

    /// The key of the words of that row.
    const fn words(self) -> &'static str {
        match self {
            Listed::Fitting => "azworkspace-nav-all",
            Listed::All => "azworkspace-nav-fewer",
        }
    }
}

/// Whether there is something in `section`: something the person made there, or something that was paid for.
pub(crate) fn holds(ws: &Ws, section: Section) -> bool {
    let workspace = &ws.workspace;
    match section {
        Section::Overview | Section::Settings => true,
        // something newer is there for this computer or for a server
        Section::Updates => ws.updates_ready > 0 || crate::ws_fleet::outdated_servers(&ws.fleet_ui, workspace).is_some_and(|count| count > 0),
        Section::Servers => !workspace.servers.is_empty() || !ws.vm.made.is_empty(),
        Section::Domains => !workspace.domains.is_empty(),
        Section::Mail => ws_lines::mail_state(workspace) != MailState::NotSet || workspace.people.iter().any(|person| person.mailbox == Mailbox::Yes),
        Section::People => has_others(ws) || has_groups(ws) || ws.team.file.is_some(),
        Section::Runners => !workspace.runner_servers().is_empty() || !workspace.runners.secrets.is_empty(),
        Section::Pages => !workspace.pages.list.is_empty() || !workspace.networks_of_kind(NetworkKind::Pages).is_empty() || ws.requests_ui.open_count() > 0,
        Section::Databases => !workspace.databases.list.is_empty(),
    }
}

/// Whether there is something in `view`. What the app makes by itself there (a key, a record) does not count.
fn holds_view(ws: &Ws, view: View) -> bool {
    match view {
        View::Order => !ws.vm.made.is_empty(),
        View::Keys => !ws.workspace.ssh.is_empty(),
        View::Groups => has_groups(ws),
        View::Secrets => !ws.workspace.runners.secrets.is_empty(),
        View::Requests => ws.requests_ui.open_count() > 0,
        View::Storage => !ws.workspace.onboarding.storage.server.is_empty() || !ws.workspace.onboarding.storage.drive.is_empty(),
        View::Overview | View::Graphs | View::Alerts | View::Servers | View::Versions | View::Activity => false,
        View::Domains | View::Names | View::Mail | View::Mailboxes | View::Health | View::Sync | View::Sending | View::Reputation => false,
        View::Updates | View::Apps | View::Channel | View::Fleet | View::Services | View::Language | View::People | View::Permissions => false,
        View::Runners | View::Runs | View::Agents | View::Times | View::CiJobs | View::Stores | View::Networks | View::Databases => false,
        View::Pages | View::PagesVms | View::Links | View::SiteVisitors | View::SiteLoad | View::SiteMonitor => false,
        View::SiteVersions | View::SiteHealth | View::SiteChanges | View::SiteKeys => false,
    }
}

/// Whether the workspace has somebody besides the one who made it.
pub(crate) fn has_others(ws: &Ws) -> bool {
    // the one who made it is not among the people as long as the file names them apart
    ws.workspace.people.len() > usize::from(ws.workspace.maker.is_none())
}

/// Whether there is a group besides the one that everybody is in.
pub(crate) fn has_groups(ws: &Ws) -> bool {
    ws.workspace.groups.groups.iter().any(|group| group.kind != GroupKind::Everyone)
}

/// The view that shows what a line is about, when it is not the first one of its section.
const fn view_of(place: &Place) -> Option<View> {
    match place {
        Place::Versions => Some(View::Versions),
        Place::Alerts => Some(View::Alerts),
        Place::Fleet => Some(View::Fleet),
        Place::Domain(_) => Some(View::Names),
        Place::Runners => Some(View::Runners),
        Place::Server(_) | Place::Mail | Place::Updates | Place::Page(_) | Place::People | Place::Network(_) => None,
    }
}

fn needs_a_look(lines: &[Line], is_there: impl Fn(&Place) -> bool) -> bool {
    lines.iter().any(|line| line.level != Level::Ok && is_there(&line.place))
}

/// Whether the sidebar lists `section`.
pub(crate) fn lists(ws: &Ws, lines: &[Line], section: Section) -> bool {
    ws.listed == Listed::All
        || section.is_for().fits(ws.workspace.who)
        || holds(ws, section)
        || ws.section == section
        || needs_a_look(lines, |place| place.section() == section)
}

/// Whether the sidebar lists the view `number` of `section`, when it lists the section.
pub(crate) fn lists_view(ws: &Ws, lines: &[Line], section: Section, number: usize) -> bool {
    let Some(view) = ws.views_of(section).get(number).copied() else { return false };
    ws.listed == Listed::All
        || view.is_for().fits(ws.workspace.who)
        || holds_view(ws, view)
        || (ws.section == section && ws.tab == number)
        || needs_a_look(lines, |place| view_of(place) == Some(view))
}

/// The view that a press on the row of `section` opens: the first one that is listed.
pub(crate) fn first_view(ws: &Ws, section: Section) -> usize {
    let lines = ws.lines();
    (0..ws.views_of(section).len()).find(|number| lists_view(ws, &lines, section, *number)).unwrap_or(0)
}

/// `rows`, the whole tree of the sidebar, without what is not listed, and at its foot the row that lists everything.
pub(crate) fn listed(ws: &Ws, lines: &[Line], mut rows: Vec<Row>) -> Vec<Row> {
    let all = rows.len();
    rows.retain(|row| match ws_nav::of_tag(row.tag) {
        Some((section, None)) => lists(ws, lines, section),
        Some((section, Some(number))) => lists(ws, lines, section) && lists_view(ws, lines, section, number),
        None => true,
    });
    if rows.len() < all || (ws.listed == Listed::All && ws.workspace.who != Who::Experienced) {
        rows.push(Row { tag: ws_nav::ALL_TAG, label: t(ws.listed.words()), dom_id: "workspace-nav-all".to_string(), in_rail: false, quiet: true, ..Row::default() });
    }
    rows
}

/// The names of the areas that are listed, as a scenario reads them.
pub(crate) fn names(ws: &Ws) -> Vec<&'static str> {
    let lines = ws.lines();
    SECTIONS.iter().map(|def| def.section).filter(|section| lists(ws, &lines, *section)).map(Section::name).collect()
}

#[cfg(test)]
#[path = "ws_shown_test.rs"]
mod ws_shown_test;
