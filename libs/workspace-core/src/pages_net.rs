//! What a Proxy page does on its networks: staged versions, rollouts, previews, and what the machines report.
//!
//! A Proxy page names the networks that serve it ([`crate::networks`]); its machines are theirs. A new version of a
//! page may wait as **staged** (it is on the machines, nobody sees it) until a **rollout** gives it to a share of the
//! visitors: 5, 10, 25, 50, 75 or 100 percent, the others keep the live version. At 100 percent the version is the live
//! one. A **preview** lets one browser see a version before that. Rolling back gives every visitor the version before the
//! live one, or the live one again while a rollout runs.
//!
//! This module holds what the company decided and what the machines said. Nothing here reaches a machine: a
//! command that has to change something on the machines is split in two. A `plan_...` checks who acts and the
//! request and says what to ask of the machines, one plan for each network that serves the page ([`RolloutPlan`],
//! [`PreviewPlan`], [`ModePlan`], [`DeployPlan`], [`SitePlan`]); the caller asks them through a
//! [`crate::pages_backend::PagesBackend`], and a `note_...` puts what came of it into the page. Each plan also says in one line
//! what a terminal types for the same thing (`command`). The link of a preview is never kept: the model holds the version and
//! the end of each preview, nothing that opens a page. No network and no clock: the caller passes the day, or the seconds.
//!
//! A rollout leaves a history (the version, the share, the day), the oldest first: what a later watcher of a release
//! reads. The versions are numbers the machines know (`7`); the page's label is `v7` ([`version_label`]).

use azlin_sdt::framework::Framework;
use serde::{Deserialize, Serialize};

use crate::{
    admin_model::{Id, Workspace},
    checks::Level,
    cli_line::Line,
    limits::Limits,
    networks::NetworkKind,
    pages::{Page, PageMode, PageVersion, PagesCtx},
    words::{Outcome, Words},
};

/// The shares a rollout offers, in the order the screens show them.
pub const ROLLOUT_STEPS: [u8; 6] = [5, 10, 25, 50, 75, 100];

/// The shortest and the longest time a preview lasts, in minutes: one minute to seven days.
pub const PREVIEW_MINUTES: (u32, u32) = (1, 7 * 24 * 60);

/// The label of a version number: 7 is `v7`.
#[must_use]
pub fn version_label(number: u64) -> String {
    format!("v{number}")
}

/// The number of a version label: `v7` is 7.
#[must_use]
pub fn version_number(label: &str) -> Option<u64> {
    label.strip_prefix('v')?.parse().ok()
}

/// The share of the visitors that gets a staged version, while the others keep the live one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rollout {
    /// The label of the version that gets the share.
    pub version: String,
    /// 1 to 99 while it runs.
    pub percent: u8,
    /// The day it was given.
    pub since: u32,
}

/// One step of the history of a page's rollouts. A share of 0 says that the rollout of that version was taken back.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RolloutEvent {
    pub day: u32,
    pub version: String,
    pub percent: u8,
}

/// A preview in force: the version and when it ends (seconds since 1970). Never the link.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preview {
    pub version: String,
    pub until: u64,
}

/// What one machine said about a page at the last look.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyReport {
    /// The machine: the name its proxy has in the networks ([`crate::networks::MemberRow::proxy`]).
    pub proxy: String,
    /// The machine answered.
    pub reachable: bool,
    /// The version it serves to everybody (or to the rest, while a rollout runs).
    pub live: Option<String>,
    /// The versions it keeps and does not serve.
    pub staged: Vec<String>,
    /// The rollout it runs: the label and the share.
    pub rollout: Option<(String, u8)>,
    /// How many previews it holds.
    pub previews: u32,
    /// When it said this (seconds since 1970).
    pub at: u64,
    /// Whether this host is pinned in memory on the proxy.
    #[serde(default)]
    pub pinned: bool,
    /// Whether the proxy has the site paused.
    #[serde(default)]
    pub paused: bool,
    /// Resident index bytes reported by the proxy.
    #[serde(default)]
    pub memory_index_bytes: u64,
    /// Resident static body bytes reported by the proxy.
    #[serde(default)]
    pub memory_body_bytes: u64,
    /// Resident dynamic app cache bytes reported by the proxy.
    #[serde(default)]
    pub app_cache_bytes: u64,
    /// What does not work at the page on this machine.
    #[serde(default)]
    pub troubles: Vec<PageTrouble>,
}

/// One thing that does not work at a page on one machine. `note` is what the machine says about it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PageTrouble {
    /// The app does not answer: visitors get an error.
    App { note: String },
    /// The app has no way to its database.
    Database { note: String },
    /// The sign-in has no valid settings: the page is closed for everybody.
    SignIn { note: String },
    /// The server functions do not run.
    Functions { note: String },
    /// A job of the app (a backup, a clean-up) did not end well.
    Job { name: String, note: String },
    /// Something else, a damaged file or a certificate.
    Site { note: String },
}

