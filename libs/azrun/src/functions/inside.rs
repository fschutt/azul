//! The host of the sandboxes: `azrun sandbox-host`, a process that has the engine and one compiled program and splits off a process for each
//! sandbox. What the runner and the host say to each other is described in [`super::host`].
//!
//! - The engine and the program are loaded once. A child has them without a copy, because nobody writes to them, and it can be ended for real
//!   with a signal, which a sandbox that is a thread of a larger program cannot.
//! - The process is split while it has one thread, before the engine starts any. That is why each sandbox starts its program anew: a program
//!   that has started already has threads. It is also what makes two sandboxes two: each has its own random numbers and addresses.
//! - A sandbox sees the files of its package and the server tree of the site ([`ReadOnly`]), and the rest is in its own memory: `/tmp`, and the
//!   PHP file of the runner. It has no network but [`Doors`] and a limit for its memory that the system keeps. Behind these walls of the
//!   engine stand the ones of the kernel ([`split::confine`]): the process itself can change no file of the machine, read none but the tree,
//!   and open no TCP connection.

use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr},
    os::{
        fd::{AsFd, AsRawFd, BorrowedFd},
        unix::{net::UnixStream, process::ExitStatusExt},
    },
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use virtual_fs::FileSystem as _;
use virtual_net::{tcp_pair::TcpSocketHalf, NetworkError, UnsupportedVirtualNetworking, VirtualNetworking, VirtualTcpSocket};
use wasmer::{
    sys::{Cranelift, EngineBuilder, Features},
    Engine, Module,
};
use webc::Container;
use wasmer_wasix::{
    bin_factory::BinaryPackage,
    runners::wasi::{RuntimeOrEngine, WasiRunner},
    runtime::{
        module_cache::{ModuleCache, SharedCache},
        package_loader::{load_package_tree, PackageLoader},
        resolver::{PackageSummary, Resolution},
        task_manager::tokio::TokioTaskManager,
    },
    PluggableRuntime,
};

use super::{readonly::ReadOnly, GUEST_FOLDER, PHP_PROGRAM};
use crate::{
    child,
    sys::split::{self, Side},
};

/// The memory of the engine itself in a sandbox, beside the one of the program: the stacks of its threads and its tables.
const ENGINE_BYTES: u64 = 96 * 1024 * 1024;
/// What a call may take over the memory of its function before the system says no: buffers of the engine that grow with the work.
const SLACK_BYTES: u64 = 16 * 1024 * 1024;
/// The threads a program may start in its sandbox.
const GUEST_THREADS: usize = 16;
/// The descriptors a sandbox may have open.
const FILES: u64 = 512;
/// The bytes in flight in each direction of a connection.
const BUFFER: usize = 64 * 1024;
/// How long the proxy may take to connect to a host.
const REACH_WAIT: Duration = Duration::from_secs(15);

/// A place that a program in a sandbox can connect to.
#[derive(Clone, Debug)]
struct Door {
    host: String,
    port: u16,
    socket: PathBuf,
    /// The first line for the other side, which answers it with a line; `None` for a socket that is the place itself.
    hello: Option<String>,
}

/// The network of a sandbox: the places that the function of the call may use, and nothing else. A name has an address that exists only
/// here, and a connection to it is one to a socket of the proxy. There is no way to another address, not even to the machine itself.
#[derive(Clone, Debug)]
struct Doors {
    doors: Arc<Mutex<Vec<Door>>>,
    /// Where the connections are made and copied: the thread of the program that asks for one is no part of it.
    tasks: tokio::runtime::Handle,
}

impl Doors {
    fn new(tasks: tokio::runtime::Handle) -> Doors {
        Doors { doors: Arc::default(), tasks }
    }

