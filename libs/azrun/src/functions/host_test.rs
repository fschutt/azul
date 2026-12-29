//! The sandboxes under the real engine. They are marked `ignore`, because they need the engine in a program and the package of PHP:
//!
//! ```text
//! AZRUN_TEST_PROGRAM=.../azrun (built with --features sandbox) AZRUN_TEST_TOOLS=DIR AZRUN_TEST_RUNTIME=sha256-HEX cargo test -p azlin-azrun -- --ignored engine_
//! ```

use std::{
    io::Write,
    os::unix::net::UnixListener,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

use serde_json::json;

use super::{
    super::{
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

#[test]
fn programs_are_compiled_one_after_the_other_unless_the_server_is_large() {
    let limits = ProgramLimits::default();
    let at_once = |cores: usize, all_mib: u64| turns_at_once(cores, all_mib, &limits);
    assert_eq!([at_once(2, 1024), at_once(8, 8192), at_once(64, 1024)], [1, 1, 1]);
    // Two of 768 MiB each are less than half of 4 GiB, three are more.
    assert_eq!([at_once(64, 4096), at_once(64, 65_536)], [2, 4]);
}

struct Rig {
    pools: Arc<Pools>,
    logs: Arc<Logs>,
    dir: Scratch,
    set: FunctionSet,
}

fn from_env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set: see the head of this file"))
}

impl Rig {
    fn new(limits: PoolLimits) -> Rig {
        let dir = Scratch::new("engine");
        let tree = dir.path().join("tree");
        std::fs::create_dir_all(tree.join("_azl/server")).unwrap();
        std::fs::write(tree.join("Test.php"), SITE).unwrap();
        std::fs::write(tree.join(super::super::set::BOOT_FILE), "<?php require '/app/Test.php';").unwrap();
        // The compiled program is kept between the tests, as a runner keeps it.
        let cache = std::env::temp_dir().join("azrun-engine-test-cache");
        std::fs::create_dir_all(&cache).unwrap();
        let sandboxes = Sandboxes::new(&dir.path().join("home"), PathBuf::from(from_env("AZRUN_TEST_PROGRAM")), PathBuf::from(from_env("AZRUN_TEST_TOOLS")), cache, Arc::default(), Arc::default(), Landlock::Needed).unwrap();
        let methods = ["echo", "leave", "seen", "loop", "eat", "eat_files", "connect", "hold", "prints", "throws", "refuses", "ends", "price", "hook"];
        let functions = methods
            .iter()
            .map(|method| Function {
                name: format!("test.{method}"),
                code: Code::Method { class: "Shop\\Test".to_string(), method: (*method).to_string() },
                hook: *method == "hook",
                reach: Vec::new(),
                time_ms: 10_000,
                memory_bytes: 64 << 20,
                output_bytes: 65_536,
            })
            .collect();
        let set = FunctionSet {
            site: "shop.test".to_string(),
            version: 1,
            tree,
            guest: "/app".to_string(),
            runtime: from_env("AZRUN_TEST_RUNTIME"),
            program: "php".to_string(),
            command: Vec::new(),
            env: vec![("PAY_KEY".to_string(), "${secret:PAY_KEY}".to_string())],
            secrets: vec![("PAY_KEY".to_string(), "sk-test-0123456789".to_string())],
            relay: None,
            reach_socket: None,
            functions,
            live: true,
        };
        Rig { pools: Pools::start(limits, Arc::new(sandboxes)), logs: Logs::open(None, &Limits::default()), dir, set }
    }

    fn started(limits: PoolLimits, change: impl FnOnce(&Scratch, &mut FunctionSet)) -> Rig {
        let mut rig = Rig::new(limits);
        change(&rig.dir, &mut rig.set);
        rig.pools.announce(rig.set.clone(), &rig.logs).unwrap();
        rig.until_ready(1);
        rig
    }

    fn until_ready(&self, count: u64) {
        let until = Instant::now() + Duration::from_secs(400);
        let told = |key: &str| self.pools.view(None)["sites"]["shop.test"]["versions"][0][key].as_u64().unwrap();
        while told("ready") < count {
            // One that does not start three times will not start in the next minutes either: its reason is in the log now.
            assert!(Instant::now() < until && told("start_failed") < 3, "{} {}", self.pools.view(None), self.log());
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn done(&self, name: &str, input: &Value) -> Result<Done, Failure> {
        self.pools.call(&Call { site: "shop.test", version: 1, name, input, identity: &json!({ "sub": "u7" }), hook: None, until: Instant::now() + PATIENCE })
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

#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_a_call_reaches_the_function_with_its_fields_and_who_asks() {
    let rig = Rig::started(limits(), |_, _| {});
    assert_eq!(rig.call("test.echo", &json!({ "text": "Grüße / \"x\"", "number": 7 })).unwrap(), json!({ "text": "Grüße / \"x\"", "number": 7, "who": "u7" }));
    assert_eq!(rig.call("test.price", &json!({ "a": 6, "b": 7 })).unwrap(), json!({ "value": 42 }));
}

#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_nothing_of_a_call_is_there_for_the_next_one() {
    let rig = Rig::started(limits(), |_, _| {});
    // The function has a /tmp and may spoil its own copy of the runner's file; it cannot change its own code.
    assert_eq!(rig.call("test.leave", &json!({})).unwrap(), json!({ "tmp": true, "app": false, "azl": true, "gone": false }));
    let mut random = std::collections::HashSet::new();
    for _ in 0..4 {
        let mut seen = rig.call("test.seen", &json!({})).unwrap();
        random.insert(seen["random"].take().to_string());
        assert_eq!(seen, json!({ "count": 0, "global": false, "env": false, "ini": "14", "const": false, "files": [], "random": null, "cwd": "/app" }));
    }
    assert_eq!(random.len(), 4, "two sandboxes have not the same random numbers");
    let tree = rig.dir.path().join("tree");
    assert_eq!(std::fs::read_to_string(tree.join("Test.php")).unwrap(), SITE);
    assert_eq!(std::fs::read_dir(&tree).unwrap().count(), 2);
}

#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_a_function_that_never_ends_is_ended() {
    let rig = Rig::started(limits(), |_, set| set.functions.iter_mut().for_each(|function| function.time_ms = 500));
    let began = Instant::now();
    assert_eq!(rig.call("test.loop", &json!({})), Err(Failure::Timeout));
    assert!(began.elapsed() < Duration::from_secs(3), "{:?}", began.elapsed());
    assert!(rig.call("test.price", &json!({ "a": 1, "b": 1 })).is_ok());
}

#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_memory_ends_at_the_limit_in_the_program_and_in_its_files() {
    let rig = Rig::started(limits(), |_, _| {});
    match rig.call("test.eat", &json!({})) {
        Err(Failure::Memory) => {}
        Err(Failure::Failed(why)) => assert!(why.contains("memory"), "{why}"),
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

#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_there_is_no_network_but_the_doors() {
    let outside = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    outside.set_nonblocking(true).unwrap();
    let port = outside.local_addr().unwrap().port();
    let rig = Rig::started(limits(), |dir, set| {
        let socket = dir.path().join("reach.sock");
        // The proxy's side of the door: it says yes to one host and shows who asks.
        let listener = UnixListener::bind(&socket).unwrap();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut line = String::new();
                BufReader::new(stream.try_clone().unwrap()).read_line(&mut line).unwrap();
                let asked: Value = serde_json::from_str(&line).unwrap();
                let yes = asked["host"] == "pay.test";
                let _ = stream.write_all(if yes { format!("ok\nwelcome {}\n", asked["function"].as_str().unwrap()) } else { "no: not public\n".to_string() }.as_bytes());
            }
        });
        set.reach_socket = Some(socket);
        for function in set.functions.iter_mut().filter(|function| function.name == "test.connect") {
            function.reach = vec![("pay.test".to_string(), 443), ("inside.test".to_string(), 80)];
        }
    });
    let connect = |to: &str| rig.call("test.connect", &json!({ "to": to })).unwrap();
    assert_eq!(connect("tcp://pay.test:443"), json!({ "ok": true, "why": "", "said": "welcome test.connect\n" }));
    for to in ["tcp://pay.test:80".to_string(), "tcp://inside.test:80".to_string(), "tcp://evil.test:443".to_string(), format!("tcp://127.0.0.1:{port}"), format!("tcp://localhost:{port}"), "tcp://1.1.1.1:443".to_string(), "tcp://127.0.0.1:3306".to_string()] {
        assert_eq!(connect(&to)["ok"], false, "{to}");
    }
    assert!(outside.accept().is_err(), "a function came through to a port of the machine");
}

