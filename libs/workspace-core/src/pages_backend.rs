//! The seam between the pages of the company and the machines that serve them.
//!
//! [`PagesBackend`] is what the window asks of the machines: make a network match what the workspace says, read what
//! each machine holds, deploy a version, set the mode of a site, give a share of the visitors to a staged version, make a
//! preview, take the previews or the site away. It is the shape of the `azproxy` program (a library of it makes the real one, in
//! the app); [`crate::pages_backend_fake`] has the stand-in that the tests and the sample run use. The model
//! ([`crate::pages_net`]) decides what is asked; nothing here decides. Putting the proxy on a server is another seam
//! ([`crate::installs`]).
//!
//! What crosses the seam is plain: names, numbers, addresses. The version of a machine is a number (`7`); the page's label
//! is `v7` ([`crate::pages_net::version_label`]). A machine is named by the name its proxy has in the networks
//! ([`crate::networks::MemberRow::proxy`]). The link of a preview is the one secret: it is a [`Zeroizing`] text that has no
//! `Debug` output, that the window shows once, and that is never kept.
//!
//! A call that goes to every machine of a network says which took it and which did not ([`Delivery`]): a missed machine is a
//! warning in the window, not a failure of the whole. What the machines said is put into the pages by
//! [`Workspace::note_sites`]: the reports of each machine, the previews, the versions that came in from outside the window
//! (a CI job deployed one), and, when every machine that answered says the same, what is live and what is rolling out.

use std::{collections::BTreeSet, fmt};

use azlin_mesh::{
    answer::{Answer, Cause},
    heard::{Heard, Stand},
};

use crate::{
    admin_model::{Id, Workspace},
    limits::Limits,
    networks::{Learned, MemberChange, NetworkKind, NetworkSync, Sent},
    new_site::{MadePassword, MadeSite, MakePlan, MakeSecrets, MakeStep, PasswordPlan},
    page_file::{PageFile, PushPlan, PushStep},
    pages::{Page, PageMode, PageVersion},
    pages_approve::ApprovePlan,
    pages_standing::{AskAgainPlan, StandingRead},
    pages_net::{version_label, version_number, DeployPlan, DeploySource, FolderLook, MemoryPlan, ModePlan, PageTrouble, PinPlan, Preview, PreviewPlan, ProxyReport, Rollout, RolloutPlan, SitePlan, Smaller, WorkflowFile, WorkflowPlan},
    secret_stores::Zeroizing,
    words::Words,
};

/// Why a call to the machines did not work. The words say what happened and what to try; a text a machine or a program gave is
/// kept for the log and never shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PagesError {
    /// No machine of the network answered.
    Unreachable,
    /// The machines refused, for a reason that has its own words.
    Refused(Words),
    /// This build has no real backend for the call (the stand-in says so for what is not built).
    NotBuilt(&'static str),
    /// Anything else; the text is for the log.
    Failed(String),
    /// One of the others, and what azproxy said before it, a line each: it says some things once only.
    Beside { why: Box<PagesError>, notes: Vec<String> },
}

impl PagesError {
    /// The error with what azproxy said beside it.
    #[must_use]
    pub fn with_notes(self, notes: Vec<String>) -> PagesError {
        if notes.is_empty() { self } else { PagesError::Beside { why: Box::new(self), notes } }
    }

    /// What azproxy said beside it.
    #[must_use]
    pub fn notes(&self) -> &[String] {
        match self {
            PagesError::Beside { notes, .. } => notes,
            PagesError::Unreachable | PagesError::Refused(_) | PagesError::NotBuilt(_) | PagesError::Failed(_) => &[],
        }
    }

    /// What the program said, for the activity list.
    #[must_use]
    pub fn log_text(&self) -> Option<&str> {
        match self {
            PagesError::Failed(text) => Some(text),
            PagesError::Beside { why, .. } => why.log_text(),
            PagesError::Unreachable | PagesError::Refused(_) | PagesError::NotBuilt(_) => None,
        }
    }

    /// The words for the person.
    #[must_use]
    pub fn words(&self) -> Words {
        match self {
            PagesError::Unreachable => Words::new("azworkspace-pages-backend-unreachable"),
            PagesError::Refused(words) => words.clone(),
            PagesError::NotBuilt(what) => Words::new("azworkspace-pages-backend-not-built").arg("what", what),
            PagesError::Failed(_) => Words::new("azworkspace-pages-backend-failed"),
            PagesError::Beside { why, .. } => why.words(),
        }
    }
}

