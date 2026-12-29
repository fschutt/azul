//! That the parts of the sign-in are connected: a whole proxy started from its folder, HTTPS, a round between the servers of a network, and
//! the owner's commands. The tests of [`super::front`] hand the parts to each other themselves, so they would not see a wire that is cut.

use std::{
    io::Read,
    net::{IpAddr, SocketAddr, TcpStream},
    os::unix::fs::PermissionsExt,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use azul_crypto::{rng::OsRng, sig::SigningKeys};
use azul_storage::{testing::TempDir, HttpCall, HttpReply, Transport};
use serde_json::{json, Value};

use super::{
    access,
    testbed::{talk, users, NOW},
};
use crate::{
    catchup::{self, CatchUp},
    cli::{self, Env},
    clock::Clock,
    commands,
    config::Config,
    control::{proxy_fingerprint, trust},
    fixtures::{authored, container_with, keyset, Keyset, HOST, SITE},
    http,
    limits::Limits,
    proxylist::{self, Member, ProxyList},
    records::{generate_control_key, public_text},
    serve::{start, Started},
    store::Store,
};

/// Servers of one owner, each in a folder of its own.
pub(crate) struct Net {
    pub(crate) dir: TempDir,
    pub(crate) keys: SigningKeys,
    pub(crate) site_keys: Keyset,
    clock: Arc<AtomicU64>,
}

impl Net {
    pub(crate) fn new() -> Net {
        let (_, keys) = generate_control_key(&mut OsRng).unwrap();
        Net { dir: TempDir::new("azproxy-visitor-wiring"), keys, site_keys: keyset(), clock: Arc::new(AtomicU64::new(NOW)) }
    }

    pub(crate) fn now(&self) -> u64 {
        self.clock.load(Ordering::SeqCst)
    }

    /// A proxy that trusts the owner and has the site with `version`.
    fn proxy(&self, name: &str) -> Store {
        let proxy = Store::new(self.dir.path().join(name));
        commands::keygen(proxy.root(), &mut Vec::new()).unwrap();
        trust(&proxy, &public_text(&self.keys.verify_keys()), false).unwrap();
        proxy
    }

    fn deploy(&self, proxy: &Store, version: u64) {
        self.deploy_with(proxy, version, "");
    }

    /// The same with `more` in its settings.
    fn deploy_with(&self, proxy: &Store, version: u64, more: &str) {
        let site = proxy.ensure_site(HOST).unwrap();
        let (bytes, _) = container_with(&self.site_keys, &authored(more), SITE, version, &[("index.html", b"<h1>front</h1>"), ("members/index.html", b"<h1>members</h1>")]);
        let path = self.dir.path().join(format!("push-{version}.sdt"));
        std::fs::write(&path, bytes).unwrap();
        crate::push::accept(&site, &Limits::default(), self.now(), &path, crate::push::Put::AsSet).unwrap();
    }

    /// The signed settings that follow what `from` holds, for `servers`.
    fn signed(&self, from: Option<&Store>, servers: &[&Store], settings: &Value) -> String {
        let ids: Vec<String> = servers.iter().map(|proxy| proxy_fingerprint(proxy).unwrap()).collect();
        let held = from.and_then(|proxy| access::held(&proxy.site(HOST).unwrap(), self.now()).unwrap());
        let next = super::owner::next(HOST, &ids, held.as_ref(), &super::owner::Change::Settings(settings.clone()), self.now(), &mut OsRng).unwrap();
        access::sign(&next, &self.keys, self.now(), &mut OsRng).unwrap().to_string()
    }

    /// `azproxy apply FILE --root ROOT`, as the script of the owner's computer runs it on a server.
    fn apply(&self, proxy: &Store, text: &str) -> (i32, String) {
        let file = self.dir.path().join("incoming.txt");
        std::fs::write(&file, text).unwrap();
        let env = Env { home: Some(self.dir.path().join("home")), now: self.now(), ..Env::default() };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let args = ["apply", &file.display().to_string(), "--root", &proxy.root().display().to_string()].map(str::to_string);
        let status = cli::run(&args, &env, &mut out, &mut err);
        (status, String::from_utf8_lossy(&[out, err].concat()).to_string())
    }

    /// Starts the proxy as `azproxy serve` does.
    fn start(&self, proxy: &Store, log: &mut Vec<String>) -> Started {
        let time = Arc::clone(&self.clock);
        let clock: Clock = Arc::new(move || time.load(Ordering::SeqCst));
        start(proxy, &Config { root: proxy.root().to_path_buf(), port: 0, ..Config::default() }, &Limits::default(), &clock, &mut |line| log.push(line.to_string())).unwrap()
    }
}

/// The status of the page behind the gate, as a browser asks for it.
fn members(addr: SocketAddr) -> u16 {
    status(&talk(addr, format!("GET /members/ HTTP/1.1\r\nHost: {HOST}\r\nAccept: text/html\r\nConnection: close\r\n\r\n").as_bytes()))
}

fn status(answer: &str) -> u16 {
    answer.split(' ').nth(1).and_then(|code| code.parse().ok()).unwrap_or(0)
}

#[test]
fn a_whole_proxy_reads_the_settings_at_its_start_and_takes_new_ones_while_it_runs() {
    let net = Net::new();
    let proxy = net.proxy("a");
    net.deploy(&proxy, 1);
    let (code, said) = net.apply(&proxy, &net.signed(None, &[&proxy], &users()));
    assert_eq!((code, said.contains(&format!("taken, serial {}", net.now()))), (0, true), "{said}");
    let mut log = Vec::new();
    let mut running = net.start(&proxy, &mut log);
    assert_eq!(members(running.addr), 303, "{log:?}");
    assert!(log.iter().any(|line| line.contains(&format!("access: mode users, serial {}", net.now()))), "{log:?}");
    // A request that names no host gets the only site there is, and its gate.
    for head in ["GET /members/index.html HTTP/1.0\r\n\r\n", "GET /members/index.html HTTP/1.1\r\nConnection: close\r\n\r\n", "GET /members/index.html HTTP/1.1\r\nHost: [::1]\r\nConnection: close\r\n\r\n", "GET /members/index.html HTTP/1.1\r\nHost: other.example\r\nConnection: close\r\n\r\n"] {
        let answer = talk(running.addr, head.as_bytes());
        assert!(status(&answer) == 401 && !answer.contains("<h1>members"), "{head:?}: {answer}");
    }
    let listed = crate::sitelist::collect(&proxy, net.now(), None).unwrap()[0].to_json().to_string();
    assert!(listed.contains("\"access\"") && listed.contains("users"), "{listed}");
    // The next settings are there at the next look, which the proxy takes every second.
    let (code, said) = net.apply(&proxy, &net.signed(Some(&proxy), &[&proxy], &json!({"mode": "anonymous"})));
    assert_eq!(code, 0, "{said}");
    let _ = running.fleet.scan(&mut |_| {});
    assert_eq!(members(running.addr), 200);
    running.stop();
}

#[test]
fn a_site_that_had_settings_is_never_open_because_something_is_missing_and_opens_by_itself_when_it_is_back() {
    let net = Net::new();
    let proxy = net.proxy("a");
    net.deploy(&proxy, 1);
    assert_eq!(net.apply(&proxy, &net.signed(None, &[&proxy], &users())).0, 0);
    let site = proxy.site(HOST).unwrap();
    let (file, list) = (access::file(&site), super::journal::file(&site));
    let good = std::fs::read(&file).unwrap();
    let damage: Vec<(&str, Box<dyn Fn()>, Box<dyn Fn()>)> = vec![
        ("the file is gone", Box::new(|| std::fs::remove_file(&file).unwrap()), Box::new(|| std::fs::write(&file, &good).unwrap())),
        ("others may read it", Box::new(|| std::fs::set_permissions(&file, PermissionsExt::from_mode(0o644)).unwrap()), Box::new(|| std::fs::set_permissions(&file, PermissionsExt::from_mode(0o600)).unwrap())),
        ("the list of sign-outs is damaged", Box::new(|| std::fs::write(&list, "nonsense").unwrap()), Box::new(|| std::fs::remove_file(&list).unwrap())),
        ("the clock is years behind", Box::new(|| net.clock.store(1_000, Ordering::SeqCst)), Box::new(|| net.clock.store(NOW, Ordering::SeqCst))),
    ];
    for (what, broken, repaired) in &damage {
        // A proxy that runs keeps what it has.
        let mut running = net.start(&proxy, &mut Vec::new());
        broken();
        let _ = running.fleet.scan(&mut |_| {});
        if *what != "the clock is years behind" {
            assert_eq!(members(running.addr), 303, "{what}, running");
        }
        running.stop();
        // One that starts is closed, all of the site, and says so.
        let mut log = Vec::new();
        let mut running = net.start(&proxy, &mut log);
        assert_eq!(members(running.addr), 503, "{what}, after a start: {log:?}");
        assert_eq!(status(&talk(running.addr, format!("GET / HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n").as_bytes())), 503, "{what}");
        assert!(log.iter().any(|line| line.contains("the site is closed until")), "{what}: {log:?}");
        let mut again = Vec::new();
        for _ in 0..3 {
            let _ = running.fleet.scan(&mut |line| again.push(line.to_string()));
        }
        assert!(!again.iter().any(|line| line.contains("the site is closed until")), "{what}: it is said once: {again:?}");
        // And it opens without a restart.
        repaired();
        std::fs::set_permissions(&file, PermissionsExt::from_mode(0o600)).unwrap();
        let _ = running.fleet.scan(&mut |_| {});
        assert_eq!(members(running.addr), 303, "{what}, repaired");
        running.stop();
    }
}

#[test]
fn the_gate_is_there_on_https_too_also_for_a_request_that_names_no_host() {
    use rustls::{pki_types::ServerName, ClientConnection, StreamOwned};

    use crate::{
        pki,
        server::{Mode, Server, Shared},
        sites::Sites,
        tls::{self, Certificates, Policy},
    };
    let net = Net::new();
    let proxy = net.proxy("a");
    net.deploy(&proxy, 1);
    assert_eq!(net.apply(&proxy, &net.signed(None, &[&proxy], &users())).0, 0);
    let site = proxy.site(HOST).unwrap();
    let shared = Arc::new(Shared::new(crate::serve::load_current(&site, &Limits::default(), &mut |_| {})));
    let _ = shared.visitor.look(&site, NOW);
    let sites = Arc::new(Sites::new());
    sites.add(HOST, shared);
    let pki = pki::make(&[HOST], pki::LONG, 1);
    let certificates = Arc::new(Certificates::new());
    certificates.set(HOST, tls::load(&pki.chain_pem, &pki.key_pem, &Limits::default(), Policy::Hybrid, NOW).unwrap());
    let mode = Mode::Tls { config: tls::server_config(Arc::clone(&certificates), Policy::Hybrid).unwrap(), certificates };
    let server = Server::bind_mode("127.0.0.1", 0, mode, sites, Limits::default(), Arc::new(|| NOW)).unwrap();
    let (addr, stop) = (server.addr(), server.stop_handle());
    let thread = std::thread::spawn(move || server.run());
    let ask = |raw: String| {
        let sock = TcpStream::connect(addr).unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let config = pki::client_config(&pki, rustls_rustcrypto::provider_hybrid(), &[&rustls::version::TLS13]);
        let mut stream = StreamOwned::new(ClientConnection::new(config, ServerName::try_from(HOST.to_string()).unwrap()).unwrap(), sock);
        std::io::Write::write_all(&mut stream, raw.as_bytes()).unwrap();
        let mut bytes = Vec::new();
        let _ = stream.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    };
    for host in ["Host: site.example.org\r\n", "", "Host: [::1]\r\n", "Host: site.example.org:x\r\n", "Host: other.example\r\n"] {
        let answer = ask(format!("GET /members/index.html HTTP/1.1\r\n{host}Connection: close\r\n\r\n"));
        assert!(matches!(status(&answer), 400 | 401 | 421) && !answer.contains("<h1>members"), "{host:?}: {answer}");
    }
    assert!(ask("GET /index.html HTTP/1.1\r\nConnection: close\r\n\r\n".to_string()).contains("<h1>front</h1>"), "what is open is open without a Host still");
    // The sign-in works at the name of the site and at the port of this listener.
    let port = addr.port();
    for (host, want) in [(HOST.to_string(), 401), (format!("{HOST}:{port}"), 401), (format!("{HOST}:1"), 421)] {
        let body = r#"{"login":"anna","password":"x"}"#;
        let answer = ask(format!("POST /_azl/auth/token HTTP/1.1\r\nHost: {host}\r\nOrigin: https://{host}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()));
        assert_eq!(status(&answer), if want == 401 { 200 } else { want }, "{host}: {answer}");
        assert!(answer.contains("Strict-Transport-Security"), "{answer}");
    }
    stop.stop();
    thread.join().unwrap();
}

/// The servers by address, each answering as its redirect listener does; `from` is the address that the questions come from.
struct Wire {
    servers: Vec<(IpAddr, Store)>,
    from: IpAddr,
    asked: Mutex<Vec<String>>,
}

impl Transport for Wire {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let (host, path) = call.url.strip_prefix("http://").and_then(|rest| rest.split_once('/')).ok_or("no address")?;
        self.asked.lock().unwrap().push(path.rsplit('/').take(2).collect::<Vec<_>>().join(" "));
        let (_, store) = self.servers.iter().find(|(ip, _)| ip.to_string() == host).ok_or("no route")?;
        let answer = catchup::answer(store, &format!("/{path}"), Some(self.from), &mut OsRng, NOW).ok_or("no answer")?;
        let http::Body::Bytes(body) = answer.body else { return Err("no body".to_string()) };
        Ok(HttpReply { status: answer.status, headers: Vec::new(), body })
    }
}

#[test]
fn the_servers_of_a_site_hear_of_settings_and_sign_outs_in_a_round_and_nobody_else_gets_them() {
    let net = Net::new();
    let (a, b, stranger) = (net.proxy("a"), net.proxy("b"), net.proxy("c"));
    let address = |last: u8| IpAddr::from([203, 0, 113, last]);
    let member = |name: &str, store: &Store, last: u8| Member { name: name.to_string(), id: proxy_fingerprint(store).unwrap(), link: crate::fixtures::link_of(store), addresses: vec![address(last)], place: None, port: None };
    // a is in two networks: with b, and with a server that never had the site.
    for (network, members) in [("main", vec![member("a", &a, 1), member("b", &b, 2)]), ("blog", vec![member("a", &a, 1), member("c", &stranger, 3)])] {
        let list = ProxyList { network: network.to_string(), serial: 1, issued: NOW, members };
        let signed = proxylist::sign(&list, &net.keys, NOW, &mut OsRng).unwrap();
        for store in [&a, &b, &stranger].into_iter().filter(|store| list.member(&proxy_fingerprint(store).unwrap()).is_some()) {
            proxylist::accept(store, &signed, NOW).unwrap();
        }
    }
    for proxy in [&a, &b, &stranger] {
        net.deploy(proxy, 1);
    }
    assert_eq!(net.apply(&a, &net.signed(None, &[&a, &b], &users())).0, 0);
    let round = |asker: &Store, last: u8| {
        let wire = Wire { servers: vec![(address(1), a.clone()), (address(2), b.clone()), (address(3), stranger.clone())], from: address(last), asked: Mutex::default() };
        let lines = CatchUp { store: asker, limits: &Limits::default(), transport: &wire }.look(NOW);
        (lines, wire.asked.into_inner().unwrap())
    };
    let site = |proxy: &Store| proxy.site(HOST).unwrap();
    let (lines, _) = round(&b, 2);
    assert!(lines.iter().any(|line| line.contains(&format!("taken, serial {NOW}")) && line.contains("from a")), "{lines:?}");
    assert_eq!(access::held(&site(&b), NOW).unwrap(), access::held(&site(&a), NOW).unwrap());
    let (lines, asked) = round(&b, 2);
    assert!(lines.is_empty() && !asked.iter().any(|path| path.contains("access")), "nothing new costs no question: {lines:?} {asked:?}");
    // A sign-out on b reaches a.
    super::journal::update(&site(&b), |journal| Ok(journal.end_person("anna", NOW, NOW))).unwrap().0.unwrap();
    round(&a, 1);
    assert!(super::journal::load(&site(&a)).unwrap().is_out("x", "anna", NOW));
    // The stranger is told nothing, also when it asks outright.
    let (lines, asked) = round(&stranger, 3);
    assert!(lines.is_empty() && !asked.iter().any(|path| path.contains("access")), "{lines:?} {asked:?}");
    assert!(access::held(&site(&stranger), NOW).unwrap().is_none());
    let key = stranger.bridge_key().unwrap().announced_public().unwrap();
    let question = catchup::Question { network: "blog".to_string(), key, what: catchup::What::Access { host: HOST.to_string() } };
    let path = catchup::peer_url(address(1), None, &question).split_once("/.well-known").map(|(_, rest)| format!("/.well-known{rest}")).unwrap();
    assert_eq!(catchup::answer(&a, &path, Some(address(3)), &mut OsRng, NOW).unwrap().status, 404);
    // It does not even hear that the site is there, and b, which the settings name, gets the settings, and the version if its file is kept.
    let heard = |network: &str, asker: &Store, last: u8| catchup::tests::live_text(&a, network, &asker.bridge_public().unwrap(), &address(last).to_string());
    assert_eq!(heard("blog", &stranger, 3), "");
    assert!(heard("main", &b, 2).starts_with(&format!("access {HOST} ")));
}

#[cfg(feature = "install")]
pub(crate) mod owner_side {
    use azworkspace_core::{
        ssh::{pin, HostKey, Output, SshTransport, Target},
        words::{Outcome, Words},
    };

    use super::*;
    use crate::{
        home::{Home, ProxyRecord},
        keychain::Keychain,
        outcome::{Answer, End},
        records::secret_text,
        scripted::Scripted,
        unit::Mode,
        visitor::{
            known,
            owner::{self, Change, Part, Trust},
        },
    };

    /// The servers of a network behind an ssh that runs what the scripts ask of azproxy in this very program.
    pub(crate) struct Ssh<'a> {
        net: &'a Net,
        host: Scripted,
        pub(crate) servers: Vec<(String, Store)>,
        /// Servers that do not answer now.
        pub(crate) off: Mutex<Vec<String>>,
        /// Servers with a program from before the sign-in.
        pub(crate) old: Mutex<Vec<String>>,
        /// How long an answer takes.
        slow: Mutex<Duration>,
        /// What was run: the server and the command.
        ran: Mutex<Vec<String>>,
    }

    impl SshTransport for Ssh<'_> {
        fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
            Ok(self.host.key.clone())
        }

        fn run(&self, target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
            let (name, proxy) = self.servers.iter().find(|(name, _)| *name == target.user).expect("a server of the network");
            if self.off.lock().unwrap().contains(name) {
                return Err(Words::new("azworkspace-ssh-unreachable").arg("host", &target.host).arg("user", &target.user));
            }
            let output = |code: i32, stdout: String| Ok(Output { code, stdout, ..Output::default() });
            let old = self.old.lock().unwrap().contains(name);
            if let Some((_, rest)) = script.split_once("cat > \"$TMP/records.txt\" <<'") {
                let (word, rest) = rest.split_once("'\n").unwrap();
                let (text, _) = rest.split_once(&format!("\n{word}\n")).unwrap();
                self.ran.lock().unwrap().push(format!("{name} apply"));
                if old {
                    return output(0, "AZ-RC=2\nAZ-LINE=refused: the bundle has no record\nAZ-STATE=changed\n".to_string());
                }
                let (code, said) = self.net.apply(proxy, &format!("{text}\n"));
                let lines: String = said.lines().map(|line| format!("AZ-LINE={line}\n")).collect();
                return output(0, format!("AZ-RC={code}\n{lines}AZ-STATE=changed\n"));
            }
            let line = script.lines().last().unwrap();
            let Some(words) = line.strip_prefix("$AS \"$BIN\" ").and_then(|rest| rest.strip_suffix(" --root \"$ROOT\" </dev/null")) else {
                // The script of another command: that it was sent is all that a test asks.
                self.ran.lock().unwrap().push(format!("{name} script"));
                return output(1, String::new());
            };
            self.ran.lock().unwrap().push(format!("{name} {words}"));
            if old {
                return Ok(Output { code: 64, stderr: format!("azproxy: there is no command {:?}. Run: azproxy help\n", words.split(' ').next().unwrap_or_default()), ..Output::default() });
            }
            let root = proxy.root().display().to_string();
            let args: Vec<String> = words.split(' ').map(|word| word.trim_matches('\'').to_string()).chain(["--root".to_string(), root]).collect();
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let code = cli::run(&args, &Env { now: self.net.now(), ..Env::default() }, &mut out, &mut err);
            std::thread::sleep(*self.slow.lock().unwrap());
            Ok(Output { code, stdout: String::from_utf8(out).unwrap(), stderr: String::from_utf8(err).unwrap(), ..Output::default() })
        }

        fn copy_file(&self, _target: &Target, _local: &std::path::Path, _remote: &str, _timeout: Duration) -> Outcome<()> {
            panic!("nothing is copied")
        }
    }

    impl Ssh<'_> {
        fn ran(&self) -> Vec<String> {
            std::mem::take(&mut self.ran.lock().unwrap())
        }
    }

    /// The owner's computer with the servers `names` in the network main; the ones of `with_site` have the site.
    pub(crate) fn owner<'a>(net: &'a Net, names: &[&str], with_site: &[&str]) -> (Home, Ssh<'a>) {
        let home = Home::new(net.dir.path().join("owner")).with_keychain(Keychain::default());
        std::fs::create_dir_all(home.networks_dir()).unwrap();
        std::fs::write(home.control_key_file(), secret_text(&net.keys).as_bytes()).unwrap();
        std::fs::set_permissions(home.control_key_file(), PermissionsExt::from_mode(0o600)).unwrap();
        let mut servers = Vec::new();
        for name in names {
            let proxy = net.proxy(name);
            if with_site.contains(name) {
                net.deploy(&proxy, 1);
            }
            let record = ProxyRecord { name: (*name).to_string(), login: format!("{name}@example.org"), ssh_port: 22, key: "/k".into(), bind: "127.0.0.1".to_string(), port: 8080, bridge_public: proxy.bridge_public().unwrap(), link: crate::fixtures::link_of(&proxy), version: "azproxy 0.3.0".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: Mode::System };
            home.save_record(&record).unwrap();
            servers.push(((*name).to_string(), proxy));
        }
        let mut network = azlin_sdt::network::Network::new("main").unwrap();
        network.members = names.iter().map(|name| (*name).to_string()).collect();
        network.members.sort();
        home.save_network(&network).unwrap();
        let host = Scripted::new(1);
        pin(&home.known_hosts(), &host.key).unwrap();
        (home, Ssh { net, host, servers, off: Mutex::default(), old: Mutex::default(), slow: Mutex::default(), ran: Mutex::default() })
    }

    /// The owner's computer for whole command lines. The ssh of [`Env`] is one for the whole program, so the servers are too: their folder goes with
    /// this one.
    pub(crate) struct Computer {
        net: &'static Net,
        home: Home,
        pub(crate) ssh: Arc<Ssh<'static>>,
    }

    impl Computer {
        pub(crate) fn new(names: &[&str], with_site: &[&str]) -> Computer {
            let net: &'static Net = Box::leak(Box::new(Net::new()));
            let (home, ssh) = owner(net, names, with_site);
            Computer { net, home, ssh: Arc::new(ssh) }
        }

        /// Runs a command line: the status, the text of both outputs, and the rows that AzWorkspace reads.
        pub(crate) fn go(&self, line: &str) -> (i32, String, Vec<(String, &'static str)>) {
            let env = Env { home: Some(self.home.dir().to_path_buf()), now: self.net.now(), ssh: Some(cli::OwnSsh(self.ssh.clone())), ..Env::default() };
            let args: Vec<String> = line.split_whitespace().map(ToString::to_string).collect();
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let code = cli::run(&args, &env, &mut out, &mut err);
            let rows = env.heard.rows().iter().map(|(name, answer)| (name.clone(), answer.word())).collect();
            (code, String::from_utf8(out).unwrap() + &String::from_utf8(err).unwrap(), rows)
        }

        /// The next command is a minute later.
        pub(crate) fn later(&self) {
            self.net.clock.fetch_add(60, Ordering::SeqCst);
        }
    }

    impl Drop for Computer {
        fn drop(&mut self) {
            // drop: a folder for temporary files that stays is no fault of what was tested
            let _ = std::fs::remove_dir_all(self.net.dir.path());
        }
    }

    /// A row for each of `of`, as a command notes them.
    pub(crate) fn rows(of: &[(&str, &'static str)]) -> Vec<(String, &'static str)> {
        of.iter().map(|(name, word)| ((*name).to_string(), *word)).collect()
    }

    #[test]
    fn the_status_of_a_command_about_the_sign_in_says_what_every_server_said() {
        let bed = Computer::new(&["a", "b"], &["a", "b"]);
        change(&bed.ssh, &bed.home, &["a", "b"], &Change::Settings(users()), Trust::Own).unwrap();
        let at = format!("--site {HOST} --network main");
        let (code, text, heard) = bed.go(&format!("access sign-out {at}"));
        assert_eq!((code, heard), (0, rows(&[("a", "done"), ("b", "done")])), "{text}");
        assert_eq!(bed.go(&format!("access show {at}")).0, 0);
        bed.ssh.off.lock().unwrap().push("b".to_string());
        let before = serial_on(&bed.ssh, "b");
        bed.later();
        let (code, text, _) = bed.go(&format!("access show {at}"));
        assert!(code == 75 && text.contains("not-reached"), "{code}: {text}");
        let (code, text, heard) = bed.go(&format!("access sign-out {at}"));
        assert_eq!((code, heard), (75, rows(&[("a", "done"), ("b", "not-reached")])), "{text}");
        assert_eq!([serial_on(&bed.ssh, "a"), serial_on(&bed.ssh, "b")], [before + 1, before]);
    }

    /// Gives the record of the server `name` the address where its proxy answers.
    fn answers_at(home: &Home, name: &str, addr: SocketAddr) {
        let mut record = home.record(name).unwrap();
        record.port = addr.port();
        home.save_record(&record).unwrap();
    }

    const RULE: &str = "\n[access]\nmode = \"passkeys\"\nrequire = [\"/members/*\"]\n";

    #[test]
    fn the_servers_say_what_a_visitor_without_a_sign_in_gets() {
        let bed = Computer::new(&["a", "b"], &["a", "b"]);
        let at = format!("access visitor --site {HOST} --network main");
        // Nothing runs, so nothing is said of what a visitor gets.
        ["a", "b"].iter().for_each(|name| answers_at(&bed.home, name, SocketAddr::from(([127, 0, 0, 1], 1))));
        let (code, text, _) = bed.go(&at);
        assert!(code == 75 && text.contains("what a visitor gets who has not signed in is not known") && !text.contains("gets at"), "{code}: {text}");
        let open = json!({"mode": "passkeys", "require": ["/elsewhere/*"]});
        change(&bed.ssh, &bed.home, &["a", "b"], &Change::Settings(open), Trust::Own).unwrap();
        let mut running: Vec<Started> = bed.ssh.servers.iter().map(|(_, proxy)| bed.net.start(proxy, &mut Vec::new())).collect();
        for ((name, _), started) in bed.ssh.servers.iter().zip(&running) {
            answers_at(&bed.home, name, started.addr);
        }
        let (code, text, _) = bed.go(&at);
        assert_eq!(code, 0, "{text}");
        for name in ["a", "b"] {
            assert!(text.contains(&format!("{name}: a visitor who has not signed in gets at /: what the site answers (200)\n")), "{text}");
            assert!(text.contains(&format!("{name}: a visitor who has not signed in gets at /elsewhere/: the sign-in\n")), "{text}");
        }
        // The version closes a folder that the settings do not name, and one server still has the version before.
        bed.net.deploy_with(&bed.ssh.servers[0].1, 2, RULE);
        // The proxy of this test has no thread that follows the versions, so it takes the new one at its next start.
        running.remove(0).stop();
        running.insert(0, bed.net.start(&bed.ssh.servers[0].1, &mut Vec::new()));
        answers_at(&bed.home, "a", running[0].addr);
        let (code, text, _) = bed.go(&at);
        assert!(code == 0 && text.contains("a: a visitor who has not signed in gets at /members/: the sign-in") && !text.contains("b: a visitor who has not signed in gets at /members/"), "{text}");
        running.into_iter().for_each(Started::stop);
    }

    fn rule(mode: access::Mode) -> azlin_sdt::access::Access {
        azlin_sdt::access::Access { mode, require: vec!["/members/*".to_string()] }
    }

    fn sign_in_first(bed: &Computer, mode: access::Mode, now: u64) -> (Result<(), String>, String) {
        let mut said = Vec::new();
        let done = owner::sign_in_first(&*bed.ssh, &bed.home, "a", HOST, &names(&[HOST]), &rule(mode), now, &mut OsRng, &mut said).map_err(|failure| failure.code.to_string());
        (done, String::from_utf8(said).unwrap())
    }

    #[test]
    fn the_first_version_with_a_rule_brings_its_sign_in_along() {
        let bed = Computer::new(&["a", "b"], &["a", "b"]);
        // One that needs more than its name is the owner's to make.
        assert_eq!(sign_in_first(&bed, access::Mode::Team, bed.net.now()).0, Err("access-missing".to_string()));
        assert_eq!(serial_on(&bed.ssh, "a"), 0, "nothing was changed");
        let (done, said) = sign_in_first(&bed, access::Mode::Passkeys, bed.net.now());
        assert!(done.is_ok() && said.contains("Nobody has an account yet: azproxy access invite --site"), "{done:?} {said}");
        for (name, proxy) in &bed.ssh.servers {
            let held = access::held(&proxy.site(HOST).unwrap(), bed.net.now()).unwrap().unwrap().settings;
            assert_eq!((held.mode, held.require.patterns()), (access::Mode::Passkeys, vec!["/members/*".to_string()]), "{name}");
        }
        // The next version finds it, and says nothing.
        let serial = serial_on(&bed.ssh, "a");
        bed.later();
        assert_eq!(sign_in_first(&bed, access::Mode::Passkeys, bed.net.now()), (Ok(()), String::new()));
        assert_eq!(serial_on(&bed.ssh, "a"), serial);
        // Another mode than the site has would let nobody in.
        assert_eq!(sign_in_first(&bed, access::Mode::Users, bed.net.now()).0, Err("access-other".to_string()));
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| (*name).to_string()).collect()
    }

    fn words<T>(answers: &crate::outcome::Answers<T>) -> Vec<(&str, &'static str)> {
        answers.rows().iter().map(|(name, answer)| (name.as_str(), answer.word())).collect()
    }

    fn change(ssh: &Ssh<'_>, home: &Home, servers: &[&str], what: &Change, trust: Trust) -> Result<owner::Report, azdrive_cli::tools::exit::Failure> {
        owner::change(ssh, home, &names(servers), HOST, what, trust, ssh.net.now(), &mut OsRng, &mut Vec::new())
    }

    fn serial_on(ssh: &Ssh<'_>, name: &str) -> u64 {
        let (_, proxy) = ssh.servers.iter().find(|(known, _)| known == name).unwrap();
        access::held(&proxy.site(HOST).unwrap(), ssh.net.now()).unwrap().map_or(0, |held| held.serial)
    }

    #[test]
    fn a_change_reaches_the_servers_that_have_the_site_and_no_other() {
        let net = Net::new();
        let (home, ssh) = owner(&net, &["a", "b", "c"], &["a", "b"]);
        let report = change(&ssh, &home, &["a", "b", "c"], &Change::Settings(users()), Trust::Own).unwrap();
        assert!(report.answers.all_done().is_some());
        assert_eq!((words(&report.answers), report.access.servers.len()), (vec![("a", "done"), ("b", "done")], 2));
        assert_eq!(["a", "b"].map(|name| serial_on(&ssh, name)), [NOW, NOW]);
        assert!(!ssh.servers[2].1.site_names().contains(&HOST.to_string()), "c gets no folder for a site that it does not have");
        let read = owner::read(&ssh, &home, &names(&["a", "b", "c"]), HOST, Trust::Own, NOW).unwrap();
        let holdings: Vec<(bool, u64)> = read.servers.split().done.into_iter().map(|(_, holding)| (holding.site, holding.serial)).collect();
        assert_eq!(holdings, [(true, NOW), (true, NOW), (false, 0)]);
        // One that is off stays in the file and takes the change from a peer; one that has left is named.
        ssh.off.lock().unwrap().push("b".to_string());
        let report = change(&ssh, &home, &["a", "b"], &Change::Rotate, Trust::Own).unwrap();
        assert_eq!((words(&report.answers), report.answers.end()), (vec![("a", "done"), ("b", "not-reached")], End::NotKnown));
        assert_eq!((report.access.servers.len(), report.left.len()), (2, 0));
        ssh.off.lock().unwrap().clear();
        // Named or not: the site is on b too, and everybody is signed out there as well.
        let report = change(&ssh, &home, &["a"], &Change::SignOutAll, Trust::Own).unwrap();
        assert_eq!((words(&report.answers), report.left.len()), (vec![("a", "done"), ("b", "done")], 0));
        assert_eq!(["a", "b"].map(|name| serial_on(&ssh, name)), [NOW + 2, NOW + 2]);
        let looked = owner::check_on(&ssh, &home, &names(&["a"]), HOST).unwrap();
        let [(name, Answer::Done(found))] = looked.rows() else { panic!("{looked:?}") };
        assert!(name == "a" && found.iter().any(|(part, _)| *part == Part::Users), "the server looks itself");
    }

    #[test]
    fn first_settings_wait_for_a_server_that_may_hold_some_and_what_a_server_answers_is_checked() {
        let net = Net::new();
        let (home, ssh) = owner(&net, &["a", "b"], &["a", "b"]);
        ssh.off.lock().unwrap().push("b".to_string());
        assert_eq!(change(&ssh, &home, &["a", "b"], &Change::Settings(users()), Trust::Own).unwrap_err().code, "access-unsure");
        ssh.off.lock().unwrap().clear();
        change(&ssh, &home, &["a", "b"], &Change::Settings(users()), Trust::Own).unwrap();
        // The sentence of a server that refuses reaches the owner.
        let (_, b) = &ssh.servers[1];
        let old = access::held_text(&b.site(HOST).unwrap()).unwrap().unwrap();
        let ahead = access::held(&b.site(HOST).unwrap(), NOW).unwrap().unwrap().with_settings(access::Settings::default(), NOW).with_settings(access::Settings::default(), NOW);
        let ahead = access::sign(&ahead, &net.keys, NOW, &mut OsRng).unwrap();
        let give = |text: &str| {
            let (code, said) = net.apply(b, text);
            (code, said)
        };
        assert_eq!(give(&ahead).0, 0);
        let (code, said) = give(&old);
        assert!(code == 2 && said.contains("are older than the ones this server holds"), "{said}");
        // The settings of another site under the name of this one.
        let other = access::Access { site: "other.example.org".to_string(), ..access::held(&b.site(HOST).unwrap(), NOW).unwrap().unwrap() };
        std::fs::write(access::file(&b.site(HOST).unwrap()), access::sign(&other, &net.keys, NOW, &mut OsRng).unwrap().as_bytes()).unwrap();
        let read = owner::read(&ssh, &home, &names(&["b"]), HOST, Trust::Own, NOW);
        assert!(matches!(&read, Err(failure) if failure.code == "access-damaged"), "{read:?}");
    }

    #[test]
    fn settings_of_an_earlier_owner_key_are_adopted_and_damaged_ones_are_begun_again() {
        let mut net = Net::new();
        let (public_now, keys_now) = generate_control_key(&mut OsRng).unwrap();
        {
            let (home, ssh) = owner(&net, &["a"], &["a"]);
            change(&ssh, &home, &["a"], &Change::Settings(users()), Trust::Own).unwrap();
            trust(&ssh.servers[0].1, &public_text(&public_now), true).unwrap();
        }
        let a = Store::new(net.dir.path().join("a"));
        let before = access::held(&a.site(HOST).unwrap(), NOW).unwrap().unwrap();
        net.keys = keys_now;
        let home = Home::new(net.dir.path().join("owner")).with_keychain(Keychain::default());
        std::fs::write(home.control_key_file(), secret_text(&net.keys).as_bytes()).unwrap();
        let ssh = Ssh { net: &net, host: Scripted::new(1), servers: vec![("a".to_string(), a.clone())], off: Mutex::default(), old: Mutex::default(), slow: Mutex::default(), ran: Mutex::default() };
        assert_eq!(change(&ssh, &home, &["a"], &Change::Rotate, Trust::Own).unwrap_err().code, "access-foreign");
        let report = change(&ssh, &home, &["a"], &Change::Rotate, Trust::Earlier).unwrap();
        assert_eq!((report.access.serial, &report.access.subject_key), (NOW + 1, &before.subject_key), "the people keep their ids");
        assert!(owner::read(&ssh, &home, &names(&["a"]), HOST, Trust::Own, NOW).unwrap().held.is_some());
        std::fs::write(access::file(&a.site(HOST).unwrap()), "damaged").unwrap();
        assert_eq!(change(&ssh, &home, &["a"], &Change::Settings(users()), Trust::Own).unwrap_err().code, "access-damaged");
        let report = change(&ssh, &home, &["a"], &Change::Settings(users()), Trust::Nothing).unwrap();
        assert_eq!((report.access.serial, serial_on(&ssh, "a")), (NOW, NOW));
    }

    #[test]
    fn a_site_with_settings_is_on_no_server_before_its_settings_are() {
        let net = Net::new();
        let (home, ssh) = owner(&net, &["a", "b"], &["a"]);
        let push = |name: &str| owner::before_push(&ssh, &home, name, HOST, NOW, &mut OsRng, &mut Vec::new());
        push("b").unwrap();
        assert_eq!(ssh.ran(), ["b", "a"].map(|name| format!("{name} access raw --site '{HOST}'")), "a has the site and no settings: there are none");
        push("a").unwrap();
        assert_eq!(ssh.ran(), [format!("a access raw --site '{HOST}'")], "it is there already, open");
        change(&ssh, &home, &["a", "b"], &Change::Settings(users()), Trust::Own).unwrap();
        ssh.ran();
        // The site goes to b now: its settings are there first, b is one of its servers, and a knows it.
        push("b").unwrap();
        let ran = ssh.ran();
        assert_eq!(ran.iter().filter(|line| line.ends_with("apply")).cloned().collect::<Vec<_>>(), ["b apply", "a apply"], "{ran:?}");
        assert_eq!([serial_on(&ssh, "a"), serial_on(&ssh, "b")], [NOW + 1, NOW + 1]);
        let mut log = Vec::new();
        net.deploy(&ssh.servers[1].1, 1);
        let running = net.start(&ssh.servers[1].1, &mut log);
        assert_eq!(members(running.addr), 303, "{log:?}");
        running.stop();
        push("b").unwrap();
        assert_eq!(ssh.ran(), [format!("b access raw --site '{HOST}'")], "it has them");
        // Nobody has them any more: the site does not go out as an open one.
        for (_, proxy) in &ssh.servers {
            std::fs::remove_dir_all(proxy.site(HOST).unwrap().root()).unwrap();
        }
        let refused = push("b").unwrap_err();
        assert!(refused.code == "access-missing" && refused.message.contains("open to everybody") && refused.message.contains("--network main"), "{}", refused.message);
        // Nor at the second try, nor after somebody has looked, nor by the other way to a server.
        assert!(owner::read(&ssh, &home, &names(&["a", "b"]), HOST, Trust::Own, NOW).unwrap().held.is_none());
        assert_eq!((push("b").unwrap_err().code, push("a").unwrap_err().code), ("access-missing".to_string(), "access-missing".to_string()));
        assert_eq!(connect(&ssh, &home, "b").unwrap_err().code, "access-missing");
        assert!(!ssh.ran().iter().any(|line| line.ends_with("script")), "nothing of the site was sent");
        // The owner sets them before the first version, and it goes.
        change(&ssh, &home, &["a", "b"], &Change::Settings(users()), Trust::Own).unwrap();
        push("b").unwrap();
        change(&ssh, &home, &["a", "b"], &Change::Settings(json!({"mode": "anonymous"})), Trust::Own).unwrap();
        ssh.ran();
        push("a").unwrap();
        assert!(!ssh.ran().iter().any(|line| line.ends_with("apply")), "a site for everybody is nothing special");
    }

    fn connect(ssh: &Ssh<'_>, home: &Home, name: &str) -> Result<(), azdrive_cli::tools::exit::Failure> {
        let bundle = crate::connect::link_bundle(&format!("https://drive.azlin.io/l/abcdefghijkl#pk={}", "9f".repeat(32))).unwrap();
        crate::connect::connect_remote(ssh, home, name, Some(HOST), &bundle, &mut OsRng, &mut Vec::new(), &mut Vec::new())
    }

    #[test]
    fn a_server_that_follows_a_link_gets_the_settings_first() {
        let net = Net::new();
        // The command takes the time of the computer.
        net.clock.store(crate::clock::now(), Ordering::SeqCst);
        let (home, ssh) = owner(&net, &["a", "b"], &["a"]);
        change(&ssh, &home, &["a"], &Change::Settings(users()), Trust::Own).unwrap();
        ssh.ran();
        connect(&ssh, &home, "b").unwrap_err();
        let ran = ssh.ran();
        let at = |what: &str| ran.iter().position(|line| line == what).unwrap_or_else(|| panic!("{what}: {ran:?}"));
        assert!(at("b apply") < at("b script"), "{ran:?}");
        assert!(serial_on(&ssh, "b") > 0 && serial_on(&ssh, "a") == serial_on(&ssh, "b"));
    }

    #[test]
    fn a_new_server_gets_the_settings_of_the_other_host_before_the_first_page() {
        let www = "www.site.example.org";
        let held = |ssh: &Ssh<'_>, name: &str| {
            let (_, proxy) = ssh.servers.iter().find(|(known, _)| known == name).unwrap();
            access::held(&proxy.site(www).unwrap(), ssh.net.now()).unwrap().is_some()
        };
        for noted in [true, false] {
            let net = Net::new();
            net.clock.store(crate::clock::now(), Ordering::SeqCst);
            let (home, ssh) = owner(&net, &["a", "b"], &["a"]);
            // The settings are at one host of the site, and what is deployed first is the other one.
            owner::change(&ssh, &home, &names(&["a"]), www, &Change::Settings(users()), Trust::Own, net.now(), &mut OsRng, &mut Vec::new()).unwrap();
            if !noted {
                std::fs::remove_file(home.dir().join("access").join(format!("{www}.txt"))).unwrap();
            }
            let text = crate::fixtures::authored("").replace(&format!("[\"{HOST}\"]"), &format!("[\"{HOST}\", \"{www}\"]"));
            let (bytes, _) = crate::fixtures::container_with(&net.site_keys, &text, SITE, 1, &[("index.html", b"x")]);
            let file = net.dir.path().join("both.sdt");
            std::fs::write(&file, bytes).unwrap();
            assert!(!held(&ssh, "b"));
            ssh.ran();
            crate::push::remote_push::push_remote(&ssh, &home, "b", Some(HOST), &file, &[], 1 << 28, crate::push::Put::AsSet, &mut OsRng, &mut Vec::new(), &mut Vec::new()).unwrap_err();
            let ran = ssh.ran();
            let at = |what: &str| ran.iter().position(|line| line == what).unwrap_or_else(|| panic!("{what}: {ran:?}"));
            assert!(at("b apply") < at("b script") && held(&ssh, "b"), "{ran:?}");
        }
    }

    #[test]
    fn two_servers_that_get_a_site_at_the_same_time_are_both_servers_of_it() {
        let net = Net::new();
        let (home, ssh) = owner(&net, &["a", "b", "c"], &["a"]);
        change(&ssh, &home, &["a"], &Change::Settings(users()), Trust::Own).unwrap();
        // Long enough that both have read the settings before one of them has written, if they were let.
        *ssh.slow.lock().unwrap() = Duration::from_millis(60);
        std::thread::scope(|scope| {
            for name in ["b", "c"] {
                let (home, ssh) = (home.clone(), &ssh);
                scope.spawn(move || owner::before_push(ssh, &home, name, HOST, NOW, &mut OsRng, &mut Vec::new()).unwrap());
            }
        });
        let held = |name: &str| {
            let (_, proxy) = ssh.servers.iter().find(|(known, _)| known == name).unwrap();
            let held = access::held(&proxy.site(HOST).unwrap(), NOW).unwrap().unwrap();
            (held.serial, held.servers.len())
        };
        assert_eq!(["a", "b", "c"].map(held), [(NOW + 2, 3); 3]);
    }

    #[test]
    fn a_server_with_a_program_from_before_is_named_and_an_open_site_goes_there_as_ever() {
        let net = Net::new();
        let (home, ssh) = owner(&net, &["a", "b"], &["a"]);
        ssh.old.lock().unwrap().push("a".to_string());
        // Nobody can have settings on such a server, so there is nothing to warn of.
        let mut said = Vec::new();
        owner::before_push(&ssh, &home, "b", HOST, NOW, &mut OsRng, &mut said).unwrap();
        assert_eq!(String::from_utf8(said).unwrap(), "");
        assert!(owner::give(&ssh, &home, &names(&["a"]), "b", HOST, NOW, &mut OsRng, &mut Vec::new()).is_ok_and(|given| matches!(given, owner::Given::NoSettings { silent } if silent.is_empty())));
        let refused = change(&ssh, &home, &["a", "b"], &Change::Settings(users()), Trust::Own).unwrap_err();
        assert!(refused.code == "access-old" && refused.message.contains("azproxy update a"), "{}", refused.message);
        let looked = owner::check_on(&ssh, &home, &names(&["a"]), HOST).unwrap();
        assert!(looked.end() == End::NotDone && looked.rows()[0].1.trouble().is_some_and(|why| why.contains("azproxy update a")), "{looked:?}");
        // A closed site does not go to it: every visitor would see it there.
        *ssh.old.lock().unwrap() = vec!["b".to_string()];
        change(&ssh, &home, &["a"], &Change::Settings(users()), Trust::Own).unwrap();
        let note = home.dir().join("access").join(format!("{HOST}.txt"));
        for noted in [true, false] {
            if !noted {
                std::fs::remove_file(&note).unwrap();
            }
            let refused = owner::before_push(&ssh, &home, "b", HOST, NOW, &mut OsRng, &mut Vec::new()).unwrap_err();
            assert!(refused.code == "access-old" && refused.message.contains("azproxy update b"), "{}", refused.message);
        }
    }

    #[test]
    fn another_computer_of_the_owner_does_not_open_a_closed_site_on_a_new_server() {
        let net = Net::new();
        let (home, ssh) = owner(&net, &["a", "b", "c", "d"], &["b"]);
        change(&ssh, &home, &["b"], &Change::Settings(users()), Trust::Own).unwrap();
        // The other computer has no note that the site has settings.
        std::fs::remove_file(home.dir().join("access").join(format!("{HOST}.txt"))).unwrap();
        let mut said = Vec::new();
        ssh.off.lock().unwrap().push("a".to_string());
        owner::before_push(&ssh, &home, "c", HOST, NOW, &mut OsRng, &mut said).unwrap();
        assert_eq!([serial_on(&ssh, "b"), serial_on(&ssh, "c")], [NOW + 1, NOW + 1], "the settings are on c before the site is");
        assert!(home.dir().join("access").join(format!("{HOST}.txt")).exists(), "this computer knows it from now on");
        // Nobody who answers has the site, and a silent server may have it with settings: it does not go out open to everybody.
        std::fs::remove_file(home.dir().join("access").join(format!("{HOST}.txt"))).unwrap();
        ssh.off.lock().unwrap().extend(["b".to_string(), "c".to_string()]);
        said.clear();
        let refused = owner::before_push(&ssh, &home, "d", HOST, NOW, &mut OsRng, &mut said).unwrap_err();
        assert!(refused.code == "access-unsure" && ["a (", "b (", "c ("].iter().all(|silent| refused.message.contains(silent)), "{}", refused.message);
        // The ways on: again later, or a word of the owner. Taking a server out opens nothing.
        assert!(refused.message.contains("Try again when") && refused.message.contains("--replace") && !refused.message.contains("network remove"), "{}", refused.message);
        let mut network = home.network("main").unwrap();
        network.members = names(&["d"]);
        home.save_network(&network).unwrap();
        assert_eq!(owner::before_push(&ssh, &home, "d", HOST, NOW, &mut OsRng, &mut said).unwrap_err().code, "access-unsure", "out of the network");
        for gone in ["a", "b", "c"] {
            owner::leaves(&ssh, &home, gone, owner::Asks::Nothing).unwrap();
            home.retire_record(gone, NOW).unwrap();
        }
        let refused = owner::before_push(&ssh, &home, "d", HOST, NOW, &mut OsRng, &mut said).unwrap_err();
        assert!(refused.code == "access-unsure" && refused.message.contains("b (taken out of this computer") && !refused.message.contains("Try again"), "{}", refused.message);
        assert_eq!(serial_on(&ssh, "d"), 0);
        // A site that this computer has never seen goes there, with a word on the servers that nobody can ask.
        said.clear();
        owner::before_push(&ssh, &home, "d", "new.example.org", NOW, &mut OsRng, &mut said).unwrap();
        assert!(String::from_utf8(said.clone()).unwrap().contains("a, b, c did not say"), "{said:?}");
        // The owner says that everybody may see it: that word goes to the server first, and then the site may.
        let open = Change::Settings(json!({ "mode": "anonymous" }));
        let report = change(&ssh, &home, &["d"], &open, Trust::Nothing).unwrap();
        assert!(report.answers.all_done().is_some() && serial_on(&ssh, "d") > 0);
        owner::before_push(&ssh, &home, "d", HOST, NOW, &mut OsRng, &mut said).unwrap();
    }

    #[test]
    fn a_computer_without_a_connection_is_told_that_and_nothing_of_a_sign_in() {
        let net = Net::new();
        let (home, ssh) = owner(&net, &["a", "b"], &["a", "b"]);
        ssh.off.lock().unwrap().extend(["a".to_string(), "b".to_string()]);
        for name in ["a", "b"] {
            let failure = owner::before_push(&ssh, &home, name, HOST, NOW, &mut OsRng, &mut Vec::new()).unwrap_err();
            assert_eq!(crate::outcome::failed::<()>(&failure).word(), "not-reached", "{}", failure.message);
        }
        assert_eq!(known::of(&home, HOST).unwrap(), None, "nothing was learned of the site");
    }

    #[test]
    fn everybody_is_signed_out_wherever_the_site_is_and_a_server_that_nobody_here_knows_is_a_row() {
        let net = Net::new();
        let (home, ssh) = owner(&net, &["a", "b", "c"], &["a", "b", "c"]);
        change(&ssh, &home, &["a", "b", "c"], &Change::Settings(users()), Trust::Own).unwrap();
        // prod has a and b, eu has a and c.
        for (network, members) in [("main", ["a", "b"]), ("eu", ["a", "c"])] {
            let mut one = azlin_sdt::network::Network::new(network).unwrap();
            one.members = names(&members);
            home.save_network(&one).unwrap();
        }
        let report = change(&ssh, &home, &["a", "b"], &Change::SignOutAll, Trust::Own).unwrap();
        assert_eq!(words(&report.answers), [("a", "done"), ("b", "done"), ("c", "done")]);
        assert_eq!(["a", "b", "c"].map(|name| serial_on(&ssh, name)), [NOW + 1; 3], "no session of before is good on c");
        let read = owner::read(&ssh, &home, &names(&["a", "b"]), HOST, Trust::Own, NOW).unwrap();
        assert_eq!(words(&read.servers).len(), 3, "a look names c too");
        // Another computer put c there, and this one has no record of it.
        let record = home.proxies_dir().join("c");
        let (text, id) = (std::fs::read(&record).unwrap(), owner::id_of(&home, "c").unwrap());
        std::fs::remove_file(&record).unwrap();
        let report = change(&ssh, &home, &["a", "b"], &Change::SignOutAll, Trust::Own).unwrap();
        assert_eq!(words(&report.answers), [("a", "done"), ("b", "done"), (&id[..12], "not-known")]);
        assert!(report.answers.end() == End::NotKnown && report.access.servers.contains(&id) && report.left.is_empty());
        // The owner took it out here: no command waits for it any more.
        std::fs::write(&record, text).unwrap();
        home.retire_record("c", NOW).unwrap();
        let report = change(&ssh, &home, &["a", "b"], &Change::SignOutAll, Trust::Own).unwrap();
        assert_eq!((words(&report.answers), report.left), (vec![("a", "done"), ("b", "done")], vec![id]));
    }

    #[test]
    fn a_server_that_missed_that_the_site_was_closed_does_not_open_it_on_a_new_one() {
        let net = Net::new();
        let (home, ssh) = owner(&net, &["a", "b", "c"], &["b", "c"]);
        change(&ssh, &home, &["b", "c"], &Change::Settings(json!({ "mode": "anonymous" })), Trust::Own).unwrap();
        ssh.off.lock().unwrap().push("b".to_string());
        change(&ssh, &home, &["b", "c"], &Change::Settings(users()), Trust::Own).unwrap();
        // The one that knows it is off, and the one that is back has what was true before.
        *ssh.off.lock().unwrap() = names(&["c"]);
        let refused = owner::before_push(&ssh, &home, "a", HOST, NOW, &mut OsRng, &mut Vec::new()).unwrap_err();
        assert!(refused.code == "access-unsure" && refused.message.contains("c ("), "{}", refused.message);
        assert_eq!((serial_on(&ssh, "a"), known::of(&home, HOST).unwrap().is_some_and(|known| matches!(known, known::Known::Closed(_)))), (0, true));
        ssh.off.lock().unwrap().clear();
        owner::before_push(&ssh, &home, "a", HOST, NOW, &mut OsRng, &mut Vec::new()).unwrap();
        let held = access::held(&ssh.servers[0].1.site(HOST).unwrap(), NOW).unwrap().unwrap();
        assert_eq!(held.settings.mode, access::Mode::Users, "with everybody there it goes out closed");
    }

    /// Bob is taken out while b is off. Then a, which knows it, is off, and b is back with the settings of before.
    #[test]
    fn a_server_that_missed_that_somebody_was_taken_out_does_not_bring_him_back() {
        let net = Net::new();
        let (home, ssh) = owner(&net, &["a", "b"], &["a", "b"]);
        let titled = |title: &str| {
            let mut value = users();
            value["title"] = json!(title);
            Change::Settings(value)
        };
        let title_on = |name: &str| {
            let (_, proxy) = ssh.servers.iter().find(|(known, _)| known == name).unwrap();
            access::held(&proxy.site(HOST).unwrap(), net.now()).unwrap().map_or_else(String::new, |held| held.settings.title)
        };
        change(&ssh, &home, &["a", "b"], &titled("with Bob"), Trust::Own).unwrap();
        *ssh.off.lock().unwrap() = names(&["b"]);
        net.clock.fetch_add(60, Ordering::SeqCst);
        change(&ssh, &home, &["a", "b"], &titled("without Bob"), Trust::Own).unwrap();
        *ssh.off.lock().unwrap() = names(&["a"]);
        // Other settings made from the ones of b would take the place of the ones of a, and Bob would be back.
        let failure = change(&ssh, &home, &["a", "b"], &titled("a new title, and Bob"), Trust::Own).unwrap_err();
        assert!(failure.code == "access-behind" && failure.exit == 75 && failure.message.contains("a (") && failure.message.contains("--replace"), "{}", failure.message);
        assert_eq!(title_on("b"), "with Bob");
        // A sign-out and a new key are made from the settings of b, and the ones of a stay the newer ones.
        for what in [Change::SignOutAll, Change::Rotate] {
            let report = change(&ssh, &home, &["a", "b"], &what, Trust::Own).unwrap();
            assert_eq!((words(&report.answers), report.answers.end()), (vec![("a", "not-reached"), ("b", "done")], End::NotKnown));
            assert!(serial_on(&ssh, "b") < serial_on(&ssh, "a"));
        }
        ssh.off.lock().unwrap().clear();
        change(&ssh, &home, &["a", "b"], &Change::Rotate, Trust::Own).unwrap();
        assert_eq!(["a", "b"].map(title_on), ["without Bob", "without Bob"]);
        assert_eq!(serial_on(&ssh, "a"), serial_on(&ssh, "b"));
    }

    #[test]
    fn a_server_that_has_the_site_open_does_not_hide_one_that_has_it_closed() {
        let net = Net::new();
        let (home, ssh) = owner(&net, &["a", "b", "c", "alone"], &["a", "b", "alone"]);
        let mut network = home.network("main").unwrap();
        network.members = names(&["a", "b", "c"]);
        home.save_network(&network).unwrap();
        let forget = || std::fs::remove_file(known::file(&home, HOST)).unwrap();
        change(&ssh, &home, &["b"], &Change::Settings(users()), Trust::Own).unwrap();
        forget();
        owner::before_push(&ssh, &home, "c", HOST, NOW, &mut OsRng, &mut Vec::new()).unwrap();
        assert!(serial_on(&ssh, "c") > 0, "a shows it to everybody, b does not: c gets the settings of b");
        // A server of no network is asked too: what it asks of its visitors is not left out without a word.
        let other = "other.example.org";
        owner::change(&ssh, &home, &names(&["alone"]), other, &Change::Settings(users()), Trust::Own, NOW, &mut OsRng, &mut Vec::new()).unwrap();
        std::fs::remove_file(known::file(&home, other)).unwrap();
        let refused = owner::before_push(&ssh, &home, "a", other, NOW, &mut OsRng, &mut Vec::new()).unwrap_err();
        assert!(refused.code == "access-missing" && refused.message.contains("mode users"), "{}", refused.message);
    }
}
