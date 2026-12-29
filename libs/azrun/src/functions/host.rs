//! The sandboxes of the engine, seen from the runner.
//!
//! `azrun sandbox-host` is one process for each runtime (PHP is one). It loads the engine and the compiled program once and then splits off a
//! process for each sandbox ([`super::inside`]), so that a sandbox costs its own memory only. The runner speaks with it over its standard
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
//! The program is a package of the tools folder, which only the owner of the server fills; a site chooses one of them and brings none. The host with all its
//! sandboxes is in a control group with a memory cap ([`Caps::functions`], one cap for all hosts) from before its program begins, so the compiler has it
//! too.

#[cfg(unix)]
use std::process::Child;
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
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
    doors::{Open, DATABASE_HOST},
    php_words,
    pool::{Cell, Start},
    set::{Function, FunctionSet, DATABASE_PORT},
};
#[cfg(windows)]
use crate::walls_windows::Child;
use crate::{
    cap::{Caps, Group, Place},
    engine::{self, Walled},
    logs::{redact, Logs},
    os::{
        fs::{set_mode, DirBuilderExt},
        net::{UnixListener, UnixStream},
    },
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

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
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

#[cfg(unix)]
type Commands = std::process::ChildStdin;
#[cfg(windows)]
type Commands = std::fs::File;

/// A host that runs.
struct Host {
    commands: Mutex<Commands>,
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
        locked(&self.commands).write_all(line.as_bytes()).map_err(|error| format!("the engine of the sandboxes is gone: {error}"))
    }

    fn set(&self, state: Result<(), String>) {
        *locked(&self.state) = Some(state);
        self.changed.notify_all();
    }

    fn gone(&self) -> bool {
        matches!(&*locked(&self.state), Some(Err(_)))
    }

    fn wait_ready(&self) -> Result<(), String> {
        let until = Instant::now() + COMPILE_WAIT;
        let mut state = locked(&self.state);
        loop {
            if let Some(found) = &*state {
                return found.clone();
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(format!("the engine of the sandboxes was not ready in {} seconds", COMPILE_WAIT.as_secs()));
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
    program: PathBuf,
    tools: PathBuf,
    cache: PathBuf,
    socket: PathBuf,
    arrivals: Arc<Arrivals>,
    hosts: Mutex<BTreeMap<String, Arc<Host>>>,
    caps: Arc<Caps>,
    refusals: Arc<Refusals>,
    walls: Walled,
}

impl Sandboxes {
    /// Makes the folder and the socket for the sandboxes of a runner. `program` is azrun itself, `tools` and `cache` are the folders of
    /// [`engine::Engine::Wasmer`].
    ///
    /// # Errors
    ///
    /// A sentence for a folder, a file or a socket that cannot be made.
    pub fn new(home: &Path, program: PathBuf, tools: PathBuf, cache: PathBuf, caps: Arc<Caps>, refusals: Arc<Refusals>, walls: Walled) -> Result<Sandboxes, String> {
        let dir = home.join("sandbox");
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
        let socket = dir.join("s.sock");
        if socket.exists() {
            fs::remove_file(&socket).map_err(|error| format!("{}: {error}", socket.display()))?;
        }
        let listener = UnixListener::bind(&socket).map_err(|error| format!("{}: {error}", socket.display()))?;
        set_mode(&socket, 0o600).map_err(|error| format!("{}: {error}", socket.display()))?;
        let arrivals = Arc::new(Arrivals::default());
        let table = Arc::clone(&arrivals);
        thread::Builder::new().name("azrun-sandbox-door".to_string()).spawn(move || crate::fault::again("azrun", "the door for new sandboxes", &|| false, &mut || arrive(&listener, &table))).map_err(|error| format!("cannot start a thread: {error}"))?;
        Ok(Sandboxes { program, tools, cache: cache.join("sandbox"), socket, arrivals, hosts: Mutex::new(BTreeMap::new()), caps, refusals, walls })
    }

    fn host_of(&self, set: &FunctionSet) -> Result<Arc<Host>, String> {
        let trees = trees_of(&set.tree);
        let key = format!("{} {} {}", set.runtime, set.program, trees.display());
        let mut hosts = locked(&self.hosts);
        if let Some(host) = hosts.get(&key).filter(|host| !host.gone()) {
            return Ok(Arc::clone(host));
        }
        let package = engine::package_file(&self.tools, &set.runtime);
        if !package.is_file() {
            return Err(format!("the runtime {} is not in the tools folder ({} is missing): the proxy fetches it at adopt time", set.runtime, package.display()));
        }
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&self.cache).map_err(|error| format!("{}: {error}", self.cache.display()))?;
        let (azrun, program, cache, socket) = (self.program.clone(), set.program.clone(), self.cache.clone(), self.socket.clone());
        // Behind walls of its own: it reads what its sandboxes read (each of them only one tree of it), and the package; it writes the compiled code.
        let walls = Walls { run: vec![azrun.clone()], read: vec![package.clone(), trees.to_path_buf(), "/proc".into()], write: vec![cache.clone()], bind: Vec::new(), connect: Vec::new() };
        let without = self.walls;
        let start = move |group: Option<&Group>| -> io::Result<(Child, sys::Ear)> {
            let mut command = Command::new(&azrun);
            command.arg(HOST_COMMAND_WORD).arg("--package").arg(&package).arg("--program").arg(&program).arg("--cache").arg(&cache).arg("--socket").arg(&socket);
            match without {
                // a sandbox has no sockets for the internet, so it does not need the rules for ports
                Walled::Needed | Walled::WithoutPorts => {}
                Walled::GoWithout => {
                    command.arg("--walls").arg("without");
                }
            }
            command.env_clear().env("PATH", "/usr/bin:/bin").env("HOME", &cache).env("LANG", "C.UTF-8").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
            if let Some(group) = group {
                group.enter(&mut command)?;
            }
            let (rules, ear) = sys::rules(&walls, Who::Host)?;
            sys::own_group(&mut command, Some(rules));
            #[cfg(unix)]
            let child = command.spawn()?;
            #[cfg(windows)]
            let child = Child::plain(&mut command)?;
            Ok((child, ear))
        };
        let host = start_host(start, Arc::clone(&self.caps), Arc::clone(&self.refusals))?;
        hosts.insert(key, Arc::clone(&host));
        Ok(host)
    }
}

/// The folder whose trees one host serves: the one with all sites (`sites`), or with the versions of the only site (`versions`). A tree that lies
/// elsewhere has a host for itself.
fn trees_of(tree: &Path) -> &Path {
    let above = |wanted: &str| tree.ancestors().find(|folder| folder.file_name().is_some_and(|name| name == wanted));
    above("sites").or_else(|| above("versions")).unwrap_or(tree)
}

/// Starts the process of a host. The thread that starts it stays: it reads what the host says, and the system would end the host with it.
fn start_host(start: impl Fn(Option<&Group>) -> io::Result<(Child, sys::Ear)> + Send + 'static, caps: Arc<Caps>, refusals: Arc<Refusals>) -> Result<Arc<Host>, String> {
    let (tell, told) = channel::<Result<Arc<Host>, String>>();
    thread::Builder::new()
        .name("azrun-sandbox-host".to_string())
        .spawn(move || {
            let say = |refused: &str| eprintln!("azrun: the engine of the sandboxes: {refused}");
            let heard = RefCell::new(None);
            let start = |group: Option<&Group>| {
                let (child, ear) = start(group)?;
                *heard.borrow_mut() = Some(ear);
                Ok(child)
            };
            let (mut child, place) = match caps.functions(&say).start(&caps, start, &say) {
                Ok(started) => started,
                Err(error) => {
                    let _ = tell.send(Err(format!("the engine of the sandboxes cannot be started: {error}")));
                    return;
                }
            };
            let count = move |refused: Refused| match refusals.heard(refused) {
                Heard::First => eprintln!("azrun: the engine of the sandboxes asked for {refused}, which it never needs, and was refused: somebody may have broken out of a server function"),
                Heard::Again => {}
            };
            // Kept until the host ends: what it holds counts for every sandbox too.
            let _refused = heard.take().map(|ear: sys::Ear| ear.count(child.id(), count)).and_then(|counted| counted.map_err(|error| say(&format!("nobody counts what it is refused by the system: {error}"))).ok());
            // While it compiles it holds as much as an app, and it is the one to end then, like an app.
            if let Err(error) = room::ends_first(child.id(), room::Mark::OfAnApp) {
                say(&format!("process {} is not marked as one that ends when the memory of the server runs out: {error}", child.id()));
            }
            let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else { return };
            let host = Arc::new(Host { commands: Mutex::new(stdin), pid: child.id(), processes: Mutex::new(HashMap::new()), place, state: Mutex::new(None), changed: Condvar::new() });
            let _ = tell.send(Ok(Arc::clone(&host)));
            crate::fault::hold("azrun", &azlin_contain::Wall::new(), "the engine of the sandboxes", || host.listen(stdout));
            sys::signal_group(child.id(), true);
            let how = host.place.how(child.wait().ok());
            host.set(Err(format!("the engine of the sandboxes ended ({how})")));
            for process in locked(&host.processes).values() {
                locked(process).ended.get_or_insert_with(|| "its engine ended".to_string());
            }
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
    fn start(&self, set: &Arc<FunctionSet>, logs: &Arc<Logs>) -> Result<Box<dyn Cell>, String> {
        let host = self.host_of(set)?;
        host.wait_ready()?;
        let mut random = [0u8; ID_DIGITS / 2];
        OsRng.fill(&mut random).map_err(|error| format!("no random bytes: {error}"))?;
        let id = azlin_sdt::text::hex(&random);
        let (to, arrivals) = channel();
        locked(&self.arrivals).insert(id.clone(), to);
        let _awaited = Awaited { table: &self.arrivals, id: &id };
        let process = Arc::new(Mutex::new(Process::default()));
        locked(&host.processes).insert(id.clone(), Arc::clone(&process));
        let mut doors = Vec::new();
        if set.relay.is_some() {
            doors.push(json!([DATABASE_HOST, DATABASE_PORT]));
        }
        let words = if set.command.is_empty() { php_words() } else { set.command.clone() };
        host.send(&json!({
            "start": id, "tree": set.tree.display().to_string(), "guest": set.guest, "words": words, "doors": doors, "memory_bytes": set.most_memory(),
        }))?;
        // From here on the process is ended when this value goes, whatever fails.
        let owned = Owned { id: id.clone(), host: Arc::clone(&host), process: Arc::clone(&process), over: false };
        let [io, err, control, asks] = collect(&arrivals, &process)?;
        let said_to = Arc::clone(logs);
        let (logs, secrets) = (Arc::clone(logs), set.secret_values());
        thread::Builder::new().name("azrun-sandbox-err".to_string()).spawn(move || crate::fault::hold("azrun", &azlin_contain::Wall::new(), "the log of one sandbox", || pump(err, &logs, &secrets))).map_err(|error| format!("cannot start a thread: {error}"))?;
        let open = Open::of(set);
        let (served, book) = (Arc::clone(&open), said_to);
        thread::Builder::new().name("azrun-sandbox-doors".to_string()).spawn(move || crate::fault::hold("azrun", &azlin_contain::Wall::new(), "the connections of one sandbox", || served.serve(&asks, &|why| book.line("function-err", why)))).map_err(|error| format!("cannot start a thread: {error}"))?;
        Ok(Box::new(Sandbox { owned, io, control, open, settled_kib: 0 }))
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
        }
    }

    /// The memory that belongs to this process alone and is no copy of a file.
    fn anonymous_kib(&self) -> Option<u64> {
        let pid = locked(&self.process).pid?;
        let text = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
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
        let reach: Vec<Value> = function.reach.iter().map(|(host, port)| json!([host, port])).collect();
        let line = format!("{}\n", json!({ "function": function.name, "reach": reach, "memory_bytes": function.memory_bytes }));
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

#[cfg(all(test, unix))]
#[path = "host_test.rs"]
mod tests;
