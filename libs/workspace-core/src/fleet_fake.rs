//! The stand-in of [`FleetBackend`]: servers in memory. The tests and the sample run use it; it reaches nothing.

use std::sync::{Mutex, MutexGuard, PoisonError};

use azlin_update_flow::{
    check::Comparison,
    flow::{Door, End, Loses, Record, Report, Why},
    journal::Stage,
    part::{Have, Kind, Newer, Offer, Part, Way, Weight, Where},
};

use crate::{
    fleet::{FleetBackend, FleetError, ListSent, Newest, Node, NodeSeen, Reach, ServerSeen, SiteChoice, SiteParts, Standing, Step, TakeOver, Taken, TakenNetwork},
    networks::{Learned, Sent},
    words::Words,
};

/// The release of the stand-in.
pub static NEWEST: &str = "0.3.0";
/// The version its servers begin with.
pub static OLD: &str = "0.2.0";
/// When the first server list of the stand-in was signed.
const LIST_SIGNED: u64 = 1_797_000_000;

#[derive(Default)]
struct State {
    /// The proxies that run the newest release.
    updated: Vec<String>,
    /// The proxies that do not answer.
    silent: Vec<String>,
    /// The proxy whose sites stop answering with the new programs.
    breaks: Option<String>,
    no_release: bool,
    needs_newer: bool,
    /// Every proxy runs the newest release from the start.
    all_new: bool,
    /// The proxies that got the app runner; `vps2` begins without one.
    runners: Vec<String>,
    /// The release names no engine.
    no_engine: bool,
    /// The hosts that ran azproxy before this workspace knew them.
    runs: Vec<String>,
    /// The parts of the sites of this computer.
    sites: Vec<SiteParts>,
    /// The next update of a site does not end well.
    site_fails: Option<SiteFails>,
    calls: Vec<String>,
    serial: u64,
}

/// How the next update of a site of the stand-in ends, when not well.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SiteFails {
    /// By itself back to the version before.
    GoesBack,
    /// Going back could lose what was written: a person decides.
    Waits,
}

/// Servers in memory.
#[derive(Default)]
pub struct FakeFleet {
    state: Mutex<State>,
}

impl FakeFleet {
    #[must_use]
    pub fn new() -> FakeFleet {
        FakeFleet::default()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Servers that are all up to date.
    #[must_use]
    pub fn up_to_date() -> FakeFleet {
        let fleet = FakeFleet::default();
        fleet.state().all_new = true;
        fleet
    }

    /// This computer deployed a site with a framework, a plugin with a hole and a theme.
    #[must_use]
    pub fn with_site(self, host: &str) -> FakeFleet {
        let place = Where::Site(host.to_string());
        let newer = |version: &str, weight: Weight, news: &str| Offer::Newer(Newer { version: version.to_string(), weight, news: news.to_string(), bytes: Some(4_200_000), away_seconds: Some(2) });
        let part = |id: String, kind: Kind, name: &str, have: &str, offer: Offer| Part { id, kind, name: name.to_string(), place: place.clone(), have: Have::Version(have.to_string()), offer, way: Way::Flow, kept: None };
        let parts = vec![
            part(format!("framework@{host}"), Kind::Framework, "Shop system", "7.1.2", newer("7.2.0", Weight::Ordinary, "Faster start page")),
            part(format!("plugin:forms@{host}"), Kind::Plugin, "Good Forms", "5.9.2", newer("5.9.3", Weight::Security { holes: vec!["CVE-2026-1234".to_string()] }, "")),
            part(format!("theme:paper@{host}"), Kind::Theme, "Paper", "2.0", Offer::None),
        ];
        self.state().sites.push(SiteParts { host: host.to_string(), parts, open: None });
        self
    }

    /// The next update of a site ends so.
    #[must_use]
    pub fn with_site_failing(self, how: SiteFails) -> FakeFleet {
        self.state().site_fails = Some(how);
        self
    }

    /// The update fails on `proxy`.
    #[must_use]
    pub fn breaking(self, proxy: &str) -> FakeFleet {
        self.state().breaks = Some(proxy.to_string());
        self
    }

    /// The server at `host` runs azproxy already.
    #[must_use]
    pub fn running_on(self, host: &str) -> FakeFleet {
        self.state().runs.push(host.to_string());
        self
    }

    /// `proxy` does not answer.
    #[must_use]
    pub fn silent(self, proxy: &str) -> FakeFleet {
        self.state().silent.push(proxy.to_string());
        self
    }

    /// No release is published.
    #[must_use]
    pub fn without_release(self) -> FakeFleet {
        self.state().no_release = true;
        self
    }

    /// The release needs a newer AzWorkspace.
    #[must_use]
    pub fn needing_newer(self) -> FakeFleet {
        self.state().needs_newer = true;
        self
    }

    /// The release has no app runner for a server that has none.
    #[must_use]
    pub fn without_engine(self) -> FakeFleet {
        self.state().no_engine = true;
        self
    }

    /// The proxy runs the newest release.
    #[must_use]
    pub fn with_updated(self, proxy: &str) -> FakeFleet {
        self.state().updated.push(proxy.to_string());
        self
    }

    /// What was called, in order.
    #[must_use]
    pub fn calls(&self) -> Vec<String> {
        self.state().calls.clone()
    }
}

impl FleetBackend for FakeFleet {
    fn is_sample(&self) -> bool {
        true
    }