impl fmt::Display for PagesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PagesError::Failed(text) => write!(f, "pages backend failed: {text}"),
            PagesError::Beside { why, .. } => fmt::Display::fmt(why, f),
            other => write!(f, "{}", other.words()),
        }
    }
}

/// Which machines of a network took a call and which did not. It is made from their answers; without one it is not complete.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delivery {
    heard: Heard<()>,
    /// What azproxy said beside it, a line each: a rule of the folder that is not used, for example.
    pub notes: Vec<String>,
}

impl Default for Delivery {
    fn default() -> Delivery {
        Delivery::nobody()
    }
}

/// That a page is to go from the servers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Removal {
    page: Id,
}

impl Removal {
    /// The page that is to go.
    #[must_use]
    pub fn page(&self) -> &str {
        &self.page
    }
}

/// Takes `page` off the servers of every network of `sites`; what one network refuses keeps it on no other. `each` gets what the call to
/// each network gave.
pub fn remove_everywhere(backend: &dyn PagesBackend, page: &str, sites: &[SitePlan], mut each: impl FnMut(Result<Delivery, PagesError>)) -> Heard<Removal> {
    let mut heard = Heard::nobody(Removal { page: page.to_string() });
    for site in sites {
        let result = backend.remove_site(site);
        heard = match &result {
            Ok(delivery) => heard.part(&delivery.heard),
            Err(_) => heard.among(&[&site.network]),
        };
        each(result);
    }
    heard
}

/// What became of a network after a change ([`PagesBackend::sync_network`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Synced {
    pub delivery: Delivery,
    pub learned: Learned,
}

impl Delivery {
    /// No machine was asked.
    #[must_use]
    pub fn nobody() -> Delivery {
        Delivery { heard: Heard::nobody(()), notes: Vec::new() }
    }

    /// What the machines answered.
    #[must_use]
    pub fn of<T, C: Cause>(rows: &[(String, Answer<T, C>)]) -> Delivery {
        Delivery { heard: Heard::nobody(()).and_rows(rows), notes: Vec::new() }
    }

    /// The machines of `all` that have no answer were not asked: they missed it.
    #[must_use]
    pub fn among(self, all: &[impl AsRef<str>]) -> Delivery {
        Delivery { heard: self.heard.among(all), notes: self.notes }
    }

    /// The same with what azproxy said beside it.
    #[must_use]
    pub fn with_notes(self, notes: Vec<String>) -> Delivery {
        Delivery { heard: self.heard, notes }
    }

    /// How it stands, for a complete `match`.
    pub fn stand(&self) -> Stand<'_, ()> {
        self.heard.stand()
    }

    /// The machines (proxy names) that did it.
    #[must_use]
    pub fn done(&self) -> Vec<&str> {
        self.heard.confirmed()
    }

    /// The machines that did not: refused, failed, or never reached.
    #[must_use]
    pub fn missed(&self) -> Vec<&str> {
        self.heard.missed()
    }

    /// The machines that may have done it: they got the call, and what came of it is not known (yet).
    #[must_use]
    pub fn unsure(&self) -> Vec<&str> {
        self.heard.unsure()
    }

    /// A machine was asked, and every one that was took it.
    #[must_use]
    pub fn complete(&self) -> bool {
        match self.stand() {
            Stand::Everybody(_) => true,
            Stand::NobodyAsked | Stand::Some { .. } | Stand::Nobody { .. } => false,
        }
    }

    /// The machines that did not confirm it, for whatever is not over before every one did.
    #[must_use]
    pub fn unconfirmed(&self) -> Vec<String> {
        self.missed().into_iter().chain(self.unsure()).map(str::to_string).collect()
    }

    /// The deliveries of the networks of one action as one.
    #[must_use]
    pub fn merged(parts: &[Delivery]) -> Delivery {
        let mut notes: Vec<String> = Vec::new();
        for note in parts.iter().flat_map(|part| &part.notes) {
            if !notes.contains(note) {
                notes.push(note.clone());
            }
        }
        Delivery { heard: parts.iter().fold(Heard::nobody(()), |all, part| all.part(&part.heard)), notes }
    }

    /// A sentence when some machine missed it, or may have, or none was asked. `name_of` gives the name to show for a machine by its proxy name.
    #[must_use]
    pub fn words(&self, name_of: &dyn Fn(&str) -> String) -> Option<Words> {
        let names = |proxies: &[&str]| proxies.iter().map(|proxy| name_of(proxy)).collect::<Vec<_>>().join(", ");
        let (done, missed, unsure) = (self.done(), self.missed(), self.unsure());
        let key = match (self.stand(), missed.is_empty(), unsure.is_empty()) {
            (Stand::NobodyAsked, _, _) => return Some(Words::new("azworkspace-pages-delivery-nobody")),
            (Stand::Everybody(_), _, _) => return None,
            (Stand::Some { .. } | Stand::Nobody { .. }, _, true) => "azworkspace-pages-delivery-missed",
            (Stand::Some { .. } | Stand::Nobody { .. }, true, false) => "azworkspace-pages-delivery-unsure",
            (Stand::Some { .. } | Stand::Nobody { .. }, false, false) => "azworkspace-pages-delivery-missed-and-unsure",
        };
        let total = done.len() + missed.len() + unsure.len();
        Some(Words::new(key).arg("done", done.len()).arg("total", total).arg("vms", names(&missed)).arg("unsure", names(&unsure)))
    }
}

