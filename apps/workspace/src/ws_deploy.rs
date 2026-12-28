//! What the buttons of a page do on the machines that serve it: deploy a version, roll it out to a
//! share of the visitors, roll back, make a preview link, end the previews, send the current state
//! to a machine that is behind, and look at what the machines hold.
//!
//! The model is the core crate's (`pages_net`): it makes the plans (which network, which site,
//! which numbers) and says what a page knows after the machines answered. The seam is
//! `PagesBackend`. This file decides who acts, what is open and what a form holds, asks its host
//! to start the call on a worker (a machine may be slow) and puts the answer into the model. Every call is
//! followed by a look at the machines of the page, so that the page shows what they hold and not what the
//! window hoped for. It reaches nothing but what [`Facts`] and the model give it (`screen`).
//!
//! A preview link opens the page for whoever has it. It is held in memory only, from the answer
//! until its sheet is closed, and it is in no file, no log and no `Debug` output.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::Path,
    sync::Arc,
};

use azlin_sdt::{
    framework::Framework,
    workflow::{runs, Runs},
};
use azlin_mesh::heard::{Everybody, Heard, Stand};
use azworkspace_core::{
    admin_model::{Id, Workspace},
    checks::Level,
    networks::{Learned, MemberChange, NetworkKind, NetworkSync, NotYet, Sent, DEFAULT_MEMORY_MB, DEFAULT_SURGE_HEADROOM_MB, MAX_MEMORY_MB, MIN_MEMORY_MB},
    pages::{Page, PageMode, PagesCtx},
    pages_backend::{remove_everywhere, Delivery, NetworkRead, PagesBackend, PagesError, Removal},
    pages_net::{DeployPlan, DeploySource, FolderLook, FolderSetup, FolderSite, MemoryPlan, ModePlan, OutputFolder, PinPlan, RolloutPlan, SitePages, SitePlan, Smaller, WorkflowPlan, PREVIEW_MINUTES},
    secret_stores::Zeroizing,
    words::Words,
};

use crate::{
    screen::{self, Facts},
    ws_backends::Backends,
    ws_lines::{Line, Place},
    ws_notify::{About, Outgoing},
    ws_sign_out::{Kind, Left},
};

/// What lies over the Pages section for a call to the machines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DeploySheet {
    /// The form of a new version: the folder or the file, where it goes, whether it waits.
    Deploy { page: String },
    /// A folder came from another program: the question which page it goes to.
    Into { folder: String },
    /// The share of the visitors that gets a version.
    Rollout { page: String },
    /// The question before the visitors go back.
    RollBack { page: String },
    /// The form of a preview link.
    Preview { page: String },
    /// The links that were made, shown until the sheet is closed.
    Links { page: String },
    /// Memory pool and surge headroom settings for a Pages network.
    Memory { network: String },
}

impl DeploySheet {
    /// The page the sheet is about.
    pub(crate) fn page(&self) -> &str {
        match self {
            DeploySheet::Deploy { page } | DeploySheet::Rollout { page } | DeploySheet::RollBack { page } | DeploySheet::Preview { page } | DeploySheet::Links { page } => page,
            DeploySheet::Into { .. } | DeploySheet::Memory { .. } => "",
        }
    }
}

/// Where the files of a version come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SourceKind {
    Folder,
    Sdt,
}

/// What the person says of the folder in the form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Made {
    /// Nothing: the one site that was found counts.
    Unsaid,
    /// The site with this place in the list that was found.
    Site(usize),
    /// This framework, whatever was found.
    By(Framework),
}

/// What is known of the folder in the form. A look counts for the path it was made for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FolderState {
    Unseen,
    Looking { path: String },
    Seen { path: String, look: FolderLook },
    /// It cannot be read, or there is none.
    Unread { path: String },
}

impl FolderState {
    /// The path it is about.
    fn path(&self) -> Option<&str> {
        match self {
            FolderState::Unseen => None,
            FolderState::Looking { path } | FolderState::Seen { path, .. } | FolderState::Unread { path } => Some(path),
        }
    }
}

/// The part "Advanced" of a new version from a folder: what is made smaller.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Advanced {
    #[default]
    Closed,
    /// What the `azproxy.json` of the folder said, and what is chosen now.
    Open { folder: String, was: Vec<Smaller>, on: Vec<Smaller> },
}

impl Advanced {
    /// What is chosen for `folder`: open, and about this folder.
    pub(crate) fn of(&self, folder: &str) -> Option<&[Smaller]> {
        match self {
            Advanced::Open { folder: read, on, .. } => (read == folder).then_some(on.as_slice()),
            Advanced::Closed => None,
        }
    }

    /// What the deploy has to write: nothing when the choice is what the file says.
    fn changed(&self, path: &str) -> Option<Vec<Smaller>> {
        match self {
            Advanced::Open { folder, was, on } if folder == path && was != on => Some(on.clone()),
            Advanced::Open { .. } | Advanced::Closed => None,
        }
    }
}

/// What comes when the new version is on the servers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum After {
    #[default]
    Nothing,
    /// The form that rolls it out, at [`FIRST_SHARE`].
    RollOut { page: Id },
}

/// The share of the visitors that "Roll out to 5 %" of AzDrive starts with.
pub(crate) const FIRST_SHARE: u8 = 5;

/// What the buttons of the calls to the machines do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DeployAct {
    /// Opens a form or a question, with its choices at their start.
    Sheet(DeploySheet),
    /// A sheet is left: a phone goes back to the page it was opened from.
    Back(Option<String>),
    /// Another program (AzDrive) wants this folder deployed.
    Folder(String),
    /// The same, and the new version goes to a few of the visitors first.
    RollOutFolder(String),
    /// The form of a new version of `page` opens with `folder` in it.
    Form { page: String, folder: String },
    /// This folder gets a page of its own.
    NewPage(String),
    Source(SourceKind),
    /// Reads what the folder in the form holds.
    LookFolder,
    /// What makes the pages of the folder.
    Made(Made),
    /// Every framework is offered.
    AllFrameworks,
    /// Writes the workflow with which azci builds the project of the folder.
    Workflow,
    /// Whether a new version waits until it is rolled out.
    Staged(bool),
    /// Opens what is made smaller: the `azproxy.json` of the folder is read.
    Advanced,
    /// Turns a part of it on or off.
    Smaller(Smaller, bool),
    /// The version a rollout or a preview is about.
    Version(String),
    Percent(u8),
    Minutes(u32),
    Deploy,
    Rollout,
    RollBack,
    Preview,
    EndPreviews(String),
    /// Takes the page off its servers, then out of the list.
    Remove(String),
    /// Every server answers visitors with a short page, or shows the page again.
    Pause { page: String, on: bool },
    /// Sends the current state of the page to the machines again (for one that is behind).
    Resend(String),
    /// Looks at what the machines hold now.
    Look,
    /// Pins or unpins a Proxy page in memory on its proxies.
    Pin { page: String, pinned: bool },
    /// Saves `memory-mb` and `surge-headroom-mb` for the open Memory sheet.
    Memory,
    /// Puts the link with this number on the clipboard.
    CopyLink(usize),
    /// Enter in a field of a sheet: the button of that sheet.
    Enter,
}

/// A preview link that was made: shown until its sheet is closed. It has no `Debug` output of its address.
#[derive(Clone)]
pub(crate) struct ShownLink {
    pub(crate) network: String,
    pub(crate) url: Zeroizing<String>,
    /// When it ends (seconds since 1970).
    pub(crate) until: u64,
}

impl fmt::Debug for ShownLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ShownLink").field("network", &self.network).field("url", &"(secret)").field("until", &self.until).finish()
    }
}

/// The texts of the calls to the machines that are typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeployField {
    /// The folder or the file a new version of a page comes from.
    Path,
    /// The folder of the finished pages in it.
    Output,
    /// Total memory pool in MiB (`memory-mb`).
    MemoryMb,
    /// Surge headroom in MiB (`surge-headroom-mb`).
    SurgeHeadroomMb,
}

/// What the form of a new version or network memory settings holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DeployDrafts {
    pub(crate) path: String,
    pub(crate) output: String,
    pub(crate) memory_mb: String,
    pub(crate) surge_headroom_mb: String,
}

impl DeployDrafts {
    #[cfg(test)]
    pub(crate) fn get(&self, field: DeployField) -> &str {
        match field {
            DeployField::Path => &self.path,
            DeployField::Output => &self.output,
            DeployField::MemoryMb => &self.memory_mb,
            DeployField::SurgeHeadroomMb => &self.surge_headroom_mb,
        }
    }