impl PageTrouble {
    #[must_use]
    pub fn words(&self) -> Words {
        match self {
            PageTrouble::App { note } => Words::new("azworkspace-pages-trouble-app").arg("note", note),
            PageTrouble::Database { note } => Words::new("azworkspace-pages-trouble-database").arg("note", note),
            PageTrouble::SignIn { note } => Words::new("azworkspace-pages-trouble-sign-in").arg("note", note),
            PageTrouble::Functions { note } => Words::new("azworkspace-pages-trouble-functions").arg("note", note),
            PageTrouble::Job { name, note } => Words::new("azworkspace-pages-trouble-job").arg("name", name).arg("note", note),
            PageTrouble::Site { note } => Words::new("azworkspace-pages-trouble-site").arg("note", note),
        }
    }

    /// Whether visitors see it.
    #[must_use]
    pub const fn level(&self) -> Level {
        match self {
            PageTrouble::App { .. } | PageTrouble::Database { .. } | PageTrouble::SignIn { .. } => Level::Fail,
            PageTrouble::Functions { .. } | PageTrouble::Job { .. } | PageTrouble::Site { .. } => Level::Warn,
        }
    }
}

/// What a machine says about a page, as one value to compare: the live version, the staged ones (sorted), the rollout, pinned flag.
type State<'a> = (Option<&'a str>, Vec<&'a str>, Option<(&'a str, u8)>, bool, bool);

impl ProxyReport {
    /// How bad it stands on this machine.
    #[must_use]
    pub fn level(&self) -> Level {
        if self.reachable {
            self.troubles.iter().map(PageTrouble::level).max().unwrap_or(Level::Ok)
        } else {
            Level::Fail
        }
    }

    fn state(&self) -> State<'_> {
        let mut staged: Vec<&str> = self.staged.iter().map(String::as_str).collect();
        staged.sort_unstable();
        // a rollout that is through is the live version: a server that was given the page later never had one
        let through = |label: &str, percent: u8| percent >= 100 && self.live.as_deref() == Some(label);
        let rollout = self.rollout.as_ref().map(|(label, percent)| (label.as_str(), *percent)).filter(|(label, percent)| !through(label, *percent));
        (self.live.as_deref(), staged, rollout, self.pinned, self.paused)
    }
}

/// Whether the machines of a page say the same.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Agreement {
    /// No machine said anything yet, or the page has none.
    Unknown,
    /// Every machine says the same.
    All { count: usize },
    /// `odd` (proxy names) do not say what most of the machines say, or did not answer.
    Differs { agree: usize, total: usize, odd: Vec<String> },
}

impl Agreement {
    /// The sentence and how bad it is. `name_of` gives the name to show for a machine by its proxy name.
    #[must_use]
    pub fn words(&self, name_of: &dyn Fn(&str) -> String) -> (Words, Level) {
        match self {
            Agreement::Unknown => (Words::new("azworkspace-pages-agree-unknown"), Level::Ok),
            Agreement::All { count } => (Words::new("azworkspace-pages-agree-all").arg("count", count), Level::Ok),
            Agreement::Differs { agree, total, odd } => {
                let names: Vec<String> = odd.iter().map(|proxy| name_of(proxy)).collect();
                (Words::new("azworkspace-pages-agree-differs").arg("agree", agree).arg("total", total).arg("vms", names.join(", ")), Level::Warn)
            }
        }
    }
}

impl Page {
    /// The versions that wait: every one after the live one (all of them while none is live).
    #[must_use]
    pub fn staged_versions(&self) -> Vec<&PageVersion> {
        let after = self.live.as_ref().and_then(|live| self.versions.iter().position(|v| v.label == *live)).map_or(0, |at| at + 1);
        self.versions.iter().skip(after).collect()
    }

    /// The version before the live one.
    #[must_use]
    pub fn older_than_live(&self) -> Option<&PageVersion> {
        let at = self.live.as_ref().and_then(|live| self.versions.iter().position(|v| v.label == *live))?;
        at.checked_sub(1).and_then(|before| self.versions.get(before))
    }

    /// The previews that are still in force at `now` (seconds since 1970).
    #[must_use]
    pub fn live_previews(&self, now: u64) -> Vec<&Preview> {
        self.previews.iter().filter(|p| p.until > now).collect()
    }
}

/// Where a request to the machines goes: one network and the site, as the programs name them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SitePlan {
    pub page: Id,
    /// The name of the network.
    pub network: String,
    /// The address of the page: the host of the site.
    pub host: String,
}

impl SitePlan {
    /// `azproxy site remove HOST --network NAME --yes`: the machines stop serving the site.
    #[must_use]
    pub fn remove_command(&self) -> String {
        self.remove_line().finish()
    }

