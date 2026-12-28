//! The real seam of the updates of the servers: `azproxy::fleet`, `azproxy::upgrade` and `azproxy::home_import` in this
//! process, on azproxy's own home and with the keyring of its keys. The release is the signed manifest that the install
//! scripts read. Every call blocks: only a job makes it.

use std::{path::PathBuf, sync::Arc, time::Duration};

use azproxy::{
    Failure, app_install,
    fleet::{self, Address, Owner, Seen, Standing as Stands},
    home::Home,
    folders, home_import, parts_command,
    server_program::{newest, Part, Release, ServerSource, DEFAULT_SOURCE, RELEASE_KEY, SOURCE_VARIABLE},
    upgrade::{self, Fleet, Step as Went, Why, CANARY_WAIT},
};
use azlin_update_flow::{flow::Report, journal::Stage};
use azproxy::{cli::{Env, OwnSsh}, site_parts::Choice};
use azul_crypto::rng::OsRng;
use azul_storage::keyring::KeyringStore;
use azworkspace_core::{
    fleet::{FleetBackend, FleetError, ListSent, Newest, Node, NodeSeen, Reach, ServerSeen, SiteChoice, SiteParts, Standing, Step, TakeOver, Taken, TakenNetwork},
    networks::Learned,
    ssh::{pinned_fingerprints, SshTransport},
    words::Words,
};

use crate::{ws_connect_real::AzproxyConnect, ws_keyssh::KeySsh};

/// The most proxies that are asked in one look (a network has at most 15).
const LOOK_MOST: usize = 64;

/// The servers of azproxy's home.
pub(crate) struct AzproxyFleet {
    home: Option<PathBuf>,
    owner_keyring: Arc<dyn KeyringStore>,
    ssh: Arc<dyn SshTransport>,
    /// The keyring of the ssh keys that the app keeps, for work that holds them; none in a test, whose `ssh` needs no key.
    keyring: Option<Arc<dyn KeyringStore>>,
    /// Where the release comes from, and its key; none: the source and the key of this build.
    source: Option<(String, String)>,
    /// How long the first server runs before the others follow.
    wait: Duration,
}

/// The words of a failure of azproxy.
fn error_of(failure: &Failure) -> FleetError {
    let words = |key: &str| FleetError::Refused(Words::new(key));
    match failure.code.as_str() {
        azproxy::outcome::SSH_UNREACHABLE | azproxy::outcome::SSH_LOST => FleetError::Unreachable,
        "nobody-says" => FleetError::NobodyAnswers,
        "source-unreachable" => FleetError::NoRelease,
        "no-release-key" => FleetError::NoKey,
        "needs-newer" => FleetError::NeedsNewer,
        "no-server-build" => words("azworkspace-fleet-runner-none"),
        "user-service" => words("azworkspace-fleet-runner-user"),
        "old-proxy" => words("azworkspace-fleet-runner-old"),
        "unknown-proxy" => words("azworkspace-fleet-step-unknown"),
        "host-key-changed" | "host-key-mismatch" => words("azworkspace-program-host-key-changed"),
        "host-key-unconfirmed" => words("azworkspace-fleet-host-key"),
        "ssh-denied" => words("azworkspace-fleet-denied"),
        "owner-key-twice" | "control-key-twice" => words("azworkspace-fleet-other-key"),
        "no-home" => words("azworkspace-fleet-no-home"),
        "name-taken" => words("azworkspace-fleet-name-taken"),
        "other-address" => words("azworkspace-fleet-other-address"),
        "keyring-denied" | "keyring-closed" | "keyring-unavailable" => words("azworkspace-connect-no-keychain"),
        _ => FleetError::Failed(failure.message.chars().take(300).collect()),
    }
}

fn why_words(why: &Why) -> Words {
    match why {
        Why::Service(name) => Words::new("azworkspace-fleet-why-service").arg("service", name),
        Why::Site(name) => Words::new("azworkspace-fleet-why-site").arg("site", name),
        Why::Shorter { site, .. } => Words::new("azworkspace-fleet-why-shorter").arg("site", site),
        Why::Other(_) => Words::new("azworkspace-fleet-why-other"),
    }
}

