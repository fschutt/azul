//! The sandboxes of the engine, seen from the runner.
//!
//! `azrun sandbox-host` is one process for each runtime (PHP is one), and one for each version whose site brings its own program ([`super::own`]). It
//! loads the engine and the compiled program once and then splits off a process for each sandbox ([`super::inside`]), so that a sandbox costs its own memory only. The runner speaks with it over its standard
//! input and output, one JSON object in each line:
//!
//! | Runner | Host |
//! |---|---|
//! | | `{"ready":true}` once the program is compiled and loaded |
//! | `{"start":ID,"tree":...,"guest":...,"words":[...],"doors":[...],"data_bytes":N,"threads":1}` | `{"started":ID,"pid":N}` |
//! | `{"kill":ID}` | `{"ended":ID,"how":"...","signal":N}`, also when a sandbox ends by itself; `null` for one that no signal ended |
//!
//! `data_bytes` is the most memory that the sandbox may have to write to, all in all, and `threads` is how many threads the host has: a process is split only while it
//! has one. The runner reads both in `/proc` ([`crate::room::holds`]), so that a host needs no file of `/proc`, where the other processes are.
//!
//! A new sandbox opens four connections to the socket of the runner and says its ID on each, which only the two of them know: the standard
//! input and output of the program (`i`), its error output (`e`), the way of the runner to the sandbox itself (`c`), which opens hosts
//! and sets the memory for the one call, and the one on which the sandbox asks for connections (`d`). Only a host and its sandboxes are heard there, and a host
//! that has too many connections on which nothing is said is ended ([`Arrivals`]).
//!
//! A package of the tools folder comes from the owner of the server, so one host serves all sites that chose it. The host with all its sandboxes is in a
//! control group with a memory cap ([`Caps::functions`], one cap for all hosts) from before its program begins, so the compiler has it too.

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    ffi::OsString,
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    num::NonZeroUsize,
    os::unix::{
        fs::{DirBuilderExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{channel, Receiver, Sender},
        Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak,
    },
    thread,
    time::{Duration, Instant},
};

use azlin_sdt::rng::{OsRng, Rng};
use azlin_syscalls::{Refused, Who};
use serde_json::{json, Value};

use super::{
    doors::Open,
    own::{self, Folder, Own, ProgramLimits},
    php_words,
    pool::{Cell, Ended, Later, NoStart, Start},
    set::{Function, FunctionSet, Runtime},
    turns::Turns,
};
use crate::{
    cap::{Caps, End, Group, Place},
    engine::{self, Landlock},
    logs::{redact, Logs},
    refusals::{Heard, Refusals},
    room::{self, Spent},
    sys,
    walls::Walls,
};

/// The first word of the command line that starts a host.
pub const HOST_COMMAND_WORD: &str = "sandbox-host";
/// The digits of an ID.
const ID_DIGITS: usize = 32;
/// The first time a program is compiled, which takes seconds; after that it is loaded.
const COMPILE_WAIT: Duration = Duration::from_secs(300);
/// How long a new sandbox may take to open its connections.
const ARRIVE_WAIT: Duration = Duration::from_secs(10);
/// How long a sandbox may take to open what a call needs.
const GRANT_WAIT: Duration = Duration::from_secs(2);
/// The bytes of a line of the error output.
const LINE_BYTES: u64 = 8 * 1024;
/// The most bytes of a line that a host says. The longest one has the reason of an end in it.
const MOST_WORDS: u64 = 16 * 1024;
/// The most connections of one host on which nobody has said an ID yet. A sandbox opens four and says it at once.
const MOST_ARRIVING: usize = 256;
/// The memory of the engine itself in a sandbox, beside the one of the program: the stacks of its threads and its tables.
const ENGINE_BYTES: u64 = 96 * 1024 * 1024;
/// What a call may take over the memory of its function before the system says no: buffers of the engine that grow with the work.
const SLACK_BYTES: u64 = 16 * 1024 * 1024;

pub(super) fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How the process of a sandbox stands.
#[derive(Default)]
struct Process {
    pid: Option<u32>,
    ended: Option<Ended>,
}

type Processes = Mutex<HashMap<String, Arc<Mutex<Process>>>>;

