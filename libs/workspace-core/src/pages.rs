//! Pages: the pages the company publishes, how each is served, and the machines that serve them.
//!
//! A page is one `.sdt` file in the synced folder. Per page the company picks a mode. A **Link**
//! page is served from its share link: it has no machine and no address of its own. A **Proxy**
//! page is served by one or more Pages VMs, under an address the company owns. A Pages VM is a
//! server with the role [`ServerRole::Pages`]: its address, its key and its health are the
//! server's; the machines are made and installed by the VM provider layer, never here.
//!
//! This module holds what the company decides: the list of pages, each one's mode, address, VMs
//! and share link, its versions (which one is live, rolling back, pausing) and the last news of
//! its certificate. A share link is kept only in the part that does not open the page
//! ([`crate::page_link`]). No network and no clock: a caller passes the day.
//!
//! Every command checks who acts first, then the shape of the request, then the caps. It changes
//! nothing when it refuses, and raises `rev` by one when it changes something.

use azlin_mesh::heard::{Everybody, Still};
use serde::{Deserialize, Serialize};

use crate::{
    admin_model::{Action, Added, Id, Server, ServerRole, Workspace},
    checks::{Check, Level},
    dns_writer::Wanted,
    limits::{cap_text, Limits},
    networks::{heal_page_networks, NetworkKind},
    page_link::{parse_share_link, public_name, ShareLink, SharePart},
    pages_backend::Removal,
    pages_net::{Preview, ProxyReport, Rollout, RolloutEvent},
    words::{Outcome, Words},
};

/// How many days before the end of its certificate a page says so.
pub const CERTIFICATE_WARN_DAYS: u32 = 14;

/// How a page is served.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PageMode {
    /// From its share link: no machine, no address of its own.
    Link,
    /// By Pages VMs, under the company's own address.
    Proxy,
}

impl PageMode {
    /// Both modes, in the order the screens show them.
    pub const ALL: [PageMode; 2] = [PageMode::Link, PageMode::Proxy];

    /// The modes a page can be given, the one of a new page first. Nothing serves a Link page yet, so none is made: a
    /// page that is one stays one until somebody gives it servers. `PageMode::Link` comes back here with the page that
    /// opens it.
    pub const OFFERED: &'static [PageMode] = &[PageMode::Proxy];

    /// The modes the card of a page shows: the offered ones, and the one it has.
    #[must_use]
    pub fn choices(self) -> Vec<PageMode> {
        PageMode::ALL.into_iter().filter(|mode| *mode == self || PageMode::OFFERED.contains(mode)).collect()
    }

    /// The name of the mode, as a localization key.
    #[must_use]
    pub fn label(self) -> Words {
        Words::new(match self {
            PageMode::Link => "azworkspace-pages-mode-link",
            PageMode::Proxy => "azworkspace-pages-mode-proxy",
        })
    }
}

/// One version of a page that has come in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageVersion {
    /// `v1`, `v2`, ...
    pub label: String,
    /// The day it came in.
    pub day: u32,
}

/// A page of the company.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    /// `pag-<n>`.
    pub id: Id,
    /// "Company site".
    pub name: String,
    /// The file in the synced folder: a name, never a path (`Site.sdt`).
    pub file: String,
    pub mode: PageMode,
    /// The address visitors type (a Proxy page): `www.example.org`. Empty for a Link page.
    pub address: String,
    /// The Pages VMs that serve it, by server id (a Proxy page).
    pub vms: Vec<Id>,
    /// The share link (a Link page): the part that does not open the page.
    pub link: Option<ShareLink>,
    /// The versions that came in, the oldest first.
    pub versions: Vec<PageVersion>,
    /// The label of the version that is served.
    pub live: Option<String>,
    /// Whether a new version becomes the live one at once. Off after the live one was picked.
    pub follow_newest: bool,
    /// The number the next version gets.
    pub next_version: u32,
    /// The day the page was added.
    pub added_on: u32,
    /// The day its certificate ends, when a VM has told.
    pub cert_until: Option<u32>,
    /// What the last look at the page found (the page answers, the certificate).
    pub checks: Vec<Check>,
    /// When it was looked at (seconds since 1970; 0: never).
    pub checked_at: u64,
    /// The networks that serve it (a Proxy page): its machines are theirs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub networks: Vec<Id>,
    /// The share of the visitors that gets a staged version, while the others keep the live one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollout: Option<Rollout>,
    /// What was rolled out and when, the oldest first: what a watcher of a release reads.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<RolloutEvent>,
    /// The preview links in force: the version and the end of each, never the link.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub previews: Vec<Preview>,
    /// What each machine reported at the last look, one report each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reports: Vec<ProxyReport>,
    /// Whether this Proxy page is pinned in memory on its proxies.
    #[serde(default, skip_serializing_if = "is_false")]
    pub pin_in_memory: bool,
    /// The `.sdt` file on this computer that the page comes from, when it was opened from one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<crate::page_file::PageSource>,
    /// The app of a site that this program made, and the name of its admin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<crate::new_site::PageApp>,
}