    /// The arguments of [`SitePlan::remove_command`].
    #[must_use]
    pub fn remove_args(&self) -> Vec<String> {
        self.remove_line().args()
    }

    /// The arguments of `azproxy site pause HOST --network NAME`, or of `site go-on`.
    #[must_use]
    pub fn pause_args(&self, paused: bool) -> Vec<String> {
        Line::new("azproxy").word("site").word(if paused { "pause" } else { "go-on" }).arg(&self.host).flag("--network", &self.network).args()
    }

    fn remove_line(&self) -> Line {
        Line::new("azproxy").word("site").word("remove").arg(&self.host).flag("--network", &self.network).word("--yes")
    }

    /// `azproxy preview --site HOST --revoke --network NAME`: the previews of the site end.
    #[must_use]
    pub fn revoke_command(&self) -> String {
        self.revoke_line().finish()
    }

    /// The arguments of [`SitePlan::revoke_command`].
    #[must_use]
    pub fn revoke_args(&self) -> Vec<String> {
        self.revoke_line().args()
    }

    fn revoke_line(&self) -> Line {
        Line::new("azproxy").word("preview").flag("--site", &self.host).word("--revoke").flag("--network", &self.network)
    }

    /// `azproxy site list --network NAME`: what the machines hold.
    #[must_use]
    pub fn list_command(&self) -> String {
        Line::new("azproxy").word("site").word("list").flag("--network", &self.network).finish()
    }

    /// `site list --network NAME --json`: what the machines hold, in the shape a program reads.
    #[must_use]
    pub fn list_json_args(network: &str) -> Vec<String> {
        Line::new("azproxy").word("site").word("list").flag("--network", network).word("--json").args()
    }

    /// The same for every server that this computer has a login for, of whatever network.
    #[must_use]
    pub fn list_all_json_args() -> Vec<String> {
        Line::new("azproxy").word("site").word("list").word("--json").args()
    }
}

/// Where `azproxy package` puts what it makes of a PHP site, below the folder of the site.
pub const PHP_BUILD: &str = ".azproxy/build";

/// Where the files of a new version come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeploySource {
    /// A folder of the computer: it is packed.
    Folder(String),
    /// The folder of a project whose pages a framework makes, with the folder of the finished pages in it.
    Project { folder: String, framework: Framework, output: OutputFolder },
    /// The folder of a PHP site without an `azproxy.json`: azproxy looks through it, writes what it serves into [`PHP_BUILD`] below it, and that
    /// folder is deployed. The files of the site stay as they are.
    Php(String),
    /// A `.sdt` file that is there already.
    Sdt(String),
}

impl DeploySource {
    /// The path, for the words.
    #[must_use]
    pub fn path(&self) -> &str {
        match self {
            DeploySource::Folder(path) | DeploySource::Project { folder: path, .. } | DeploySource::Php(path) | DeploySource::Sdt(path) => path,
        }
    }
}

/// What the folder of a site holds.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum FolderLook {
    /// An `azproxy.json`: it says what is served. `workflow`: the framework of a project that can get a workflow as it is. `address`: the one it
    /// names, none while it is the example of its template. `setup`: an app that is set up once, on the servers.
    HasSiteFile { workflow: Option<Framework>, address: Option<String>, setup: Option<FolderSetup> },
    /// A PHP site without one; its name.
    Php(String),
    /// The sites that are known, one or several.
    Sites(Vec<FolderSite>),
    /// None that is known.
    NoneKnown,
}

/// What the folder of a WordPress says of the site that is made of it. Empty: it does not say.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FolderSetup {
    pub title: String,
    /// The word of WordPress for it (`de_DE_formal`).
    pub language: String,
}

/// A site in a folder: what makes its pages and where they lie.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderSite {
    pub framework: Framework,
    /// The name with the version, as far as the project says one: `Astro 5.1.0`.
    pub name: String,
    pub output: OutputFolder,
    pub pages: SitePages,
}

/// Whether the tool of a project has made its pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SitePages {
    Made,
    NotMade,
}

/// A project whose build is to be written down for azci: the workflow, and the `azproxy.json` when it has none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowPlan {
    pub folder: String,
    pub host: String,
    /// `None` for a project with an `azproxy.json`: azproxy reads the framework from its files.
    pub framework: Option<Framework>,
    pub output: OutputFolder,
}

/// The workflow that was written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowFile {
    pub path: String,
    /// What azproxy said beside it, a line each: a rule of `_redirects` or `_headers` that has no equal, for example.
    pub notes: Vec<String>,
}

/// Where the finished pages of a project lie, from its own folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutputFolder {
    Named(String),
    /// Nobody said it: only the person knows it, or azproxy takes the usual one.
    NotSaid,
}

impl OutputFolder {
    /// What stands in a field: an empty one says nothing.
    #[must_use]
    pub fn typed(text: &str) -> OutputFolder {
        match text.trim() {
            "" => OutputFolder::NotSaid,
            folder => OutputFolder::Named(folder.to_string()),
        }
    }

