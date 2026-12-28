//! The stand-in machines of [`crate::pages_backend`]: a small world in memory for the tests and the sample run.
//!
//! [`FakePages`] keeps networks of machines and, on each machine, the sites it holds: the versions, which is live, the
//! mode, the rollout, the previews. It answers the calls the way `azproxy` does: a deploy puts a version on the machines
//! that are up and makes it live unless the site is staged; a rollout needs the version on the machine; a preview takes a
//! share of the eight a site may have; a machine that is **down** does not answer and one that **lags** answers with what it had
//! and takes no change, so that the screens show the line "web2 does not agree". Nothing is written anywhere and no network
//! is used. The link of a preview is a made-up address with `sample` in it, so that nobody takes it for a real one.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Mutex, MutexGuard, PoisonError},
};

use azlin_sdt::framework::Framework;

use azlin_mesh::{
    answer::{Answer, Net, Reason, Sent as NotSent},
    heard::Stand,
};

use crate::{
    admin_model::Workspace,
    networks::{Learned, MemberChange, NetworkKind, NetworkSync, NotYet, Sent, DEFAULT_MEMORY_MB, DEFAULT_SURGE_HEADROOM_MB},
    new_site::{DomainLook, MadePassword, MadeSite, OrderEnd, MakePlan, MakeSecrets, MakeStep, PasswordPlan, SiteBinding, SiteFiles},
    page_file::{PageFile, PushPlan, PushStep},
    pages::PageMode,
    pages_approve::ApprovePlan,
    pages_backend::{Delivery, PagesBackend, PagesError, PreviewLink, ProxySite, SiteReport, Synced},
    pages_net::{version_number, DeployPlan, DeploySource, FolderLook, FolderSetup, FolderSite, MemoryPlan, ModePlan, OutputFolder, PinPlan, PreviewPlan, RolloutPlan, SitePages, SitePlan, Smaller, WorkflowFile, WorkflowPlan},
    secret_stores::Zeroizing,
    stalwart_plan::Secret,
    words::Words,
};

/// The most previews one site of a machine holds (the number `azproxy` takes).
pub const MAX_PREVIEWS: usize = 8;

/// The password that the stand-in machines make.
pub const SAMPLE_PASSWORD: &str = "sample-Kestrel-Lagoon-9";

/// How a machine of the stand-in world answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    /// Takes every change.
    Up,
    /// Answers, but takes no change.
    Lagging,
    /// Does not answer.
    Down,
}

#[derive(Clone, Debug, Default)]
struct SiteState {
    live: Option<u64>,
    versions: BTreeSet<u64>,
    staged_mode: bool,
    rollout: Option<(u64, u8)>,
    previews: Vec<(u64, u64)>,
    bytes: u64,
    changed: u64,
    pinned: bool,
    paused: bool,
    memory_index_bytes: u64,
    memory_body_bytes: u64,
    app_cache_bytes: u64,
}

#[derive(Clone, Debug)]
struct Machine {
    health: Health,
    memory_mb: u64,
    surge_headroom_mb: u64,
    sites: BTreeMap<String, SiteState>,
}

impl Default for Machine {
    fn default() -> Machine {
        Machine {
            health: Health::Up,
            memory_mb: DEFAULT_MEMORY_MB,
            surge_headroom_mb: DEFAULT_SURGE_HEADROOM_MB,
            sites: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Default)]
struct World {
    now: u64,
    token: u32,
    networks: BTreeMap<String, Vec<String>>,
    /// The networks with a change that no machine knows of.
    waits: BTreeSet<String>,
    machines: BTreeMap<String, Machine>,
    fail: Option<PagesError>,
    calls: Vec<String>,
    /// The files on the disk that a test changed: the size and the version (which is also the time of the change).
    files: BTreeMap<String, (u64, u64)>,
    /// What the last deploy said of the files that are made smaller; `None`: nothing yet, so all of them.
    smaller: Option<Vec<Smaller>>,
}

/// The stand-in machines. The world is behind one lock inside the struct; nothing is global.
#[derive(Debug, Default)]
pub struct FakePages {
    world: Mutex<World>,
}

fn unknown_network() -> PagesError {
    PagesError::Refused(Words::new("azworkspace-networks-unknown"))
}

impl FakePages {
    /// An empty world at the time `now` (seconds since 1970).
    #[must_use]
    pub fn new(now: u64) -> FakePages {
        FakePages { world: Mutex::new(World { now, ..World::default() }) }
    }