    fn list(&self) -> Vec<Door> {
        self.doors.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn add(&self, doors: impl IntoIterator<Item = Door>) {
        self.doors.lock().unwrap_or_else(PoisonError::into_inner).extend(doors);
    }
}

/// The address of a door: what its host says when that is an address, else the one of its place in the list (192.0.2.0/24 belongs to nobody).
fn address_of(doors: &[Door], at: usize) -> IpAddr {
    doors[at].host.parse().unwrap_or_else(|_| {
        // Two ports of one host have one address.
        let first = doors.iter().position(|door| door.host == doors[at].host).unwrap_or(at);
        IpAddr::V4(Ipv4Addr::new(192, 0, 2, u8::try_from(first + 1).unwrap_or(u8::MAX)))
    })
}

#[async_trait::async_trait]
impl VirtualNetworking for Doors {
    async fn resolve(&self, host: &str, _port: Option<u16>, _dns_server: Option<IpAddr>) -> virtual_net::Result<Vec<IpAddr>> {
        let doors = self.list();
        let host = host.trim_end_matches('.');
        let at = doors.iter().position(|door| door.host.eq_ignore_ascii_case(host)).ok_or(NetworkError::AddressNotAvailable)?;
        Ok(vec![address_of(&doors, at)])
    }

    async fn connect_tcp(&self, local: SocketAddr, peer: SocketAddr) -> virtual_net::Result<Box<dyn VirtualTcpSocket + Sync>> {
        let doors = self.list();
        let at = (0..doors.len()).find(|&at| doors[at].port == peer.port() && address_of(&doors, at) == peer.ip()).ok_or(NetworkError::ConnectionRefused)?;
        let door = doors[at].clone();
        let guest = self.tasks.spawn(open(door, local, peer)).await.map_err(|_| NetworkError::ConnectionReset)??;
        Ok(Box::new(guest))
    }
}

/// Opens the socket behind a door and passes the bytes between it and the program.
async fn open(door: Door, local: SocketAddr, peer: SocketAddr) -> virtual_net::Result<TcpSocketHalf> {
    let mut out = tokio::net::UnixStream::connect(&door.socket).await.map_err(|_| NetworkError::ConnectionRefused)?;
    if let Some(hello) = &door.hello {
        let said = async {
            out.write_all(hello.as_bytes()).await?;
            let mut answer = Vec::new();
            // Byte by byte: what follows the line belongs to the program.
            while answer.last() != Some(&b'\n') && answer.len() < 1024 {
                answer.push(out.read_u8().await?);
            }
            std::io::Result::Ok(answer)
        };
        match tokio::time::timeout(REACH_WAIT, said).await {
            Ok(Ok(answer)) if answer == b"ok\n" => {}
            Ok(Ok(answer)) => {
                eprintln!("{}:{} cannot be reached: {}", door.host, door.port, String::from_utf8_lossy(&answer).trim_end());
                return Err(NetworkError::ConnectionRefused);
            }
            Ok(Err(_)) => return Err(NetworkError::ConnectionReset),
            Err(_) => return Err(NetworkError::TimedOut),
        }
    }
    let (guest, host) = TcpSocketHalf::channel(BUFFER, local, peer);
    tokio::spawn(async move {
        let (mut from_out, mut to_out) = out.into_split();
        let (mut to_guest, mut from_guest) = host.split();
        let up = async {
            let _ = tokio::io::copy(&mut from_guest, &mut to_out).await;
            let _ = to_out.shutdown().await;
        };
        let down = async {
            let _ = tokio::io::copy(&mut from_out, &mut to_guest).await;
            let _ = to_guest.close();
        };
        tokio::join!(up, down);
    });
    Ok(guest)
}

/// Gives the parts of the one package that is there. A package that needs another one is refused: nothing is fetched.
#[derive(Debug)]
struct OnlyThisPackage;

#[async_trait::async_trait]
impl PackageLoader for OnlyThisPackage {
    async fn load(&self, summary: &PackageSummary) -> anyhow::Result<Container> {
        anyhow::bail!("the package needs another one ({}), and a sandbox has only its own", summary.pkg.id)
    }

