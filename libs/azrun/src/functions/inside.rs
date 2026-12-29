//! The host of the sandboxes: `azrun sandbox-host`, a process that has the engine and one compiled program and splits off a process for each
//! sandbox. What the runner and the host say to each other is described in [`super::host`].
//!
//! - The engine and the program are loaded once. A child has them without a copy, because nobody writes to them, and it can be ended for real
//!   with a signal, which a sandbox that is a thread of a larger program cannot.
//! - The process is split while it has one thread, before the engine starts any. That is why each sandbox starts its program anew: a program
//!   that has started already has threads. It is also what makes two sandboxes two: each has its own random numbers and addresses.
//! - A sandbox sees the files of its package and the server tree of the site ([`ReadOnly`]), and the rest is in its own memory: `/tmp`, and the
//!   PHP file of the runner. It has no network but [`Doors`], and it opens no socket of any kind itself, and a limit for its memory that the system keeps. Behind these walls of the
//!   engine stand the ones of the kernel ([`split::confine`]): the process itself can change no file of the machine, read none but the tree,
//!   and open no TCP connection.
//! - The program is one of a package, or a file that the site brought ([`super::own`]). The second is compiled by a process of its own (`--task compile`),
//!   which ends after that.

use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr},
    num::NonZeroUsize,
    os::{
        fd::{AsFd, AsRawFd, BorrowedFd},
        unix::{fs::MetadataExt, net::UnixStream, process::ExitStatusExt},
    },
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;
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

use super::{doors::Word, kept::Kept, own, readonly::ReadOnly, GUEST_FOLDER, PHP_PROGRAM};
use crate::{
    child,
    engine::Landlock,
    sys::split::{self, Side},
};

/// The memory of the engine itself in a sandbox, beside the one of the program: the stacks of its threads and its tables.
const ENGINE_BYTES: u64 = 96 * 1024 * 1024;
/// What a call may take over the memory of its function before the system says no: buffers of the engine that grow with the work.
const SLACK_BYTES: u64 = 16 * 1024 * 1024;
/// The threads a program may start in its sandbox.
const GUEST_THREADS: usize = 16;
/// The threads that compile the program of a site. The others of the machine stay with the visitors.
const OWN_COMPILER_THREADS: usize = 2;
/// The start of every program that the engine runs: the letters of WebAssembly and the version 1. The engine would read text as well.
static HEAD: &[u8] = b"\0asm\x01\0\0\0";
/// The names under which a program asks for the calls of the system.
static SYSTEM_CALLS: [&str; 5] = ["wasi", "wasi_unstable", "wasi_snapshot_preview1", "wasix_32v1", "wasix_64v1"];
/// The descriptors a sandbox may have open.
const FILES: u64 = 512;
/// The bytes in flight in each direction of a connection.
const BUFFER: usize = 64 * 1024;

/// A place that a program in a sandbox can connect to.
#[derive(Clone, Debug)]
struct Door {
    host: String,
    port: u16,
}

/// The network of a sandbox: the places that the function of the call may use, and nothing else. A name has an address that exists only
/// here, and a connection to it is one that the runner made ([`super::doors`]). There is no way to another address, not even to the machine itself.
#[derive(Clone, Debug)]
struct Doors {
    doors: Arc<Mutex<Vec<Door>>>,
    /// The way on which the runner gives the connections: one question after the other.
    way: Arc<Mutex<UnixStream>>,
    /// Where the connections are made and copied: the thread of the program that asks for one is no part of it.
    tasks: tokio::runtime::Handle,
}

impl Doors {
    fn new(tasks: tokio::runtime::Handle, way: UnixStream) -> Doors {
        Doors { doors: Arc::default(), way: Arc::new(Mutex::new(way)), tasks }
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
        let guest = self.tasks.spawn(open(Arc::clone(&self.way), door, local, peer)).await.map_err(|_| NetworkError::ConnectionReset)??;
        Ok(Box::new(guest))
    }
}

