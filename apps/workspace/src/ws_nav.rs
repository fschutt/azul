//! The sections of the window, the views of each (its sub pages), and what the sidebar shows for them.
//! Plain data: no widgets, nothing to open a window for.
//!
//! The sidebar is the navigation: it lists every section with its views under it, all of them shown and none folded
//! (`azul_appkit::sidebar`). The window has no tabs.

use azul_appkit::sidebar_rules::{self, Glyph, Page, Row, Sub};
use azworkspace_core::checks::Level;

/// A section of the window: one row of the sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Section {
    Overview,
    Servers,
    Domains,
    Mail,
    People,
    Runners,
    Pages,
    Databases,
    Updates,
    Settings,
}

/// A view: one tab of a section.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum View {
    Overview,
    Servers,
    Versions,
    Activity,
    /// "Get a server": the last tab of the Servers section, so that the others keep their places.
    Order,
    Domains,
    Names,
    Mailboxes,
    Setup,
    Health,
    Sync,
    Sending,
    Reputation,
    Apps,
    Channel,
    /// The servers of every network with the versions they run: the last tab of the Updates section.
    Fleet,
    /// What every Azlin app's settings begin with (the kit's General): the language, light or dark, the design.
    General,
    Storage,
    Services,
    /// The SSH keys: a page of the settings that is opened from there and from the page of a server, without a row of its own.
    Keys,
    People,
    Groups,
    Permissions,
    Runners,
    /// The runs of AzCI: their jobs, steps and logs.
    Runs,
    Secrets,
    Agents,
    /// What the jobs of the runners cost in time.
    Times,
    /// The workflows of a repository that a person opened, and where their jobs run.
    CiJobs,
    /// The stores of secrets and what is kept in them: the last tab of the Runners section, so that the others keep their places.
    Stores,
    Pages,
    PagesVms,
    Links,
    /// How many people a site has, over days and years.
    SiteVisitors,
    /// What a site asks of its servers, over days and years.
    SiteLoad,
    /// The last 24 hours of one site.
    SiteMonitor,
    /// The versions of one site that are online.
    SiteVersions,
    /// The servers of one site, and the pages kept in memory.
    SiteHealth,
    /// The pages that people send to the admin.
    Requests,
    /// What was changed on the servers of a site, by whom and when.
    SiteChanges,
    /// The keys that a CI job puts versions of a site on its servers with.
    SiteKeys,
    /// The databases a provider hosts and the workspace is connected to.
    Databases,
    /// The dashboards of the history (every section that has numbers has one).
    Graphs,
    /// What fires, what is silenced, the rules and the history of the alerts.
    Alerts,
    /// The networks of servers of a section (Pages, Runners): a tab that is there from the second network of a kind on, after the others.
    Networks,
}

/// What a section is: its words, its icon, its tabs.
pub(crate) struct SectionDef {
    pub(crate) section: Section,
    /// The key of its name.
    pub(crate) name: &'static str,
    /// The material icon of its row.
    pub(crate) icon: &'static str,
    /// The id of its row (what a scenario addresses it by).
    pub(crate) id: &'static str,
    pub(crate) views: &'static [View],
}

/// How many sections the sidebar has.
pub(crate) const SECTION_COUNT: usize = 10;

