//! A page that comes from a `.sdt` file on this computer. The workspace keeps where the file is and what it looked like when it
//! was sent last (its size, the time of its last change, its version); the file itself stays where the person has it, and
//! nothing is copied. A file that changed since is a new version to send; one that is gone is said with its path.

use serde::{Deserialize, Serialize};

use crate::{
    admin_model::{Id, Workspace},
    networks::NetworkKind,
    pages::{PageMode, PagesCtx},
    words::{Outcome, Words},
};

/// The longest path that is kept.
pub const PATH_MAX_CHARS: usize = 4096;

/// What a `.sdt` file says of itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageFile {
    pub path: String,
    /// The name of the site.
    pub name: String,
    pub hosts: Vec<String>,
    pub version: u64,
    /// The public key that signed it, in hexadecimal digits.
    pub publisher: String,
    pub bytes: u64,
    /// Seconds since 1970.
    pub modified: u64,
    /// It is an app: the servers need the app runner.
    pub needs_runner: bool,
    /// It talks to a database through the relay of the servers.
    pub needs_database: bool,
}

/// Where the file of a page is, and the file that was sent last.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageSource {
    pub path: String,
    pub bytes: u64,
    pub modified: u64,
    pub version: u64,
    /// The public key that signed it.
    #[serde(default)]
    pub publisher: String,
}

/// How the file on the disk stands against the one that was sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OnDisk {
    /// It is the file that was sent.
    Same,
    /// It changed: there may be a version to send.
    Changed,
    /// It is not there any more.
    Gone,
}

impl PageSource {
    /// The state of the file for the size and the time it has now (`None`: it is not there).
    #[must_use]
    pub fn on_disk(&self, stamp: Option<(u64, u64)>) -> OnDisk {
        match stamp {
            None => OnDisk::Gone,
            Some(stamp) if stamp == (self.bytes, self.modified) => OnDisk::Same,
            Some(_) => OnDisk::Changed,
        }
    }
}

/// Where a file goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PushPlan {
    pub path: String,
    /// The host name of the site.
    pub host: String,
    /// The name of the network.
    pub network: String,
    /// The names of its proxies.
    pub proxies: Vec<String>,
    /// What the person saw of the file: another version, or one of another publisher, is not sent in its place.
    pub version: u64,
    pub publisher: String,
}

/// Where a server is while a file goes to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PushStep {
    Copying,
    /// The server checks the file and makes it live.
    Checking,
    Done,
    Failed,
    /// It got the file and did not answer: the page may be live there.
    Unsure,
}

impl PushStep {
    /// The words for the person.
    #[must_use]
    pub fn words(self) -> Words {
        Words::new(match self {
            PushStep::Copying => "azworkspace-file-copying",
            PushStep::Checking => "azworkspace-file-checking",
            PushStep::Done => "azworkspace-file-done",
            PushStep::Failed => "azworkspace-file-failed",
            PushStep::Unsure => "azworkspace-file-unsure",
        })
    }
}

/// The last part of a path, for either kind of slash.
#[must_use]
pub fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

impl Workspace {
    /// The page that comes from the file at `path`.
    #[must_use]
    pub fn page_of_file(&self, path: &str) -> Option<&crate::pages::Page> {
        self.pages.list.iter().find(|page| page.source.as_ref().is_some_and(|source| source.path == path))
    }

    /// The plan that sends `file` to the network `network` under the host name `host`.
    ///
    /// # Errors
    ///
    /// The person may not; the host is no public name (`azworkspace-pages-address-invalid`) or another page has it
    /// (`-address-exists`); the network is not there or has no server (`azworkspace-file-no-servers`).
    pub fn plan_push(&self, c: &PagesCtx<'_>, file: &PageFile, host: &str, network: &str) -> Outcome<PushPlan> {
        // the same checks as the page that is made of it, on a copy: nothing is sent that could not be kept
        let mut trial = self.clone();
        trial.note_pushed(c, file, host, network)?;
        let host = crate::page_link::public_name(host, c.limits).ok_or_else(|| Words::new("azworkspace-pages-address-invalid").arg("name", host.trim()))?;
        let proxies = self.network_proxies(network);
        let name = self.network(network).map(|n| n.name.clone()).filter(|_| !proxies.is_empty()).ok_or_else(|| Words::new("azworkspace-file-no-servers"))?;
        Ok(PushPlan { path: file.path.clone(), host, network: name, proxies, version: file.version, publisher: file.publisher.clone() })
    }

    /// The file is on the servers of the network: the page is made, or the one that has this file or this address takes it.
    /// Answers its id.
    ///
    /// # Errors
    ///
    /// As [`Workspace::plan_push`], and a full list.
    pub fn note_pushed(&mut self, c: &PagesCtx<'_>, file: &PageFile, host: &str, network: &str) -> Outcome<Id> {
        self.may_change_pages(c)?;
        if self.network(network).is_none_or(|n| n.kind != NetworkKind::Pages) {
            return Err(Words::new("azworkspace-file-no-servers"));
        }
        let wanted = host.trim().trim_end_matches('.').to_ascii_lowercase();
        let known = self.page_of_file(&file.path).or_else(|| self.pages.list.iter().find(|p| p.address == wanted)).map(|p| p.id.clone());
        let id = match known {
            Some(id) => id,
            None => {
                let name = file_name(&file.path);
                // a file of the same name from another folder is another page: the host tells them apart
                let taken = self.pages.list.iter().any(|p| p.file.eq_ignore_ascii_case(name));
                let name = if taken { format!("{wanted}.sdt") } else { name.to_string() };
                let title = if file.name.trim().is_empty() || self.pages.list.iter().any(|p| p.name.eq_ignore_ascii_case(file.name.trim())) { wanted.clone() } else { file.name.clone() };
                self.add_page(c, &title, &name, PageMode::Proxy)?.id
            }
        };
        if self.page(&id).is_some_and(|p| p.mode != PageMode::Proxy) {
            self.set_page_mode(c, &id, PageMode::Proxy)?;
        }
        if self.page(&id).is_some_and(|p| p.address != wanted) {
            self.set_page_address(c, &id, host)?;
        }
        if self.page(&id).is_some_and(|p| !p.networks.iter().any(|n| n == network)) {
            self.set_page_network(c, &id, network, true)?;
        }
        if let Some(page) = self.pages.list.iter_mut().find(|p| p.id == id) {
            page.source = Some(PageSource { path: file.path.chars().take(PATH_MAX_CHARS).collect(), bytes: file.bytes, modified: file.modified, version: file.version, publisher: file.publisher.clone() });
        }
        Ok(id)
    }
}

#[cfg(test)]
#[path = "page_file_test.rs"]
mod page_file_test;