    async fn load_package_tree(&self, root: &Container, resolution: &Resolution, root_is_local_dir: bool) -> anyhow::Result<BinaryPackage> {
        load_package_tree(root, self, resolution, root_is_local_dir).await
    }
}

/// The command line of the host.
#[derive(Debug, Default)]
struct Args {
    package: PathBuf,
    program: String,
    cache: PathBuf,
    socket: PathBuf,
}

impl Args {
    fn parse(words: &[String]) -> Result<Args, String> {
        let mut args = Args::default();
        let mut rest = words.iter();
        while let Some(word) = rest.next() {
            let value = rest.next().ok_or_else(|| format!("{word} needs a value"))?;
            match word.as_str() {
                "--package" => args.package = value.into(),
                "--program" => args.program.clone_from(value),
                "--cache" => args.cache = value.into(),
                "--socket" => args.socket = value.into(),
                _ => return Err(format!("{word} is no flag of the sandbox host")),
            }
        }
        if args.package.as_os_str().is_empty() || args.program.is_empty() || args.cache.as_os_str().is_empty() || args.socket.as_os_str().is_empty() {
            return Err("--package, --program, --cache and --socket are needed".to_string());
        }
        Ok(args)
    }
}

/// What every sandbox shares.
struct Loaded {
    engine: Engine,
    module: Module,
    package: BinaryPackage,
    hash: wasmer_types::ModuleHash,
}

fn features() -> Features {
    let mut features = Features::default();
    features.threads(true).simd(true).bulk_memory(true).multi_value(true).reference_types(true).exceptions(true).tail_call(true).relaxed_simd(true).extended_const(true);
    features
}

fn runtime_on(handle: tokio::runtime::Handle, engine: &Engine, cache: SharedCache, doors: Option<Doors>) -> PluggableRuntime {
    let mut runtime = PluggableRuntime::new(Arc::new(TokioTaskManager::new(handle)));
    runtime.set_engine(engine.clone()).set_module_cache(cache).set_package_loader(OnlyThisPackage);
    match doors {
        Some(doors) => runtime.set_networking_implementation(doors),
        None => runtime.set_networking_implementation(UnsupportedVirtualNetworking::default()),
    };
    runtime
}

/// Loads the package and its compiled program. `None` when the program was compiled just now: that takes threads, so the host starts again.
fn load(args: &Args) -> Result<Option<Loaded>, String> {
    let engine: Engine = EngineBuilder::new(Cranelift::default()).set_features(Some(features())).engine().into();
    let container = wasmer_package::utils::from_disk(&args.package).map_err(|error| format!("{}: {error}", args.package.display()))?;
    let reader = tokio::runtime::Builder::new_current_thread().build().map_err(|error| error.to_string())?;
    let package = {
        let _inside = reader.enter();
        let runtime = runtime_on(reader.handle().clone(), &engine, SharedCache::new(), None);
        reader.block_on(BinaryPackage::from_webc(&container, &runtime)).map_err(|error| format!("{}: {error:#}", args.package.display()))?
    };
    drop(reader);
    let command = package.get_command(&args.program).ok_or_else(|| format!("{} has no program {}", args.package.display(), args.program))?;
    let hash = *command.hash();
    let file = args.cache.join(format!("{hash}-{}.bin", engine.deterministic_id()));
    if !file.is_file() {
        let module = Module::new(&engine, command.atom_ref().as_ref()).map_err(|error| format!("{} cannot be compiled: {error}", args.program))?;
        let part = args.cache.join(format!("{hash}.{}.part", std::process::id()));
        module.serialize_to_file(&part).map_err(|error| format!("{}: {error}", part.display()))?;
        fs::rename(&part, &file).map_err(|error| format!("{}: {error}", file.display()))?;
        return Ok(None);
    }
    // SAFETY: the file was written by this program, into a folder that only its user can write (the cache of the engine has the same trust),
    // and it took its name when it was whole.
    #[allow(unsafe_code)]
    let module = unsafe { Module::deserialize_from_file_unchecked(&engine, &file) }.map_err(|error| format!("{}: {error}", file.display()))?;
    Ok(Some(Loaded { engine, module, package, hash }))
}

/// How much memory this process may write to now. The file is opened before the walls stand: after that it cannot be.
struct Memory(fs::File);

impl Memory {
    fn open() -> Result<Memory, String> {
        fs::File::open("/proc/self/status").map(Memory).map_err(|error| format!("/proc/self/status: {error}"))
    }