    /// The file at `path` is now `version`.
    pub fn set_file(&self, path: &str, version: u64) {
        self.world().files.insert(path.to_string(), (1_000, version));
    }

    /// The stamp of a file nobody changed: what [`PagesBackend::read_file`] says of it.
    fn read_file_stamp(&self, path: &str) -> Option<(u64, u64)> {
        self.read_file(path).ok().map(|file| (file.bytes, file.modified))
    }

    fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Makes the world what the workspace says: the networks of Pages with their machines, and on each machine every page of
    /// the network with its versions, its live version, its mode, its rollout and its previews. All machines are up.
    #[must_use]
    pub fn mirror(self, ws: &Workspace) -> FakePages {
        {
            let mut world = self.world();
            world.networks.clear();
            world.machines.clear();
            for network in ws.networks_of_kind(NetworkKind::Pages) {
                let members: Vec<String> = network.members.iter().map(|m| ws.program_name(m, NetworkKind::Pages.program())).collect();
                for name in &members {
                    world.machines.entry(name.clone()).or_default();
                }
                for page in ws.pages_on_network(&network.id).into_iter().filter(|p| p.mode == PageMode::Proxy) {
                    let versions: BTreeSet<u64> = page.versions.iter().filter_map(|v| version_number(&v.label)).collect();
                    let state = SiteState {
                        live: page.live.as_deref().and_then(version_number),
                        bytes: 40_000 + 1_000 * u64::try_from(versions.len()).unwrap_or(0),
                        versions,
                        staged_mode: !page.follow_newest,
                        rollout: page.rollout.as_ref().and_then(|r| version_number(&r.version).map(|v| (v, r.percent))),
                        previews: page.previews.iter().filter_map(|p| version_number(&p.version).map(|v| (v, p.until))).collect(),
                        changed: world.now,
                        pinned: page.pin_in_memory,
                        paused: page.is_paused(),
                        memory_index_bytes: 4_096,
                        memory_body_bytes: if page.pin_in_memory { 40_000 } else { 0 },
                        app_cache_bytes: 0,
                    };
                    for name in &members {
                        if let Some(machine) = world.machines.get_mut(name) {
                            machine.sites.insert(page.address.clone(), state.clone());
                        }
                    }
                }
                world.networks.insert(network.name.clone(), members);
            }
        }
        self
    }

    /// Sets how a machine answers. A machine that is not there yet is made.
    pub fn set_health(&self, proxy: &str, health: Health) {
        self.world().machines.entry(proxy.to_string()).or_default().health = health;
    }

    /// Makes a machine lag behind: it answers, takes no change from now on, and has not got the rollout and the previews of the
    /// site that the others have.
    pub fn lag_behind(&self, proxy: &str, host: &str) {
        let mut world = self.world();
        let machine = world.machines.entry(proxy.to_string()).or_default();
        machine.health = Health::Lagging;
        if let Some(site) = machine.sites.get_mut(host) {
            site.rollout = None;
            site.previews.clear();
        }
    }

    /// Moves the clock of the world.
    pub fn set_now(&self, now: u64) {
        self.world().now = now;
    }

    /// Sets the simulated memory pool and surge headroom of a machine.
    pub fn set_machine_memory(&self, proxy: &str, memory_mb: u64, surge_headroom_mb: u64) {
        let mut world = self.world();
        let machine = world.machines.entry(proxy.to_string()).or_default();
        machine.memory_mb = memory_mb;
        machine.surge_headroom_mb = surge_headroom_mb;
    }

    /// Sets simulated per-site memory figures on a machine.
    pub fn set_site_memory(&self, proxy: &str, host: &str, index_bytes: u64, body_bytes: u64, app_cache_bytes: u64) {
        let mut world = self.world();
        if let Some(site) = world.machines.entry(proxy.to_string()).or_default().sites.get_mut(host) {
            site.memory_index_bytes = index_bytes;
            site.memory_body_bytes = body_bytes;
            site.app_cache_bytes = app_cache_bytes;
        }
    }

    /// The next call fails with this error.
    pub fn fail_next(&self, error: PagesError) {
        self.world().fail = Some(error);
    }