/// A preview that was made: the link opens the version in one browser, once the machines have it. The link is shown once and never
/// kept. It has no `Debug` output.
pub struct PreviewLink {
    /// `https://<host>/?azp-preview=<token>`.
    pub url: Zeroizing<String>,
    /// When it ends (seconds since 1970).
    pub until: u64,
    /// Which machines hold the preview.
    pub delivery: Delivery,
}

impl fmt::Debug for PreviewLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PreviewLink").field("url", &"(secret)").field("until", &self.until).field("delivery", &self.delivery).finish()
    }
}

/// What one machine holds of one site, in the numbers azproxy uses.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProxySite {
    /// The machine: the name its proxy has in the networks.
    pub proxy: String,
    /// It answered. When not, the rest is empty.
    pub reachable: bool,
    /// The version it serves to everybody (or to the rest, while a rollout runs).
    pub live: Option<u64>,
    /// The versions it keeps and does not serve.
    pub staged: Vec<u64>,
    /// The versions before the live one that it keeps: the way back.
    pub older: Vec<u64>,
    /// The version that gets a share of the visitors, and the percent.
    pub rollout: Option<(u64, u8)>,
    /// The previews in force: the version and the end (seconds since 1970).
    pub previews: Vec<(u64, u64)>,
    /// The size of what it holds, in bytes.
    pub bytes: u64,
    /// When it last changed (seconds since 1970).
    pub changed: u64,
    /// Whether this host is pinned in memory on the machine.
    pub pinned: bool,
    /// Whether the machine has the site paused: visitors get a short page and 503.
    pub paused: bool,
    /// Resident index bytes reported by the machine.
    pub memory_index_bytes: u64,
    /// Resident static body bytes reported by the machine.
    pub memory_body_bytes: u64,
    /// Resident dynamic app cache bytes reported by the machine.
    pub app_cache_bytes: u64,
    /// What does not work at the site on this machine.
    pub troubles: Vec<PageTrouble>,
}

/// One site of a network, as every machine of the network holds it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SiteReport {
    /// The address of the site.
    pub host: String,
    pub proxies: Vec<ProxySite>,
}

/// What the machines of one network said about their sites.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetworkRead {
    /// The name of the network.
    pub network: String,
    pub sites: Vec<SiteReport>,
}

/// What the window asks of the machines. One handle is made at the start and shared; the real one reaches machines, the stand-in
/// keeps a small world in memory.
pub trait PagesBackend: Send + Sync {
    /// Whether this is the stand-in: nothing here reaches a machine, and the window says so.
    fn is_sample(&self) -> bool;

