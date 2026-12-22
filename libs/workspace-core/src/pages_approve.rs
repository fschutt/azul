//! An approved page on its way to the machines: first the signed approval, which lets this build on the site and no other, then the file.
//! A machine that did not take the approval does not get the file: it would take any later version of the sender.

use crate::cli_line::Line;

/// A page that an admin approved, for the machines of one network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApprovePlan {
    /// The name of the network.
    pub network: String,
    /// The hosts of the page: each site gets its own approval.
    pub hosts: Vec<String>,
    /// The private copy of the `.sdt` file that was read.
    pub file: String,
    pub version: u64,
    /// Later versions of the same publisher that ask for nothing new may follow.
    pub later: bool,
}

impl ApprovePlan {
    fn approve_line(&self, host: &str) -> Line {
        let line = Line::new("azproxy").word("site").word("approve").arg(host).arg(&self.file).flag("--network", &self.network);
        if self.later {
            line.word("--later")
        } else {
            line
        }
    }

    /// The file goes to one site at a time, and to everybody there: how many visitors get it is not for the sender to say.
    fn deploy_line(&self, host: &str, scope: &str, name: &str) -> Line {
        Line::new("azproxy").word("deploy").arg(&self.file).flag("--site", host).flag("--percent", "100").flag(scope, name)
    }

    /// The commands a terminal types for the same, in order.
    #[must_use]
    pub fn commands(&self) -> Vec<String> {
        self.hosts.iter().map(|host| self.approve_line(host).finish()).chain(self.hosts.iter().map(|host| self.deploy_line(host, "--network", &self.network).finish())).collect()
    }

    /// The arguments of the approvals, one call for each host.
    #[must_use]
    pub fn approve_args(&self) -> Vec<Vec<String>> {
        self.hosts.iter().map(|host| self.approve_line(host).args()).collect()
    }

    /// The arguments of the calls that send the file to the whole network, one for each host.
    #[must_use]
    pub fn deploy_args(&self) -> Vec<Vec<String>> {
        self.hosts.iter().map(|host| self.deploy_line(host, "--network", &self.network).args()).collect()
    }

    /// The arguments of the calls that send the file to one machine, one for each host.
    #[must_use]
    pub fn deploy_args_to(&self, proxy: &str) -> Vec<Vec<String>> {
        self.hosts.iter().map(|host| self.deploy_line(host, "--proxy", proxy).args()).collect()
    }
}

#[cfg(test)]
#[path = "pages_approve_test.rs"]
mod pages_approve_test;
