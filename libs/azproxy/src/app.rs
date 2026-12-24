//! The app runner behind the proxy. A site of the kind wasix is a site with an app: its requests are passed to `azrun`, the runner of the
//! apps, over a unix socket, and the files of the version that its `[[routes.static]]` name are still answered by the proxy itself.
//!
//! The pieces, each called from one place of the proxy:
//!
//! - [`missing_runner`]: a file of the kind wasix is taken only on a proxy that has a runner (the check of `accept` and `deploy`).
//! - [`sync`]: once in each look of the loop of a site, the versions that the proxy shows to visitors (the live one, the two of a share, the
//!   previews) are laid out as a tree, announced to the runner, switched to when the live one is ready, and stopped when none shows them.
//! - [`claims`] and [`serve`]: a request for a site with an app is read to its end from the wire and passed to the runner; the answer goes
//!   back on the same wire.
//!
//! The runner is a service of its own (`azrun`, unit written by `azproxy install --runner`). Its socket is where the names of the instance
//! put it; a proxy with another state folder (a test, a trial) has it at `ROOT/azrun.sock`. `ROOT` is always the folder of the proxy
//! itself ([`Store::proxy_root`]), never the folder of one of its sites (`ROOT/sites/HOST`).

use std::{
    cell::RefCell,
    collections::BTreeSet,
    fs,
    io::{self, BufReader, Cursor, Read, Write},
    net::{IpAddr, Ipv4Addr},
    os::unix::fs::{chown, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{atomic::Ordering, Arc},
    time::{Duration, Instant},
};

use azdrive_cli::tools::perm;
use azrun::{
    bridge::{self, Link, Visit as Passed},
    cap::Standing,
    forward::runs_as_code,
    http as raw,
    plan::{Announce, Mode as AppMode, RelayLink},
    unit::Names,
    walls::Kept,
};

use crate::{
    answers::Answers,
    app_jobs::{self, JobState},
    config::{Config, NetworkPages, DEFAULT_ROOT},
    firstrun,
    http,
    kept::{
        self,
        ask::Ask,
        copy::{DateLine, Not},
        why::Why,
        near::{Asked, Network, Wanted},
        render::{Answer, App, By},
        run::Around,
        serve::Found,
    },
    numbers,
    outage::{self, Sent},
    peers::{
        ahead::{Heard, Whose},
        changes::{Holds, Of},
        hub::Hub,
        numbers::Seen,
        pass::{self, Ran},
        seat::Place,
        secrets::Missing,
    },
    rates::{self, At, Call, May},
    relay::{
        backend::BackendKind,
        service::AppWay,
        store::{load_config, relay_dir_for, RelayMode},
    },
    rollout::{self, Chosen, Visit},
    server::{Mode, Shared, Stands, WhoseApp, Wire},
    service_state::{ServiceState, Word},
    site::{Route as FileRoute, Site},
    sites::{Route, Sites},
    store::Store,
    traffic::{Fault, Way},
};

/// The names of the runner that goes with the proxy whose state folder is `root`: the default one, or the instance of the folder
/// `/var/lib/azproxy-NAME`. `None` for any other folder.
fn names_of(root: &Path) -> Option<Names> {
    let default = Path::new(DEFAULT_ROOT);
    if root == default {
        return Names::new(None).ok();
    }
    let instance = root.file_name()?.to_str()?.strip_prefix("azproxy-")?;
    if root.parent() != default.parent() {
        return None;
    }
    Names::new(Some(instance)).ok()
}

/// Where the runner of the proxy with the state folder `root` listens.
#[must_use]
pub fn socket_for(root: &Path) -> PathBuf {
    names_of(root).map_or_else(|| root.join("azrun.sock"), |names| PathBuf::from(names.socket()))
}

/// Whether the app of a site has its database on another machine, so that a folder for a database file holds nothing of it: the site has a
/// database that the relay hands to the app ([`AppWay::Door`]; without it the app does not start). A database for the visitors alone
/// ([`AppWay::Apart`]) says nothing about the file of the app.
pub(crate) fn has_database_elsewhere(store: &Store, host: &str) -> bool {
    address_of(store, host) == Address::Known
}

/// The address of the database that the relay hands to the app of a site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Address {
    Known,
    /// The settings of the relay are there and cannot be read.
    Unreadable,
    Missing,
}

pub(crate) fn address_of(store: &Store, host: &str) -> Address {
    let folder = relay_dir_for(store.proxy_root(), host);
    match load_config(&folder) {
        Ok(config) if config.engine == BackendKind::MySql && config.mode == RelayMode::Text => Address::Known,
        Ok(_) => Address::Missing,
        Err(_) if matches!(fs::symlink_metadata(folder.join("config.toml")), Err(error) if error.kind() == io::ErrorKind::NotFound) => Address::Missing,
        Err(_) => Address::Unreadable,
    }
}

/// Whether the runner of this proxy has a home on this server: then its apps may have files here, also while it does not run.
pub(crate) fn runner_was_here(root: &Path) -> bool {
    names_of(root).is_some_and(|names| Path::new(&names.home()).exists())
}

/// Whether the runner of this proxy may have files of an app here, also while it does not run.
pub(crate) fn may_have_files(root: &Path) -> bool {
    names_of(root).is_some_and(|names| has_folders(Path::new(&names.home())))
}

/// Whether the home of a runner has a folder of an app. One that is empty has none; one that cannot be read may have.
fn has_folders(home: &Path) -> bool {
    match fs::read_dir(home.join("mounts")) {
        Ok(mut found) => found.next().is_some(),
        Err(error) => error.kind() != io::ErrorKind::NotFound,
    }
}

/// Whether this server has a runner for its apps, also one that does not run now.
pub(crate) fn can_run_apps(root: &Path) -> bool {
    runner_was_here(root) || fs::symlink_metadata(socket_for(root)).is_ok()
}

/// The sentence for a proxy that has no runner, or has one that this user cannot reach; `None` when the socket of the runner can be
/// seen. `root` is the folder of the proxy ([`Store::proxy_root`]).
#[must_use]
pub fn missing_runner(root: &Path) -> Option<String> {
    let socket = socket_for(root);
    match fs::metadata(&socket) {
        Ok(_) => None,
        // The other servers of its network run the app for it.
        Err(error) if error.kind() == io::ErrorKind::NotFound && crate::peers::hub::has_others(&Store::new(root)) => None,
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            let group = names_of(root).map_or_else(|| "azrun".to_string(), |names| names.user());
            Some(format!("the app runner is there, and this user cannot reach its socket at {}: add the user of the proxy to the group {group} (azproxy install --runner does it), then try again (sdt-kind-wasix)", socket.display()))
        }
        Err(_) => Some(format!("kind wasix needs the app runner, and this proxy has none (there is no socket at {}): put it on the server with azproxy install --runner (sdt-kind-wasix)", socket.display())),
    }
}

/// The host whose folder holds the version (`sites/HOST/versions/N`): the name the runner knows the app by, and the one its secrets and its
/// relay go by. The hosts in `sdt.toml` are the words of the publisher, so they never choose whose secrets an app gets. A version that lies
/// in no such folder (a proxy of one site, a trial) goes by its first host.
pub(crate) fn host_of(site: &Site) -> Option<String> {
    let versions = site.dir().parent()?;
    let folder = versions.parent()?;
    let in_sites = versions.file_name().is_some_and(|name| name == "versions") && folder.parent().and_then(Path::file_name).is_some_and(|name| name == "sites");
    if in_sites {
        return folder.file_name()?.to_str().map(str::to_string);
    }
    site.meta.as_ref()?.site.hosts.first().cloned()
}

/// The site whose app answers for the site of `store`: its own, or the one of the first host of `sdt.toml` when that is a site of the same
/// publisher on this proxy (`www.example.org` beside `example.org`: one app, one database).
pub(crate) fn name_for(store: &Store, site: &Site) -> Option<String> {
    let own = host_of(site)?;
    let first = site.meta.as_ref()?.site.hosts.first()?;
    if *first == own || store.site_name().is_none() {
        return Some(own);
    }
    let main = Store::new(store.proxy_root()).site(first).ok()?;
    let same = crate::adopt::publisher_of(store).is_some_and(|key| crate::adopt::publisher_of(&main) == Some(key));
    Some(if same && crate::catchup::live_of(&main).is_some() { first.clone() } else { own })
}

fn has_app(site: &Site) -> bool {
    site.meta.as_ref().is_some_and(|meta| meta.run.is_some())
}

/// The versions of the site that visitors can be shown now, each with the way the runner starts it: the live one, both versions of a share,
/// the versions that a preview names, and the one that is made ready to go live.
fn wanted(shared: &Shared, now: u64) -> Vec<(Arc<Site>, AppMode)> {
    let mut list: Vec<(Arc<Site>, AppMode)> = Vec::new();
    let mut add = |site: &Arc<Site>, mode: AppMode| {
        // The first one that names a number has it: the live version comes before a share, and that before a preview.
        if has_app(site) && !list.iter().any(|(have, _)| have.version == site.version) {
            list.push((Arc::clone(site), mode));
        }
    };
    if let Some(live) = shared.get() {
        add(&live, AppMode::Live);
    }
    let picture = shared.picture();
    if let Some(split) = &picture.split {
        add(&split.old, AppMode::Candidate);
        add(&split.new, AppMode::Candidate);
    }
    for preview in picture.previews.iter().filter(|preview| preview.until > now) {
        add(&preview.site, AppMode::Preview);
    }
    // The version that goes live when its pages are made ([`crate::kept::deploy`]).
    if let Some((next, _)) = shared.kept.next() {
        add(&next, AppMode::Candidate);
    }
    list
}

/// The versions of the site with a program that visitors can be shown now ([`wanted`]).
pub(crate) fn shown(shared: &Shared, now: u64) -> Vec<Arc<Site>> {
    wanted(shared, now).into_iter().map(|(site, _)| site).collect()
}

/// How a version stands that the runner starts this way.
const fn stands_as(mode: AppMode) -> Stands {
    match mode {
        AppMode::Live | AppMode::Candidate => Stands::OnSite,
        AppMode::Preview => Stands::Preview,
    }
}

/// [`shown`], with how each of them stands.
pub(crate) fn standing(shared: &Shared, now: u64) -> Vec<(Arc<Site>, Stands)> {
    wanted(shared, now).into_iter().map(|(site, mode)| (site, stands_as(mode))).collect()
}

