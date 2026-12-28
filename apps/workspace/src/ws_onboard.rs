//! The first setup: what a page is called and says, and what is only known while the
//! window runs (the answer of a quick check). The pages, the answers and the place the user
//! stopped at are `Onboarding` of the core crate, saved with the workspace; this file has the
//! words and the transient state.

use azworkspace_core::{
    admin_model::{Chapter, Page},
    words::Words,
};

/// The answer of the one quick question of a page (never kept as a score).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Quick {
    #[default]
    Idle,
    Running,
    Good(Words),
    Problem(Words),
}

/// What the window knows of the first setup while it runs.
#[derive(Clone, Debug, Default)]
pub(crate) struct Transient {
    pub(crate) quick: Quick,
    /// "Who looks after your domain?": what the first page found and which way it is on.
    pub(crate) picker: crate::ws_picker::Picker,
}

/// The key of the title of a page.
#[must_use]
pub(crate) fn title(page: Page) -> &'static str {
    match page {
        Page::WebAddress => "azworkspace-ob-address-title",
        Page::Server => "azworkspace-ob-server-title",
        Page::Key => "azworkspace-ob-key-title",
        Page::Fingerprint => "azworkspace-ob-fingerprint-title",
        Page::HostCheck => "azworkspace-ob-hostcheck-title",
        Page::Install => "azworkspace-ob-install-title",
        Page::DnsLines => "azworkspace-ob-dns-title",
        Page::FirstAddress => "azworkspace-ob-first-title",
        Page::MoveMail => "azworkspace-ob-move-title",
        Page::Done => "azworkspace-ob-done-title",
    }
}

/// What stands beside or under the title of a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Beside {
    /// The title and the fields say it all.
    Nothing,
    /// A line under the title: what the person has to do or to wait for. The key of its words.
    Shown(&'static str),
    /// Behind the (?) after the title: worth knowing, needed by nobody. The key of its words.
    Help(&'static str),
}

/// What stands beside or under the title of a page.
#[must_use]
pub(crate) const fn beside(page: Page) -> Beside {
    match page {
        Page::WebAddress | Page::Server | Page::Key | Page::HostCheck | Page::FirstAddress | Page::MoveMail | Page::Done => Beside::Nothing,
        Page::Fingerprint => Beside::Shown("azworkspace-ob-fingerprint-lead"),
        Page::Install => Beside::Shown("azworkspace-ob-install-lead"),
        Page::DnsLines => Beside::Help("azworkspace-ob-dns-info"),
    }
}

/// The key of the name of a chapter of the left rail.
#[must_use]
pub(crate) fn chapter_name(chapter: Chapter) -> &'static str {
    match chapter {
        Chapter::Address => "azworkspace-ob-chapter-address",
        Chapter::Server => "azworkspace-ob-chapter-server",
        Chapter::SetUp => "azworkspace-ob-chapter-setup",
        Chapter::Connect => "azworkspace-ob-chapter-connect",
        Chapter::FirstMail => "azworkspace-ob-chapter-first",
        Chapter::Move => "azworkspace-ob-chapter-move",
    }
}

#[cfg(test)]
#[path = "ws_onboard_test.rs"]
mod ws_onboard_test;
