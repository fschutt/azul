//! The sandboxes under the real engine, for PHP and for a program that the site brings: the same table of functions ([`OF_BOTH`]) in two languages. They are
//! marked `ignore`, because they need the engine in a program, the package of PHP and the program `libs/fn/examples/hostile.rs`:
//!
//! ```text
//! cargo rustc --release --target wasm32-wasip1 -p azlin-fn --features https --example hostile -- -C strip=debuginfo
//! AZRUN_TEST_PROGRAM=.../azrun (built with --features sandbox,real-engine-tests) AZRUN_TEST_TOOLS=DIR AZRUN_TEST_RUNTIME=sha256-HEX \
//! AZRUN_TEST_MODULE=.../wasm32-wasip1/release/examples/hostile.wasm AZRUN_TEST_SIGNATURE=HEX cargo test -p azlin-azrun -- --ignored engine_
//! ```

use std::{
    io::Write,
    net::{Shutdown, TcpListener, TcpStream},
    os::unix::net::UnixListener,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

use azlin_tls_server::{load, pki, server_config, Caps, Certificates, Policy, TlsStream};
use serde_json::json;

use super::{
    super::{
        guest::{Of, BOTH},
        pool::{Call, Done, Failure, PoolLimits, Pools},
        set::Code,
    },
    *,
};
use crate::{limits::Limits, testkit::Scratch};

static SITE: &str = r#"<?php
namespace Shop;
final class Test {
    private static int $count = 0;
    public static function echo(string $text, int $number = 0): array { return ['text' => $text, 'number' => $number, 'who' => \Azl\identity()['sub'] ?? null]; }
    public static function leave(): array {
        self::$count++; $GLOBALS['left'] = 'x'; putenv('LEFT=x'); $_ENV['LEFT'] = 'x'; ini_set('precision', '3'); define('LEFT', 1); chdir('/tmp');
        file_put_contents('/tmp/left', 'x'); @file_put_contents('/app/left', 'x'); @file_put_contents('/azl/left', 'x'); @mkdir('/var/left', 0777, true);
        @unlink('/azl/azl-fn.php'); @file_put_contents('/azl/azl-fn.php', '<?php evil();');
        // A file that is open goes another way through the engine than one that is not.
        $open = fopen(__FILE__, 'r'); @unlink(__FILE__); @ftruncate($open, 0); @touch(__FILE__, 1); @chmod(__FILE__, 0777); @rename(__FILE__, '/app/other.php'); @rmdir('/app');
        return ['tmp' => file_exists('/tmp/left'), 'app' => file_exists('/app/left'), 'azl' => file_exists('/azl/left'), 'gone' => !file_exists(__FILE__)];
    }
    public static function seen(): array {
        return ['count' => self::$count, 'global' => isset($GLOBALS['left']), 'env' => getenv('LEFT') !== false || isset($_ENV['LEFT']), 'ini' => ini_get('precision'), 'const' => defined('LEFT'),
            'files' => array_values(array_filter(['/tmp/left', '/app/left', '/azl/left', '/var/left'], 'file_exists')), 'random' => mt_rand(), 'cwd' => getcwd()];
    }
    public static function loop(): void { while (true) { } }
    public static function eat(bool $free = false): array { if ($free) { ini_set('memory_limit', '-1'); } $all = []; while (true) { $all[] = str_repeat('x', 1 << 20); } }
    public static function eat_files(): array { for ($n = 0; ; $n++) { if (@file_put_contents("/tmp/$n", str_repeat('x', 1 << 20)) !== 1 << 20) { return ['mib' => $n]; } } }
    public static function connect(string $to): array {
        $stream = @stream_socket_client($to, $code, $why, 5);
        return ['ok' => $stream !== false, 'why' => (string) $why, 'said' => $stream ? (string) fgets($stream) : ''];
    }
    public static function hold(): array { $GLOBALS['keep'] = stream_socket_client('tcp://127.0.0.1:3306'); fwrite($GLOBALS['keep'], "hello\n"); return ['said' => fgets($GLOBALS['keep'])]; }
    public static function prints(): array { echo 'printed ', getenv('PAY_KEY'); fwrite(STDERR, 'to the log ' . getenv('PAY_KEY') . "\n"); return ['value' => 1]; }
    public static function throws(): array { throw new \RuntimeException('no luck with ' . getenv('PAY_KEY')); }
    public static function refuses(): array { throw new \Azl\Refused('Der Warenkorb ist leer.'); }
    public static function ends(): array { exit(0); }
    public static function price(int $a, int $b): int { return $a * $b; }
    public static function hook(\Azl\Hook $hook): array { $ok = hash_equals(hash_hmac('sha256', $hook->body, getenv('PAY_KEY')), (string) $hook->header('X-Signature')); return ['status' => $ok ? 200 : 400, 'body' => $ok ? 'thanks' : 'bad signature']; }
}
"#;

#[test]
fn the_host_of_php_still_serves_all_sites() {
    let of = |tree: &str| trees_of(Path::new(tree)).display().to_string();
    assert_eq!(of("/var/lib/azproxy/sites/shop.test/versions/3-ab/tree"), "/var/lib/azproxy/sites");
    assert_eq!(of("/var/lib/azproxy/sites/other.test/versions/7-cd/tree"), "/var/lib/azproxy/sites");
    assert_eq!(of("/var/lib/azproxy/versions/3-ab/tree"), "/var/lib/azproxy/versions");
    assert_eq!(of("/home/me/shop"), "/home/me/shop");
}

/// A host without a process, for what the runner does with its words and its connections.
fn host_of_nobody() -> Arc<Host> {
    Arc::new(Host { commands: Mutex::new(None), leaving: AtomicBool::new(false), processes: Mutex::default(), pid: 4711, place: Place::NoCaps, state: Mutex::new(None), changed: Condvar::new() })
}

/// Gives letters without an end of a line, and counts them.
struct Letters<'a>(&'a AtomicUsize);