impl Page {
    /// How many of the servers that answered the last look and have the page say that it is paused, and how many these are.
    #[must_use]
    pub fn paused_on(&self) -> (usize, usize) {
        let answered = self.reports.iter().filter(|report| report.reachable && (report.paused || report.live.is_some() || !report.staged.is_empty()));
        (answered.clone().filter(|report| report.paused).count(), answered.count())
    }

    /// Whether every server that has the page says that it is paused.
    #[must_use]
    pub fn is_paused(&self) -> bool {
        let (paused, answered) = self.paused_on();
        paused > 0 && paused == answered
    }

    /// A page that nothing serves yet.
    pub(crate) fn named(id: &str, name: &str, mode: PageMode) -> Page {
        Page {
            id: id.to_string(),
            name: name.to_string(),
            file: String::new(),
            mode,
            address: String::new(),
            vms: Vec::new(),
            link: None,
            versions: Vec::new(),
            live: None,
            follow_newest: true,
            next_version: 1,
            added_on: 0,
            cert_until: None,
            checks: Vec::new(),
            checked_at: 0,
            networks: Vec::new(),
            rollout: None,
            history: Vec::new(),
            previews: Vec::new(),
            reports: Vec::new(),
            pin_in_memory: false,
            source: None,
            app: None,
        }
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// The pages' side of the workspace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pages {
    pub list: Vec<Page>,
    /// The next number for an id.
    pub counter: u64,
    /// Raised by every change. The page record the controller writes carries it.
    pub rev: u64,
}

impl Default for Pages {
    fn default() -> Pages {
        Pages { list: Vec::new(), counter: 1, rev: 0 }
    }
}

impl Pages {
    /// The page with this id.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Page> {
        self.list.iter().find(|p| p.id == id)
    }

    pub(crate) fn get_mut(&mut self, id: &str) -> Option<&mut Page> {
        self.list.iter_mut().find(|p| p.id == id)
    }

    fn next_id(&mut self) -> Id {
        let id = format!("pag-{}", self.counter);
        self.counter += 1;
        id
    }
}

/// Who acts, and the caps that hold.
#[derive(Clone, Copy, Debug)]
pub struct PagesCtx<'a> {
    /// The address of the person who acts.
    pub actor: &'a str,
    /// Today as a day number.
    pub today: u32,
    /// The caps.
    pub limits: &'a Limits,
}

/// One line of the list of pages, with what the screens show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageRow {
    pub id: Id,
    pub name: String,
    pub file: String,
    pub mode: PageMode,
    /// The address (a Proxy page), else empty.
    pub address: String,
    /// The Pages VMs that serve it: id and name.
    pub vms: Vec<(Id, String)>,
    /// The live version.
    pub live: Option<String>,
    /// The share link (a Link page).
    pub link: Option<ShareLink>,
    /// The worst thing found: red when the page does not answer.
    pub level: Level,
    /// The state in words.
    pub state: Words,
    /// The names of the networks that serve it (a Proxy page).
    pub networks: Vec<String>,
    /// The versions that wait after the live one.
    pub staged: Vec<String>,
    /// The share of the visitors that gets a staged version: its label and the percent.
    pub rollout: Option<(String, u8)>,
    /// Whether every machine of the network says the same, in words, and how bad it is when not.
    pub agree: Words,
    pub agree_level: Level,
    /// The worst thing that does not work on a machine that answered ([`crate::pages_net::PageTrouble`]).
    pub trouble_level: Level,
    /// Whether the page is kept pinned in memory on its proxies.
    pub pinned: bool,
}

fn limit(key: &str, max: usize) -> Words {
    Words::new(key).arg("max", max)
}

fn lower(text: &str) -> String {
    text.trim().to_lowercase()
}

/// How a machine answers: the worst thing its last look found, or that it has not been heard from.
pub(crate) fn server_report_state(server: &Server) -> (Level, Words) {
    match server.checks.iter().max_by_key(|c| c.level) {
        None => (Level::Warn, Words::new("azworkspace-pages-vm-state-unknown")),
        Some(check) if check.level == Level::Ok => (Level::Ok, Words::new("azworkspace-pages-vm-state-ok")),
        Some(check) => (check.level, check.words.clone()),
    }
}