/// Who may open a connection to the socket for new sandboxes, and which IDs are waited for.
#[derive(Default)]
pub(super) struct Arrivals {
    awaited: Mutex<HashMap<String, Sender<(u8, UnixStream)>>>,
    /// The hosts that run, by the number of their process.
    hosts: Mutex<HashMap<u32, Known>>,
}

struct Known {
    host: Weak<Host>,
    arriving: usize,
}

/// Whose connection it is.
enum Comes {
    /// Of a host, or of a sandbox that it has split off.
    OfAHost(Arriving),
    /// Of any other process.
    Stranger,
    /// Of this host, which has too many already.
    TooMany(Weak<Host>),
}

/// A connection that counts for its host until its ID was read.
struct Arriving {
    arrivals: Arc<Arrivals>,
    host: u32,
}

impl Drop for Arriving {
    fn drop(&mut self) {
        if let Some(known) = locked(&self.arrivals.hosts).get_mut(&self.host) {
            known.arriving = known.arriving.saturating_sub(1);
        }
    }
}

impl Arrivals {
    /// `pids` are the process that has opened the connection, and its parent.
    fn comes(self: &Arc<Arrivals>, pids: [Option<u32>; 2]) -> Comes {
        let mut hosts = locked(&self.hosts);
        let Some(host) = pids.into_iter().flatten().find(|pid| hosts.contains_key(pid)) else { return Comes::Stranger };
        match hosts.get_mut(&host) {
            None => Comes::Stranger,
            Some(known) if known.arriving >= MOST_ARRIVING => Comes::TooMany(Weak::clone(&known.host)),
            Some(known) => {
                known.arriving += 1;
                Comes::OfAHost(Arriving { arrivals: Arc::clone(self), host })
            }
        }
    }

    /// Reads the ID on a new connection and gives it to the start that waits for it.
    fn hear(&self, mut stream: UnixStream) {
        let mut head = [0u8; ID_DIGITS + 1];
        if stream.set_read_timeout(Some(ARRIVE_WAIT)).is_err() || stream.read_exact(&mut head).is_err() || stream.set_read_timeout(None).is_err() {
            return;
        }
        let Ok(id) = std::str::from_utf8(&head[..ID_DIGITS]) else { return };
        let to = locked(&self.awaited).get(id).cloned();
        if let Some(to) = to {
            // drop: the start is over
            let _ = to.send((head[ID_DIGITS], stream));
        }
    }
}

/// The process at the other end of a connection, and its parent.
#[cfg(target_os = "linux")]
fn pids_of(stream: &UnixStream) -> [Option<u32>; 2] {
    let pid = rustix::net::sockopt::socket_peercred(stream).ok().and_then(|peer| u32::try_from(peer.pid.as_raw_nonzero().get()).ok());
    [pid, pid.and_then(room::parent)]
}

/// The engine runs on Linux only.
#[cfg(not(target_os = "linux"))]
fn pids_of(_stream: &UnixStream) -> [Option<u32>; 2] {
    [None, None]
}

/// A host that runs.
pub(super) struct Host {
    /// The way of the orders. The host ends when it is closed.
    commands: Mutex<Option<ChildStdin>>,
    /// No sandbox is started any more: the host ends after the last one.
    leaving: AtomicBool,
    processes: Processes,
    /// The number of the process, which is the parent of all its sandboxes.
    pid: u32,
    /// The control group of the host and all its sandboxes, or why there is none.
    place: Place,
    /// `None` until it is ready or has ended.
    state: Mutex<Option<Result<(), String>>>,
    changed: Condvar,
}

impl Host {
    fn send(&self, command: &Value) -> Result<(), String> {
        let mut line = command.to_string();
        line.push('\n');
        let mut commands = locked(&self.commands);
        let commands = commands.as_mut().ok_or("the engine of the sandboxes has ended with its version")?;
        commands.write_all(line.as_bytes()).map_err(|error| format!("the engine of the sandboxes is gone: {error}"))
    }

    /// Ends the host when its last sandbox is gone, which may be now.
    pub(super) fn leave(&self) {
        self.leaving.store(true, Ordering::SeqCst);
        self.one_less();
    }

    /// A sandbox may have been the last one.
    fn one_less(&self) {
        if self.leaving.load(Ordering::SeqCst) && locked(&self.processes).is_empty() {
            drop(locked(&self.commands).take());
        }
    }

    /// Ends the host with all its sandboxes, now.
    pub(super) fn end(&self) {
        if !self.gone() {
            sys::signal_group(self.pid, true);
        }
    }

