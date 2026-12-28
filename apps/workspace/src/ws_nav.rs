//! The sections of the window, the views of each (its sub pages), and what the sidebar shows for them.
//! Plain data: no widgets, nothing to open a window for.
//!
//! The navigation is two sidebars, one above the other (`azul_appkit::sidebar`): the areas ([`Area`]), and the pages of the area that is
//! open, which are the sections in it with their views. The window has no tabs. Which of them are for whom says one table ([`Section::is_for`], [`View::is_for`]); what is listed now says `ws_shown`.

use azul_appkit::sidebar_rules::{self, Glyph, Page, Row, Sub};
use azworkspace_core::{
    checks::Level,
    wants::{Want, Wants},
};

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

/// An area of the window: one row of the upper sidebar. Its sections and their views are the rows of the lower one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Area {
    Overview,
    Servers,
    Mail,
    Runners,
    Pages,
}

impl Area {
    /// The areas, from the top.
    pub(crate) const ALL: [Area; 5] = [Area::Overview, Area::Servers, Area::Mail, Area::Runners, Area::Pages];

    /// The section the area is named after: its pages stand first, and none of them is a sub page of another.
    pub(crate) const fn main(self) -> Section {
        match self {
            Area::Overview => Section::Overview,
            Area::Servers => Section::Servers,
            Area::Mail => Section::Mail,
            Area::Runners => Section::Runners,
            Area::Pages => Section::Pages,
        }
    }

    /// The key of its name.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Area::Overview => "azworkspace-section-overview",
            Area::Servers => "azworkspace-section-servers",
            Area::Mail => "azworkspace-section-mail",
            Area::Runners => "azworkspace-area-runners",
            Area::Pages => "azworkspace-area-pages",
        }
    }

    /// The id of its row (what a scenario addresses it by).
    pub(crate) const fn id(self) -> &'static str {
        match self {
            Area::Overview => "workspace-area-overview",
            Area::Servers => "workspace-area-servers",
            Area::Mail => "workspace-area-mail",
            Area::Runners => "workspace-area-runners",
            Area::Pages => "workspace-area-pages",
        }
    }

    /// The tag of its row: past the ones of the sections and [`ALL_TAG`].
    pub(crate) fn tag(self) -> usize {
        sidebar_rules::page_tag(SECTION_COUNT + 1 + self as usize, None)
    }

    /// The area a row's tag stands for.
    pub(crate) fn of_tag(tag: usize) -> Option<Area> {
        Area::ALL.into_iter().find(|area| area.tag() == tag)
    }

    /// Where the page `view` of `section` is listed. The versions of the servers are with the servers; the rest of a section stays together.
    pub(crate) const fn of(section: Section, view: Option<View>) -> Area {
        match (section, view) {
            (Section::Updates, Some(View::Fleet)) | (Section::Servers, _) => Area::Servers,
            (Section::Overview | Section::Domains | Section::People | Section::Updates | Section::Settings, _) => Area::Overview,
            (Section::Mail, _) => Area::Mail,
            (Section::Runners, _) => Area::Runners,
            (Section::Pages | Section::Databases, _) => Area::Pages,
        }
    }
}

/// A view: one tab of a section.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum View {
    Overview,
    Servers,
    Domains,
    Names,
    /// The page of the area Mail: how it stands, and what is left of its setup.
    Mail,
    Mailboxes,
    Health,
    Sync,
    Sending,
    Reputation,
    /// The page of the area Updates.
    Updates,
    Apps,
    /// The servers of every network with the versions they run: the last tab of the Updates section.
    Fleet,
    /// What every Azlin app's settings begin with (the kit's General): the language, light or dark, the design.
    General,
    /// Who is signed in, who the person is, and the recovery code.
    Account,
    /// What the system tells the person while the window is not in sight.
    Notices,
    /// Which updates the apps take, and when.
    Channel,
    /// Where the files are.
    Storage,
    /// The keys, the shortcuts and the version: what one opens once a year.
    Advanced,
    /// The SSH keys: a page of the settings that is opened from Advanced and from the page of a server, without a row of its own.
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
    /// The stores of secrets and what is kept in them.
    Stores,
    Pages,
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
    /// The networks of the servers: there from the second network of a kind on.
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