/// The name of a file for a page: a name and no path, ending in `.sdt`.
fn clean_file(text: &str, limits: &Limits) -> Outcome<String> {
    let file = text.trim();
    if file.is_empty() {
        return Err(Words::new("azworkspace-pages-file-empty"));
    }
    if file.chars().count() > limits.file_chars {
        return Err(limit("azworkspace-pages-file-too-long", limits.file_chars));
    }
    if !file.to_ascii_lowercase().ends_with(".sdt") {
        return Err(Words::new("azworkspace-pages-file-not-sdt"));
    }
    let stem = file.get(..file.len() - ".sdt".len()).unwrap_or_default();
    let odd = file.chars().any(|c| c == '/' || c == '\\' || c.is_control());
    if odd || file.starts_with("..") || stem.trim().is_empty() {
        return Err(Words::new("azworkspace-pages-file-name"));
    }
    Ok(file.to_string())
}

/// The name a page gets from its file when the person gave none: `Site.sdt` is `Site`.
fn name_from_file(file: &str) -> String {
    file.rsplit_once('.').map_or(file, |(stem, _)| stem).to_string()
}

/// The level of a server a page leans on: the worst thing its last look found. A server that was
/// never looked at is a warning (nobody has heard from it).
fn server_level(server: &Server) -> Level {
    server.checks.iter().map(|c| c.level).max().unwrap_or(Level::Warn)
}

impl Workspace {
    /// The Pages VMs: the servers with the role of one.
    #[must_use]
    pub fn pages_vm_servers(&self) -> Vec<&Server> {
        self.servers.iter().filter(|s| s.roles.contains(&ServerRole::Pages)).collect()
    }

    /// The state of one page: its level and the words. The first thing that is not right says.
    #[must_use]
    pub fn page_state(&self, page: &Page, today: u32) -> (Level, Words) {
        // what the servers say, never what was only pressed; and before the checks, because a paused page answers 503
        match page.paused_on() {
            (0, _) => {}
            (paused, answered) if paused == answered => return (Level::Warn, Words::new("azworkspace-pages-state-paused")),
            (paused, answered) => return (Level::Fail, Words::new("azworkspace-pages-state-paused-partly").arg("count", paused.to_string()).arg("all", answered.to_string())),
        }
        if let Some(check) = page.checks.iter().find(|c| c.level == Level::Fail) {
            return (Level::Fail, check.words.clone());
        }
        match page.mode {
            PageMode::Link => {
                if page.link.is_none() {
                    return (Level::Warn, Words::new("azworkspace-pages-state-no-link"));
                }
            }
            PageMode::Proxy => {
                if page.address.is_empty() {
                    return (Level::Warn, Words::new("azworkspace-pages-state-no-address"));
                }
                let vms: Vec<&Server> = page.vms.iter().filter_map(|id| self.server(id)).collect();
                if vms.is_empty() {
                    return (Level::Warn, Words::new("azworkspace-pages-state-no-vm"));
                }
                if let Some(down) = vms.iter().find(|s| server_level(s) == Level::Fail) {
                    return (Level::Fail, Words::new("azworkspace-pages-state-vm-down").arg("vm", &down.name));
                }
                if let Some(until) = page.cert_until {
                    if until < today {
                        return (Level::Fail, Words::new("azworkspace-pages-state-cert-ended"));
                    }
                    if until - today <= CERTIFICATE_WARN_DAYS {
                        return (Level::Warn, Words::new("azworkspace-pages-state-cert-soon").arg("days", until - today));
                    }
                }
                let trouble = page.reports.iter().filter(|report| report.reachable).flat_map(|report| &report.troubles).max_by_key(|trouble| trouble.level());
                if let Some(trouble) = trouble.filter(|trouble| trouble.level() == Level::Fail) {
                    return (Level::Fail, trouble.words());
                }
                if let Some(quiet) = vms.iter().find(|s| server_level(s) == Level::Warn) {
                    return (Level::Warn, Words::new("azworkspace-pages-state-vm-quiet").arg("vm", &quiet.name));
                }
                if let crate::pages_net::Agreement::Differs { odd, .. } = self.page_agreement(page) {
                    return (Level::Warn, Words::new("azworkspace-pages-state-differs").arg("count", odd.len()));
                }
                if let Some(trouble) = trouble {
                    return (trouble.level(), trouble.words());
                }
            }
        }
        if let Some(check) = page.checks.iter().max_by_key(|c| c.level).filter(|c| c.level > Level::Ok) {
            return (check.level, check.words.clone());
        }
        if page.live.is_none() {
            return (Level::Warn, Words::new("azworkspace-pages-state-no-version"));
        }
        if let Some(rollout) = &page.rollout {
            return (Level::Ok, Words::new("azworkspace-pages-state-rollout").arg("version", &rollout.version).arg("percent", rollout.percent));
        }
        let ok = match page.mode {
            PageMode::Link => "azworkspace-pages-state-link-ok",
            PageMode::Proxy => "azworkspace-pages-state-proxy-ok",
        };
        (Level::Ok, Words::new(ok))
    }