/// External DB credentials/URLs are never auto-generated; they must be set: `azproxy set --site HOST --secret NAME --network NAME`.
pub(crate) fn is_external_db_secret(name: &str) -> bool {
    matches!(name, "DB_URL" | "DB_TOKEN" | "DB_PASSWORD" | "MYSQL_PASSWORD" | "DATABASE_URL") || name.starts_with("DB_")
}

/// The value of each secret that the app names, from the files of the proxy (`ROOT/secrets/HOST/NAME`, mode 0600, in folders of mode 0700
/// that the runner cannot enter). A non-DB secret that has no file yet, or whose file is empty, is made from the random source of the system and
/// kept, so a site that names `WP_SECRET` has one from its first start. `root` is the folder of the proxy ([`Store::proxy_root`]).
pub(crate) fn secrets_of(root: &Path, host: &str, names: &[String], relay: Option<&RelayLink>, hub: Option<&Hub>) -> Result<Vec<(String, String)>, String> {
    let folder = root.join("secrets").join(host);
    perm::make_private_dir(&root.join("secrets")).map_err(|failure| failure.message)?;
    perm::make_private_dir(&folder).map_err(|failure| failure.message)?;
    let held = Store::new(root).site(host).map(|site| crate::relay::store::secrets_named(&site.relay_dir())).unwrap_or_default();
    let mut out = Vec::new();
    for name in names {
        if name.is_empty() || name.contains(['/', '\\', '\0']) || name.starts_with('.') {
            return Err(format!("the secret {name:?} is no name of a file"));
        }
        // The password for the relay is the app's own; the key of the doors and the login of the mail server are not.
        if crate::relay::command::is_own(name) && name != crate::relay::command::APP_SECRET {
            return Err(format!("the secret {name} is one of the proxy itself: give the app another name"));
        }
        // The password of the database is for the relay alone. An app that asks for it by the usual name, or by the one the relay reads,
        // gets the password for the relay; one whose database is not reached through it gets none.
        let of_the_relay = held.names.contains(name);
        match relay {
            Some(link) if of_the_relay || name == "DB_PASSWORD" => {
                out.push((name.clone(), link.password.clone()));
                continue;
            }
            None if of_the_relay => return Err(format!("the secret {name} is the one of the database of {host}, which only its relay reads: give the app another name")),
            _ => {}
        }
        let file = folder.join(name);
        let kept = match fs::read_to_string(&file) {
            Ok(text) => text.trim().to_string(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(format!("{}: {error}", file.display())),
        };
        // What the proxy made itself is no password of a database. Of everything else that cannot be told while the configuration is damaged.
        if held.unsure && !kept.is_empty() && !(kept.len() == 64 && kept.bytes().all(|byte| byte.is_ascii_hexdigit())) {
            return Err(format!("the configuration of the database of {host} is damaged, and {name} may be its password: the app does not get it (azproxy relay bind or unbind)"));
        }
        if !kept.is_empty() {
            out.push((name.clone(), kept));
            continue;
        }
        if is_external_db_secret(name) {
            return Err(format!("the secret {name} is not set for {host}: azproxy set --site {host} --secret {name} --network NAME"));
        }
        // The other servers of the network run this app with the secret they have: a second one would log every visitor out at each change of
        // the server.
        if let Some(hub) = hub.filter(|hub| !hub.partners().is_empty()) {
            match hub.missing_secret(host, name) {
                Missing::Fetched => {
                    let value = fs::read_to_string(&file).map_err(|error| format!("{}: {error}", file.display()))?;
                    out.push((name.clone(), value.trim().to_string()));
                    continue;
                }
                Missing::Set(server) => return Err(format!("the secret {name} of {host} was set on {server} and is not here: azproxy set --site {host} --secret {name} --network NETWORK; until then {server} runs the app")),
                Missing::Wait => return Err(format!("the app of {host} waits for its secrets from another server of the network")),
                Missing::Make => {}
            }
        }
        // A file that is not there, or that a look that was cut short left empty: a new value is written whole under a temporary name and
        // renamed in place, so no look sees half of it.
        let fresh = crate::random::hex_token(&mut azul_crypto::rng::OsRng, 32).map_err(|failure| failure.message)?;
        perm::write_file(&file, fresh.as_bytes(), 0o600, true).map_err(|failure| failure.message)?;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).map_err(|error| format!("{}: {error}", file.display()))?;
        crate::peers::secrets::mark_made(root, host, name, &fresh);
        out.push((name.clone(), fresh));
    }
    Ok(out)
}

/// How the line starts that says that `state/app.txt` could not be written.
static STATE_UNWRITTEN: &str = "app: the state could not be written: ";

/// How long a version that the runner gave up (its state is `failed`) is left alone before it is announced again. The runner itself has
/// tried five starts by then; what was in the way (a full disk, a database that was down) may be gone.
const FAILED_AGAIN_SECONDS: u64 = 300;

/// A version that the runner has for a site.
struct Known {
    version: u64,
    state: String,
    /// The seconds it is in this state.
    seconds: u64,
    /// Why it failed, for a version that did.
    reason: String,
    /// Whether it works on folders that are thrown away with it (a preview beside a live version). `None` for an app that keeps no files, and
    /// from a runner of an earlier version.
    own_folders: Option<bool>,
    /// The database it was started with ([`RelayLink::id`]).
    relay: Option<String>,
    outside: Ways,
    /// The folder of the version that it runs from; `None` from a runner of an earlier version.
    dir: Option<PathBuf>,
    /// How its jobs stand; `None` from a runner of an earlier version.
    jobs: Option<Vec<serde_json::Value>>,
    /// The order it knows of, how far it is, and the sentence; `None` for a version without a setup step.
    setup: Option<(String, firstrun::Stage, String)>,
}

impl Known {
    /// Whether it has, or is about to have, a process.
    fn is_up(&self) -> bool {
        matches!(self.state.as_str(), "starting" | "unset" | "ready")
    }
}

/// The other ways out that the runner started a version with.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Ways {
    /// A runner of an earlier version, which passes none on.
    NotSaid,
    Without,
    /// [`azrun::outside::Outside::id`].
    With(String),
}

impl Ways {
    fn read(entry: &serde_json::Value) -> Ways {
        match entry.get("outside") {
            None => Ways::NotSaid,
            Some(id) => id.as_str().map_or(Ways::Without, |id| Ways::With(id.to_string())),
        }
    }

    /// Whether an app in this state starts again for the ways out that there are now. One that is starting without any goes on first.
    fn is_old(&self, state: &str, now: &azrun::outside::Outside) -> bool {
        match self {
            Ways::NotSaid => false,
            Ways::Without => state == "ready",
            Ways::With(had) => *had != now.id(),
        }
    }
}

/// Which runner this is: the file of its socket, which each start of a runner makes anew. `None` while there is none.
#[must_use]
pub fn runner_mark(root: &Path) -> Option<(u64, i64, i64)> {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(socket_for(root)).ok().map(|socket| (socket.ino(), socket.ctime(), socket.ctime_nsec()))
}

/// A word that the runner says about itself, and that counts for all of its apps.
pub trait OfRunner: Copy {
    /// Its name in the state of the runner.
    const KEY: &'static str;
    /// What it is about, in the list of problems.
    const ABOUT: &'static str;
    fn of_word(word: &str) -> Option<Self>;
    fn sentence(self) -> &'static str;
    /// Whether the owner has to do something about it.
    fn is_a_problem(self) -> bool;
}

/// What the kernel keeps the apps to.
impl OfRunner for Kept {
    const KEY: &'static str = "walls";
    const ABOUT: &'static str = "walls of the apps";

    fn of_word(word: &str) -> Option<Kept> {
        Kept::of_word(word)
    }

    fn sentence(self) -> &'static str {
        Kept::sentence(self)
    }

    fn is_a_problem(self) -> bool {
        match self {
            Kept::Files | Kept::FilesAndPorts => false,
            Kept::NotAsked | Kept::EngineOnly => true,
        }
    }
}

/// Whether an app that takes too much memory ends alone.
impl OfRunner for Standing {
    const KEY: &'static str = "memory_cap";
    const ABOUT: &'static str = "memory cap of the apps";

    fn of_word(word: &str) -> Option<Standing> {
        Standing::of_word(word)
    }

    fn sentence(self) -> &'static str {
        Standing::sentence(self)
    }

    fn is_a_problem(self) -> bool {
        match self {
            Standing::InForce | Standing::ByHand => false,
            // Nothing is broken, and the memory of the apps stands beside it in the status.
            Standing::LittleRoom | Standing::NotMeasured => false,
            Standing::SomeWithout | Standing::NoGroups | Standing::NoController | Standing::Refused => true,
        }
    }
}

/// What this server knows of such a word.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Told<T> {
    /// There is no runner on this server.
    NoRunner,
    /// Nobody asked the runner yet.
    NotLooked,
    /// The runner gave no answer; why.
    NoAnswer(String),
    /// The runner answered and did not name it.
    NotSaid,
    /// The runner said a word that this version does not know.
    NotKnown(String),
    Said(T),
}

/// The walls that the kernel keeps around the apps.
pub type Walls = Told<Kept>;
/// The hard cap on the memory of each app.
pub type MemoryCap = Told<Standing>;

impl<T: OfRunner> Told<T> {
    /// What the state of a runner says.
    pub fn read(state: &serde_json::Value) -> Told<T> {
        match state[T::KEY].as_str() {
            None => Told::NotSaid,
            Some(word) => T::of_word(word).map_or_else(|| Told::NotKnown(word.to_string()), Told::Said),
        }
    }

    /// Asks the runner of the proxy at `root`.
    pub fn ask(root: &Path) -> Told<T> {
        let socket = socket_for(root);
        match socket.try_exists() {
            Ok(false) => Told::NoRunner,
            Err(error) => Told::NoAnswer(error.to_string()),
            Ok(true) => Link::new(socket).state_within(Duration::from_secs(2)).map_or_else(Told::NoAnswer, |state| Told::read(&state)),
        }
    }