    /// The calls so far, one line each (the verb and the site, never a link).
    #[must_use]
    pub fn calls(&self) -> Vec<String> {
        self.world().calls.clone()
    }

    /// What a machine holds of a site, as the program would say it.
    #[must_use]
    pub fn site_on(&self, proxy: &str, host: &str) -> Option<ProxySite> {
        let world = self.world();
        let machine = world.machines.get(proxy)?;
        machine.sites.get(host).map(|s| proxy_site(proxy, machine.health, Some(s), world.now))
    }
}

/// What one machine says about one site.
fn proxy_site(proxy: &str, health: Health, site: Option<&SiteState>, now: u64) -> ProxySite {
    if health == Health::Down {
        return ProxySite { proxy: proxy.to_string(), ..ProxySite::default() };
    }
    let Some(site) = site else { return ProxySite { proxy: proxy.to_string(), reachable: true, ..ProxySite::default() } };
    ProxySite {
        proxy: proxy.to_string(),
        reachable: true,
        live: site.live,
        staged: site.versions.iter().copied().filter(|v| site.live.is_none_or(|live| *v > live)).collect(),
        older: site.versions.iter().copied().filter(|v| site.live.is_some_and(|live| *v < live)).collect(),
        rollout: site.rollout,
        previews: site.previews.iter().copied().filter(|(_, until)| *until > now).collect(),
        bytes: site.bytes,
        changed: site.changed,
        pinned: site.pinned,
        paused: site.paused,
        memory_index_bytes: site.memory_index_bytes,
        memory_body_bytes: site.memory_body_bytes,
        app_cache_bytes: site.app_cache_bytes,
        troubles: Vec::new(),
    }
}

impl World {
    fn start(&mut self, line: String) -> Result<(), PagesError> {
        self.calls.push(line);
        match self.fail.take() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    fn members(&self, network: &str) -> Result<Vec<String>, PagesError> {
        self.networks.get(network).cloned().ok_or_else(unknown_network)
    }

    /// Runs `apply` on every machine of the network that is up; the others miss it. A refusal of a machine is the answer to the
    /// call. No machine took it: unreachable.
    fn fan_out(&mut self, network: &str, mut apply: impl FnMut(&mut Machine, u64) -> Result<(), PagesError>) -> Result<Delivery, PagesError> {
        let members = self.members(network)?;
        let now = self.now;
        let mut answers: Vec<(String, Answer<()>)> = Vec::new();
        for name in members {
            let machine = self.machines.entry(name.clone()).or_default();
            if machine.health == Health::Up {
                apply(machine, now)?;
                answers.push((name, Answer::Done(())));
            } else {
                answers.push((name, Answer::NoAnswer { sent: NotSent::No, reason: Reason::new(Net::NoLink, "the machine is off") }));
            }
        }
        let delivery = Delivery::of(&answers);
        match delivery.stand() {
            Stand::Nobody { .. } => Err(PagesError::Unreachable),
            Stand::NobodyAsked | Stand::Everybody(_) | Stand::Some { .. } => Ok(delivery),
        }
    }
}

fn no_site(host: &str) -> PagesError {
    PagesError::Refused(Words::new("azworkspace-pages-backend-no-site").arg("host", host))
}

fn no_version(number: u64) -> PagesError {
    PagesError::Refused(Words::new("azworkspace-pages-backend-no-version").arg("version", number))
}

impl PagesBackend for FakePages {
    fn is_sample(&self) -> bool {
        true
    }

    fn read_file(&self, path: &str) -> Result<PageFile, PagesError> {
        let changed = self.world().files.get(path).copied();
        let version = match changed {
            Some((_, version)) => version,
            None if path.contains("gone") => return Err(PagesError::Refused(Words::new("azworkspace-file-missing").arg("path", path))),
            None => 7,
        };
        let app = path.contains("wordpress");
        Ok(PageFile {
            path: path.to_string(),
            name: if app { "WordPress".to_string() } else { "Company site".to_string() },
            hosts: vec![if app { "wp.example.org".to_string() } else { "www.example.org".to_string() }],
            version,
            publisher: "4b3b8ada7d365bab9353a7945e0497c5".repeat(2),
            // the size that `stamp` says of the same file
            bytes: changed.map_or(if app { 85_349_911 } else { 119_287 }, |(bytes, _)| bytes),
            modified: version,
            needs_runner: app,
            needs_database: app,
        })
    }