    /// Carries `change` to the network on the machines, which is made when it is not there. `sync` is what the window shows after the change; where the
    /// network is another one, because another computer changed it, that is not undone and comes back as [`Synced::learned`]. A machine is taken out only
    /// by [`MemberChange::Left`]. When no member answers the change waits on this computer ([`PagesBackend::sent`]), and a machine that was taken out is
    /// still in the network.
    ///
    /// # Errors
    ///
    /// [`PagesError::Unreachable`] for a machine that this computer has no login for.
    fn sync_network(&self, sync: &NetworkSync, change: &MemberChange) -> Result<Synced, PagesError>;

    /// Whether the machines of the network `name` know its last change. No machine is asked.
    ///
    /// # Errors
    ///
    /// [`PagesError::Failed`] when the notes about it cannot be read.
    fn sent(&self, _name: &str) -> Result<Sent, PagesError> {
        Ok(Sent::NotKnown)
    }

    /// The networks the machines' side has: their names and members.
    ///
    /// # Errors
    ///
    /// [`PagesError::Failed`] when the list cannot be read.
    fn read_networks(&self) -> Result<Vec<NetworkSync>, PagesError>;

    /// What every machine of the network holds: a report for each site.
    ///
    /// # Errors
    ///
    /// [`PagesError::Unreachable`] when no member answers.
    fn read_sites(&self, network: &str) -> Result<Vec<SiteReport>, PagesError>;

    /// What a folder of this computer holds, read from its files. It asks no machine and writes nothing.
    ///
    /// # Errors
    ///
    /// [`PagesError::Failed`] when the folder cannot be read; [`PagesError::NotBuilt`] when the backend reads no folder.
    fn look_folder(&self, _folder: &str) -> Result<FolderLook, PagesError> {
        Err(PagesError::NotBuilt("azproxy"))
    }

    /// Writes the workflow with which azci builds a project of this computer, and says where it lies. It asks no machine.
    ///
    /// # Errors
    ///
    /// [`PagesError::Refused`] for a project that cannot have one (a program that azci does not have, a workflow that is there already);
    /// [`PagesError::NotBuilt`] when the backend writes no file.
    fn write_workflow(&self, _plan: &WorkflowPlan) -> Result<WorkflowFile, PagesError> {
        Err(PagesError::NotBuilt("azproxy"))
    }

    /// Puts a new version on the machines.
    ///
    /// # Errors
    ///
    /// [`PagesError::Unreachable`] when no machine took it; a refusal with words (the folder holds no page).
    fn deploy(&self, plan: &DeployPlan, source: &DeploySource) -> Result<Delivery, PagesError>;

    /// New versions of the site wait on the machines, or go live at once.
    ///
    /// # Errors
    ///
    /// [`PagesError::Unreachable`] when no machine took it.
    fn set_mode(&self, plan: &ModePlan) -> Result<Delivery, PagesError>;

    /// Gives a share of the visitors to a version, or all of them.
    ///
    /// # Errors
    ///
    /// [`PagesError::Unreachable`] when no machine took it; a refusal with words (the version is not on the machines).
    fn rollout(&self, plan: &RolloutPlan) -> Result<Delivery, PagesError>;

    /// Makes a link that opens a version for `plan.minutes`.
    ///
    /// # Errors
    ///
    /// [`PagesError::Unreachable`] when no machine took it; a refusal with words (too many previews).
    fn preview(&self, plan: &PreviewPlan) -> Result<PreviewLink, PagesError>;

    /// Takes the previews of a site away.
    ///
    /// # Errors
    ///
    /// [`PagesError::Unreachable`] when no machine took it.
    fn revoke_previews(&self, site: &SitePlan) -> Result<Delivery, PagesError>;

    /// Takes the site away from the machines of the network.
    ///
    /// # Errors
    ///
    /// [`PagesError::Unreachable`] when no machine took it.
    fn remove_site(&self, site: &SitePlan) -> Result<Delivery, PagesError>;

    /// Every machine of the network answers the visitors of the site with a short page and 503, or shows it again.
    ///
    /// # Errors
    ///
    /// As the calls before it.
    fn pause_site(&self, site: &SitePlan, paused: bool) -> Result<Delivery, PagesError>;

    /// What the `.sdt` file at `path` says of itself. The file is read where it is.
    ///
    /// # Errors
    ///
    /// [`PagesError::Refused`] with the words of what is wrong with it (it is gone, it is damaged, it is no page).
    fn read_file(&self, _path: &str) -> Result<PageFile, PagesError> {
        Err(PagesError::NotBuilt("azproxy"))
    }