/// The sections, in the order of the sidebar: the order in which one sets things up. A domain comes first, then the mail, then the rest.
pub(crate) static SECTIONS: [SectionDef; SECTION_COUNT] = [
    SectionDef {
        section: Section::Overview,
        name: "azworkspace-section-overview",
        icon: "dashboard",
        id: "workspace-nav-overview",
        views: &[View::Overview, View::Graphs, View::Alerts],
    },
    SectionDef {
        section: Section::Domains,
        name: "azworkspace-section-domains",
        icon: "language",
        id: "workspace-nav-domains",
        views: &[View::Domains, View::Names],
    },
    SectionDef {
        section: Section::Mail,
        name: "azworkspace-section-mail",
        icon: "mail",
        id: "workspace-nav-mail",
        views: &[View::Mail, View::Mailboxes, View::Health, View::Sync, View::Sending, View::Reputation],
    },
    SectionDef {
        section: Section::Pages,
        name: "azworkspace-section-pages",
        icon: "public",
        id: "workspace-nav-pages",
        views: &[View::Pages, View::Links, View::Requests, View::SiteVisitors, View::SiteLoad, View::SiteMonitor, View::SiteVersions, View::SiteHealth, View::SiteChanges, View::SiteKeys],
    },
    SectionDef {
        section: Section::People,
        name: "azworkspace-section-people",
        icon: "group",
        id: "workspace-nav-people",
        views: &[View::People, View::Groups, View::Permissions],
    },
    SectionDef {
        section: Section::Databases,
        name: "azworkspace-section-databases",
        icon: "storage",
        id: "workspace-nav-databases",
        views: &[View::Databases],
    },
    SectionDef {
        section: Section::Servers,
        name: "azworkspace-section-servers",
        icon: "dns",
        id: "workspace-nav-servers",
        views: &[View::Servers],
    },
    SectionDef {
        section: Section::Runners,
        name: "azworkspace-section-runners",
        icon: "memory",
        id: "workspace-nav-runners",
        views: &[View::CiJobs, View::Runs, View::Secrets, View::Runners, View::Agents, View::Stores, View::Times],
    },
    SectionDef {
        section: Section::Updates,
        name: "azworkspace-section-updates",
        icon: "system_update_alt",
        id: "workspace-nav-updates",
        views: &[View::Updates, View::Apps, View::Fleet],
    },
    SectionDef {
        section: Section::Settings,
        name: "azworkspace-section-settings",
        icon: "settings",
        id: "workspace-nav-settings",
        views: &[View::General, View::Account, View::Notices, View::Channel, View::Storage, View::Advanced, View::Keys],
    },
];

/// Whom an area is for. It is about what the sidebar lists from the start: nobody is kept out of anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum For {
    /// Everybody, also whoever has not said yet what they want.
    Everybody,
    /// Whoever wants one of these, and whoever wants to see everything.
    These(&'static [Want]),
}

impl For {
    /// Whether a person who wants `wants` finds it in the sidebar from the start.
    pub(crate) fn fits(self, wants: &Wants) -> bool {
        match self {
            For::Everybody => true,
            For::These(these) => wants.has(Want::Everything) || these.iter().any(|want| wants.has(*want)),
        }
    }
}

/// Only whoever wants to see everything.
const EVERYTHING: For = For::These(&[]);
const SOFTWARE: For = For::These(&[Want::Software]);
/// Whoever runs servers of their own.
const TECHNICAL: For = For::These(&[Want::Software, Want::Companies]);
const OFFICE: For = For::These(&[Want::Office, Want::Team, Want::Companies]);
const SITES: For = For::These(&[Want::Website, Want::Software, Want::Companies]);

impl Section {
    /// Whom the section is for: the table, one line for each.
    pub(crate) const fn is_for(self) -> For {
        match self {
            Section::Overview => For::Everybody,
            Section::Servers => TECHNICAL,
            Section::Domains => For::Everybody,
            Section::Mail => OFFICE,
            Section::People => OFFICE,
            Section::Runners => SOFTWARE,
            Section::Pages => SITES,
            Section::Databases => SOFTWARE,
            Section::Updates => TECHNICAL,
            Section::Settings => For::Everybody,
        }
    }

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