    fn stamp(&self, path: &str) -> Option<(u64, u64)> {
        if path.contains("gone") {
            return None;
        }
        let changed = self.world().files.get(path).copied();
        changed.or_else(|| self.read_file_stamp(path))
    }

    fn push_file(&self, plan: &PushPlan, on: &(dyn Fn(&str, PushStep) + Sync)) -> Result<Delivery, PagesError> {
        let version = self.read_file(&plan.path)?.version;
        let mut world = self.world();
        world.start(format!("push {} to {} on {}", plan.path, plan.host, plan.network))?;
        world.networks.entry(plan.network.clone()).or_insert_with(|| plan.proxies.clone());
        let host = plan.host.clone();
        for proxy in &plan.proxies {
            on(proxy, PushStep::Copying);
            on(proxy, PushStep::Checking);
        }
        world.fan_out(&plan.network, |machine, now| {
            let site = machine.sites.entry(host.clone()).or_default();
            site.versions.insert(version);
            site.live = Some(version);
            site.changed = now;
            Ok(())
        })
    }

    /// A site whose database has the word `old` in its address was there before; the domain of one whose address begins with `new.` is not there yet, and one with `bare.` has no certificate.
    fn make_site(&self, plan: &MakePlan, _secrets: &MakeSecrets, on: &(dyn Fn(MakeStep) + Sync)) -> Result<MadeSite, PagesError> {
        let from = match &plan.files {
            SiteFiles::Fetched => String::new(),
            SiteFiles::Folder(folder) => format!(" from {folder}"),
        };
        self.world().start(format!("make {} on {}{from}", plan.host, plan.network))?;
        for step in MakeStep::ALL {
            on(step);
        }
        let path = format!("/home/Azlin Sites/{}.sdt", plan.host);
        self.set_file(&path, 1);
        let file = PageFile { name: plan.title.clone(), hosts: vec![plan.host.clone()], ..self.read_file(&path)? };
        let push = PushPlan { path, host: plan.host.clone(), network: plan.network.clone(), proxies: plan.proxies.clone(), version: file.version, publisher: file.publisher.clone() };
        let delivery = self.push_file(&push, &|_, _| {})?;
        let was_there = plan.database.url.contains("old");
        Ok(MadeSite { file, delivery, end: if was_there { OrderEnd::WasThere } else { OrderEnd::Done }, password: Secret::new(SAMPLE_PASSWORD), domain: if plan.host.starts_with("new.") { DomainLook::NotFound } else if plan.host.starts_with("bare.") { DomainLook::NoCertificate } else { DomainLook::Here }, binding: SiteBinding::OfTheForm })
    }

    fn new_password(&self, plan: &PasswordPlan) -> Result<MadePassword, PagesError> {
        self.world().start(format!("password {} for {}", plan.host, plan.admin))?;
        Ok(MadePassword { end: OrderEnd::Done, password: Secret::new(SAMPLE_PASSWORD) })
    }

    fn sync_network(&self, sync: &NetworkSync, change: &MemberChange) -> Result<Synced, PagesError> {
        let mut world = self.world();
        world.start(format!("sync {} ({})", sync.name, sync.members.join(" ")))?;
        let before = world.networks.get(&sync.name).cloned().unwrap_or_default();
        let members = world.networks.entry(sync.name.clone()).or_insert_with(|| sync.members.clone());
        match change {
            MemberChange::Made => {}
            MemberChange::Joined(name) if members.contains(name) => {}
            MemberChange::Joined(name) => members.push(name.clone()),
            MemberChange::Left(name) => members.retain(|member| member != name),
        }
        let members = members.clone();
        for name in &members {
            world.machines.entry(name.clone()).or_default();
        }
        let mut all = members.clone();
        all.extend(before.into_iter().filter(|name| !members.contains(name)));
        if !all.is_empty() && all.iter().all(|name| world.machines.get(name).is_some_and(|machine| machine.health == Health::Down)) {
            // nobody knows of it, so a machine that was taken out is still in
            world.networks.insert(sync.name.clone(), all.clone());
            world.waits.insert(sync.name.clone());
            return Ok(Synced { delivery: Delivery::nobody().among(&members), learned: Learned::of(&sync.members, &all) });
        }
        world.waits.remove(&sync.name);
        let delivery = if members.is_empty() { Delivery::nobody() } else { world.fan_out(&sync.name, |_, _| Ok(()))? };
        Ok(Synced { delivery, learned: Learned::of(&sync.members, &members) })
    }