    fn set(&self, state: Result<(), String>) {
        *locked(&self.state) = Some(state);
        self.changed.notify_all();
    }

    pub(super) fn gone(&self) -> bool {
        matches!(&*locked(&self.state), Some(Err(_)))
    }

    pub(super) fn wait_ready(&self, wait: Duration) -> Result<(), String> {
        let until = Instant::now() + wait;
        let mut state = locked(&self.state);
        loop {
            if let Some(found) = &*state {
                return found.clone();
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(format!("the engine of the sandboxes was not ready in {} seconds", wait.as_secs()));
            }
            state = self.changed.wait_timeout(state, left).unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    /// Reads what the host says until it ends, or until it says a line that no host says: whoever broke into it could fill the memory of the runner with one.
    fn listen(&self, from: impl Read) {
        let mut from = BufReader::new(from);
        let mut line = Vec::new();
        loop {
            line.clear();
            match (&mut from).take(MOST_WORDS).read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => return,
                Ok(_) if !line.ends_with(b"\n") => {
                    eprintln!("azrun: the engine of the sandboxes said a line of {} bytes without an end, and is ended", line.len());
                    return;
                }
                Ok(_) => {}
            }
            let Ok(value) = serde_json::from_slice::<Value>(&line) else { continue };
            let process = |key: &str| value.get(key).and_then(Value::as_str).and_then(|id| locked(&self.processes).get(id).map(Arc::clone));
            if value.get("ready").is_some() {
                self.set(Ok(()));
            } else if let Some(process) = process("started") {
                // A host that somebody broke into could name any process, and that one would be measured in the place of the sandbox.
                let pid = value.get("pid").and_then(Value::as_u64).and_then(|pid| u32::try_from(pid).ok()).filter(|pid| room::parent(*pid) == Some(self.pid));
                locked(&process).pid = pid;
                // When the memory of the machine ends, the kernel takes this process, and not the runner or an app of a site.
                if let Some(Err(error)) = pid.map(|pid| room::child_ends_first(pid, self.pid, room::Mark::OneOfSeveral)).filter(|_| cfg!(target_os = "linux")) {
                    eprintln!("azrun: a sandbox is not marked as the first that ends when the memory of the server runs out: {error}");
                }
                self.place.is_there();
            } else if value.get("ended").is_some() {
                // The system ends with signal 9, and a program of a site cannot do that. Each of its ends is taken off the count, also when nobody waits for
                // that sandbox any more.
                let by_the_system = value.get("signal").and_then(Value::as_i64) == Some(9);
                let for_memory = by_the_system.then(|| self.place.one_ended_for_memory()).flatten();
                if let Some(process) = process("ended") {
                    let how = || value.get("how").and_then(Value::as_str).unwrap_or("it ended").to_string();
                    locked(&process).ended = Some(match for_memory {
                        // Without caps nobody says why: the memory of the server may have run out because of others.
                        None if by_the_system => Ended::ByOthers(how()),
                        None => Ended::ByItself(how()),
                        // The cap that the program of this site has for itself.
                        Some(how @ End::OwnCap { .. }) => Ended::ByItself(how.to_string()),
                        Some(how @ (End::AppCap { .. } | End::FunctionsCap { .. } | End::AllAppsCap { .. } | End::ServerMemory | End::CauseNotRead(_) | End::Status(_) | End::NotKnown)) => Ended::ByOthers(how.to_string()),
                    });
                }
            }
        }
    }
}

/// Starts sandboxes under the engine.
pub struct Sandboxes {
    /// This program, which is started again as the host.
    pub(super) program: PathBuf,
    tools: PathBuf,
    cache: PathBuf,
    pub(super) socket: PathBuf,
    pub(super) arrivals: Arc<Arrivals>,
    /// The hosts of the packages.
    hosts: Mutex<BTreeMap<String, Arc<Host>>>,
    /// The programs that sites brought, by site and version, and the folder with a folder for each.
    own: Mutex<BTreeMap<(String, u64), Announced>>,
    own_folder: PathBuf,
    pub(super) turns: Turns,
    pub(super) limits: ProgramLimits,
    pub(super) caps: Arc<Caps>,
    pub(super) refusals: Arc<Refusals>,
    pub(super) landlock: Landlock,
}

/// The program that a version has now, and what was made for it.
struct Announced {
    tree: PathBuf,
    module: String,
    made: Option<Arc<Own>>,
}

impl Announced {
    /// The end of what was made for it.
    fn ends(self) -> Later {
        let made = self.made?;
        Some(Box::new(move || made.over()))
    }
}

/// How many programs of sites are compiled at the same moment, each with two threads: a small part of the processors, and never so many that together they
/// could take more than half of the memory for the functions of all sites (`all_mib`). On most servers it is one after the other.
fn turns_at_once(cores: usize, all_mib: u64, limits: &ProgramLimits) -> usize {
    let by_memory = usize::try_from(all_mib / 2 / (limits.compile_bytes >> 20).max(1)).unwrap_or(usize::MAX);
    (cores / 8).min(by_memory).clamp(1, 4)
}

fn turns(caps: &Caps, limits: &ProgramLimits) -> Turns {
    Turns::new(turns_at_once(thread::available_parallelism().map_or(1, NonZeroUsize::get), caps.functions_mib(), limits))
}

impl Sandboxes {
    /// Makes the folder and the socket for the sandboxes of a runner. `program` is azrun itself, `tools` and `cache` are the folders of
    /// [`engine::Engine::Wasmer`].
    ///
    /// # Errors
    ///
    /// A sentence for a folder, a file or a socket that cannot be made.
    pub fn new(home: &Path, program: PathBuf, tools: PathBuf, cache: PathBuf, caps: Arc<Caps>, refusals: Arc<Refusals>, landlock: Landlock) -> Result<Sandboxes, String> {
        let dir = home.join("sandbox");
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
        let socket = dir.join("s.sock");
        if socket.exists() {
            fs::remove_file(&socket).map_err(|error| format!("{}: {error}", socket.display()))?;
        }
        let listener = UnixListener::bind(&socket).map_err(|error| format!("{}: {error}", socket.display()))?;
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).map_err(|error| format!("{}: {error}", socket.display()))?;
        let own_folder = dir.join("own");
        own::fresh(&own_folder)?;
        let arrivals = Arc::new(Arrivals::default());
        let table = Arc::clone(&arrivals);
        thread::Builder::new().name("azrun-sandbox-door".to_string()).spawn(move || crate::fault::again("azrun", "the door for new sandboxes", &|| false, &mut || arrive(&listener, &table))).map_err(|error| format!("cannot start a thread: {error}"))?;
        Ok(Sandboxes {
            program,
            tools,
            cache: cache.join("sandbox"),
            socket,
            arrivals,
            hosts: Mutex::default(),
            own: Mutex::default(),
            own_folder,
            turns: turns(&caps, &ProgramLimits::default()),
            limits: ProgramLimits::default(),
            caps,
            refusals,
            landlock,
        })
    }