    /// The text for a field.
    #[must_use]
    pub fn text(&self) -> &str {
        match self {
            OutputFolder::Named(folder) => folder,
            OutputFolder::NotSaid => "",
        }
    }
}

/// A part of what the packager makes smaller, as `azproxy deploy --optimize` names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Smaller {
    Pictures,
    Texts,
    Copies,
}

impl Smaller {
    pub const ALL: [Smaller; 3] = [Smaller::Pictures, Smaller::Texts, Smaller::Copies];

    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Smaller::Pictures => "pictures",
            Smaller::Texts => "texts",
            Smaller::Copies => "copies",
        }
    }

    /// The value of the flag: `all`, `none`, or the words with commas between them.
    #[must_use]
    pub fn list(on: &[Smaller]) -> String {
        match on.len() {
            0 => "none".to_string(),
            len if len == Smaller::ALL.len() => "all".to_string(),
            _ => on.iter().map(|part| part.word()).collect::<Vec<_>>().join(","),
        }
    }
}

/// A deploy the machines are to take. azproxy gives a new version to everybody unless a share is said, whatever the mode of the site is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeployPlan {
    pub site: SitePlan,
    /// The number the page expects next. azproxy counts by itself when it packs a folder: a build that reached no server used its number up, and
    /// the next try gets another one. A `.sdt` brings its own.
    pub version: u64,
    /// The new version waits on the machines until a rollout gives it to the visitors: the page holds new versions back,
    /// or a rollout is running. The first version of a page never waits: there is none that the visitors could keep.
    pub staged: bool,
    /// What is made smaller from now on, written into the folder's `azproxy.json`. `None`: what the file says.
    pub smaller: Option<Vec<Smaller>>,
}

impl DeployPlan {
    /// The lines that do the same in a terminal: [`DeployPlan::command`], and before it `azproxy package FOLDER --site HOST` for a PHP site.
    #[must_use]
    pub fn commands(&self, source: &DeploySource) -> Vec<String> {
        self.pack_line(source).map(|line| line.finish()).into_iter().chain([self.command(source)]).collect()
    }

    /// The arguments of the command that a PHP site needs before it is deployed; `None` for everything else.
    #[must_use]
    pub fn pack_args(&self, source: &DeploySource) -> Option<Vec<String>> {
        self.pack_line(source).map(|line| line.args())
    }

    fn pack_line(&self, source: &DeploySource) -> Option<Line> {
        match source {
            DeploySource::Php(folder) => Some(Line::new("azproxy").word("package").arg(folder).flag("--site", &self.site.host)),
            DeploySource::Folder(_) | DeploySource::Project { .. } | DeploySource::Sdt(_) => None,
        }
    }

    /// `azproxy deploy FOLDER ...` for a folder, `azproxy deploy FILE ...` for a `.sdt`.
    #[must_use]
    pub fn command(&self, source: &DeploySource) -> String {
        self.line(source).finish()
    }

    /// The arguments of [`DeployPlan::command`].
    #[must_use]
    pub fn args(&self, source: &DeploySource) -> Vec<String> {
        self.line(source).args()
    }

    fn line(&self, source: &DeploySource) -> Line {
        let from = match source {
            DeploySource::Php(folder) => format!("{folder}/{PHP_BUILD}"),
            DeploySource::Folder(path) | DeploySource::Project { folder: path, .. } | DeploySource::Sdt(path) => path.clone(),
        };
        let line = Line::new("azproxy").word("deploy").arg(&from).flag("--network", &self.site.network).flag("--site", &self.site.host);
        let line = if self.staged { line.flag("--percent", "0") } else { line };
        match source {
            DeploySource::Folder(_) => match &self.smaller {
                Some(on) => line.flag("--optimize", &Smaller::list(on)),
                None => line,
            },
            DeploySource::Project { framework, output, .. } => {
                let line = line.flag("--framework", framework.id());
                match output {
                    OutputFolder::Named(output) => line.flag("--output", output),
                    OutputFolder::NotSaid => line,
                }
            }
            DeploySource::Php(_) | DeploySource::Sdt(_) => line,
        }
    }
}

/// The mode of the site on the machines: a new version waits (`staged`) or goes live at once (`auto`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModePlan {
    pub site: SitePlan,
    pub staged: bool,
}

impl ModePlan {
    /// `azproxy site mode HOST staged|auto --network NAME`.
    #[must_use]
    pub fn command(&self) -> String {
        self.line().finish()
    }

    /// The arguments of [`ModePlan::command`].
    #[must_use]
    pub fn args(&self) -> Vec<String> {
        self.line().args()
    }

    fn line(&self) -> Line {
        Line::new("azproxy").word("site").word("mode").arg(&self.site.host).word(if self.staged { "staged" } else { "auto" }).flag("--network", &self.site.network)
    }
}