    fn sent(&self, name: &str) -> Result<Sent, PagesError> {
        Ok(if self.world().waits.contains(name) { Sent::NotYet(NotYet::Other) } else { Sent::Yes })
    }

    fn read_networks(&self) -> Result<Vec<NetworkSync>, PagesError> {
        let mut world = self.world();
        world.start("networks".to_string())?;
        Ok(world.networks.iter().map(|(name, members)| NetworkSync { name: name.clone(), kind: NetworkKind::Pages, members: members.clone() }).collect())
    }

    fn read_sites(&self, network: &str) -> Result<Vec<SiteReport>, PagesError> {
        let mut world = self.world();
        world.start(format!("sites {network}"))?;
        let members = world.members(network)?;
        if !members.is_empty() && members.iter().all(|m| world.machines.get(m).is_some_and(|machine| machine.health == Health::Down)) {
            return Err(PagesError::Unreachable);
        }
        let hosts: BTreeSet<String> = members.iter().filter_map(|m| world.machines.get(m)).flat_map(|machine| machine.sites.keys().cloned()).collect();
        let now = world.now;
        Ok(hosts
            .into_iter()
            .map(|host| {
                let proxies = members
                    .iter()
                    .map(|m| {
                        let machine = world.machines.get(m);
                        proxy_site(m, machine.map_or(Health::Up, |x| x.health), machine.and_then(|x| x.sites.get(&host)), now)
                    })
                    .collect();
                SiteReport { host, proxies }
            })
            .collect())
    }

    /// The words of the path say what lies there: `astro`, `two`, `php`, `other`, `gone`, and `new` for pages that are not made; every other folder has its `azproxy.json`: `source` is one with the
    /// sources beside it, `wordpress` one that is set up on the servers, `named` one with an address.
    fn look_folder(&self, folder: &str) -> Result<FolderLook, PagesError> {
        let site = |framework: Framework, name: &str, output: &str| FolderSite { framework, name: name.to_string(), output: OutputFolder::Named(output.to_string()), pages: if folder.contains("new") { SitePages::NotMade } else { SitePages::Made } };
        let has = |word: &str| folder.contains(word);
        if has("gone") {
            return Err(PagesError::Failed(format!("{folder}: not found")));
        }
        Ok(if has("astro") {
            FolderLook::Sites(vec![site(Framework::Astro, "Astro 5.1.0", "dist")])
        } else if has("two") {
            FolderLook::Sites(vec![site(Framework::Astro, "Astro 5.1.0 in blog", "blog/dist"), site(Framework::MkDocs, "MkDocs in docs", "docs/site")])
        } else if has("php") {
            FolderLook::Php("WordPress".to_string())
        } else if has("other") {
            FolderLook::NoneKnown
        } else {
            let setup = has("wordpress").then(|| FolderSetup { title: "Kestrel".to_string(), language: "de_DE_formal".to_string() });
            FolderLook::HasSiteFile { workflow: has("source").then_some(Framework::Astro), address: has("named").then(|| "www.kestrel.test".to_string()), setup }
        })
    }

    fn write_workflow(&self, plan: &WorkflowPlan) -> Result<WorkflowFile, PagesError> {
        Ok(WorkflowFile { path: format!("{}/.github/workflows/pages.yml", plan.folder), notes: vec!["_redirects line 2 (/shop) is not used".to_string()] })
    }

    fn smaller(&self, _folder: &str) -> Result<Vec<Smaller>, PagesError> {
        Ok(self.world().smaller.clone().unwrap_or_else(|| Smaller::ALL.to_vec()))
    }