    /// The lines of the list of pages.
    #[must_use]
    pub fn page_rows(&self, today: u32) -> Vec<PageRow> {
        self.pages
            .list
            .iter()
            .map(|page| {
                let (level, state) = self.page_state(page, today);
                let (agree, agree_level) = self.page_agreement(page).words(&|proxy| self.proxy_label(proxy));
                PageRow {
                    id: page.id.clone(),
                    name: page.name.clone(),
                    file: page.file.clone(),
                    mode: page.mode,
                    address: page.address.clone(),
                    vms: page.vms.iter().map(|id| (id.clone(), self.server(id).map_or_else(|| id.clone(), |s| s.name.clone()))).collect(),
                    live: page.live.clone(),
                    link: page.link.clone(),
                    level,
                    state,
                    networks: self.networks_of_page(page).iter().map(|n| n.name.clone()).collect(),
                    staged: page.staged_versions().iter().map(|v| v.label.clone()).collect(),
                    rollout: page.rollout.as_ref().map(|r| (r.version.clone(), r.percent)),
                    agree,
                    agree_level,
                    trouble_level: page.reports.iter().filter(|report| report.reachable).map(ProxyReport::level).max().unwrap_or(Level::Ok),
                    pinned: page.pin_in_memory,
                }
            })
            .collect()
    }

    /// The page with this id.
    #[must_use]
    pub fn page(&self, id: &str) -> Option<&Page> {
        self.pages.get(id)
    }

    /// The sentence that says what the proxy does with a page: it reads it in clear text, visitors
    /// see it anyway, the storage never does. `None` when no VM is named.
    #[must_use]
    pub fn clear_text_words(&self, vms: &[Id]) -> Option<Words> {
        let names: Vec<String> = vms.iter().filter_map(|id| self.server(id)).map(|s| s.name.clone()).collect();
        match names.as_slice() {
            [] => None,
            [one] => Some(Words::new("azworkspace-pages-clear-text").arg("vm", one)),
            many => Some(Words::new("azworkspace-pages-clear-text-many").arg("vms", many.join(", "))),
        }
    }

    /// The zone that holds the address of a Proxy page: the domain of the workspace the address is
    /// in or under. `None` when the company has no such domain (the lines are then copied by hand).
    #[must_use]
    pub fn page_zone(&self, address: &str) -> Option<String> {
        let address = lower(address);
        self.domains
            .iter()
            .map(|d| d.name.to_ascii_lowercase())
            .filter(|d| address == *d || address.ends_with(&format!(".{d}")))
            .max_by_key(String::len)
    }

    /// The DNS lines of a Proxy page: one address line per Pages VM whose address is known. The zone
    /// is the company's domain that holds the address, or the last two labels of the address.
    ///
    /// # Errors
    ///
    /// The page is not there (`azworkspace-pages-unknown`), is no Proxy page
    /// (`-address-needs-proxy`), has no address yet (`-address-empty`) or no VM (`-state-no-vm`).
    pub fn page_wanted(&self, id: &str) -> Outcome<Wanted> {
        let page = self.pages.get(id).ok_or_else(|| Words::new("azworkspace-pages-unknown"))?;
        if page.mode != PageMode::Proxy {
            return Err(Words::new("azworkspace-pages-address-needs-proxy"));
        }
        if page.address.is_empty() {
            return Err(Words::new("azworkspace-pages-address-empty"));
        }
        let ips: Vec<String> = page.vms.iter().filter_map(|v| self.server(v)).map(|s| s.ipv4.clone().unwrap_or_else(|| s.host.clone())).collect();
        if ips.is_empty() {
            return Err(Words::new("azworkspace-pages-state-no-vm"));
        }
        let zone = self.page_zone(&page.address).unwrap_or_else(|| {
            let labels: Vec<&str> = page.address.split('.').collect();
            labels[labels.len().saturating_sub(2)..].join(".")
        });
        Ok(Wanted::page(&zone, &page.address, &ips))
    }

    pub(crate) fn may_change_pages(&self, c: &PagesCtx<'_>) -> Outcome<()> {
        let role = self.acting_role(c.actor).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", c.actor))?;
        if role.allows(Action::ManageServers) {
            Ok(())
        } else {
            Err(Words::new("azworkspace-pages-not-allowed"))
        }
    }

    pub(crate) fn the_page(&mut self, id: &str) -> Outcome<&mut Page> {
        self.pages.get_mut(id).ok_or_else(|| Words::new("azworkspace-pages-unknown"))
    }

    // ---- pages ----

