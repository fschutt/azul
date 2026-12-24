//! What the Overview offers to do ("What do you want to do?"): the few things that fit the person (`azworkspace_core::who`), each a row that
//! starts it. What is there already has no row, so the list is what is left, and it is gone when nothing is left
//! (`apps/workspace/DASHBOARD.md`).
//!
//! No row asks for something that another one needs first: the thing itself asks for its server or its domain at the moment it needs one, and
//! the app makes the keys by itself.
//!
//! Plain data: no widgets, nothing to open a window for.

use azworkspace_core::{admin_model::Mailbox, who::Who};

use crate::{
    ws::Ws,
    ws_nav::{Section, View},
    ws_shown::{has_groups, has_others},
};

/// One thing to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Step {
    Website,
    Email,
    Files,
    People,
    /// Into the workspace of somebody else, with the code of an invitation.
    Join,
    Ci,
    Server,
    Domain,
    Database,
}

/// Every thing to do, in the order in which an experienced person is offered them.
pub(crate) static STEPS: [Step; 9] = [Step::Website, Step::Email, Step::Files, Step::People, Step::Join, Step::Ci, Step::Server, Step::Domain, Step::Database];

/// What `who` is offered, the most wanted first.
pub(crate) const fn offered(who: Who) -> &'static [Step] {
    match who {
        // the question stands in the place of the offers
        Who::NotSaid => &[],
        Who::Business => &[Step::Website, Step::Email, Step::People, Step::Files],
        Who::Team => &[Step::People, Step::Files, Step::Email, Step::Join],
        Who::Builder => &[Step::Website, Step::Ci, Step::Database, Step::Server],
        Who::Experienced => &[Step::Website, Step::Email, Step::Ci, Step::Files, Step::People, Step::Server, Step::Domain, Step::Database],
    }
}

/// What the workspace has, as far as the offers ask.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Has {
    pub(crate) website: bool,
    pub(crate) email: bool,
    pub(crate) files: bool,
    pub(crate) people: bool,
    pub(crate) anything: bool,
    pub(crate) runner: bool,
    pub(crate) server: bool,
    pub(crate) domain: bool,
    pub(crate) database: bool,
}

impl Has {
    pub(crate) fn of(ws: &Ws) -> Has {
        let workspace = &ws.workspace;
        Has {
            website: !workspace.pages.list.is_empty(),
            email: workspace.onboarding.finished || workspace.people.iter().any(|person| person.mailbox == Mailbox::Yes),
            files: has_groups(ws),
            people: has_others(ws),
            anything: !workspace.is_empty() || ws.team.file.is_some(),
            runner: !workspace.runner_servers().is_empty(),
            server: !workspace.servers.is_empty(),
            domain: !workspace.domains.is_empty(),
            database: !workspace.databases.list.is_empty(),
        }
    }
}

impl Step {
    /// The key of its words ("Publish website").
    pub(crate) const fn title(self) -> &'static str {
        match self {
            Step::Website => "azworkspace-guide-website",
            Step::Email => "azworkspace-guide-email",
            Step::Files => "azworkspace-guide-files",
            Step::People => "azworkspace-guide-people",
            Step::Join => "azworkspace-guide-join",
            Step::Ci => "azworkspace-guide-ci",
            Step::Server => "azworkspace-guide-server",
            Step::Domain => "azworkspace-guide-domain",
            Step::Database => "azworkspace-guide-database",
        }
    }

    pub(crate) const fn icon(self) -> &'static str {
        match self {
            Step::Website => "public",
            Step::Email => "mail",
            Step::Files => "folder_shared",
            Step::People => "person_add",
            Step::Join => "login",
            Step::Ci => "play_circle",
            Step::Server => "dns",
            Step::Domain => "language",
            Step::Database => "storage",
        }
    }

    /// The name scripts and ids know it by.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Step::Website => "website",
            Step::Email => "email",
            Step::Files => "files",
            Step::People => "people",
            Step::Join => "join",
            Step::Ci => "ci",
            Step::Server => "server",
            Step::Domain => "domain",
            Step::Database => "database",
        }
    }

    /// Where it starts: the section and the view.
    pub(crate) const fn place(self) -> (Section, View) {
        match self {
            Step::Website => (Section::Pages, View::Pages),
            Step::Email => (Section::Mail, View::Mailboxes),
            Step::Files => (Section::People, View::Groups),
            Step::People | Step::Join => (Section::People, View::People),
            Step::Ci => (Section::Runners, View::CiJobs),
            Step::Server => (Section::Servers, View::Servers),
            Step::Domain => (Section::Domains, View::Domains),
            Step::Database => (Section::Databases, View::Databases),
        }
    }

    /// Whether the workspace has it already.
    pub(crate) const fn done(self, has: &Has) -> bool {
        match self {
            Step::Website => has.website,
            Step::Email => has.email,
            Step::Files => has.files,
            Step::People => has.people,
            // a workspace with something in it is not given up for another one
            Step::Join => has.anything,
            Step::Ci => has.runner,
            Step::Server => has.server,
            Step::Domain => has.domain,
            Step::Database => has.database,
        }
    }
}

/// What is left of the offers for the person, in their order. Empty: the list is gone.
pub(crate) fn left(who: Who, has: &Has) -> Vec<Step> {
    offered(who).iter().copied().filter(|step| !step.done(has)).collect()
}

#[cfg(test)]
#[path = "ws_guide_test.rs"]
mod ws_guide_test;
