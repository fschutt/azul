//! What the two sidebars list now: the areas, and the pages of the open one. What the person wants to do says what is listed from the start (the table in `ws_nav`). Beside that, everything is listed
//! that there is something in, that needs a look, or that is open: the answer hides, it never forbids. "Show all" below the areas lists
//! every area and page there is.

use azul_appkit::{
    l10n::t,
    sidebar_rules::{self, Glyph, Row},
};
use azworkspace_core::{
    checks::Level,
    groups::GroupKind,
    networks::NetworkKind,
    wants::Want,
};

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_lines::{self, Line, MailState, Place},
    ws_nav::{self, Area, Section, View, SECTIONS, SECTION_COUNT},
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
        Section::Mail => ws_lines::mail_state(workspace) != MailState::NotSet || workspace.people.iter().any(|person| person.mail.is_some()),
        Section::People => has_others(ws) || has_groups(ws) || ws.team.file.is_some(),
        Section::Runners => !workspace.runner_servers().is_empty() || !workspace.runners.secrets.is_empty(),
        Section::Pages => !workspace.pages.list.is_empty() || !workspace.networks_of_kind(NetworkKind::Pages).is_empty() || ws.requests_ui.open_count() > 0,
        Section::Databases => !workspace.databases.list.is_empty(),
    }
}

/// Whether there is something in `view`. What the app makes by itself there (a key, a record) does not count.
fn holds_view(ws: &Ws, view: View) -> bool {
    match view {
        View::Groups => has_groups(ws),
        View::Secrets => !ws.workspace.runners.secrets.is_empty(),
        View::Requests => ws.requests_ui.open_count() > 0,
        View::Storage => !ws.workspace.onboarding.storage.server.is_empty() || !ws.workspace.onboarding.storage.drive.is_empty(),
        View::Overview | View::Graphs | View::Alerts | View::Servers => false,
        View::Domains | View::Names | View::Mail | View::Mailboxes | View::Health | View::Sync | View::Sending | View::Reputation => false,
        View::Updates | View::Apps | View::Fleet | View::General | View::Account | View::Notices | View::Channel | View::Advanced | View::Keys | View::People | View::Permissions => false,
        View::Runners | View::Runs | View::Agents | View::Times | View::CiJobs | View::Stores | View::Networks | View::Databases => false,
        View::Pages | View::Links | View::SiteVisitors | View::SiteLoad | View::SiteMonitor => false,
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
        Place::Alerts => Some(View::Alerts),
        Place::Fleet => Some(View::Fleet),
        Place::Domain(_) => Some(View::Names),
        Place::Runners => Some(View::Runners),
        Place::Mail => Some(View::Health),
        Place::Server(_) | Place::Programs(_) | Place::Updates | Place::Page(_) | Place::People | Place::Network(_) | Place::Backup | Place::Recovery(_) => None,
    }
}

fn needs_a_look(lines: &[Line], is_there: impl Fn(&Place) -> bool) -> bool {
    lines.iter().any(|line| line.level != Level::Ok && is_there(&line.place))
}

/// Whether the sidebar lists `section`.
pub(crate) fn lists(ws: &Ws, lines: &[Line], section: Section) -> bool {
    ws.listed == Listed::All
        || section.is_for().fits(&ws.workspace.wants)
        || holds(ws, section)
        || ws.section == section
        || needs_a_look(lines, |place| place.section() == section)
}

/// Whether the sidebar lists the view `number` of `section`, when it lists the section.
pub(crate) fn lists_view(ws: &Ws, lines: &[Line], section: Section, number: usize) -> bool {
    let Some(view) = ws.views_of(section).get(number).copied() else { return false };
    ws.listed == Listed::All
        || view.is_for().fits(&ws.workspace.wants)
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
    if rows.len() < all || (ws.listed == Listed::All && !ws.workspace.wants.has(Want::Everything)) {
        rows.push(Row { tag: ws_nav::ALL_TAG, label: t(ws.listed.words()), dom_id: "workspace-nav-all".to_string(), in_rail: false, quiet: true, ..Row::default() });
    }
    rows
}

