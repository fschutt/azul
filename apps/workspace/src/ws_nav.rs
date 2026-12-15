//! The sections of the window, the views of each (its tabs), and what the sidebar shows for them.
//! Plain data: no widgets, nothing to open a window for.
//!
//! The sidebar lists the sections, the tabs on top are the views of the section that is open
//! (the owner's reading of "sidebar plus content", brief section 8.2).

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
    Updates,
    Settings,
}

/// A view: one tab of a section.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum View {
    Overview,
    Servers,
    Versions,
    Keys,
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
    Storage,
    Services,
    Language,
    People,
    Groups,
    Permissions,
    Runners,
    Secrets,
    Agents,
    Compute,
    /// The stores of secrets and what is kept in them: the last tab of the Runners section, so that the others keep their places.
    Stores,
    Pages,
    PagesVms,
    Links,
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
pub(crate) const SECTION_COUNT: usize = 9;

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
        views: &[View::Servers, View::Versions, View::Keys, View::Activity, View::Order, View::Graphs],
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
        views: &[View::Runners, View::Secrets, View::Agents, View::Compute, View::Stores],
    },
    SectionDef {
        section: Section::Pages,
        name: "azworkspace-section-pages",
        icon: "public",
        id: "workspace-nav-pages",
        views: &[View::Pages, View::PagesVms, View::Links],
    },
    SectionDef {
        section: Section::Updates,
        name: "azworkspace-section-updates",
        icon: "system_update_alt",
        id: "workspace-nav-updates",
        views: &[View::Apps, View::Channel],
    },
    SectionDef {
        section: Section::Settings,
        name: "azworkspace-section-settings",
        icon: "settings",
        id: "workspace-nav-settings",
        views: &[View::Storage, View::Services, View::Language],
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

    /// The tag its sidebar row carries (from 1: a tag of 0 is the widget's "none").
    pub(crate) fn tag(self) -> usize {
        SECTIONS.iter().position(|d| d.section == self).map_or(1, |i| i + 1)
    }

    /// The section a row's tag stands for.
    pub(crate) fn from_tag(tag: usize) -> Option<Section> {
        tag.checked_sub(1).and_then(|i| SECTIONS.get(i)).map(|d| d.section)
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
    /// The key of its tab's name.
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
            View::Storage => "azworkspace-view-storage",
            View::Services => "azworkspace-view-services",
            View::Language => "azworkspace-view-language",
            View::People => "azworkspace-view-people",
            View::Groups => "azworkspace-view-groups",
            View::Permissions => "azworkspace-view-permissions",
            View::Runners => "azworkspace-view-runners",
            View::Secrets => "azworkspace-view-secrets",
            View::Agents => "azworkspace-view-agents",
            View::Compute => "azworkspace-view-compute",
            View::Stores => "azworkspace-view-stores",
            View::Pages => "azworkspace-view-pages",
            View::PagesVms => "azworkspace-view-pages-vms",
            View::Links => "azworkspace-view-links",
            View::Graphs => "azworkspace-view-graphs",
            View::Alerts => "azworkspace-view-alerts",
            View::Networks => "azworkspace-view-networks",
        }
    }

    /// The icon of its tab on a phone (the tabs are icon squares there).
    pub(crate) fn icon(self) -> &'static str {
        match self {
            View::Overview => "dashboard",
            View::Servers => "dns",
            View::Versions => "update",
            View::Keys => "vpn_key",
            View::Activity => "history",
            View::Order => "add_circle",
            View::Domains => "language",
            View::Names => "list",
            View::Mailboxes => "mail",
            View::Setup => "checklist",
            View::Health => "monitor_heart",
            View::Sync => "sync",
            View::Sending => "send",
            View::Reputation => "shield",
            View::Apps => "apps",
            View::Channel => "tune",
            View::Storage => "cloud",
            View::Services => "hub",
            View::Language => "translate",
            View::People => "person",
            View::Groups => "groups",
            View::Permissions => "lock",
            View::Runners => "memory",
            View::Secrets => "password",
            View::Agents => "smart_toy",
            View::Compute => "bolt",
            View::Stores => "key",
            View::Pages => "web",
            View::PagesVms => "cloud",
            View::Links => "link",
            View::Graphs => "show_chart",
            View::Alerts => "notifications",
            View::Networks => "lan",
        }
    }
}

/// One row of the sidebar as the plan says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NavRow {
    pub(crate) tag: usize,
    pub(crate) name: &'static str,
    pub(crate) icon: &'static str,
    pub(crate) id: &'static str,
    pub(crate) selected: bool,
    /// The glyph at the row's end that says its state; none while all is well.
    pub(crate) state: Option<(&'static str, &'static str)>,
}

/// The glyph and the words key of a level: nothing for a row that is fine.
pub(crate) fn level_glyph(level: Level) -> Option<(&'static str, &'static str)> {
    match level {
        Level::Ok => None,
        Level::Warn => Some(("warning", "azworkspace-level-warn")),
        Level::Fail => Some(("error", "azworkspace-level-fail")),
    }
}

/// The rows of the sidebar: `open` is the selected section, `levels` the worst level of each
/// section (in the order of [`SECTIONS`]).
pub(crate) fn rows(open: Section, levels: &[Level; SECTION_COUNT]) -> Vec<NavRow> {
    SECTIONS
        .iter()
        .enumerate()
        .map(|(i, def)| NavRow {
            tag: def.section.tag(),
            name: def.name,
            icon: def.icon,
            id: def.id,
            selected: def.section == open,
            state: level_glyph(levels[i]),
        })
        .collect()
}

#[cfg(test)]
#[path = "ws_nav_test.rs"]
mod ws_nav_test;