    fn deploy(&self, plan: &DeployPlan, source: &DeploySource) -> Result<Delivery, PagesError> {
        let mut world = self.world();
        let from = match source {
            DeploySource::Folder(_) => "folder",
            DeploySource::Project { framework, .. } => framework.id(),
            DeploySource::Sdt(_) => "sdt",
        };
        world.start(format!("deploy {} v{} to {} ({from})", plan.site.host, plan.version, plan.site.network))?;
        if plan.smaller.is_some() {
            world.smaller.clone_from(&plan.smaller);
        }
        let (host, version) = (plan.site.host.clone(), plan.version);
        world.fan_out(&plan.site.network, |machine, now| {
            let site = machine.sites.entry(host.clone()).or_default();
            site.versions.insert(version);
            if !(plan.staged && site.staged_mode) || site.live.is_none() {
                site.live = Some(version);
                site.rollout = None;
            }
            site.bytes = 40_000 + 1_000 * version;
            site.changed = now;
            Ok(())
        })
    }

    fn approve(&self, plan: &ApprovePlan) -> Result<Delivery, PagesError> {
        let mut parts = Vec::with_capacity(plan.hosts.len());
        for host in &plan.hosts {
            let site = SitePlan { page: String::new(), network: plan.network.clone(), host: host.clone() };
            parts.push(self.deploy(&DeployPlan { site, version: plan.version, staged: false, smaller: None }, &DeploySource::Sdt(plan.file.clone()))?);
        }
        Ok(Delivery::merged(&parts))
    }

    fn set_mode(&self, plan: &ModePlan) -> Result<Delivery, PagesError> {
        let mut world = self.world();
        world.start(format!("mode {} {} on {}", plan.site.host, if plan.staged { "staged" } else { "auto" }, plan.site.network))?;
        let (host, staged) = (plan.site.host.clone(), plan.staged);
        world.fan_out(&plan.site.network, |machine, now| {
            let site = machine.sites.get_mut(&host).ok_or_else(|| no_site(&host))?;
            site.staged_mode = staged;
            site.changed = now;
            Ok(())
        })
    }

    fn rollout(&self, plan: &RolloutPlan) -> Result<Delivery, PagesError> {
        let mut world = self.world();
        world.start(format!("rollout {} v{} {}% on {}", plan.site.host, plan.new, plan.percent, plan.site.network))?;
        let (host, new, percent) = (plan.site.host.clone(), plan.new, plan.percent);
        world.fan_out(&plan.site.network, |machine, now| {
            let site = machine.sites.get_mut(&host).ok_or_else(|| no_site(&host))?;
            if !site.versions.contains(&new) {
                return Err(no_version(new));
            }
            if percent >= 100 {
                site.live = Some(new);
                site.rollout = None;
            } else {
                site.rollout = Some((new, percent));
            }
            site.changed = now;
            Ok(())
        })
    }

    fn preview(&self, plan: &PreviewPlan) -> Result<PreviewLink, PagesError> {
        let mut world = self.world();
        world.start(format!("preview {} v{} for {} minutes on {}", plan.site.host, plan.version, plan.minutes, plan.site.network))?;
        let (host, version) = (plan.site.host.clone(), plan.version);
        let until = world.now + u64::from(plan.minutes) * 60;
        let delivery = world.fan_out(&plan.site.network, |machine, now| {
            let site = machine.sites.get_mut(&host).ok_or_else(|| no_site(&host))?;
            if !site.versions.contains(&version) {
                return Err(no_version(version));
            }
            site.previews.retain(|(_, end)| *end > now);
            if site.previews.len() >= MAX_PREVIEWS {
                return Err(PagesError::Refused(Words::new("azworkspace-pages-backend-previews-full").arg("max", MAX_PREVIEWS)));
            }
            site.previews.push((version, until));
            Ok(())
        })?;
        world.token += 1;
        let url = format!("https://{host}/?azp-preview=sample-{:04}", world.token);
        Ok(PreviewLink { url: Zeroizing::new(url), until, delivery })
    }

    fn revoke_previews(&self, site: &SitePlan) -> Result<Delivery, PagesError> {
        let mut world = self.world();
        world.start(format!("revoke {} on {}", site.host, site.network))?;
        let host = site.host.clone();
        world.fan_out(&site.network, |machine, _| {
            if let Some(state) = machine.sites.get_mut(&host) {
                state.previews.clear();
            }
            Ok(())
        })
    }