/// A reason for the activity list: what azproxy says, at a length that a line can have.
fn short(why: &str) -> String {
    why.chars().take(300).collect()
}

/// A step of azproxy as the window shows it.
fn step_of(step: &Went) -> Step {
    match step {
        Went::Updating => Step::Updating,
        Went::Watching(..) => Step::Watching,
        Went::Updated => Step::Updated,
        Went::Current => Step::Current,
        Went::RolledBack(why) => Step::RolledBack(why_words(why)),
        Went::TakenBack => Step::TakenBack,
        Went::Failed(why) => Step::Failed(short(why)),
        Went::Broken(why) => Step::Broken(why_words(why)),
        Went::Unknown(why) => Step::Unknown(short(why)),
        Went::NoProgram => Step::NoProgram,
        Went::Skipped => Step::Skipped,
    }
}

/// The most sites that are listed of one server.
const MAX_SITES: usize = 500;

/// What a server said, against the release (none: it could not be read).
fn seen_of(seen: &Seen, release: Option<&Release>) -> ServerSeen {
    let plain = |text: &str, bin: &str| text.strip_prefix(bin).unwrap_or(text).trim().chars().take(60).collect::<String>();
    let standing = |part: Part| match release.map(|release| if part == Part::Runner { seen.runner_standing(release) } else { seen.standing(part, release) }) {
        // a server that is ahead of the release has nothing to update
        Some(Stands::Current | Stands::Newer) => Standing::Current,
        Some(Stands::Outdated) => Standing::Outdated,
        _ => Standing::Unknown,
    };
    let mut nodes = Vec::new();
    for (node, part, running) in [(Node::Azproxy, Some(Part::Proxy), &seen.azproxy), (Node::Azrun, Some(Part::Runner), &seen.azrun), (Node::Azci, None, &seen.azci)] {
        if let Some(running) = running {
            nodes.push(NodeSeen { node, version: plain(&running.version, node.bin()), standing: part.map_or(Standing::Unknown, standing), active: running.active });
        }
    }
    let kept = [&seen.azproxy, &seen.azrun].into_iter().flatten().find_map(|running| running.kept.as_deref()).map(|text| plain(text, "azproxy"));
    ServerSeen { nodes, kept, lists: seen.lists.clone(), sites: seen.sites.iter().take(MAX_SITES).cloned().collect() }
}

impl AzproxyFleet {
    /// azproxy's home as its command line finds it, its keyring, and the way to the servers. Reads the environment only.
    pub(crate) fn of_this_computer(owner_keyring: Arc<dyn KeyringStore>, keyring: Arc<dyn KeyringStore>, ssh: Arc<dyn SshTransport>) -> AzproxyFleet {
        AzproxyFleet { home: AzproxyConnect::of_this_computer().home().map(|home| home.dir().to_path_buf()), owner_keyring, ssh, keyring: Some(keyring), source: None, wait: CANARY_WAIT }
    }

    /// A home, a source and its release key of a test; the first server is watched for no time.
    #[cfg(test)]
    pub(crate) fn at(home: PathBuf, owner_keyring: Arc<dyn KeyringStore>, ssh: Arc<dyn SshTransport>, source: (String, String)) -> AzproxyFleet {
        AzproxyFleet { home: Some(home), owner_keyring, ssh, keyring: None, source: Some(source), wait: Duration::ZERO }
    }

    fn keychain(&self) -> azproxy::keychain::Keychain {
        azproxy::keychain::Keychain::in_keyring(self.owner_keyring.clone())
    }