    /// Other limits for the programs that sites bring.
    #[must_use]
    pub fn with_limits(mut self, limits: ProgramLimits) -> Sandboxes {
        self.turns = turns(&self.caps, &limits);
        self.limits = limits;
        self
    }

    /// The host for the sandboxes of `set`, which is ready.
    fn host_of(&self, set: &FunctionSet) -> Result<Arc<Host>, NoStart> {
        match &set.runtime {
            Runtime::FromTools { sha256, program, command: _ } => {
                let host = self.host_of_a_package(sha256, program, &set.tree)?;
                host.wait_ready(COMPILE_WAIT)?;
                Ok(host)
            }
            Runtime::OfTheSite { module, called } => self.own_of(set, module, called)?.host(self),
        }
    }

    /// The program that the site of `set` brought with this version. A start may come late: when the site has announced another program meanwhile, or the version
    /// has ended, nothing is made for the old one.
    pub(super) fn own_of(&self, set: &FunctionSet, module: &str, called: &str) -> Result<Arc<Own>, String> {
        let mut own = locked(&self.own);
        let now = own.get_mut(&(set.site.clone(), set.version)).filter(|now| now.tree == set.tree && now.module == module);
        let now = now.ok_or("this version has ended, or its site has announced another program for it")?;
        if let Some(have) = &now.made {
            return Ok(Arc::clone(have));
        }
        // A name that never comes again: a folder is removed by its name, and whoever used it last may end when another one has begun.
        let mut random = [0u8; 8];
        OsRng.fill(&mut random).map_err(|error| format!("no random bytes: {error}"))?;
        let folder = self.own_folder.join(format!("v{}-{}", set.version, azlin_sdt::text::hex(&random)));
        let made = Arc::new(Own::new(&set.site, &set.tree, module, called, folder)?);
        now.made = Some(Arc::clone(&made));
        Ok(made)
    }

