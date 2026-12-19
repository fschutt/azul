//! The Overview's guide: "Set up your first ...". One entry per thing a workspace begins with (a key, a server, a
//! domain, a mailbox, a team, a page). An entry starts its flow. What is there already has no entry, so the list is
//! what is left to do, in the order it is done in, and it is gone when nothing is left (`apps/workspace/DASHBOARD.md`).
//!
//! Plain data: no widgets, nothing to open a window for.

use azworkspace_core::admin_model::Workspace;

use crate::ws_nav::{Section, View};

/// One thing to set up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Step {
    Key,
    Server,
    Domain,
    Mailbox,
    Team,
    Page,
}

/// The steps in the order they are done in: a server needs a key, a domain points at a server, a mailbox needs a
/// domain, a team has people, a page is published last.
pub(crate) const STEPS: [Step; 6] = [Step::Key, Step::Server, Step::Domain, Step::Mailbox, Step::Team, Step::Page];

/// What the workspace has, as far as the guide asks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Has {
    pub(crate) key: bool,
    pub(crate) server: bool,
    pub(crate) domain: bool,
    pub(crate) mailbox: bool,
    pub(crate) team: bool,
    pub(crate) page: bool,
}

impl Has {
    /// What `workspace` has. `key_chosen` says a key was made or pasted for the server that is being added. A server
    /// is added with its key, so a workspace with a server has had one.
    pub(crate) fn of(workspace: &Workspace, key_chosen: bool) -> Has {
        Has {
            key: key_chosen || !workspace.servers.is_empty(),
            server: !workspace.servers.is_empty(),
            domain: !workspace.domains.is_empty(),
            mailbox: !workspace.people.is_empty(),
            team: !workspace.groups.groups.is_empty(),
            page: !workspace.pages.list.is_empty(),
        }
    }
}

impl Step {
    /// The key of its words ("Set up your first server").
    pub(crate) const fn title(self) -> &'static str {
        match self {
            Step::Key => "azworkspace-guide-key",
            Step::Server => "azworkspace-guide-server",
            Step::Domain => "azworkspace-guide-domain",
            Step::Mailbox => "azworkspace-guide-mailbox",
            Step::Team => "azworkspace-guide-team",
            Step::Page => "azworkspace-guide-page",
        }
    }

    /// The name scripts and ids know it by.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Step::Key => "key",
            Step::Server => "server",
            Step::Domain => "domain",
            Step::Mailbox => "mailbox",
            Step::Team => "team",
            Step::Page => "page",
        }
    }

    /// Where its flow starts: the section and the view.
    pub(crate) const fn place(self) -> (Section, View) {
        match self {
            Step::Key => (Section::Servers, View::Keys),
            Step::Server => (Section::Servers, View::Servers),
            Step::Domain => (Section::Domains, View::Domains),
            Step::Mailbox => (Section::Mail, View::Mailboxes),
            Step::Team => (Section::People, View::Groups),
            Step::Page => (Section::Pages, View::Pages),
        }
    }

    /// Whether the workspace has it already.
    pub(crate) const fn done(self, has: &Has) -> bool {
        match self {
            Step::Key => has.key,
            Step::Server => has.server,
            Step::Domain => has.domain,
            Step::Mailbox => has.mailbox,
            Step::Team => has.team,
            Step::Page => has.page,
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