    pub(crate) fn set(&mut self, field: DeployField, text: &str) {
        match field {
            DeployField::Path => self.path = text.to_string(),
            DeployField::Output => self.output = text.to_string(),
            DeployField::MemoryMb => self.memory_mb = text.to_string(),
            DeployField::SurgeHeadroomMb => self.surge_headroom_mb = text.to_string(),
        }
    }
}

/// What the screen holds of the calls to the machines.
#[derive(Clone, Debug)]
pub(crate) struct DeployUi {
    pub(crate) source: SourceKind,
    /// What the folder of the form holds.
    pub(crate) folder: FolderState,
    pub(crate) made: Made,
    /// Every framework is offered, and not only what was found.
    pub(crate) all_frameworks: bool,
    /// A new version waits until it is rolled out.
    pub(crate) staged: bool,
    pub(crate) advanced: Advanced,
    /// The version a rollout or a preview is about (none: the newest that waits, else the newest).
    pub(crate) version: Option<String>,
    pub(crate) percent: u8,
    pub(crate) minutes: u32,
    /// The links that were made. Never written anywhere.
    pub(crate) shown: Vec<ShownLink>,
    /// When the machines were looked at last (seconds since 1970; 0: not yet).
    pub(crate) looked_at: u64,
    /// Why the last look could not be made.
    pub(crate) look_error: Option<Words>,
    /// Since when a machine did not answer, by the name of its program (seconds since 1970).
    pub(crate) silent: BTreeMap<String, u64>,
    /// The machines that were told as silent.
    pub(crate) notified: BTreeSet<String>,
    /// The folder or file each page was deployed from last in this run (the form starts with it).
    pub(crate) paths: BTreeMap<String, String>,
    pub(crate) drafts: DeployDrafts,
    /// The path in the form as another program, a dialog or the last deploy gave it: every letter of it counts, a space at its end too.
    pub(crate) given: String,
    /// The folder that gets a page of its own, while the look says which form it needs.
    pub(crate) new_page: Option<String>,
    pub(crate) after: After,
}

impl DeployUi {
    /// The links that were made are forgotten: they are in memory until their sheet is gone, by whatever way.
    pub(crate) fn forget_links(&mut self) {
        self.shown.clear();
    }

    /// Puts a path into the form that nobody typed.
    pub(crate) fn give(&mut self, path: String) {
        self.given.clone_from(&path);
        self.drafts.path = path;
    }

    /// The path in the form. The spaces around a typed one are none of it.
    pub(crate) fn path(&self) -> &str {
        if self.drafts.path == self.given { &self.given } else { self.drafts.path.trim() }
    }

    /// What the folder that stands in the form holds; none while nobody looked at it.
    pub(crate) fn look(&self) -> Option<&FolderLook> {
        match &self.folder {
            FolderState::Seen { path, look } if path == self.path() && self.source == SourceKind::Folder => Some(look),
            FolderState::Seen { .. } | FolderState::Unseen | FolderState::Looking { .. } | FolderState::Unread { .. } => None,
        }
    }

    /// The sites that were found in the folder.
    pub(crate) fn sites(&self) -> &[FolderSite] {
        match self.look() {
            Some(FolderLook::Sites(sites)) => sites,
            Some(FolderLook::HasSiteFile { .. } | FolderLook::Php(_) | FolderLook::NoneKnown) | None => &[],
        }
    }

    /// The place of the site that counts, in the list of what was found.
    pub(crate) fn chosen_site(&self) -> Option<usize> {
        match self.made {
            Made::Site(at) => Some(at).filter(|at| *at < self.sites().len()),
            Made::Unsaid => (self.sites().len() == 1).then_some(0),
            Made::By(_) => None,
        }
    }

    /// The framework that counts: the one the person chose, else the one of the site that was found.
    pub(crate) fn framework(&self) -> Option<Framework> {
        match (self.look()?, self.made) {
            (FolderLook::HasSiteFile { .. } | FolderLook::Php(_), _) => None,
            (FolderLook::Sites(_) | FolderLook::NoneKnown, Made::By(framework)) => Some(framework),
            (FolderLook::Sites(sites), Made::Site(_) | Made::Unsaid) => self.chosen_site().and_then(|at| sites.get(at)).map(|site| site.framework),
            (FolderLook::NoneKnown, Made::Site(_) | Made::Unsaid) => None,
        }
    }

    /// Whether the project in the folder can get a workflow: its pages are not made, and azci has the program that makes them. For a project with an
    /// `azproxy.json` azproxy has said it.
    pub(crate) fn can_have_a_workflow(&self) -> bool {
        if let Some(FolderLook::HasSiteFile { workflow, .. }) = self.look() {
            return workflow.is_some();
        }
        let made = self.chosen_site().and_then(|at| self.sites().get(at)).is_some_and(|site| site.pages == SitePages::Made);
        !made && self.framework().is_some_and(|framework| framework.template().is_some() && matches!(runs(framework), Runs::With(_)))
    }

    /// The choice, and the folder of the finished pages that goes with it.
    fn choose(&mut self, made: Made) {
        self.made = made;
        self.drafts.output = match (made, self.chosen_site()) {
            (_, Some(at)) => self.sites().get(at).map_or_else(String::new, |site| site.output.text().to_string()),
            // drop: a framework without a usual folder leaves the field empty, and Deploy asks for the folder
            (Made::By(framework), None) => framework.row().outputs.first().copied().unwrap_or_default().to_string(),
            (Made::Unsaid | Made::Site(_), None) => String::new(),
        };
    }

    /// The form is at its start: nobody looked, nothing is chosen.
    fn forget_folder(&mut self) {
        self.folder = FolderState::Unseen;
        self.made = Made::Unsaid;
        self.all_frameworks = false;
        self.drafts.output.clear();
    }
}

impl Default for DeployUi {
    fn default() -> DeployUi {
        DeployUi {
            source: SourceKind::Folder,
            folder: FolderState::Unseen,
            made: Made::Unsaid,
            all_frameworks: false,
            staged: true,
            advanced: Advanced::Closed,
            version: None,
            percent: 25,
            minutes: DEFAULT_MINUTES,
            shown: Vec::new(),
            looked_at: 0,
            look_error: None,
            silent: BTreeMap::new(),
            notified: BTreeSet::new(),
            paths: BTreeMap::new(),
            drafts: DeployDrafts::default(),
            given: String::new(),
            new_page: None,
            after: After::Nothing,
        }
    }
}

/// The minutes a preview lasts when the person does not say.
pub(crate) const DEFAULT_MINUTES: u32 = 60;

/// The lengths of a preview the form offers, in minutes (all inside what the model takes).
pub(crate) const MINUTE_CHOICES: [u32; 4] = [15, 60, 240, 1440];

/// How often the machines are looked at while the window runs, in seconds. The one look that runs by itself.
pub(crate) const LOOK_EVERY_SECS: u64 = 60;

/// How long a machine is silent before the window tells, in seconds.
pub(crate) const SILENT_SECS: u64 = 120;

// ---- the work ----

/// One piece of work on a worker: calls to the machines of a network, and a look after them.
#[derive(Clone)]
pub(crate) struct Job {
    backend: Arc<dyn PagesBackend>,
    call: Call,
    /// The networks to look at after the call.
    looks: Vec<String>,
}

impl Job {
    /// What it does, as far as a sign-out goes.
    pub(crate) const fn kind(&self) -> Kind {
        match &self.call {
            Call::Look | Call::Folder { .. } | Call::NewPage { .. } | Call::Smaller { .. } => Kind::Looks,
            Call::Deploy { .. } | Call::Rollout { .. } | Call::Preview { .. } | Call::Revoke { .. } | Call::Remove { .. } | Call::Pause { .. } | Call::Resend { .. } | Call::Sync { .. } | Call::Pin { .. } | Call::Memory { .. } | Call::Workflow { .. } => Kind::Changes,
        }
    }

    /// What is not done when it does not come to run.
    pub(crate) const fn left(&self) -> Left {
        match &self.call {
            Call::Sync { .. } => Left::Servers,
            Call::Look | Call::Folder { .. } | Call::NewPage { .. } | Call::Smaller { .. } | Call::Workflow { .. } | Call::Deploy { .. } | Call::Rollout { .. } | Call::Preview { .. } | Call::Revoke { .. } | Call::Remove { .. } | Call::Pause { .. } | Call::Resend { .. } | Call::Pin { .. } | Call::Memory { .. } => Left::Page,
        }
    }
}

