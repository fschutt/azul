//! The Overview's guide: "Set up your first ...". One entry per thing a workspace begins with (a key, a runner, a
//! domain, a mailbox, a team, a page, a database). An entry starts its flow. What is there already has no entry, so
//! the list is what is left to do, in the order it is done in, and it is gone when nothing is left
//! (`apps/workspace/DASHBOARD.md`).
//!
//! The nouns of hosting are three: a runner (a server, dedicated or a VPS), a page (a site; many pages share the
//! runners) and a database (plugged in from a provider). The guide has no entry for a server: a server is a runner,
//! and a workspace that has a server of any use has its first runner.
//!
//! Plain data: no widgets, nothing to open a window for.

use azworkspace_core::admin_model::Workspace;

use crate::ws_nav::{Section, View};

/// One thing to set up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Step {
    Key,
    Runner,
    Domain,
    Mailbox,
    Team,
    Page,
    Database,
}

/// The steps in the order they are done in: a runner needs a key, a domain points at a runner, a mailbox needs a
/// domain, a team has people, a page is published, and a database is plugged in for what the pages keep.
pub(crate) static STEPS: [Step; 7] = [Step::Key, Step::Runner, Step::Domain, Step::Mailbox, Step::Team, Step::Page, Step::Database];

/// What the workspace has, as far as the guide asks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Has {
    pub(crate) key: bool,
    pub(crate) runner: bool,
    pub(crate) domain: bool,
    pub(crate) mailbox: bool,
    pub(crate) team: bool,
    pub(crate) page: bool,
    pub(crate) database: bool,
}

impl Has {
    /// What `workspace` has. `key_chosen` says a key was made or pasted for the runner that is being added. A runner
    /// is added with its key, so a workspace with a server has had one. Every server counts as a runner.
    pub(crate) fn of(workspace: &Workspace, key_chosen: bool) -> Has {
        Has {
            key: key_chosen || !workspace.servers.is_empty(),
            runner: !workspace.servers.is_empty(),
            domain: !workspace.domains.is_empty(),
            mailbox: !workspace.people.is_empty(),
            team: workspace.groups.groups.len() > 1, // "Everyone" is always there
            page: !workspace.pages.list.is_empty(),
            database: !workspace.databases.list.is_empty(),
        }
    }
}

impl Step {
    /// The key of its words ("Set up your first runner").
    pub(crate) const fn title(self) -> &'static str {
        match self {
            Step::Key => "azworkspace-guide-key",
            Step::Runner => "azworkspace-guide-runner",
            Step::Domain => "azworkspace-guide-domain",
            Step::Mailbox => "azworkspace-guide-mailbox",
            Step::Team => "azworkspace-guide-team",
            Step::Page => "azworkspace-guide-page",
            Step::Database => "azworkspace-guide-database",
        }
    }

    /// The name scripts and ids know it by.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Step::Key => "key",
            Step::Runner => "runner",
            Step::Domain => "domain",
            Step::Mailbox => "mailbox",
            Step::Team => "team",
            Step::Page => "page",
            Step::Database => "database",
        }
    }

    /// Where its flow starts: the section and the view.
    pub(crate) const fn place(self) -> (Section, View) {
        match self {
            Step::Key => (Section::Servers, View::Servers),
            Step::Runner => (Section::Runners, View::Runners),
            Step::Domain => (Section::Domains, View::Domains),
            Step::Mailbox => (Section::Mail, View::Mailboxes),
            Step::Team => (Section::People, View::Groups),
            Step::Page => (Section::Pages, View::Pages),
            Step::Database => (Section::Databases, View::Databases),
        }
    }

    /// Whether the workspace has it already.
    pub(crate) const fn done(self, has: &Has) -> bool {
        match self {
            Step::Key => has.key,
            Step::Runner => has.runner,
            Step::Domain => has.domain,
            Step::Mailbox => has.mailbox,
            Step::Team => has.team,
            Step::Page => has.page,
            Step::Database => has.database,
        }
    }
}

/// What is left to set up, in the order of [`STEPS`]. Empty: the guide is gone.
pub(crate) fn left(has: &Has) -> Vec<Step> {
    STEPS.iter().copied().filter(|step| !step.done(has)).collect()
}

#[cfg(test)]
#[path = "ws_guide_test.rs"]
mod ws_guide_test;