    fn newest(&self) -> Result<Newest, FleetError> {
        let (no_release, needs_newer) = {
            let state = self.state();
            (state.no_release, state.needs_newer)
        };
        if no_release {
            return Err(FleetError::NoRelease);
        }
        Ok(Newest { version: NEWEST.to_string(), serial: "3".to_string(), needs_newer, workspace: needs_newer.then(|| "9.0.0".to_string()) })
    }

    fn look(&self, proxies: &[String]) -> Vec<(String, Result<ServerSeen, FleetError>)> {
        let state = self.state();
        proxies
            .iter()
            .map(|name| {
                if state.silent.contains(name) {
                    return (name.clone(), Err(FleetError::Unreachable));
                }
                let new = state.all_new || state.updated.contains(name);
                let standing = match (state.no_release, new) {
                    (true, _) => Standing::Unknown,
                    (_, true) => Standing::Current,
                    _ => Standing::Outdated,
                };
                let version = if new { NEWEST } else { OLD };
                let node = |node| NodeSeen { node, version: version.to_string(), standing, active: true };
                let mut nodes = vec![node(Node::Azproxy)];
                if name != "vps2" || state.runners.contains(name) {
                    nodes.push(node(Node::Azrun));
                }
                (name.clone(), Ok(ServerSeen { nodes, kept: new.then(|| OLD.to_string()), lists: vec![("main".to_string(), LIST_SIGNED + state.serial)], sites: vec!["shop.example.net".to_string(), "wp.example.org".to_string()] }))
            })
            .collect()
    }

    fn update(&self, proxies: &[String], on: &mut dyn FnMut(&str, &Step)) -> Result<Vec<(String, Step)>, FleetError> {
        if self.newest()?.needs_newer {
            return Err(FleetError::NeedsNewer);
        }
        let mut state = self.state();
        state.calls.push(format!("update {}", proxies.join(" ")));
        let mut done: Vec<(String, Step)> = Vec::new();
        let mut changed = Vec::new();
        let mut failed = false;
        for name in proxies {
            let step = if failed {
                Step::Skipped
            } else if state.updated.contains(name) {
                Step::Current
            } else {
                on(name, &Step::Updating);
                if state.silent.contains(name) {
                    failed = true;
                    Step::Failed("it does not answer".to_string())
                } else if state.breaks.as_ref() == Some(name) {
                    failed = true;
                    Step::RolledBack(Words::new("azworkspace-fleet-why-site").arg("site", "wp.example.org"))
                } else {
                    changed.push(name.clone());
                    Step::Updated
                }
            };
            done.push((name.clone(), step));
        }
        if failed {
            for (name, step) in &mut done {
                if changed.contains(name) {
                    *step = Step::TakenBack;
                }
            }
        } else {
            state.updated.extend(changed);
        }
        for (name, step) in &done {
            on(name, step);
        }
        Ok(done)
    }