    /// Adds a page: a file of the synced folder, served as a Link page or a Proxy page. The page
    /// has no address, no VM and no link yet.
    ///
    /// # Errors
    ///
    /// The actor may not (`azworkspace-pages-not-allowed`); the file is empty, too long, no name
    /// or no `.sdt` file (`-file-empty`, `-file-too-long`, `-file-name`); the file or the name is
    /// a page already (`-file-exists`, `-name-exists`); the list is full (`-limit-pages`).
    pub fn add_page(&mut self, c: &PagesCtx<'_>, name: &str, file: &str, mode: PageMode) -> Outcome<Added> {
        self.may_change_pages(c)?;
        let file = clean_file(file, c.limits)?;
        let fallback = name_from_file(&file);
        let typed = if name.trim().is_empty() { fallback.as_str() } else { name.trim() };
        let (name, cut) = cap_text(typed, c.limits.name_chars, "azworkspace-limit-name");
        if self.pages.list.iter().any(|p| lower(&p.file) == lower(&file)) {
            return Err(Words::new("azworkspace-pages-file-exists").arg("file", &file));
        }
        if self.pages.list.iter().any(|p| lower(&p.name) == lower(&name)) {
            return Err(Words::new("azworkspace-pages-name-exists").arg("name", &name));
        }
        if self.pages.list.len() >= c.limits.pages {
            return Err(limit("azworkspace-pages-limit-pages", c.limits.pages));
        }
        let id = self.pages.next_id();
        self.pages.list.push(Page { file, added_on: c.today, ..Page::named(&id, &name, mode) });
        self.pages.rev += 1;
        Ok(Added { id, notes: cut.into_iter().collect() })
    }

    /// Gives a page another name.
    ///
    /// # Errors
    ///
    /// The actor may not; the page is not there (`-unknown`); the name is empty (`-name-empty`) or
    /// another page has it (`-name-exists`).
    pub fn rename_page(&mut self, c: &PagesCtx<'_>, id: &str, name: &str) -> Outcome<Vec<Words>> {
        self.may_change_pages(c)?;
        let typed = name.trim();
        if typed.is_empty() {
            return Err(Words::new("azworkspace-pages-name-empty"));
        }
        let (name, cut) = cap_text(typed, c.limits.name_chars, "azworkspace-limit-name");
        if self.pages.list.iter().any(|p| p.id != id && lower(&p.name) == lower(&name)) {
            return Err(Words::new("azworkspace-pages-name-exists").arg("name", &name));
        }
        self.the_page(id)?.name = name;
        self.pages.rev += 1;
        Ok(cut.into_iter().collect())
    }

    /// Changes how a page is served. A Link page has no address and no VM, and a Proxy page has no
    /// share link: what the page leaves behind is dropped, and the notes say so.
    ///
    /// # Errors
    ///
    /// The actor may not; the page is not there.
    pub fn set_page_mode(&mut self, c: &PagesCtx<'_>, id: &str, mode: PageMode) -> Outcome<Vec<Words>> {
        self.may_change_pages(c)?;
        let page = self.the_page(id)?;
        if page.mode == mode {
            return Ok(Vec::new());
        }
        let mut notes = Vec::new();
        page.mode = mode;
        match mode {
            PageMode::Link => {
                if !page.address.is_empty() || !page.vms.is_empty() {
                    notes.push(Words::new("azworkspace-pages-mode-cleared-proxy"));
                }
                page.address.clear();
                page.vms.clear();
                page.cert_until = None;
                page.networks.clear();
                page.rollout = None;
                page.previews.clear();
                page.reports.clear();
                page.pin_in_memory = false;
            }
            PageMode::Proxy => {
                if page.link.take().is_some() {
                    notes.push(Words::new("azworkspace-pages-mode-cleared-link"));
                }
            }
        }
        self.pages.rev += 1;
        Ok(notes)
    }

    /// Sets the address visitors type for a Proxy page.
    ///
    /// # Errors
    ///
    /// The actor may not; the page is not there; it is a Link page (`-address-needs-proxy`); the
    /// text is empty (`-address-empty`) or no name a visitor can type (`-address-invalid`); another
    /// page has the address (`-address-exists`).
    pub fn set_page_address(&mut self, c: &PagesCtx<'_>, id: &str, text: &str) -> Outcome<()> {
        self.may_change_pages(c)?;
        if self.pages.get(id).ok_or_else(|| Words::new("azworkspace-pages-unknown"))?.mode != PageMode::Proxy {
            return Err(Words::new("azworkspace-pages-address-needs-proxy"));
        }
        if text.trim().is_empty() {
            return Err(Words::new("azworkspace-pages-address-empty"));
        }
        let address = public_name(text, c.limits).ok_or_else(|| Words::new("azworkspace-pages-address-invalid").arg("name", text.trim()))?;
        if self.pages.list.iter().any(|p| p.id != id && p.address == address) {
            return Err(Words::new("azworkspace-pages-address-exists").arg("name", &address));
        }
        let old = std::mem::replace(&mut self.the_page(id)?.address, address);
        // the new address is another site for the servers, and it has no database until it is bound
        if !self.pages.list.iter().any(|p| p.address == old) {
            self.databases.list.iter_mut().for_each(|db| db.bindings.retain(|binding| old.is_empty() || !binding.host.eq_ignore_ascii_case(&old)));
        }
        self.pages.rev += 1;
        Ok(())
    }