    /// The words behind its name in the status; `None` on a server that runs no apps.
    #[must_use]
    pub fn line(&self) -> Option<String> {
        match self {
            Told::NoRunner => None,
            Told::NotLooked => Some("not known yet".to_string()),
            Told::NoAnswer(why) => Some(format!("not known: the runner gave no answer ({why})")),
            Told::NotSaid => Some("not known: the runner does not say".to_string()),
            Told::NotKnown(word) => Some(format!("not known: the runner says {word:?}, which this azproxy does not know")),
            Told::Said(said) => Some(said.sentence().to_string()),
        }
    }

    /// What the owner has to know: the apps are kept to less than they could be, or nobody can say. A runner that gives no answer is told
    /// of where its apps are.
    #[must_use]
    pub fn problem(&self) -> Option<String> {
        match self {
            Told::NoRunner | Told::NotLooked | Told::NoAnswer(_) => None,
            Told::Said(said) if !said.is_a_problem() => None,
            Told::NotSaid | Told::NotKnown(_) | Told::Said(_) => self.line().map(|line| format!("{}: {line}", T::ABOUT)),
        }
    }
}

/// What the apps of this server hold of the memory they may take together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum RunnerMemory {
    Holds { held_mib: u64, most_mib: u64, more_processes: usize },
    /// The runner has no limit: a person started it, not the service.
    NoLimit,
    NoAnswer,
    /// This server runs no apps.
    NoRunner,
}

pub fn memory_of_runner(root: &Path) -> RunnerMemory {
    if !socket_for(root).exists() {
        return RunnerMemory::NoRunner;
    }
    state_of_runner(root).as_ref().map_or(RunnerMemory::NoAnswer, runner_memory)
}

/// What all processes of the app of one site hold together.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held {
    pub held_mib: u64,
    /// The site's own limit for all its processes (`site_memory_mb`); `None` for a site that has none.
    pub limit_mib: Option<u64>,
    pub processes: u64,
    /// How often the system ended a process of the versions that are there because of the memory.
    pub ends_for_memory: u64,
}

/// The memory of the app of a site, as the runner tells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum AppMemory {
    Holds(Held),
    /// No process of the app is there: it sleeps, it starts, or it failed.
    NoProcess { ends_for_memory: u64 },
    /// The runner has no such site.
    NotAtRunner,
    /// The runner did not answer, or not within two seconds.
    NoAnswer,
    /// The answer cannot be read: another program, or another version of it.
    NotKnown,
}

impl AppMemory {
    #[must_use]
    pub fn to_json(self) -> serde_json::Value {
        match self {
            AppMemory::Holds(Held { held_mib, limit_mib, processes, ends_for_memory }) => {
                serde_json::json!({ "is": "holds", "held_mib": held_mib, "limit_mib": limit_mib, "processes": processes, "ends_for_memory": ends_for_memory })
            }
            AppMemory::NoProcess { ends_for_memory } => serde_json::json!({ "is": "no-process", "ends_for_memory": ends_for_memory }),
            AppMemory::NotAtRunner => serde_json::json!({ "is": "not-at-runner" }),
            AppMemory::NoAnswer => serde_json::json!({ "is": "no-answer" }),
            AppMemory::NotKnown => serde_json::json!({ "is": "not-known" }),
        }
    }

    /// Reads what [`AppMemory::to_json`] wrote. A word that this program does not know is [`AppMemory::NotKnown`].
    pub fn from_json(value: &serde_json::Value) -> AppMemory {
        let ends_for_memory = value["ends_for_memory"].as_u64();
        match value["is"].as_str() {
            Some("holds") => match (value["held_mib"].as_u64(), value["processes"].as_u64(), ends_for_memory) {
                (Some(held_mib), Some(processes), Some(ends_for_memory)) => AppMemory::Holds(Held { held_mib, limit_mib: value["limit_mib"].as_u64(), processes, ends_for_memory }),
                (None, _, _) | (_, None, _) | (_, _, None) => AppMemory::NotKnown,
            },
            Some("no-process") => ends_for_memory.map_or(AppMemory::NotKnown, |ends_for_memory| AppMemory::NoProcess { ends_for_memory }),
            Some("not-at-runner") => AppMemory::NotAtRunner,
            Some("no-answer") => AppMemory::NoAnswer,
            Some(_) | None => AppMemory::NotKnown,
        }
    }
}

/// What the runner has for all sites, for [`memory_of_site`]; `None` when it does not answer within two seconds.
#[must_use]
pub fn state_of_runner(root: &Path) -> Option<serde_json::Value> {
    Link::new(socket_for(root)).state_within(Duration::from_secs(2)).ok()
}

/// The memory of the app of `host`: every version that has a process (the live one, a preview, the one that is on its way out) counts.
pub fn memory_of_site(state: Option<&serde_json::Value>, host: &str) -> AppMemory {
    let Some(state) = state else { return AppMemory::NoAnswer };
    let Some(sites) = state["sites"].as_object() else { return AppMemory::NotKnown };
    let Some(site) = sites.get(host) else { return AppMemory::NotAtRunner };
    let Some(versions) = site["versions"].as_array() else { return AppMemory::NotKnown };
    let mut sum = Held::default();
    for version in versions {
        let Some(ends) = version["ends_for_memory"].as_u64() else { return AppMemory::NotKnown };
        sum.ends_for_memory += ends;
        let first = u64::from(version["pid"].is_u64());
        let more = version["workers"].as_array().map_or(0, |workers| workers.iter().filter(|worker| worker["pid"].is_u64()).count() as u64);
        if first + more > 0 {
            let Some(held) = version["held_mib"].as_u64() else { return AppMemory::NotKnown };
            sum.held_mib += held;
            sum.processes += first + more;
        }
    }
    if sum.processes == 0 {
        return AppMemory::NoProcess { ends_for_memory: sum.ends_for_memory };
    }
    sum.limit_mib = versions.iter().find(|version| version["version"] == site["live"]).and_then(|version| version["site_memory_mb"].as_u64());
    AppMemory::Holds(sum)
}

fn runner_memory(state: &serde_json::Value) -> RunnerMemory {
    let (Some(held_mib), Some(most_mib)) = (state["memory"]["held"].as_u64(), state["memory"]["most"].as_u64()) else { return RunnerMemory::NoLimit };
    let more_processes = state["sites"].as_object().into_iter().flat_map(|sites| sites.values()).filter_map(|site| site["versions"].as_array()).flatten().filter_map(|version| version["workers"].as_array()).map(Vec::len).sum();
    RunnerMemory::Holds { held_mib, most_mib, more_processes }
}

/// Whether the runner passes a database on to an app. One of an earlier version ignores it and starts the app without.
fn takes_a_database(link: &Link) -> Result<bool, String> {
    link.state(None).map(|value| value["relay_links"].as_bool() == Some(true)).map_err(|note| format!("app runner: {note}"))
}

/// What the runner has for a site.
#[derive(Default)]
struct Has {
    versions: Vec<Known>,
    live: Option<u64>,
    /// The version that goes live by itself as soon as it is ready.
    next: Option<u64>,
}

/// Asks the runner what it has for `host`.
fn known(link: &Link, host: &str) -> Result<Has, String> {
    let value = match link.state(Some(host)) {
        Ok(value) => value,
        Err(note) if note.contains("answered 404") => return Ok(Has::default()),
        Err(note) => return Err(format!("app runner: {note}")),
    };
    let site = &value["sites"][host];
    let read = |entry: &serde_json::Value| {
        Some(Known {
            version: entry["version"].as_u64()?,
            state: entry["state"].as_str()?.to_string(),
            seconds: entry["seconds_in_state"].as_u64().unwrap_or(0),
            reason: entry["reason"].as_str().unwrap_or("the runner gave it up").to_string(),
            own_folders: entry["own_folders"].as_bool(),
            relay: entry["relay"].as_str().map(str::to_string),
            outside: Ways::read(entry),
            dir: entry["dir"].as_str().map(PathBuf::from),
            jobs: entry["jobs"].as_array().cloned(),
            setup: entry["setup"]["state"].as_str().map(firstrun::Stage::from_word).map(|state| (entry["setup"]["id"].as_str().unwrap_or("").to_string(), state, entry["setup"]["said"].as_str().unwrap_or("").to_string())),
        })
    };
    let versions: Vec<Known> = site["versions"].as_array().map(|list| list.iter().filter_map(read).collect()).unwrap_or_default();
    Ok(Has { versions, live: site["live"].as_u64(), next: site["wanted_live"].as_u64() })
}

/// Lets the group of the runner walk from the folder of the proxy down to the folder of the versions that holds `version_dir`: the folder
/// of the proxy, `sites`, the folder of the site and its `versions` (mode 0710 in the group of the runner: it enters, it does not list).
/// That is the way to the files that the runner reads; the folders of the other sites and the secrets stay closed (mode 0700). A folder
/// that is as wanted is left alone, and the folder of the version itself is opened where its tree is laid out ([`bridge::materialize`]).
pub(crate) fn open_the_way(root: &Path, version_dir: &Path, group: u32) -> Result<(), String> {
    let mut way: Vec<PathBuf> = Vec::new();
    let mut at = version_dir.parent();
    while let Some(folder) = at {
        way.push(folder.to_path_buf());
        if folder == root {
            break;
        }
        at = folder.parent();
    }
    if way.last().map(PathBuf::as_path) != Some(root) {
        return Err(format!("{}: the folder of the version is not inside the folder of the proxy {}", version_dir.display(), root.display()));
    }
    for folder in way.iter().rev() {
        let meta = fs::metadata(folder).map_err(|error| format!("{}: {error}", folder.display()))?;
        if meta.permissions().mode() & 0o777 == 0o710 && meta.gid() == group {
            continue;
        }
        chown(folder, None, Some(group)).map_err(|error| format!("{}: the group of the runner cannot be set: {error}", folder.display()))?;
        fs::set_permissions(folder, fs::Permissions::from_mode(0o710)).map_err(|error| format!("{}: {error}", folder.display()))?;
    }
    Ok(())
}

/// What one look at the apps of a site did: the lines for the log, and whether a version is still starting (the runner takes up to
/// `start_seconds` for it), which the loop looks at again within a second.
struct Done {
    lines: Vec<String>,
    starting: bool,
    /// The version that is ready and live in the runner after this look, when the picture asks for one.
    live_ready: Option<u64>,
    /// The live version that the runner gave up, and why.
    failed: Option<(u64, String)>,
    /// The live version that is closed, why, and what its setup step says.
    unset: Option<(u64, Word, String)>,
    /// The versions that were announced in this look: their apps start.
    started: Vec<u64>,
    /// How the jobs of the live version stand, as the runner said it. `None` while none is live, and from a runner of an earlier version.
    jobs: Option<Vec<serde_json::Value>>,
}

