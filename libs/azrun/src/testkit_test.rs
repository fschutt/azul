//! What the tests of this crate share: a scratch folder, and a small HTTP app that the tests start as a process of their own (the
//! test program runs itself with the test `fake_app_entry`, which is then the app).
//!
//! The app answers by path: `/health`, `/ok`, `/echo` (the request as text), `/slow?ms=N`, `/big?n=N`, `/nolen?n=N` (a body that
//! ends with the connection), `/die` (the process exits), `/hang` (no answer), `/headers` (the headers an app sets that the runner
//! removes or keeps), `/env?name=NAME`, `/pid`, `/` (a page without an end where the file `front-without-end` is). The file `unhealthy` in the folder named by `AZRUN_FAKE_APP_FLAGS` makes `/health`
//! answer 500, the file `full` there makes it say that the cache of compiled files is full.

use std::{
    cell::Cell,
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use azlin_sdt::{
    sitemeta::{self, Mode as SdtMode, Options},
    sitemeta_run::{Job, When},
};

use crate::{
    callers::{Callers, Listens},
    engine::Engine,
    gate::Gate,
    instance::{Context, Instance, SiteShared},
    limits::Limits,
    logs::Logs,
    mounts,
    network::Network,
    networks::Networks,
    plan::{Announce, Mode, Plan},
    ports::PortPool,
    runner::Runner,
    server::Server,
};

/// A visitor who sends ten bytes after each of his pauses. The pauses are given in seconds, and they pass on a clock that only he moves, so a test
/// does not wait for them.
pub struct Pauses {
    left: std::vec::IntoIter<u64>,
    clock: Rc<Cell<Instant>>,
}

impl Read for Pauses {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let Some(seconds) = self.left.next() else { return Ok(0) };
        self.clock.set(self.clock.get() + Duration::from_secs(seconds));
        buffer[..10].fill(b'a');
        Ok(10)
    }
}

/// Such a visitor, and his clock.
pub fn pauses(seconds: &[u64]) -> (BufReader<Pauses>, impl Fn() -> Instant) {
    let clock = Rc::new(Cell::new(Instant::now()));
    (BufReader::new(Pauses { left: seconds.to_vec().into_iter(), clock: Rc::clone(&clock) }), move || clock.get())
}

/// A process at `port` that nobody calls.
pub fn at(port: u16) -> Listens {
    Listens { port, from: 30_208..=30_719 }
}

/// A folder that is removed when this is dropped.
pub struct Scratch(PathBuf);

