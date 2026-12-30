//! What a server knows of the runner of its apps without giving it anything to do: whether there is one, where its socket and its files are, and
//! what it says about itself, about the memory and about each site. The program on the server asks; AzWorkspace reads the same words.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use azrun::{
    network::{self, Network},
    unit::Names,
    words::{Kept, Standing},
};

use crate::{config::DEFAULT_ROOT, store::Store};

/// The names of the runner that goes with the proxy whose state folder is `root`: the default one, or the instance of the folder
/// `/var/lib/azproxy-NAME`. `None` for any other folder.
pub(crate) fn names_of(root: &Path) -> Option<Names> {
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

/// Whether the runner of this proxy has a home on this server: then its apps may have files here, also while it does not run.
pub(crate) fn runner_was_here(root: &Path) -> bool {
    names_of(root).is_some_and(|names| Path::new(&names.home()).exists())
}

/// The network that the runner is asked about for `store`: the one whose folder the store is in. A copy of a site from an earlier network has a store in the
/// folder of that one, so its app never meets the files of the copy of now.
#[must_use]
pub fn network_of(store: &Store) -> Network {
    // Only the one folder of a test has no name.
    store.room_name().map_or_else(|| Network::of_none(&[0; 16], 1), crate::store::rooms::RoomName::for_the_runner)
}

/// The way to the runner of this proxy, for the sites of the network that `store` is in.
#[cfg(feature = "server")]
#[must_use]
pub fn link(store: &Store) -> azrun::bridge::Link {
    azrun::bridge::Link::new(socket_for(store.base_root()), network_of(store))
}

/// Where the runner whose home is `home` keeps the files of the network that `store` is in.
#[must_use]
pub fn home_in(home: &Path, store: &Store) -> PathBuf {
    home.join(network::FOLDER).join(network_of(store).as_str())
}

/// Whether the runner of this proxy may have files of an app in the network of `store`, also while it does not run.
pub(crate) fn may_have_files(store: &Store) -> bool {
    names_of(store.base_root()).is_some_and(|names| has_folders(&home_in(Path::new(&names.home()), store)))
}

/// Whether the home of a network has a folder of an app. One that is empty has none; one that cannot be read may have.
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

/// What the runner says about itself and its apps in the network of `store`, within two seconds.
#[cfg(feature = "server")]
fn state_for(store: &Store) -> Result<serde_json::Value, String> {
    link(store).state_within(std::time::Duration::from_secs(2))
}

/// The program of a desktop has no way to a runner.
#[cfg(not(feature = "server"))]
fn state_for(_: &Store) -> Result<serde_json::Value, String> {
    Err("this build of azproxy cannot ask it".to_string())
}

/// The sentence for a proxy that has no runner, or has one that this user cannot reach; `None` when the socket of the runner can be
/// seen.
#[must_use]
pub fn missing_runner(store: &Store) -> Option<String> {
    let root = store.base_root();
    let socket = socket_for(root);
    match fs::metadata(&socket) {
        Ok(_) => None,
        // The other servers of its network run the app for it.
        Err(error) if error.kind() == io::ErrorKind::NotFound && crate::peers::has_others(store) => None,
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            let group = names_of(root).map_or_else(|| "azrun".to_string(), |names| names.user());
            Some(format!("the app runner is there, and this user cannot reach its socket at {}: add the user of the proxy to the group {group} (azproxy install --runner does it), then try again (sdt-kind-wasix)", socket.display()))
        }
        Err(_) => Some(format!("kind wasix needs the app runner, and this proxy has none (there is no socket at {}): put it on the server with azproxy install --runner (sdt-kind-wasix)", socket.display())),
    }
}

/// Whether an app can be started on this server: the socket of the runner is there.
#[must_use]
pub fn has_runner(store: &Store) -> bool {
    fs::metadata(socket_for(store.base_root())).is_ok()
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
            Kept::Files | Kept::FilesAndPorts | Kept::Profile => false,
            Kept::NotAsked | Kept::EngineOnly | Kept::EngineAgreed => true,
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

    /// Asks the runner of the proxy.
    pub fn ask(store: &Store) -> Told<T> {
        match socket_for(store.base_root()).try_exists() {
            Ok(false) => Told::NoRunner,
            Err(error) => Told::NoAnswer(error.to_string()),
            Ok(true) => state_for(store).map_or_else(Told::NoAnswer, |state| Told::read(&state)),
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

pub fn memory_of_runner(store: &Store) -> RunnerMemory {
    if !socket_for(store.base_root()).exists() {
        return RunnerMemory::NoRunner;
    }
    state_of_runner(store).as_ref().map_or(RunnerMemory::NoAnswer, runner_memory)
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

/// What the runner has for all sites in the network of `store`, for [`memory_of_site`]; `None` when it does not answer within two seconds.
#[must_use]
pub fn state_of_runner(store: &Store) -> Option<serde_json::Value> {
    state_for(store).ok()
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

#[cfg(test)]
#[path = "runner_says_test.rs"]
mod tests;