impl Done {
    fn new() -> Done {
        Done { lines: Vec::new(), starting: false, live_ready: None, failed: None, unset: None, started: Vec::new(), jobs: None }
    }
}

/// The group of the app runner that goes with this proxy; `None` for a proxy whose runner is the same user (a trial, a test).
#[must_use]
pub fn runner_group(store: &Store) -> Option<u32> {
    names_of(store.proxy_root()).and_then(|names| bridge::group_id(&names.user()))
}

/// The way to its database for the app of the site. While a site has a database and its relay has no door yet, the app waits: started
/// without it, it would run on whatever it finds (a new and empty file of SQLite) until somebody starts it again.
pub(crate) fn relay_for(store: &Store, shared: &Shared) -> Result<Option<RelayLink>, String> {
    let Some(relay) = shared.relay() else {
        return if crate::relay::store::fs_missing(&store.relay_dir().join("config.toml")) { Ok(None) } else { Err("app: waits for the database of the site".to_string()) };
    };
    match relay.way() {
        AppWay::Door(link) => Ok(Some(link.clone())),
        AppWay::Apart => Ok(None),
        AppWay::Shut(why) => Err(format!("app: waits for the database of the site: {why}")),
    }
}

fn pass(store: &Store, shared: &Shared, link: &Link, wanted: &[(Arc<Site>, AppMode)], now: u64) -> Result<Done, String> {
    let mut done = Done::new();
    let Some(host) = wanted.first().and_then(|(site, _)| host_of(site)) else { return Ok(done) };
    let relay = relay_for(store, shared)?;
    let wanted_relay = relay.as_ref().map(RelayLink::id);
    let Has { versions: running, live, next } = known(link, &host)?;
    shared.answering.store(live.unwrap_or(0), Ordering::Relaxed);
    // Before a version is announced: one that is called live goes live by itself when it is ready, and its jobs after the start wait too.
    if shared.is_paused() {
        link.pause_jobs(&host, crate::peers::hub::PAUSE_SECONDS, Duration::from_secs(5)).map_err(|note| format!("app runner: {note}"))?;
    }
    if relay.is_some() && !running.iter().any(|known| known.relay.is_some()) && !takes_a_database(link)? {
        return Err("app: the app runner of this server is older than the proxy and passes no database on: update it (azproxy update)".to_string());
    }
    let group = runner_group(store);
    if let (Some(group), Some((first, _))) = (group, wanted.first()) {
        open_the_way(store.proxy_root(), first.dir(), group)?;
    }
    for (site, mode) in wanted {
        let version = site.version;
        let have = running.iter().find(|known| known.version == version);
        // A program of another version that had this number (a preview of a deploy key that made room for it): it never answers for this one.
        if have.is_some_and(|known| known.dir.as_deref().is_some_and(|dir| dir != site.dir()) && known.is_up()) {
            link.stop(&host, version).map_err(|note| format!("app runner: {note}"))?;
            done.starting = true;
            done.lines.push(format!("app: another version {version} of {host} is stopped: its files are not the ones of this one"));
            continue;
        }
        // The one that is live in the runner has the visitors of the site until another one is ready, whatever it is to be then.
        let started = if live == Some(version) { Stands::OnSite } else { stands_as(*mode) };
        // An app whose door has no key (the disk is full) runs without it.
        let outside = crate::outside::link(store, &host, version, started, crate::outside::hosts_of(site));
        let other_ways = have.is_some_and(|known| outside.as_ref().is_ok_and(|now| known.outside.is_old(&known.state, now)));
        let other_database = have.is_some_and(|known| known.relay != wanted_relay);
        let other = other_database || other_ways;
        if other && have.is_some_and(Known::is_up) {
            // It was started with another database, before there was one, or as a preview and is on the site now: its environment is fixed, so it
            // starts again.
            link.stop(&host, version).map_err(|note| format!("app runner: {note}"))?;
            done.starting = true;
            if other_database {
                // What is in memory was made from the other database.
                shared.everything_changed(|| {
                    shared.kept.purge();
                });
            }
            done.lines.push(format!("app: version {version} of {host} starts again: {} another one", if other_database { "its database is" } else { "its login for its mail and its hosts is" }));
            continue;
        }
        // A preview that goes live or gets a share worked on a copy, and a version that is a preview again worked on the folders of the site:
        // announced again, it starts anew on the folders that go with what it is now.
        let beside_live = wanted.iter().any(|(other, mode)| *mode == AppMode::Live && other.version != version);
        let moves = match have.and_then(|known| known.own_folders) {
            Some(true) => *mode != AppMode::Preview,
            Some(false) => *mode == AppMode::Preview && beside_live,
            None => false,
        };
        if let Some(known) = have.filter(|_| *mode == AppMode::Live) {
            let setup = known.setup.as_ref().map(|(id, state, said)| (id.as_str(), *state, said.as_str()));
            done.lines.extend(firstrun::follow(store, &host, link, &firstrun::Stand { version, state: &known.state, setup, has_relay: relay.is_some() }, now));
        }
        // It was called live, and before it was ready the owner took that back: announced again, it does not go live by itself.
        let moves = moves || (*mode != AppMode::Live && next == Some(version));
        match have.filter(|known| !(moves && known.is_up())).map(|known| known.state.as_str()) {
            Some("starting") => {
                done.starting = true;
                continue;
            }
            // Closed, whatever comes to it: its files hold an installer, or an admin whom nobody made yet.
            Some("unset") => {
                // One that is held back beside a live version waits for no pages: its setup is ordered for the version that is live.
                if shared.kept.next().is_some_and(|(held, _)| held.root == site.root) {
                    shared.kept.app_is(&site.root, false);
                }
                done.starting = true;
                if *mode == AppMode::Live {
                    done.unset = have.map(|known| match &known.setup {
                        Some((_, firstrun::Stage::Waits(firstrun::For::Look), said)) => (version, Word::NotSaid, said.clone()),
                        Some((_, _, said)) => (version, Word::Unset, said.clone()),
                        None => (version, Word::Unset, String::new()),
                    });
                }
                continue;
            }
            Some("draining") => continue,
            // With another database it is another try: the one before may be why it failed.
            Some("failed") if !other && have.is_some_and(|known| known.seconds < FAILED_AGAIN_SECONDS) => {
                shared.kept.app_is(&site.root, false);
                if *mode == AppMode::Live {
                    done.failed = have.map(|known| (version, known.reason.clone()));
                }
                continue;
            }
            Some("ready") => {
                shared.kept.app_is(&site.root, true);
                if *mode == AppMode::Live {
                    if live != Some(version) {
                        link.switch(&host, version).map_err(|note| format!("app runner: {note}"))?;
                        // The jobs before a switch may have changed the database: the pages that were made before them are of the time before.
                        let jobs = site.meta.as_ref().and_then(|meta| meta.run.as_ref()).is_some_and(|run| run.jobs.iter().any(|job| job.when == azlin_sdt::sitemeta_run::When::BeforeSwitch));
                        if jobs {
                            shared.everything_changed(|| {
                                shared.kept.all_old(&site.root);
                            });
                        }
                        done.lines.push(format!("app: version {version} of {host} is live in the runner"));
                    }
                    done.live_ready = Some(version);
                    done.jobs = have.and_then(|known| known.jobs.clone());
                }
                continue;
            }
            _ => {}
        }
        bridge::materialize_tree(site.dir(), env!("CARGO_PKG_VERSION"), group).map_err(|note| format!("app: the files of version {version} of {host} cannot be laid out for the runner: {note}"))?;
        let names = site.meta.as_ref().and_then(|meta| meta.run.as_ref()).map(|run| run.secrets.clone()).unwrap_or_default();
        let secrets = secrets_of(store.proxy_root(), &host, &names, relay.as_ref(), shared.hub().map(Arc::as_ref))?;
        if let Err(why) = &outside {
            done.lines.push(format!("app: version {version} of {host} starts without a way to its mail and its hosts: {why}"));
        }
        let call = Announce { site: host.clone(), version, dir: site.dir().to_path_buf(), mode: *mode, secrets, relay: relay.clone(), outside: outside.ok(), apart: *mode == AppMode::Preview && crate::deploykey::take::is_beside(site.dir()) };
        link.announce(&call).map_err(|note| format!("app runner: {note}"))?;
        done.starting = true;
        done.started.push(version);
        done.lines.push(format!("app: version {version} of {host} announced to the runner as {}", mode.word()));
    }
    let mut shown: BTreeSet<u64> = wanted.iter().map(|(site, _)| site.version).collect();
    // The version that is live in the runner answers for the site until the wanted one is ready.
    if done.live_ready.is_none() && wanted.iter().any(|(_, mode)| *mode == AppMode::Live) {
        shown.extend(live);
    }
    stop_unshown(link, &host, &running, &shown, &mut done.lines)?;
    Ok(done)
}

/// Stops the versions of `host` that the runner starts or runs and that no visitor is shown (`shown` holds the versions that are).
fn stop_unshown(link: &Link, host: &str, running: &[Known], shown: &BTreeSet<u64>, lines: &mut Vec<String>) -> Result<(), String> {
    for known in running {
        let number = known.version;
        if !shown.contains(&number) && known.is_up() {
            link.stop(host, number).map_err(|note| format!("app runner: {note}"))?;
            lines.push(format!("app: version {number} of {host} is shown to no visitor and is stopped"));
        }
    }
    Ok(())
}

/// A site whose live version has no app (it was one with an app before): the versions that the runner still has for it are stopped. A
/// proxy that has no runner socket, or a site that was never there, has no work here.
fn release(store: &Store, shared: &Shared) -> Result<Done, String> {
    let mut done = Done::new();
    let Some(host) = shared.get().and_then(|live| host_of(&live)) else { return Ok(done) };
    let socket = socket_for(store.proxy_root());
    if fs::metadata(&socket).is_err() {
        return Ok(done);
    }
    let running = known(&Link::new(socket.clone()), &host)?.versions;
    stop_unshown(&Link::new(socket), &host, &running, &BTreeSet::new(), &mut done.lines)?;
    shared.answering.store(0, Ordering::Relaxed);
    Ok(done)
}