    fn remove_site(&self, site: &SitePlan) -> Result<Delivery, PagesError> {
        let mut world = self.world();
        world.start(format!("remove {} on {}", site.host, site.network))?;
        let host = site.host.clone();
        world.fan_out(&site.network, |machine, _| {
            machine.sites.remove(&host);
            Ok(())
        })
    }

    fn pause_site(&self, site: &SitePlan, paused: bool) -> Result<Delivery, PagesError> {
        let mut world = self.world();
        world.start(format!("{} {} on {}", if paused { "pause" } else { "go on" }, site.host, site.network))?;
        let host = site.host.clone();
        world.fan_out(&site.network, |machine, _| {
            machine.sites.get_mut(&host).ok_or_else(|| no_site(&host))?.paused = paused;
            Ok(())
        })
    }

    fn set_pinned(&self, plan: &PinPlan) -> Result<Delivery, PagesError> {
        let mut world = self.world();
        world.start(format!("pin {} {} on {}", plan.site.host, if plan.pinned { "on" } else { "off" }, plan.site.network))?;
        let (host, pinned) = (plan.site.host.clone(), plan.pinned);
        world.fan_out(&plan.site.network, |machine, now| {
            let Some(target) = machine.sites.get(&host).cloned() else {
                return Err(no_site(&host));
            };
            if pinned {
                let budget = machine.memory_mb.saturating_sub(machine.surge_headroom_mb).saturating_mul(1024 * 1024);
                let other_pinned: u64 = machine
                    .sites
                    .iter()
                    .filter(|(name, s)| name.as_str() != host && s.pinned)
                    .map(|(_, s)| s.memory_index_bytes.saturating_add(if s.memory_body_bytes > 0 { s.memory_body_bytes } else { s.bytes }))
                    .sum();
                let required = target.memory_index_bytes.saturating_add(if target.memory_body_bytes > 0 { target.memory_body_bytes } else { target.bytes });
                if other_pinned.saturating_add(required) > budget {
                    return Err(PagesError::Refused(Words::new("azworkspace-pages-backend-pin-budget")));
                }
            }
            if let Some(site) = machine.sites.get_mut(&host) {
                site.pinned = pinned;
                if pinned && site.memory_body_bytes == 0 {
                    site.memory_body_bytes = site.bytes;
                }
                site.changed = now;
            }
            Ok(())
        })
    }

    fn set_memory(&self, plan: &MemoryPlan) -> Result<Delivery, PagesError> {
        let mut world = self.world();
        world.start(format!("memory {} {}MB headroom {}MB", plan.network, plan.memory_mb, plan.surge_headroom_mb))?;
        let (memory_mb, surge_headroom_mb) = (plan.memory_mb, plan.surge_headroom_mb);
        world.fan_out(&plan.network, |machine, _| {
            if surge_headroom_mb >= memory_mb {
                return Err(PagesError::Refused(Words::new("azworkspace-networks-headroom-too-large").arg("memory", memory_mb).arg("headroom", surge_headroom_mb)));
            }
            let budget = memory_mb.saturating_sub(surge_headroom_mb).saturating_mul(1024 * 1024);
            let pinned_used: u64 = machine
                .sites
                .values()
                .filter(|s| s.pinned)
                .map(|s| s.memory_index_bytes.saturating_add(if s.memory_body_bytes > 0 { s.memory_body_bytes } else { s.bytes }))
                .sum();
            if pinned_used > budget {
                return Err(PagesError::Refused(Words::new("azworkspace-pages-backend-pin-budget")));
            }
            machine.memory_mb = memory_mb;
            machine.surge_headroom_mb = surge_headroom_mb;
            Ok(())
        })
    }
}

/// The delivery that these answers of the stand-in machines make.
#[must_use]
pub fn answered(done: &[&str], missed: &[&str], unsure: &[&str]) -> Delivery {
    let why = || Reason::new(Net::NoLink, "no answer");
    let rows = |names: &[&str], answer: Answer<()>| names.iter().map(|name| (name.to_string(), answer.clone())).collect::<Vec<_>>();
    let maybe = Answer::NoAnswer { sent: NotSent::Maybe, reason: why() };
    Delivery::of(&[rows(done, Answer::Done(())), rows(missed, Answer::Refused(why())), rows(unsure, maybe)].concat())
}

#[cfg(test)]
#[path = "pages_backend_fake_test.rs"]
mod pages_backend_fake_test;