#[derive(Clone)]
enum Call {
    Deploy { page: Id, source: DeploySource, before: Vec<ModePlan>, deploys: Vec<DeployPlan>, after: Vec<ModePlan> },
    Rollout { page: Id, plans: Vec<RolloutPlan>, rollback: bool },
    Preview { page: Id, plans: Vec<azworkspace_core::pages_net::PreviewPlan> },
    Revoke { page: Id, sites: Vec<SitePlan> },
    Remove { page: Id, sites: Vec<SitePlan> },
    Pause { page: Id, sites: Vec<SitePlan>, on: bool },
    Resend { page: Id, plans: Vec<RolloutPlan> },
    Sync { sync: NetworkSync, change: MemberChange },
    Pin { page: Id, plans: Vec<PinPlan>, pinned: bool },
    Memory { plan: MemoryPlan },
    /// Reads what the `azproxy.json` of a folder has made smaller.
    Smaller { folder: String },
    Look,
    /// What a folder of this computer holds. It asks no machine.
    Folder { path: String },
    /// The same for a folder that gets a page of its own.
    NewPage { folder: String },
    /// The workflow of a project of this computer. It asks no machine.
    Workflow { page: Id, plan: WorkflowPlan },
}

/// What a call was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum What {
    Deploy,
    Rollout,
    RollBack,
    Preview,
    Revoke,
    Remove,
    /// The page is paused (`true`) or shown again.
    Pause(bool),
    Resend,
    Sync,
    Pin,
    Memory,
    Smaller,
    Look,
    Folder,
    NewPage,
    Workflow,
}

/// What the work found.
#[derive(Clone, Debug)]
pub(crate) struct Answer {
    pub(crate) what: What,
    pub(crate) page: Option<Id>,
    /// The network updated by a Memory call.
    pub(crate) network: Option<Id>,
    /// The version the call was about, as the page names it; the host that was removed; the file that was written.
    pub(crate) label: Option<String>,
    /// The share it was rolled out to.
    pub(crate) percent: Option<u8>,
    /// What the machines took, or why a call was refused.
    pub(crate) result: Result<Delivery, Words>,
    /// What the servers said to the removal of a page.
    pub(crate) removal: Option<Heard<Removal>>,
    /// What azproxy said about a failure, for the activity list.
    pub(crate) why: Option<String>,
    /// What azproxy said beside a call that failed.
    pub(crate) notes: Vec<String>,
    /// The rollout the machines took (for the history of the page).
    pub(crate) rolled: Option<RolloutPlan>,
    /// The mode the machines took (`true`: new versions wait).
    pub(crate) mode: Option<bool>,
    /// The pin state the machines took.
    pub(crate) pinned: Option<bool>,
    /// The `(memory_mb, surge_headroom_mb)` the machines took.
    pub(crate) memory: Option<(u64, u64)>,
    /// The folder that was deployed. A file has none.
    pub(crate) from: Option<String>,
    /// What a folder holds, after a look at one.
    pub(crate) folder: Option<FolderState>,
    /// The folder that gets a page of its own, and what it holds.
    pub(crate) for_page: Option<(String, Result<FolderLook, PagesError>)>,
    /// The folder that was read, and what it has made smaller.
    pub(crate) smaller: Option<(String, Vec<Smaller>)>,
    /// The Pages network that was changed (its name), and what that showed about it.
    pub(crate) learned: Option<(String, Learned)>,
    pub(crate) links: Vec<ShownLink>,
    /// What the machines held when they were looked at after the call.
    pub(crate) reads: Vec<NetworkRead>,
    /// Whether the machines know the last change of the networks that were looked at, by the name of the network.
    pub(crate) sent: Vec<(String, Sent)>,
    /// Why a look could not be made.
    pub(crate) look: Result<(), Words>,
    pub(crate) at: u64,
}

impl Answer {
    fn new(what: What, page: Option<Id>, at: u64) -> Answer {
        Answer { what, page, network: None, label: None, percent: None, result: Ok(Delivery::nobody()), removal: None, why: None, notes: Vec::new(), rolled: None, mode: None, pinned: None, memory: None, from: None, folder: None, for_page: None, smaller: None, learned: None, links: Vec::new(), reads: Vec::new(), sent: Vec::new(), look: Ok(()), at }
    }
}

/// What the calls of one action gave: the merged delivery, or the first refusal.
struct Collected {
    deliveries: Vec<Delivery>,
    failure: Option<Words>,
    /// What azproxy said about the first failure.
    why: Option<String>,
    /// What it said beside the calls when one of them failed.
    notes: Vec<String>,
}

impl Collected {
    fn new() -> Collected {
        Collected { deliveries: Vec::new(), failure: None, why: None, notes: Vec::new() }
    }

    /// Keeps the answer of a call; after a refusal the rest of the calls are not made.
    fn take(&mut self, result: Result<Delivery, PagesError>) -> bool {
        match result {
            Ok(delivery) => {
                self.deliveries.push(delivery);
                true
            }
            Err(error) => {
                self.refuse(&error);
                false
            }
        }
    }

    /// Keeps the first refusal: its words, and what azproxy said.
    fn refuse(&mut self, error: &PagesError) {
        if self.failure.is_none() {
            self.failure = Some(error.words());
            self.why = error.log_text().map(|text| text.chars().take(300).collect());
            self.notes = self.deliveries.iter().flat_map(|delivery| &delivery.notes).chain(error.notes()).cloned().collect();
        }
    }

    fn finish(self) -> Result<Delivery, Words> {
        match self.failure {
            Some(words) => Err(words),
            None => Ok(Delivery::merged(&self.deliveries)),
        }
    }
}

/// Runs `job`. Blocking: a worker calls it.
pub(crate) fn run(job: Job) -> Answer {
    let backend = job.backend.as_ref();
    let at = azul_appkit::update::unix_now();
    let mut got = Collected::new();
    let mut answer = match job.call {
        Call::Deploy { page, source, before, deploys, after } => {
            let mut answer = Answer::new(What::Deploy, Some(page), at);
            let mut go = true;
            for plan in &before {
                go = go && got.take(backend.set_mode(plan));
                if go {
                    answer.mode = Some(plan.staged);
                }
            }
            for plan in &deploys {
                go = go && got.take(backend.deploy(plan, &source));
            }
            if go {
                answer.from = match source {
                    DeploySource::Folder(folder) | DeploySource::Project { folder, .. } => Some(folder),
                    DeploySource::Sdt(_) => None,
                };
            }
            for plan in &after {
                go = go && got.take(backend.set_mode(plan));
                if go {
                    answer.mode = Some(plan.staged);
                }
            }
            answer
        }
        Call::Rollout { page, plans, rollback } => {
            let mut answer = Answer::new(if rollback { What::RollBack } else { What::Rollout }, Some(page), at);
            answer.label = plans.first().map(|p| p.label.clone());
            answer.percent = plans.first().map(|p| p.percent);
            let mut go = true;
            for plan in &plans {
                go = go && got.take(backend.rollout(plan));
            }
            if go {
                answer.rolled = plans.first().cloned();
            }
            answer
        }
        Call::Resend { page, plans } => {
            let mut answer = Answer::new(What::Resend, Some(page), at);
            let mut go = true;
            for plan in &plans {
                go = go && got.take(backend.rollout(plan));
            }
            if go {
                answer.rolled = plans.first().cloned();
            }
            answer
        }
        Call::Preview { page, plans } => {
            let mut answer = Answer::new(What::Preview, Some(page), at);
            answer.label = plans.first().map(|p| p.label.clone());
            let mut go = true;
            for plan in &plans {
                if !go {
                    break;
                }
                match backend.preview(plan) {
                    Ok(link) => {
                        got.deliveries.push(link.delivery.clone());
                        answer.links.push(ShownLink { network: plan.site.network.clone(), url: link.url.clone(), until: link.until });
                    }
                    Err(error) => {
                        got.refuse(&error);
                        go = false;
                    }
                }
            }
            answer
        }
        Call::Revoke { page, sites } => {
            let answer = Answer::new(What::Revoke, Some(page), at);
            let mut go = true;
            for site in &sites {
                go = go && got.take(backend.revoke_previews(site));
            }
            answer
        }
        Call::Remove { page, sites } => {
            let removal = remove_everywhere(backend, &page, &sites, |result| {
                got.take(result);
            });
            let mut answer = Answer::new(What::Remove, Some(page), at);
            answer.label = sites.first().map(|site| site.host.clone());
            answer.removal = Some(removal);
            answer
        }
        Call::Pause { page, sites, on } => {
            let answer = Answer::new(What::Pause(on), Some(page), at);
            for site in &sites {
                got.take(backend.pause_site(site, on));
            }
            answer
        }
        Call::Sync { sync, change } => {
            let mut answer = Answer::new(What::Sync, None, at);
            got.take(backend.sync_network(&sync, &change).map(|synced| {
                answer.learned = Some((sync.name.clone(), synced.learned));
                synced.delivery
            }));
            answer
        }
        Call::Pin { page, plans, pinned } => {
            let mut answer = Answer::new(What::Pin, Some(page), at);
            let mut go = true;
            for plan in &plans {
                go = go && got.take(backend.set_pinned(plan));
            }
            if go {
                answer.pinned = Some(pinned);
            }
            answer
        }
        Call::Memory { plan } => {
            let mut answer = Answer::new(What::Memory, None, at);
            answer.network = Some(plan.network_id.clone());
            if got.take(backend.set_memory(&plan)) {
                answer.memory = Some((plan.memory_mb, plan.surge_headroom_mb));
            }
            answer
        }
        Call::Smaller { folder } => {
            let mut answer = Answer::new(What::Smaller, None, at);
            match backend.smaller(&folder) {
                Ok(on) => answer.smaller = Some((folder, on)),
                Err(error) => got.refuse(&error),
            }
            answer
        }
        Call::Look => Answer::new(What::Look, None, at),
        Call::Folder { path } => {
            let mut answer = Answer::new(What::Folder, None, at);
            answer.folder = Some(match backend.look_folder(&path) {
                Ok(look) => FolderState::Seen { path, look },
                // drop: a path that is half typed is no fault, and a deploy of a folder that is not there says so
                Err(_) => FolderState::Unread { path },
            });
            answer
        }
        Call::NewPage { folder } => {
            let mut answer = Answer::new(What::NewPage, None, at);
            let look = backend.look_folder(&folder);
            answer.for_page = Some((folder, look));
            answer
        }
        Call::Workflow { page, plan } => {
            let mut answer = Answer::new(What::Workflow, Some(page), at);
            match backend.write_workflow(&plan) {
                Ok(file) => {
                    answer.label = Some(file.path);
                    got.deliveries.push(Delivery::nobody().with_notes(file.notes));
                }
                Err(error) => got.refuse(&error),
            }
            answer
        }
    };
    answer.why.clone_from(&got.why);
    answer.notes.clone_from(&got.notes);
    answer.result = got.finish();
    let mut first_error: Option<Words> = None;
    for name in &job.looks {
        let read = backend.read_sites(name);
        let sent = match backend.sent(name) {
            Ok(Sent::NotYet(_)) if read == Err(PagesError::Unreachable) => Sent::NotYet(NotYet::Silent),
            Ok(sent) => sent,
            // drop: it is asked again at the next look
            Err(_) => Sent::NotKnown,
        };
        answer.sent.push((name.clone(), sent));
        match read {
            Ok(sites) => answer.reads.push(NetworkRead { network: name.clone(), sites }),
            Err(error) => {
                first_error.get_or_insert_with(|| error.words());
            }
        }
    }
    answer.look = first_error.map_or(Ok(()), Err);
    answer
}