/// One look of the loop of a site at its apps: lays out, announces, switches and stops what the picture of the site asks for. A failure
/// is said once in the log (`last` holds the sentence that was said), stands in `state/app.txt` for `azproxy status`, and is tried again.
/// Returns whether the loop is to look again soon: a version is still starting, or the look failed (the runner may come up after the
/// proxy when the machine starts).
pub fn sync(store: &Store, shared: &Shared, now: u64, last: &mut String, log: &mut dyn FnMut(&str)) -> bool {
    let mut list = wanted(shared, now);
    let live = shared.get().map_or(0, |site| site.version);
    let mut stuck = None;
    if let Some((site, _)) = list.first() {
        let name = name_for(store, site);
        // The app of another site of the same publisher answers for this one: nothing is started twice.
        let elsewhere = name.is_some() && name != host_of(site);
        shared.set_app_name(name);
        let no_runner = fs::metadata(socket_for(store.proxy_root())).is_err_and(|error| error.kind() == io::ErrorKind::NotFound);
        if elsewhere || (no_runner && crate::peers::hub::has_others(store)) {
            // It is that app, or another server, that is asked for the pages of this site, whatever version it has.
            for (site, _) in &list {
                shared.kept.app_is(&site.root, true);
            }
            list.clear();
        } else if let (Some(hub), Some(host)) = (shared.hub(), host_of(site)) {
            // An app that keeps files runs on one server of the network. Until it is known which, nothing starts here and nothing stops. That holds
            // for a server that is alone now, too, when it has written down that the files are elsewhere.
            match hub.place(&host) {
                Place::Open if hub.may_start_alone(&host) => {}
                Place::Open => return true,
                Place::Stuck(why) => stuck = Some(why),
                Place::There(_) => {
                    for (site, _) in &list {
                        shared.kept.app_is(&site.root, true);
                    }
                    list.clear();
                }
                Place::Any | Place::Here => {}
            }
        }
    }
    let result = if let Some(why) = stuck { Err(why) } else if list.is_empty() { release(store, shared) } else { pass(store, shared, &Link::new(socket_for(store.proxy_root())), &list, now) };
    if let Some(line) = firstrun::expire(store, now) {
        log(&line);
    }
    let state = match &result {
        Ok(_) if list.is_empty() => None,
        Ok(Done { failed: Some((version, why)), .. }) => Some(ServiceState::new(now, Word::Failed, *version, why)),
        Ok(Done { unset: Some((version, word, said)), .. }) => Some(ServiceState::new(now, *word, *version, said)),
        Ok(Done { live_ready: Some(version), .. }) => Some(ServiceState::new(now, Word::Ready, *version, "")),
        Ok(_) => Some(ServiceState::new(now, Word::Starting, live, "")),
        Err(why) => Some(ServiceState::new(now, Word::Failed, live, why)),
    };
    let written = match &state {
        Some(state) => state.note_in(&store.app_state_file()).map_err(|failure| failure.message),
        // A site that is still loading has no live version: what was written before stands until it has one.
        None if live == 0 => Ok(()),
        None => match fs::remove_file(store.app_state_file()) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error.to_string()),
            _ => Ok(()),
        },
    };
    let written = written.and(note_jobs(store, &result, list.is_empty(), live, now));
    let starting = match result {
        Ok(done) => {
            // A state that still cannot be written was said; everything else is over.
            if written.is_ok() || !last.starts_with(STATE_UNWRITTEN) {
                last.clear();
            }
            for line in done.lines {
                log(&line);
            }
            for version in &done.started {
                shared.traffic.starts(*version);
            }
            done.starting
        }
        Err(note) => {
            if *last != note {
                log(&note);
                last.clone_from(&note);
            }
            true
        }
    };
    if let (Err(why), true) = (&written, last.is_empty()) {
        // A disk that is full is no reason to stop the app; the state is written again at the next look.
        *last = format!("{STATE_UNWRITTEN}{why}");
        log(last);
    }
    for note in shared.kept.take_notes() {
        log(&note);
    }
    starting
}

/// Writes how the jobs of the live version stand to `state/jobs.txt`. A look that brought no word of them (the runner is silent, the version
/// starts) leaves the file as it is: a failed job stays named. A site that runs no app here has no file.
fn note_jobs(store: &Store, result: &Result<Done, String>, nothing_here: bool, live: u64, now: u64) -> Result<(), String> {
    let file = store.jobs_state_file();
    let rows = match result {
        Ok(_) if nothing_here && live == 0 => return Ok(()),
        Ok(_) if nothing_here => Vec::new(),
        // A damaged file is written anew, from what the runner says.
        Ok(Done { jobs: Some(rows), .. }) => app_jobs::after_look(app_jobs::load(&file).as_deref().unwrap_or(&[]), rows.iter().filter_map(|row| JobState::of_runner(row, now)).collect()),
        Ok(Done { jobs: None, .. }) | Err(_) => return Ok(()),
    };
    app_jobs::note_in(&rows, &file).map_err(|failure| failure.message)
}

/// How long the proxy waits for one answer of the app of `site`.
fn wait_of(site: &Site) -> Duration {
    site.meta.as_ref().and_then(|meta| meta.run.as_ref()).map_or(Duration::from_secs(65), |run| Duration::from_secs(run.limits.request_seconds.saturating_add(5)))
}

/// Whether the app of `site` had a request until its time was over: the runner says so with a 504, or it broke the answer off then.
fn is_over_time(relayed: &bridge::Relayed, took: Duration, site: &Site) -> bool {
    let most = site.meta.as_ref().and_then(|meta| meta.run.as_ref()).map_or(Duration::MAX, |run| Duration::from_secs(run.limits.request_seconds));
    if relayed.refused { relayed.status == 504 } else { !relayed.whole && took >= most }
}

/// The most bytes of the head of an answer of an app.
const MOST_HEAD: usize = 64 * 1024;
/// The address that the app sees for the pages that the server asks for itself: one of nobody (RFC 5737). The one of this computer would
/// open to every stranger what an app opens for it.
const NOBODY: IpAddr = bridge::RENDERER;

/// Keeps what is written, up to a number of bytes of the body. As soon as the head says that it is no page to keep, or a large one, no more
/// is read.
struct Capped {
    bytes: Vec<u8>,
    most: usize,
    /// Whether the head was looked at.
    judged: bool,
    why: Option<Not>,
}

impl Capped {
    fn judge(&mut self) {
        let Some((head, _)) = kept::copy::body_of(&self.bytes) else {
            if self.bytes.len() > MOST_HEAD {
                self.why = Some(Not::failed("the head of the answer is too long"));
            }
            return;
        };
        self.judged = true;
        let Ok(head) = raw::read_answer(&mut Cursor::new(head), head.len()) else { return };
        let is_stream = head.header("Content-Type").is_some_and(|kind| kind.starts_with("text/event-stream"));
        let length = head.header("Content-Length").and_then(|text| text.parse::<usize>().ok());
        if head.status == 200 && (is_stream || length.is_some_and(|length| length > self.most)) {
            self.why = Some(Not::Private(if is_stream { Why::Stream } else { Why::TooLarge }));
        }
    }
}

impl Write for Capped {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.why.is_none() {
            self.bytes.extend_from_slice(buf);
            if !self.judged {
                self.judge();
            }
            if self.why.is_none() && self.bytes.len() > self.most.saturating_add(MOST_HEAD) {
                self.why = Some(Not::Private(Why::TooLarge));
            }
        }
        // The rest is not read: the connection to the runner ends.
        if self.why.is_some() { Err(io::ErrorKind::FileTooLarge.into()) } else { Ok(buf.len()) }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The answers that are kept for the app of a site: its own, or the ones of the site whose app it shows (`www.example.org` beside `example.org`).
fn answers_of(shared: &Shared) -> Vec<Arc<Answers>> {
    match (shared.relay().and_then(|relay| relay.answers()), shared.hub(), shared.app_name()) {
        (Some(own), ..) => vec![own],
        (None, Some(hub), Some(name)) => hub.answers_of(&name),
        _ => Vec::new(),
    }
}

/// How many questions of the pages of a site got no answer ([`crate::answers::Answers::missed`]).
fn missed(shared: &Shared) -> u64 {
    answers_of(shared).iter().map(|answers| answers.missed()).sum()
}

/// Whether the app of a site is without its database: on the server that runs it. The way to the database from any other one says nothing.
pub(crate) fn is_away(shared: &Shared) -> bool {
    if let (Some(hub), Some(name)) = (shared.hub(), shared.app_name()) {
        if let Place::There(id) = hub.place(&name) {
            return hub.is_away_there(&id, &name);
        }
    }
    answers_of(shared).iter().any(|answers| answers.is_down())
}

/// The answer to a visitor while the database of the site does not answer ([`crate::outage`]). Whoever is signed in gets the page of everybody: his own
/// cannot be made. `may` counts a page that the app has to make of the answers that are kept.
fn in_outage(claim: &Claim, site: &Arc<Site>, head: &[u8], private: bool, secure: bool, sent: &Sent, may: &dyn Fn() -> May, now: u64) -> http::Response {
    let kept = &claim.shared.kept;
    let language = claim.request.header("Accept-Language");
    let head_only = claim.request.method == "HEAD";
    let copy = Ask::read(head).filter(|_| !private).and_then(|ask| {
        let ask = Ask { cookie: "", ..ask };
        let id = kept::serve::page_of(kept, site, &ask, secure, now)?;
        let own = OwnApp::new(&claim.shared, claim.socket.clone(), claim.hub.clone());
        if kept.copy_of(&id, &ask).is_none() {
            match may() {
                May::Pass(_) => {}
                May::Wait(_) => return None,
            }
        }
        match kept::serve::first(kept, &own, &id, &ask, None, wait_of(site), kept.times(now)) {
            Found::Copy { copy, .. } if !copy.parts.no_plain => Some(copy),
            _ => None,
        }
    });
    let headers = |copy: &kept::copy::Copy| copy.parts.headers.iter().chain(&copy.parts.added).cloned().collect::<Vec<_>>();
    copy.and_then(|copy| outage::copy(&copy.parts.plain, &copy.parts.content_type, &headers(&copy), language, head_only, now))
        .unwrap_or_else(|| outage::refusal(language, sent, head_only, now))
}

/// The app of a site, asked by the server itself for the pages that it keeps ([`crate::kept`]).
pub(crate) struct OwnApp {
    shared: Arc<Shared>,
    socket: PathBuf,
    /// The other servers of the network, when there are any.
    hub: Option<Arc<Hub>>,
    pages: Pages,
}

/// Where the pages of the app may come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pages {
    /// From another server too, when it has one.
    Anywhere,
    /// Another server asks: it gets a page that is made here, and the question goes no further.
    HereOnly,
}