    /// The way to the servers of `proxies` for one update or rollback: the keys that the app keeps are read now and held until the work
    /// is over. Somebody may sign out in the middle of it, and the way back of a server that was changed must stay open.
    fn held(&self, home: &Home, proxies: &[String]) -> Result<Arc<dyn SshTransport>, FleetError> {
        let Some(keyring) = &self.keyring else { return Ok(self.ssh.clone()) };
        let keys: Vec<PathBuf> = proxies.iter().filter_map(|name| home.record(name).ok()).map(|record| record.key).collect();
        KeySsh::new(Some(keyring.clone())).holding(&keys).map(|ssh| Arc::new(ssh) as Arc<dyn SshTransport>).map_err(FleetError::Refused)
    }

    fn home(&self) -> Result<Home, FleetError> {
        let dir = self.home.clone().ok_or_else(|| FleetError::Failed("azproxy has no home folder".to_string()))?;
        Ok(Home::new(dir).with_keychain(self.keychain()).with_program(&format!("AzWorkspace {}", env!("CARGO_PKG_VERSION"))))
    }

    /// The commands of azproxy for the sites of this computer, with `ssh` as their way to the servers.
    fn env(&self, ssh: Arc<dyn SshTransport>) -> Env {
        Env { home: self.home.clone(), keychain: self.keychain(), now: azproxy::clock::now(), ssh: Some(OwnSsh(ssh)), ..Env::default() }
    }

    /// The same with the keys of the servers of the site `host` held until its update is over ([`AzproxyFleet::held`]).
    fn env_of_site(&self, host: &str) -> Result<Env, FleetError> {
        let home = self.home()?;
        let binding = folders::read(&home, host).map_err(|failure| error_of(&failure))?.ok_or_else(|| FleetError::Refused(Words::new("azworkspace-site-parts-elsewhere").arg("site", host)))?;
        let members = home.network(&binding.network).map_err(|failure| error_of(&failure))?.members;
        Ok(self.env(self.held(&home, &members)?))
    }

    fn source(&self, home: &Home) -> ServerSource {
        let (base, release) = match &self.source {
            Some((base, key)) => (base.clone(), Some(key.clone())),
            None => (std::env::var(SOURCE_VARIABLE).ok().filter(|base| !base.is_empty()).unwrap_or_else(|| DEFAULT_SOURCE.to_string()), RELEASE_KEY.map(str::to_string)),
        };
        ServerSource { base, cache: home.programs_dir(), release, now: azproxy::clock::now() }
    }

    /// The proxies of the servers that were taken over, for the window.
    fn taken(&self, home: &Home, record: &azproxy::home::ProxyRecord) -> Taken {
        let host = record.login.split_once('@').map_or("", |(_, host)| host);
        Taken {
            name: record.name.clone(),
            login: record.login.clone(),
            ssh_port: record.ssh_port,
            key: record.key.display().to_string(),
            host_key: pinned_fingerprints(&home.known_hosts(), host, record.ssh_port).into_iter().next(),
            version: record.version.replace('_', " "),
        }
    }
}

impl FleetBackend for AzproxyFleet {
    fn is_sample(&self) -> bool {
        false
    }

    fn newest(&self) -> Result<Newest, FleetError> {
        let release = newest(&self.source(&self.home()?)).map_err(|failure| error_of(&failure))?;
        Ok(Newest { needs_newer: release.needs_newer(), serial: release.serial.to_string(), version: release.version, workspace: release.workspace })
    }

    fn look(&self, proxies: &[String]) -> Vec<(String, Result<ServerSeen, FleetError>)> {
        let home = match self.home() {
            Ok(home) => home,
            Err(error) => return proxies.iter().map(|name| (name.clone(), Err(error.clone()))).collect(),
        };
        let release = newest(&self.source(&home)).ok();
        std::thread::scope(|scope| {
            let asked: Vec<_> = proxies.iter().take(LOOK_MOST).map(|name| (name, scope.spawn(|| fleet::look(self.ssh.as_ref(), &home, name)))).collect();
            asked
                .into_iter()
                .map(|(name, answer)| {
                    let answer = match answer.join() {
                        Ok(Ok(seen)) => Ok(seen_of(&seen, release.as_ref())),
                        Ok(Err(failure)) => Err(error_of(&failure)),
                        Err(_) => Err(FleetError::Unreachable),
                    };
                    (name.clone(), answer)
                })
                .collect()
        })
    }