    /// Puts a Pages VM among the machines that serve a Proxy page, or takes it out.
    ///
    /// # Errors
    ///
    /// The actor may not; the page is not there; it is a Link page (`-vm-needs-proxy`); the server
    /// is no Pages VM (`-vm-not-a-vm`); the page has the most VMs it may (`-limit-vms`).
    pub fn set_page_vm(&mut self, c: &PagesCtx<'_>, id: &str, vm: &str, on: bool) -> Outcome<()> {
        self.may_change_pages(c)?;
        if self.pages.get(id).ok_or_else(|| Words::new("azworkspace-pages-unknown"))?.mode != PageMode::Proxy {
            return Err(Words::new("azworkspace-pages-vm-needs-proxy"));
        }
        if self.pages.get(id).is_some_and(|p| !p.networks.is_empty()) {
            return Err(Words::new("azworkspace-pages-vm-from-network"));
        }
        if on && !self.pages_vm_servers().iter().any(|s| s.id == vm) {
            return Err(Words::new("azworkspace-pages-vm-not-a-vm"));
        }
        let page = self.the_page(id)?;
        let there = page.vms.iter().any(|v| v == vm);
        if on == there {
            return Ok(());
        }
        if on {
            if page.vms.len() >= c.limits.page_vms {
                return Err(limit("azworkspace-pages-limit-vms", c.limits.page_vms));
            }
            page.vms.push(vm.to_string());
        } else {
            page.vms.retain(|v| v != vm);
        }
        self.pages.rev += 1;
        Ok(())
    }

    /// Reads a pasted share link into the page. Only the part that does not open the page is kept;
    /// the part that does is handed back, to go into the key store.
    ///
    /// # Errors
    ///
    /// The actor may not; the page is not there; it is a Proxy page (`-link-needs-link`); the link
    /// is refused for one of the reasons of [`parse_share_link`].
    pub fn set_page_link(&mut self, c: &PagesCtx<'_>, id: &str, text: &str) -> Outcome<SharePart> {
        self.may_change_pages(c)?;
        if self.pages.get(id).ok_or_else(|| Words::new("azworkspace-pages-unknown"))?.mode != PageMode::Link {
            return Err(Words::new("azworkspace-pages-link-needs-link"));
        }
        let (link, part) = parse_share_link(text, c.today, c.limits)?;
        self.the_page(id)?.link = Some(link);
        self.pages.rev += 1;
        Ok(part)
    }

    /// Takes the share link out of a Link page: it is not served until it has a new one.
    ///
    /// # Errors
    ///
    /// The actor may not; the page is not there.
    pub fn clear_page_link(&mut self, c: &PagesCtx<'_>, id: &str) -> Outcome<()> {
        self.may_change_pages(c)?;
        if self.the_page(id)?.link.take().is_some() {
            self.pages.rev += 1;
        }
        Ok(())
    }

    /// Sets whether a Proxy page is kept pinned in memory on its proxies.
    ///
    /// # Errors
    ///
    /// The actor may not; the page is not there; it is a Link page (`-pin-needs-proxy`).
    pub fn set_page_pinned(&mut self, c: &PagesCtx<'_>, id: &str, pinned: bool) -> Outcome<()> {
        self.may_change_pages(c)?;
        if self.pages.get(id).ok_or_else(|| Words::new("azworkspace-pages-unknown"))?.mode != PageMode::Proxy {
            return Err(Words::new("azworkspace-pages-pin-needs-proxy"));
        }
        self.note_page_pinned(id, pinned)
    }

    /// Records that the proxies now keep `id` pinned (or unpinned) in memory.
    ///
    /// # Errors
    ///
    /// The page is not there (`azworkspace-pages-unknown`).
    pub fn note_page_pinned(&mut self, id: &str, pinned: bool) -> Outcome<()> {
        let page = self.the_page(id)?;
        if page.pin_in_memory != pinned {
            page.pin_in_memory = pinned;
            self.pages.rev += 1;
        }
        Ok(())
    }