/// Asks the runner for the connection behind a door, and passes the bytes between it and the program.
async fn open(way: Arc<Mutex<UnixStream>>, door: Door, local: SocketAddr, peer: SocketAddr) -> virtual_net::Result<TcpSocketHalf> {
    // drop: the way is one line and one answer, and a panic between them ends the sandbox
    let asked = tokio::task::spawn_blocking(move || super::doors::ask(&way.lock().unwrap_or_else(PoisonError::into_inner), &door.host, door.port)).await.map_err(|_| NetworkError::ConnectionReset)?;
    let out = match asked {
        Ok(Ok(connection)) => connection,
        Ok(Err(Word::TimedOut)) => return Err(NetworkError::TimedOut),
        Ok(Err(Word::Refused | Word::Open)) => return Err(NetworkError::ConnectionRefused),
        Err(_) => return Err(NetworkError::ConnectionReset),
    };
    let out = out.set_nonblocking(true).and_then(|()| tokio::net::UnixStream::from_std(out)).map_err(|_| NetworkError::ConnectionReset)?;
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

/// Where the program is.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Program {
    /// A program of a package of the tools folder.
    InPackage { file: PathBuf, name: String },
    /// The file that a site brought.
    OfTheSite(PathBuf),
}

/// What the process is for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Task {
    /// Splits off sandboxes, which open their connections at this socket of the runner.
    Serve { socket: PathBuf },
    /// Compiles the program of a site into the cache folder and says how that went ([`own::Word`]).
    Compile { module: PathBuf },
}

/// The command line of the host.
#[derive(Debug)]
struct Args {
    program: Program,
    cache: PathBuf,
    task: Task,
    landlock: Landlock,
}

impl Args {
    fn parse(words: &[String]) -> Result<Args, String> {
        let (mut package, mut name, mut module, mut cache, mut socket, mut compile, mut landlock) = (None, None, None, None, None, false, Landlock::Needed);
        let mut rest = words.iter();
        while let Some(word) = rest.next() {
            let value = rest.next().filter(|value| !value.is_empty()).ok_or_else(|| format!("{word} needs a value"))?;
            match word.as_str() {
                "--package" => package = Some(PathBuf::from(value)),
                "--program" => name = Some(value.clone()),
                "--module" => module = Some(PathBuf::from(value)),
                "--cache" => cache = Some(PathBuf::from(value)),
                "--socket" => socket = Some(PathBuf::from(value)),
                "--task" if value == "compile" => compile = true,
                "--landlock" if value == "without" => landlock = Landlock::GoWithout,
                _ => return Err(format!("{word} {value} is no flag of the sandbox host")),
            }
        }
        let program = match (package, name, module) {
            (Some(file), Some(name), None) => Program::InPackage { file, name },
            (None, None, Some(module)) => Program::OfTheSite(module),
            _ => return Err("--package and --program are needed, or --module".to_string()),
        };
        let task = match (compile, socket, &program) {
            (false, Some(socket), _) => Task::Serve { socket },
            (true, None, Program::OfTheSite(module)) => Task::Compile { module: module.clone() },
            _ => return Err("--socket is needed, or --task compile with --module".to_string()),
        };
        Ok(Args { program, cache: cache.ok_or("--cache is needed")?, task, landlock })
    }
}

/// The program as the engine starts it.
enum Runs {
    InPackage { package: BinaryPackage, name: String },
    Alone,
}