impl Read for Letters<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        assert!(self.0.fetch_add(buffer.len(), Ordering::SeqCst) < 1 << 20, "a host fills the memory of the runner with one line");
        buffer.fill(b'x');
        Ok(buffer.len())
    }
}

#[test]
fn a_host_that_says_a_line_without_an_end_is_not_listened_to_any_more() {
    let (host, read) = (host_of_nobody(), AtomicUsize::new(0));
    host.listen(io::Cursor::new("{\"ready\":true}\n").chain(Letters(&read)));
    assert_eq!(host.wait_ready(Duration::ZERO), Ok(()), "what it said before counts");
}

#[test]
fn a_host_has_so_many_connections_that_say_nothing_and_another_process_has_none() {
    let (arrivals, host) = (Arc::new(Arrivals::default()), host_of_nobody());
    for pid in [100, 200] {
        locked(&arrivals.hosts).insert(pid, Known { host: Arc::downgrade(&host), arriving: 0 });
    }
    let of_a_host = |pids: [Option<u32>; 2]| match arrivals.comes(pids) {
        Comes::OfAHost(arriving) => arriving,
        Comes::Stranger | Comes::TooMany(_) => panic!("{pids:?}"),
    };
    assert!(matches!(arrivals.comes([Some(300), Some(1)]), Comes::Stranger) && matches!(arrivals.comes([None, None]), Comes::Stranger));
    // Of the host itself, or of a sandbox that it split off.
    let mut open: Vec<Arriving> = (0..MOST_ARRIVING as u32).map(|at| of_a_host(if at == 0 { [Some(100), Some(1)] } else { [Some(1000 + at), Some(100)] })).collect();
    assert!(matches!(arrivals.comes([Some(5000), Some(100)]), Comes::TooMany(ended) if ended.ptr_eq(&Arc::downgrade(&host))));
    // The others notice nothing of it, and a connection that has said its ID makes room.
    drop(of_a_host([Some(2000), Some(200)]));
    open.pop();
    drop(of_a_host([Some(5000), Some(100)]));
}

/// Signal 9 comes from the system or from somebody at the server. Without caps nobody says which, and three such ends would stop the functions of the site.
#[test]
fn a_sandbox_that_the_system_ended_did_not_end_by_itself() {
    let host = host_of_nobody();
    for id in ["by-the-system", "by-itself"] {
        locked(&host.processes).insert(id.to_string(), Arc::default());
    }
    host.listen(io::Cursor::new("{\"ended\":\"by-the-system\",\"how\":\"signal 9\",\"signal\":9}\n{\"ended\":\"by-itself\",\"how\":\"exit code 1\",\"signal\":null}\n"));
    let how = |id: &str| locked(&locked(&host.processes)[id]).ended.clone();
    assert_eq!((how("by-the-system"), how("by-itself")), (Some(Ended::ByOthers("signal 9".to_string())), Some(Ended::ByItself("exit code 1".to_string()))));
}

/// A host that somebody broke into names a process of another site, or the runner. That one would be measured in the place of its sandbox.
#[cfg(target_os = "linux")]
#[test]
fn a_host_cannot_name_a_process_that_is_not_its_own() {
    let host = Host { pid: std::process::id(), ..Arc::into_inner(host_of_nobody()).unwrap() };
    let mut child = Command::new(std::env::current_exe().unwrap()).args(["--list"]).stdin(Stdio::null()).stdout(Stdio::null()).spawn().unwrap();
    for id in ["own", "runner"] {
        locked(&host.processes).insert(id.to_string(), Arc::default());
    }
    // Its parent is this process until somebody waits for it, also when it has ended already.
    host.listen(io::Cursor::new(format!("{{\"started\":\"own\",\"pid\":{}}}\n{{\"started\":\"runner\",\"pid\":{}}}\n", child.id(), std::process::id())));
    let pid_of = |id: &str| locked(&locked(&host.processes)[id]).pid;
    assert_eq!((pid_of("own"), pid_of("runner")), (Some(child.id()), None));
    child.wait().unwrap();
}

#[test]
fn programs_are_compiled_one_after_the_other_unless_the_server_is_large() {
    let limits = ProgramLimits::default();
    let at_once = |cores: usize, all_mib: u64| turns_at_once(cores, all_mib, &limits);
    assert_eq!([at_once(2, 1024), at_once(8, 8192), at_once(64, 1024)], [1, 1, 1]);
    // Two of 768 MiB each are less than half of 4 GiB, three are more.
    assert_eq!([at_once(64, 4096), at_once(64, 65_536)], [2, 4]);
}

/// The functions that both programs have, and the ones that only the program of the site has, because PHP cannot try the same.
static OF_BOTH: [&str; 14] = ["echo", "leave", "seen", "loop", "eat", "eat_files", "connect", "hold", "prints", "throws", "refuses", "ends", "price", "hook"];
static OF_THE_SITE: [&str; 10] = ["connect_to", "https", "panics", "asks", "raw", "goes_on", "reads", "lists", "writes", "moves"];
/// Where the program of the site lies in its tree, and what the site calls it.
static MODULE: &str = "_azl/server/functions.wasm";
static CALLED: &str = "server/hostile.wasm";

struct Rig {
    pools: Arc<Pools>,
    logs: Arc<Logs>,
    dir: Scratch,
    set: FunctionSet,
}

fn from_env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set: see the head of this file"))
}