/// A rollout the machines are to carry out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RolloutPlan {
    pub site: SitePlan,
    /// The label of the version that gets the share.
    pub label: String,
    /// Its number.
    pub new: u64,
    /// The version the rest of the visitors keep (none at 100 percent).
    pub old: Option<u64>,
    pub percent: u8,
}

impl RolloutPlan {
    /// `azproxy deploy --percent PERCENT --site HOST --version N [--old N] --network NAME`.
    #[must_use]
    pub fn command(&self) -> String {
        self.line().finish()
    }

    /// The arguments of [`RolloutPlan::command`].
    #[must_use]
    pub fn args(&self) -> Vec<String> {
        self.line().args()
    }

    fn line(&self) -> Line {
        let mut line = Line::new("azproxy").word("deploy").flag("--percent", &self.percent.to_string()).flag("--site", &self.site.host).number("--version", self.new);
        if let Some(old) = self.old {
            line = line.number("--old", old);
        }
        line.flag("--network", &self.site.network)
    }
}

/// A preview the machines are to make.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewPlan {
    pub site: SitePlan,
    pub label: String,
    pub version: u64,
    pub minutes: u32,
}

impl PreviewPlan {
    /// `azproxy preview --site HOST --version N --minutes M --network NAME`. The program prints the link; the line holds none.
    #[must_use]
    pub fn command(&self) -> String {
        self.line().finish()
    }

    /// The arguments of [`PreviewPlan::command`].
    #[must_use]
    pub fn args(&self) -> Vec<String> {
        self.line().args()
    }

    fn line(&self) -> Line {
        Line::new("azproxy").word("preview").flag("--site", &self.site.host).number("--version", self.version).number("--minutes", self.minutes).flag("--network", &self.site.network)
    }
}

/// Pinning or unpinning a site in memory across a network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinPlan {
    pub site: SitePlan,
    pub pinned: bool,
}

impl PinPlan {
    /// `azproxy site pin HOST on|off --network NAME`.
    #[must_use]
    pub fn command(&self) -> String {
        self.line().finish()
    }

    /// The arguments of [`PinPlan::command`].
    #[must_use]
    pub fn args(&self) -> Vec<String> {
        self.line().args()
    }

    fn line(&self) -> Line {
        Line::new("azproxy").word("site").word("pin").arg(&self.site.host).word(if self.pinned { "on" } else { "off" }).flag("--network", &self.site.network)
    }
}

/// Updating `memory-mb` and `surge-headroom-mb` across a Pages network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryPlan {
    pub network_id: Id,
    pub network: String,
    pub memory_mb: u64,
    pub surge_headroom_mb: u64,
}

impl MemoryPlan {
    /// `azproxy set memory-mb=M surge-headroom-mb=H --network NAME`.
    #[must_use]
    pub fn command(&self) -> String {
        self.line().finish()
    }

    /// The arguments of [`MemoryPlan::command`].
    #[must_use]
    pub fn args(&self) -> Vec<String> {
        self.line().args()
    }

    fn line(&self) -> Line {
        let mem = format!("memory-mb={}", self.memory_mb);
        let headroom = format!("surge-headroom-mb={}", self.surge_headroom_mb);
        Line::new("azproxy").word("set").arg(&mem).arg(&headroom).flag("--network", &self.network)
    }
}

/// The number of the version `label` of the page; it must be in the list.
fn known_version(page: &Page, label: &str) -> Outcome<u64> {
    page.versions
        .iter()
        .any(|v| v.label == label)
        .then(|| version_number(label))
        .flatten()
        .ok_or_else(|| Words::new("azworkspace-pages-version-unknown").arg("version", label))
}

impl Workspace {
    // ---- the page's networks ----

    /// Serves a Proxy page from a network of Pages VMs, or stops. Its machines are then the servers of its networks.
    ///
    /// # Errors
    ///
    /// The actor may not; the page is not there; it is a Link page (`azworkspace-pages-network-needs-proxy`); the network is
    /// not there or is no network of Pages VMs (`azworkspace-networks-unknown`); the page has the most networks it may
    /// (`azworkspace-pages-limit-networks`).
    pub fn set_page_network(&mut self, c: &PagesCtx<'_>, id: &str, network: &str, on: bool) -> Outcome<()> {
        self.may_change_pages(c)?;
        let page = self.pages.get(id).ok_or_else(|| Words::new("azworkspace-pages-unknown"))?;
        if page.mode != PageMode::Proxy {
            return Err(Words::new("azworkspace-pages-network-needs-proxy"));
        }
        let there = page.networks.iter().any(|n| n == network);
        if on == there {
            return Ok(());
        }
        if on {
            if !self.network(network).is_some_and(|n| n.kind == NetworkKind::Pages) {
                return Err(Words::new("azworkspace-networks-unknown"));
            }
            if page.networks.len() >= c.limits.page_networks {
                return Err(Words::new("azworkspace-pages-limit-networks").arg("max", c.limits.page_networks));
            }
        }
        let page = self.the_page(id)?;
        if on {
            page.networks.push(network.to_string());
        } else {
            page.networks.retain(|n| n != network);
            if page.networks.is_empty() {
                // the machines of a page were its networks': with none left there are none
                page.vms.clear();
                page.reports.clear();
            }
        }
        self.resync_pages();
        self.pages.rev += 1;
        Ok(())
    }