    fn host_of_a_package(&self, sha256: &str, program: &str, tree: &Path) -> Result<Arc<Host>, String> {
        let key = format!("{sha256} {program} {}", trees_of(tree).display());
        let mut hosts = locked(&self.hosts);
        if let Some(host) = hosts.get(&key).filter(|host| !host.gone()) {
            return Ok(Arc::clone(host));
        }
        let launch = self.to_serve_a_package(sha256, program, trees_of(tree))?;
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&self.cache).map_err(|error| format!("{}: {error}", self.cache.display()))?;
        let place = self.caps.functions(&|refused| launch.say(refused));
        let host = start_host(launch, place, Arc::clone(&self.caps), Arc::clone(&self.refusals), None, &self.arrivals)?;
        hosts.insert(key, Arc::clone(&host));
        Ok(host)
    }

    fn to_serve_a_package(&self, sha256: &str, program: &str, trees: &Path) -> Result<Launch, String> {
        let package = engine::package_file(&self.tools, sha256);
        if !package.is_file() {
            return Err(format!("the runtime {sha256} is not in the tools folder ({} is missing): the proxy fetches it at adopt time", package.display()));
        }
        Ok(Launch {
            who: "the engine of the sandboxes".to_string(),
            azrun: self.program.clone(),
            words: vec!["--package".into(), package.clone().into(), "--program".into(), program.into(), "--cache".into(), self.cache.clone().into(), "--socket".into(), self.socket.clone().into()],
            home: self.cache.clone(),
            // Behind walls of its own: it reads what its sandboxes read (each of them only one tree of it), and the package; it writes the compiled code.
            walls: Walls { run: vec![self.program.clone()], read: vec![package, trees.to_path_buf(), "/proc".into()], write: vec![self.cache.clone()], bind: Vec::new(), connect: Vec::new() },
            landlock: self.landlock,
            mark: room::Mark::OfAnApp,
        })
    }
}

/// A process of the engine before it begins.
#[derive(Debug)]
pub(super) struct Launch {
    /// What it is, for the log.
    pub(super) who: String,
    pub(super) azrun: PathBuf,
    /// The words after [`HOST_COMMAND_WORD`].
    pub(super) words: Vec<OsString>,
    pub(super) home: PathBuf,
    pub(super) walls: Walls,
    pub(super) landlock: Landlock,
    /// How early the system ends it when the memory of the server runs out.
    pub(super) mark: room::Mark,
}

/// A process of the engine that has begun.
pub(super) struct Begun {
    pub(super) child: Child,
    pub(super) place: Place,
    /// Kept until the process ends: what it holds counts for every sandbox too.
    _refused: Option<sys::Watching>,
}

impl Launch {
    pub(super) fn say(&self, text: &str) {
        eprintln!("azrun: {}: {text}", self.who);
    }

    fn once(&self, group: Option<&Group>) -> io::Result<(Child, sys::Ear)> {
        let mut command = Command::new(&self.azrun);
        command.arg(HOST_COMMAND_WORD).args(&self.words);
        match self.landlock {
            Landlock::Needed => {}
            Landlock::GoWithout => {
                command.arg("--landlock").arg("without");
            }
        }
        command.env_clear().env("PATH", "/usr/bin:/bin").env("HOME", &self.home).env("LANG", "C.UTF-8").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
        if let Some(group) = group {
            group.enter(&mut command)?;
        }
        let (rules, ear) = sys::rules(&self.walls, Who::Host)?;
        sys::own_group(&mut command, Some(rules));
        Ok((command.spawn()?, ear))
    }