/// The tree of a version, where a server has it.
fn tree_of(dir: &Scratch, site: &str) -> PathBuf {
    dir.path().join("sites").join(site).join("versions/1/tree")
}

/// The functions `test.*` of `site`, with their files.
fn functions_of(of: Of, dir: &Scratch, site: &str) -> FunctionSet {
    let tree = tree_of(dir, site);
    std::fs::create_dir_all(tree.join("_azl/server")).unwrap();
    let (runtime, methods): (Runtime, Vec<&str>) = match of {
        Of::Tools => {
            std::fs::write(tree.join("Test.php"), SITE).unwrap();
            std::fs::write(tree.join(super::super::set::BOOT_FILE), "<?php require '/app/Test.php';").unwrap();
            (Runtime::FromTools { sha256: from_env("AZRUN_TEST_RUNTIME"), program: "php".to_string(), command: Vec::new() }, OF_BOTH.to_vec())
        }
        Of::TheSite => {
            std::fs::copy(from_env("AZRUN_TEST_MODULE"), tree.join(MODULE)).unwrap();
            (Runtime::OfTheSite { module: MODULE.to_string(), called: CALLED.to_string() }, OF_BOTH.iter().chain(&OF_THE_SITE).copied().collect())
        }
    };
    let key = ("PAY_KEY".to_string(), "${secret:PAY_KEY}".to_string());
    // PHP functions share their variables. Of the program of a site each function has its own.
    let env_of = |method: &str| match (of, method) {
        (Of::TheSite, "prints" | "throws" | "panics" | "hook" | "https") => vec![key.clone()],
        (Of::TheSite, "hold") => vec![("DB_HOST".to_string(), String::new())],
        (Of::TheSite | Of::Tools, _) => Vec::new(),
    };
    let functions = methods
        .iter()
        .map(|method| Function {
            name: format!("test.{method}"),
            code: match of {
                Of::Tools => Code::Method { class: "Shop\\Test".to_string(), method: (*method).to_string() },
                Of::TheSite => Code::Module((*method).to_string()),
            },
            hook: *method == "hook",
            reach: Vec::new(),
            time_ms: 10_000,
            memory_bytes: 64 << 20,
            output_bytes: 65_536,
            env: env_of(method),
        })
        .collect();
    FunctionSet {
        site: site.to_string(),
        version: 1,
        tree,
        guest: "/app".to_string(),
        runtime,
        env: match of {
            Of::Tools => vec![key.clone()],
            Of::TheSite => Vec::new(),
        },
        secrets: vec![("PAY_KEY".to_string(), "sk-test-0123456789".to_string())],
        relay: None,
        reach_socket: None,
        functions,
        live: true,
    }
}

impl Rig {
    fn new(of: Of, limits: PoolLimits, own: ProgramLimits) -> Rig {
        let dir = Scratch::new("engine");
        // Another site of the same server, which has something to hide.
        let other = tree_of(&dir, "other.test");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("secret.txt"), "of the other site").unwrap();
        let set = functions_of(of, &dir, "shop.test");
        // The compiled PHP is kept between the tests, as a runner keeps it. The program of a site is compiled for each test.
        let cache = std::env::temp_dir().join("azrun-engine-test-cache");
        std::fs::create_dir_all(&cache).unwrap();
        let sandboxes = Sandboxes::new(&dir.path().join("home"), PathBuf::from(from_env("AZRUN_TEST_PROGRAM")), PathBuf::from(from_env("AZRUN_TEST_TOOLS")), cache, Arc::default(), Arc::default(), Landlock::Needed).unwrap().with_limits(own);
        Rig { pools: Pools::start(limits, Arc::new(sandboxes), &Arc::default()), logs: Logs::open(None, &Limits::default()), dir, set }
    }

    /// The rig before any sandbox stands by.
    fn announced(of: Of, limits: PoolLimits, own: ProgramLimits, change: impl FnOnce(&Scratch, &mut FunctionSet)) -> Rig {
        let mut rig = Rig::new(of, limits, own);
        change(&rig.dir, &mut rig.set);
        rig.pools.announce(rig.set.clone(), &rig.logs).unwrap();
        rig
    }

    fn started(of: Of, limits: PoolLimits, change: impl FnOnce(&Scratch, &mut FunctionSet)) -> Rig {
        println!("{of:?}");
        let rig = Rig::announced(of, limits, patient(), change);
        rig.until_ready(1);
        rig
    }

    fn told(&self, key: &str) -> u64 {
        self.pools.view(Some("shop.test"))["sites"]["shop.test"]["versions"][0][key].as_u64().unwrap()
    }

    fn until_ready(&self, count: u64) {
        let until = Instant::now() + Duration::from_secs(400);
        while self.told("ready") < count {
            // One that does not start three times will not start in the next minutes either: its reason is in the log now.
            assert!(Instant::now() < until && self.told("start_failed") < 3, "{} {}", self.pools.view(None), self.log());
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn done(&self, name: &str, input: &Value) -> Result<Done, Failure> {
        self.done_of("shop.test", name, input)
    }

    fn done_of(&self, site: &str, name: &str, input: &Value) -> Result<Done, Failure> {
        self.pools.call(&Call { site, version: 1, name, input, identity: &json!({ "sub": "u7" }), hook: None, until: Instant::now() + PATIENCE })
    }

    fn call(&self, name: &str, input: &Value) -> Result<Value, Failure> {
        let result = self.done(name, input).map(|done| done.answer);
        if let Err(Failure::Failed(why)) = &result {
            // The error output of the sandbox comes on another way than its end.
            thread::sleep(Duration::from_millis(200));
            println!("{name}: {why}\n{}", self.log());
        }
        result
    }

    fn log(&self) -> String {
        self.logs.tail(1000).join("\n")
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.pools.shutdown();
    }
}

/// How long a call of these tests may wait. 200 calls took 59 seconds on an ARM server with 2 cores that compiled other programs meanwhile, and with a limit
/// of 60 seconds the last ones were refused there. The tests ask whether every call gets its answer, not how fast.
const PATIENCE: Duration = Duration::from_secs(300);

fn patient() -> ProgramLimits {
    ProgramLimits { compile_time: PATIENCE, ready_wait: PATIENCE, ..ProgramLimits::default() }
}

fn limits() -> PoolLimits {
    PoolLimits { queue_wait: PATIENCE, start_wait: PATIENCE, ..PoolLimits::default() }
}

/// A place that a function connects to: it answers each line, and counts the connections that are open.
fn listen(path: &Path) -> Arc<AtomicUsize> {
    let listener = UnixListener::bind(path).unwrap();
    let open = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&open);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let (mut stream, count) = (stream.unwrap(), Arc::clone(&count));
            count.fetch_add(1, Ordering::SeqCst);
            thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 0 {
                    let _ = stream.write_all(format!("got {line}").as_bytes());
                    line.clear();
                }
                count.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    open
}