    /// What the `azproxy.json` of a folder has made smaller when the folder is deployed.
    ///
    /// # Errors
    ///
    /// The folder has no such file, or it cannot be read.
    fn smaller(&self, _folder: &str) -> Result<Vec<Smaller>, PagesError> {
        Err(PagesError::NotBuilt("azproxy"))
    }

    /// The size and the time of the last change of the file at `path`; `None` when it is not there.
    fn stamp(&self, _path: &str) -> Option<(u64, u64)> {
        None
    }

    /// Makes a site from nothing and sets it up: the app is fetched and packed, put on the servers, its database connected, its setup run
    /// once. `on` hears which step begins. A call after one that failed goes on where that one stopped.
    ///
    /// # Errors
    ///
    /// What stopped it, in words. The site is closed for everybody until its setup has run.
    fn make_site(&self, _plan: &MakePlan, _secrets: &MakeSecrets, _on: &(dyn Fn(MakeStep) + Sync)) -> Result<MadeSite, PagesError> {
        Err(PagesError::NotBuilt("azproxy"))
    }

    /// Orders a new password for the admin of a site, and answers how that ended, and the password. It ends every session of the admin.
    ///
    /// # Errors
    ///
    /// No server answered, or the app has no such admin.
    fn new_password(&self, _plan: &PasswordPlan) -> Result<MadePassword, PagesError> {
        Err(PagesError::NotBuilt("azproxy"))
    }

    /// Sends the file to every server of the network and makes it live there. `on` hears where each server is; it is called
    /// from more than one thread.
    ///
    /// # Errors
    ///
    /// [`PagesError::Unreachable`] when no machine took it.
    fn push_file(&self, _plan: &PushPlan, _on: &(dyn Fn(&str, PushStep) + Sync)) -> Result<Delivery, PagesError> {
        Err(PagesError::NotBuilt("azproxy"))
    }

    /// Lets an approved build on its sites, and no other, then puts it on the machines ([`ApprovePlan`]).
    ///
    /// # Errors
    ///
    /// [`PagesError::NotBuilt`] when the backend has no approvals; [`PagesError::Unreachable`] when no machine took it.
    fn approve(&self, _plan: &ApprovePlan) -> Result<Delivery, PagesError> {
        Err(PagesError::NotBuilt("azproxy"))
    }

    /// Whose next version goes live without anybody, on the machines of the network.
    ///
    /// # Errors
    ///
    /// [`PagesError::NotBuilt`] when the backend has no approvals; [`PagesError::Unreachable`] when no machine answered.
    fn standing(&self, _network: &str) -> Result<StandingRead, PagesError> {
        Err(PagesError::NotBuilt("azproxy"))
    }

    /// Ends that for one publisher on one site: what is live stays, and each later version needs an approval.
    ///
    /// # Errors
    ///
    /// As [`PagesBackend::approve`].
    fn ask_again(&self, _plan: &AskAgainPlan) -> Result<Delivery, PagesError> {
        Err(PagesError::NotBuilt("azproxy"))
    }

    /// Pins or unpins a site in memory across the network.
    ///
    /// # Errors
    ///
    /// [`PagesError::NotBuilt`] when the backend does not implement pinning yet;
    /// [`PagesError::Refused`] when the pinned budget would be exceeded.
    fn set_pinned(&self, _plan: &PinPlan) -> Result<Delivery, PagesError> {
        Err(PagesError::NotBuilt("azproxy"))
    }

    /// Updates `memory-mb` and `surge-headroom-mb` across a Pages network.
    ///
    /// # Errors
    ///
    /// [`PagesError::NotBuilt`] when the backend does not implement memory settings yet;
    /// [`PagesError::Refused`] when existing pinned sites exceed the new pinned budget.
    fn set_memory(&self, _plan: &MemoryPlan) -> Result<Delivery, PagesError> {
        Err(PagesError::NotBuilt("azproxy"))
    }
}