    fn roll_back(&self, proxies: &[String], on: &mut dyn FnMut(&str, &Step)) -> Result<Vec<(String, Step)>, FleetError> {
        let mut state = self.state();
        state.calls.push(format!("back {}", proxies.join(" ")));
        Ok(proxies
            .iter()
            .map(|name| {
                let had = state.updated.contains(name);
                state.updated.retain(|one| one != name);
                let step = if had { Step::TakenBack } else { Step::Failed("it keeps no older program".to_string()) };
                on(name, &step);
                (name.clone(), step)
            })
            .collect())
    }

    fn site_parts(&self) -> Result<Vec<SiteParts>, FleetError> {
        Ok(self.state().sites.clone())
    }

    fn update_site(&self, host: &str, parts: &[String], on: &mut dyn FnMut(Stage)) -> Result<Option<Report>, FleetError> {
        let mut state = self.state();
        state.calls.push(format!("site {host} {}", parts.join(" ")));
        let fails = state.site_fails.take();
        let Some(site) = state.sites.iter_mut().find(|site| site.host == host) else { return Ok(None) };
        let wanted: Vec<usize> = (0..site.parts.len()).filter(|at| parts.contains(&site.parts[*at].id) && site.parts[*at].newer().is_some()).collect();
        if wanted.is_empty() {
            return Ok(None);
        }
        for stage in [Stage::Known, Stage::Closing, Stage::Keeping, Stage::PuttingIn, Stage::PutIn] {
            on(stage);
        }
        let named = |new: bool, site: &SiteParts| {
            let text = |part: &Part| match (&part.have, part.newer()) {
                (_, Some(newer)) if new => format!("{} {}", part.name, newer.version),
                (Have::Version(version), _) => format!("{} {version}", part.name),
                (Have::NotInstalled | Have::NotKnown, _) => part.name.clone(),
            };
            wanted.iter().map(|at| text(&site.parts[*at])).collect::<Vec<_>>().join(", ")
        };
        let (from, to) = (named(false, site), named(true, site));
        let why = Why::Decided("/shop/ answers with status 500".to_string());
        let tests = Comparison { good: 5, ..Comparison::default() };
        let end = match fails {
            Some(SiteFails::GoesBack) => End::WentBack { why, tests },
            Some(SiteFails::Waits) => {
                site.open = Some((from.clone(), to.clone()));
                End::Undecided { why, copy: "copy".to_string(), loses: Loses::Said("what was written since".into()), door: Door::Open, to_type: "azproxy parts go-on".to_string() }
            }
            None => {
                for at in wanted {
                    let version = site.parts[at].newer().map(|newer| newer.version.clone());
                    site.parts[at].have = version.map_or(Have::NotKnown, Have::Version);
                    site.parts[at].offer = Offer::None;
                }
                site.parts[0].kept = Some(from.clone());
                End::Done { copy: "copy".to_string(), tests }
            }
        };
        Ok(Some(Report { part: format!("the site {host}"), from, to, end, record: Record::Kept, took: Vec::new() }))
    }

    fn choose_site(&self, host: &str, choice: SiteChoice, on: &mut dyn FnMut(Stage)) -> Result<Option<Report>, FleetError> {
        let mut state = self.state();
        let word = match choice {
            SiteChoice::Back => "back",
            SiteChoice::Stay => "stay",
        };
        state.calls.push(format!("site {word} {host}"));
        let Some(site) = state.sites.iter_mut().find(|site| site.host == host) else { return Ok(None) };
        let open = site.open.take();
        let kept = site.parts[0].kept.take();
        let Some((from, to)) = open.or_else(|| kept.map(|kept| ("the new version".to_string(), kept))) else { return Ok(None) };
        on(Stage::GoingBack);
        let tests = Comparison { good: 5, ..Comparison::default() };
        Ok(Some(Report { part: format!("the site {host}"), from, to, end: End::Done { copy: "copy".to_string(), tests }, record: Record::Kept, took: Vec::new() }))
    }