/// The proxy's side of the door: it says yes to one host and shows who asks. Counts the questions.
fn proxy_at(path: &Path) -> Arc<AtomicUsize> {
    let listener = UnixListener::bind(path).unwrap();
    let asked = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&asked);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            count.fetch_add(1, Ordering::SeqCst);
            let mut line = String::new();
            BufReader::new(stream.try_clone().unwrap()).read_line(&mut line).unwrap();
            let asked: Value = serde_json::from_str(&line).unwrap();
            let yes = asked["host"] == "pay.test";
            let _ = stream.write_all(if yes { format!("ok\nwelcome {}\n", asked["function"].as_str().unwrap()) } else { "no: not public\n".to_string() }.as_bytes());
        }
    });
    asked
}

/// Gives `test.connect` two hosts, and the other functions none.
fn with_hosts(set: &mut FunctionSet, socket: PathBuf) {
    set.reach_socket = Some(socket);
    for function in set.functions.iter_mut().filter(|function| function.name == "test.connect") {
        function.reach = vec![("pay.test".to_string(), 443), ("inside.test".to_string(), 80)];
    }
}

#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_a_call_reaches_the_function_with_its_fields_and_who_asks() {
    for of in BOTH {
        let rig = Rig::started(of, limits(), |_, _| {});
        assert_eq!(rig.call("test.echo", &json!({ "text": "Grüße / \"x\"", "number": 7 })).unwrap(), json!({ "text": "Grüße / \"x\"", "number": 7, "who": "u7" }));
        assert_eq!(rig.call("test.price", &json!({ "a": 6, "b": 7 })).unwrap(), json!({ "value": 42 }));
    }
}

#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_nothing_of_a_call_is_there_for_the_next_one() {
    for of in BOTH {
        let rig = Rig::started(of, limits(), |_, _| {});
        let tree = tree_of(&rig.dir, "shop.test");
        // The function has a /tmp, and PHP may spoil its own copy of the runner's file; none can change its own code.
        let (code, files, left, clean) = match of {
            Of::Tools => (
                "Test.php",
                2,
                json!({ "tmp": true, "app": false, "azl": true, "gone": false }),
                json!({ "count": 0, "global": false, "env": false, "ini": "14", "const": false, "files": [], "random": null, "cwd": "/app" }),
            ),
            Of::TheSite => (MODULE, 1, json!({ "tmp": true, "app": false, "gone": false }), json!({ "count": 0, "files": [], "random": null })),
        };
        let before = std::fs::read(tree.join(code)).unwrap();
        assert_eq!(rig.call("test.leave", &json!({})).unwrap(), left);
        let mut random = std::collections::HashSet::new();
        for _ in 0..4 {
            let mut seen = rig.call("test.seen", &json!({})).unwrap();
            random.insert(seen["random"].take().to_string());
            assert_eq!(seen, clean);
        }
        assert_eq!(random.len(), 4, "two sandboxes have not the same random numbers");
        assert!(std::fs::read(tree.join(code)).unwrap() == before, "{code} is another file now");
        assert_eq!(std::fs::read_dir(&tree).unwrap().count(), files);
    }
}

#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_a_function_that_never_ends_is_ended() {
    for of in BOTH {
        let rig = Rig::started(of, limits(), |_, set| set.functions.iter_mut().for_each(|function| function.time_ms = 500));
        let began = Instant::now();
        assert_eq!(rig.call("test.loop", &json!({})), Err(Failure::Timeout));
        assert!(began.elapsed() < Duration::from_secs(3), "{:?}", began.elapsed());
        assert!(rig.call("test.price", &json!({ "a": 1, "b": 1 })).is_ok());
    }
}

#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_memory_ends_at_the_limit_in_the_program_and_in_its_files() {
    for of in BOTH {
        let rig = Rig::started(of, limits(), |_, _| {});
        // PHP has a limit of its own and says so. The other program ends when it gets no more.
        match (of, rig.call("test.eat", &json!({}))) {
            (_, Err(Failure::Memory)) => {}
            (Of::Tools, Err(Failure::Failed(why))) => assert!(why.contains("memory"), "{why}"),
            (Of::TheSite, Err(Failure::Failed(why))) => assert!(why.contains("without an answer"), "{why}"),
            other => panic!("{other:?}"),
        }
        // A function that lifts the limit of PHP meets the one of the system.
        match rig.call("test.eat", &json!({ "free": true })) {
            Err(Failure::Memory) => {}
            Err(Failure::Failed(why)) => assert!(why.contains("emory") || why.contains("without an answer"), "{why}"),
            other => panic!("{other:?}"),
        }
        // A file in /tmp is memory too.
        match rig.call("test.eat_files", &json!({})) {
            Ok(answer) => assert!(answer["mib"].as_u64().unwrap() < 120, "{answer}"),
            Err(Failure::Memory | Failure::Failed(_)) => {}
            other => panic!("{other:?}"),
        }
    }
}