    /// The bytes, or `None` when they cannot be told.
    fn bytes(&self) -> Option<u64> {
        use std::os::unix::fs::FileExt;
        let mut buffer = [0u8; 8192];
        let count = self.0.read_at(&mut buffer, 0).ok()?;
        let text = String::from_utf8_lossy(&buffer[..count]);
        let kib = text.lines().find_map(|line| line.strip_prefix("VmData:"))?.split_whitespace().next()?.parse::<u64>().ok()?;
        Some(kib * 1024)
    }

    /// Lets this process take `more` bytes from here on.
    fn allow(&self, more: u64) -> Result<(), String> {
        let now = self.bytes().ok_or("the memory of the sandbox cannot be measured")?;
        split::limit_memory(now.saturating_add(more)).map_err(|error| format!("the memory of the sandbox cannot be limited: {error}"))
    }
}


fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value.get(key).and_then(Value::as_str).ok_or_else(|| format!("the order to start has no {key}"))
}

/// Answers the runner, which says before the call what the function of the call may use.
fn obey(control: UnixStream, order: &Value, doors: &Doors, own: &Memory) {
    let (site, version) = (order.get("site").cloned().unwrap_or(Value::Null), order.get("version").cloned().unwrap_or(Value::Null));
    let reach_socket = order.get("reach_socket").and_then(Value::as_str).map(PathBuf::from);
    let Ok(mut back) = control.try_clone() else { return };
    for line in BufReader::new(control).lines() {
        let Ok(line) = line else { return };
        let Ok(grant) = serde_json::from_str::<Value>(&line) else { return };
        let function = grant.get("function").cloned().unwrap_or(Value::Null);
        let reach = grant.get("reach").and_then(Value::as_array).into_iter().flatten().filter_map(|to| {
            let (host, port) = (to.get(0)?.as_str()?.to_ascii_lowercase(), u16::try_from(to.get(1)?.as_u64()?).ok()?);
            let hello = format!("{}\n", json!({ "site": site, "version": version, "function": function, "host": host, "port": port }));
            Some(Door { host, port, socket: reach_socket.clone()?, hello: Some(hello) })
        });
        doors.add(reach);
        let memory = grant.get("memory_bytes").and_then(Value::as_u64).unwrap_or(0);
        let done = own.allow(memory.saturating_add(SLACK_BYTES));
        if back.write_all(if done.is_ok() { b"ok\n" } else { b"no\n" }).is_err() {
            return;
        }
    }
}