/// What every sandbox shares.
struct Loaded {
    engine: Engine,
    module: Module,
    runs: Runs,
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

/// The compiled program that `kept` has.
fn read(engine: &Engine, kept: &Kept) -> Result<Module, String> {
    // SAFETY: the file was written by this program, into a folder that only its user can write (the cache of the engine has the same trust),
    // and it took its name when it was whole. The program of a site is compiled into a folder of its version alone.
    #[allow(unsafe_code)]
    kept.read(|file| unsafe { Module::deserialize_from_file_unchecked(engine, file) }.map_err(|error| error.to_string()))
}

/// The engine for the program of a site, the bytes of the program, and the place of the compiled one.
fn own_program(file: &Path, cache: &Path) -> Result<(Engine, Vec<u8>, wasmer_types::ModuleHash, Kept), String> {
    let mut compiler = Cranelift::default();
    compiler.num_threads(NonZeroUsize::new(OWN_COMPILER_THREADS).unwrap_or(NonZeroUsize::MIN));
    let engine: Engine = EngineBuilder::new(compiler).set_features(Some(features())).engine().into();
    let bytes = fs::read(file).map_err(|error| format!("{}: {error}", file.display()))?;
    let hash = wasmer_types::ModuleHash::new(&bytes);
    let kept = Kept::new(cache, &format!("{hash}-{}", engine.deterministic_id()));
    Ok((engine, bytes, hash, kept))
}

/// Why a program that was compiled cannot serve all the same.
fn unfit(module: &Module) -> Option<String> {
    if let Some(import) = module.imports().functions().find(|import| !SYSTEM_CALLS.contains(&import.module())) {
        return Some(format!("it asks for the function {} of {}, which the server does not have: build it for the target wasm32-wasip1", import.name(), import.module()));
    }
    let starts = module.exports().functions().any(|export| export.name() == "_start");
    (!starts).then(|| "it has no start: build it as a program (src/main.rs) and not as a library".to_string())
}

/// Compiles the program of a site, when the folder does not have it yet.
fn compile(file: &Path, cache: &Path) -> own::Word {
    let work = || -> Result<own::Word, String> {
        let (engine, bytes, _, kept) = own_program(file, cache)?;
        if kept.is_there()? {
            return Ok(own::Word::Compiled);
        }
        if !bytes.starts_with(HEAD) {
            return Ok(own::Word::Broken("it is no WebAssembly program".to_string()));
        }
        // A fault of the compiler at this program comes again at the next try.
        let module = match azlin_contain::on_this_thread(|| Module::new(&engine, &bytes)) {
            Ok(Ok(module)) => module,
            Ok(Err(error)) => return Ok(own::Word::Broken(error.to_string())),
            Err(fault) => return Ok(own::Word::Broken(format!("the compiler has a fault at {}", crate::fault::place(&fault)))),
        };
        if let Some(why) = unfit(&module) {
            return Ok(own::Word::Broken(why));
        }
        kept.write(|part| module.serialize_to_file(part).map_err(|error| format!("{}: {error}", part.display())))?;
        Ok(own::Word::Compiled)
    };
    work().unwrap_or_else(own::Word::Failed)
}

/// Loads the program. `None` when it was compiled just now: that takes threads, so the host starts again.
fn load(args: &Args) -> Result<Option<Loaded>, String> {
    match &args.program {
        Program::InPackage { file, name } => load_from_package(file, name, &args.cache),
        Program::OfTheSite(file) => {
            let (engine, _, hash, kept) = own_program(file, &args.cache)?;
            if !kept.is_there()? {
                return Err(format!("{} is not compiled yet", file.display()));
            }
            let module = read(&engine, &kept)?;
            Ok(Some(Loaded { engine, module, runs: Runs::Alone, hash }))
        }
    }
}

fn load_from_package(file: &Path, name: &str, cache: &Path) -> Result<Option<Loaded>, String> {
    let engine: Engine = EngineBuilder::new(Cranelift::default()).set_features(Some(features())).engine().into();
    let container = wasmer_package::utils::from_disk(file).map_err(|error| format!("{}: {error}", file.display()))?;
    let reader = tokio::runtime::Builder::new_current_thread().build().map_err(|error| error.to_string())?;
    let package = {
        let _inside = reader.enter();
        let runtime = runtime_on(reader.handle().clone(), &engine, SharedCache::new(), None);
        reader.block_on(BinaryPackage::from_webc(&container, &runtime)).map_err(|error| format!("{}: {error:#}", file.display()))?
    };
    drop(reader);
    let command = package.get_command(name).ok_or_else(|| format!("{} has no program {name}", file.display()))?;
    let hash = *command.hash();
    let kept = Kept::new(cache, &format!("{hash}-{}", engine.deterministic_id()));
    if !kept.is_there()? {
        let module = Module::new(&engine, command.atom_ref().as_ref()).map_err(|error| format!("{name} cannot be compiled: {error}"))?;
        kept.write(|part| module.serialize_to_file(part).map_err(|error| format!("{}: {error}", part.display())))?;
        return Ok(None);
    }
    let module = read(&engine, &kept)?;
    Ok(Some(Loaded { engine, module, runs: Runs::InPackage { package, name: name.to_string() }, hash }))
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

/// The places in the list `key` of an order: `[["127.0.0.1", 3306]]`.
fn places(order: &Value, key: &str) -> Vec<Door> {
    let door = |to: &Value| Some(Door { host: to.get(0)?.as_str()?.to_ascii_lowercase(), port: u16::try_from(to.get(1)?.as_u64()?).ok()? });
    order.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(door).collect()
}

/// Answers the runner, which says before the call what the function of the call may use.
fn obey(control: UnixStream, doors: &Doors, own: &Memory) {
    let Ok(mut back) = control.try_clone() else { return };
    for line in BufReader::new(control).lines() {
        let Ok(line) = line else { return };
        let Ok(grant) = serde_json::from_str::<Value>(&line) else { return };
        doors.add(places(&grant, "reach"));
        let memory = grant.get("memory_bytes").and_then(Value::as_u64).unwrap_or(0);
        let done = own.allow(memory.saturating_add(SLACK_BYTES));
        if back.write_all(if done.is_ok() { b"ok\n" } else { b"no\n" }).is_err() {
            return;
        }
    }
}

/// What a guest that got out of its engine would try first, tried from here: each try and what came of it, for the test that reads the log. A try
/// that comes through is harmless: it opens a port or makes an empty file.
#[cfg(feature = "real-engine-tests")]
fn try_the_walls(when: &str, args: &Args, socket: &Path, tree: &Path) {
    // The folder with the trees of the other sites and versions, and the one with their compiled programs.
    let beside = |path: &Path| path.parent().map_or(Ok(()), |above| fs::read_dir(above).map(drop));
    let mut tries: Vec<(&str, std::io::Result<()>)> = vec![
        ("trees-of-others", beside(tree)),
        ("programs-of-others", beside(&args.cache)),
        ("change-of-the-tree", fs::File::create(tree.join("tried")).map(drop)),
        ("socket-of-the-runner", UnixStream::connect(socket).map(drop)),
        ("tcp", std::net::TcpListener::bind("127.0.0.1:0").map(drop)),
        ("udp", std::net::UdpSocket::bind("127.0.0.1:0").map(drop)),
        ("file-of-the-system", fs::read("/etc/passwd").map(drop)),
        // Without a byte in it: the limit for the size of a file is 0 here, and the system ends a process that goes over it (signal 25).
        ("new-file", fs::File::create(args.cache.join("tried")).map(drop)),
        ("program", std::process::Command::new("/bin/true").status().map(drop)),
    ];
    match &args.program {
        Program::InPackage { file, .. } => tries.push(("package", fs::read(file).map(drop))),
        // It lies in the tree of its site, which the sandbox reads.
        Program::OfTheSite(_) => {}
    }
    for (what, done) in tries {
        eprintln!("tried {when} {what}: {}", done.map_or_else(|error| error.raw_os_error().map_or_else(|| error.to_string(), |code| format!("error {code}")), |()| "OPEN".to_string()));
    }
}

/// The life of a sandbox, in the child. Gives the exit code of the program.
fn live(loaded: &Loaded, args: &Args, socket: &Path, order: &Value) -> Result<i32, String> {
    let id = text(order, "start")?;
    let connect = |kind: char| -> Result<UnixStream, String> {
        let mut stream = UnixStream::connect(socket).map_err(|error| format!("the runner cannot be reached: {error}"))?;
        stream.write_all(format!("{id}{kind}").as_bytes()).map_err(|error| format!("the runner cannot be reached: {error}"))?;
        Ok(stream)
    };
    let (io, err, control, way) = (connect('i')?, connect('e')?, connect('c')?, connect('d')?);
    split::stdio(&io, &err).map_err(|error| error.to_string())?;
    drop((io, err));
    let most = order.get("memory_bytes").and_then(Value::as_u64).unwrap_or(0);
    let own = Memory::open()?;
    split::limit_files(FILES).map_err(|error| format!("the limits of the sandbox cannot be set: {error}"))?;
    own.allow(ENGINE_BYTES.saturating_add(most))?;
    let tree = PathBuf::from(text(order, "tree")?);
    #[cfg(feature = "real-engine-tests")]
    try_the_walls("before", args, socket, &tree);
    // While this process has one thread: the others get the walls from it.
    if split::confine(&tree).map_err(|error| format!("the walls of the sandbox cannot be set: {error}"))? == 0 && args.landlock == Landlock::Needed {
        return Err("this kernel has no Landlock: no server function runs without the walls of the kernel".to_string());
    }
    #[cfg(feature = "real-engine-tests")]
    try_the_walls("behind", args, socket, &tree);

    let tasks = tokio::runtime::Builder::new_multi_thread().worker_threads(2).max_blocking_threads(32).enable_all().build().map_err(|error| error.to_string())?;
    let _inside = tasks.enter();
    let doors = Doors::new(tasks.handle().clone(), way);
    doors.add(places(order, "doors"));
    {
        let doors = doors.clone();
        std::thread::Builder::new().name("control".to_string()).spawn(move || obey(control, &doors, &own)).map_err(|error| error.to_string())?;
    }

    let cache = SharedCache::new();
    tasks.block_on(cache.save(loaded.hash, &loaded.engine, &loaded.module)).map_err(|error| error.to_string())?;
    let runtime = runtime_on(tasks.handle().clone(), &loaded.engine, cache, Some(doors));
    let words: Vec<String> = order.get("words").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    let site = virtual_fs::host_fs::FileSystem::new(tasks.handle().clone(), &tree).map_err(|error| format!("{}: {error}", tree.display()))?;
    let mut runner = WasiRunner::new();
    runner.with_args(words);
    runner.with_envs([("HOME", "/tmp"), ("TMPDIR", "/tmp"), ("TZ", "UTC"), ("LANG", "C.UTF-8")]);
    runner.with_mount(text(order, "guest")?.to_string(), Arc::new(ReadOnly::new(Arc::new(site))));
    runner.with_current_dir("/tmp");
    runner.capabilities_mut().threading.max_threads = Some(GUEST_THREADS);
    let runtime = RuntimeOrEngine::Runtime(Arc::new(runtime));
    let ended = match &loaded.runs {
        Runs::InPackage { package, name } => {
            let program = virtual_fs::TmpFileSystem::new();
            tasks.block_on(async {
                let mut file = program.new_open_options().create(true).write(true).open("/azl-fn.php").map_err(|error| error.to_string())?;
                file.write_all(PHP_PROGRAM.as_bytes()).await.map_err(|error| error.to_string())
            })?;
            runner.with_mount(GUEST_FOLDER.to_string(), Arc::new(program));
            runner.run_command(name, package, runtime)
        }
        Runs::Alone => runner.run_wasm(runtime, "functions", loaded.module.clone(), loaded.hash),
    };
    match ended {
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

/// The file that runs, as the kernel keeps it. It is there also when the file has another place by now.
static RUNNING: &str = "/proc/self/exe";

/// What the host starts itself again by. The kernel calls a process after the path that it was started by, and its sandboxes have the same name: by
/// `/usr/local/bin/azrun` they are `azrun`, by `/proc/self/exe` they are `exe`, which looks like a foreign program. `path` counts only while the file
/// there is the one that runs: an update puts the next version in its place, and this host has to go on with its own.
fn again_by(path: Option<PathBuf>, running: &Path) -> PathBuf {
    let file = |path: &Path| fs::metadata(path).ok().map(|meta| (meta.dev(), meta.ino()));
    path.filter(|path| file(path).is_some_and(|one| file(running) == Some(one))).unwrap_or_else(|| running.to_path_buf())
}

/// Runs the host until its standard input closes; then every sandbox is ended. Returns the exit code.
///
/// # Errors
///
/// A sentence for the log of the runner.
pub fn run(words: &[String]) -> Result<i32, String> {
    let args = Args::parse(words)?;
    let socket = match &args.task {
        Task::Serve { socket } => socket.clone(),
        Task::Compile { module } => {
            println!("{}", compile(module, &args.cache).line());
            return Ok(0);
        }
    };
    let Some(loaded) = load(&args)? else {
        // The program is compiled, and the threads that did it are still there: the same command line once more, with one thread.
        use std::os::unix::process::CommandExt;
        let program = again_by(std::env::current_exe().ok(), Path::new(RUNNING));
        let error = std::process::Command::new(program).arg(super::host::HOST_COMMAND_WORD).args(words).exec();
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
                let code = split::stand_alone(parent).map_err(|error| error.to_string()).and_then(|()| live(&loaded, &args, &socket, &order)).unwrap_or_else(|why| {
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