    /// Where a request about the page goes, one place for each network with a machine in it.
    fn sites_of(&self, page: &Page) -> Outcome<Vec<SitePlan>> {
        if page.mode != PageMode::Proxy {
            return Err(Words::new("azworkspace-pages-rollout-needs-proxy"));
        }
        if page.address.is_empty() {
            return Err(Words::new("azworkspace-pages-address-empty"));
        }
        let sites: Vec<SitePlan> = self
            .networks_of_page(page)
            .into_iter()
            .filter(|n| !n.members.is_empty())
            .map(|n| SitePlan { page: page.id.clone(), network: n.name.clone(), host: page.address.clone() })
            .collect();
        if sites.is_empty() {
            return Err(Words::new("azworkspace-pages-rollout-needs-network"));
        }
        Ok(sites)
    }

    fn page_of(&self, c: &PagesCtx<'_>, id: &str) -> Outcome<&Page> {
        self.may_change_pages(c)?;
        self.pages.get(id).ok_or_else(|| Words::new("azworkspace-pages-unknown"))
    }

    // ---- what is asked of the machines ----

    /// Where a request about the page goes.
    ///
    /// # Errors
    ///
    /// The actor may not; the page is not there; it is a Link page (`-rollout-needs-proxy`), has no address (`-address-empty`) or
    /// no network with a machine (`-rollout-needs-network`).
    pub fn plan_page_sites(&self, c: &PagesCtx<'_>, id: &str) -> Outcome<Vec<SitePlan>> {
        self.sites_of(self.page_of(c, id)?)
    }

    /// The site on one network of the page, to take it away from the machines of that network.
    ///
    /// # Errors
    ///
    /// The actor may not; the page is not there or has no address; the network is not there (`azworkspace-networks-unknown`).
    pub fn plan_page_unserve(&self, c: &PagesCtx<'_>, id: &str, network: &str) -> Outcome<SitePlan> {
        let page = self.page_of(c, id)?;
        let name = self.network(network).map(|n| n.name.clone()).ok_or_else(|| Words::new("azworkspace-networks-unknown"))?;
        if page.address.is_empty() {
            return Err(Words::new("azworkspace-pages-address-empty"));
        }
        Ok(SitePlan { page: page.id.clone(), network: name, host: page.address.clone() })
    }

    /// A deploy of a new version of the page: the number it will get, and whether it waits.
    ///
    /// # Errors
    ///
    /// As [`Workspace::plan_page_sites`].
    pub fn plan_page_deploy(&self, c: &PagesCtx<'_>, id: &str) -> Outcome<Vec<DeployPlan>> {
        let page = self.page_of(c, id)?;
        let staged = page.live.is_some() && (!page.follow_newest || page.rollout.is_some());
        Ok(self.sites_of(page)?.into_iter().map(|site| DeployPlan { site, version: u64::from(page.next_version), staged, smaller: None }).collect())
    }

    /// New versions wait on the machines (`true`), or go live at once (`false`).
    ///
    /// # Errors
    ///
    /// As [`Workspace::plan_page_sites`].
    pub fn plan_page_mode(&self, c: &PagesCtx<'_>, id: &str, staged: bool) -> Outcome<Vec<ModePlan>> {
        let page = self.page_of(c, id)?;
        Ok(self.sites_of(page)?.into_iter().map(|site| ModePlan { site, staged }).collect())
    }

    /// A rollout of the version `label` to `percent` of the visitors (1 to 100). Below 100 the rest keep the live version, so
    /// one must be live; at 100 the version becomes the live one.
    ///
    /// # Errors
    ///
    /// As [`Workspace::plan_page_sites`]; the share is none of 1 to 100 (`-rollout-percent`); the version is not there
    /// (`-version-unknown`); below 100 percent no version is live (`-rollout-no-live`) or the version is the live one
    /// (`-rollout-same`).
    pub fn plan_page_rollout(&self, c: &PagesCtx<'_>, id: &str, label: &str, percent: u8) -> Outcome<Vec<RolloutPlan>> {
        let page = self.page_of(c, id)?;
        let sites = self.sites_of(page)?;
        if percent == 0 || percent > 100 {
            return Err(Words::new("azworkspace-pages-rollout-percent"));
        }
        let new = known_version(page, label)?;
        let old = if percent == 100 {
            None
        } else {
            let live = page.live.as_deref().ok_or_else(|| Words::new("azworkspace-pages-rollout-no-live"))?;
            if live == label {
                return Err(Words::new("azworkspace-pages-rollout-same"));
            }
            Some(version_number(live).ok_or_else(|| Words::new("azworkspace-pages-rollout-no-live"))?)
        };
        Ok(sites.into_iter().map(|site| RolloutPlan { site, label: label.to_string(), new, old, percent }).collect())
    }