/// What only this screen asks of its host.
#[derive(Clone)]
pub(crate) enum Out {
    /// A call or a look goes to a worker. `busy` is the key of the words the window shows while it runs.
    Job { busy: &'static str, job: Job },
    /// A look that nobody waits for goes to a worker.
    Quietly(Job),
    /// The page is shown (a phone's sheet of a page), after a sheet of the calls was left.
    Page(String),
    /// The form of a new page opens, for this folder. `address`: the one the folder names already.
    NewPage { folder: String, address: Option<String> },
    /// The form of a new site opens, for the WordPress in this folder.
    NewSite { folder: String, address: Option<String>, setup: FolderSetup },
    /// The page was made from this folder.
    From { page: Id, folder: String },
    /// The page at this address is gone.
    Gone { host: String },
    /// The form that rolls the new version of the page out opens, at [`FIRST_SHARE`].
    RollOut { page: Id },
}

/// What the screen asks of its host.
pub(crate) type Cmd = screen::Cmd<DeploySheet, Out>;

/// The job that carries a change of a Pages network to its machines, then looks at them.
pub(crate) fn sync_job(model: &Workspace, backends: &Backends, network: &str, change: MemberChange) -> Option<Job> {
    let sync = model.network_sync(network).ok().filter(|s| s.kind == NetworkKind::Pages)?;
    let looks = vec![sync.name.clone()];
    Some(Job { backend: backends.pages.clone(), call: Call::Sync { sync, change }, looks })
}

/// The names of the Pages networks that have a machine: what a look asks about.
fn network_names(model: &Workspace) -> Vec<String> {
    model.networks_of_kind(azworkspace_core::networks::NetworkKind::Pages).iter().filter(|n| !n.members.is_empty()).map(|n| n.name.clone()).collect()
}

/// The names of the networks of one page.
fn page_networks(model: &Workspace, page: &str) -> Vec<String> {
    model.page(page).map(|p| model.networks_of_page(p).iter().map(|n| n.name.clone()).collect()).unwrap_or_default()
}

/// The job that looks at the machines of every network that has one.
pub(crate) fn look_job(model: &Workspace, backends: &Backends) -> Option<Job> {
    let looks = network_names(model);
    (!looks.is_empty()).then(|| Job { backend: backends.pages.clone(), call: Call::Look, looks })
}

// ---- the timer ----

/// The look that runs by itself, once a minute while the window runs: nothing else opens a connection to a machine on its
/// own. A sample run never looks by itself, and nothing looks while the keys of the servers wait for the person
/// (`Facts::calm`).
pub(crate) fn due(st: &DeployUi, model: &Workspace, f: &Facts<'_>) -> Option<DeployAct> {
    if !f.calm || network_names(model).is_empty() {
        return None;
    }
    (f.now.saturating_sub(st.looked_at) >= LOOK_EVERY_SECS).then_some(DeployAct::Look)
}

/// The look at the folder that stands in the form, when nobody looked at it yet.
pub(crate) fn folder_due(st: &DeployUi, sheet: Option<&DeploySheet>) -> Option<DeployAct> {
    let path = st.path();
    let open = matches!(sheet, Some(DeploySheet::Deploy { .. })) && st.source == SourceKind::Folder && !path.is_empty();
    (open && st.folder.path() != Some(path)).then_some(DeployAct::LookFolder)
}

/// The lines of the machines that do not answer: after two minutes, red.
pub(crate) fn lines(st: &DeployUi, model: &Workspace) -> Vec<Line> {
    let now = st.looked_at;
    st.silent
        .iter()
        .filter(|(_, since)| now.saturating_sub(**since) >= SILENT_SECS)
        .filter_map(|(proxy, since)| {
            let server = model.server_of_program(proxy, azworkspace_core::installs::Program::Azproxy)?;
            let minutes = now.saturating_sub(*since) / 60;
            Some(Line {
                id: format!("silent:{proxy}"),
                level: Level::Fail,
                source: server.name.clone(),
                words: Words::new("azworkspace-pages-silent").arg("minutes", minutes),
                fix: None,
                place: Place::Server(server.id.clone()),
            })
        })
        .collect()
}

// ---- the sheets ----

/// The name a sheet of the calls to the machines has: for the state op.
pub(crate) fn name(sheet: &DeploySheet) -> &'static str {
    match sheet {
        DeploySheet::Deploy { .. } => "deploy",
        DeploySheet::Into { .. } => "deploy-into",
        DeploySheet::Rollout { .. } => "rollout",
        DeploySheet::RollBack { .. } => "rollback",
        DeploySheet::Preview { .. } => "preview",
        DeploySheet::Links { .. } => "preview-links",
        DeploySheet::Memory { .. } => "memory",
    }
}

/// Where the screen goes after a sheet is done: a phone back to the page, a desktop to the list. What was made for the sheet
/// is forgotten.
fn leave(st: &mut DeployUi, f: &Facts<'_>, page: &str, cmds: &mut Vec<Cmd>) {
    st.forget_links();
    if f.phone {
        cmds.push(Cmd::Out(Out::Page(page.to_string())));
    } else {
        cmds.push(Cmd::Close);
    }
}

/// The version a form starts with: the newest that waits, else the newest that is not the live one, else the newest.
pub(crate) fn default_version(model: &Workspace, page: &str) -> Option<String> {
    let found = model.page(page)?;
    found
        .staged_versions()
        .last()
        .map(|v| v.label.clone())
        .or_else(|| found.versions.iter().rev().find(|v| found.live.as_deref() != Some(v.label.as_str())).map(|v| v.label.clone()))
        .or_else(|| found.versions.last().map(|v| v.label.clone()))
}

