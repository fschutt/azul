//! The repository's tabs on the leather strip: Code, Issues, Pull requests, Actions, Insights.
//! A count follows the name when the host said one ("Issues 42"); the phone has the short names
//! ("PRs 7") because its pills scroll sideways.

use azul_appkit::l10n::{grouped, t};

/// A tab of a repository page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RepoTab {
    Code,
    Issues,
    Pulls,
    Actions,
    Insights,
}

/// Every tab in the order of the strip.
pub static ALL: [RepoTab; 5] = [
    RepoTab::Code,
    RepoTab::Issues,
    RepoTab::Pulls,
    RepoTab::Actions,
    RepoTab::Insights,
];

impl RepoTab {
    /// The key of the tab's name.
    #[must_use]
    pub fn key(self, short: bool) -> &'static str {
        match (self, short) {
            (RepoTab::Code, _) => "azforge-tab-code",
            (RepoTab::Issues, _) => "azforge-tab-issues",
            (RepoTab::Pulls, false) => "azforge-tab-pulls",
            (RepoTab::Pulls, true) => "azforge-tab-pulls-short",
            (RepoTab::Actions, _) => "azforge-tab-actions",
            (RepoTab::Insights, _) => "azforge-tab-insights",
        }
    }

    /// The pill's text: the name, then the count when there is one.
    #[must_use]
    pub fn label(self, count: Option<u64>, short: bool) -> String {
        let name = t(self.key(short));
        match count {
            Some(n) => format!("{name} {}", grouped(n)),
            None => name,
        }
    }

    /// The Material icon of the tab (the phone's bottom bar may show it without the name).
    #[must_use]
    pub fn icon(self) -> &'static str {
        match self {
            RepoTab::Code => "code",
            RepoTab::Issues => "adjust",
            RepoTab::Pulls => "call_merge",
            RepoTab::Actions => "play_circle",
            RepoTab::Insights => "insights",
        }
    }
}

#[cfg(test)]
#[path = "tabs_test.rs"]
mod tabs_test;