    /// A rollback: every visitor gets the live version while a rollout runs, else the version before the live one.
    ///
    /// # Errors
    ///
    /// As [`Workspace::plan_page_sites`]; there is nothing to go back to (`-no-older`).
    pub fn plan_page_rollback(&self, c: &PagesCtx<'_>, id: &str) -> Outcome<Vec<RolloutPlan>> {
        let page = self.page_of(c, id)?;
        let sites = self.sites_of(page)?;
        let target = if page.rollout.is_some() { page.live.as_deref() } else { page.older_than_live().map(|v| v.label.as_str()) };
        let label = target.ok_or_else(|| Words::new("azworkspace-pages-no-older"))?;
        let new = version_number(label).ok_or_else(|| Words::new("azworkspace-pages-no-older"))?;
        Ok(sites.into_iter().map(|site| RolloutPlan { site, label: label.to_string(), new, old: None, percent: 100 }).collect())
    }

    /// A preview of the version `label` for `minutes`.
    ///
    /// # Errors
    ///
    /// As [`Workspace::plan_page_sites`]; the version is not there; the time is none of one minute to seven days
    /// (`-preview-minutes`).
    pub fn plan_page_preview(&self, c: &PagesCtx<'_>, id: &str, label: &str, minutes: u32) -> Outcome<Vec<PreviewPlan>> {
        let page = self.page_of(c, id)?;
        let sites = self.sites_of(page)?;
        if !(PREVIEW_MINUTES.0..=PREVIEW_MINUTES.1).contains(&minutes) {
            return Err(Words::new("azworkspace-pages-preview-minutes").arg("least", PREVIEW_MINUTES.0).arg("most", PREVIEW_MINUTES.1));
        }
        let version = known_version(page, label)?;
        Ok(sites.into_iter().map(|site| PreviewPlan { site, label: label.to_string(), version, minutes }).collect())
    }

    /// Pins or unpins a Proxy page in memory on each network serving it.
    ///
    /// # Errors
    ///
    /// As [`Workspace::plan_page_sites`].
    pub fn plan_page_pin(&self, c: &PagesCtx<'_>, id: &str, pinned: bool) -> Outcome<Vec<PinPlan>> {
        let page = self.page_of(c, id)?;
        Ok(self.sites_of(page)?.into_iter().map(|site| PinPlan { site, pinned }).collect())
    }

    /// Updates `memory-mb` and `surge-headroom-mb` on a Pages network.
    ///
    /// # Errors
    ///
    /// The actor may not; the network is unknown or not a Pages network; bounds or headroom validation fails.
    pub fn plan_network_memory(&self, c: &PagesCtx<'_>, network_id: &str, memory_mb: u64, surge_headroom_mb: u64) -> Outcome<MemoryPlan> {
        self.may_change_networks(c)?;
        let net = self.network(network_id).filter(|n| n.kind == NetworkKind::Pages).ok_or_else(|| Words::new("azworkspace-networks-unknown"))?;
        crate::networks::validate_network_memory(memory_mb, surge_headroom_mb)?;
        Ok(MemoryPlan { network_id: net.id.clone(), network: net.name.clone(), memory_mb, surge_headroom_mb })
    }

    // ---- what the machines said ----

    /// The machines took the mode: the page holds new versions back (`staged`) or follows the newest.
    ///
    /// # Errors
    ///
    /// The page is not there (`azworkspace-pages-unknown`).
    pub fn note_page_mode(&mut self, id: &str, staged: bool) -> Outcome<()> {
        let page = self.the_page(id)?;
        if page.follow_newest == staged {
            page.follow_newest = !staged;
            self.pages.rev += 1;
        }
        Ok(())
    }

    /// The machines took a pin change: the page records it.
    ///
    /// # Errors
    ///
    /// The page is not there (`azworkspace-pages-unknown`).
    pub fn note_page_pin(&mut self, id: &str, pinned: bool) -> Outcome<()> {
        self.note_page_pinned(id, pinned)
    }

    /// The machines of a network took updated memory settings: the network records them.
    ///
    /// # Errors
    ///
    /// The network is not there (`azworkspace-networks-unknown`).
    pub fn note_network_memory(&mut self, network_id: &str, memory_mb: u64, surge_headroom_mb: u64) -> Outcome<()> {
        let net = self.networks.list.iter_mut().find(|n| n.id == network_id).ok_or_else(|| Words::new("azworkspace-networks-unknown"))?;
        if net.memory_mb != Some(memory_mb) || net.surge_headroom_mb != Some(surge_headroom_mb) {
            net.memory_mb = Some(memory_mb);
            net.surge_headroom_mb = Some(surge_headroom_mb);
            self.networks.rev += 1;
        }
        Ok(())
    }