/// Opens a sheet with its choices at their start.
fn open_sheet(st: &mut DeployUi, model: &Workspace, f: &Facts<'_>, sheet: DeploySheet, cmds: &mut Vec<Cmd>) {
    if !f.may_manage_servers(model) {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-pages-not-allowed"))));
        return;
    }
    st.forget_links();
    st.new_page = None;
    st.after = After::Nothing;
    st.give(String::new());
    cmds.push(Cmd::Unfocus);
    cmds.push(Cmd::Notice(None));
    let page = sheet.page().to_string();
    match &sheet {
        DeploySheet::Deploy { .. } => {
            st.source = SourceKind::Folder;
            st.forget_folder();
            st.staged = true;
            st.advanced = Advanced::Closed;
            st.give(st.paths.get(&page).cloned().unwrap_or_default());
        }
        DeploySheet::Rollout { .. } | DeploySheet::Preview { .. } => {
            st.version = default_version(model, &page);
            st.percent = 25;
            st.minutes = DEFAULT_MINUTES;
        }
        DeploySheet::Into { .. } | DeploySheet::RollBack { .. } | DeploySheet::Links { .. } => {}
        DeploySheet::Memory { network } => {
            let net = model.network(network);
            st.drafts.memory_mb = net.and_then(|n| n.memory_mb).unwrap_or(DEFAULT_MEMORY_MB).to_string();
            st.drafts.surge_headroom_mb = net.and_then(|n| n.surge_headroom_mb).unwrap_or(DEFAULT_SURGE_HEADROOM_MB).to_string();
        }
    }
    cmds.push(Cmd::Open(sheet));
}

/// The pages that a new version can go to now.
pub(crate) fn pages_that_take(model: &Workspace, f: &Facts<'_>) -> Vec<Id> {
    model.pages.list.iter().filter(|page| why_not(model, f, &page.id).is_none()).map(|page| page.id.clone()).collect()
}

/// Whether a folder can be taken from another program now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TakesFolder {
    Yes,
    NotAllowed,
    /// It waits until there is one (`ws_waiting`).
    NoWebServer,
}

pub(crate) fn takes_folder(model: &Workspace, f: &Facts<'_>) -> TakesFolder {
    if !f.may_manage_servers(model) {
        return TakesFolder::NotAllowed;
    }
    let has_servers = model.networks_of_kind(azworkspace_core::networks::NetworkKind::Pages).iter().any(|network| !network.members.is_empty());
    if has_servers { TakesFolder::Yes } else { TakesFolder::NoWebServer }
}

/// A folder came from another program. The one page that was deployed from it last gets the next version; else the person says which
/// page, and where there is none yet, the folder gets one of its own.
fn take_folder(st: &mut DeployUi, model: &Workspace, f: &Facts<'_>, folder: String, cmds: &mut Vec<Cmd>) {
    let refusal = match takes_folder(model, f) {
        TakesFolder::Yes => None,
        TakesFolder::NotAllowed => Some("azworkspace-pages-not-allowed"),
        TakesFolder::NoWebServer => Some("azworkspace-file-no-servers"),
    };
    if let Some(words) = refusal {
        cmds.push(Cmd::Notice(Some(Words::new(words))));
        return;
    }
    let pages = pages_that_take(model, f);
    let its_pages: Vec<&Id> = pages.iter().filter(|page| st.paths.get(*page).is_some_and(|from| Path::new(from) == Path::new(&folder))).collect();
    match its_pages.as_slice() {
        [page] => open_form(st, model, f, (*page).clone(), folder, cmds),
        [] if pages.is_empty() => new_page(st, f, folder, cmds),
        [] | [_, _, ..] => open_sheet(st, model, f, DeploySheet::Into { folder }, cmds),
    }
}

/// A folder gets a page of its own: a look at it says which form asks for the rest.
fn new_page(st: &mut DeployUi, f: &Facts<'_>, folder: String, cmds: &mut Vec<Cmd>) {
    st.new_page = Some(folder.clone());
    cmds.push(Cmd::Notice(None));
    cmds.push(Cmd::Out(Out::Quietly(Job { backend: f.backends.pages.clone(), call: Call::NewPage { folder }, looks: Vec::new() })));
}

/// The look came back: a WordPress that is set up on the servers needs an admin and a database, any other site a name and an address.
fn new_page_for(st: &mut DeployUi, folder: String, look: Result<FolderLook, PagesError>, at: u64, cmds: &mut Vec<Cmd>) {
    // something else was opened meanwhile
    if st.new_page.as_ref() != Some(&folder) {
        return;
    }
    st.new_page = None;
    match look {
        Ok(FolderLook::HasSiteFile { address, setup: Some(setup), .. }) => cmds.push(Cmd::Out(Out::NewSite { folder, address, setup })),
        Ok(FolderLook::HasSiteFile { address, setup: None, .. }) => cmds.push(Cmd::Out(Out::NewPage { folder, address })),
        Ok(FolderLook::Php(_) | FolderLook::Sites(_) | FolderLook::NoneKnown) => cmds.push(Cmd::Out(Out::NewPage { folder, address: None })),
        Err(error) => {
            if let Some(why) = error.log_text() {
                cmds.push(Cmd::Log(at, Words::new("azworkspace-log-why").arg("why", why)));
            }
            cmds.push(Cmd::Notice(Some(error.words())));
        }
    }
}

/// The form of a new version of `page`, with `folder` in it. A page that takes no version now says why.
fn open_form(st: &mut DeployUi, model: &Workspace, f: &Facts<'_>, page: String, folder: String, cmds: &mut Vec<Cmd>) {
    if let Some(reason) = why_not(model, f, &page) {
        cmds.push(Cmd::Close);
        cmds.push(Cmd::Notice(Some(Words::new(reason))));
        return;
    }
    open_sheet(st, model, f, DeploySheet::Deploy { page }, cmds);
    st.give(folder);
}

// ---- the plans: what the model makes of a button ----

/// A call with the networks to look at after it.
type Planned = Result<(Call, Vec<String>), Words>;

/// Where the files come from, as the form says it. `path` is the path of the form, or the word that stands for it.
fn source_of(st: &DeployUi, path: &str) -> DeploySource {
    match (st.source, st.framework()) {
        (SourceKind::Folder, Some(framework)) => DeploySource::Project { folder: path.to_string(), framework, output: OutputFolder::typed(&st.drafts.output) },
        (SourceKind::Folder, None) => DeploySource::Folder(path.to_string()),
        (SourceKind::Sdt, _) => DeploySource::Sdt(path.to_string()),
    }
}

/// What "Advanced" has changed for the folder that is deployed. It stands in the `azproxy.json`, which a project gets with the deploy.
fn smaller_in(st: &DeployUi, source: &DeploySource) -> Option<Vec<Smaller>> {
    match source {
        DeploySource::Folder(folder) => st.advanced.changed(folder),
        DeploySource::Project { .. } | DeploySource::Sdt(_) => None,
    }
}

/// Why the folder of the form cannot be deployed as it stands there.
fn folder_not_ready(st: &DeployUi) -> Option<Words> {
    match (st.look()?, st.framework()) {
        (FolderLook::HasSiteFile { .. }, _) => None,
        (FolderLook::Php(name), _) => Some(Words::new("azworkspace-pages-deploy-php").arg("name", name)),
        (FolderLook::Sites(_) | FolderLook::NoneKnown, None) => Some(Words::new("azworkspace-pages-deploy-framework-empty")),
        (FolderLook::Sites(_) | FolderLook::NoneKnown, Some(framework)) if framework.template().is_none() => Some(Words::new("azworkspace-pages-deploy-framework-none").arg("name", framework.name())),
        (FolderLook::Sites(_) | FolderLook::NoneKnown, Some(_)) => st.drafts.output.trim().is_empty().then(|| Words::new("azworkspace-pages-deploy-output-empty")),
    }
}

/// Puts the choices of the form into a plan: whether the new version waits, and what is made smaller.
fn as_chosen(st: &DeployUi, page: &Page, source: &DeploySource, plan: &mut DeployPlan) {
    plan.staged = st.staged && page.live.is_some();
    plan.smaller = smaller_in(st, source);
}

fn plan_deploy(st: &DeployUi, model: &Workspace, f: &Facts<'_>, page: &str) -> Planned {
    let path = st.path();
    if path.is_empty() {
        return Err(Words::new("azworkspace-pages-deploy-path-empty"));
    }
    if let Some(words) = folder_not_ready(st) {
        return Err(words);
    }
    let c = PagesCtx { actor: f.actor, today: f.today, limits: f.limits };
    let mut deploys = model.plan_page_deploy(&c, page)?;
    let found = model.page(page).ok_or_else(|| Words::new("azworkspace-pages-unknown"))?;
    // the first version goes live at once, so the mode that holds the next ones back is set after it; later ones wait from the start
    let first = found.versions.is_empty();
    let waiting_now = !found.follow_newest;
    let modes = if st.staged == waiting_now { Vec::new() } else { model.plan_page_mode(&c, page, st.staged)? };
    let source = source_of(st, path);
    deploys.iter_mut().for_each(|plan| as_chosen(st, found, &source, plan));
    let (before, after) = if first { (Vec::new(), modes) } else { (modes, Vec::new()) };
    Ok((Call::Deploy { page: page.to_string(), source, before, deploys, after }, page_networks(model, page)))
}