impl ProxySite {
    /// What the model keeps of it.
    #[must_use]
    pub fn report(&self, at: u64) -> ProxyReport {
        ProxyReport {
            proxy: self.proxy.clone(),
            reachable: self.reachable,
            live: self.live.map(version_label),
            staged: self.staged.iter().copied().map(version_label).collect(),
            rollout: self.rollout.map(|(version, percent)| (version_label(version), percent)),
            previews: u32::try_from(self.previews.len()).unwrap_or(u32::MAX),
            at,
            pinned: self.pinned,
            paused: self.paused,
            memory_index_bytes: self.memory_index_bytes,
            memory_body_bytes: self.memory_body_bytes,
            app_cache_bytes: self.app_cache_bytes,
            troubles: self.troubles.clone(),
        }
    }
}

impl SiteReport {
    /// The reports of the machines, for the model.
    #[must_use]
    pub fn reports(&self, at: u64) -> Vec<ProxyReport> {
        self.proxies.iter().map(|p| p.report(at)).collect()
    }

    /// The previews in force at `now`, whatever machine holds them: one for each version, the one that lasts longest.
    #[must_use]
    pub fn previews(&self, now: u64) -> Vec<Preview> {
        let mut found: Vec<Preview> = Vec::new();
        for (version, until) in self.proxies.iter().filter(|p| p.reachable).flat_map(|p| p.previews.iter().copied()).filter(|(_, until)| *until > now) {
            add_preview(&mut found, Preview { version: version_label(version), until });
        }
        found.sort_by(|a, b| a.until.cmp(&b.until).then_with(|| a.version.cmp(&b.version)));
        found
    }

    /// The versions that the machines hold, of all that answered.
    #[must_use]
    pub fn held(&self) -> BTreeSet<u64> {
        let of_one = |p: &ProxySite| -> Vec<u64> { p.older.iter().copied().chain(p.live).chain(p.staged.iter().copied()).chain(p.rollout.map(|(version, _)| version)).collect() };
        self.proxies.iter().filter(|p| p.reachable).flat_map(of_one).collect()
    }
}

/// One preview for each version: the one that lasts longest.
fn add_preview(found: &mut Vec<Preview>, preview: Preview) {
    match found.iter_mut().find(|p| p.version == preview.version) {
        Some(have) => have.until = have.until.max(preview.until),
        None => found.push(preview),
    }
}

impl Workspace {
    /// What the machines of some networks said about their sites, at the time `at` (seconds since 1970): each Proxy page gets the
    /// reports of its machines and the previews that are in force. A version the machines hold that the page has not seen (one
    /// that was deployed from outside the window, by a CI job) is added to its list. When every machine that answered says the same
    /// about what is live and what is rolling out, the page follows. Returns the addresses of the sites that no page of these
    /// networks has.
    pub fn note_sites(&mut self, reads: &[NetworkRead], at: u64, today: u32, limits: &Limits) -> Vec<String> {
        let mut unlisted: Vec<String> = Vec::new();
        for read in reads {
            let net = self.networks.list.iter().find(|n| n.kind == NetworkKind::Pages && n.name == read.network).map(|n| n.id.clone());
            for site in &read.sites {
                let served = net.as_ref().is_some_and(|net| {
                    self.pages.list.iter().any(|p| p.mode == PageMode::Proxy && p.networks.contains(net) && p.address.eq_ignore_ascii_case(&site.host))
                });
                if !served && !unlisted.contains(&site.host) {
                    unlisted.push(site.host.clone());
                }
            }
        }
        let ids: Vec<Id> = self.pages.list.iter().filter(|p| p.mode == PageMode::Proxy && !p.networks.is_empty()).map(|p| p.id.clone()).collect();
        let mut changed = false;
        for id in ids {
            let Some(found) = self.found_on_machines(&id, reads, at, limits) else { continue };
            if let Some(page) = self.pages.get_mut(&id) {
                changed |= adopt_versions(page, &found.held, today, limits);
                changed |= follow_machines(page, &found.reports, today);
            }
            // the page is there: these cannot fail
            let _ = self.note_page_reports(&id, found.reports, limits);
            let _ = self.note_page_previews(&id, found.previews, limits);
        }
        if changed {
            self.pages.rev += 1;
        }
        unlisted
    }