/// The life of a sandbox, in the child. Gives the exit code of the program.
fn live(loaded: &Loaded, args: &Args, order: &Value) -> Result<i32, String> {
    let id = text(order, "start")?;
    // When the memory of the machine ends, the kernel takes this process, and not the runner or an app of a site.
    if let Err(error) = fs::write("/proc/self/oom_score_adj", "1000") {
        eprintln!("the sandbox cannot be marked as the first to end: {error}");
    }
    let connect = |kind: char| -> Result<UnixStream, String> {
        let mut stream = UnixStream::connect(&args.socket).map_err(|error| format!("the runner cannot be reached: {error}"))?;
        stream.write_all(format!("{id}{kind}").as_bytes()).map_err(|error| format!("the runner cannot be reached: {error}"))?;
        Ok(stream)
    };
    let (io, err, control) = (connect('i')?, connect('e')?, connect('c')?);
    split::stdio(&io, &err).map_err(|error| error.to_string())?;
    drop((io, err));
    let most = order.get("memory_bytes").and_then(Value::as_u64).unwrap_or(0);
    let own = Memory::open()?;
    split::limit_files(FILES).map_err(|error| format!("the limits of the sandbox cannot be set: {error}"))?;
    own.allow(ENGINE_BYTES.saturating_add(most))?;
    let tree = PathBuf::from(text(order, "tree")?);
    // While this process has one thread: the others get the walls from it.
    if split::confine(&tree).map_err(|error| format!("the walls of the sandbox cannot be set: {error}"))? == 0 {
        eprintln!("this kernel has no Landlock: the sandbox has the walls of the engine only");
    }

    let tasks = tokio::runtime::Builder::new_multi_thread().worker_threads(2).max_blocking_threads(32).enable_all().build().map_err(|error| error.to_string())?;
    let _inside = tasks.enter();
    let doors = Doors::new(tasks.handle().clone());
    doors.add(order.get("doors").and_then(Value::as_array).into_iter().flatten().filter_map(|door| {
        Some(Door { host: door.get("host")?.as_str()?.to_string(), port: u16::try_from(door.get("port")?.as_u64()?).ok()?, socket: door.get("socket")?.as_str()?.into(), hello: None })
    }));
    {
        let (order, doors) = (order.clone(), doors.clone());
        std::thread::Builder::new().name("control".to_string()).spawn(move || obey(control, &order, &doors, &own)).map_err(|error| error.to_string())?;
    }

    let cache = SharedCache::new();
    tasks.block_on(cache.save(loaded.hash, &loaded.engine, &loaded.module)).map_err(|error| error.to_string())?;
    let runtime = runtime_on(tasks.handle().clone(), &loaded.engine, cache, Some(doors));
    let words: Vec<String> = order.get("words").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    let site = virtual_fs::host_fs::FileSystem::new(tasks.handle().clone(), &tree).map_err(|error| format!("{}: {error}", tree.display()))?;
    let program = virtual_fs::TmpFileSystem::new();
    tasks.block_on(async {
        let mut file = program.new_open_options().create(true).write(true).open("/azl-fn.php").map_err(|error| error.to_string())?;
        file.write_all(PHP_PROGRAM.as_bytes()).await.map_err(|error| error.to_string())
    })?;
    let mut runner = WasiRunner::new();
    runner.with_args(words);
    runner.with_envs([("HOME", "/tmp"), ("TMPDIR", "/tmp"), ("TZ", "UTC"), ("LANG", "C.UTF-8")]);
    runner.with_mount(text(order, "guest")?.to_string(), Arc::new(ReadOnly::new(Arc::new(site))));
    runner.with_mount(GUEST_FOLDER.to_string(), Arc::new(program));
    runner.with_current_dir("/tmp");
    runner.capabilities_mut().threading.max_threads = Some(GUEST_THREADS);
    match runner.run_command(&args.program, &loaded.package, RuntimeOrEngine::Runtime(Arc::new(runtime))) {
        Ok(()) => Ok(0),
        Err(error) => {
            if let Some(wasmer_wasix::WasiError::Exit(code)) = error.chain().find_map(|cause| match cause.downcast_ref::<wasmer_wasix::WasiRuntimeError>() {
                Some(wasmer_wasix::WasiRuntimeError::Wasi(error)) => Some(error),
                _ => None,
            }) {
                return Ok(code.raw());
            }
            eprintln!("the sandbox ended: {error:#}");
            Ok(70)
        }
    }
}

/// The children of the host, by ID and by number.
#[derive(Default)]
struct Children {
    by_id: HashMap<String, u32>,
}