/// The workflow of the folder in the form, for the host of the page. No server is asked before or after it.
fn plan_workflow(st: &DeployUi, model: &Workspace, page: &str) -> Planned {
    let path = st.path();
    if path.is_empty() {
        return Err(Words::new("azworkspace-pages-deploy-path-empty"));
    }
    if let Some(words) = folder_not_ready(st) {
        return Err(words);
    }
    let framework = match st.look() {
        Some(FolderLook::HasSiteFile { .. }) => None,
        Some(FolderLook::Php(_) | FolderLook::Sites(_) | FolderLook::NoneKnown) | None => Some(st.framework().ok_or_else(|| Words::new("azworkspace-pages-deploy-framework-empty"))?),
    };
    let found = model.page(page).ok_or_else(|| Words::new("azworkspace-pages-unknown"))?;
    let plan = WorkflowPlan { folder: path.to_string(), host: found.address.clone(), framework, output: OutputFolder::typed(&st.drafts.output) };
    Ok((Call::Workflow { page: page.to_string(), plan }, Vec::new()))
}

fn plan_smaller(st: &DeployUi) -> Planned {
    match st.path() {
        "" => Err(Words::new("azworkspace-pages-deploy-path-empty")),
        folder => Ok((Call::Smaller { folder: folder.to_string() }, Vec::new())),
    }
}

fn plan_rollout(st: &DeployUi, model: &Workspace, f: &Facts<'_>, page: &str) -> Planned {
    let label = st.version.clone().or_else(|| default_version(model, page)).ok_or_else(|| Words::new("azworkspace-pages-versions-none"))?;
    let c = PagesCtx { actor: f.actor, today: f.today, limits: f.limits };
    let plans = model.plan_page_rollout(&c, page, &label, st.percent)?;
    Ok((Call::Rollout { page: page.to_string(), plans, rollback: false }, page_networks(model, page)))
}

fn plan_roll_back(model: &Workspace, f: &Facts<'_>, page: &str) -> Planned {
    let c = PagesCtx { actor: f.actor, today: f.today, limits: f.limits };
    let plans = model.plan_page_rollback(&c, page)?;
    Ok((Call::Rollout { page: page.to_string(), plans, rollback: true }, page_networks(model, page)))
}

fn plan_preview(st: &DeployUi, model: &Workspace, f: &Facts<'_>, page: &str) -> Planned {
    let label = st.version.clone().or_else(|| default_version(model, page)).ok_or_else(|| Words::new("azworkspace-pages-versions-none"))?;
    let c = PagesCtx { actor: f.actor, today: f.today, limits: f.limits };
    let plans = model.plan_page_preview(&c, page, &label, st.minutes)?;
    Ok((Call::Preview { page: page.to_string(), plans }, page_networks(model, page)))
}

fn plan_revoke(model: &Workspace, f: &Facts<'_>, page: &str) -> Planned {
    let c = PagesCtx { actor: f.actor, today: f.today, limits: f.limits };
    let sites = model.plan_page_sites(&c, page)?;
    Ok((Call::Revoke { page: page.to_string(), sites }, page_networks(model, page)))
}

fn plan_remove(model: &Workspace, f: &Facts<'_>, page: &str) -> Planned {
    let c = PagesCtx { actor: f.actor, today: f.today, limits: f.limits };
    let sites = model.plan_page_sites(&c, page)?;
    Ok((Call::Remove { page: page.to_string(), sites }, page_networks(model, page)))
}

fn plan_pause(model: &Workspace, f: &Facts<'_>, page: &str, on: bool) -> Planned {
    let c = PagesCtx { actor: f.actor, today: f.today, limits: f.limits };
    let sites = model.plan_page_sites(&c, page)?;
    Ok((Call::Pause { page: page.to_string(), sites, on }, page_networks(model, page)))
}

/// The state the machines should hold, said again: the rollout that runs, else the live version for everybody.
fn plan_resend(model: &Workspace, f: &Facts<'_>, page: &str) -> Planned {
    let found = model.page(page).ok_or_else(|| Words::new("azworkspace-pages-unknown"))?;
    let (label, percent) = match (&found.rollout, &found.live) {
        (Some(rollout), _) => (rollout.version.clone(), rollout.percent),
        (None, Some(live)) => (live.clone(), 100),
        (None, None) => return Err(Words::new("azworkspace-pages-rollout-no-live")),
    };
    let c = PagesCtx { actor: f.actor, today: f.today, limits: f.limits };
    let plans = model.plan_page_rollout(&c, page, &label, percent)?;
    Ok((Call::Resend { page: page.to_string(), plans }, page_networks(model, page)))
}

fn plan_pin(model: &Workspace, f: &Facts<'_>, page: &str, pinned: bool) -> Planned {
    let c = PagesCtx { actor: f.actor, today: f.today, limits: f.limits };
    let plans = model.plan_page_pin(&c, page, pinned)?;
    Ok((Call::Pin { page: page.to_string(), plans, pinned }, page_networks(model, page)))
}

fn parse_memory_drafts(st: &DeployUi) -> Result<(u64, u64), Words> {
    let invalid = || Words::new("azworkspace-networks-memory-range").arg("min", MIN_MEMORY_MB).arg("max", MAX_MEMORY_MB);
    let memory_mb = st.drafts.memory_mb.trim().parse::<u64>().map_err(|_| invalid())?;
    let headroom_mb = st.drafts.surge_headroom_mb.trim().parse::<u64>().map_err(|_| invalid())?;
    Ok((memory_mb, headroom_mb))
}

fn plan_memory(st: &DeployUi, model: &Workspace, f: &Facts<'_>, network: &str) -> Planned {
    let (memory_mb, headroom_mb) = parse_memory_drafts(st)?;
    let c = PagesCtx { actor: f.actor, today: f.today, limits: f.limits };
    let plan = model.plan_network_memory(&c, network, memory_mb, headroom_mb)?;
    let looks = vec![plan.network.clone()];
    Ok((Call::Memory { plan }, looks))
}