    /// Starts the process in `place`. The thread that calls this stays until the process has ended: the system would end the process with it.
    ///
    /// # Errors
    ///
    /// A sentence when it cannot be started.
    pub(super) fn begin(&self, place: Place, caps: &Caps, refusals: Arc<Refusals>) -> Result<Begun, String> {
        let say = |text: &str| self.say(text);
        let heard = RefCell::new(None);
        let start = |group: Option<&Group>| {
            let (child, ear) = self.once(group)?;
            *heard.borrow_mut() = Some(ear);
            Ok(child)
        };
        let (child, place) = place.start(caps, start, &say).map_err(|error| format!("{} cannot be started: {error}", self.who))?;
        let who = self.who.clone();
        let count = move |refused: Refused| match refusals.heard(refused) {
            Heard::First => eprintln!("azrun: {who} asked for {refused}, which it never needs, and was refused: somebody may have broken out of a server function"),
            Heard::Again => {}
        };
        let refused = heard.take().map(|ear: sys::Ear| ear.count(child.id(), count)).and_then(|counted| counted.map_err(|error| say(&format!("nobody counts what it is refused by the system: {error}"))).ok());
        if let Err(error) = room::ends_first(child.id(), self.mark) {
            say(&format!("process {} is not marked as one that ends when the memory of the server runs out: {error}", child.id()));
        }
        Ok(Begun { child, place, _refused: refused })
    }
}

/// The folder whose trees one host serves: the one with all sites (`sites`), or with the versions of the only site (`versions`). A tree that lies
/// elsewhere has a host for itself.
fn trees_of(tree: &Path) -> &Path {
    let above = |wanted: &str| tree.ancestors().find(|folder| folder.file_name().is_some_and(|name| name == wanted));
    above("sites").or_else(|| above("versions")).unwrap_or(tree)
}

/// Starts the process of a host. The thread that starts it stays: it reads what the host says, and the system would end the host with it. `folder` is
/// kept until the host has ended. Its connections are taken from `arrivals` until then.
pub(super) fn start_host(launch: Launch, place: Place, caps: Arc<Caps>, refusals: Arc<Refusals>, folder: Option<Arc<Folder>>, arrivals: &Arc<Arrivals>) -> Result<Arc<Host>, String> {
    let arrivals = Arc::clone(arrivals);
    let (tell, told) = channel::<Result<Arc<Host>, String>>();
    thread::Builder::new()
        .name("azrun-sandbox-host".to_string())
        .spawn(move || {
            let Begun { mut child, place, _refused } = match launch.begin(place, &caps, refusals) {
                Ok(begun) => begun,
                Err(why) => {
                    let _ = tell.send(Err(why));
                    return;
                }
            };
            let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else { return };
            let host = Arc::new(Host { commands: Mutex::new(Some(stdin)), leaving: AtomicBool::new(false), pid: child.id(), processes: Mutex::default(), place, state: Mutex::new(None), changed: Condvar::new() });
            locked(&arrivals.hosts).insert(host.pid, Known { host: Arc::downgrade(&host), arriving: 0 });
            let _ = tell.send(Ok(Arc::clone(&host)));
            crate::fault::hold("azrun", &azlin_contain::Wall::new(), "the engine of the sandboxes", || host.listen(stdout));
            sys::signal_group(child.id(), true);
            // Before its number can be the one of another process.
            locked(&arrivals.hosts).remove(&host.pid);
            let how = host.place.how(child.wait().ok());
            host.set(Err(format!("the engine of the sandboxes ended ({how})")));
            for process in locked(&host.processes).values() {
                locked(process).ended.get_or_insert_with(|| Ended::ByOthers("its engine ended".to_string()));
            }
            drop(folder);
        })
        .map_err(|error| format!("cannot start a thread: {error}"))?;
    told.recv().map_err(|_| "the engine of the sandboxes cannot be started".to_string())?
}

/// Takes the connections of new sandboxes. Whose each is, is looked at before a thread begins for it.
fn arrive(listener: &UnixListener, arrivals: &Arc<Arrivals>) {
    for stream in listener.incoming() {
        let Ok(stream) = stream else {
            thread::sleep(Duration::from_millis(20));
            continue;
        };
        match arrivals.comes(pids_of(&stream)) {
            // It is closed. A sandbox whose host ended a moment ago is one too.
            Comes::Stranger => {}
            Comes::TooMany(host) => {
                eprintln!("azrun: the engine of the sandboxes opened more than {MOST_ARRIVING} connections and said nothing on them: it is ended");
                if let Some(host) = host.upgrade() {
                    host.end();
                }
            }
            Comes::OfAHost(arriving) => {
                let own = Arc::clone(arrivals);
                let hear = move || {
                    // It counts until this thread is through.
                    let _arriving = arriving;
                    crate::fault::hold("azrun", &azlin_contain::Wall::new(), "the arrival of one sandbox", || own.hear(stream));
                };
                crate::fault::begun("azrun", "the arrival of one sandbox", thread::Builder::new().name("azrun-sandbox-arrival".to_string()).spawn(hear));
            }
        }
    }
}