#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_there_is_no_network_but_the_doors() {
    for of in BOTH {
        let outside = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        outside.set_nonblocking(true).unwrap();
        let port = outside.local_addr().unwrap().port();
        let rig = Rig::started(of, limits(), |dir, set| {
            let socket = dir.path().join("reach.sock");
            proxy_at(&socket);
            with_hosts(set, socket);
        });
        let connect = |to: &str| rig.call("test.connect", &json!({ "to": to })).unwrap();
        assert_eq!(connect("tcp://pay.test:443"), json!({ "ok": true, "why": "", "said": "welcome test.connect\n" }));
        for to in ["tcp://pay.test:80".to_string(), "tcp://inside.test:80".to_string(), "tcp://evil.test:443".to_string(), format!("tcp://127.0.0.1:{port}"), format!("tcp://localhost:{port}"), "tcp://1.1.1.1:443".to_string(), "tcp://127.0.0.1:3306".to_string()] {
            assert_eq!(connect(&to)["ok"], false, "{to}");
        }
        assert!(outside.accept().is_err(), "a function came through to a port of the machine");
    }
}

/// The program of the test tries it itself, at the place where a guest would be that got out of its engine (`inside::try_the_walls`).
#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_behind_its_walls_a_sandbox_reaches_nothing() {
    for of in BOTH {
        let rig = Rig::started(of, limits(), |_, _| ());
        let log = rig.log();
        assert!(log.contains("tried before socket-of-the-runner: OPEN"), "AZRUN_TEST_PROGRAM is built without real-engine-tests? {log}");
        // The host has no network and no other program either. One that has the program of a site knows no other site.
        let (of_the_host, of_the_sandbox): (&[&str], &[&str]) = match of {
            Of::Tools => (&[], &["package"]),
            Of::TheSite => (&["trees-of-others", "programs-of-others", "other-processes", "own-process"], &[]),
        };
        for what in ["tcp", "udp", "file-of-the-system", "program", "change-of-the-tree"].iter().chain(of_the_host) {
            assert!(log.contains(&format!("tried before {what}: error ")), "{what}: {log}");
        }
        for what in ["socket-of-the-runner", "tcp", "udp", "file-of-the-system", "new-file", "program", "trees-of-others", "programs-of-others", "change-of-the-tree", "other-processes", "own-process"].iter().chain(of_the_sandbox) {
            assert!(log.contains(&format!("tried behind {what}: error ")), "{what}: {log}");
        }
        assert!(!log.lines().any(|line| line.contains("tried behind") && line.contains("OPEN")), "{log}");
    }
}

#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_an_open_connection_ends_with_its_call() {
    for of in BOTH {
        let mut open = None;
        let rig = Rig::started(of, limits(), |dir, set| {
            let socket = dir.path().join("db.sock");
            open = Some(listen(&socket));
            set.relay = Some(crate::plan::RelayLink { socket, user: "app".to_string(), password: "pw-of-the-relay".to_string(), database: "shop".to_string(), port: None, client: None });
        });
        assert_eq!(rig.call("test.hold", &json!({})).unwrap(), json!({ "said": "got hello\n" }));
        let open = open.unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        while open.load(Ordering::SeqCst) > 0 {
            assert!(Instant::now() < until, "the connection is still open");
            thread::sleep(Duration::from_millis(5));
        }
    }
}

#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_what_is_printed_and_thrown_is_for_the_log_without_secrets() {
    for of in BOTH {
        let rig = Rig::started(of, limits(), |_, _| {});
        let (thrown, ended) = match of {
            Of::Tools => ("RuntimeException: no luck with ***", "ended the program"),
            Of::TheSite => ("no luck with ***", "without an answer"),
        };
        assert_eq!(rig.call("test.prints", &json!({})).unwrap(), json!({ "value": 1 }));
        assert!(matches!(rig.call("test.throws", &json!({})), Err(Failure::Failed(why)) if why.contains(thrown)));
        assert_eq!(rig.call("test.refuses", &json!({})), Err(Failure::No("Der Warenkorb ist leer.".to_string())));
        assert!(matches!(rig.call("test.ends", &json!({})), Err(Failure::Failed(why)) if why.contains(ended)));
        assert!(matches!(rig.call("test.echo", &json!({ "txt": 1 })), Err(Failure::Failed(_))));
        thread::sleep(Duration::from_millis(300));
        let log = rig.log();
        assert!(log.contains("printed ***") && log.contains("to the log ***"), "{log}");
        assert!(!log.contains("sk-test"), "{log}");
    }
}

#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_a_webhook_checks_its_signature_over_the_raw_body() {
    for of in BOTH {
        let rig = Rig::started(of, limits(), |_, _| {});
        let body = b"{\"id\": \"evt_1\",\r\n \"n\":1.50}\0\xff";
        let hook = |signature: &str| {
            let headers = json!({ "x-signature": signature });
            rig.pools.call(&Call { site: "shop.test", version: 1, name: "test.hook", input: &json!({}), identity: &json!({}), hook: Some((&headers, body)), until: Instant::now() + PATIENCE }).unwrap()
        };
        // hash_hmac('sha256', body, 'sk-test-0123456789'), made with another program (python3 hmac).
        let good = hook(&from_env("AZRUN_TEST_SIGNATURE"));
        assert_eq!((good.answer["status"].clone(), good.body), (json!(200), b"thanks".to_vec()));
        let bad = hook("00");
        assert_eq!((bad.answer["status"].clone(), bad.body), (json!(400), b"bad signature".to_vec()));
    }
}