/// What a button of a page cannot do now, as the key of the words that say why. None: it can.
pub(crate) fn why_not(model: &Workspace, f: &Facts<'_>, page: &str) -> Option<&'static str> {
    if !f.may_manage_servers(model) {
        return Some("azworkspace-pages-not-allowed");
    }
    let found = model.page(page)?;
    if found.mode != PageMode::Proxy {
        return Some("azworkspace-pages-rollout-needs-proxy");
    }
    if model.networks_of_page(found).iter().all(|n| n.members.is_empty()) {
        return Some("azworkspace-pages-rollout-needs-network");
    }
    None
}

/// Whether the visitors can go back now, and the reason when not.
pub(crate) fn why_not_roll_back(model: &Workspace, f: &Facts<'_>, page: &str) -> Option<&'static str> {
    if let Some(reason) = why_not(model, f, page) {
        return Some(reason);
    }
    let c = PagesCtx { actor: f.actor, today: f.today, limits: f.limits };
    model.plan_page_rollback(&c, page).is_err().then_some("azworkspace-pages-no-older")
}

/// The commands a terminal types for what the open sheet is about: one line for each network of the page. A form that is not
/// filled yet shows its placeholder (`FOLDER`, or `FILE` for a file).
pub(crate) fn commands(st: &DeployUi, model: &Workspace, f: &Facts<'_>, sheet: &DeploySheet) -> Vec<String> {
    let c = PagesCtx { actor: f.actor, today: f.today, limits: f.limits };
    let page = sheet.page();
    let version = || st.version.clone().or_else(|| default_version(model, page));
    match sheet {
        DeploySheet::Deploy { .. } => {
            let typed = st.path();
            let empty = match st.source {
                SourceKind::Folder => "FOLDER",
                SourceKind::Sdt => "FILE",
            };
            let source = source_of(st, if typed.is_empty() { empty } else { typed });
            let (Some(found), Ok(mut plans)) = (model.page(page), model.plan_page_deploy(&c, page)) else { return Vec::new() };
            plans.iter_mut().for_each(|plan| as_chosen(st, found, &source, plan));
            plans.iter().map(|plan| plan.command(&source)).collect()
        }
        DeploySheet::Rollout { .. } => version()
            .and_then(|label| model.plan_page_rollout(&c, page, &label, st.percent).ok())
            .map(|plans| plans.iter().map(RolloutPlan::command).collect())
            .unwrap_or_default(),
        DeploySheet::RollBack { .. } => model.plan_page_rollback(&c, page).map(|plans| plans.iter().map(RolloutPlan::command).collect()).unwrap_or_default(),
        DeploySheet::Preview { .. } => version()
            .and_then(|label| model.plan_page_preview(&c, page, &label, st.minutes).ok())
            .map(|plans| plans.iter().map(azworkspace_core::pages_net::PreviewPlan::command).collect())
            .unwrap_or_default(),
        DeploySheet::Into { .. } | DeploySheet::Links { .. } => Vec::new(),
        DeploySheet::Memory { network } => {
            let Ok((memory_mb, headroom_mb)) = parse_memory_drafts(st) else { return Vec::new() };
            model.plan_network_memory(&c, network, memory_mb, headroom_mb).map(|plan| vec![plan.command()]).unwrap_or_default()
        }
    }
}

// ---- the buttons ----

/// Starts a call: the job goes to the host, or the words that say why not.
fn start(f: &Facts<'_>, planned: Planned, busy: &'static str, cmds: &mut Vec<Cmd>) -> bool {
    match planned {
        Ok((call, looks)) => {
            let job = Job { backend: f.backends.pages.clone(), call, looks };
            cmds.push(Cmd::Notice(None));
            cmds.push(Cmd::Out(Out::Job { busy, job }));
            true
        }
        Err(words) => {
            cmds.push(Cmd::Notice(Some(words)));
            false
        }
    }
}

/// What the buttons of the calls to the machines do. `sheet` is the sheet of the calls that lies open, if one does.
pub(crate) fn update(st: &mut DeployUi, model: &mut Workspace, f: &Facts<'_>, sheet: Option<&DeploySheet>, act: DeployAct) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    match act {
        DeployAct::Sheet(sheet) => open_sheet(st, model, f, sheet, &mut cmds),
        DeployAct::Back(page) => match page {
            Some(page) => leave(st, f, &page, &mut cmds),
            None => {
                st.forget_links();
                cmds.push(Cmd::Close);
            }
        },
        DeployAct::Folder(folder) => take_folder(st, model, f, folder, &mut cmds),
        DeployAct::RollOutFolder(folder) => {
            take_folder(st, model, f, folder, &mut cmds);
            // a folder that has no page yet gets a first version, and everybody sees that one
            if let Some(Cmd::Open(DeploySheet::Deploy { page })) = cmds.last() {
                st.after = After::RollOut { page: page.clone() };
            }
        }
        DeployAct::Form { page, folder } => open_form(st, model, f, page, folder, &mut cmds),
        DeployAct::NewPage(folder) => new_page(st, f, folder, &mut cmds),
        DeployAct::Source(kind) => st.source = kind,
        DeployAct::LookFolder => {
            let path = st.path().to_string();
            st.forget_folder();
            st.folder = FolderState::Looking { path: path.clone() };
            cmds.push(Cmd::Out(Out::Quietly(Job { backend: f.backends.pages.clone(), call: Call::Folder { path }, looks: Vec::new() })));
        }
        DeployAct::Made(made) => st.choose(made),
        DeployAct::AllFrameworks => st.all_frameworks = true,
        DeployAct::Workflow => {
            if let Some(DeploySheet::Deploy { page }) = sheet {
                start(f, plan_workflow(st, model, page), "azworkspace-busy-pages-workflow", &mut cmds);
            }
        }
        DeployAct::Staged(on) => st.staged = on,
        DeployAct::Advanced => {
            start(f, plan_smaller(st), "azworkspace-busy-pages-folder", &mut cmds);
        }
        DeployAct::Smaller(part, wanted) => match &mut st.advanced {
            // in the order of the list, so that a choice that is taken back is no change
            Advanced::Open { on, .. } => *on = Smaller::ALL.into_iter().filter(|one| if *one == part { wanted } else { on.contains(one) }).collect(),
            Advanced::Closed => {}
        },
        DeployAct::Version(label) => st.version = Some(label),
        DeployAct::Percent(percent) => st.percent = percent.clamp(1, 100),
        DeployAct::Minutes(minutes) => st.minutes = minutes.clamp(PREVIEW_MINUTES.0, PREVIEW_MINUTES.1),
        DeployAct::Deploy | DeployAct::Enter => {
            match sheet {
                Some(DeploySheet::Deploy { page }) => {
                    let planned = plan_deploy(st, model, f, page);
                    if planned.is_ok() {
                        let path = st.path().to_string();
                        st.paths.insert(page.clone(), path);
                    }
                    if start(f, planned, "azworkspace-busy-pages-deploy", &mut cmds) {
                        leave(st, f, page, &mut cmds);
                    }
                }
                Some(DeploySheet::Memory { network }) if act == DeployAct::Enter => {
                    let planned = plan_memory(st, model, f, network);
                    if start(f, planned, "azworkspace-busy-pages-memory", &mut cmds) {
                        cmds.push(Cmd::Close);
                    }
                }
                _ => {}
            }
        }
        DeployAct::Memory => {
            if let Some(DeploySheet::Memory { network }) = sheet {
                let planned = plan_memory(st, model, f, network);
                if start(f, planned, "azworkspace-busy-pages-memory", &mut cmds) {
                    cmds.push(Cmd::Close);
                }
            }
        }
        DeployAct::Pin { page, pinned } => {
            let planned = plan_pin(model, f, &page, pinned);
            start(f, planned, "azworkspace-busy-pages-pin", &mut cmds);
        }
        DeployAct::Rollout => {
            if let Some(DeploySheet::Rollout { page }) = sheet {
                let planned = plan_rollout(st, model, f, page);
                if start(f, planned, "azworkspace-busy-pages-rollout", &mut cmds) {
                    leave(st, f, page, &mut cmds);
                }
            }
        }
        DeployAct::RollBack => {
            if let Some(DeploySheet::RollBack { page }) = sheet {
                let planned = plan_roll_back(model, f, page);
                if start(f, planned, "azworkspace-busy-pages-rollout", &mut cmds) {
                    leave(st, f, page, &mut cmds);
                }
            }
        }
        DeployAct::Preview => {
            if let Some(DeploySheet::Preview { page }) = sheet {
                let planned = plan_preview(st, model, f, page);
                start(f, planned, "azworkspace-busy-pages-preview", &mut cmds);
            }
        }
        DeployAct::EndPreviews(page) => {
            let planned = plan_revoke(model, f, &page);
            start(f, planned, "azworkspace-busy-pages-rollout", &mut cmds);
        }
        DeployAct::Pause { page, on } => {
            let planned = plan_pause(model, f, &page, on);
            start(f, planned, "azworkspace-busy-pages-rollout", &mut cmds);
        }
        DeployAct::Remove(page) => {
            let planned = plan_remove(model, f, &page);
            if start(f, planned, "azworkspace-busy-pages-remove", &mut cmds) {
                cmds.push(Cmd::Close);
            }
        }
        DeployAct::Resend(page) => {
            let planned = plan_resend(model, f, &page);
            start(f, planned, "azworkspace-busy-pages-rollout", &mut cmds);
        }
        DeployAct::Look => match look_job(model, f.backends) {
            Some(job) => {
                st.looked_at = f.now;
                cmds.push(Cmd::Out(Out::Job { busy: "azworkspace-busy-pages-look", job }));
            }
            None => cmds.push(Cmd::Notice(Some(Words::new("azworkspace-pages-look-none")))),
        },
        DeployAct::CopyLink(index) => {
            if let Some(link) = st.shown.get(index) {
                cmds.push(Cmd::CopySecret(azworkspace_core::secret_stores::Zeroizing::new(link.url.to_string())));
            }
        }
    }
    cmds
}

// ---- the answers ----

/// The sentence for a call that is over: "done" is said with the proof that every machine did it.
fn end_words(answer: &Answer, delivery: &Delivery, name_of: &dyn Fn(&str) -> String) -> Option<Words> {
    match (delivery.stand(), answer.what) {
        (Stand::Everybody(proof), _) => done_words(answer, &proof),
        // these ask no machine, or have their own sentence for a network without one
        (Stand::NobodyAsked, What::Workflow) => Some(Words::new("azworkspace-pages-done-workflow").arg("file", answer.label.clone()?)),
        (Stand::NobodyAsked, What::Preview | What::Sync | What::Smaller | What::Look | What::Folder | What::NewPage) => None,
        (Stand::NobodyAsked, What::Deploy | What::Rollout | What::RollBack | What::Revoke | What::Pause(_) | What::Remove | What::Resend | What::Pin | What::Memory) | (Stand::Some { .. } | Stand::Nobody { .. }, _) => delivery.words(name_of),
    }
}

fn done_words(answer: &Answer, _proof: &Everybody<'_, ()>) -> Option<Words> {
    match answer.what {
        What::Deploy => Some(Words::new("azworkspace-pages-done-deploy")),
        What::Rollout => {
            let (label, percent) = (answer.label.clone()?, answer.percent?);
            Some(if percent >= 100 {
                Words::new("azworkspace-pages-done-live").arg("version", label)
            } else {
                Words::new("azworkspace-pages-done-rollout").arg("version", label).arg("percent", percent)
            })
        }
        What::RollBack => Some(Words::new("azworkspace-pages-done-rollback").arg("version", answer.label.clone()?)),
        What::Revoke => Some(Words::new("azworkspace-pages-done-revoke")),
        What::Pause(on) => Some(Words::new(if on { "azworkspace-pages-done-pause" } else { "azworkspace-pages-done-go-on" })),
        What::Remove => Some(Words::new("azworkspace-pages-done-remove").arg("host", answer.label.clone()?)),
        What::Resend => Some(Words::new("azworkspace-pages-done-resend")),
        What::Pin => Some(Words::new(if answer.pinned == Some(true) { "azworkspace-pages-done-pin" } else { "azworkspace-pages-done-unpin" })),
        What::Memory => Some(Words::new("azworkspace-pages-done-memory")),
        What::Workflow | What::Preview | What::Sync | What::Smaller | What::Look | What::Folder | What::NewPage => None,
    }
}

/// Which machines did not answer, from what a look found; the ones that did are not silent any more. A machine that is silent
/// for two minutes is told to the person once.
pub(crate) fn update_silence(st: &mut DeployUi, model: &Workspace, reads: &[NetworkRead], at: u64, cmds: &mut Vec<Cmd>) {
    for proxy in reads.iter().flat_map(|r| r.sites.iter()).flat_map(|s| s.proxies.iter()) {
        if proxy.reachable {
            st.silent.remove(&proxy.proxy);
            st.notified.remove(&proxy.proxy);
        } else {
            st.silent.entry(proxy.proxy.clone()).or_insert(at);
        }
    }
    let due: Vec<String> = st
        .silent
        .iter()
        .filter(|(proxy, since)| at.saturating_sub(**since) >= SILENT_SECS && !st.notified.contains(*proxy))
        .map(|(proxy, _)| proxy.clone())
        .collect();
    for proxy in due {
        st.notified.insert(proxy.clone());
        let name = model.proxy_label(&proxy);
        cmds.push(Cmd::Notify(Outgoing {
            about: About::Trouble,
            id: format!("azworkspace-silent-{proxy}"),
            title: Words::new("azworkspace-pages-silent-title"),
            body: Words::new("azworkspace-pages-silent-body").arg("name", name).arg("minutes", SILENT_SECS / 60),
        }));
    }
}

/// A deploy ended: the folder belongs to the page now, and a version that waits goes to its first visitors when that was asked.
fn after_deploy(st: &mut DeployUi, model: &Workspace, answer: &Answer, cmds: &mut Vec<Cmd>) {
    let after = std::mem::take(&mut st.after);
    let (Ok(_), Some(id)) = (&answer.result, &answer.page) else { return };
    if let Some(folder) = &answer.from {
        cmds.push(Cmd::Out(Out::From { page: id.clone(), folder: folder.clone() }));
    }
    match after {
        After::RollOut { page } if page == *id && model.page(id).is_some_and(|found| !found.staged_versions().is_empty()) => cmds.push(Cmd::Out(Out::RollOut { page })),
        After::RollOut { .. } | After::Nothing => {}
    }
}

/// Puts an answer into the screen: the words for the person, what the model notes, what the machines hold.
pub(crate) fn apply(st: &mut DeployUi, model: &mut Workspace, f: &Facts<'_>, mut answer: Answer) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    if let Some((folder, look)) = answer.for_page.take() {
        new_page_for(st, folder, look, answer.at, &mut cmds);
        return cmds;
    }
    if let Some(found) = &answer.folder {
        // the answer to a path that was changed meanwhile is nobody's
        if found.path() == Some(st.path()) {
            st.folder = found.clone();
            st.choose(Made::Unsaid);
        }
        return cmds;
    }
    if answer.what == What::Smaller {
        // nothing of the machines: neither a look nor a sentence when it worked
        match (&answer.result, &answer.smaller) {
            (Ok(_), Some((folder, on))) => st.advanced = Advanced::Open { folder: folder.clone(), was: on.clone(), on: on.clone() },
            (Ok(_), None) => {}
            (Err(words), _) => {
                if let Some(why) = &answer.why {
                    cmds.push(Cmd::Log(answer.at, Words::new("azworkspace-log-why").arg("why", why)));
                }
                cmds.push(Cmd::Notice(Some(words.clone())));
            }
        }
        return cmds;
    }
    // the workflow is a file of this computer: what is known of the machines is as old as before
    if answer.what == What::Workflow {
        // the folder has its azproxy.json now, also when only the workflow could not be written
        st.folder = FolderState::Unseen;
    } else {
        st.looked_at = answer.at;
        for (network, sent) in &answer.sent {
            model.note_sent(NetworkKind::Pages, network, *sent);
        }
    }
    match &answer.result {
        Err(words) => {
            cmds.extend(answer.notes.iter().map(|note| Cmd::Log(answer.at, Words::new("azworkspace-log-azproxy").arg("text", note))));
            if let Some(why) = &answer.why {
                cmds.push(Cmd::Log(answer.at, Words::new("azworkspace-log-why").arg("why", why)));
            }
            cmds.push(Cmd::Log(answer.at, words.clone()));
            cmds.push(Cmd::Notice(Some(words.clone())));
        }
        Ok(delivery) => {
            cmds.extend(delivery.notes.iter().map(|note| Cmd::Log(answer.at, Words::new("azworkspace-log-azproxy").arg("text", note))));
            let ended = end_words(&answer, delivery, &|proxy: &str| model.proxy_label(proxy));
            let missed = ended.clone().filter(|_| !delivery.complete() && answer.what != What::Workflow);
            // a folder that comes from another program next opens its form over the sentence
            cmds.extend(missed.iter().map(|words| Cmd::Log(answer.at, words.clone())));
            let learned = answer.learned.as_ref().and_then(|(network, learned)| model.learn(NetworkKind::Pages, network, learned, f.limits));
            // after a change that no machine knows, a machine that was taken out is shown again: no other computer put it in
            let waits = answer.learned.as_ref().and_then(|(network, _)| answer.sent.iter().find(|(name, _)| name == network)).and_then(|(_, sent)| sent.words());
            if let Some(words) = &learned {
                cmds.push(Cmd::Save);
                if waits.is_none() {
                    cmds.push(Cmd::Log(answer.at, words.clone()));
                }
            }
            if let Some(words) = waits.or(missed).or(learned).or(ended) {
                cmds.push(Cmd::Notice(Some(words)));
            }
        }
    }
    if let Some(page) = &answer.page {
        if let Some(plan) = &answer.rolled {
            let _noted = model.note_page_rollout(page, plan, f.today, f.limits);
        }
        if let Some(staged) = answer.mode {
            let _noted = model.note_page_mode(page, staged);
        }
    }
    if answer.result.is_ok() {
        if let (Some(page), Some(pinned)) = (&answer.page, answer.pinned) {
            let _noted = model.note_page_pin(page, pinned);
        }
        if let (Some(network), Some((memory_mb, headroom_mb))) = (&answer.network, answer.memory) {
            let _noted = model.note_network_memory(network, memory_mb, headroom_mb);
        }
    }
    // only when no server has it any more: the row is the way to try again
    let removed = match answer.removal.as_ref().map(Heard::stand) {
        Some(Stand::Everybody(gone)) => match model.remove_page(&PagesCtx { actor: f.actor, today: f.today, limits: f.limits }, &gone) {
            Ok(()) => true,
            Err(words) => {
                cmds.push(Cmd::Notice(Some(words)));
                false
            }
        },
        Some(Stand::NobodyAsked | Stand::Some { .. } | Stand::Nobody { .. }) | None => false,
    };
    if !answer.reads.is_empty() {
        let _unlisted = model.note_sites(&answer.reads, answer.at, f.today, f.limits);
        update_silence(st, model, &answer.reads, answer.at, &mut cmds);
    }
    if answer.what != What::Workflow {
        st.look_error = answer.look.clone().err();
    }
    if let (Some(page), false) = (&answer.page, answer.links.is_empty()) {
        st.shown = answer.links.clone();
        cmds.push(Cmd::Open(DeploySheet::Links { page: page.clone() }));
    }
    if answer.what == What::Deploy {
        after_deploy(st, model, &answer, &mut cmds);
    }
    if let (true, Some(host)) = (removed, answer.label.clone()) {
        cmds.push(Cmd::Out(Out::Gone { host }));
    }
    // a look that found nothing to note leaves the file alone
    if removed || !answer.reads.is_empty() || answer.rolled.is_some() || answer.mode.is_some() || answer.pinned.is_some() || answer.memory.is_some() {
        cmds.push(Cmd::Save);
    }
    cmds
}

#[cfg(test)]
#[path = "ws_deploy_test.rs"]
mod ws_deploy_test;