impl Scratch {
    #[must_use]
    pub fn new(name: &str) -> Scratch {
        // `create_dir` fails when the folder exists, so two tests of one program never share a folder; the name is short because a unix
        // socket path may hold 104 bytes on macOS.
        let base = std::env::temp_dir();
        let mut number = 0u32;
        loop {
            let dir = base.join(format!("azrun-{name}-{}-{number}", std::process::id()));
            match std::fs::create_dir(&dir) {
                Ok(()) => return Scratch(dir),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => number += 1,
                Err(error) => panic!("{}: {error}", dir.display()),
            }
        }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An app that swaps a folder of its own for a link to a folder of another site, and back, as fast as it can. Example: `uploads/2026` is a
/// folder with `a.png`; a moment later `uploads/2026` is a link to `other-site/uploads/2026`, which has an `a.png` too. Whoever looks at a path
/// first and opens it then can get the file of the other site.
pub struct Swapper {
    stop: Arc<AtomicBool>,
    swaps: Arc<AtomicU64>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Swapper {
    /// Starts to swap `folder`, which is there, for a link to `foreign`.
    #[must_use]
    pub fn start(folder: &Path, foreign: &Path) -> Swapper {
        let (at, link, aside) = (folder.to_path_buf(), folder.with_extension("link"), folder.with_extension("aside"));
        std::os::unix::fs::symlink(foreign, &link).unwrap();
        let (stop, swaps) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU64::new(0)));
        let (stopped, counted) = (Arc::clone(&stop), Arc::clone(&swaps));
        let thread = thread::spawn(move || {
            let mut made = 0;
            while !stopped.load(Ordering::Relaxed) {
                for (from, to) in [(&at, &aside), (&link, &at), (&at, &link), (&aside, &at)] {
                    // The runner may have made a folder of this name in the moment where there was none: it gives way.
                    while std::fs::rename(from, to).is_err() {
                        made += 1;
                        let _ = std::fs::rename(to, to.with_extension(format!("made{made}")));
                    }
                }
                counted.fetch_add(1, Ordering::Relaxed);
            }
        });
        Swapper { stop, swaps, thread: Some(thread) }
    }

    /// The numbers 0, 1, 2 and so on, one for each try of a test. They end when there were `least` tries, a hundred swaps meanwhile and a hundred
    /// tries that worked: the test adds 1 to `worked` for each of those. On a busy computer that takes more tries. A program that refuses every
    /// request while the folder is swapped would keep all foreign files safe too, and is red here after two minutes.
    pub fn tries<'a>(&'a self, least: usize, worked: &'a Cell<u64>) -> impl Iterator<Item = usize> + 'a {
        const EACH: u64 = 100;
        let (first, began) = (self.swaps.load(Ordering::Relaxed), Instant::now());
        (0..).take_while(move |number| {
            let (swaps, worked) = (self.swaps.load(Ordering::Relaxed) - first, worked.get());
            let enough = swaps >= EACH && worked >= EACH;
            assert!(enough || began.elapsed() < Duration::from_secs(120), "{swaps} swaps in two minutes, and {worked} of {number} tries worked");
            *number < least || !enough
        })
    }

    /// Ends it, with the folder back in its place. What the test tried before has to work from here on.
    pub fn stop(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
    }
}

impl Drop for Swapper {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Runs `work` and says whether it came to its end within ten seconds. Example: opening a named pipe waits until somebody writes to it.
pub fn ends(work: impl FnOnce() + Send + 'static) -> bool {
    let (done, wait) = std::sync::mpsc::channel();
    thread::spawn(move || {
        work();
        let _ = done.send(());
    });
    wait.recv_timeout(Duration::from_secs(10)).is_ok()
}

/// The command that starts the fake app: this test program, running the test `fake_app_entry`.
#[must_use]
pub fn fake_app_command() -> Vec<String> {
    vec![std::env::current_exe().unwrap().display().to_string(), "fake_app_entry".to_string(), "--nocapture".to_string(), "--test-threads".to_string(), "1".to_string()]
}

/// An `sdt.toml` of the author's form for a site that runs the fake app (the port comes in `AZRUN_FAKE_APP_PORT`).
#[must_use]
pub fn author_toml(host: &str, limits: &str, extra: &str) -> String {
    author_toml_env(host, limits, "", extra)
}

/// [`author_toml`] with more lines in `[run.env]`.
#[must_use]
pub fn author_toml_env(host: &str, limits: &str, env_extra: &str, extra: &str) -> String {
    author_toml_full(host, limits, "", env_extra, extra)
}

/// [`author_toml_env`] with more lines in `[run]` (`overlap = true`).
#[must_use]
pub fn author_toml_full(host: &str, limits: &str, run_extra: &str, env_extra: &str, extra: &str) -> String {
    let command: Vec<String> = fake_app_command().iter().map(|word| format!("{word:?}")).collect();
    format!(
        "format = 2\n[site]\nname = \"Test\"\nhosts = [\"{host}\"]\nkind = \"wasix\"\n[run]\nmodule = \"files/app.wasm\"\ncommand = [{}]\nworkdir = \"/app\"\nsecrets = [\"APP_SECRET\"]\n{run_extra}\nlimits = {{ {limits} }}\n\
         [run.env]\nAZRUN_FAKE_APP_PORT = \"${{PORT}}\"\nAZRUN_TEST_SECRET = \"${{secret:APP_SECRET}}\"\nHOST_SEEN = \"${{HOST}}\"\n{env_extra}\n\
         [[run.mount]]\nguest = \"/app\"\nfrom = \"tree\"\n[[run.mount]]\nguest = \"/data/db\"\npersist = \"db\"\nquota_mb = 1\nexclusive = true\n\
         [health]\npath = \"/health\"\nexpect = [200]\nwait_seconds = 20\ninterval_seconds = 5\nfail_after = 2\n{extra}",
        command.join(", ")
    )
}

fn respond(stream: &mut TcpStream, status: &str, headers: &[(&str, &str)], body: &[u8], with_length: bool) {
    let mut head = format!("HTTP/1.1 {status}\r\nConnection: close\r\n");
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    if with_length {
        head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn serve_one(mut stream: TcpStream) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let mut headers = Vec::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        headers.push(line.trim_end().to_string());
    }
    let length = headers.iter().find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:").and_then(|value| value.trim().parse::<usize>().ok())).unwrap_or(0);
    let mut body = vec![0u8; length];
    let _ = reader.read_exact(&mut body);
    let mut words = request_line.split_whitespace();
    let (method, target) = (words.next().unwrap_or(""), words.next().unwrap_or("/"));
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let number = |key: &str| query.split('&').find_map(|pair| pair.strip_prefix(&format!("{key}="))).and_then(|value| value.parse::<usize>().ok()).unwrap_or(0);
    match path {
        "/health" => {
            if let Some(ms) = std::env::var("AZRUN_FAKE_APP_HEALTH_MS").ok().and_then(|text| text.parse().ok()) {
                thread::sleep(Duration::from_millis(ms));
            }
            let flags = std::env::var("AZRUN_FAKE_APP_FLAGS").unwrap_or_default();
            if !flags.is_empty() && Path::new(&flags).join("unhealthy").exists() {
                respond(&mut stream, "500 Internal Server Error", &[], b"unhealthy", true);
            } else if !flags.is_empty() && Path::new(&flags).join("full").exists() {
                respond(&mut stream, "200 OK", &[(crate::phpwire::FULL_HEADER, "full")], b"ok", true);
            } else {
                respond(&mut stream, "200 OK", &[], b"ok", true);
            }
        }
        // The first page of an app that comes to no end.
        "/" if Path::new(&std::env::var("AZRUN_FAKE_APP_FLAGS").unwrap_or_default()).join("front-without-end").exists() => {
            while stream.write_all(b"x").is_ok() {
                thread::sleep(Duration::from_millis(100));
            }
        }
        "/ok" => respond(&mut stream, "200 OK", &[("Content-Type", "text/plain")], b"ok", true),
        "/echo" => {
            let mut text = format!("{method} {target}\n");
            for header in &headers {
                text.push_str(header);
                text.push('\n');
            }
            text.push('\n');
            let mut bytes = text.into_bytes();
            bytes.extend_from_slice(&body);
            respond(&mut stream, "200 OK", &[("Content-Type", "text/plain")], &bytes, true);
        }
        "/slow" => {
            thread::sleep(Duration::from_millis(number("ms") as u64));
            respond(&mut stream, "200 OK", &[], b"slow", true);
        }
        "/big" => respond(&mut stream, "200 OK", &[("Content-Type", "text/plain")], &vec![b'x'; number("n")], true),
        "/nolen" => respond(&mut stream, "200 OK", &[("Content-Type", "text/plain")], &vec![b'y'; number("n")], false),
        // Answers that the app breaks off: ten bytes of a hundred, and chunks without the last one.
        "/half" => drop(stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 100\r\n\r\n0123456789")),
        "/halfchunks" => drop(stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nTransfer-Encoding: chunked\r\n\r\na\r\n0123456789\r\n")),
        "/die" => std::process::exit(3),
        "/hang" => thread::sleep(Duration::from_secs(3600)),
        // Three pages without an end: one that computes, one that writes and does not care who reads, one that waits for an answer of its database.
        "/computes" => loop {
            std::hint::spin_loop();
        },
        "/writes" => {
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n");
            while stream.write_all(&[b'x'; 1024]).is_ok() || query == "whoever-reads" {
                thread::sleep(Duration::from_millis(1));
            }
        }
        "/waits" => {
            let database = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let _ = TcpStream::connect(database.local_addr().unwrap()).unwrap().read(&mut [0u8; 1]);
        }
        // It writes a little, and computes for ever.
        "/begins" => {
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\nhello");
            thread::sleep(Duration::from_secs(3600));
        }
        "/headers" => respond(&mut stream, "200 OK", &[("X-Powered-By", "fake"), ("Server", "fake"), ("Set-Cookie", "a=b; Path=/"), ("Set-Cookie", "c=d"), ("X-Kept", "yes")], b"headers", true),
        "/env" => {
            let name = query.strip_prefix("name=").unwrap_or("");
            respond(&mut stream, "200 OK", &[], std::env::var(name).unwrap_or_default().as_bytes(), true);
        }
        "/pid" => respond(&mut stream, "200 OK", &[], std::process::id().to_string().as_bytes(), true),
        _ => respond(&mut stream, "404 Not Found", &[], b"no such path", true),
    }
}

// ---- a runner of one site, for the tests of the instance, the jobs, the forwarder and the runner ----

pub struct Rig {
    pub scratch: Scratch,
    pub ctx: Arc<Context>,
    pub site: Arc<SiteShared>,
}

pub fn test_limits() -> Limits {
    Limits { restart_waits: [0; 6], failed_starts: 3, kill_after_seconds: 1, memory_grace_seconds: 1, ran_well_seconds: 60, ..Limits::default() }
}

pub fn rig(limits: Limits) -> Rig {
    let scratch = Scratch::new("instance");
    let probe = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let first = probe.local_addr().unwrap().port().min(65_000);
    drop(probe);
    let limits = Limits { port_first: first, port_last: first + 29, ..limits };
    let site = Arc::new(SiteShared::new(Logs::open(None, &limits), Gate::new(1)));
    let ctx = Arc::new(Context { home: scratch.path().join("home"), engine: Engine::Direct, ports: PortPool::new(limits.port_first, limits.port_last), callers: Arc::new(Callers::find(&(limits.port_first..=limits.port_last)).unwrap()), compiled: Default::default(), limits, crews: Default::default(), caps: Default::default(), on_disk: Default::default(), versions: Default::default(), sandboxes: Default::default() });
    Rig { scratch, ctx, site }
}

/// Gives the apps of a rig memory caps in a folder that no kernel looks at, and returns the folder.
pub fn with_caps(rig: &mut Rig) -> PathBuf {
    let home = rig.scratch.path().join("caps");
    std::fs::create_dir(&home).unwrap();
    Arc::get_mut(&mut rig.ctx).unwrap().caps = Arc::new(crate::cap::Caps::at(home.clone(), 4096));
    home
}

pub fn plan(rig: &Rig, version: u64, limits_toml: &str, env_extra: &str) -> Plan {
    plan_full(rig, version, Mode::Live, limits_toml, "", env_extra)
}

/// A plan with a mode and more lines in `[run]` and `[run.env]`; the version folder has its `sdt.toml` (author form) and `tree/`.
pub fn plan_full(rig: &Rig, version: u64, mode: Mode, limits_toml: &str, run_extra: &str, env_extra: &str) -> Plan {
    let dir = version_dir(rig, version, limits_toml, run_extra, env_extra);
    let text = std::fs::read_to_string(dir.join("sdt.toml")).unwrap();
    let meta = sitemeta::parse(&text, &Options { mode: SdtMode::Author, program_version: "0.2.0".to_string() }, &azlin_sdt::limits::Limits::default()).unwrap();
    Plan::from_meta(&Announce { site: "blog.test".to_string(), version, dir, mode, secrets: vec![("APP_SECRET".to_string(), "test-secret-value".to_string())], relay: None, outside: None, apart: false }, &meta).unwrap()
}

/// A live plan whose `sdt.toml` has `extra` after its tables (a route, for example).
pub fn plan_with_toml(rig: &Rig, version: u64, limits_toml: &str, extra: &str) -> Plan {
    let dir = rig.scratch.path().join(format!("version-{version}"));
    std::fs::create_dir_all(dir.join("tree")).unwrap();
    let text = author_toml_full("blog.test", limits_toml, "", "", extra);
    std::fs::write(dir.join("sdt.toml"), &text).unwrap();
    let meta = sitemeta::parse(&text, &Options { mode: SdtMode::Author, program_version: "0.2.0".to_string() }, &azlin_sdt::limits::Limits::default()).unwrap();
    Plan::from_meta(&Announce { site: "blog.test".to_string(), version, dir, mode: Mode::Live, secrets: vec![("APP_SECRET".to_string(), "test-secret-value".to_string())], relay: None, outside: None, apart: false }, &meta).unwrap()
}

/// Writes the folder of a version (`sdt.toml` in the author's form and an empty `tree/`) and returns it.
pub fn version_dir(rig: &Rig, version: u64, limits_toml: &str, run_extra: &str, env_extra: &str) -> PathBuf {
    let dir = rig.scratch.path().join(format!("version-{version}"));
    std::fs::create_dir_all(dir.join("tree")).unwrap();
    std::fs::write(dir.join("sdt.toml"), author_toml_full("blog.test", limits_toml, run_extra, env_extra, "")).unwrap();
    dir
}

/// The runner of a rig (its sites are read in the author's form).
pub fn runner(rig: &Rig) -> Arc<Runner> {
    Runner::start(Arc::clone(&rig.ctx), SdtMode::Author).unwrap()
}

/// The command of a job that does what `mode` says (see `fake_job_entry`).
pub fn fake_job_command(mode: &str) -> Vec<String> {
    let mut command = vec![std::env::current_exe().unwrap().display().to_string(), "fake_job_entry".to_string(), "--nocapture".to_string(), "--test-threads".to_string(), "1".to_string()];
    command.push(format!("jobmode-{mode}"));
    command
}

/// A job of a plan.
pub fn job(name: &str, mode: &str, when: When, timeout_seconds: u64) -> Job {
    Job { name: name.to_string(), command: fake_job_command(mode), when, timeout_seconds }
}

pub fn start(rig: &Rig, plan: Plan) -> Arc<Instance> {
    let mounts = mounts::prepare(&rig.ctx.home, &plan, false, 1000).unwrap();
    Instance::start(plan, &rig.ctx, &rig.site, mounts).unwrap()
}


/// A runner that listens on a socket, with the fake app as its site `blog.test`; the server and the runner stop when this is dropped.
pub struct Running {
    pub rig: Rig,
    pub networks: Arc<Networks>,
    /// The network that the tests call about, and its runner.
    pub network: Network,
    pub runner: Arc<Runner>,
    pub server: Server,
    pub socket: PathBuf,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.server.stop();
        self.networks.shutdown();
        self.server.wait();
    }
}

/// The name of a network, another one for each number.
pub fn network(number: u8) -> Network {
    Network::parse(&format!("{number:032x}.1")).unwrap()
}

pub fn running(limits: Limits) -> Running {
    let mut rig = rig(limits);
    let networks = Networks::new(rig.ctx.in_the_home(rig.ctx.home.clone()), SdtMode::Author);
    let network = network(1);
    let runner = networks.of(&network).unwrap();
    rig.ctx = Arc::clone(runner.context());
    let socket = rig.scratch.path().join("s");
    let listener = crate::server::bind(&socket).unwrap();
    let server = Server::spawn(Arc::clone(&networks), listener, socket.clone(), crate::unit::Began::ByHand);
    Running { rig, networks, network, runner, server, socket }
}

/// Announces version `version` of `blog.test` over the socket, as the proxy does.
pub fn announce(running: &Running, version: u64, mode: &str, limits_toml: &str) {
    let dir = version_dir(&running.rig, version, limits_toml, "", "");
    let body = serde_json::json!({ "site": "blog.test", "version": version, "dir": dir.display().to_string(), "mode": mode, "secrets": { "APP_SECRET": "s3cret-value" } }).to_string();
    let reply = crate::client::post_json(&running.socket, &running.network, "/v1/version", &body).unwrap();
    assert_eq!(reply.status, 200, "{}", reply.text());
}

/// Announces a live version and waits until it is the live one.
pub fn live(running: &Running, version: u64, limits_toml: &str) {
    announce(running, version, "live", limits_toml);
    for _ in 0..400 {
        if running.runner.lookup("blog.test", None).is_ok() {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("the version did not become live");
}

/// Runs only when the test program was started as the fake app (`AZRUN_FAKE_APP_PORT` is set); a plain test run returns at once.
#[test]
fn fake_app_entry() {
    let Ok(port) = std::env::var("AZRUN_FAKE_APP_PORT") else { return };
    let Ok(port) = port.parse::<u16>() else { return };
    if let Ok(delay) = std::env::var("AZRUN_FAKE_APP_START_DELAY_MS") {
        thread::sleep(Duration::from_millis(delay.parse().unwrap_or(0)));
    }
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
    for stream in listener.incoming().flatten() {
        thread::spawn(move || serve_one(stream));
    }
}

/// Runs only as a job (`AZRUN_FAKE_JOB_DIR` is set). The last word of the command says what it does: `ok` writes a file in the folder,
/// `fail` exits with 3, `sleep` waits for half a minute, `hold` writes `hold.started`, waits a second and writes `hold.ended`,
/// `append` adds a line to `count.txt`, `grow` makes the database that `where.txt` names longer, `env` writes the environment it was given into `env.txt`.
#[test]
fn fake_job_entry() {
    let Ok(dir) = std::env::var("AZRUN_FAKE_JOB_DIR") else { return };
    let dir = PathBuf::from(dir);
    let mode = std::env::args().last().unwrap_or_default();
    match mode.strip_prefix("jobmode-").unwrap_or("") {
        "ok" => std::fs::write(dir.join("ok.ran"), "ran").unwrap(),
        "fail" => std::process::exit(3),
        "sleep" => thread::sleep(Duration::from_secs(30)),
        "hold" => {
            std::fs::write(dir.join("hold.started"), "x").unwrap();
            thread::sleep(Duration::from_secs(1));
            std::fs::write(dir.join("hold.ended"), "x").unwrap();
        }
        "grow" => {
            let database = std::fs::read_to_string(dir.join("where.txt")).unwrap();
            std::fs::OpenOptions::new().append(true).open(database).unwrap().write_all(&[0u8; 4096]).unwrap();
        }
        "append" => {
            let mut file = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("count.txt")).unwrap();
            writeln!(file, "x").unwrap();
        }
        "env" => {
            let mut text = String::new();
            for name in ["HOST_SEEN", "AZRUN_TEST_SECRET", "AZRUN_FAKE_APP_PORT", "USER"] {
                text.push_str(&format!("{name}={}\n", std::env::var(name).unwrap_or_else(|_| "-".to_string())));
            }
            std::fs::write(dir.join("env.txt"), text).unwrap();
        }
        _ => {}
    }
}

#[test]
fn a_scratch_folder_exists_while_it_lives_and_is_gone_after() {
    let path;
    {
        let scratch = Scratch::new("kit");
        path = scratch.path().to_path_buf();
        assert!(path.is_dir());
    }
    assert!(!path.exists());
}
