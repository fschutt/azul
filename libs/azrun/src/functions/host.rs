//! The sandboxes of the engine, seen from the runner.
//!
//! `azrun sandbox-host` is one process for each runtime (PHP is one), and one for each version whose site brings its own program ([`super::own`]). It
//! loads the engine and the compiled program once and then splits off a process for each sandbox ([`super::inside`]), so that a sandbox costs its own memory only. The runner speaks with it over its standard
//! input and output, one JSON object in each line:
//!
//! | Runner | Host |
//! |---|---|
//! | | `{"ready":true}` once the program is compiled and loaded |
//! | `{"start":ID,"tree":...,"guest":...,"words":[...],"doors":[...],"memory_bytes":N}` | `{"started":ID,"pid":N}` |
//! | `{"kill":ID}` | `{"ended":ID,"how":"...","signal":N}`, also when a sandbox ends by itself; `null` for one that no signal ended |
//!
//! A new sandbox opens three connections to the socket of the runner and says its ID on each, which only the two of them know: the standard
//! input and output of the program (`i`), its error output (`e`), and the way of the runner to the sandbox itself (`c`), which opens hosts
//! and sets the memory for the one call.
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
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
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
    pool::{Cell, NoStart, Start},
    set::{Function, FunctionSet, Runtime},
    turns::Turns,
};
use crate::{
    cap::{Caps, Group, Place},
    engine::{self, Landlock},
    logs::{redact, Logs},
    refusals::{Heard, Refusals},
    room, sys,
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

pub(super) fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How the process of a sandbox stands.
#[derive(Default)]
struct Process {
    pid: Option<u32>,
    ended: Option<String>,
}

type Processes = Mutex<HashMap<String, Arc<Mutex<Process>>>>;
type Arrivals = Mutex<HashMap<String, Sender<(u8, UnixStream)>>>;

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

    /// Reads what the host says until it ends.
    fn listen(&self, from: impl Read) {
        for line in BufReader::new(from).lines() {
            let Ok(line) = line else { break };
            let Ok(value) = serde_json::from_str::<Value>(&line) else { continue };
            let process = |key: &str| value.get(key).and_then(Value::as_str).and_then(|id| locked(&self.processes).get(id).map(Arc::clone));
            if value.get("ready").is_some() {
                self.set(Ok(()));
            } else if let Some(process) = process("started") {
                let pid = value.get("pid").and_then(Value::as_u64).and_then(|pid| u32::try_from(pid).ok());
                locked(&process).pid = pid;
                // When the memory of the machine ends, the kernel takes this process, and not the runner or an app of a site.
                if let Some(Err(error)) = pid.map(|pid| room::child_ends_first(pid, self.pid, room::Mark::OneOfSeveral)).filter(|_| cfg!(target_os = "linux")) {
                    eprintln!("azrun: a sandbox is not marked as the first that ends when the memory of the server runs out: {error}");
                }
                self.place.is_there();
            } else if value.get("ended").is_some() {
                // The system ends with signal 9. Each of its ends is taken off the count, also when nobody waits for that sandbox any more.
                let for_memory = (value.get("signal").and_then(Value::as_i64) == Some(9)).then(|| self.place.one_ended_for_memory()).flatten();
                if let Some(process) = process("ended") {
                    locked(&process).ended = Some(for_memory.map_or_else(|| value.get("how").and_then(Value::as_str).unwrap_or("it ended").to_string(), |how| how.to_string()));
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
    arrivals: Arc<Arrivals>,
    /// The hosts of the packages.
    hosts: Mutex<BTreeMap<String, Arc<Host>>>,
    /// The programs that sites brought, by site and version, and the folder with a folder for each.
    own: Mutex<BTreeMap<(String, u64), Arc<Own>>>,
    own_folder: PathBuf,
    /// The number of the next folder: a version that ended and comes back does not get the one that is being removed.
    pub(super) turns: Turns,
    pub(super) limits: ProgramLimits,
    pub(super) caps: Arc<Caps>,
    pub(super) refusals: Arc<Refusals>,
    pub(super) landlock: Landlock,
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

    /// The program that the site of `set` brought with this version.
    pub(super) fn own_of(&self, set: &FunctionSet, module: &str, called: &str) -> Result<Arc<Own>, String> {
        let mut own = locked(&self.own);
        let key = (set.site.clone(), set.version);
        if let Some(have) = own.get(&key).filter(|have| have.is(&set.tree, module)) {
            return Ok(Arc::clone(have));
        }
        // A name that never comes again: a folder is removed by its name, and whoever used it last may end when another one has begun.
        let mut random = [0u8; 8];
        OsRng.fill(&mut random).map_err(|error| format!("no random bytes: {error}"))?;
        let folder = self.own_folder.join(format!("v{}-{}", set.version, azlin_sdt::text::hex(&random)));
        let made = Arc::new(Own::new(&set.site, &set.tree, module, called, folder)?);
        // The same version with other files, which a site under development has.
        if let Some(before) = own.insert(key, Arc::clone(&made)) {
            before.over();
        }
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
        let host = start_host(launch, place, Arc::clone(&self.caps), Arc::clone(&self.refusals), None)?;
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
        // While it compiles it holds as much as an app, and it is the one to end then, like an app.
        if let Err(error) = room::ends_first(child.id(), room::Mark::OfAnApp) {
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
/// kept until the host has ended.
pub(super) fn start_host(launch: Launch, place: Place, caps: Arc<Caps>, refusals: Arc<Refusals>, folder: Option<Arc<Folder>>) -> Result<Arc<Host>, String> {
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
            let _ = tell.send(Ok(Arc::clone(&host)));
            crate::fault::hold("azrun", &azlin_contain::Wall::new(), "the engine of the sandboxes", || host.listen(stdout));
            sys::signal_group(child.id(), true);
            let how = host.place.how(child.wait().ok());
            host.set(Err(format!("the engine of the sandboxes ended ({how})")));
            for process in locked(&host.processes).values() {
                locked(process).ended.get_or_insert_with(|| "its engine ended".to_string());
            }
            drop(folder);
        })
        .map_err(|error| format!("cannot start a thread: {error}"))?;
    told.recv().map_err(|_| "the engine of the sandboxes cannot be started".to_string())?
}

/// Takes the connections of new sandboxes and gives each to the start that waits for it.
fn arrive(listener: &UnixListener, table: &Arc<Arrivals>) {
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else {
            thread::sleep(Duration::from_millis(20));
            continue;
        };
        let table = Arc::clone(table);
        crate::fault::begun("azrun", "the arrival of one sandbox", thread::Builder::new().name("azrun-sandbox-arrival".to_string()).spawn(move || crate::fault::hold("azrun", &azlin_contain::Wall::new(), "the arrival of one sandbox", || {
            let mut head = [0u8; ID_DIGITS + 1];
            if stream.set_read_timeout(Some(ARRIVE_WAIT)).is_err() || stream.read_exact(&mut head).is_err() || stream.set_read_timeout(None).is_err() {
                return;
            }
            let Ok(id) = std::str::from_utf8(&head[..ID_DIGITS]) else { return };
            let to = locked(&table).get(id).cloned();
            if let Some(to) = to {
                let _ = to.send((head[ID_DIGITS], stream));
            }
        })));
    }
}

/// An entry of the table of arrivals; it goes when the start is over.
struct Awaited<'a> {
    table: &'a Arrivals,
    id: &'a str,
}

impl Drop for Awaited<'_> {
    fn drop(&mut self) {
        locked(self.table).remove(self.id);
    }
}

fn collect(arrivals: &Receiver<(u8, UnixStream)>, process: &Mutex<Process>) -> Result<[UnixStream; 4], String> {
    let until = Instant::now() + ARRIVE_WAIT;
    let mut found: [Option<UnixStream>; 4] = [None, None, None, None];
    while found.iter().any(Option::is_none) {
        if let Some(how) = &locked(process).ended {
            return Err(format!("the sandbox ended before it began: {how}"));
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
        locked(&self.arrivals).insert(id.clone(), to);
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
        host.send(&json!({
            "start": id, "tree": set.tree.display().to_string(), "guest": set.guest, "words": words, "doors": open.at_the_start(), "memory_bytes": set.most_memory(),
        }))?;
        let [io, err, control, asks] = collect(&arrivals, &process)?;
        let said_to = Arc::clone(logs);
        let (logs, secrets) = (Arc::clone(logs), set.secret_values());
        thread::Builder::new().name("azrun-sandbox-err".to_string()).spawn(move || crate::fault::hold("azrun", &azlin_contain::Wall::new(), "the log of one sandbox", || pump(err, &logs, &secrets))).map_err(|error| format!("cannot start a thread: {error}"))?;
        let (served, book) = (Arc::clone(&open), said_to);
        thread::Builder::new().name("azrun-sandbox-doors".to_string()).spawn(move || crate::fault::hold("azrun", &azlin_contain::Wall::new(), "the connections of one sandbox", || served.serve(&asks, &|why| book.line("function-err", why)))).map_err(|error| format!("cannot start a thread: {error}"))?;
        Ok(Box::new(Sandbox { owned, io, control, open, settled_kib: 0 }))
    }

    fn over(&self, site: &str, version: u64) {
        let own = locked(&self.own).remove(&(site.to_string(), version));
        if let Some(own) = own {
            own.over();
        }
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
        let line = format!("{}\n", json!({ "function": function.name, "reach": self.open.with_the_call(function), "memory_bytes": function.memory_bytes }));
        let mut way = &self.control;
        let mut answer = [0u8; 3];
        way.set_read_timeout(Some(GRANT_WAIT))
            .and_then(|()| way.set_write_timeout(Some(GRANT_WAIT)))
            .and_then(|()| way.write_all(line.as_bytes()))
            .and_then(|()| way.read_exact(&mut answer))
            .map_err(|error| format!("the sandbox does not answer: {error}"))?;
        if &answer == b"ok\n" { Ok(()) } else { Err("the sandbox refused its limits".to_string()) }
    }

    fn ended(&mut self) -> Option<String> {
        locked(&self.owned.process).ended.clone()
    }

    fn kill(&mut self) {
        self.owned.end();
    }

    fn grown_kib(&self) -> Option<u64> {
        self.owned.anonymous_kib().map(|now| now.saturating_sub(self.settled_kib))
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