    /// Takes a page that every server has removed out of the list: the page is the one the servers confirmed.
    ///
    /// ```compile_fail,E0308
    /// use azworkspace_core::{admin_model::Workspace, pages::PagesCtx};
    /// fn forget(workspace: &mut Workspace, c: &PagesCtx<'_>, page: &str) {
    ///     let _ = workspace.remove_page(c, page);
    /// }
    /// ```
    ///
    /// With the proof it does:
    ///
    /// ```
    /// use azlin_mesh::heard::Everybody;
    /// use azworkspace_core::{admin_model::Workspace, pages::PagesCtx, pages_backend::Removal};
    /// fn forget(workspace: &mut Workspace, c: &PagesCtx<'_>, page: &Everybody<'_, Removal>) {
    ///     let _ = workspace.remove_page(c, page);
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// The actor may not; the page is not there; a server of its networks was not asked, because it joined since (`-remove-not-asked`).
    pub fn remove_page(&mut self, c: &PagesCtx<'_>, gone: &Everybody<'_, Removal>) -> Outcome<()> {
        match gone.still(|removal| self.proxies_of_page(removal.page())) {
            Still::All(removal) => self.take_off_list(c, removal.page()),
            Still::NotAsked(new) => {
                let names: Vec<String> = new.iter().map(|proxy| self.proxy_label(proxy)).collect();
                Err(Words::new("azworkspace-pages-remove-not-asked").arg("servers", names.join(", ")))
            }
        }
    }

    /// Takes a page out of the list and nowhere else: the file stays where it is, and so does the site on its servers.
    /// [`Workspace::remove_page`] is for a page that servers have.
    ///
    /// # Errors
    ///
    /// The actor may not; the page is not there.
    pub fn take_off_list(&mut self, c: &PagesCtx<'_>, id: &str) -> Outcome<()> {
        self.may_change_pages(c)?;
        let address = self.the_page(id)?.address.clone();
        self.pages.list.retain(|p| p.id != id);
        self.pages.rev += 1;
        // a page that is gone uses no database
        self.databases.list.iter_mut().for_each(|db| db.bindings.retain(|binding| address.is_empty() || !binding.host.eq_ignore_ascii_case(&address)));
        Ok(())
    }

    // ---- versions ----

    /// Makes the version `label` the live one. The newest makes the page follow the newest again;
    /// an older one stops that, so that a version that comes in later does not take its place.
    ///
    /// # Errors
    ///
    /// The actor may not; the page is not there; the version is not (`-version-unknown`).
    pub fn set_page_live(&mut self, c: &PagesCtx<'_>, id: &str, label: &str) -> Outcome<()> {
        self.may_change_pages(c)?;
        let page = self.the_page(id)?;
        if !page.versions.iter().any(|v| v.label == label) {
            return Err(Words::new("azworkspace-pages-version-unknown").arg("version", label));
        }
        page.follow_newest = page.versions.last().is_some_and(|v| v.label == label);
        page.live = Some(label.to_string());
        page.rollout = None;
        self.pages.rev += 1;
        Ok(())
    }

    /// Goes back to the version before the live one, and returns its label.
    ///
    /// # Errors
    ///
    /// The actor may not; the page is not there; there is none before the live one (`-no-older`).
    pub fn roll_back_page(&mut self, c: &PagesCtx<'_>, id: &str) -> Outcome<String> {
        self.may_change_pages(c)?;
        let page = self.the_page(id)?;
        if page.rollout.take().is_some() {
            // the visitors go back to the live version: nothing older is needed
            let live = page.live.clone().ok_or_else(|| Words::new("azworkspace-pages-no-older"))?;
            self.pages.rev += 1;
            return Ok(live);
        }
        let at = page.live.as_ref().and_then(|live| page.versions.iter().position(|v| v.label == *live));
        let older = at.and_then(|at| at.checked_sub(1)).and_then(|at| page.versions.get(at)).ok_or_else(|| Words::new("azworkspace-pages-no-older"))?;
        let label = older.label.clone();
        page.live = Some(label.clone());
        page.follow_newest = false;
        self.pages.rev += 1;
        Ok(label)
    }

    // ---- what the controller and the machines tell (no person acts) ----

    /// A new version of the page came in, today. Returns its label. It becomes the live one when
    /// the page follows the newest. The list keeps the newest versions it may; the live one stays.
    ///
    /// # Errors
    ///
    /// The page is not there (`azworkspace-pages-unknown`).
    pub fn note_page_version(&mut self, id: &str, today: u32, limits: &Limits) -> Outcome<String> {
        let page = self.the_page(id)?;
        let label = format!("v{}", page.next_version);
        page.next_version += 1;
        page.versions.push(PageVersion { label: label.clone(), day: today });
        if page.follow_newest && page.rollout.is_none() {
            page.live = Some(label.clone());
        }
        while page.versions.len() > limits.page_versions {
            match page.versions.iter().position(|v| Some(&v.label) != page.live.as_ref()) {
                Some(at) => {
                    page.versions.remove(at);
                }
                None => break,
            }
        }
        let kept: Vec<String> = page.versions.iter().map(|v| v.label.clone()).collect();
        if page.rollout.as_ref().is_some_and(|r| !kept.contains(&r.version)) {
            page.rollout = None;
        }
        page.previews.retain(|p| kept.contains(&p.version));
        self.pages.rev += 1;
        Ok(label)
    }