    fn update(&self, proxies: &[String], on: &mut dyn FnMut(&str, &Step)) -> Result<Vec<(String, Step)>, FleetError> {
        let home = self.home()?;
        let source = self.source(&home);
        let release = newest(&source).map_err(|failure| error_of(&failure))?;
        if release.needs_newer() {
            return Err(FleetError::NeedsNewer);
        }
        let ssh = self.held(&home, proxies)?;
        let mut hands = Fleet { ssh: ssh.as_ref(), home: &home, source: &source, release: &release, wait: self.wait };
        let done = upgrade::rollout(&mut hands, proxies, &mut |name, step| on(name, &step_of(step)));
        Ok(done.servers.iter().map(|(name, step)| (name.clone(), step_of(step))).collect())
    }

    fn roll_back(&self, proxies: &[String], on: &mut dyn FnMut(&str, &Step)) -> Result<Vec<(String, Step)>, FleetError> {
        let home = self.home()?;
        let ssh = self.held(&home, proxies)?;
        Ok(proxies
            .iter()
            .map(|name| {
                on(name, &Step::Updating);
                let step = match upgrade::roll_back_now(ssh.as_ref(), &home, name) {
                    Ok(upgrade::Outcome::Done(..)) => Step::TakenBack,
                    // the programs of before did not run, and what ran until now runs again
                    Ok(upgrade::Outcome::RolledBack { why, .. }) => Step::Failed(why.text()),
                    Ok(upgrade::Outcome::Broken { why }) => Step::Broken(why_words(&why)),
                    Ok(upgrade::Outcome::Unknown { why }) => Step::Unknown(short(&why)),
                    Ok(upgrade::Outcome::Unchanged | upgrade::Outcome::NoProgram) => Step::Failed(String::new()),
                    Err(failure) => Step::Failed(short(&failure.message)),
                };
                on(name, &step);
                (name.clone(), step)
            })
            .collect())
    }

    fn site_parts(&self) -> Result<Vec<SiteParts>, FleetError> {
        let found = parts_command::sites(&self.env(self.ssh.clone())).map_err(|failure| error_of(&failure))?;
        Ok(found.into_iter().map(|site| SiteParts { host: site.host, parts: site.parts, open: site.open }).collect())
    }

    fn update_site(&self, host: &str, parts: &[String], on: &mut dyn FnMut(Stage)) -> Result<Option<Report>, FleetError> {
        parts_command::update_site(&self.env_of_site(host)?, host, parts, on).map_err(|failure| error_of(&failure))
    }

    fn choose_site(&self, host: &str, choice: SiteChoice, on: &mut dyn FnMut(Stage)) -> Result<Option<Report>, FleetError> {
        let choice = match choice {
            SiteChoice::Back => Choice::Back,
            SiteChoice::Stay => Choice::Stay,
        };
        parts_command::choose_site(&self.env_of_site(host)?, host, choice, on).map_err(|failure| error_of(&failure))
    }

    fn add_runner(&self, proxy: &str) -> Result<(), FleetError> {
        let home = self.home()?;
        let source = self.source(&home);
        let release = newest(&source).map_err(|failure| error_of(&failure))?;
        if release.needs_newer() {
            return Err(FleetError::NeedsNewer);
        }
        let ssh = self.held(&home, &[proxy.to_string()])?;
        app_install::add(ssh.as_ref(), &home, &source, &release, proxy, &mut OsRng, &mut |_| {}).map_err(|failure| error_of(&failure))
    }