/// The rows of the upper sidebar: the areas with something listed in them, a mark on one where something is wrong, and at the foot the row
/// that lists everything. `rows` is what [`listed`] gave, `levels` the worst level of each section.
pub(crate) fn area_rows(ws: &Ws, rows: &[Row], levels: &[Level; SECTION_COUNT]) -> Vec<Row> {
    let open = ws.area();
    let is_there = |area: Area| area == open || rows.iter().any(|row| area_of(ws, row) == Some(area));
    let mut areas: Vec<Row> = Area::ALL
        .into_iter()
        .filter(|area| is_there(*area))
        .map(|area| Row {
            selected: area == open,
            dom_id: area.id().to_string(),
            glyph: glyph(level_of(levels, area)),
            ..Row::page(area.tag(), t(area.name()), area.main().def().icon)
        })
        .collect();
    areas.extend(rows.iter().filter(|row| row.tag == ws_nav::ALL_TAG).cloned());
    areas
}

/// The rows of the lower sidebar: the pages of `area` in `rows`. A sub page of a section that is not the area's own stands one step in. An
/// area with a single page has none: the row of the area stands for it.
pub(crate) fn page_rows(ws: &Ws, rows: &[Row], area: Area) -> Vec<Row> {
    let mut pages: Vec<Row> = Vec::new();
    for row in rows.iter().filter(|row| area_of(ws, row) == Some(area)) {
        let Some((section, number)) = ws_nav::of_tag(row.tag) else { continue };
        // "CI jobs", the first page of the area's own section, has a row: the section needs none beside it
        let is_twice = number.is_none() && section == area.main() && rows.iter().any(|other| ws_nav::of_tag(other.tag) == Some((section, Some(0))));
        if is_twice {
            continue;
        }
        let is_below = number.is_some() && section != area.main() && Area::of(section, None) == area;
        pages.push(Row { depth: usize::from(is_below), icon: "", in_rail: false, ..row.clone() });
    }
    if pages.len() > 1 { pages } else { Vec::new() }
}

/// The area that `row` of the tree is listed in. None for the row that lists everything.
fn area_of(ws: &Ws, row: &Row) -> Option<Area> {
    let (section, number) = ws_nav::of_tag(row.tag)?;
    Some(Area::of(section, number.and_then(|number| ws.views_of(section).get(number).copied())))
}

/// The worst level of the sections in `area`.
pub(crate) fn level_of(levels: &[Level; SECTION_COUNT], area: Area) -> Level {
    let of_area = SECTIONS.iter().zip(levels).filter(|(def, _)| Area::of(def.section, None) == area);
    of_area.map(|(_, level)| *level).max().unwrap_or(Level::Ok)
}

/// The mark of a level.
pub(crate) fn glyph(level: Level) -> Option<Glyph> {
    ws_nav::level_glyph(level).map(|(icon, words)| Glyph { icon, tip: t(words) })
}

/// The whole tree of the sidebars as it is listed now.
pub(crate) fn tree(ws: &Ws, lines: &[Line], levels: &[Level; SECTION_COUNT]) -> Vec<Row> {
    let open = (ws.section.index(), ws.tab.min(ws.views().len().saturating_sub(1)));
    listed(ws, lines, sidebar_rules::tree(&ws_nav::pages(levels, |section| ws.views_of(section), t), open, false))
}

/// What a press on the row of `area` does: it goes back to the page that was last open there. In the area that is open already, or where
/// that page is gone, it opens the first one.
pub(crate) fn way_into(ws: &Ws, area: Area) -> Act {
    let lines = ws.lines();
    if area != ws.area() {
        let last = ws.last_open.get(&area).and_then(|(section, view)| Some((*section, ws.views_of(*section).iter().position(|one| one == view)?)));
        if let Some((section, number)) = last.filter(|(section, number)| lists(ws, &lines, *section) && lists_view(ws, &lines, *section, *number)) {
            return Act::OpenView(section, number);
        }
    }
    let main = area.main();
    if lists(ws, &lines, main) {
        return Act::Open(main);
    }
    first_in(ws, &tree(ws, &lines, &[Level::Ok; SECTION_COUNT]), area).unwrap_or(Act::Open(main))
}

/// What opens the first page of `area` in `rows`.
fn first_in(ws: &Ws, rows: &[Row], area: Area) -> Option<Act> {
    let row = rows.iter().find(|row| area_of(ws, row) == Some(area))?;
    ws_nav::of_tag(row.tag).map(|(section, number)| match number {
        Some(number) => Act::OpenView(section, number),
        None => Act::Open(section),
    })
}

/// The names of the sections that are listed, as a scenario reads them.
pub(crate) fn names(ws: &Ws) -> Vec<&'static str> {
    let lines = ws.lines();
    SECTIONS.iter().map(|def| def.section).filter(|section| lists(ws, &lines, *section)).map(Section::name).collect()
}

#[cfg(test)]
#[path = "ws_shown_test.rs"]
mod ws_shown_test;