/// The sections, in the order of the sidebar.
pub(crate) static SECTIONS: [SectionDef; SECTION_COUNT] = [
    SectionDef {
        section: Section::Overview,
        name: "azworkspace-section-overview",
        icon: "dashboard",
        id: "workspace-nav-overview",
        views: &[View::Overview, View::Graphs, View::Alerts],
    },
    SectionDef {
        section: Section::Servers,
        name: "azworkspace-section-servers",
        icon: "dns",
        id: "workspace-nav-servers",
        views: &[View::Servers, View::Versions, View::Activity, View::Order, View::Graphs],
    },
    SectionDef {
        section: Section::Domains,
        name: "azworkspace-section-domains",
        icon: "language",
        id: "workspace-nav-domains",
        views: &[View::Domains, View::Names, View::Graphs],
    },
    SectionDef {
        section: Section::Mail,
        name: "azworkspace-section-mail",
        icon: "mail",
        id: "workspace-nav-mail",
        views: &[View::Mailboxes, View::Setup, View::Health, View::Sync, View::Sending, View::Reputation, View::Graphs],
    },
    SectionDef {
        section: Section::People,
        name: "azworkspace-section-people",
        icon: "group",
        id: "workspace-nav-people",
        views: &[View::People, View::Groups, View::Permissions],
    },
    SectionDef {
        section: Section::Runners,
        name: "azworkspace-section-runners",
        icon: "memory",
        id: "workspace-nav-runners",
        views: &[View::Runners, View::Runs, View::Secrets, View::Agents, View::Stores, View::Times, View::CiJobs],
    },
    SectionDef {
        section: Section::Pages,
        name: "azworkspace-section-pages",
        icon: "public",
        id: "workspace-nav-pages",
        views: &[View::Pages, View::PagesVms, View::Links, View::Requests, View::SiteVisitors, View::SiteLoad, View::SiteMonitor, View::SiteVersions, View::SiteHealth, View::SiteChanges, View::SiteKeys],
    },
    SectionDef {
        section: Section::Databases,
        name: "azworkspace-section-databases",
        icon: "storage",
        id: "workspace-nav-databases",
        views: &[View::Databases],
    },
    SectionDef {
        section: Section::Updates,
        name: "azworkspace-section-updates",
        icon: "system_update_alt",
        id: "workspace-nav-updates",
        views: &[View::Fleet, View::Apps, View::Channel],
    },
    SectionDef {
        section: Section::Settings,
        name: "azworkspace-section-settings",
        icon: "settings",
        id: "workspace-nav-settings",
        views: &[View::General, View::Storage, View::Services, View::Keys],
    },
];

impl Section {
    /// Every section, in the order of the sidebar.
    pub(crate) fn all() -> impl Iterator<Item = Section> {
        SECTIONS.iter().map(|d| d.section)
    }

    /// Its definition.
    pub(crate) fn def(self) -> &'static SectionDef {
        SECTIONS.iter().find(|d| d.section == self).unwrap_or(&SECTIONS[0])
    }

    /// Its place among the sections, from 0: the page of the sidebar's tree it is.
    pub(crate) fn index(self) -> usize {
        SECTIONS.iter().position(|d| d.section == self).unwrap_or(0)
    }

    /// The name scripts and `--screen` know it by.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Section::Overview => "overview",
            Section::Servers => "servers",
            Section::Domains => "domains",
            Section::Mail => "mail",
            Section::People => "people",
            Section::Runners => "runners",
            Section::Pages => "pages",
            Section::Databases => "databases",
            Section::Updates => "updates",
            Section::Settings => "settings",
        }
    }

    /// Its tabs.
    pub(crate) fn views(self) -> &'static [View] {
        self.def().views
    }

    /// The view at `index` of its tabs (the last one when `index` is out of range).
    #[cfg(test)]
    pub(crate) fn view_at(self, index: usize) -> View {
        let views = self.views();
        views[index.min(views.len() - 1)]
    }
}

impl View {
    /// Whether the sidebar has a row for it. A page without one is opened from another page, and the row of its section stands for it.
    pub(crate) const fn has_row(self) -> bool {
        !matches!(self, View::Keys)
    }