impl OwnApp {
    fn new(shared: &Arc<Shared>, socket: PathBuf, hub: Option<Arc<Hub>>) -> OwnApp {
        OwnApp { shared: Arc::clone(shared), socket, hub, pages: Pages::Anywhere }
    }

    /// For the question of another server.
    pub(crate) fn alone(hub: &Arc<Hub>, shared: &Arc<Shared>) -> OwnApp {
        OwnApp { shared: Arc::clone(shared), socket: hub.runner().to_path_buf(), hub: Some(Arc::clone(hub)), pages: Pages::HereOnly }
    }

    /// The name that the changes of the site have.
    fn name(&self) -> String {
        self.shared.app_name().unwrap_or_else(|| self.shared.kept.host().to_string())
    }
}

impl Network for OwnApp {
    fn ask(&self, wanted: &Wanted<'_>) -> Asked {
        match (&self.hub, self.shared.get()) {
            (Some(hub), Some(site)) if site.root == wanted.id.root => hub.ask_for_page(&self.shared.kept.host(), &self.name(), &site, wanted),
            _ => Asked::Nobody,
        }
    }

    fn judge(&self, text: &str, seen: &Seen) -> Holds {
        self.hub.as_ref().map_or(Holds::Unsure, |hub| hub.of_changes(|changes| changes.judge(seen, &self.name(), Of::Page(text))))
    }
}

impl App for OwnApp {
    fn network(&self) -> Option<&dyn Network> {
        match (self.pages, self.hub.as_ref()?.network_pages()) {
            (Pages::Anywhere, NetworkPages::Shared) => Some(self),
            (Pages::HereOnly, _) | (Pages::Anywhere, NetworkPages::Own) => None,
        }
    }

    fn is_page(&self, site: &Arc<Site>, text: &str) -> bool {
        has_app(site) && http::parse(format!("GET {text} HTTP/1.1\r\nHost: x").as_bytes()).is_ok_and(|probe| for_the_app(site, &probe, true, || false))
    }

    fn ask(&self, site: &Arc<Site>, request: &raw::Request, secure: bool, most: usize) -> Answer {
        let own = host_of(site);
        let Some(host) = self.shared.app_name().or_else(|| own.clone()) else { return Answer::default() };
        let mut added: Vec<(String, String)> = site.always().to_vec();
        added.extend(crate::webclient::head_lines(site).into_iter().map(|(name, value)| (name.to_string(), value)));
        let now = crate::clock::now();
        let stands = stands_now(&self.shared, site, now);
        let version = match asks(&self.shared, site, stands, now) {
            // It is named: the runner may still have the one before, and its page would be kept as one of this version.
            Asks::Live if own.as_deref() == Some(host.as_str()) => Some(site.version),
            // The app of another site has numbers of its own.
            Asks::Live => None,
            Asks::Version(version) => Some(version),
            Asks::Nobody => return Answer::default(),
        };
        let passed = Passed { site: &host, version, peer: NOBODY, https: secure, body_cap: 0, wait: wait_of(site), add_headers: &added, error_page: None, ahead: None, patient: false };
        let mut answer = Capped { bytes: Vec::new(), most, judged: false, why: None };
        let missed = missed(&self.shared);
        let began = Instant::now();
        let Ran { relayed, same } = run_app(self.hub.as_ref(), &self.socket, site, stands, request, false, &mut io::empty(), &mut answer, &passed);
        let why = answer.why.take();
        if missed != self::missed(&self.shared) {
            // A question of the page got no answer: whatever the app made of that, a part is missing or wrong.
            return Answer { whole: false, by: By::Runner, bytes: Vec::new(), added, why };
        }
        // The page of another version is none of this one, whoever answered.
        let by = if why.is_none() && is_over_time(&relayed, began.elapsed(), site) {
            By::OverTime
        } else if relayed.refused || !same || (version.is_some() && !is_of(&relayed, site.version)) {
            By::Runner
        } else {
            By::App
        };
        Answer { whole: relayed.whole && why.is_none() && !answer.bytes.is_empty(), by, bytes: if why.is_some() { Vec::new() } else { answer.bytes }, added, why }
    }
}

/// What the renderer of the pages needs to know of the sites of this proxy.
pub struct Here {
    proxy: Store,
    /// The port of the HTTPS listener, when there is one, and the one of the plain listener.
    https_port: Option<u16>,
    port: u16,
}

impl Here {
    #[must_use]
    pub fn new(store: &Store, config: &Config) -> Here {
        Here { proxy: store.clone(), https_port: config.https.as_ref().map(|https| https.port), port: config.port }
    }
}

impl Around for Here {
    fn app(&self, _host: &str, shared: &Arc<Shared>) -> Option<Arc<dyn App>> {
        Some(Arc::new(OwnApp::new(shared, socket_for(self.proxy.proxy_root()), shared.hub().cloned())))
    }

    fn folder(&self, host: &str) -> Option<PathBuf> {
        self.proxy.site(host).ok().map(|store| store.root().to_path_buf())
    }

    fn door(&self, host: &str) -> (bool, u16) {
        match self.https_port {
            Some(port) if self.proxy.site(host).is_ok_and(|store| store.bundle_file().is_file()) => (true, port),
            _ => (false, self.port),
        }
    }
}

/// Whether an app can be started on this server: the socket of the runner is there.
#[must_use]
pub fn has_runner(store: &Store) -> bool {
    fs::metadata(socket_for(store.proxy_root())).is_ok()
}

/// The cookie of a visitor who has just changed something: for a minute he is answered by the app and not from memory, so he sees what he
/// did, while the pages are made again for the others.
pub static FRESH_COOKIE: &str = "azp-fresh";
const FRESH_SECONDS: u64 = 60;

/// Puts a header line behind the status line of an answer.
fn with_line(answer: &[u8], line: &str) -> Vec<u8> {
    let at = answer.windows(2).position(|window| window == b"\r\n").map_or(answer.len(), |at| at + 2);
    [&answer[..at], line.as_bytes(), &answer[at..]].concat()
}

/// The head of a kept page for a visitor whom a rollout or a preview gave this version: private to him for every cache, with his cookies.
fn for_one_visitor(head: &[u8], cookies: &[String]) -> Vec<u8> {
    let mut out = String::with_capacity(head.len() + 128);
    for line in String::from_utf8_lossy(head).split_inclusive("\r\n").filter(|line| *line != "\r\n") {
        match line.split_once(": ") {
            Some((name, value)) if name.eq_ignore_ascii_case("cache-control") => {
                let rest: Vec<&str> = value.trim().split(',').map(str::trim).filter(|word| !matches!(*word, "public" | "private")).collect();
                out.push_str(&format!("Cache-Control: private, {}\r\n", rest.join(", ")));
            }
            _ => out.push_str(line),
        }
    }
    out.push_str("Vary: Cookie\r\n");
    cookies.iter().for_each(|cookie| out.push_str(&format!("Set-Cookie: {cookie}\r\n")));
    out.push_str("\r\n");
    out.into_bytes()
}

/// A request that goes to an app.
pub struct Claim {
    pub(crate) shared: Arc<Shared>,
    /// The socket of the runner of this proxy.
    socket: PathBuf,
    pub(crate) request: raw::Request,
    /// The request as the gate of the sign-in reads it, and the headers it looks at.
    pub(crate) probe: http::Request,
    pub(crate) extras: http::Extras,
    /// The version this visitor is given (the live one, the new one of a share, the one of a preview link), the `Set-Cookie` lines that go
    /// with it, and whether the answer is private to the visitor.
    site: Arc<Site>,
    stands: Stands,
    cookies: Vec<String>,
    between: bool,
    /// The other servers of the network, when there are any.
    hub: Option<Arc<Hub>>,
}

/// How a version stands at `now`. The one that is made ready to go live is one of the site, and one that has just left is not passed off as one.
fn stands_now(shared: &Shared, site: &Site, now: u64) -> Stands {
    let is_next = || shared.kept.next().is_some_and(|(next, _)| next.version == site.version);
    shared.on_show().stands(site.version, now).unwrap_or_else(|| if is_next() { Stands::OnSite } else { Stands::Preview })
}

/// Has the app answer a request: on this server, or on another one of its network ([`crate::peers::pass`]).
#[allow(clippy::too_many_arguments)]
fn run_app<R: io::BufRead>(hub: Option<&Arc<Hub>>, socket: &Path, site: &Site, stands: Stands, request: &raw::Request, signed_in: bool, reader: &mut R, writer: &mut dyn Write, passed: &Passed<'_>) -> Ran {
    match hub.filter(|hub| hub.decides(passed.site)) {
        Some(hub) => pass::run(&pass::Work { hub, app: passed.site, version: site.version, stands, root: site.root, request, signed_in, visit: passed }, reader, writer),
        None => {
            let _running = hub.map(|hub| hub.begin(passed.site));
            let whose = hub.map(|hub| hub.whose(passed.site, request, passed.peer));
            let mut writer = Heard::new(writer, whose.as_ref());
            // A page that is made ahead of the visitors (`peer` is nobody) comes again by itself.
            let passed = Passed { ahead: whose.as_ref().and_then(Whose::name), patient: passed.peer != NOBODY, ..*passed };
            Ran { relayed: bridge::relay(&Link::new(socket.to_path_buf()), request, reader, &mut writer, &passed), same: true }
        }
    }
}