    /// The machines took the rollout: the page says so. The plans of one action are all of one version and one share: one of
    /// them is enough. At 100 percent the version is the live one (an older one is a rollback: the page stops following the
    /// newest); below, the share is kept. A rollout of another version that ran is taken back, and the history says so.
    ///
    /// # Errors
    ///
    /// The page is not there (`azworkspace-pages-unknown`); the version is not (`-version-unknown`).
    pub fn note_page_rollout(&mut self, id: &str, plan: &RolloutPlan, day: u32, limits: &Limits) -> Outcome<()> {
        let page = self.the_page(id)?;
        if !page.versions.iter().any(|v| v.label == plan.label) {
            return Err(Words::new("azworkspace-pages-version-unknown").arg("version", &plan.label));
        }
        if let Some(before) = page.rollout.take().filter(|r| r.version != plan.label) {
            page.history.push(RolloutEvent { day, version: before.version, percent: 0 });
        }
        if plan.percent >= 100 {
            page.follow_newest = page.versions.last().is_some_and(|v| v.label == plan.label);
            page.live = Some(plan.label.clone());
        } else {
            page.rollout = Some(Rollout { version: plan.label.clone(), percent: plan.percent, since: day });
        }
        page.history.push(RolloutEvent { day, version: plan.label.clone(), percent: plan.percent });
        let surplus = page.history.len().saturating_sub(limits.rollout_history);
        page.history.drain(..surplus);
        self.pages.rev += 1;
        Ok(())
    }

    /// The previews the machines hold now, replacing what the page knew. Never a link.
    ///
    /// # Errors
    ///
    /// The page is not there (`azworkspace-pages-unknown`).
    pub fn note_page_previews(&mut self, id: &str, previews: Vec<Preview>, limits: &Limits) -> Outcome<()> {
        let page = self.the_page(id)?;
        let mut kept: Vec<Preview> = previews.into_iter().filter(|p| page.versions.iter().any(|v| v.label == p.version)).collect();
        kept.truncate(limits.page_previews);
        page.previews = kept;
        Ok(())
    }

    /// What each machine of the page said at the last look. A report of a machine the page does not have is left out.
    ///
    /// # Errors
    ///
    /// The page is not there (`azworkspace-pages-unknown`).
    pub fn note_page_reports(&mut self, id: &str, reports: Vec<ProxyReport>, limits: &Limits) -> Outcome<()> {
        let proxies = self.pages.get(id).map(|p| self.page_proxy_names(p)).ok_or_else(|| Words::new("azworkspace-pages-unknown"))?;
        let page = self.the_page(id)?;
        let mut kept: Vec<ProxyReport> = reports.into_iter().filter(|r| proxies.contains(&r.proxy)).collect();
        kept.truncate(limits.network_vms.saturating_mul(limits.page_networks));
        page.reports = kept;
        Ok(())
    }

    /// Whether the machines of the page say the same: the most common state is the one that counts, and a machine that said
    /// something else, did not answer or said nothing is odd. With a tie the machine that comes first decides.
    #[must_use]
    pub fn page_agreement(&self, page: &Page) -> Agreement {
        let proxies = self.page_proxy_names(page);
        if proxies.is_empty() || page.reports.is_empty() {
            return Agreement::Unknown;
        }
        let said: Vec<(&String, Option<State<'_>>)> =
            proxies.iter().map(|proxy| (proxy, page.reports.iter().find(|r| r.proxy == *proxy && r.reachable).map(ProxyReport::state))).collect();
        let mut kinds: Vec<(&State<'_>, usize)> = Vec::new();
        for (_, state) in &said {
            let Some(state) = state else { continue };
            match kinds.iter_mut().find(|(kind, _)| *kind == state) {
                Some((_, count)) => *count += 1,
                None => kinds.push((state, 1)),
            }
        }
        let mut common: Option<&State<'_>> = None;
        let mut most = 0;
        for (kind, count) in &kinds {
            if *count > most {
                most = *count;
                common = Some(*kind);
            }
        }
        let odd: Vec<String> = said.iter().filter(|(_, state)| state.as_ref().map_or(true, |state| Some(state) != common)).map(|(proxy, _)| (*proxy).to_string()).collect();
        if odd.is_empty() {
            Agreement::All { count: proxies.len() }
        } else {
            Agreement::Differs { agree: proxies.len() - odd.len(), total: proxies.len(), odd }
        }
    }
}

#[cfg(test)]
#[path = "pages_net_test.rs"]
pub(crate) mod pages_net_test;