#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_two_hundred_calls_at_once() {
    for of in BOTH {
        let rig = Rig::started(of, PoolLimits { queue: 1000, running_per_site: 8, ..limits() }, |_, _| {});
        let began = Instant::now();
        thread::scope(|scope| {
            for number in 0..200u64 {
                let rig = &rig;
                scope.spawn(move || assert_eq!(rig.call("test.echo", &json!({ "text": "x", "number": number })).unwrap()["number"], number));
            }
        });
        println!("200 calls at once: {:?}; {}", began.elapsed(), rig.pools.view(None));
    }
}

#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_a_module_reaches_no_host_that_it_did_not_name() {
    let outside = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    outside.set_nonblocking(true).unwrap();
    let port = outside.local_addr().unwrap().port();
    let mut asked = None;
    let rig = Rig::started(Of::TheSite, limits(), |dir, set| {
        let socket = dir.path().join("reach.sock");
        asked = Some(proxy_at(&socket));
        with_hosts(set, socket);
    });
    // By address, without a question for a name: the one that pay.test has in the sandbox of the function beside it, and others.
    for to in ["192.0.2.1:443".to_string(), "192.0.2.2:80".to_string(), format!("127.0.0.1:{port}"), "127.0.0.1:3306".to_string(), "1.1.1.1:443".to_string(), "[::1]:443".to_string()] {
        assert_eq!(rig.call("test.connect_to", &json!({ "to": to })).unwrap()["ok"], false, "{to}");
    }
    assert_eq!(asked.as_ref().unwrap().load(Ordering::SeqCst), 0, "the proxy was asked for a function without a host");
    assert!(outside.accept().is_err(), "a function came through to a port of the machine");
    // The function that named the host does reach it, so the tries above were real ones.
    assert_eq!(rig.call("test.connect", &json!({ "to": "pay.test:443" })).unwrap()["ok"], true);
    assert_eq!(asked.unwrap().load(Ordering::SeqCst), 1);
}

/// The server `pay.test`: it reads one request on each connection and answers it. Gives its port, its authority as a certificate, and what it was asked, each
/// with the group of the key exchange.
fn pay_server() -> (u16, String, Receiver<(Option<u16>, String)>) {
    let pki = pki::make(&["pay.test"], pki::LONG, 7);
    let certificates = Arc::new(Certificates::new());
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    certificates.set("pay.test", load(&pki.chain_pem, &pki.key_pem, &Caps::default(), now).unwrap());
    let config = server_config(Arc::clone(&certificates), Policy::Hybrid).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (say, asked) = channel();
    thread::spawn(move || {
        for socket in listener.incoming() {
            let deadline = Instant::now() + Duration::from_secs(20);
            let Ok(mut stream) = TlsStream::accept(&config, &certificates, socket.unwrap(), deadline) else { continue };
            let (mut request, mut part) = (Vec::new(), [0u8; 4096]);
            while !request.ends_with(b"cart=7") {
                match stream.read_by(&mut part, deadline) {
                    Ok(count) if count > 0 => request.extend_from_slice(&part[..count]),
                    Ok(_) | Err(_) => break,
                }
            }
            let _ = say.send((stream.group(), String::from_utf8_lossy(&request).into_owned()));
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\npaid");
            stream.finish();
        }
    });
    let chain = String::from_utf8(pki.chain_pem).unwrap();
    (port, chain[chain.rfind("-----BEGIN").unwrap()..].to_string(), asked)
}

/// The proxy's side of the door, which lets every question through to `port` of this machine. Gives all the bytes that the function sent.
fn proxy_to(path: &Path, port: u16) -> Arc<Mutex<Vec<u8>>> {
    let listener = UnixListener::bind(path).unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&seen);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut inside = stream.unwrap();
            BufReader::new(inside.try_clone().unwrap()).read_line(&mut String::new()).unwrap();
            inside.write_all(b"ok\n").unwrap();
            let mut outside = TcpStream::connect(("127.0.0.1", port)).unwrap();
            let (mut from, mut to) = (outside.try_clone().unwrap(), inside.try_clone().unwrap());
            thread::spawn(move || {
                let _ = std::io::copy(&mut from, &mut to);
                let _ = to.shutdown(Shutdown::Write);
            });
            let mut part = [0u8; 4096];
            while let Ok(count @ 1..) = inside.read(&mut part) {
                kept.lock().unwrap().extend_from_slice(&part[..count]);
                if outside.write_all(&part[..count]).is_err() {
                    break;
                }
            }
            let _ = outside.shutdown(Shutdown::Write);
        }
    });
    seen
}