/// Whether the request in `head` is for the app of a site: the site is the one the host (or, over TLS, the name of the handshake) names,
/// it has an app, and the path is no file that the proxy gives itself (`[[routes.static]]` from the tree, or a path that is denied or
/// redirected; a path of `preview_only` is one for a visitor with a preview link only). `None` for everything else, which the proxy
/// answers as it always did.
#[must_use]
pub fn claims(head: &[u8], mode: &Mode, sites: &Sites, server_name: Option<&str>, address: Option<IpAddr>, now: u64) -> Option<Claim> {
    if matches!(mode, Mode::Redirect { .. }) {
        return None;
    }
    // The head that the listener keeps ends before its blank line. The reader of azrun reads up to that line, so it is put back.
    let mut text = head.to_vec();
    text.extend_from_slice(b"\r\n\r\n");
    let mut request = raw::read_request(&mut Cursor::new(text), head.len().saturating_add(4)).ok()?;
    // The address is judged up to a `#`, which no browser sends, so nothing behind one is passed on: a router may read it as part of the path.
    let hash = request.target.find('#');
    if let Some(at) = hash {
        request.target.truncate(at);
    }
    // The path is judged with one slash at its start, so it is passed on with one: a router that takes the address apart reads `//x/members`
    // as the host x.
    let doubled = request.target.starts_with("//");
    if doubled {
        request.target = format!("/{}", request.target.trim_start_matches('/'));
    }
    let host = request.header("Host")?.split(':').next()?.to_ascii_lowercase();
    let shared = match mode {
        Mode::Tls { .. } => {
            let name = server_name?;
            if host != name {
                return None;
            }
            sites.get(name)?
        }
        _ => match sites.route_plain(Some(host.as_str())) {
            Route::Site(shared) => shared,
            _ => return None,
        },
    };
    // The path as the proxy reads it for a file, decoded and made plain: the request is asked as a GET for that (a head, as `read_head`
    // keeps it, ends before its blank line).
    let mut probe = http::parse(format!("GET {} HTTP/1.1\r\nHost: {host}", request.target).as_bytes()).ok()?;
    if doubled {
        // The gate of the sign-in is asked about the path as the visitor sent it.
        probe.sent.insert(0, '/');
    }
    // The folder of the proxy is no path of an app, however it is written: the list of statements would be a file for its router.
    if crate::relay::route::is_own(&probe.path) {
        return None;
    }
    if hash.is_some() {
        probe.sent.push('#');
    }
    // The version comes first, as `serve` answers with it: a share or a preview may have an app while the live version is plain pages, and rules
    // of its own.
    let extras = http::extras(head);
    let visit = Visit { address, extras: &extras, secure: mode.is_tls() };
    let Chosen::Serve { site: Some(site), cookies, between, .. } = rollout::choose(&shared, &probe, &visit, now) else { return None };
    site.meta.as_ref()?.run.as_ref()?;
    let file_method = matches!(request.method.as_str(), "GET" | "HEAD");
    // The cookies are read as `choose` reads them: all headers together.
    if !for_the_app(&site, &probe, file_method, || rollout::holds_preview(&shared, extras.cookie.as_deref(), now)) {
        return None;
    }
    // The session is between the visitor and the proxy: the app does not get it.
    crate::visitor::front::without_own_cookies(&mut request.headers);
    let socket = sites.runner().map_or_else(|| socket_for(Path::new(DEFAULT_ROOT)), Path::to_path_buf);
    let stands = stands_now(&shared, &site, now);
    Some(Claim { shared, socket, request, probe, extras, site, stands, cookies, between, hub: sites.hub().cloned() })
}

/// Whether `probe` goes to the app of `live`: no path that is denied or redirected, and for a `GET` or `HEAD` (`file_method`) no file that
/// the proxy gives itself ([`Site::gives`]). A path of `preview_only` goes to the app for a visitor who holds a preview
/// link that is still on (`preview`); everybody else gets the 403.
fn for_the_app(live: &Site, probe: &http::Request, file_method: bool, preview: impl FnOnce() -> bool) -> bool {
    if live.meta.is_none() || crate::webclient::is_own(&probe.path) {
        return false;
    }
    match live.route(&probe.path, probe.query.as_deref()) {
        FileRoute::Denied(_) => live.preview_only(&probe.path) && preview(),
        FileRoute::Redirect { .. } => false,
        FileRoute::File { file, .. } | FileRoute::MissingFile(Some(file)) if file_method && live.gives(&probe.path, file) => false,
        FileRoute::File { .. } | FileRoute::MissingFile(_) | FileRoute::Missing => true,
    }
}

/// The wire seen from the two sides of the relay, one after the other: the reader and the writer both borrow it for the length of one call.
struct WireReader<'a, 'b> {
    wire: &'a RefCell<&'b mut Wire>,
    seconds: u64,
}

impl Read for WireReader<'_, '_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.wire.borrow_mut().read_by(buf, Instant::now() + Duration::from_secs(self.seconds))
    }
}

struct WireWriter<'a, 'b> {
    wire: &'a RefCell<&'b mut Wire>,
}

impl Write for WireWriter<'_, '_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.wire.borrow_mut().write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.wire.borrow_mut().flush()
    }
}

/// The page that the site shows when its app cannot answer (`error_503` of its routes), when the version keeps it in memory.
fn error_page(site: &Site) -> Option<Arc<[u8]>> {
    let meta = site.meta.as_ref()?;
    let file = site.get(meta.routes.error_503.as_deref()?.trim_start_matches('/')).filter(|file| !runs_as_code(&file.path))?;
    site.pinned(file).identity.clone()
}

/// Whether the answer comes from `version`. While a new version starts, the one before answers for the live site, and its page is not kept as one of
/// the new version. A runner of an earlier version does not say.
fn is_of(relayed: &bridge::Relayed, version: u64) -> bool {
    relayed.version.is_none_or(|from| from == version)
}

/// Whose failure an answer of the runner is. A request whose body did not come to its end was broken off by the visitor, or never reached
/// the runner: no version is at fault.
fn fault_of(relayed: &bridge::Relayed) -> Fault {
    match (relayed.status >= 500, relayed.body_read, relayed.refused) {
        (_, true, true) => Fault::Runner,
        (true, true, false) => Fault::Version,
        _ => Fault::None,
    }
}

/// Which version of its app answers a visitor of a site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asks {
    /// Whichever is live.
    Live,
    Version(u64),
    /// None: the app has no such preview, and who follows a preview link must not get into the live one.
    Nobody,
}

/// The app may be the one of another site (`www.example.org` beside `example.org`), whose numbers are its own. It is asked for `site` only when it
/// has the same files under this number and shows them in the same way: else a customer of this site would get into somebody's preview there.
fn asks(shared: &Shared, site: &Site, stands: Stands, now: u64) -> Asks {
    let of_live = |live: Option<Arc<Site>>| if live.is_some_and(|live| live.version == site.version) { Asks::Live } else { Asks::Version(site.version) };
    let there = match shared.app_of() {
        WhoseApp::Own => return of_live(shared.get()),
        WhoseApp::Other(other) => {
            let has = other.held().iter().any(|one| one.version == site.version && one.root == site.root);
            let there = other.on_show().stands(site.version, now).filter(|_| has);
            if (there, stands) == (Some(Stands::OnSite), Stands::OnSite) {
                return of_live(other.get());
            }
            there
        }
        WhoseApp::NotHere => None,
    };
    match (stands, there) {
        (Stands::OnSite, Some(Stands::OnSite | Stands::Preview) | None) => Asks::Live,
        (Stands::Preview, Some(Stands::Preview)) => Asks::Version(site.version),
        (Stands::Preview, Some(Stands::OnSite) | None) => Asks::Nobody,
    }
}

/// What is left to do for a visitor whom the kept pages did not answer.
enum Next {
    Ask,
    /// The app was asked for this page already, and its time was over.
    SayOverTime,
}

