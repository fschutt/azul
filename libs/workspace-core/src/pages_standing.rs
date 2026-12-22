//! Who can put a new version of a site live without anybody: what the servers say of the approvals of their sites, and the call that ends it
//! for one publisher. A publisher stands on a site when its approval lets later versions follow, or when the site has no approval and fetches
//! its versions by itself (a link, a place of a drive). A site that gets its versions from AzWorkspace alone is no way in.

use crate::cli_line::Line;

/// What one machine says of one site.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StandingSite {
    /// The machine: the name its proxy has in the networks.
    pub proxy: String,
    pub host: String,
    /// The approval as `azproxy::approval::word_of` writes it: publisher, build, and `later` or `single`. `damaged` for one that cannot be read.
    pub approval: Option<String>,
    /// The publisher the site is pinned to, in digits.
    pub publisher: Option<String>,
    /// The site fetches its versions by itself.
    pub follows: bool,
    /// The version that is live, with its build.
    pub live: Option<(u64, String)>,
}

impl StandingSite {
    /// The publisher whose next version goes live here without anybody.
    #[must_use]
    pub fn stands(&self) -> Option<&str> {
        match &self.approval {
            Some(word) => word.strip_suffix(" later").and_then(|word| word.split(' ').next()),
            None => self.publisher.as_deref().filter(|_| self.follows),
        }
    }

    /// The site takes its next version by itself, and the machine does not say from whom: an older program, or a place without a
    /// publisher. That is no answer.
    #[must_use]
    pub fn is_unsaid(&self) -> bool {
        self.follows && self.approval.is_none() && self.publisher.is_none()
    }

    /// Whether an approval of `publisher` that lets later versions follow may be signed again without a person: the machine has none for
    /// the site, or the one it has is of this publisher and lets them follow too. Else somebody ended it, maybe on another computer.
    #[must_use]
    pub fn allows(&self, publisher: &str) -> bool {
        match &self.approval {
            None => true,
            Some(_) => self.stands() == Some(publisher),
        }
    }
}

/// What a network says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StandingRead {
    pub sites: Vec<StandingSite>,
    /// The machines that gave no answer.
    pub silent: Vec<String>,
}

/// The end of the rule for one publisher on one site, for every machine of a network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AskAgainPlan {
    pub network: String,
    pub host: String,
    /// 64 hexadecimal digits.
    pub publisher: String,
}

impl AskAgainPlan {
    fn line(&self) -> Line {
        Line::new("azproxy").word("site").word("ask-again").arg(&self.host).arg(&self.publisher).flag("--network", &self.network)
    }

    /// The command a terminal types for the same.
    #[must_use]
    pub fn command(&self) -> String {
        self.line().finish()
    }

    #[must_use]
    pub fn args(&self) -> Vec<String> {
        self.line().args()
    }
}

#[cfg(test)]
#[path = "pages_standing_test.rs"]
mod pages_standing_test;