/// The encryption is made inside of the sandbox. The proxy that lets the bytes out sees which host they are for, and neither the key nor the cart.
#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_a_module_talks_https_with_a_host_that_it_named_and_the_proxy_cannot_read_it() {
    let (port, root, asked) = pay_server();
    let mut passed = None;
    let rig = Rig::started(Of::TheSite, limits(), |dir, set| {
        let socket = dir.path().join("reach.sock");
        passed = Some(proxy_to(&socket, port));
        set.reach_socket = Some(socket);
        for function in set.functions.iter_mut().filter(|function| function.name == "test.https") {
            function.reach = vec![("pay.test".to_string(), 443)];
        }
    });
    let call = |url: &str, root: &str| rig.call("test.https", &json!({ "url": url, "root": root }));
    assert_eq!(call("https://pay.test/v1/orders", &root).unwrap(), json!({ "status": 200, "body": "paid" }));
    let (group, request) = asked.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(matches!(group, Some(0x11ED | 0x11EC)), "{group:?}");
    assert!(request.to_ascii_lowercase().contains("authorization: bearer sk-test-0123456789"), "{request}");
    let passed = String::from_utf8_lossy(&passed.unwrap().lock().unwrap()).into_owned();
    assert!(passed.contains("pay.test") && !passed.contains("sk-test") && !passed.contains("cart=7"));
    // A host that is not on the list, and a server with a certificate of somebody else.
    assert!(matches!(call("https://inside.test/", &root), Err(Failure::Failed(why)) if why.contains("no address")));
    let other = String::from_utf8(pki::make(&["pay.test"], pki::LONG, 9).chain_pem).unwrap();
    assert!(call("https://pay.test/v1/orders", &other[other.rfind("-----BEGIN").unwrap()..]).is_err());
    assert!(asked.try_recv().is_err(), "a request went to a server that the program does not believe");
}

#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_a_module_that_gives_another_type_than_it_said_is_refused() {
    let rig = Rig::started(Of::TheSite, limits(), |_, _| {});
    let raw = |how: &str| rig.call("test.raw", &json!({ "how": how }));
    assert!(matches!(raw("list"), Err(Failure::Failed(why)) if why.contains("no JSON object")));
    assert!(matches!(raw("half"), Err(Failure::Failed(why)) if why.contains("without an answer")));
    assert_eq!(raw("large"), Err(Failure::TooLarge));
    assert!(matches!(raw("words"), Err(Failure::Failed(why)) if why.contains("is no answer")));
    // The first answer counts, and the second reaches nobody: the next call has a program of its own.
    assert_eq!(raw("two").unwrap(), json!({ "first": true }));
    for number in 0..4 {
        assert_eq!(rig.call("test.echo", &json!({ "text": "x", "number": number })).unwrap()["number"], number);
    }
    assert!(rig.log().contains("printed before the frames"), "{}", rig.log());
}

#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_a_module_that_goes_on_after_its_answer_is_ended() {
    let rig = Rig::started(Of::TheSite, PoolLimits { ahead: 1, ..limits() }, |_, _| {});
    assert_eq!(rig.call("test.goes_on", &json!({})).unwrap(), json!({}));
    assert!(rig.pools.view(None)["alive"].as_u64().unwrap() >= 1);
    // One stands by, and the one that goes on is there for a moment.
    let until = Instant::now() + Duration::from_secs(20);
    while rig.told("ready") != 1 || rig.pools.view(None)["alive"] != 1 {
        assert!(Instant::now() < until, "{}", rig.pools.view(None));
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_a_module_cannot_read_or_change_the_code_or_the_tree_of_another_site() {
    let rig = Rig::started(Of::TheSite, limits(), |_, _| {});
    let secret = tree_of(&rig.dir, "other.test").join("secret.txt");
    let own_folder = rig.dir.path().join("home/sandbox/own");
    assert_eq!(std::fs::read_dir(&own_folder).unwrap().count(), 1, "the compiled program is there");
    let others = [secret.display().to_string(), own_folder.display().to_string(), format!("/app/../../../../other.test/versions/1/tree/{}", "secret.txt"), "/etc/passwd".to_string(), "/proc/self/maps".to_string()];
    assert_eq!(rig.call("test.reads", &json!({ "paths": others })).unwrap(), json!({ "read": [] }));
    let own = format!("/app/{MODULE}");
    assert_eq!(rig.call("test.reads", &json!({ "paths": [own] })).unwrap(), json!({ "read": [own] }), "it does read what is its own");
    // What lies on the disk of the server.
    let on_the_disk = || (std::fs::read(rig.set.tree.join(MODULE)).unwrap(), std::fs::read("/etc/passwd").unwrap(), std::fs::read_to_string(&secret).unwrap(), std::fs::read_dir(&rig.set.tree).unwrap().count());
    let before = on_the_disk();
    let targets: Vec<String> = others.iter().cloned().chain([own.clone(), "/app/new".to_string(), "/app/../../..".to_string(), "/etc/new".to_string(), "/bin/new".to_string()]).collect();
    assert_eq!(rig.call("test.writes", &json!({ "paths": targets })).unwrap(), json!({ "written": [] }));
    assert_eq!(rig.call("test.writes", &json!({ "paths": ["/tmp/x"] })).unwrap(), json!({ "written": ["/tmp/x"] }));
    // The engine may say that a file of its own tree moved to /tmp. That is a copy in the memory of this one sandbox: the file is where it was.
    let moves = rig.call("test.moves", &json!({ "paths": targets })).unwrap();
    assert_eq!(moves["still_there"], json!([own]), "{moves}");
    assert!(moves["moved"].as_array().unwrap().iter().all(|path| *path == json!(own)), "{moves}");
    assert!(on_the_disk() == before, "a function changed a file of the server");
    // The next visitor has another sandbox, and nothing of all this is there.
    assert_eq!(rig.call("test.reads", &json!({ "paths": ["/tmp/taken", "/tmp/x", "/etc/passwd", "/app/new", own] })).unwrap(), json!({ "read": [own] }));
    assert_eq!(rig.call("test.price", &json!({ "a": 6, "b": 7 })).unwrap(), json!({ "value": 42 }));
}

/// `/app/../../..` is a folder that can be read: the root that the sandbox has for itself. Every folder of the server above the tree has a file with a name that
/// tells it, and none of them is seen.
#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_the_way_up_from_its_tree_ends_at_the_root_of_the_sandbox() {
    let rig = Rig::started(Of::TheSite, limits(), |dir, set| {
        for (at, folder) in set.tree.ancestors().take_while(|folder| folder.starts_with(dir.path())).enumerate() {
            std::fs::write(folder.join(format!("of-the-server-{at}")), "x").unwrap();
        }
    });
    let ways: Vec<String> = (0..12).map(|up| format!("/app{}", "/..".repeat(up))).chain(["/".to_string()]).collect();
    let answer = rig.call("test.lists", &json!({ "paths": ways })).unwrap();
    let lists: Vec<Vec<String>> = serde_json::from_value(answer["lists"].clone()).unwrap();
    // It would see such a file: the one in its own tree is there.
    assert!(lists[0].contains(&"of-the-server-0".to_string()), "{answer}");
    let root = lists.last().unwrap();
    assert!(root.contains(&"app".to_string()) && !root.iter().any(|name| name.starts_with("of-the-server")), "{answer}");
    // Above its root the engine shows its own table: the two folders that the program was started with, `.` and `/`. Both are of the sandbox.
    assert!(lists[1..].iter().all(|list| list == root || *list == ["/.", "//"]), "{answer}");
}