    /// Whom the view is for, in a section that is listed: the table, one line for each.
    pub(crate) const fn is_for(self) -> For {
        match self {
            View::Overview => For::Everybody,
            View::Graphs => TECHNICAL,
            View::Alerts => TECHNICAL,
            View::Servers => For::Everybody,
            View::Domains => For::Everybody,
            View::Names => TECHNICAL,
            View::Mail => For::Everybody,
            View::Mailboxes => For::Everybody,
            View::Health => TECHNICAL,
            View::Sync => OFFICE,
            View::Sending => TECHNICAL,
            View::Reputation => TECHNICAL,
            View::People => For::Everybody,
            View::Groups => OFFICE,
            View::Permissions => EVERYTHING,
            View::Runners => For::Everybody,
            View::Runs => SOFTWARE,
            View::CiJobs => For::Everybody,
            View::Secrets => SOFTWARE,
            View::Stores => EVERYTHING,
            View::Agents => EVERYTHING,
            View::Times => EVERYTHING,
            View::Pages => For::Everybody,
            View::Links => TECHNICAL,
            View::Requests => EVERYTHING,
            View::SiteVisitors => For::Everybody,
            View::SiteLoad => TECHNICAL,
            View::SiteMonitor => TECHNICAL,
            View::SiteVersions => TECHNICAL,
            View::SiteHealth => TECHNICAL,
            View::SiteChanges => EVERYTHING,
            View::SiteKeys => TECHNICAL,
            View::Databases => For::Everybody,
            View::Updates => For::Everybody,
            View::Fleet => TECHNICAL,
            View::Apps => For::Everybody,
            View::General => For::Everybody,
            View::Account => For::Everybody,
            View::Notices => For::Everybody,
            View::Channel => For::Everybody,
            View::Storage => EVERYTHING,
            View::Advanced => TECHNICAL,
            // it has no row: it is opened from Advanced and from a server
            View::Keys => EVERYTHING,
            // it is there from the second network of a kind on, and only then
            View::Networks => For::Everybody,
        }
    }

    /// The key of its name.
    pub(crate) fn name(self) -> &'static str {
        match self {
            View::Overview => "azworkspace-view-overview",
            View::Servers => "azworkspace-view-servers",
            View::Keys => "azworkspace-view-keys",
            View::Domains => "azworkspace-view-domains",
            View::Names => "azworkspace-view-names",
            // the page of an area has the name of the area: the row of the area stands for it
            View::Mail => "azworkspace-section-mail",
            View::Updates => "azworkspace-section-updates",
            View::Mailboxes => "azworkspace-view-mailboxes",
            View::Health => "azworkspace-view-health",
            View::Sync => "azworkspace-view-sync",
            View::Sending => "azworkspace-view-sending",
            View::Reputation => "azworkspace-view-reputation",
            View::Apps => "azworkspace-view-apps",
            View::Channel => "azworkspace-view-channel",
            View::Fleet => "azworkspace-view-fleet",
            View::General => "azworkspace-view-general",
            View::Storage => "azworkspace-view-storage",
            View::Account => "azworkspace-view-account",
            View::Notices => "azworkspace-view-notices",
            View::Advanced => "azworkspace-view-advanced",
            View::People => "azworkspace-view-people",
            View::Groups => "azworkspace-view-groups",
            View::Permissions => "azworkspace-view-permissions",
            View::Runners => "azworkspace-area-runners",
            View::Runs => "azworkspace-view-runs",
            View::Secrets => "azworkspace-view-secrets",
            View::Agents => "azworkspace-view-agents",
            View::Times => "azworkspace-view-times",
            View::CiJobs => "azworkspace-view-ci-jobs",
            View::Stores => "azworkspace-view-stores",
            View::Pages => "azworkspace-view-pages",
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

/// Where `view` lies: its section and its place there. None for the networks, which come and go.
pub(crate) fn place_of(view: View) -> Option<(Section, usize)> {
    SECTIONS.iter().find_map(|def| def.views.iter().position(|one| *one == view).map(|number| (def.section, number)))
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
/// A first view of another name ("Storage" in Settings) has one, so that every name a person looks for is in the list.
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

/// The ids of the row of an open page, the closest first: its own when it has one, then the one of its section, then the one of its area (all that the rail has).
pub(crate) fn row_ids(section: Section, tab: usize, say: impl Fn(&str) -> String) -> Vec<String> {
    let def = section.def();
    let has_row = def.views.get(tab).is_none_or(|view| view.has_row());
    let own = has_row && (tab != 0 || def.views.first().is_some_and(|view| say(view.name()) != say(def.name)));
    let mut ids = if own { vec![format!("{}-{tab}", def.id)] } else { Vec::new() };
    ids.push(def.id.to_string());
    ids.push(Area::of(section, def.views.get(tab).copied()).id().to_string());
    ids
}

/// The tag of the row at the foot of the sidebar that lists every area: it is no page.
pub(crate) const ALL_TAG: usize = sidebar_rules::page_tag(SECTION_COUNT, None);

/// The section a row's tag stands for, and the number of the view when the row is a sub page's.
pub(crate) fn of_tag(tag: usize) -> Option<(Section, Option<usize>)> {
    let (page, view) = sidebar_rules::of_tag(tag)?;
    SECTIONS.get(page).map(|def| (def.section, view))
}

#[cfg(test)]
#[path = "ws_nav_test.rs"]
mod ws_nav_test;