/// The program of the test tries it itself, at the place where a guest would be that got out of its engine (`inside::try_the_walls`).
#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_behind_its_walls_a_sandbox_reaches_nothing() {
    let rig = Rig::started(limits(), |_, _| ());
    let log = rig.log();
    assert!(log.contains("tried before socket-of-the-runner: OPEN"), "AZRUN_TEST_PROGRAM is built without real-engine-tests? {log}");
    // The host has no network and no other program either.
    for what in ["tcp", "udp", "file-of-the-system", "program"] {
        assert!(log.contains(&format!("tried before {what}: error ")), "{what}: {log}");
    }
    for what in ["socket-of-the-runner", "tcp", "udp", "file-of-the-system", "package", "new-file", "program"] {
        assert!(log.contains(&format!("tried behind {what}: error ")), "{what}: {log}");
    }
    assert!(!log.lines().any(|line| line.contains("tried behind") && line.contains("OPEN")), "{log}");
}

#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_an_open_connection_ends_with_its_call() {
    let mut open = None;
    let rig = Rig::started(limits(), |dir, set| {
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

#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_what_is_printed_and_thrown_is_for_the_log_without_secrets() {
    let rig = Rig::started(limits(), |_, _| {});
    assert_eq!(rig.call("test.prints", &json!({})).unwrap(), json!({ "value": 1 }));
    assert!(matches!(rig.call("test.throws", &json!({})), Err(Failure::Failed(why)) if why.contains("RuntimeException: no luck with ***")));
    assert_eq!(rig.call("test.refuses", &json!({})), Err(Failure::No("Der Warenkorb ist leer.".to_string())));
    assert!(matches!(rig.call("test.ends", &json!({})), Err(Failure::Failed(why)) if why.contains("ended the program")));
    assert!(matches!(rig.call("test.echo", &json!({ "txt": 1 })), Err(Failure::Failed(_))));
    thread::sleep(Duration::from_millis(300));
    let log = rig.log();
    assert!(log.contains("printed ***") && log.contains("to the log ***"), "{log}");
    assert!(!log.contains("sk-test"), "{log}");
}

#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_a_webhook_checks_its_signature_over_the_raw_body() {
    let rig = Rig::started(limits(), |_, _| {});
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

#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_two_hundred_calls_at_once() {
    let rig = Rig::started(PoolLimits { queue: 1000, running_per_site: 8, ..limits() }, |_, _| {});
    let began = Instant::now();
    thread::scope(|scope| {
        for number in 0..200u64 {
            let rig = &rig;
            scope.spawn(move || assert_eq!(rig.call("test.echo", &json!({ "text": "x", "number": number })).unwrap()["number"], number));
        }
    });
    println!("200 calls at once: {:?}; {}", began.elapsed(), rig.pools.view(None));
}

/// The numbers of STATE-functions.md. Alone on the machine, and with `--nocapture`.
#[test]
#[cfg_attr(not(feature = "real-engine-tests"), ignore = "needs the engine")]
fn engine_measure() {
    let rig = Rig::started(PoolLimits { ahead: 1, ..limits() }, |_, _| {});
    let mut took = Vec::new();
    let mut cold = Vec::new();
    for _ in 0..60 {
        rig.until_ready(1);
        thread::sleep(Duration::from_millis(30));
        let began = Instant::now();
        let done = rig.done("test.price", &json!({ "a": 2, "b": 3 })).unwrap();
        took.push(began.elapsed().as_micros());
        assert!(!done.cold);
        cold.push(rig.pools.view(None)["sites"]["shop.test"]["versions"][0]["start_ms"].as_u64().unwrap());
    }
    took.sort_unstable();
    println!("a warm call, in and out, in microseconds: least {}, half {}, 95 of 100 {}, most {}; a start {} ms (moving mean)", took[0], took[30], took[57], took[59], cold.last().unwrap());
}