/// Runs the host until its standard input closes; then every sandbox is ended. Returns the exit code.
///
/// # Errors
///
/// A sentence for the log of the runner.
pub fn run(words: &[String]) -> Result<i32, String> {
    let args = Args::parse(words)?;
    let Some(loaded) = load(&args)? else {
        // The program is compiled, and the threads that did it are still there: the same command line once more, with one thread.
        use std::os::unix::process::CommandExt;
        let error = std::process::Command::new("/proc/self/exe").arg(super::host::HOST_COMMAND_WORD).args(words).exec();
        return Err(format!("the host cannot start again: {error}"));
    };
    let signals = split::child_signals().map_err(|error| error.to_string())?;
    // The way of the orders and the one of the answers get numbers of their own: 0, 1 and 2 are taken over in a child.
    let (orders, mut answers) = own_ways()?;
    say(&mut answers, &json!({ "ready": true }))?;
    let mut reader = BufReader::new(orders);
    let mut children = Children::default();
    loop {
        // What the reader has already is taken first: nothing more may come for it.
        let (has_order, _) = if reader.buffer().contains(&b'\n') { (true, false) } else { split::wait_for(reader.get_ref().as_raw_fd(), signals.as_raw_fd()).map_err(|error| error.to_string())? };
        split::drain(&signals);
        while let Some((pid, status)) = split::reap() {
            let id = children.by_id.iter().find(|(_, have)| **have == pid).map(|(id, _)| id.clone());
            if let Some(id) = id {
                children.by_id.remove(&id);
                say(&mut answers, &json!({ "ended": id, "how": child::describe(Some(status)), "signal": status.signal() }))?;
            }
        }
        if !has_order {
            continue;
        }
        let mut line = String::new();
        if reader.read_line(&mut line).map_or(0, |count| count) == 0 {
            // The runner has gone. The children end with this process as well; this is for what they started.
            for pid in children.by_id.values() {
                crate::sys::signal_group(*pid, true);
            }
            return Ok(0);
        }
        let Ok(order) = serde_json::from_str::<Value>(&line) else { continue };
        if let Some(pid) = order.get("kill").and_then(Value::as_str).and_then(|id| children.by_id.get(id)) {
            crate::sys::signal_group(*pid, true);
        }
        let Some(id) = order.get("start").and_then(Value::as_str) else { continue };
        let parent = std::process::id();
        match split::fork() {
            Ok(Side::Child) => {
                // The child works with none of the ways of the host.
                drop((reader, answers, signals));
                let code = split::stand_alone(parent).map_err(|error| error.to_string()).and_then(|()| live(&loaded, &args, &order)).unwrap_or_else(|why| {
                    eprintln!("the sandbox did not begin: {why}");
                    71
                });
                split::leave(code);
            }
            Ok(Side::Parent(pid)) => {
                children.by_id.insert(id.to_string(), pid);
                say(&mut answers, &json!({ "started": id, "pid": pid }))?;
            }
            Err(error) => say(&mut answers, &json!({ "ended": id, "how": format!("no process: {error}") }))?,
        }
    }
}

fn say(answers: &mut fs::File, value: &Value) -> Result<(), String> {
    answers.write_all(format!("{value}\n").as_bytes()).map_err(|error| format!("the runner is gone: {error}"))
}

/// The standard input and output under numbers above 2. They are read and written without the locks of the standard library: a process that
/// splits while it holds one of them gives its child a lock that nobody opens.
fn own_ways() -> Result<(fs::File, fs::File), String> {
    let copy = |fd: BorrowedFd<'_>| -> Result<fs::File, String> { fd.try_clone_to_owned().map(fs::File::from).map_err(|error| error.to_string()) };
    Ok((copy(std::io::stdin().as_fd())?, copy(std::io::stdout().as_fd())?))
}

#[cfg(test)]
#[path = "inside_test.rs"]
mod tests;