    fn add_runner(&self, proxy: &str) -> Result<(), FleetError> {
        let mut state = self.state();
        state.calls.push(format!("runner {proxy}"));
        if state.no_engine {
            return Err(FleetError::Refused(Words::new("azworkspace-fleet-runner-none")));
        }
        if state.silent.iter().any(|name| name == proxy) {
            return Err(FleetError::Unreachable);
        }
        state.runners.push(proxy.to_string());
        Ok(())
    }

    fn adopt(&self, server: &Reach) -> Result<TakeOver, FleetError> {
        self.state().calls.push(format!("adopt {}", server.login));
        let proxy = Taken { name: "vps1".to_string(), login: server.login.clone(), ssh_port: server.ssh_port, key: server.key.clone(), host_key: Some(server.host_key.clone()), version: format!("azproxy {OLD}") };
        Ok(TakeOver {
            proxies: vec![proxy],
            networks: vec![TakenNetwork { name: "mesh".to_string(), members: vec!["vps1".to_string(), "vps2".to_string()] }],
            others: vec![("vps2".to_string(), "203.0.113.11".to_string())],
            ..TakeOver::default()
        })
    }

    fn find(&self, server: &Reach) -> Result<TakeOver, FleetError> {
        let runs = self.state().runs.iter().any(|host| server.login.ends_with(&format!("@{host}")));
        if runs {
            self.state().calls.push(format!("find {}", server.login));
            let proxy = Taken { name: server.name.clone(), login: server.login.clone(), ssh_port: server.ssh_port, key: server.key.clone(), host_key: Some(server.host_key.clone()), version: format!("azproxy {OLD}") };
            // before its folder was imported nobody here has its keys: no list counts, and it takes orders from another computer
            return Ok(TakeOver { proxies: vec![proxy], other_owner: true, ..TakeOver::default() });
        }
        self.state().calls.push(format!("find {}", server.login));
        Ok(TakeOver::default())
    }

    fn forget(&self, proxy: Option<&str>, host: &str, port: u16) -> Result<Vec<String>, FleetError> {
        let mut state = self.state();
        state.calls.push(format!("forget {} {host}:{port}", proxy.unwrap_or("-")));
        Ok(Vec::new())
    }

    fn import(&self, folder: &str) -> Result<TakeOver, FleetError> {
        self.state().calls.push(format!("import {folder}"));
        let proxy = |name: &str, host: &str| Taken { name: name.to_string(), login: format!("root@{host}"), ssh_port: 22, key: "/home/me/.ssh/id_ed25519".to_string(), host_key: Some("SHA256:sample".to_string()), version: format!("azproxy {OLD}") };
        Ok(TakeOver {
            proxies: vec![proxy("vps1", "203.0.113.10"), proxy("vps2", "203.0.113.11")],
            networks: vec![TakenNetwork { name: "mesh".to_string(), members: vec!["vps1".to_string(), "vps2".to_string()] }],
            key_files: vec![format!("{folder}/owner.key"), format!("{folder}/control.key")],
            ..TakeOver::default()
        })
    }

    fn delete_key_files(&self, files: &[String]) -> Result<(), FleetError> {
        self.state().calls.push(format!("delete {}", files.len()));
        Ok(())
    }

    fn publish_list(&self, network: &str, _shown: &[String]) -> Result<ListSent, FleetError> {
        let mut state = self.state();
        state.calls.push(format!("list {network}"));
        state.serial += 1;
        Ok(ListSent { signed: LIST_SIGNED + state.serial, missed: Vec::new(), sent: Sent::Yes, learned: Learned::default() })
    }
}