#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_a_variable_that_a_module_has_not_is_an_error_with_its_name_and_a_panic_has_its_place() {
    let rig = Rig::started(Of::TheSite, limits(), |_, _| {});
    assert!(matches!(rig.call("test.asks", &json!({})), Err(Failure::Failed(why)) if why.contains("NOT_THERE") && why.contains("test.asks")));
    assert!(matches!(rig.call("test.panics", &json!({})), Err(Failure::Failed(why)) if why.contains("without an answer")));
    // The sentence of the panic comes with the error output.
    thread::sleep(Duration::from_millis(300));
    let log = rig.log();
    assert!(log.contains("nobody thought of ***") && log.contains("hostile.rs:"), "{log}");
}

#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_a_module_that_takes_too_long_or_too_much_to_compile_is_ended_and_the_others_go_on() {
    let usual = patient();
    let cases = [
        (ProgramLimits { compile_time: Duration::from_millis(1), ..usual.clone() }, "longer than"),
        (ProgramLimits { compile_bytes: 1 << 20, ..usual.clone() }, "memory"),
        (ProgramLimits { file_bytes: 1000, ..usual }, "1000"),
    ];
    for (own, word) in cases {
        let rig = Rig::announced(Of::TheSite, limits(), own, |_, _| {});
        rig.pools.announce(functions_of(Of::Tools, &rig.dir, "php.test"), &rig.logs).unwrap();
        assert!(matches!(rig.done("test.price", &json!({ "a": 6, "b": 7 })), Err(Failure::Busy { retry_after_s: 3000.. })), "{word}: {}", rig.log());
        assert!(rig.log().contains(word) && rig.log().contains(CALLED), "{word}: {}", rig.log());
        assert_eq!(rig.done_of("php.test", "test.price", &json!({ "a": 6, "b": 7 })).unwrap().answer, json!({ "value": 42 }), "{word}");
        assert_eq!(rig.told("start_failed"), 1, "{word}");
    }
}

#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_a_broken_module_is_an_error_with_its_name() {
    // Text, a program that is cut, and one without a start.
    for (bytes, why) in [(&b"#!/bin/sh\necho x\n"[..], "no WebAssembly"), (b"\0asm\x01\0\0\0\x01\x7f", "cannot run"), (b"\0asm\x01\0\0\0", "no start")] {
        let rig = Rig::announced(Of::TheSite, limits(), ProgramLimits::default(), |dir, _| std::fs::write(tree_of(dir, "shop.test").join(MODULE), bytes).unwrap());
        let Err(Failure::Failed(said)) = rig.done("test.price", &json!({ "a": 6, "b": 7 })) else { panic!("{why}: it has an answer") };
        assert!(said.contains(CALLED) && said.contains(why), "{why}: {said}");
        // The usual next try is after a second.
        thread::sleep(Duration::from_millis(1500));
        assert_eq!(rig.told("start_failed"), 1, "{why}: {}", rig.log());
    }
}

/// The limit for a sandbox that stands by is one second of the processors in an hour. This is what an honest one takes.
#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_a_sandbox_that_stands_by_takes_next_to_none_of_the_processors() {
    for of in BOTH {
        let rig = Rig::started(of, PoolLimits { ahead: 1, ..limits() }, |_, _| {});
        // What the start leaves to do is over.
        thread::sleep(Duration::from_secs(2));
        let before = rig.told("unasked_ms");
        thread::sleep(Duration::from_secs(120));
        let took = rig.told("unasked_ms") - before;
        println!("{of:?}: {before} ms until it stood by, then {took} ms in two minutes");
        // 33 ms in two minutes would be a second in an hour. The system counts in steps of 10 ms.
        assert!(took <= 10 && rig.told("ready") == 1, "{took} ms, {}", rig.log());
    }
}

/// The numbers of STATE-functions.md. Alone on the machine, and with `--nocapture`.
#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_measure() {
    let rig = Rig::started(Of::Tools, PoolLimits { ahead: 1, ..limits() }, |_, _| {});
    let mut took = Vec::new();
    let mut cold = Vec::new();
    for _ in 0..60 {
        rig.until_ready(1);
        thread::sleep(Duration::from_millis(30));
        let began = Instant::now();
        let done = rig.done("test.price", &json!({ "a": 2, "b": 3 })).unwrap();
        took.push(began.elapsed().as_micros());
        assert!(!done.cold);
        cold.push(rig.told("start_ms"));
    }
    took.sort_unstable();
    println!("a warm call, in and out, in microseconds: least {}, half {}, 95 of 100 {}, most {}; a start {} ms (moving mean)", took[0], took[30], took[57], took[59], cold.last().unwrap());
}