    fn adopt(&self, server: &Reach) -> Result<TakeOver, FleetError> {
        let home = self.home()?;
        let address = Address { login: server.login.clone(), ssh_port: server.ssh_port, key: PathBuf::from(&server.key), host_key: server.host_key.clone() };
        let failed = |failure: &Failure| error_of(failure);
        let found = fleet::find(self.ssh.as_ref(), &home, &address).map_err(|failure| failed(&failure))?;
        let mut over = TakeOver { azci: found.azci, ..TakeOver::default() };
        // a proxy that this user may not read is no reason to leave the others out
        let mut unreadable = false;
        for (at, instance) in found.proxies.iter().enumerate() {
            // the first one is called as the server is, any other one by its own name
            let name = (at == 0).then_some(server.name.as_str());
            let adopted = match fleet::adopt(self.ssh.as_ref(), &home, &address, instance, name) {
                Ok(adopted) => adopted,
                // its service is there and its files are not: they belong to root
                Err(failure) if failure.code == "not-installed" => {
                    unreadable = true;
                    continue;
                }
                Err(failure) => return Err(failed(&failure)),
            };
            over.other_owner |= adopted.owner == Owner::Other;
            over.proxies.push(self.taken(&home, &adopted.record));
            for list in &adopted.networks {
                // the network of azproxy's home: made, or with one member more
                let network = fleet::join(&home, list).map_err(|failure| failed(&failure))?;
                over.others.extend(list.members.iter().filter(|member| !network.members.contains(&member.name)).filter_map(|member| Some((member.name.clone(), member.addresses.first()?.to_string()))));
                over.networks.push(TakenNetwork { name: list.network.clone(), members: network.members });
            }
        }
        over.others.sort();
        over.others.dedup();
        if unreadable && over.proxies.is_empty() {
            return Err(FleetError::Refused(Words::new("azworkspace-fleet-unreadable")));
        }
        Ok(over)
    }

    fn forget(&self, proxy: Option<&str>, host: &str, port: u16) -> Result<Vec<String>, FleetError> {
        let home = self.home()?;
        match proxy.filter(|name| home.record(name).is_ok()) {
            Some(name) => fleet::leave(self.ssh.as_ref(), &home, name, azproxy::clock::now()),
            None => fleet::forget_host(&home, host, port).map(|()| Vec::new()),
        }
        .map_err(|failure| error_of(&failure))
    }

    fn import(&self, folder: &str) -> Result<TakeOver, FleetError> {
        let home = self.home()?;
        let done = home_import::import(&PathBuf::from(folder), &home, &self.keychain()).map_err(|failure| error_of(&failure))?;
        Ok(TakeOver {
            proxies: done.proxies.iter().map(|record| self.taken(&home, record)).collect(),
            networks: done.networks.into_iter().map(|network| TakenNetwork { name: network.name, members: network.members }).collect(),
            key_files: done.key_files.iter().map(|file| file.display().to_string()).collect(),
            ..TakeOver::default()
        })
    }

    fn delete_key_files(&self, files: &[String]) -> Result<(), FleetError> {
        let files: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
        home_import::delete_key_files(&files, &self.keychain()).map_err(|failure| error_of(&failure))
    }

    fn publish_list(&self, network: &str, shown: &[String]) -> Result<ListSent, FleetError> {
        let home = self.home()?;
        home.network(network).map_err(|failure| error_of(&failure))?;
        // a list signed with a key that was made just now is taken by no server: there must be one
        home.control_keys(false).map_err(|failure| error_of(&failure))?;
        let done = azproxy::proxylist::publish_now(self.ssh.as_ref(), &home, network).map_err(|failure| error_of(&failure))?;
        let learned = Learned::of(shown, &azproxy::proxylist::members(&home, network));
        let sent = crate::ws_pages_real::sent_of(&home, network).map_err(|failure| error_of(&failure))?;
        Ok(ListSent { signed: done.list.issued, missed: done.failed.into_iter().map(|(name, _)| name).collect(), sent, learned })
    }
}

#[cfg(test)]
#[path = "ws_fleet_real_test.rs"]
mod ws_fleet_real_test;