/// Passes the request of a claim to the runner and writes the answer. `rest` is what the client sent after the head (the start of its body),
/// `read_seconds` how long the proxy waits for the client for each part of the body. The version that answers is the one of the claim. Returns whether
/// the answer came to its end: the connection of one that did not is broken off.
pub(crate) fn serve(claim: &Claim, head: &[u8], rest: Vec<u8>, wire: &mut Wire, address: Option<IpAddr>, secure: bool, read_seconds: u64, now: u64) -> bool {
    claim.shared.touch(now);
    let started = Instant::now();
    // Who may see it is asked here, where the request is passed on, about the very request that the app gets.
    let private = match crate::visitor::front::guard(&claim.shared, &claim.probe, &claim.request.method, &claim.extras, now) {
        crate::visitor::front::Guard::Open => false,
        crate::visitor::front::Guard::Private => true,
        crate::visitor::front::Guard::Refused(mut response) => {
            if secure && claim.shared.get().is_some_and(|live| crate::certs::vouched(live.dir())) {
                http::add_hsts(&mut response);
            }
            numbers::of_app(claim, address, response.status, None, 0, started.elapsed(), numbers::Made::Before);
            let _ = http::write_response(wire, &response, None);
            return true;
        }
    };
    // [`claims`] chose the version and asked its rules, so nothing here chooses again: a share that moves between the two is no way round them.
    let (site, cookies, between) = (Arc::clone(&claim.site), claim.cookies.clone(), claim.between);
    let Some(run) = site.meta.as_ref().and_then(|meta| meta.run.as_ref()) else { return true };
    let Some(host) = claim.shared.app_name().or_else(|| host_of(&site)) else { return true };
    let refuse = |mut response: http::Response, way: Way, wire: &mut Wire| {
        if secure && crate::certs::vouched(site.dir()) {
            http::add_hsts(&mut response);
        }
        claim.shared.traffic.count(site.version, response.status, started.elapsed(), way, Fault::None, address);
        numbers::of_app(claim, address, response.status, None, 0, started.elapsed(), numbers::Made::Before);
        // What the visitor still sends is not read: the connection ends.
        let _ = http::write_response(wire, &response, None);
        true
    };
    let too_often = |wait: u64| rates::refuse(&claim.shared, wait, claim.request.header("Accept-Language"), claim.request.method == "HEAD", now);
    let ask_limits = |at: At| rates::ask(&claim.shared, &site, at, &Call { method: &claim.request.method, path: &claim.probe.path, address });
    match ask_limits(At::Door) {
        May::Pass(_) => {}
        May::Wait(wait) => return refuse(too_often(wait), Way::File, wire),
    }
    if claim.shared.kept.is_down() || is_away(&claim.shared) {
        let cell = RefCell::new(&mut *wire);
        let sent = Sent::unasked(&claim.request, secure, &mut Cursor::new(rest).chain(WireReader { wire: &cell, seconds: read_seconds }));
        return refuse(in_outage(claim, &site, head, private, secure, &sent, &|| ask_limits(At::App), now), Way::Cache, wire);
    }
    let count = |version: u64, status: u16, way: Way, fault: Fault| claim.shared.traffic.count(version, status, started.elapsed(), way, fault, address);
    // Counted before the app is asked, so that many requests at once do not slip through.
    let may = ask_limits(At::App);
    // A page for everybody: from memory, or by the one render that all who ask for it wait for. What a visitor sees because he has signed in is
    // neither: he asks the app himself, and nothing of it is kept.
    let kept = &claim.shared.kept;
    let hsts = secure && crate::certs::vouched(site.dir());
    let visitor = kept.visitor(address);
    let page = Ask::read(head).filter(|_| !private).and_then(|ask| Some((ask, kept::serve::page_for(kept, &site, &ask, secure, visitor, now)?)));
    let asked = page.is_some();
    let mut next = Next::Ask;
    if let Some((ask, id)) = page {
        let own = OwnApp::new(&claim.shared, claim.socket.clone(), claim.hub.clone());
        let before = missed(&claim.shared);
        let found = match &may {
            May::Pass(_) => kept::serve::first(kept, &own, &id, &ask, visitor, wait_of(&site), kept.times(now)),
            // What is there he gets all the same: it costs the app nothing.
            May::Wait(_) => kept.copy_of(&id, &ask).map_or(Found::Ask, |copy| Found::Copy { copy, made: false }),
        };
        match found {
            Found::Copy { copy, made } => {
                if let (May::Pass(counted), false) = (&may, made) {
                    claim.shared.rates().give_back(counted);
                }
                count(site.version, 200, if made { Way::App { asked } } else { Way::Cache }, Fault::None);
                let took = started.elapsed();
                let mut out = Vec::new();
                let body = copy.answer(&ask, &DateLine::at(now), false, hsts, &mut out);
                let status = if body.is_some() || !copy.is_known(&ask) { 200 } else { 304 };
                numbers::of_app(claim, address, status, Some(&copy.parts.content_type), body.map_or(0, |body| body.len() as u64), took, if made { numbers::Made::Server } else { numbers::Made::Before });
                if between || !cookies.is_empty() {
                    out = for_one_visitor(&out, &cookies);
                }
                out.extend_from_slice(body.map_or(&[][..], |body| body));
                let _ = wire.write_all(&out).and_then(|()| wire.flush());
                return true;
            }
            Found::Bytes(answer) if !between => {
                let status = std::str::from_utf8(answer.get(9..12).unwrap_or(b"502")).ok().and_then(|text| text.parse().ok()).unwrap_or(502);
                count(site.version, status, Way::App { asked }, if status >= 500 { Fault::Version } else { Fault::None });
                let bytes = if ask.head_only { 0 } else { kept::copy::body_of(&answer).map_or(0, |(_, body)| body.len() as u64) };
                numbers::of_app(claim, address, status, numbers::look::kind_of(&answer), bytes, started.elapsed(), numbers::Made::Server);
                let answer = if ask.head_only { kept::copy::body_of(&answer).map_or(&answer[..], |(head, _)| head) } else { &answer[..] };
                let line = format!("Strict-Transport-Security: max-age={}\r\n", http::HSTS_SECONDS);
                let _ = wire.write_all(&with_line(answer, if hsts { &line } else { "" })).and_then(|()| wire.flush());
                return true;
            }
            // The database went away a moment ago, and nobody knows it yet: what the app would say to a stranger now is no page of the site.
            _ if missed(&claim.shared) != before => return refuse(outage::refusal(claim.request.header("Accept-Language"), &Sent::Nothing, ask.head_only, now), Way::Cache, wire),
            Found::OverTime => next = Next::SayOverTime,
            Found::Bytes(_) | Found::Ask => {}
        }
    }
    let counted = match may {
        May::Pass(counted) => counted,
        May::Wait(wait) => return refuse(too_often(wait), Way::File, wire),
    };
    let mut added: Vec<(String, String)> = site.always().to_vec();
    added.extend(crate::webclient::head_lines(&site).into_iter().map(|(name, value)| (name.to_string(), value)));
    added.extend(cookies.into_iter().map(|cookie| ("Set-Cookie".to_string(), cookie)));
    if kept::changes(&claim.request.method) && kept.rules(&site.root).is_some() {
        added.push(("Set-Cookie".to_string(), format!("{FRESH_COOKIE}=1; Max-Age={FRESH_SECONDS}; Path=/; HttpOnly; SameSite=Lax{}", if secure { "; Secure" } else { "" })));
    }
    if between || private {
        added.push(("Vary".to_string(), "Cookie".to_string()));
    }
    if private {
        added.push(("Cache-Control".to_string(), "private, no-cache".to_string()));
    }
    if hsts {
        added.push(("Strict-Transport-Security".to_string(), format!("max-age={}", http::HSTS_SECONDS)));
    }
    let page = error_page(&site);
    let asks = asks(&claim.shared, &site, claim.stands, now);
    let passed = Passed {
        site: &host,
        version: match asks {
            Asks::Version(version) => Some(version),
            Asks::Live | Asks::Nobody => None,
        },
        peer: address.unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST)),
        https: secure,
        body_cap: run.limits.body_mb.saturating_mul(1024 * 1024),
        wait: Duration::from_secs(run.limits.request_seconds.saturating_add(5)),
        add_headers: &added,
        error_page: page.as_deref(),
        ahead: None,
        patient: false,
    };
    let cell = RefCell::new(&mut *wire);
    let mut reader = BufReader::new(Cursor::new(rest).chain(WireReader { wire: &cell, seconds: read_seconds }));
    let mut writer = numbers::look::Look::new(WireWriter { wire: &cell }, started);
    let mut outlet = outage::Outlet::new(&mut writer, &claim.request, &added, || missed(&claim.shared));
    let Ran { relayed, same } = match (next, asks) {
        (Next::Ask, Asks::Nobody) => Ran { relayed: bridge::refuse_visitor(&mut outlet, 503, "the app of this site has no preview of this version", None, &passed), same: true },
        (Next::Ask, Asks::Live | Asks::Version(_)) => run_app(claim.hub.as_ref(), &claim.socket, &site, claim.stands, &claim.request, private, &mut reader, &mut outlet, &passed),
        // The runner had the whole request, for the page of everybody.
        (Next::SayOverTime, Asks::Live | Asks::Version(_) | Asks::Nobody) => Ran { relayed: bridge::Relayed { body_read: true, ..bridge::refuse_visitor(&mut outlet, 504, "the app did not answer in time", Some(30), &passed) }, same: true },
    };
    // No version is at fault when the database went, on this server or on the one that ran the app.
    let fault = if same && !is_away(&claim.shared) { fault_of(&relayed) } else { Fault::None };
    let relayed = outlet.end(relayed);
    // What the proxy refused by itself (a body that is too large, an app that starts) is no answer of the app.
    let way = if relayed.refused { Way::File } else { Way::App { asked } };
    count(relayed.version.unwrap_or(site.version), relayed.status, way, fault);
    numbers::of_app(claim, address, relayed.status, writer.kind(), relayed.bytes, writer.made_in(), if relayed.refused { numbers::Made::Before } else { numbers::Made::Server });
    // The runner gives a picture that somebody uploaded without asking the app. Only the runner knows that: where there is no such file, the app
    // answers at that address, and that counts.
    match (relayed.content, relayed.refused) {
        (bridge::Content::Folder, false) => claim.shared.rates().give_back(&counted),
        (bridge::Content::Folder, true) | (bridge::Content::Made, _) => {}
    }
    if kept::changes(&claim.request.method) && relayed.status < 400 && !relayed.refused {
        kept.changed();
    }
    relayed.whole
}

/// How a path stands in the version of a site that is to run a request for another server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    Open,
    /// The version keeps the path from visitors.
    Denied,
    /// This server shows no such version to anybody (any more), or only to others: the preview of a version answers no visitor of the site, and
    /// the site nobody who tries a preview, or the mails of the one would go where the ones of the other belong.
    NoVersion,
}

/// `signed_in` says that the other server let the visitor in as somebody who may see the path. Without it the sign-in settings of this server
/// are asked for a stranger: the settings of the other one may be older, or missing.
///
/// How the path of `request` stands in the version that is asked for of the site of `shared`. A server that passed the request
/// looked at its own version, which may be another one. A path of `preview_only` is open to a visitor with a preview link.
#[must_use]
pub fn reach(shared: &Shared, asked: pass::Which, request: &raw::Request, signed_in: bool, now: u64) -> Reach {
    let picture = shared.picture();
    // In the order of [`crate::server::OnShow::stands`]: a version of the site is none of a preview, though a link names it.
    let mut all: Vec<(Arc<Site>, Stands)> = shared.get().into_iter().map(|site| (site, Stands::OnSite)).collect();
    all.extend(picture.split.iter().flat_map(|split| [&split.new, &split.old]).map(|site| (Arc::clone(site), Stands::OnSite)));
    all.extend(picture.previews.iter().filter(|preview| preview.until > now).map(|preview| (Arc::clone(&preview.site), Stands::Preview)));
    let Some((site, stands)) = all.iter().find(|(site, _)| asked.number().is_none_or(|version| site.version == version)) else { return Reach::NoVersion };
    match (asked, stands) {
        (pass::Which::Live | pass::Which::OnSite(_), Stands::OnSite) | (pass::Which::Preview(_), Stands::Preview) => {}
        (pass::Which::Live | pass::Which::OnSite(_), Stands::Preview) | (pass::Which::Preview(_), Stands::OnSite) => return Reach::NoVersion,
    }
    let Ok(probe) = http::parse(format!("GET {} HTTP/1.1\r\nHost: x", request.target).as_bytes()) else { return Reach::Denied };
    if !signed_in && matches!(crate::visitor::front::guard(shared, &probe, &request.method, &http::Extras::default(), now), crate::visitor::front::Guard::Refused(_)) {
        return Reach::Denied;
    }
    let denied = matches!(site.route(&probe.path, probe.query.as_deref()), FileRoute::Denied(_));
    if denied && !(site.preview_only(&probe.path) && rollout::holds_preview(shared, request.header("Cookie"), now)) {
        Reach::Denied
    } else {
        Reach::Open
    }
}

#[cfg(test)]
#[path = "app_test.rs"]
mod tests;