/// An entry of the table of arrivals; it goes when the start is over.
struct Awaited<'a> {
    table: &'a Arrivals,
    id: &'a str,
}

impl Drop for Awaited<'_> {
    fn drop(&mut self) {
        locked(&self.table.awaited).remove(self.id);
    }
}

fn collect(arrivals: &Receiver<(u8, UnixStream)>, process: &Mutex<Process>) -> Result<[UnixStream; 4], String> {
    let until = Instant::now() + ARRIVE_WAIT;
    let mut found: [Option<UnixStream>; 4] = [None, None, None, None];
    // Its number is needed too: by it the runner knows how much memory it has.
    while found.iter().any(Option::is_none) || locked(process).pid.is_none() {
        if let Some(how) = &locked(process).ended {
            return Err(format!("the sandbox ended before it began: {}", how.how()));
        }
        if Instant::now() >= until {
            return Err("the sandbox did not begin in time".to_string());
        }
        if let Ok((kind, stream)) = arrivals.recv_timeout(Duration::from_millis(50)) {
            if let Some(at) = b"iecd".iter().position(|letter| *letter == kind) {
                found[at] = Some(stream);
            }
        }
    }
    match found {
        [Some(io), Some(err), Some(control), Some(doors)] => Ok([io, err, control, doors]),
        _ => Err("the sandbox did not begin".to_string()),
    }
}

impl Start for Sandboxes {
    fn announced(&self, set: &FunctionSet) -> Later {
        let key = (set.site.clone(), set.version);
        let mut own = locked(&self.own);
        let before = match &set.runtime {
            Runtime::FromTools { .. } => own.remove(&key),
            Runtime::OfTheSite { module, .. } if own.get(&key).is_some_and(|now| now.tree == set.tree && now.module == *module) => None,
            // The same version with other files, which a site under development has.
            Runtime::OfTheSite { module, .. } => own.insert(key, Announced { tree: set.tree.clone(), module: module.clone(), made: None }),
        };
        before.and_then(Announced::ends)
    }

    fn make_ready(&self, set: &Arc<FunctionSet>) -> Result<(), NoStart> {
        match &set.runtime {
            Runtime::FromTools { .. } => Ok(()),
            Runtime::OfTheSite { module, called } => self.own_of(set, module, called)?.make_ready(self),
        }
    }

    fn start(&self, set: &Arc<FunctionSet>, logs: &Arc<Logs>) -> Result<Box<dyn Cell>, NoStart> {
        let host = self.host_of(set)?;
        let mut random = [0u8; ID_DIGITS / 2];
        OsRng.fill(&mut random).map_err(|error| format!("no random bytes: {error}"))?;
        let id = azlin_sdt::text::hex(&random);
        let (to, arrivals) = channel();
        locked(&self.arrivals.awaited).insert(id.clone(), to);
        let _awaited = Awaited { table: &self.arrivals, id: &id };
        let process = Arc::new(Mutex::new(Process::default()));
        locked(&host.processes).insert(id.clone(), Arc::clone(&process));
        // From here on the process is ended when this value goes, whatever fails.
        let owned = Owned { id: id.clone(), host: Arc::clone(&host), process: Arc::clone(&process), over: false };
        let open = Open::of(set);
        let words = match &set.runtime {
            Runtime::FromTools { command, .. } if command.is_empty() => php_words(),
            Runtime::FromTools { command, .. } => command.clone(),
            Runtime::OfTheSite { .. } => Vec::new(),
        };
        let holds = room::holds(host.pid).ok_or_else(|| "the memory of the engine cannot be measured".to_string())?;
        host.send(&json!({
            "start": id, "tree": set.tree.display().to_string(), "guest": set.guest, "words": words, "doors": open.at_the_start(),
            "data_bytes": holds.data_bytes.saturating_add(ENGINE_BYTES).saturating_add(set.most_memory()), "threads": holds.threads,
        }))?;
        let [io, err, control, asks] = collect(&arrivals, &process)?;
        let said_to = Arc::clone(logs);
        let (logs, secrets) = (Arc::clone(logs), set.secret_values());
        thread::Builder::new().name("azrun-sandbox-err".to_string()).spawn(move || crate::fault::hold("azrun", &azlin_contain::Wall::new(), "the log of one sandbox", || pump(err, &logs, &secrets))).map_err(|error| format!("cannot start a thread: {error}"))?;
        let (served, book) = (Arc::clone(&open), said_to);
        thread::Builder::new().name("azrun-sandbox-doors".to_string()).spawn(move || crate::fault::hold("azrun", &azlin_contain::Wall::new(), "the connections of one sandbox", || served.serve(&asks, &|why| book.line("function-err", why)))).map_err(|error| format!("cannot start a thread: {error}"))?;
        Ok(Box::new(Sandbox { owned, io, control, open, settled_kib: 0 }))
    }