    /// What the networks that were read say about one page. None when none of them has its site.
    fn found_on_machines(&self, id: &str, reads: &[NetworkRead], at: u64, limits: &Limits) -> Option<Found> {
        let page = self.pages.get(id)?;
        let names: Vec<String> = self.networks_of_page(page).iter().map(|n| n.name.clone()).collect();
        let mine: Vec<&SiteReport> =
            reads.iter().filter(|r| names.contains(&r.network)).filter_map(|r| r.sites.iter().find(|s| s.host.eq_ignore_ascii_case(&page.address))).collect();
        if mine.is_empty() {
            return None;
        }
        let fresh: Vec<ProxyReport> = mine.iter().flat_map(|s| s.reports(at)).collect();
        let mut reports: Vec<ProxyReport> = page.reports.iter().filter(|r| !fresh.iter().any(|f| f.proxy == r.proxy)).cloned().collect();
        reports.extend(fresh);
        let mut previews: Vec<Preview> = Vec::new();
        for preview in mine.iter().flat_map(|s| s.previews(at)) {
            add_preview(&mut previews, preview);
        }
        if mine.len() < names.len() {
            // a network that was not read keeps the previews the page knew
            for preview in page.live_previews(at) {
                add_preview(&mut previews, preview.clone());
            }
        }
        previews.truncate(limits.page_previews);
        Some(Found { held: mine.iter().flat_map(|s| s.held()).collect(), reports, previews })
    }
}

/// What the machines say about one page.
struct Found {
    held: BTreeSet<u64>,
    reports: Vec<ProxyReport>,
    previews: Vec<Preview>,
}

/// Adds the versions that the machines hold and the page has not seen, waiting: a number between them that no machine holds is a build that
/// arrived nowhere. Only the newest of them that the list holds are added. Whether anything was added.
fn adopt_versions(page: &mut Page, held: &BTreeSet<u64>, today: u32, limits: &Limits) -> bool {
    let known = page.versions.iter().filter_map(|v| version_number(&v.label)).max().unwrap_or(0).max(u64::from(page.next_version).saturating_sub(1));
    let new: BTreeSet<u64> = held.iter().map(|number| (*number).min(u64::from(u32::MAX) - 1)).filter(|number| *number > known).collect();
    let Some(newest) = new.last().copied() else { return false };
    for number in new.iter().skip(new.len().saturating_sub(limits.page_versions)) {
        page.versions.push(PageVersion { label: version_label(*number), day: today });
    }
    page.next_version = u32::try_from(newest + 1).unwrap_or(u32::MAX);
    while page.versions.len() > limits.page_versions {
        match page.versions.iter().position(|v| Some(&v.label) != page.live.as_ref()) {
            Some(at) => {
                page.versions.remove(at);
            }
            None => break,
        }
    }
    true
}

/// The page follows the machines when every machine that answered says the same: the live version, and the rollout (or none).
/// Whether the page changed.
fn follow_machines(page: &mut Page, reports: &[ProxyReport], today: u32) -> bool {
    let heard: Vec<&ProxyReport> = reports.iter().filter(|r| r.reachable).collect();
    let Some(first) = heard.first() else { return false };
    let mut changed = false;
    if heard.iter().all(|r| r.live == first.live) {
        if let Some(live) = first.live.as_ref().filter(|label| page.versions.iter().any(|v| v.label == **label)) {
            if page.live.as_ref() != Some(live) {
                page.live = Some(live.clone());
                changed = true;
            }
        }
    }
    if heard.iter().all(|r| r.rollout == first.rollout) {
        match &first.rollout {
            Some((label, percent)) if page.versions.iter().any(|v| v.label == *label) => {
                let same = page.rollout.as_ref().is_some_and(|r| r.version == *label && r.percent == *percent);
                if !same {
                    let since = page.rollout.as_ref().filter(|r| r.version == *label).map_or(today, |r| r.since);
                    page.rollout = Some(Rollout { version: label.clone(), percent: *percent, since });
                    changed = true;
                }
            }
            Some(_) => {}
            None => changed |= page.rollout.take().is_some(),
        }
    }
    if heard.iter().all(|r| r.pinned == first.pinned) && page.pin_in_memory != first.pinned {
        page.pin_in_memory = first.pinned;
        changed = true;
    }
    changed
}

#[cfg(test)]
#[path = "pages_backend_test.rs"]
mod pages_backend_test;