    /// The key of its name.
    pub(crate) fn name(self) -> &'static str {
        match self {
            View::Overview => "azworkspace-view-overview",
            View::Servers => "azworkspace-view-servers",
            View::Versions => "azworkspace-view-versions",
            View::Keys => "azworkspace-view-keys",
            View::Activity => "azworkspace-view-activity",
            View::Order => "azworkspace-vmp-tab",
            View::Domains => "azworkspace-view-domains",
            View::Names => "azworkspace-view-names",
            View::Mailboxes => "azworkspace-view-mailboxes",
            View::Setup => "azworkspace-view-setup",
            View::Health => "azworkspace-view-health",
            View::Sync => "azworkspace-view-sync",
            View::Sending => "azworkspace-view-sending",
            View::Reputation => "azworkspace-view-reputation",
            View::Apps => "azworkspace-view-apps",
            View::Channel => "azworkspace-view-channel",
            View::Fleet => "azworkspace-view-fleet",
            View::General => "azworkspace-view-general",
            View::Storage => "azworkspace-view-storage",
            View::Services => "azworkspace-view-services",
            View::People => "azworkspace-view-people",
            View::Groups => "azworkspace-view-groups",
            View::Permissions => "azworkspace-view-permissions",
            View::Runners => "azworkspace-view-runners",
            View::Runs => "azworkspace-view-runs",
            View::Secrets => "azworkspace-view-secrets",
            View::Agents => "azworkspace-view-agents",
            View::Times => "azworkspace-view-times",
            View::CiJobs => "azworkspace-view-ci-jobs",
            View::Stores => "azworkspace-view-stores",
            View::Pages => "azworkspace-view-pages",
            View::PagesVms => "azworkspace-view-pages-vms",
            View::Links => "azworkspace-view-links",
            View::SiteVisitors => "azworkspace-view-site-visitors",
            View::SiteLoad => "azworkspace-view-site-load",
            View::SiteMonitor => "azworkspace-view-site-monitor",
            View::SiteVersions => "azworkspace-view-site-versions",
            View::SiteHealth => "azworkspace-view-site-health",
            View::Requests => "azworkspace-view-requests",
            View::SiteChanges => "azworkspace-view-site-changes",
            View::SiteKeys => "azworkspace-site-keys-title",
            View::Databases => "azworkspace-view-databases",
            View::Graphs => "azworkspace-view-graphs",
            View::Alerts => "azworkspace-view-alerts",
            View::Networks => "azworkspace-view-networks",
        }
    }
}

/// The glyph and the words key of a level: nothing for a row that is fine.
pub(crate) fn level_glyph(level: Level) -> Option<(&'static str, &'static str)> {
    match level {
        Level::Ok => None,
        Level::Warn => Some(("warning", "azworkspace-level-warn")),
        Level::Fail => Some(("error", "azworkspace-level-fail")),
    }
}

/// The pages of the sidebar's tree: every section, each with the views that have a row of their own. `levels` is the worst
/// level of each section (in the order of [`SECTIONS`]), `views` the views a section has now (the networks come and go) and
/// `say` the words of a key.
///
/// A section's first view under the section's own name ("Servers" in Servers) has no row: the section's row stands for it.
/// A first view of another name ("Mailboxes" in Mail) has one, so that every name a person looks for is in the list.
pub(crate) fn pages(levels: &[Level; SECTION_COUNT], views: impl Fn(Section) -> Vec<View>, say: impl Fn(&str) -> String) -> Vec<Page> {
    SECTIONS
        .iter()
        .enumerate()
        .map(|(i, def)| {
            let label = say(def.name);
            let subs = views(def.section)
                .iter()
                .enumerate()
                .filter(|(_, view)| view.has_row())
                .map(|(number, view)| Sub { number, label: say(view.name()) })
                .filter(|sub| sub.number != 0 || sub.label != label)
                .collect();
            let glyph = level_glyph(levels[i]).map(|(icon, words)| Glyph { icon, tip: say(words) });
            Page { row: Row { label, icon: def.icon, dom_id: def.id.to_string(), glyph, ..Row::default() }, subs }
        })
        .collect()
}

/// The ids of the row of an open page, the closest first: its own when it has one, then the one of its section (all that a folded sidebar has).
pub(crate) fn row_ids(section: Section, tab: usize, say: impl Fn(&str) -> String) -> Vec<String> {
    let def = section.def();
    let has_row = def.views.get(tab).is_none_or(|view| view.has_row());
    let own = has_row && (tab != 0 || def.views.first().is_some_and(|view| say(view.name()) != say(def.name)));
    let mut ids = if own { vec![format!("{}-{tab}", def.id)] } else { Vec::new() };
    ids.push(def.id.to_string());
    ids
}

/// The section a row's tag stands for, and the number of the view when the row is a sub page's.
pub(crate) fn of_tag(tag: usize) -> Option<(Section, Option<usize>)> {
    let (page, view) = sidebar_rules::of_tag(tag)?;
    SECTIONS.get(page).map(|def| (def.section, view))
}

#[cfg(test)]
#[path = "ws_nav_test.rs"]
mod ws_nav_test;