    fn over(&self, site: &str, version: u64) -> Later {
        locked(&self.own).remove(&(site.to_string(), version)).and_then(Announced::ends)
    }
}

/// The error output of a program, line by line into the log of the site.
fn pump(stream: UnixStream, logs: &Logs, secrets: &[String]) {
    let mut reader = BufReader::new(stream);
    let mut line = Vec::new();
    loop {
        line.clear();
        match (&mut reader).take(LINE_BYTES).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let text = String::from_utf8_lossy(&line);
        let text = text.trim_end();
        if !text.is_empty() {
            logs.line("function-err", &redact(text, secrets));
        }
    }
}

/// The process of a sandbox; it is ended when this is dropped.
struct Owned {
    id: String,
    host: Arc<Host>,
    process: Arc<Mutex<Process>>,
    over: bool,
}

impl Owned {
    fn end(&mut self) {
        if !self.over {
            self.over = true;
            // The host ends it: it is the parent, so the number cannot be the one of another process.
            let _ = self.host.send(&json!({ "kill": self.id }));
            locked(&self.host.processes).remove(&self.id);
            self.host.one_less();
        }
    }

    /// The memory that belongs to this process alone and is no copy of a file.
    fn anonymous_kib(&self) -> Option<u64> {
        let pid = locked(&self.process).pid?;
        let text = room::text_of(format!("/proc/{pid}/status")).ok()?;
        text.lines().find_map(|line| line.strip_prefix("RssAnon:"))?.split_whitespace().next()?.parse().ok()
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        self.end();
    }
}

struct Sandbox {
    owned: Owned,
    io: UnixStream,
    control: UnixStream,
    open: Arc<Open>,
    settled_kib: u64,
}

impl Cell for Sandbox {
    fn stream(&self) -> &UnixStream {
        &self.io
    }

    fn grant(&mut self, function: &Function) -> Result<(), String> {
        self.open.for_function(function)?;
        let holds = locked(&self.owned.process).pid.and_then(room::holds).ok_or("the memory of the sandbox cannot be measured")?;
        let line = format!("{}\n", json!({ "function": function.name, "reach": self.open.with_the_call(function), "data_bytes": holds.data_bytes.saturating_add(function.memory_bytes).saturating_add(SLACK_BYTES) }));
        let mut way = &self.control;
        let mut answer = [0u8; 3];
        way.set_read_timeout(Some(GRANT_WAIT))
            .and_then(|()| way.set_write_timeout(Some(GRANT_WAIT)))
            .and_then(|()| way.write_all(line.as_bytes()))
            .and_then(|()| way.read_exact(&mut answer))
            .map_err(|error| format!("the sandbox does not answer: {error}"))?;
        if &answer == b"ok\n" { Ok(()) } else { Err("the sandbox refused its limits".to_string()) }
    }

    fn ended(&mut self) -> Option<Ended> {
        locked(&self.owned.process).ended.clone()
    }

    fn kill(&mut self) {
        self.owned.end();
    }

    fn grown_kib(&self) -> Option<u64> {
        self.owned.anonymous_kib().map(|now| now.saturating_sub(self.settled_kib))
    }

    fn spent(&self) -> Spent {
        locked(&self.owned.process).pid.map_or(Spent::NotKnown, room::spent)
    }

    fn settled(&mut self) {
        self.settled_kib = self.owned.anonymous_kib().unwrap_or(0);
    }

    fn name(&self) -> String {
        locked(&self.owned.process).pid.map_or_else(|| self.owned.id.clone(), |pid| pid.to_string())
    }
}

#[cfg(test)]
#[path = "host_test.rs"]
mod tests;