    /// The day the certificate of the page ends, as a VM reports it.
    ///
    /// # Errors
    ///
    /// The page is not there (`azworkspace-pages-unknown`).
    pub fn note_page_certificate(&mut self, id: &str, until: Option<u32>) -> Outcome<()> {
        self.the_page(id)?.cert_until = until;
        Ok(())
    }

    /// The share link of the page is gone, because the part that opens it could not be kept: the
    /// page waits for a new link.
    ///
    /// # Errors
    ///
    /// The page is not there (`azworkspace-pages-unknown`).
    pub fn drop_page_link(&mut self, id: &str) -> Outcome<()> {
        if self.the_page(id)?.link.take().is_some() {
            self.pages.rev += 1;
        }
        Ok(())
    }

    /// What a look at the page found, at the time `at` (seconds since 1970).
    ///
    /// # Errors
    ///
    /// The page is not there (`azworkspace-pages-unknown`).
    pub fn note_page_checks(&mut self, id: &str, checks: Vec<Check>, at: u64) -> Outcome<()> {
        let page = self.the_page(id)?;
        page.checks = checks;
        page.checked_at = at;
        Ok(())
    }

    // ---- when the machines change ----

    /// A server is gone: the networks and the pages do not name it any more.
    pub(crate) fn forget_server_in_pages(&mut self, server: &str) {
        self.forget_server_in_networks(server);
        let mut changed = false;
        for page in &mut self.pages.list {
            let before = page.vms.len();
            page.vms.retain(|v| v != server);
            changed |= page.vms.len() != before;
        }
        if changed {
            self.pages.rev += 1;
        }
    }

    /// Repairs the pages after a load, and says what was repaired: a VM that is no Pages VM any more,
    /// a Link page with an address, a Proxy page with a share link, a live version that is not in the
    /// list, a repeat, what is over a cap. Nothing here fails.
    pub fn heal_pages(&mut self, limits: &Limits) -> Vec<Words> {
        let vm_ids: Vec<Id> = self.pages_vm_servers().iter().map(|s| s.id.clone()).collect();
        let mut dropped = self.pages.list.len().saturating_sub(limits.pages);
        self.pages.list.truncate(limits.pages);
        let mut ids: Vec<Id> = Vec::new();
        let before = self.pages.list.len();
        self.pages.list.retain(|p| {
            if ids.contains(&p.id) {
                false
            } else {
                ids.push(p.id.clone());
                true
            }
        });
        dropped += before - self.pages.list.len();
        dropped += self.heal_networks(limits);
        let known: Vec<Id> = self.networks.list.iter().filter(|n| n.kind == NetworkKind::Pages).map(|n| n.id.clone()).collect();
        for page in &mut self.pages.list {
            dropped += heal_page_networks(page, &known, limits);
            let networked = !page.networks.is_empty();
            let vms = page.vms.len();
            let mut once: Vec<Id> = Vec::new();
            page.vms.retain(|v| vm_ids.contains(v) && !once.contains(v) && {
                once.push(v.clone());
                true
            });
            if !networked {
                page.vms.truncate(limits.page_vms);
            }
            dropped += vms - page.vms.len();
            match page.mode {
                PageMode::Link => {
                    dropped += usize::from(!page.address.is_empty()) + page.vms.len();
                    page.address.clear();
                    page.vms.clear();
                    page.pin_in_memory = false;
                }
                PageMode::Proxy => dropped += usize::from(page.link.take().is_some()),
            }
            let versions = page.versions.len();
            let start = versions.saturating_sub(limits.page_versions);
            page.versions.drain(..start);
            dropped += start;
            if page.live.as_ref().is_some_and(|live| !page.versions.iter().any(|v| v.label == *live)) {
                page.live = page.versions.last().map(|v| v.label.clone());
                dropped += 1;
            }
            if page.rollout.as_ref().is_some_and(|r| page.live.is_none() || !page.versions.iter().any(|v| v.label == r.version)) {
                page.rollout = None;
                dropped += 1;
            }
            let previews = page.previews.len();
            page.previews.retain(|p| page.versions.iter().any(|v| v.label == p.version));
            page.previews.truncate(limits.page_previews);
            dropped += previews - page.previews.len();
            let surplus = page.history.len().saturating_sub(limits.rollout_history);
            page.history.drain(..surplus);
        }
        // the machines and the reports of a page that has networks are the networks'; a page without has no reports
        self.resync_pages();
        for page in &mut self.pages.list {
            if page.networks.is_empty() {
                page.reports.clear();
            }
            page.reports.truncate(limits.network_vms.saturating_mul(limits.page_networks));
        }
        let mut notes = Vec::new();
        if dropped > 0 {
            notes.push(Words::new("azworkspace-pages-heal").arg("count", dropped));
            self.pages.rev += 1;
        }
        notes
    }
}

#[cfg(test)]
#[path = "pages_test.rs"]
mod pages_test;
