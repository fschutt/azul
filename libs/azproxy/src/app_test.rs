use std::{
    io::{BufReader, Read, Write},
    net::{Shutdown, SocketAddr, TcpStream},
    os::{
        fd::OwnedFd,
        unix::{
            fs::PermissionsExt,
            net::{UnixListener, UnixStream},
        },
    },
    sync::{
        atomic::{AtomicBool, Ordering::SeqCst},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

use azul_storage::testing::TempDir;

use super::*;
use crate::{
    clock::Clock,
    fixtures::{container_with, keyset, open, HOST, PROGRAM, SITE},
    limits::Limits,
    runner_says::has_runner,
    server::Server,
};

fn wasix_text() -> String {
    format!(
        "format = 2\nmin_azproxy = \"{PROGRAM}\"\n\n[site]\nname = \"App\"\nhosts = [\"{HOST}\"]\nkind = \"wasix\"\n\n[routes]\ndeny = [\"/xmlrpc.php\"]\n\n[[routes.static]]\nprefix = \"/static/\"\nfrom = \"tree\"\n\n\
         [run]\nruntime = {{ tool = \"php\", version = \"8.3.38\", sha256 = \"sha256-{}\" }}\ncommand = [\"php\", \"-S\", \"127.0.0.1:${{PORT}}\"]\nsecrets = [\"WP_SECRET\"]\n\n[run.env]\nWP_SECRET = \"${{secret:WP_SECRET}}\"\n\n[[run.mount]]\nguest = \"/app\"\nfrom = \"tree\"\n",
        "f2".repeat(32)
    )
}

/// The folder of the proxy `r`, as a server has it: the sites are in `r/sites/HOST`, never in `r` itself.
fn proxy_of(dir: &TempDir) -> Store {
    Store::new(dir.path().join("r"))
}

/// The store of the site `HOST` of that proxy, as the loop of the site has it (its root is `r/sites/HOST`, the folder of the proxy is `r`).
fn store_of(dir: &TempDir) -> Store {
    proxy_of(dir).ensure_site(HOST).unwrap()
}

/// A proxy with one decoded version of a site that has an app: `r/sites/HOST/versions/1-test`.
fn version(dir: &TempDir, number: u64) -> Site {
    version_of(dir, number, &wasix_text())
}

/// The same, with the `sdt.toml` `text`.
fn version_of(dir: &TempDir, number: u64, text: &str) -> Site {
    version_with(dir, number, text, &[])
}

/// The same, with `more` files.
fn version_with(dir: &TempDir, number: u64, text: &str, more: &[(&str, &[u8])]) -> Site {
    let keys = keyset();
    let mut files: Vec<(&str, &[u8])> = vec![("index.php", b"<?php echo 1;"), ("static/a.css", b"body{}"), ("wp-config.php", b"<?php")];
    files.extend_from_slice(more);
    let (bytes, _) = container_with(&keys, text, SITE, number, &files);
    let folder = store_of(dir).versions_dir().join(format!("{number}-test"));
    crate::fixtures::decode(&open(bytes, &keys), &folder).unwrap();
    Site::load(&folder).unwrap()
}

/// What the fake runner was asked, one line for each call, and what it answers to a call of the state.
struct Fake {
    seen: Arc<Mutex<Vec<String>>>,
    state: Arc<Mutex<(u16, String)>>,
    /// The version that the answers come from; 0: they do not say.
    from: Arc<std::sync::atomic::AtomicU64>,
    /// Set when it ends.
    is_over: Arc<AtomicBool>,
    /// Its listener, under the type that can be shut down, and the file of the socket.
    listens: UnixStream,
    socket: PathBuf,
}

/// Its thread waits for the next call for ever, and holds the socket open. Linux ends that wait when the listener is shut down, a Mac only with a call.
impl Drop for Fake {
    fn drop(&mut self) {
        self.is_over.store(true, SeqCst);
        // drop: a Mac refuses this for a listener
        drop(self.listens.shutdown(Shutdown::Both));
        // drop: Linux refuses this after the line above, and a test may have taken the file away
        drop(UnixStream::connect(&self.socket));
    }
}

impl Fake {
    fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }

    fn says(&self, status: u16, json: &str) {
        *self.state.lock().unwrap() = (status, json.to_string());
    }
}

fn fake_runner(socket: &Path) -> Fake {
    let listener = UnixListener::bind(socket).unwrap();
    let listens = UnixStream::from(OwnedFd::from(listener.try_clone().unwrap()));
    let fake = Fake { seen: Arc::new(Mutex::new(Vec::new())), state: Arc::new(Mutex::new((404, r#"{"error":"none is announced"}"#.to_string()))), from: Arc::default(), is_over: Arc::default(), listens, socket: socket.to_path_buf() };
    let (seen, state, from) = (Arc::clone(&fake.seen), Arc::clone(&fake.state), Arc::clone(&fake.from));
    let is_over = Arc::clone(&fake.is_over);
    thread::spawn(move || {
        for stream in listener.incoming() {
            if is_over.load(SeqCst) {
                return;
            }
            let Ok(mut stream) = stream else { continue };
            let (seen, state, from) = (Arc::clone(&seen), Arc::clone(&state), Arc::clone(&from));
            // One that waits for a body holds up no other.
            thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let Ok(request) = raw::read_request(&mut reader, 65536) else { return };
                let length = request.header("Content-Length").and_then(|value| value.parse::<usize>().ok()).unwrap_or(0);
                let mut body = vec![0u8; length];
                if reader.read_exact(&mut body).is_err() {
                    return;
                }
                let body = String::from_utf8_lossy(&body).to_string();
                let header = |name: &str| request.header(name).unwrap_or("-").to_string();
                if request.header("X-Azrun-Site").is_some() && request.target.starts_with("/large") {
                    // Larger than a page may be, with its length or without.
                    seen.lock().unwrap().push(format!("{} {}", request.method, request.target));
                    let body = "z".repeat(900 * 1024);
                    let length = if request.target.ends_with("open") { String::new() } else { format!("Content-Length: {}\r\n", body.len()) };
                    let _ = stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: image/x\r\n{length}\r\n{body}").as_bytes());
                } else if request.header("X-Azrun-Site").is_some() && request.target.starts_with("/over") {
                    // The app had the request until its time was over, and its process starts anew.
                    seen.lock().unwrap().push(format!("{} {}", request.method, request.target));
                    thread::sleep(Duration::from_millis(300));
                    let headers = [("Retry-After", "30".to_string()), (azrun::forward::REFUSAL_HEADER, azrun::stands::Stands::Starting.word().to_string())];
                    let _ = raw::write_answer(&mut stream, 504, &headers, b"the app did not answer within 60 seconds");
                } else if request.header("X-Azrun-Site").is_some() && request.target.starts_with("/uploads/there-") {
                    // A file of a folder of the app, which the runner gives itself.
                    let _ = raw::write_answer(&mut stream, 200, &[("Content-Type", "image/png".to_string()), (azrun::forward::FILE_HEADER, "folder".to_string())], b"png");
                } else if request.header("X-Azrun-Site").is_some() && request.target.starts_with("/who") {
                    let _ = raw::write_answer(&mut stream, 200, &[("Content-Type", "text/html".to_string())], format!("for={} version={}", header("X-Forwarded-For"), header("X-Azrun-Version")).as_bytes());
                } else if request.header("X-Azrun-Site").is_some() && request.target.starts_with("/pause") {
                    let _ = raw::write_answer(&mut stream, 200, &[("Content-Type", "text/plain".to_string())], header(azrun::bridge::PAUSE).as_bytes());
                } else if request.header("X-Azrun-Site").is_some() && request.target.starts_with("/page") {
                    // A page that may be kept: no cookie, and a number that says how many requests reached the runner.
                    let count = {
                        let mut seen = seen.lock().unwrap();
                        seen.push(format!("{} {} cookie={}", request.method, request.target, header("Cookie")));
                        seen.len()
                    };
                    let mut headers = vec![("Content-Type", "text/html".to_string())];
                    match from.load(std::sync::atomic::Ordering::SeqCst) {
                        0 => {}
                        number => headers.push(("X-Azrun-Version", number.to_string())),
                    }
                    let _ = raw::write_answer(&mut stream, 200, &headers, if request.target.starts_with("/page/html") { format!("<html><body><p>page {count}</p></body></html>") } else { format!("page {count}") }.as_bytes());
                } else if request.header("X-Azrun-Site").is_some() {
                    seen.lock().unwrap().push(format!(
                        "{} {} site={} version={} proto={} for={} host={} body={body}",
                        request.method,
                        request.target,
                        header("X-Azrun-Site"),
                        header("X-Azrun-Version"),
                        header("X-Forwarded-Proto"),
                        header("X-Forwarded-For"),
                        header("X-Forwarded-Host")
                    ));
                    let _ = raw::write_answer(&mut stream, 200, &[("Content-Type", "text/plain".to_string()), ("Set-Cookie", "app=1".to_string())], b"app says hi");
                } else if request.target.starts_with("/v1/state") {
                    seen.lock().unwrap().push(format!("{} {}", request.method, request.target));
                    let (status, json) = state.lock().unwrap().clone();
                    let _ = raw::write_answer(&mut stream, status, &[("Content-Type", "application/json".to_string())], json.as_bytes());
                } else {
                    seen.lock().unwrap().push(format!("{} {} {body}", request.method, request.target));
                    let _ = raw::write_answer(&mut stream, 200, &[("Content-Type", "application/json".to_string())], b"{\"ok\":true}");
                }
            });
        }
    });
    fake
}

#[test]
fn a_fake_runner_ends_with_its_test() {
    let dir = TempDir::new("app-fake");
    let socket = dir.path().join("s");
    let fake = fake_runner(&socket);
    let is_over = Arc::downgrade(&fake.is_over);
    assert!(UnixStream::connect(&socket).is_ok());
    drop(fake);
    let ends = (0..1_000).any(|_| {
        thread::sleep(Duration::from_millis(10));
        is_over.strong_count() == 0
    });
    assert!(ends, "its thread still waits for a call");
}

fn talk(addr: SocketAddr, raw_request: impl AsRef<[u8]>) -> String {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    stream.write_all(raw_request.as_ref()).unwrap();
    let mut out = Vec::new();
    let _ = stream.read_to_end(&mut out);
    String::from_utf8_lossy(&out).to_string()
}

#[test]
fn a_secret_is_made_once_under_the_folder_of_the_proxy_and_kept_for_the_owner_alone() {
    let dir = TempDir::new("app");
    let store = store_of(&dir);
    let names = vec!["WP_SECRET".to_string(), "OTHER".to_string()];
    let first = secrets_of(&store, "blog.example.org", &names, None, Lacking::Make).unwrap();
    assert_eq!(first.len(), 2);
    assert!(first.iter().all(|(_, value)| value.len() == 32 && value.bytes().all(|byte| byte.is_ascii_alphanumeric())), "a key of 32 bytes as it is: {first:?}");
    assert_ne!(first[0].1, first[1].1);
    assert_eq!(secrets_of(&store, "blog.example.org", &names, None, Lacking::Make).unwrap(), first, "the next look reads the same values");
    let folder = proxy_of(&dir).root().join("secrets").join("blog.example.org");
    assert!(!store.root().join("secrets").exists(), "the secrets are in the folder of the proxy and not in the folder of the site");
    assert_eq!(fs::metadata(&folder).unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(fs::metadata(folder.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(fs::metadata(folder.join("WP_SECRET")).unwrap().permissions().mode() & 0o777, 0o600);
    fs::write(folder.join("OTHER"), "set-by-the-owner\n").unwrap();
    assert_eq!(secrets_of(&store, "blog.example.org", &names, None, Lacking::Make).unwrap()[1].1, "set-by-the-owner");
    let mut left: Vec<String> = fs::read_dir(&folder).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().to_string()).collect();
    left.sort();
    assert_eq!(left, vec!["OTHER".to_string(), "WP_SECRET".to_string()], "no temporary file is left");
    assert!(secrets_of(&store, "blog.example.org", &["../x".to_string()], None, Lacking::Make).unwrap_err().words("").contains("no name of a file"));
}

#[test]
fn an_empty_secret_file_counts_as_missing_and_is_replaced_whole_with_mode_0600() {
    let dir = TempDir::new("app");
    let root = dir.path().join("r");
    let folder = root.join("secrets").join("blog.example.org");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("WP_SECRET"), "").unwrap();
    fs::set_permissions(folder.join("WP_SECRET"), fs::Permissions::from_mode(0o644)).unwrap();
    fs::write(folder.join("BLANK"), "  \n").unwrap();
    let names = vec!["WP_SECRET".to_string(), "BLANK".to_string()];
    let made = secrets_of(&Store::new(&root), "blog.example.org", &names, None, Lacking::Make).unwrap();
    assert!(made.iter().all(|(_, value)| value.len() == 32), "{made:?}");
    for name in &names {
        assert_eq!(fs::metadata(folder.join(name)).unwrap().permissions().mode() & 0o777, 0o600, "{name}");
        assert_eq!(fs::read_to_string(folder.join(name)).unwrap().len(), 32, "{name}");
    }
    assert_eq!(secrets_of(&Store::new(&root), "blog.example.org", &names, None, Lacking::Make).unwrap(), made);
}

#[test]
fn the_group_of_the_runner_walks_from_the_folder_of_the_proxy_down_to_the_versions_of_the_site_and_no_further() {
    let dir = TempDir::new("app");
    let proxy = proxy_of(&dir);
    let site = proxy.ensure_site(HOST).unwrap();
    let other = proxy.ensure_site("other.example.org").unwrap();
    perm::make_private_dir(&proxy.root().join("secrets")).unwrap();
    let version_dir = site.versions_dir().join("1-test");
    fs::create_dir_all(&version_dir).unwrap();
    let group = fs::metadata(proxy.root()).unwrap().gid();
    open_the_way(proxy.root(), &version_dir, group).unwrap();
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    for folder in [proxy.root().to_path_buf(), proxy.sites_dir(), site.root().to_path_buf(), site.versions_dir()] {
        assert_eq!(mode(&folder), 0o710, "{}", folder.display());
    }
    for closed in [other.root().to_path_buf(), other.versions_dir(), site.state_dir(), site.incoming_dir(), proxy.root().join("secrets")] {
        assert_eq!(mode(&closed), 0o700, "{} stays closed", closed.display());
    }
    open_the_way(proxy.root(), &version_dir, group).unwrap();
    let outside = dir.path().join("elsewhere").join("1-test");
    fs::create_dir_all(&outside).unwrap();
    assert!(open_the_way(proxy.root(), &outside, group).unwrap_err().contains("not inside the folder of the proxy"));
    // The folders of a proxy that has no `sites` level (the flat form of the older tests) are walked the same way.
    let flat = dir.path().join("flat");
    fs::create_dir_all(flat.join("versions").join("1-test")).unwrap();
    open_the_way(&flat, &flat.join("versions").join("1-test"), group).unwrap();
    assert_eq!((mode(&flat), mode(&flat.join("versions"))), (0o710, 0o710));
}

#[test]
fn a_form_stays_with_the_app_and_a_script_of_the_version_before_does_not() {
    let dir = TempDir::new("app");
    let script = "static/app.3f9c1e2a7b4d.js";
    let before = Arc::new(version_with(&dir, 1, &wasix_text(), &[(script, b"old"), ("static/prices-v2026abc.pdf", b"old")]));
    let live = version_with(&dir, 2, &wasix_text(), &[("static/form/index.html", b"<form>")]);
    let probe = http::parse(format!("GET /static/form HTTP/1.1\r\nHost: {HOST}").as_bytes()).unwrap();
    assert!(!for_the_app(&live, &probe, true, || false), "a browser is sent to /static/form/");
    assert!(for_the_app(&live, &probe, false, || false), "what is posted there is for the app");
    let path = format!("/{script}");
    let older = || vec![Arc::clone(&before)];
    assert!(in_an_older_version(&live, older, &path), "a page that is still open loads it");
    assert!(!in_an_older_version(&live, Vec::new, &path) && !in_an_older_version(&before, older, &path) && !in_an_older_version(&live, older, "/static/gone.js"));
    assert!(!in_an_older_version(&live, older, "/static/prices-v2026abc.pdf"), "the app may give it to its customers only now");
}

#[test]
fn a_request_for_the_app_goes_to_the_runner_and_a_file_of_the_tree_is_answered_by_the_proxy() {
    let dir = TempDir::new("app");
    let site = version(&dir, 1);
    let socket = socket_for(proxy_of(&dir).root());
    let fake = fake_runner(&socket);
    let shared = Arc::new(Shared::new(Some(site)));
    // The versions are in `r/sites/HOST/versions`; the socket is the one of the proxy (`r/azrun.sock`), as the table of the sites has it.
    let sites = Arc::new(Sites::with_runner(crate::fixtures::runner_link(socket)));
    sites.add(HOST, shared);
    // With a second site a host that names none is no site (the proxy gives a lone site to any host).
    sites.add("static.example.org", Arc::new(Shared::new(None)));
    let clock: Clock = Arc::new(|| 784_111_777);
    let server = Server::bind("127.0.0.1", 0, sites, Limits::default(), clock).unwrap();
    let (addr, stop) = (server.addr(), server.stop_handle());
    let handle = thread::spawn(move || server.run());

    let file = talk(addr, &format!("GET /static/a.css HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n"));
    assert!(file.starts_with("HTTP/1.1 200") && file.ends_with("body{}"), "{file}");
    // The folder of the proxy never reaches the app, whose router would give out the list of statements.
    for path in [format!("{}_azl/statements.toml", "/".repeat(4200)), "/_azl/statements.toml".to_string(), "/x/../_azl/statements.toml".to_string()] {
        let answer = talk(addr, &format!("GET {path} HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n"));
        assert!(answer.starts_with("HTTP/1.1 404"), "{}", &answer[..answer.len().min(200)]);
    }
    assert!(fake.seen().is_empty(), "the proxy answered the file itself");

    let page = talk(addr, &format!("GET /?p=3 HTTP/1.1\r\nHost: {HOST}\r\nCookie: azp-bucket=zz; theme=dark\r\nConnection: close\r\n\r\n"));
    assert!(page.starts_with("HTTP/1.1 200") && page.ends_with("app says hi") && page.contains("Set-Cookie: app=1"), "{page} seen={:?}", fake.seen());
    let seen = fake.seen();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert!(seen[0].starts_with(&format!("GET /?p=3 site={HOST} version=- proto=http for=0.0.0.0 host={HOST}")), "{}", seen[0]);

    let posted = talk(addr, &format!("POST /wp-login.php HTTP/1.1\r\nHost: {HOST}\r\nContent-Length: 5\r\nConnection: close\r\n\r\na=b&c"));
    assert!(posted.starts_with("HTTP/1.1 200") && posted.ends_with("app says hi"), "{posted}");
    assert!(fake.seen()[1].starts_with("POST /wp-login.php ") && fake.seen()[1].ends_with("body=a=b&c"), "{:?}", fake.seen());

    let denied = talk(addr, &format!("GET /xmlrpc.php HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n"));
    assert!(denied.starts_with("HTTP/1.1 403"), "{denied}");
    let other = talk(addr, "GET / HTTP/1.1\r\nHost: other.example.org\r\nConnection: close\r\n\r\n");
    assert!(other.starts_with("HTTP/1.1 421") && !other.contains("app says hi"), "{other}");
    assert_eq!(fake.seen().len(), 2, "a denied path and a host of no site never reach the runner");

    stop.stop();
    handle.join().unwrap();
}

#[test]
fn a_version_is_laid_out_announced_switched_and_stopped_as_the_picture_asks() {
    let dir = TempDir::new("app");
    let site = version(&dir, 1);
    let fake = fake_runner(&socket_for(proxy_of(&dir).root()));
    let shared = Shared::new(Some(site));
    let store = store_of(&dir);
    let mut last = String::new();
    let mut said: Vec<String> = Vec::new();

    assert!(sync(&store, &shared, 784_111_777, &mut last, &mut |line| said.push(line.to_string())), "a version that was announced is starting: the loop looks again soon");
    let seen = fake.seen();
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert!(seen[0].starts_with("GET /v1/state?site=site.example.org"), "{}", seen[0]);
    assert!(seen[1].starts_with("POST /v1/version {") && seen[1].contains("\"mode\":\"live\"") && seen[1].contains("\"version\":1") && seen[1].contains("\"WP_SECRET\":\""), "{}", seen[1]);
    assert!(said.iter().any(|line| line.contains("announced to the runner as live")), "{said:?}");
    assert_eq!(fs::read(dir.path().join("r/sites").join(HOST).join("versions/1-test/tree/index.php")).unwrap(), b"<?php echo 1;");
    assert!(dir.path().join("r/secrets").join(HOST).join("WP_SECRET").exists(), "the secrets are in the folder of the proxy");
    assert!(!dir.path().join("r/sites").join(HOST).join("secrets").exists());

    // The runner holds the version, ready and live: the next look needs only the call of the state.
    fake.says(200, &format!(r#"{{"sites":{{"{HOST}":{{"live":1,"versions":[{{"version":1,"state":"ready"}},{{"version":7,"state":"ready"}}]}}}}}}"#));
    said.clear();
    assert!(!sync(&store, &shared, 784_111_777, &mut last, &mut |line| said.push(line.to_string())), "a version that is ready is no reason to look again soon");
    let seen = fake.seen();
    assert!(seen[2].starts_with("GET /v1/state"), "{seen:?}");
    assert!(seen[3].starts_with("POST /v1/stop") && seen[3].contains("\"version\":7"), "a version that no visitor is shown is stopped: {seen:?}");
    assert_eq!(seen.len(), 4, "{seen:?}");

    // A version that is ready and not live is switched to when it is the live one of the picture.
    fake.says(200, &format!(r#"{{"sites":{{"{HOST}":{{"live":0,"versions":[{{"version":1,"state":"ready"}}]}}}}}}"#));
    sync(&store, &shared, 784_111_777, &mut last, &mut |line| said.push(line.to_string()));
    assert!(fake.seen()[5].starts_with("POST /v1/switch") && fake.seen()[5].contains("\"version\":1"), "{:?}", fake.seen());
    assert!(said.iter().any(|line| line.contains("is live in the runner")), "{said:?}");
}

#[test]
fn a_runner_that_cannot_be_reached_is_said_once_and_tried_again() {
    let dir = TempDir::new("app");
    let site = version(&dir, 1);
    let shared = Shared::new(Some(site));
    let store = store_of(&dir);
    let mut last = String::new();
    let mut said: Vec<String> = Vec::new();
    for _ in 0..3 {
        sync(&store, &shared, 784_111_777, &mut last, &mut |line| said.push(line.to_string()));
    }
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].starts_with("app runner: "), "{said:?}");
    assert!(!last.is_empty());
}

/// The trouble of 2026-12-19: an update gave every file of the proxy back to its own group, the runner could not read the version any
/// more, and the site answered 503 until a person looked. The group and the modes are set again at each announcement, a refused one is
/// tried again soon, and the status names it until it works.
#[test]
fn a_refused_announcement_is_named_in_the_state_tried_again_soon_and_heals() {
    let dir = TempDir::new("app");
    let site = version(&dir, 1);
    let version_dir = site.dir().to_path_buf();
    let shared = Shared::new(Some(site));
    let store = store_of(&dir);
    let mut last = String::new();
    let mut quiet = |_: &str| {};
    assert!(sync(&store, &shared, 100, &mut last, &mut quiet), "a look that failed asks for another one soon");
    let state = ServiceState::load(&store.app_state_file()).unwrap();
    assert_eq!((state.word, state.version, state.since), (Word::Failed, 1, 100));
    assert!(state.note.contains("app runner"), "{}", state.note);
    let info = crate::sitelist::collect(&proxy_of(&dir), 120, Some(HOST)).unwrap().remove(0);
    assert!(info.problem.as_deref().is_some_and(|text| text.contains("the app does not answer: app runner")), "{:?}", info.problem);
    let mut text = Vec::new();
    crate::commands::status(&proxy_of(&dir), &crate::config::Config::default(), &Limits::default(), 120, Some(HOST), &mut text).unwrap();
    assert!(String::from_utf8_lossy(&text).contains("app           failed, version 1, since 20 s ago: app runner"), "{}", String::from_utf8_lossy(&text));

    let fake = fake_runner(&socket_for(proxy_of(&dir).root()));
    assert!(sync(&store, &shared, 130, &mut last, &mut quiet));
    assert_eq!(ServiceState::load(&store.app_state_file()).unwrap().word, Word::Starting);
    // The modes are taken away while the tree stands: the next announcement (the runner started again and knows nothing) sets them.
    let group = fs::metadata(&version_dir).unwrap().gid();
    for name in ["tree", "tree/index.php", "sdt.toml"] {
        fs::set_permissions(version_dir.join(name), fs::Permissions::from_mode(0o700)).unwrap();
    }
    assert_eq!(bridge::materialize_tree(&version_dir, PROGRAM, Some(group)).unwrap(), 3);
    assert_eq!(fs::metadata(version_dir.join("tree/index.php")).unwrap().permissions().mode() & 0o777, 0o640);
    assert_eq!(fs::metadata(version_dir.join("tree")).unwrap().permissions().mode() & 0o777, 0o750);

    fake.says(200, &format!(r#"{{"sites":{{"{HOST}":{{"live":1,"versions":[{{"version":1,"state":"ready"}}]}}}}}}"#));
    assert!(!sync(&store, &shared, 140, &mut last, &mut quiet));
    assert_eq!(ServiceState::load(&store.app_state_file()).unwrap(), ServiceState::new(140, Word::Ready, 1, ""));
    assert_eq!(crate::sitelist::collect(&proxy_of(&dir), 150, Some(HOST)).unwrap()[0].problem, None);
}

/// The backup of the database of a site failed for days and nobody saw it: only the log of the runner had the line. It is a problem of the
/// site now, and stays one through a deploy, until the backup ran again and ended well.
#[test]
fn a_job_that_fails_is_a_problem_of_the_site_until_it_ended_well() {
    let dir = TempDir::new("app");
    let shared = Shared::new(Some(version(&dir, 1)));
    let store = store_of(&dir);
    let fake = fake_runner(&socket_for(proxy_of(&dir).root()));
    let mut last = String::new();
    let mut look = |now: u64, jobs: &str| {
        fake.says(200, &format!(r#"{{"sites":{{"{HOST}":{{"live":1,"versions":[{{"version":1,"state":"ready"{jobs}}}]}}}}}}"#));
        sync(&store, &shared, now, &mut last, &mut |_| {});
        crate::sitelist::collect(&proxy_of(&dir), now, Some(HOST)).unwrap().remove(0)
    };
    let backup = |word: &str, note: &str| format!(r#","jobs":[{{"name":"backup","last":"{word}","note":"{note}","seconds":60}}]"#);
    let info = look(1_000, &backup("failed", "exit code 1"));
    assert_eq!(info.problem.as_deref(), Some("the job backup: failed: exit code 1"));
    assert_eq!(info.services.troubled_jobs().map(|job| job.since).collect::<Vec<_>>(), [940]);
    let mut text = Vec::new();
    crate::commands::status(&proxy_of(&dir), &crate::config::Config::default(), &Limits::default(), 1_000, Some(HOST), &mut text).unwrap();
    assert!(String::from_utf8_lossy(&text).contains("job           backup, since 1 min ago: failed: exit code 1"), "{}", String::from_utf8_lossy(&text));
    assert!(look(2_000, &backup("not-yet", "")).problem.is_some(), "a new start is no good news");
    assert!(look(2_100, "").problem.is_some(), "a runner that says nothing about the jobs takes nothing back");
    assert!(look(2_200, &backup("a-word-of-later", "")).problem.is_some_and(|text| text.contains("a-word-of-later")));
    assert_eq!(look(3_000, &backup("done", "exit code 0")).problem, None);
}

/// A full disk: the line about the state is written once, not at every look.
#[test]
fn a_state_that_cannot_be_written_is_said_once() {
    let dir = TempDir::new("app");
    let shared = Shared::new(Some(version(&dir, 1)));
    let store = store_of(&dir);
    let fake = fake_runner(&socket_for(proxy_of(&dir).root()));
    fake.says(200, &format!(r#"{{"sites":{{"{HOST}":{{"live":1,"versions":[{{"version":1,"state":"ready"}}]}}}}}}"#));
    let _ = fs::remove_dir_all(store.state_dir());
    fs::write(store.state_dir(), "no folder").unwrap();
    let (mut last, mut said) = (String::new(), Vec::<String>::new());
    for _ in 0..5 {
        sync(&store, &shared, 100, &mut last, &mut |line| said.push(line.to_string()));
    }
    assert_eq!(said.iter().filter(|line| line.contains("the state could not be written")).count(), 1, "{said:?}");
    fs::remove_file(store.state_dir()).unwrap();
    fs::create_dir(store.state_dir()).unwrap();
    sync(&store, &shared, 100, &mut last, &mut |line| said.push(line.to_string()));
    assert_eq!(ServiceState::load(&store.app_state_file()).unwrap().word, Word::Ready);
}

#[test]
fn a_version_that_the_runner_gave_up_is_announced_again_after_a_while() {
    let dir = TempDir::new("app");
    let shared = Shared::new(Some(version(&dir, 1)));
    let store = store_of(&dir);
    let fake = fake_runner(&socket_for(proxy_of(&dir).root()));
    let failed = |seconds: u64| format!(r#"{{"sites":{{"{HOST}":{{"live":null,"versions":[{{"version":1,"state":"failed","seconds_in_state":{seconds},"reason":"the app ended 5 times"}}]}}}}}}"#);
    let mut last = String::new();
    fake.says(200, &failed(10));
    sync(&store, &shared, 100, &mut last, &mut |_| {});
    assert_eq!(fake.seen().len(), 1, "not yet: {:?}", fake.seen());
    assert!(ServiceState::load(&store.app_state_file()).unwrap().note.contains("ended 5 times"));
    fake.says(200, &failed(FAILED_AGAIN_SECONDS));
    assert!(sync(&store, &shared, 500, &mut last, &mut |_| {}));
    assert!(fake.seen().last().unwrap().starts_with("POST /v1/version"), "{:?}", fake.seen());
}

/// The app of version 6 does not start, and the runner goes on with version 5: its visitors still get their mails.
#[test]
fn the_version_that_goes_on_answering_keeps_its_way_to_the_mail() {
    let dir = TempDir::new("app");
    let shared = Shared::new(Some(version(&dir, 6)));
    let store = store_of(&dir);
    let fake = fake_runner(&socket_for(proxy_of(&dir).root()));
    fake.says(200, &format!(r#"{{"sites":{{"{HOST}":{{"live":5,"versions":[{{"version":5,"state":"ready"}},{{"version":6,"state":"failed","seconds_in_state":10}}]}}}}}}"#));
    let mut doors = crate::outside::Service::default();
    doors.look(&store, &shared, None, 100, &mut |line| panic!("{line}"));
    sync(&store, &shared, 100, &mut String::new(), &mut |_| {});
    let sign_in = |version: u64| {
        let way = crate::outside::link(&store, HOST, version, Stands::OnSite, &[]).unwrap().mail;
        let stream = std::os::unix::net::UnixStream::connect(&way.socket).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        std::io::BufRead::read_line(&mut reader, &mut line).unwrap();
        let login = azlin_sdt::text::base64_std(format!("\0{}\0{}", way.user, way.password).as_bytes());
        reader.get_mut().write_all(format!("AUTH PLAIN {login}\r\n").as_bytes()).unwrap();
        line.clear();
        std::io::BufRead::read_line(&mut reader, &mut line).unwrap();
        line.get(..3).unwrap_or("").to_string()
    };
    assert_eq!([5, 6, 4].map(sign_in), ["235", "235", "535"]);
}

/// It is read from what the visitors are shown, and not from the last look: a preview that went live a moment ago has real customers.
#[test]
fn the_deployment_says_at_every_moment_which_version_is_a_preview() {
    let dir = TempDir::new("app");
    let shared = Shared::new(Some(version(&dir, 1)));
    let (two, three) = (Arc::new(version(&dir, 2)), Arc::new(version(&dir, 3)));
    let preview = |site: &Arc<Site>, until: u64| crate::rollout::Preview { token: crate::plan::token_hash(HOST, "tok1"), until, site: Arc::clone(site), of_key: true };
    let picture = |previews: Vec<crate::rollout::Preview>| crate::rollout::Picture { host: HOST.to_string(), previews, ..crate::rollout::Picture::default() };
    let on_show = shared.on_show();
    let now = |at: u64| [1, 2, 3].map(|version| on_show.stands(version, at));
    assert_eq!(now(100), [Some(Stands::OnSite), None, None]);
    // A link that has ended shows nothing, and a preview of the version that is live is no preview.
    shared.set_picture(picture(vec![preview(&two, 1_000), preview(&three, 50), preview(&shared.get().unwrap(), 1_000)]));
    assert_eq!(now(100), [Some(Stands::OnSite), Some(Stands::Preview), None]);
    assert_eq!(standing(&shared, 100).iter().map(|(site, stands)| (site.version, *stands)).collect::<Vec<_>>(), [(1, Stands::OnSite), (2, Stands::Preview)]);
    shared.set_arc(Arc::clone(&two));
    assert_eq!(now(100), [Some(Stands::Preview), Some(Stands::OnSite), None], "at once, without a look");
    shared.set_picture(crate::rollout::Picture { split: Some(crate::rollout::Split { new: three, old: two, percent: 10 }), ..picture(Vec::new()) });
    assert_eq!(now(100), [None, Some(Stands::OnSite), Some(Stands::OnSite)], "both versions of a share have visitors of the site");
}

/// The same app, with a database that somebody else runs.
fn with_database(dir: &TempDir, number: u64) -> Site {
    let text = wasix_text().replace("secrets = [\"WP_SECRET\"]", "secrets = [\"WP_SECRET\", \"DB_PASSWORD\", \"DB_URL\"]").replace("[run.env]\n", "[run.env]\nDB_PASSWORD = \"${secret:DB_PASSWORD}\"\nDB_URL = \"${secret:DB_URL}\"\n");
    version_of(dir, number, &text)
}

/// A deploy said "live for everybody", and visitors got 503 until somebody set the password that the app waited for.
#[test]
fn an_app_without_its_secrets_says_which_ones_and_starts_when_they_are_there() {
    use crate::relay::store as relay_store;
    let dir = TempDir::new("app");
    let shared = Shared::new(Some(with_database(&dir, 1)));
    let store = store_of(&dir);
    let fake = fake_runner(&socket_for(store.base_root()));
    fake.says(200, r#"{"sites":{}}"#);
    let (mut last, mut said) = (String::new(), Vec::new());
    let mut look = |now: u64| {
        let again = sync(&store, &shared, now, &mut last, &mut |line| said.push(line.to_string()));
        (again, ServiceState::load(&store.app_state_file()).unwrap(), fake.seen().iter().filter(|line| line.starts_with("POST /v1/version")).count(), said.len())
    };
    let (again, state, started, lines) = look(100);
    assert_eq!((again, state.word, state.version, started, lines), (true, Word::NoSecret, 1, 0, 1));
    assert_eq!((state.unset_secrets(), state.said()), (vec!["DB_PASSWORD".to_string(), "DB_URL".to_string()], "DB_PASSWORD, DB_URL are not set".to_string()));
    assert_eq!(look(101).3, 1, "it is said once");
    let set = |name: &str| relay_store::secret_write(&store.base_root().join("secrets"), HOST, name, b"x").unwrap();
    set("DB_PASSWORD");
    assert_eq!(look(102).1.said(), "DB_URL is not set");
    set("DB_URL");
    let (_, state, started, _) = look(103);
    assert_eq!((state.word, started), (Word::Starting, 1));
    assert_eq!(state.note, "visitors get it when / answers with 200 (health in azproxy.json)");
    assert!(said[0].contains("the secret DB_PASSWORD is not set for") && said[0].contains("--secret DB_URL"), "{}", said[0]);
}

#[test]
fn a_preview_without_its_secrets_leaves_the_live_version_alone() {
    let dir = TempDir::new("app");
    let shared = Shared::new(Some(version(&dir, 1)));
    let store = store_of(&dir);
    let fake = fake_runner(&socket_for(store.base_root()));
    let preview = crate::rollout::Preview { token: crate::plan::token_hash(HOST, "tok1"), until: 1_000, site: Arc::new(with_database(&dir, 2)), of_key: false };
    shared.set_picture(crate::rollout::Picture { host: HOST.to_string(), previews: vec![preview], ..crate::rollout::Picture::default() });
    fake.says(200, &format!(r#"{{"sites":{{"{HOST}":{{"live":1,"versions":[{{"version":1,"state":"ready"}}]}}}}}}"#));
    let mut said = Vec::new();
    sync(&store, &shared, 100, &mut String::new(), &mut |line| said.push(line.to_string()));
    let state = ServiceState::load(&store.app_state_file()).unwrap();
    assert_eq!((state.word, state.version), (Word::Ready, 1), "{said:?}");
    assert!(said.iter().any(|line| line.contains("version 2 is not started: the secret DB_PASSWORD is not set")), "{said:?}");
}

#[test]
fn a_version_that_goes_live_is_starting_before_anybody_reads_that_it_is_live() {
    let dir = TempDir::new("app");
    let shared = Shared::new(Some(version(&dir, 1)));
    let store = store_of(&dir);
    ServiceState::new(50, Word::Ready, 1, "").note_in(&store.app_state_file()).unwrap();
    let state = || ServiceState::load(&store.app_state_file()).map(|state| (state.word, state.version));
    let mut begun = None;
    begins(&store, &shared, 60, &mut begun);
    assert_eq!(state(), Some((Word::Ready, 1)), "a proxy that starts again takes nothing back");
    shared.set_arc(Arc::new(version(&dir, 2)));
    begins(&store, &shared, 70, &mut begun);
    assert_eq!(state(), Some((Word::Starting, 2)));
    ServiceState::new(80, Word::Failed, 2, "no answer").note_in(&store.app_state_file()).unwrap();
    begins(&store, &shared, 90, &mut begun);
    assert_eq!(state(), Some((Word::Failed, 2)), "once for each version");
}

/// The visitor needs no reason, and whoever holds the link of the owner reads it.
#[test]
fn a_503_names_the_reason_to_the_owner_alone() {
    let dir = TempDir::new("app");
    let site = Arc::new(with_database(&dir, 1));
    let shared = Shared::new(None);
    shared.set_arc(Arc::clone(&site));
    let preview = crate::rollout::Preview { token: crate::plan::token_hash(HOST, "tok1"), until: 1_800_000_100, site, of_key: false };
    shared.set_picture(crate::rollout::Picture { host: HOST.to_string(), previews: vec![preview], ..crate::rollout::Picture::default() });
    shared.set_app_state(Some(ServiceState::new(1, Word::NoSecret, 1, "DB_PASSWORD")));
    with_server(&dir, shared, |ask, _| {
        let get = |more: &str| ask(&format!("GET /page HTTP/1.1\r\nHost: {HOST}\r\n{more}Connection: close\r\n\r\n"));
        let owner = get("Cookie: azp-preview=tok1\r\n");
        assert!(owner.starts_with("HTTP/1.1 503") && owner.contains("DB_PASSWORD is not set"), "{owner}");
        assert!(!get("").contains("DB_PASSWORD"));
    });
}

/// The key of the doors could not be written at the first start (a full disk): the app has no mail until it starts again with it.
#[test]
fn an_app_that_was_started_without_its_ways_out_starts_again_when_there_are_some() {
    let dir = TempDir::new("app");
    let shared = Shared::new(Some(version(&dir, 1)));
    let store = store_of(&dir);
    let fake = fake_runner(&socket_for(proxy_of(&dir).root()));
    let state = |outside: &str| format!(r#"{{"sites":{{"{HOST}":{{"live":1,"versions":[{{"version":1,"state":"ready"{outside}}}]}}}}}}"#);
    let now = crate::outside::link(&store, HOST, 1, Stands::OnSite, &[]).unwrap().id();
    // A runner of an earlier version does not say; it would never have them.
    for (outside, again) in [(String::new(), false), (format!(r#","outside":"{now}""#), false), (r#","outside":null"#.to_string(), true), (r#","outside":"another""#.to_string(), true)] {
        let before = fake.seen().len();
        fake.says(200, &state(&outside));
        sync(&store, &shared, 100, &mut String::new(), &mut |_| {});
        assert_eq!(fake.seen()[before..].iter().any(|line| line.contains("stop")), again, "{outside}: {:?}", fake.seen());
    }
}

/// The environment of a program is fixed when it starts: a key that the owner sets for a site that runs would wait for the next version.
#[test]
fn an_app_starts_again_when_one_of_its_secrets_is_set_anew_and_only_then() {
    let dir = TempDir::new("app");
    let shared = Shared::new(Some(version(&dir, 1)));
    let store = store_of(&dir);
    let fake = fake_runner(&socket_for(proxy_of(&dir).root()));
    let look = |answer: Option<&str>| {
        match answer {
            Some(state) => fake.says(200, &format!(r#"{{"sites":{{"{HOST}":{{"live":1,"versions":[{{"version":1,"state":"{state}"}}]}}}}}}"#)),
            None => fake.says(404, r#"{"error":"none is announced"}"#),
        }
        let (before, mut said) = (fake.seen().len(), Vec::new());
        sync(&store, &shared, 100, &mut String::new(), &mut |line| said.push(line.to_string()));
        let calls: Vec<String> = fake.seen()[before..].iter().filter(|line| line.starts_with("POST ")).cloned().collect();
        (calls, said.join("\n"))
    };
    let set = |value: &str| crate::relay::store::secret_write(&proxy_of(&dir).root().join("secrets"), HOST, "WP_SECRET", value.as_bytes()).map(drop).unwrap();
    // A program that an earlier proxy started: nobody knows what it has, and it goes on.
    set("the first one");
    assert!(look(Some("ready")).0.is_empty());
    let (calls, _) = look(None);
    assert!(calls.len() == 1 && calls[0].contains("the first one"), "{calls:?}");
    assert!(look(Some("starting")).0.is_empty() && look(Some("ready")).0.is_empty(), "it has the secret of the site");
    set("a new one");
    let (calls, said) = look(Some("ready"));
    assert!(calls.len() == 1 && calls[0].starts_with("POST /v1/stop "), "{calls:?}");
    assert!(said.contains("one of its secrets is another one") && !said.contains("a new one"), "{said}");
    let (calls, _) = look(None);
    assert!(calls.len() == 1 && calls[0].contains("a new one"), "{calls:?}");
    assert!(look(Some("ready")).0.is_empty(), "once");
    // The key was why it failed: the new one is tried at once and not after the wait.
    set("a third one");
    let (calls, _) = look(Some("failed"));
    assert!(calls.len() == 1 && calls[0].contains("a third one"), "{calls:?}");
}

/// The process says to the mail door what it was started as, so it never changes its place as it is: the preview that goes live starts again, and
/// so does the version that is a preview again. The one that the runner has live is never stopped for it, or the site would have no app.
#[test]
fn a_version_that_changes_its_place_starts_again_with_the_login_of_the_new_one() {
    let dir = TempDir::new("app");
    let shared = Shared::new(Some(version(&dir, 2)));
    let store = store_of(&dir);
    let fake = fake_runner(&socket_for(proxy_of(&dir).root()));
    let id = |number: u64, started: Stands| crate::outside::link(&store, HOST, number, started, &[]).unwrap().id();
    assert_ne!(id(2, Stands::OnSite), id(2, Stands::Preview));
    // Whether version 2 is stopped, and whether it is switched to.
    let look = |live: u64, versions: &[(u64, Stands)]| {
        let rows: Vec<String> = versions.iter().map(|(number, started)| format!(r#"{{"version":{number},"state":"ready","outside":"{}"}}"#, id(*number, *started))).collect();
        fake.says(200, &format!(r#"{{"sites":{{"{HOST}":{{"live":{live},"versions":[{}]}}}}}}"#, rows.join(",")));
        let before = fake.seen().len();
        sync(&store, &shared, 100, &mut String::new(), &mut |_| {});
        let seen = fake.seen()[before..].join("\n");
        [r#"/v1/stop {"#, r#"/v1/switch {"#].map(|call| seen.lines().any(|line| line.contains(call) && line.contains(r#""version":2"#)))
    };
    // Version 2 was a preview and goes live beside 1: it is not switched to as it is.
    assert_eq!(look(1, &[(1, Stands::OnSite), (2, Stands::Preview)]), [true, false]);
    assert_eq!(look(1, &[(1, Stands::OnSite), (2, Stands::OnSite)]), [false, true]);
    // Back to 1, with a link of 2 that is open: 2 goes on for the visitors of the site until 1 is ready.
    let two = shared.get().unwrap();
    shared.set_arc(Arc::new(version(&dir, 1)));
    shared.set_picture(crate::rollout::Picture { host: HOST.to_string(), previews: vec![crate::rollout::Preview { token: crate::plan::token_hash(HOST, "tok1"), until: 1_000, site: two, of_key: false }], ..crate::rollout::Picture::default() });
    assert!(!look(2, &[(2, Stands::OnSite)])[0]);
    assert!(look(1, &[(1, Stands::OnSite), (2, Stands::OnSite)])[0]);
    assert!(!look(1, &[(1, Stands::OnSite), (2, Stands::Preview)])[0]);
}

/// A preview of a deploy key had the number of the version that the owner put live after it: its program never answers for the site.
#[test]
fn a_program_with_the_same_number_and_other_files_is_stopped_and_not_switched_to() {
    let dir = TempDir::new("app");
    let shared = Shared::new(Some(version(&dir, 6)));
    let store = store_of(&dir);
    let fake = fake_runner(&socket_for(proxy_of(&dir).root()));
    let own = shared.get().unwrap().dir().display().to_string();
    let state = |dir: &str| format!(r#"{{"sites":{{"{HOST}":{{"live":5,"versions":[{{"version":6,"state":"ready","dir":"{dir}"}}]}}}}}}"#);
    let mut last = String::new();
    fake.says(200, &state("/somewhere/versions/6-of-the-preview"));
    assert!(sync(&store, &shared, 100, &mut last, &mut |_| {}), "it looks again soon");
    let seen = fake.seen();
    assert!(seen.iter().any(|line| line.contains("stop")) && !seen.iter().any(|line| line.contains("switch")), "{seen:?}");
    fake.says(200, &state(&own));
    sync(&store, &shared, 101, &mut last, &mut |_| {});
    assert!(fake.seen().iter().any(|line| line.contains("switch")), "{:?}", fake.seen());
}

/// A version that ran as a preview worked on a copy of the database. When it goes live it is announced again, so that the runner starts it on
/// the folders of the site, and it is not switched to as it is.
#[test]
fn a_preview_on_a_copy_that_goes_live_is_announced_and_not_switched_to() {
    let dir = TempDir::new("app");
    let shared = Shared::new(Some(version(&dir, 2)));
    let store = store_of(&dir);
    let fake = fake_runner(&socket_for(proxy_of(&dir).root()));
    let state = |own: &str| format!(r#"{{"sites":{{"{HOST}":{{"live":1,"versions":[{{"version":2,"state":"ready","mode":"preview"{own}}}]}}}}}}"#);
    let mut last = String::new();
    fake.says(200, &state(r#","own_folders":true"#));
    assert!(sync(&store, &shared, 100, &mut last, &mut |_| {}), "it looks again soon");
    let seen = fake.seen();
    assert!(seen.last().unwrap().starts_with("POST /v1/version") && seen.last().unwrap().contains(r#""mode":"live""#), "{seen:?}");
    assert!(!seen.iter().any(|line| line.contains("switch")), "{seen:?}");
    // On the folders of the site, without files, or from an earlier runner: the switch, as before.
    for own in [r#","own_folders":false"#, r#","own_folders":null"#, ""] {
        let before = fake.seen().len();
        fake.says(200, &state(own));
        sync(&store, &shared, 101, &mut last, &mut |_| {});
        assert!(fake.seen()[before..].iter().any(|line| line.contains("switch")) && !fake.seen()[before..].iter().any(|line| line.starts_with("POST /v1/version ")), "{own}: {:?}", &fake.seen()[before..]);
    }
}

/// The version that was live until now answers for the site until the new one is ready: it was stopped in the look that announced the new one,
/// and the visitors of a WordPress had an error for as long as the new one took to start.
#[test]
fn the_old_version_is_stopped_when_the_new_one_is_live_and_not_before() {
    let dir = TempDir::new("app");
    let store = store_of(&dir);
    let fake = fake_runner(&socket_for(proxy_of(&dir).root()));
    let shared = Shared::new(Some(version(&dir, 2)));
    let mut last = String::new();
    let mut look = |live: &str, versions: &str| {
        let before = fake.seen().len();
        fake.says(200, &format!(r#"{{"sites":{{"{HOST}":{{"live":{live},"versions":[{versions}]}}}}}}"#));
        sync(&store, &shared, 100, &mut last, &mut |_| {});
        fake.seen().split_off(before + 1)
    };
    let first = r#"{"version":1,"state":"ready","own_folders":false}"#;
    let second = |state: &str| format!(r#"{first},{{"version":2,"state":"{state}","own_folders":false}}"#);
    let announced = look("1", first);
    assert!(announced.len() == 1 && announced[0].starts_with("POST /v1/version "), "{announced:?}");
    assert_eq!(look("1", &second("starting")), Vec::<String>::new());
    assert_eq!(look("1", &second("failed")), Vec::<String>::new(), "a new version that does not start takes the site with it no more");
    // Another version that nobody is shown goes at once, and so does the old one when the new one is live.
    let other = look("1", &format!(r#"{},{{"version":7,"state":"ready"}}"#, second("starting")));
    assert!(other.len() == 1 && other[0].contains("\"version\":7"), "{other:?}");
    let done = look("2", &second("ready"));
    assert!(done.len() == 1 && done[0].starts_with("POST /v1/stop") && done[0].contains("\"version\":1"), "{done:?}");
}

/// The version that was called live and is a preview now is announced again, also when it has the right folders: the runner would let it go live
/// as soon as it is ready.
#[test]
fn a_version_that_is_to_go_live_by_itself_and_is_a_preview_now_is_announced_again() {
    let dir = TempDir::new("app");
    let store = store_of(&dir);
    let fake = fake_runner(&socket_for(proxy_of(&dir).root()));
    let shared = Shared::new(Some(version(&dir, 1)));
    let preview = crate::rollout::Preview { token: crate::plan::token_hash(HOST, "tok1"), until: 1_000, site: Arc::new(version(&dir, 2)), of_key: false };
    shared.set_picture(crate::rollout::Picture { host: HOST.to_string(), previews: vec![preview], ..crate::rollout::Picture::default() });
    let mut last = String::new();
    for (next, asks) in [("2", 1), ("null", 0)] {
        let before = fake.seen().len();
        fake.says(200, &format!(r#"{{"sites":{{"{HOST}":{{"live":1,"wanted_live":{next},"versions":[{{"version":1,"state":"ready"}},{{"version":2,"state":"starting"}}]}}}}}}"#));
        sync(&store, &shared, 100, &mut last, &mut |_| {});
        let seen = fake.seen().split_off(before + 1);
        assert_eq!(seen.len(), asks, "{next}: {seen:?}");
        assert!(seen.iter().all(|line| line.starts_with("POST /v1/version ") && line.contains(r#""mode":"preview""#)), "{seen:?}");
    }
}

#[test]
fn a_site_without_an_app_and_a_proxy_without_a_runner_are_silent() {
    let dir = TempDir::new("app");
    let shared = static_shared(&dir);
    let mut last = String::new();
    assert!(!sync(&store_of(&dir), &shared, 784_111_777, &mut last, &mut |line| panic!("said {line}")));
    assert!(last.is_empty());
}

fn static_shared(dir: &TempDir) -> Shared {
    let keys = keyset();
    let (bytes, _) = container_with(&keys, &crate::fixtures::authored(""), SITE, 1, &crate::fixtures::small_site());
    let folder = store_of(dir).versions_dir().join("1-test");
    crate::fixtures::decode(&open(bytes, &keys), &folder).unwrap();
    Shared::new(Some(Site::load(&folder).unwrap()))
}

#[test]
fn a_site_whose_live_version_has_no_app_stops_the_versions_that_the_runner_still_has() {
    let dir = TempDir::new("app");
    let shared = static_shared(&dir);
    let fake = fake_runner(&socket_for(proxy_of(&dir).root()));
    fake.says(200, &format!(r#"{{"sites":{{"{HOST}":{{"live":1,"versions":[{{"version":1,"state":"ready"}},{{"version":2,"state":"starting"}},{{"version":3,"state":"failed"}}]}}}}}}"#));
    let (mut last, mut said) = (String::new(), Vec::<String>::new());
    assert!(!sync(&store_of(&dir), &shared, 784_111_777, &mut last, &mut |line| said.push(line.to_string())));
    let seen = fake.seen();
    assert_eq!(seen.len(), 3, "{seen:?}");
    assert!(seen[0].starts_with("GET /v1/state?site=site.example.org"), "{seen:?}");
    assert!(seen[1].starts_with("POST /v1/stop") && seen[1].contains("\"version\":1"), "{seen:?}");
    assert!(seen[2].starts_with("POST /v1/stop") && seen[2].contains("\"version\":2"), "{seen:?}");
    assert_eq!(said.len(), 2, "{said:?}");
}

#[test]
fn a_site_that_is_still_loading_leaves_the_versions_of_the_runner_alone() {
    let dir = TempDir::new("app");
    let store = store_of(&dir);
    let fake = fake_runner(&socket_for(store.base_root()));
    fake.says(200, &format!(r#"{{"sites":{{"{HOST}":{{"live":1,"versions":[{{"version":1,"state":"ready"}}]}}}}}}"#));
    let mut last = String::new();
    sync(&store, &Shared::new(None), 784_111_777, &mut last, &mut |line| panic!("said {line}"));
    assert!(fake.seen().is_empty(), "a proxy that has just started has no live version yet, and the runner keeps its own: {:?}", fake.seen());
}

#[test]
fn a_version_that_is_starting_asks_for_a_look_within_a_second() {
    let dir = TempDir::new("app");
    let site = version(&dir, 1);
    let fake = fake_runner(&socket_for(proxy_of(&dir).root()));
    fake.says(200, &format!(r#"{{"sites":{{"{HOST}":{{"live":0,"versions":[{{"version":1,"state":"starting"}}]}}}}}}"#));
    let shared = Shared::new(Some(site));
    let mut last = String::new();
    assert!(sync(&store_of(&dir), &shared, 784_111_777, &mut last, &mut |line| panic!("said {line}")));
    assert_eq!(fake.seen().len(), 1, "a version that is starting is only looked at: {:?}", fake.seen());
}

/// A renderer for the proxy of a test, as `azproxy serve` starts it.
fn renderer(dir: &TempDir, sites: &Arc<Sites>, clock: &Clock) -> crate::kept::run::Renderer {
    let around = Arc::new(Here::new(&proxy_of(dir), &Config { port: 80, ..Config::default() }));
    crate::kept::run::Renderer::new(Arc::clone(sites), around, Arc::clone(clock))
}

/// While the database is away: kept pages with a line on top, for the signed-in too; a page that is not kept is made by the app from kept answers; and
/// everything else is a 503 that the app never hears of, the installation of a WordPress above all.
#[test]
fn without_its_database_a_site_shows_its_kept_pages_and_refuses_the_rest() {
    let dir = TempDir::new("app-outage");
    let text = format!("{}\n[app_cache]\nttl = \"60s\"\nbypass = [\"/page/admin/*\"]\n", wasix_text());
    let site = version_of(&dir, 1, &text);
    let fake = fake_runner(&dir.path().join("r/azrun.sock"));
    let shared = Arc::new(Shared::new(Some(site)));
    let sites = Arc::new(Sites::with_runner(crate::fixtures::runner_link(dir.path().join("r/azrun.sock"))));
    sites.add(HOST, Arc::clone(&shared));
    let clock: Clock = Arc::new(|| 1_000);
    let server = Server::bind("127.0.0.1", 0, sites, Limits::default(), clock).unwrap();
    let (addr, stop) = (server.addr(), server.stop_handle());
    let handle = thread::spawn(move || server.run());
    let ask = |method: &str, path: &str, more: &str| talk(addr, &format!("{method} {path} HTTP/1.1\r\nHost: {HOST}\r\n{more}Connection: close\r\n\r\n"));
    assert!(ask("GET", "/page/html/1", "").contains("<p>page 1</p>"));
    assert!(shared.kept.set_down(true).is_some() && shared.kept.set_down(true).is_none());
    for more in ["", "Cookie: wordpress_logged_in_x=1\r\n"] {
        let page = ask("GET", "/page/html/1", more);
        assert!(page.starts_with("HTTP/1.1 200") && page.contains("cannot reach its database") && page.contains("<p>page 1</p>") && page.contains("no-store"), "{page}");
    }
    assert!(ask("GET", "/page/html/2", "").contains("<p>page 2</p>"), "the app makes it of the answers that are kept");
    let before = fake.seen().len();
    for (method, path, more) in [("GET", "/page/admin/x", ""), ("POST", "/page/html/1", "Content-Length: 3\r\n")] {
        let page = ask(method, path, more);
        assert!(page.starts_with("HTTP/1.1 503") && page.contains("Retry-After: 30") && page.contains("no-store"), "{method} {path}: {page}");
        assert_eq!(page.contains("was not saved"), method == "POST", "{page}");
    }
    // What was typed into a form of the site stands on the page, to be sent again.
    let form = talk(addr, &format!("POST /page/html/1 HTTP/1.1\r\nHost: {HOST}\r\nOrigin: http://{HOST}\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 17\r\nConnection: close\r\n\r\ncomment=two+words"));
    assert!(form.starts_with("HTTP/1.1 503") && form.contains("two words</textarea>") && form.contains("action=\"/page/html/1\""), "{form}");
    assert_eq!(fake.seen().len(), before, "{:?}", fake.seen());
    assert!(ask("GET", "/static/a.css", "").ends_with("body{}"), "a file needs no database");
    assert!(shared.kept.set_down(false).is_some());
    assert!(ask("POST", "/page/html/1", "Content-Length: 0\r\n").contains("page 3"));
    stop.stop();
    handle.join().unwrap();
}

/// A page that holds the app up until its time is over does that once, however many wait for it: asked again for each of them, it would keep the site
/// away for as long each time.
#[test]
fn a_page_that_ran_over_its_time_is_not_asked_for_again() {
    let dir = TempDir::new("app-over");
    let site = version_of(&dir, 1, &format!("{}\n[app_cache]\nttl = \"60s\"\n", wasix_text()));
    let socket = socket_for(proxy_of(&dir).root());
    let fake = fake_runner(&socket);
    let sites = Arc::new(Sites::with_runner(crate::fixtures::runner_link(socket)));
    sites.add(HOST, Arc::new(Shared::new(Some(site))));
    let server = Server::bind("127.0.0.1", 0, sites, Limits::default(), Arc::new(|| 1_000)).unwrap();
    let (addr, stop) = (server.addr(), server.stop_handle());
    let handle = thread::spawn(move || server.run());
    let ask = || talk(addr, &format!("GET /over HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n"));
    thread::scope(|scope| {
        let all: Vec<_> = (0..4).map(|_| scope.spawn(ask)).collect();
        for one in all {
            let answer = one.join().unwrap();
            assert!(answer.starts_with("HTTP/1.1 504") && answer.contains("Retry-After: 30"), "{answer}");
        }
    });
    // On a slow machine one of the four may come when the first ones have their answer.
    assert!(matches!(fake.seen().len(), 1 | 2), "{:?}", fake.seen());
    let before = fake.seen().len();
    assert!(ask().starts_with("HTTP/1.1 504"));
    assert_eq!(fake.seen().len(), before + 1, "once for one visitor: {:?}", fake.seen());
    stop.stop();
    handle.join().unwrap();
}

#[test]
fn only_a_request_that_the_app_had_for_its_whole_time_is_over_time() {
    let dir = TempDir::new("app-over-time");
    let site = version(&dir, 1);
    let most = Duration::from_secs(site.meta.as_ref().unwrap().run.as_ref().unwrap().limits.request_seconds);
    let relayed = |status: u16, refused: bool, whole: bool| bridge::Relayed { status, bytes: 0, refused, content: bridge::Content::Made, body_read: true, version: None, whole };
    let soon = Duration::from_secs(1);
    assert!(is_over_time(&relayed(504, true, true), soon, &site), "the word of the runner");
    assert!(is_over_time(&relayed(200, false, false), most, &site), "it began to answer and never ended");
    for (relayed, took) in [(relayed(503, true, true), most), (relayed(502, true, true), most), (relayed(504, false, true), soon), (relayed(200, false, false), soon), (relayed(200, false, true), most)] {
        assert!(!is_over_time(&relayed, took, &site), "{relayed:?}");
    }
}

/// A page of the app is kept for the visitors who are not logged in: it is asked for once by the server itself, given with its `Age`, and
/// made again in the background when its time is up. A login, a cookie of the page and a path of `bypass` go to the app.
#[test]
fn a_page_of_the_app_is_kept_and_made_again_when_its_time_is_up() {
    let dir = TempDir::new("app");
    let text = format!("{}\n[app_cache]\nttl = \"60s\"\nstale_while_revalidate = \"10m\"\nignore_query = [\"utm_*\"]\nbypass = [\"/page/admin/*\"]\nallow_cookies = [\"azp-bucket\"]\n", wasix_text());
    let site = version_of(&dir, 1, &text);
    assert!(site.meta.as_ref().unwrap().app_cache.is_some());
    let socket = socket_for(proxy_of(&dir).root());
    let fake = fake_runner(&socket);
    let root = site.root;
    let shared = Arc::new(Shared::new(Some(site)));
    let sites = Arc::new(Sites::with_runner(crate::fixtures::runner_link(socket)));
    sites.add(HOST, Arc::clone(&shared));
    let time = Arc::new(std::sync::atomic::AtomicU64::new(1_800_000_000));
    let clock_time = Arc::clone(&time);
    let clock: Clock = Arc::new(move || clock_time.load(std::sync::atomic::Ordering::SeqCst));
    let mut renderer = renderer(&dir, &sites, &clock);
    let server = Server::bind("127.0.0.1", 0, sites, Limits::default(), clock).unwrap();
    let (addr, stop) = (server.addr(), server.stop_handle());
    let handle = thread::spawn(move || server.run());
    let get = |target: &str, extra: &str| talk(addr, &format!("GET {target} HTTP/1.1\r\nHost: {HOST}\r\n{extra}Connection: close\r\n\r\n"));
    // A page of the site links to it, and so it is a page of its own.
    shared.kept.learn_links(&root, &[(crate::kept::pick::By::Link, "/page/a?x=1".to_string())]);

    let first = get("/page/a?x=1", "User-Agent: me\r\nX-Original-URL: /other\r\n");
    assert!(first.starts_with("HTTP/1.1 200") && first.ends_with("page 1") && first.contains("\r\nAge: 0\r\n") && first.contains("\r\nETag: \""), "{first}");
    let again = get("/page/a?x=1&utm_source=mail", "Cookie: azp-bucket=12\r\n");
    assert!(again.ends_with("page 1"), "an ignored query key and an allowed cookie are the same page: {again}");
    assert_eq!(fake.seen(), ["GET /page/a?x=1 cookie=-"]);
    let head = talk(addr, &format!("HEAD /page/a?x=1 HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n"));
    assert!(head.starts_with("HTTP/1.1 200") && head.contains("Content-Length: 6\r\n") && head.ends_with("\r\n\r\n"), "{head}");
    let tag = first.split("\r\n").find_map(|line| line.strip_prefix("ETag: ")).unwrap();
    assert!(get("/page/a?x=1", &format!("If-None-Match: {tag}\r\n")).starts_with("HTTP/1.1 304"));
    assert!(get("/page/a?x=1", "Cookie: wordpress_logged_in_1=me\r\n").ends_with("page 2"), "a login cookie reaches the app");
    assert!(get("/page/a?x=1", "Authorization: Basic eDp5\r\n").ends_with("page 3"));
    assert!(get("/page/admin/x", "").ends_with("page 4") && get("/page/admin/x", "").ends_with("page 5"), "a path of bypass is never kept");
    assert!(get("/page/a?x=2", "").ends_with("page 6"), "another query is another page");
    assert!(get("/who", "").ends_with("for=192.0.2.1 version=1"), "a stranger's page is not made for this computer, and by no other version");
    assert!(get("/who", "Cookie: login=1\r\n").ends_with("for=0.0.0.0 version=-"), "his own request has his address, which nobody named here");
    let large = |target: &str| get(target, "").split("\r\n\r\n").nth(1).unwrap().len();
    assert_eq!((large("/large"), large("/large-open")), (900 * 1024, 900 * 1024), "what is too large to keep is passed on whole");
    assert_eq!(shared.kept.size().0, 3);
    let asked = fake.seen().iter().filter(|line| line.contains("/large")).count();
    assert_eq!((large("/large"), fake.seen().iter().filter(|line| line.contains("/large")).count()), (900 * 1024, asked + 1), "and from now on by the visitor's own request");
    fake.seen.lock().unwrap().retain(|line| !line.contains("/large"));
    assert!(get("/", "").contains("Set-Cookie: app=1"));
    assert_eq!(fake.seen().len(), 8, "asked for everybody, and once more for the visitor whose cookie it is: {:?}", fake.seen());
    assert!(get("/", "").contains("Set-Cookie: app=1"));
    assert_eq!(fake.seen().len(), 9, "from now on each visitor asks for himself");
    assert_eq!(shared.kept.size().0, 3);

    let posted = talk(addr, &format!("POST /wp-comments-post.php HTTP/1.1\r\nHost: {HOST}\r\nContent-Length: 1\r\nConnection: close\r\n\r\nx"));
    assert!(posted.starts_with("HTTP/1.1 200") && posted.contains("Set-Cookie: azp-fresh=1; Max-Age=60; Path=/; HttpOnly; SameSite=Lax\r\n"), "{posted}");
    assert!(get("/page/a?x=1", "Cookie: azp-fresh=1\r\n").ends_with("page 11"), "who changed something sees it at once");
    assert!(fake.seen().last().unwrap().ends_with("cookie=-"), "the cookie is between the visitor and the proxy");
    assert!(get("/page/a?x=1", "").ends_with("page 1"), "the others get the page as it was until the new one is made");

    // While a new version starts the one before answers for the site: its page is not kept as one of the new version.
    fake.from.store(9, std::sync::atomic::Ordering::SeqCst);
    shared.traffic.sample(100, 0);
    let before = fake.seen().len();
    let (one, two) = (get("/page/a?x=5", ""), get("/page/a?x=5", ""));
    assert!(one.starts_with("HTTP/1.1 200") && two.starts_with("HTTP/1.1 200") && one != two, "{one} {two}");
    assert_eq!((shared.kept.size().0, fake.seen().len()), (3, before + 4), "the server asked for a page of its version, got none, and each visitor asked himself: {:?}", fake.seen());
    shared.traffic.sample(200, 0);
    let counted = |number: u64| shared.traffic.window(number, 100, 200).requests;
    // The request before may be counted a moment after its answer went out: on a slow machine that is after the first sample.
    assert!(counted(9) == 2 && counted(1) <= 1, "and it is counted for the version that answered: {} {}", counted(9), counted(1));
    fake.from.store(1, std::sync::atomic::Ordering::SeqCst);
    let now = format!("page {}", before + 5);
    assert!(get("/page/a?x=5", "").ends_with(&now) && get("/page/a?x=5", "").ends_with(&now), "{:?}", fake.seen());
    assert_eq!(shared.kept.size().0, 4);

    time.fetch_add(61, std::sync::atomic::Ordering::SeqCst);
    let stale = get("/page/a?x=1", "");
    assert!(stale.ends_with("page 1") && stale.contains("\r\nAge: 61\r\n"), "{stale}");
    assert_eq!(fake.seen().len(), before + 5, "no visitor waits for the app");
    let mut fresh = String::new();
    for _ in 0..100 {
        renderer.look();
        thread::sleep(Duration::from_millis(20));
        fresh = get("/page/a?x=1", "");
        if !fresh.ends_with("page 1") {
            break;
        }
    }
    let number: usize = fresh.rsplit("page ").next().unwrap().parse().unwrap();
    assert!((before + 6..=before + 8).contains(&number) && fresh.contains("\r\nAge: 0\r\n"), "{fresh} seen={:?}", fake.seen());

    stop.stop();
    handle.join().unwrap();
}

/// `[app_cache] warm`: when the app of the live version is ready, the proxy makes each page of the list once, so the first visitor after the
/// deploy gets it from memory and the app is not asked again. A path that is no page of the app is named in the one line of the log.
#[test]
fn a_warm_path_is_kept_before_the_first_visitor_asks_for_it() {
    let dir = TempDir::new("app");
    let text = format!("{}\n[app_cache]\nttl = \"60s\"\nignore_query = [\"utm_*\"]\nwarm = [\"/page/home\", \"/static/a.css\", \"/xmlrpc.php\", \"/page/two?b=2&utm_source=x&a=1\"]\n", wasix_text());
    let site = version_of(&dir, 1, &text);
    let socket = socket_for(proxy_of(&dir).root());
    let fake = fake_runner(&socket);
    fake.says(200, &format!(r#"{{"sites":{{"{HOST}":{{"live":1,"versions":[{{"version":1,"state":"ready"}}]}}}}}}"#));
    let shared = Arc::new(Shared::new(Some(site)));
    let store = store_of(&dir);
    let now = 1_800_000_000;
    let mut last = String::new();
    let mut said: Vec<String> = Vec::new();
    let sites = Arc::new(Sites::with_runner(crate::fixtures::runner_link(socket)));
    sites.add(HOST, Arc::clone(&shared));
    let clock: Clock = Arc::new(move || now + 5);
    let mut renderer = renderer(&dir, &sites, &clock);
    renderer.look();
    assert!(fake.seen().is_empty(), "nobody knows yet whether the app runs: {:?}", fake.seen());
    let pages = |fake: &Fake| fake.seen().into_iter().filter(|line| line.starts_with("GET /page")).collect::<Vec<_>>();
    for _ in 0..200 {
        sync(&store, &shared, now, &mut last, &mut |line| said.push(line.to_string()));
        renderer.look();
        if said.iter().any(|line| line.starts_with("pages:")) {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(pages(&fake), ["GET /page/home cookie=-", "GET /page/two?a=1&b=2 cookie=-"], "one request for each page of the app, without cookies");
    let notes: Vec<&String> = said.iter().filter(|line| line.starts_with("pages:")).collect();
    assert!(notes.len() == 1 && notes[0].starts_with("pages: version 1: 2 of 4 made in ") && notes[0].ends_with(" s; /static/a.css is no page of the app; /xmlrpc.php is no page of the app"), "{notes:?}");
    sync(&store, &shared, now, &mut last, &mut |line| said.push(line.to_string()));
    renderer.look();
    thread::sleep(Duration::from_millis(100));
    assert_eq!(pages(&fake).len(), 2, "once for each version");

    let server = Server::bind("127.0.0.1", 0, sites, Limits::default(), clock).unwrap();
    let (addr, stop) = (server.addr(), server.stop_handle());
    let handle = thread::spawn(move || server.run());
    for (target, wanted) in [("/page/home", "page "), ("/page/two?a=1&b=2", "page "), ("/page/two?b=2&a=1", "page ")] {
        let answer = talk(addr, &format!("GET {target} HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n"));
        assert!(answer.starts_with("HTTP/1.1 200") && answer.contains("\r\nAge: ") && answer.contains(&format!("\r\n\r\n{wanted}")), "{answer}");
    }
    assert_eq!(pages(&fake).len(), 2, "{:?}", fake.seen());
    stop.stop();
    handle.join().unwrap();
}

/// A new version is started beside the live one, its pages are made, and then it goes live: no visitor waits for the app of a version that
/// has just come.
#[test]
fn a_new_version_goes_live_with_its_pages() {
    let dir = TempDir::new("app");
    let text = format!("{}\n[app_cache]\nttl = \"60s\"\nwarm = [\"/page/home\"]\n", wasix_text());
    let (one, two) = (Arc::new(version_of(&dir, 1, &text)), Arc::new(version_of(&dir, 2, &text)));
    let socket = socket_for(proxy_of(&dir).root());
    let fake = fake_runner(&socket);
    let states = |live: u64, second: &str| format!(r#"{{"sites":{{"{HOST}":{{"live":{live},"versions":[{{"version":1,"state":"ready"}},{{"version":2,"state":"{second}"}}]}}}}}}"#);
    let shared = Arc::new(Shared::new(None));
    shared.set_arc(Arc::clone(&one));
    let sites = Arc::new(Sites::with_runner(crate::fixtures::runner_link(socket)));
    sites.add(HOST, Arc::clone(&shared));
    let store = store_of(&dir);
    let clock: Clock = Arc::new(|| 1_800_000_000);
    let mut renderer = renderer(&dir, &sites, &clock);
    assert!(has_runner(&store));
    assert!(!shared.kept.may_go_live(&two, shared.get().as_ref(), has_runner(&store), false));
    let mut last = String::new();
    let mut look = |json: &str| {
        fake.says(200, json);
        let _ = sync(&store, &shared, 1_800_000_000, &mut last, &mut |_| {});
        renderer.look();
    };
    look(&format!(r#"{{"sites":{{"{HOST}":{{"live":1,"versions":[{{"version":1,"state":"ready"}}]}}}}}}"#));
    assert!(fake.seen().iter().any(|line| line.contains("/v1/version") && line.contains("candidate")), "{:?}", fake.seen());
    look(&states(1, "starting"));
    assert!(!shared.kept.may_go_live(&two, shared.get().as_ref(), true, false));
    for _ in 0..200 {
        look(&states(1, "ready"));
        if shared.kept.may_go_live(&two, shared.get().as_ref(), true, false) {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert!(shared.kept.next().is_none(), "the pages of version 2 are made");
    shared.set_arc(Arc::clone(&two));
    let view = shared.kept.view();
    assert!(view.root == two.root && view.pages.get("/page/home").is_some());
    look(&states(1, "ready"));
    assert!(fake.seen().iter().any(|line| line.contains("/v1/switch") && line.contains("\"version\":2")), "{:?}", fake.seen());
}

/// `[routes] preview_only`: the installer of an app answers a browser that holds an active preview link, and gives 403 to everybody else,
/// to a link whose grant has ended too.
#[test]
fn a_preview_only_path_reaches_the_app_with_an_active_preview_link_only() {
    let dir = TempDir::new("app");
    let text = wasix_text().replace("deny = [\"/xmlrpc.php\"]", "deny = [\"/xmlrpc.php\"]\npreview_only = [\"/wp-admin/install.php\"]");
    let site = Arc::new(version_of(&dir, 1, &text));
    assert!(site.preview_only("/wp-admin/install.php") && !site.preview_only("/wp-admin/"));
    let socket = socket_for(proxy_of(&dir).root());
    let fake = fake_runner(&socket);
    let shared = Arc::new(Shared::new(None));
    shared.set_arc(Arc::clone(&site));
    let until = 1_800_000_100;
    shared.set_picture(crate::rollout::Picture { host: HOST.to_string(), previews: vec![crate::rollout::Preview { token: crate::plan::token_hash(HOST, "tok1"), until, site: Arc::clone(&site), of_key: false }], ..crate::rollout::Picture::default() });
    let sites = Arc::new(Sites::with_runner(crate::fixtures::runner_link(socket)));
    sites.add(HOST, Arc::clone(&shared));
    let time = Arc::new(std::sync::atomic::AtomicU64::new(1_800_000_000));
    let clock_time = Arc::clone(&time);
    let clock: Clock = Arc::new(move || clock_time.load(std::sync::atomic::Ordering::SeqCst));
    let server = Server::bind("127.0.0.1", 0, sites, Limits::default(), clock).unwrap();
    let (addr, stop) = (server.addr(), server.stop_handle());
    let handle = thread::spawn(move || server.run());
    let get = |extra: &str| talk(addr, &format!("GET /wp-admin/install.php HTTP/1.1\r\nHost: {HOST}\r\n{extra}Connection: close\r\n\r\n"));

    let stranger = get("");
    assert!(stranger.starts_with("HTTP/1.1 403"), "{stranger}");
    assert!(get("Cookie: azp-preview=tok2\r\n").starts_with("HTTP/1.1 404"), "a token of no grant gets the page that says so");
    assert!(fake.seen().is_empty(), "{:?}", fake.seen());
    for path in ["/wp-admin//install.php", "/./wp-admin/install.php", "/%2e/xmlrpc.php", "/xmlrpc.php/x", "/wp-admin%2f%2finstall.php", "//xmlrpc.php/x"] {
        let answer = talk(addr, &format!("GET {path} HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n"));
        assert!(answer.starts_with("HTTP/1.1 403"), "{path}: {answer}");
        let answer = talk(addr, &format!("POST {path} HTTP/1.1\r\nHost: {HOST}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"));
        assert!(answer.starts_with("HTTP/1.1 405"), "{path}: {answer}");
    }
    assert!(fake.seen().is_empty(), "another spelling is the same path: {:?}", fake.seen());
    let owner = get("Cookie: azp-preview=tok1\r\n");
    assert!(owner.starts_with("HTTP/1.1 200") && owner.ends_with("app says hi"), "{owner}");
    assert_eq!(fake.seen().len(), 1);
    assert!(fake.seen()[0].starts_with("GET /wp-admin/install.php "), "{:?}", fake.seen());
    time.store(until, std::sync::atomic::Ordering::SeqCst);
    assert!(get("Cookie: azp-preview=tok1\r\n").starts_with("HTTP/1.1 404"), "a grant that has ended opens nothing");
    assert_eq!(fake.seen().len(), 1);

    stop.stop();
    handle.join().unwrap();
}

/// The site `host` of the proxy of `dir` with a file of `keys` that names `hosts`, taken as a push is taken.
fn pushed(dir: &TempDir, keys: &crate::fixtures::Keyset, host: &str, hosts: &str, number: u64) -> Result<crate::push::Accepted, azdrive_cli::tools::exit::Failure> {
    let site = proxy_of(dir).ensure_site(host).unwrap();
    let text = wasix_text().replace(&format!("[\"{HOST}\"]"), hosts);
    let (bytes, _) = container_with(keys, &text, SITE, number, &[("index.php", b"<?php echo 1;")]);
    let file = dir.path().join(format!("{host}-{number}.sdt"));
    fs::write(&file, bytes).unwrap();
    crate::push::accept(&site, &Limits::default(), 1_800_000_100, &file, crate::push::Put::AsSet)
}

fn shared_of(dir: &TempDir, host: &str) -> (Store, Shared) {
    let store = proxy_of(dir).site(host).unwrap();
    let live = Site::load(&store.current().unwrap().unwrap()).unwrap();
    (store, Shared::new(Some(live)))
}

#[test]
fn a_publisher_cannot_name_the_site_of_another_one_and_never_gets_its_secrets() {
    let dir = TempDir::new("app-foreign");
    fs::create_dir_all(dir.path().join("r")).unwrap();
    let fake = fake_runner(&dir.path().join("r/azrun.sock"));
    let (alice, bob) = (keyset(), keyset());
    // Bob is first: Alice's site is not here yet, so the name is taken, and it is worth nothing to him.
    pushed(&dir, &bob, "b.example", "[\"a.example\", \"b.example\"]", 1).unwrap();
    pushed(&dir, &alice, "a.example", "[\"a.example\"]", 1).unwrap();
    fs::create_dir_all(dir.path().join("r/secrets/a.example")).unwrap();
    fs::write(dir.path().join("r/secrets/a.example/WP_SECRET"), "secret-of-alice").unwrap();
    let (store, shared) = shared_of(&dir, "b.example");
    sync(&store, &shared, 100, &mut String::new(), &mut |_| {});
    assert_eq!(shared.app_name().as_deref(), Some("b.example"));
    let calls = fake.seen().join("\n");
    assert!(calls.contains("\"site\":\"b.example\"") && !calls.contains("a.example\",\"version") && !calls.contains("secret-of-alice"), "{calls}");
    // Now that a.example is Alice's, a file of Bob's that names it is refused, and so is one that does not name his own site.
    for hosts in ["[\"a.example\", \"b.example\"]", "[\"a.example\"]", "[\"c.example\"]"] {
        let refused = pushed(&dir, &bob, "b.example", hosts, 2).unwrap_err();
        assert!(refused.message.contains("sdt-foreign-host"), "{hosts}: {}", refused.message);
    }
    // The owner moves both hosts to Bob by an approval of his build: then, and only for that host too, the file is taken.
    let both = "[\"a.example\", \"b.example\"]";
    pushed(&dir, &bob, "b.example", both, 3).unwrap_err();
    let bytes = fs::read(dir.path().join("b.example-3.sdt")).unwrap();
    let root = crate::fixtures::open(bytes, &bob).root();
    let build = crate::records::ApprovedBuild { publisher: bob.owner.publisher(), root, later: false };
    let proxy = proxy_of(&dir);
    crate::approval::set(&proxy, "b.example", Some(&build), &azlin_sdt::Limits::default()).unwrap();
    assert!(pushed(&dir, &bob, "b.example", both, 3).is_err(), "an approval for his own host does not give him the other one");
    crate::approval::set(&proxy, "a.example", Some(&build), &azlin_sdt::Limits::default()).unwrap();
    pushed(&dir, &bob, "b.example", both, 3).unwrap();
}

#[test]
fn two_hosts_of_one_publisher_share_the_app_of_the_first() {
    let dir = TempDir::new("app-www");
    fs::create_dir_all(dir.path().join("r")).unwrap();
    let fake = fake_runner(&dir.path().join("r/azrun.sock"));
    let keys = keyset();
    for host in ["a.example", "www.a.example"] {
        pushed(&dir, &keys, host, "[\"a.example\", \"www.a.example\"]", 1).unwrap();
    }
    let (store, shared) = shared_of(&dir, "www.a.example");
    sync(&store, &shared, 100, &mut String::new(), &mut |_| {});
    assert_eq!(shared.app_name().as_deref(), Some("a.example"));
    assert!(!fake.seen().iter().any(|line| line.contains("/v1/version")), "one app, started by the site of the first host: {:?}", fake.seen());
    let (store, shared) = shared_of(&dir, "a.example");
    sync(&store, &shared, 100, &mut String::new(), &mut |_| {});
    assert!(fake.seen().iter().any(|line| line.contains("/v1/version") && line.contains("\"site\":\"a.example\"")), "{:?}", fake.seen());
}

/// Two sites with one app have numbers of their own: a customer of `www.a.example` gets into no preview of `a.example`, and who tries a preview of
/// the one not into the live app of the other.
#[test]
fn a_visitor_of_a_second_host_gets_into_no_preview_of_the_first() {
    let dir = TempDir::new("app-www-share");
    let keys = keyset();
    let files = [(7, "seven"), (8, "eight"), (8, "other")].map(|(number, page)| container_with(&keys, &wasix_text(), SITE, number, &[("index.php", page.as_bytes())]).0);
    // One file, taken by each of the two sites.
    let taken = |host: &str, file: usize| {
        let folder = dir.path().join(format!("{host}-{file}"));
        if !folder.exists() {
            crate::fixtures::decode(&open(files[file].clone(), &keys), &folder).unwrap();
        }
        Arc::new(Site::load(&folder).unwrap())
    };
    let (seven, eight, other) = (taken("a", 0), taken("a", 1), taken("a", 2));
    let sites = Sites::with_runner(crate::fixtures::runner_link(socket_for(dir.path())));
    let [first, second] = ["a.example", "www.a.example"].map(|host| {
        let shared = Arc::new(Shared::new(None));
        sites.add(host, Arc::clone(&shared));
        shared
    });
    let preview = |site: &Arc<Site>| crate::rollout::Preview { token: crate::plan::token_hash("a.example", "tok1"), until: 1_000, site: Arc::clone(site), of_key: false };
    let show = |shared: &Shared, split: Option<crate::rollout::Split>, previews: Vec<crate::rollout::Preview>| shared.set_picture(crate::rollout::Picture { host: "a.example".to_string(), split, previews, ..crate::rollout::Picture::default() });
    let ask = |site: &Arc<Site>, stands: Stands| asks(&second, site, stands, 100);
    let both = || [Stands::OnSite, Stands::Preview].map(|stands| ask(&taken("www", 1), stands));
    second.set_arc(taken("www", 0));
    assert_eq!(both(), [Asks::Version(8); 2], "it runs its own app");
    second.set_app_name(Some("a.example".to_string()));
    first.set_arc(Arc::clone(&seven));
    assert_eq!(ask(&second.get().unwrap(), Stands::OnSite), Asks::Live);
    assert_eq!(both(), [Asks::Live, Asks::Nobody], "the app has no version 8");
    // The same file, which somebody tries there, and then another file with this number.
    show(&first, None, vec![preview(&eight)]);
    assert_eq!(both(), [Asks::Live, Asks::Version(8)]);
    show(&first, None, vec![preview(&other)]);
    assert_eq!(both(), [Asks::Live, Asks::Nobody]);
    // A share there too, and then all visitors.
    show(&first, Some(crate::rollout::Split { new: Arc::clone(&eight), old: seven, percent: 10 }), Vec::new());
    assert_eq!(both(), [Asks::Version(8), Asks::Nobody]);
    first.set_arc(eight);
    show(&first, None, Vec::new());
    assert_eq!(both(), [Asks::Live, Asks::Nobody]);
}

/// A server on loopback for `shared` as the site `HOST`, with the fake runner of the proxy of `dir`; `ask` sends the text and gives the answer.
fn with_server(dir: &TempDir, shared: Shared, ask: impl FnOnce(&dyn Fn(&str) -> String, &Fake)) {
    let socket = socket_for(proxy_of(dir).root());
    let fake = fake_runner(&socket);
    let sites = Arc::new(Sites::with_runner(crate::fixtures::runner_link(socket)));
    sites.add(HOST, Arc::new(shared));
    let clock: Clock = Arc::new(|| 1_800_000_000);
    let server = Server::bind("127.0.0.1", 0, sites, Limits::default(), clock).unwrap();
    let (addr, stop) = (server.addr(), server.stop_handle());
    let handle = thread::spawn(move || server.run());
    ask(&|text| talk(addr, text), &fake);
    stop.stop();
    handle.join().unwrap();
}

/// Many apps open their debug page, or an admin's page without a password, to `127.0.0.1`: they take whoever comes from there for the person at the
/// computer. A web server in front of azproxy on the same machine, which `proxy-from` does not name, makes every stranger come from there.
#[test]
fn a_visitor_whose_address_nobody_named_is_not_shown_to_the_app_as_this_computer() {
    let dir = TempDir::new("app");
    let site = version(&dir, 1);
    let socket = socket_for(proxy_of(&dir).root());
    let fake = fake_runner(&socket);
    let sites = Arc::new(Sites::with_runner(crate::fixtures::runner_link(socket)));
    sites.add(HOST, Arc::new(Shared::new(Some(site))));
    let clock: Clock = Arc::new(|| 1_800_000_000);
    // `behind`: whether `proxy-from` names the server in front.
    let seen = |behind: bool, start: &[u8]| {
        let mut server = Server::bind("127.0.0.1", 0, Arc::clone(&sites), Limits::default(), Arc::clone(&clock)).unwrap();
        if behind {
            server = server.with_trusted(crate::proxy_protocol::Trusted::parse("127.0.0.1").unwrap());
        }
        let (addr, stop) = (server.addr(), server.stop_handle());
        let handle = thread::spawn(move || server.run());
        let answer = talk(addr, [start, format!("GET /who HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n").as_bytes()].concat());
        stop.stop();
        handle.join().unwrap();
        answer
    };
    let named = |caller: [u8; 4]| [&crate::proxy_protocol::SIGNATURE[..], &[0x21, 0x11, 0, 12], &caller, &[127, 0, 0, 1, 0x9c, 0x40, 0, 80]].concat();
    assert!(seen(false, b"").contains("for=0.0.0.0 "), "the front says nothing of its visitor");
    assert!(seen(true, &named([127, 0, 0, 1])).contains("for=0.0.0.0 "), "the front names itself");
    assert!(seen(true, &named([6, 6, 6, 6])).contains("for=6.6.6.6 "), "the front names the visitor");
    drop(fake);
}

/// A person's page at an address that looks like a file of everybody: the app answers `/account/x.css` with the account.
#[test]
fn a_page_of_one_person_at_the_address_of_a_file_is_given_to_nobody_else() {
    let dir = TempDir::new("app");
    let text = format!("{}\n[app_cache]\nttl = \"60s\"\n", wasix_text());
    with_server(&dir, Shared::new(Some(version_of(&dir, 1, &text))), |ask, fake| {
        for path in ["/page/account/x.css", "/page/account/x.css?v=1", "/page/account/%2E%2E/x.js", "/page/account;x.css"] {
            let get = |cookie: &str| ask(&format!("GET {path} HTTP/1.1\r\nHost: {HOST}\r\n{cookie}Connection: close\r\n\r\n"));
            let anna = get("Cookie: login=anna\r\n");
            let of_anna = anna.split("\r\n\r\n").nth(1).unwrap().to_string();
            assert!(of_anna.starts_with("page ") && fake.seen().last().unwrap().ends_with("cookie=login=anna"), "{path}: {anna}");
            // Stranger, another person, and a stranger again, who may get the page that is kept by now.
            for cookie in ["", "Cookie: login=bob\r\n", ""] {
                let other = get(cookie);
                assert!(other.starts_with("HTTP/1.1 200") && !other.ends_with(&of_anna), "{path} {cookie:?}: {other}");
            }
        }
        assert!(fake.seen().iter().filter(|line| line.ends_with("cookie=-")).count() >= 1);
    });
}

/// The app writes the host of a request into the links of its mails. On the plain listener a lone site answers every host, and its app only its own names.
#[test]
fn an_app_never_hears_a_foreign_host_on_the_plain_listener() {
    let dir = TempDir::new("app");
    with_server(&dir, Shared::new(Some(version(&dir, 1))), |ask, fake| {
        for host in ["evil.example", "evil.example:80", "EVIL.example", "site.example.org.evil.example", "evil.example."] {
            for method in ["GET", "POST"] {
                let answer = ask(&format!("{method} /reset HTTP/1.1\r\nHost: {host}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"));
                assert!(!answer.contains("app says hi"), "{host}: {answer}");
            }
        }
        // Addresses of somebody else, in every way a browser reads one, and names with something behind them.
        for host in [
            "6.6.6.6", "6.6.6.6:80", "[2600:6666::6]", "[2600:6666::6]:80", "[::ffff:6.6.6.6]", "[::ffff:6.6.6.6]:80", "[::]", "0.0.0.0", "101058054", "0x6060606", "0x06.6.6.6", "6.394758", "6.6.6.6.", "[", "[::1", "[::1]x",
            "localhost:@evil.example", "localhost:80@evil.example", "site.example.org:@evil.example", "site.example.org:80/evil", "127.0.0.1:x", "[::1]:@evil.example",
        ] {
            let answer = ask(&format!("GET /reset HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"));
            assert!(!answer.contains("app says hi"), "{host}: {answer}");
        }
        let two = ask(&format!("GET /reset HTTP/1.1\r\nHost: {HOST}\r\nHost: evil.example\r\nConnection: close\r\n\r\n"));
        assert!(!two.contains("app says hi"), "{two}");
        assert_eq!(fake.seen(), Vec::<String>::new());
        for host in [HOST, "127.0.0.1:8080", "localhost:8080", "studio.local", "[::1]:8080", "192.168.1.5", "[fe80::1]", "[::ffff:10.0.0.1]:80"] {
            assert!(ask(&format!("GET /reset HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n")).contains("app says hi"), "{host}");
        }
    });
}

/// The same rule for names that are near: `192.168.1.5` in the mail of somebody on the internet leads to a machine in his network.
#[test]
fn an_app_hears_a_name_near_here_only_from_a_visitor_who_is_near() {
    let dir = TempDir::new("app-near");
    // Writing the version also makes the folder of the proxy, in which the socket lies.
    let site = version(&dir, 1);
    let socket = socket_for(proxy_of(&dir).root());
    let fake = fake_runner(&socket);
    let sites = Arc::new(Sites::with_runner(crate::fixtures::runner_link(socket)));
    sites.add(HOST, Arc::new(Shared::new(Some(site))));
    let clock: Clock = Arc::new(|| 1_800_000_000);
    let server = Server::bind("127.0.0.1", 0, sites, Limits::default(), clock).unwrap().with_trusted(crate::proxy_protocol::Trusted::parse("127.0.0.1").unwrap());
    let (addr, stop) = (server.addr(), server.stop_handle());
    let handle = thread::spawn(move || server.run());
    let ask_with = |caller: [u8; 4], host: &str, more: &str| {
        let mut out = crate::proxy_protocol::SIGNATURE.to_vec();
        out.extend_from_slice(&[0x21, 0x11, 0, 12]);
        out.extend_from_slice(&caller);
        out.extend_from_slice(&[127, 0, 0, 1, 0x9c, 0x40, 0, 80]);
        out.extend_from_slice(format!("GET /reset HTTP/1.1\r\nHost: {host}\r\n{more}Connection: close\r\n\r\n").as_bytes());
        talk(addr, out)
    };
    let ask = |caller: [u8; 4], host: &str| ask_with(caller, host, "");
    let near = ["192.168.1.5", "localhost", "box.lan", "127.0.0.1", "[::1]:80"];
    for host in near {
        let answer = ask([6, 6, 6, 6], host);
        assert!(answer.starts_with("HTTP/1.1 ") && !answer.contains("app says hi"), "{host}: {answer}");
    }
    // A tunnel in the network that nobody named: it is near, and its visitor is not.
    for more in ["X-Forwarded-For: 6.6.6.6\r\n", "Forwarded: for=6.6.6.6\r\n", "Via: 1.1 tunnel\r\n"] {
        let answer = ask_with([192, 168, 1, 9], "localhost", more);
        assert!(answer.starts_with("HTTP/1.1 ") && !answer.contains("app says hi"), "{more}: {answer}");
    }
    assert_eq!(fake.seen(), Vec::<String>::new());
    for host in near {
        assert!(ask([192, 168, 1, 9], host).contains("app says hi"), "{host}");
    }
    assert!(ask([6, 6, 6, 6], HOST).contains("app says hi"), "by its name it is reached from everywhere");
    stop.stop();
    handle.join().unwrap();
}

/// What names an address for the app beside the `Host`: the first line, `Host` with something behind it, and the headers that only a server in front may send.
#[test]
fn no_other_part_of_a_request_names_a_foreign_host_to_the_app_over_http_and_over_tls() {
    use rustls::{pki_types::ServerName, ClientConnection, StreamOwned};

    use crate::{
        pki,
        server::Mode,
        tls::{self, Certificates, Policy},
    };

    const FRONT: &str = "X-Forwarded-Host: evil.example\r\nForwarded: host=evil.example;proto=gopher\r\nX-Host: evil.example\r\nX-Original-Host: evil.example\r\nX-Forwarded-Server: evil.example\r\n\
        X-Forwarded-Proto: gopher\r\nX-Forwarded-Port: 666\r\nX-Forwarded-Prefix: /evil\r\nX_Forwarded_Host: evil.example\r\n";
    let check = |ask: &dyn Fn(&str) -> String, fake: &Fake, proto: &str| {
        for target in ["http://evil.example/reset", "https://evil.example/reset", "evil.example/reset", "evil.example:80"] {
            let answer = ask(&format!("GET {target} HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n"));
            assert!(answer.starts_with("HTTP/1.1 400"), "{proto} {target}: {answer}");
        }
        for host in [format!("{HOST}:@evil.example"), format!("{HOST}:443@evil.example"), format!("{HOST}:80/evil"), format!("{HOST}#@evil.example")] {
            let answer = ask(&format!("GET /reset HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"));
            assert!(answer.starts_with("HTTP/1.1 4") && !answer.contains("app says hi"), "{proto} {host}: {answer}");
        }
        assert_eq!(fake.seen(), Vec::<String>::new(), "{proto}");
        assert!(ask(&format!("GET //evil.example/reset HTTP/1.1\r\nHost: {HOST}\r\n{FRONT}Connection: close\r\n\r\n")).contains("app says hi"), "{proto}");
        let seen = fake.seen();
        assert_eq!(seen.len(), 1, "{proto}: {seen:?}");
        assert!(seen[0].starts_with("GET /evil.example/reset ") && seen[0].contains(&format!(" proto={proto} for=0.0.0.0 host={HOST} ")), "{seen:?}");
    };
    let plain = TempDir::new("app-names");
    with_server(&plain, Shared::new(Some(version(&plain, 1))), |ask, fake| check(ask, fake, "http"));

    let dir = TempDir::new("app-names-tls");
    // Writing the version also makes the folder of the proxy, in which the socket lies.
    let site = version(&dir, 1);
    let socket = socket_for(proxy_of(&dir).root());
    let fake = fake_runner(&socket);
    let sites = Arc::new(Sites::with_runner(crate::fixtures::runner_link(socket)));
    sites.add(HOST, Arc::new(Shared::new(Some(site))));
    let made = pki::make(&[HOST], pki::LONG, 1);
    let certificates = Arc::new(Certificates::new());
    certificates.set(HOST, tls::load(&made.chain_pem, &made.key_pem, &Limits::default(), Policy::Hybrid, 1_800_000_000).unwrap());
    let config = tls::server_config(Arc::clone(&certificates), Policy::Hybrid).unwrap();
    let clock: Clock = Arc::new(|| 1_800_000_000);
    let server = Server::bind_mode("127.0.0.1", 0, Mode::Tls { config, certificates }, sites, Limits::default(), clock).unwrap();
    let (addr, stop) = (server.addr(), server.stop_handle());
    let handle = thread::spawn(move || server.run());
    let ask = |text: &str| {
        let client = pki::client_config(&made, rustls_rustcrypto::provider_hybrid(), &[&rustls::version::TLS13]);
        let sock = TcpStream::connect(addr).unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut stream = StreamOwned::new(ClientConnection::new(client, ServerName::try_from(HOST.to_string()).unwrap()).unwrap(), sock);
        stream.write_all(text.as_bytes()).unwrap();
        let mut out = Vec::new();
        let _ = stream.read_to_end(&mut out);
        String::from_utf8_lossy(&out).to_string()
    };
    check(&ask, &fake, "https");
    stop.stop();
    handle.join().unwrap();
}

/// One address begins forty uploads and sends a byte now and then. Before 2026-12-28 each byte bought ten more seconds, without an end, and there was
/// no cap for an address: all threads waited, and nobody reached any app.
#[test]
fn slow_uploads_of_one_address_end_and_leave_the_app_to_everybody_else() {
    let dir = TempDir::new("app-slow");
    // The folder of the proxy, in which the socket lies.
    let site = version(&dir, 1);
    let socket = socket_for(proxy_of(&dir).root());
    let fake = fake_runner(&socket);
    let sites = Arc::new(Sites::with_runner(crate::fixtures::runner_link(socket)));
    sites.add(HOST, Arc::new(Shared::new(Some(site))));
    let clock: Clock = Arc::new(|| 1_800_000_000);
    let limits = Limits { requests: 24, read_seconds: 1, ..Limits::default() };
    // The addresses of the visitors come from a balancer, so that there are two of them on one computer.
    let server = Server::bind("127.0.0.1", 0, sites, limits, clock).unwrap().with_trusted(crate::proxy_protocol::Trusted::parse("127.0.0.1").unwrap());
    let (addr, stop) = (server.addr(), server.stop_handle());
    let handle = thread::spawn(move || server.run());
    let from = |last: u8, text: &str| {
        let mut out = crate::proxy_protocol::SIGNATURE.to_vec();
        out.extend_from_slice(&[0x21, 0x11, 0, 12, 203, 0, 113, last, 127, 0, 0, 1, 3, 232, 0, 80]);
        out.extend_from_slice(text.as_bytes());
        out
    };
    let head = |length: usize| format!("POST /form HTTP/1.1\r\nHost: {HOST}\r\nContent-Length: {length}\r\n\r\n");
    let slow: Vec<_> = (0..40)
        .map(|_| {
            let begin = from(7, &head(1_000_000));
            thread::spawn(move || {
                let mut stream = TcpStream::connect(addr).unwrap();
                stream.write_all(&begin).unwrap();
                stream.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
                let (began, mut out, mut buf) = (std::time::Instant::now(), Vec::new(), [0u8; 4096]);
                while began.elapsed() < Duration::from_secs(8) {
                    match stream.read(&mut buf) {
                        Ok(0) => break,
                        Ok(count) => out.extend_from_slice(&buf[..count]),
                        Err(error) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
                        Err(_) => break,
                    }
                    let _ = stream.write_all(b"x");
                }
                (String::from_utf8_lossy(&out).to_string(), began.elapsed())
            })
        })
        .collect();
    // While they are at it, somebody else is answered, with a form of his own.
    thread::sleep(Duration::from_millis(500));
    for _ in 0..10 {
        let answer = talk(addr, from(8, &format!("{}hello", head(5))));
        assert!(answer.ends_with("app says hi"), "{answer}");
    }
    // His upload is slow too, and longer on its way than any pause may be; it comes to its end.
    let (mut honest, part) = (TcpStream::connect(addr).unwrap(), vec![b'a'; 6 * 1024]);
    honest.write_all(&from(8, &head(part.len() * 6))).unwrap();
    for _ in 0..6 {
        thread::sleep(Duration::from_millis(400));
        honest.write_all(&part).unwrap();
    }
    let mut out = String::new();
    honest.read_to_string(&mut out).unwrap();
    assert!(out.ends_with("app says hi"), "{out}");
    let ends: Vec<(String, Duration)> = slow.into_iter().map(|one| one.join().unwrap()).collect();
    assert!(ends.iter().all(|(answer, took)| *took < Duration::from_secs(5) && (answer.starts_with("HTTP/1.1 408") || answer.starts_with("HTTP/1.1 503"))), "{ends:?}");
    let (late, many): (Vec<_>, Vec<_>) = ends.iter().partition(|(answer, _)| answer.starts_with("HTTP/1.1 408"));
    assert!(!late.is_empty() && many.iter().any(|(answer, _)| answer.contains("bodies-each")), "{ends:?}");
    assert_eq!(fake.seen().len(), 11, "none of the slow ones reached the app whole");
    let told = talk(addr, from(8, &format!("{}hello", head(5).replace("/form", "/pause"))));
    assert!(told.ends_with("\r\n\r\n1"), "the runner waits for a body as long as `read-seconds` here: {told}");
    stop.stop();
    handle.join().unwrap();
}

/// A version of a site with an app whose static folder holds a script and a page of a folder too.
fn with_scripts(dir: &TempDir, number: u64, text: &str) -> Site {
    let keys = keyset();
    let files: [(&str, &[u8]); 6] = [("index.php", b"<?php SOURCE"), ("config/mail.php", b"<?php SOURCE"), ("notes.txt", b"SOURCE"), ("static/a.css", b"body{}"), ("static/tool.php", b"<?php SOURCE"), ("static/b.inc", b"<?php SOURCE")];
    let (bytes, _) = container_with(&keys, text, SITE, number, &files);
    let folder = store_of(dir).versions_dir().join(format!("{number}-test"));
    crate::fixtures::decode(&open(bytes, &keys), &folder).unwrap();
    Site::load(&folder).unwrap()
}

/// 2026-12-21: a request that the reader of the app refuses (a bare CR in a header, no host) was answered from the table of files, which
/// holds the whole app: with the source of its scripts.
#[test]
fn the_source_of_an_app_is_no_answer_whatever_the_head_is() {
    let dir = TempDir::new("app-source");
    let shared = Shared::new(Some(with_scripts(&dir, 1, &wasix_text())));
    with_server(&dir, shared, |ask, fake| {
        let host = format!("Host: {HOST}\r\n");
        for path in ["/index.php", "/config/mail.php", "/notes.txt", "/static/tool.php", "/static/b.inc"] {
            for (line, headers) in [
                (path.to_string(), format!("{host}X-A: a\rb\r\n")),
                (path.to_string(), format!("{host}X-A: a\0b\r\n")),
                (path.to_string(), String::new()),
                (format!("{path}?\u{1}"), host.clone()),
                (path.to_string(), "Host: [2600:6666::6]\r\n".to_string()),
            ] {
                let answer = ask(&format!("GET {line} HTTP/1.1\r\n{headers}Connection: close\r\n\r\n"));
                assert!(!answer.contains("SOURCE") && !answer.starts_with("HTTP/1.1 200"), "{line:?} {headers:?}: {answer}");
            }
        }
        assert!(fake.seen().is_empty(), "{:?}", fake.seen());
        // The files that the proxy gives itself are given as before; a script beside them is for the app.
        assert!(ask(&format!("GET /static/a.css HTTP/1.1\r\n{host}Connection: close\r\n\r\n")).ends_with("body{}"));
        assert!(ask(&format!("GET /static/tool.php HTTP/1.1\r\n{host}Connection: close\r\n\r\n")).ends_with("app says hi"));
        assert!(fake.seen().len() == 1 && fake.seen()[0].starts_with("GET /static/tool.php "), "{:?}", fake.seen());
        // What is passed on has the one slash that was judged: `//a/xmlrpc.php/x` is the host a for a router that takes the address apart.
        assert!(ask(&format!("GET //a/xmlrpc.php/x?y=//z HTTP/1.1\r\n{host}Connection: close\r\n\r\n")).ends_with("app says hi"));
        assert!(fake.seen()[1].starts_with("GET /a/xmlrpc.php/x?y=//z "), "{:?}", fake.seen());
        // Up to the `#`: a router that cuts at the `?` only would judge `/static/a.css` where PHP runs `/up/a.php`.
        assert!(ask(&format!("GET /up/a.php#/../../static/a.css?x=1 HTTP/1.1\r\n{host}Connection: close\r\n\r\n")).ends_with("app says hi"));
        assert!(fake.seen()[2].starts_with("GET /up/a.php "), "{:?}", fake.seen());
    });
}

#[test]
fn the_rules_of_the_version_that_answers_hold_and_not_only_those_of_the_live_one() {
    let dir = TempDir::new("app-share");
    let old = Arc::new(with_scripts(&dir, 1, &wasix_text()));
    let closed = wasix_text().replace("deny = [\"/xmlrpc.php\"]", "deny = [\"/xmlrpc.php\", \"/inc/*\"]\npreview_only = [\"/setup.php\"]");
    let new = Arc::new(with_scripts(&dir, 2, &closed));
    let shared = Shared::new(None);
    shared.set_arc(Arc::clone(&old));
    shared.set_picture(crate::rollout::Picture { host: HOST.to_string(), split: Some(crate::rollout::Split { new, old, percent: 100 }), ..crate::rollout::Picture::default() });
    with_server(&dir, shared, |ask, fake| {
        for path in ["/inc/x.php", "/setup.php"] {
            for (method, status) in [("GET", 403), ("HEAD", 403), ("POST", 405)] {
                let answer = ask(&format!("{method} {path} HTTP/1.1\r\nHost: {HOST}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"));
                assert!(answer.starts_with(&format!("HTTP/1.1 {status}")), "{method} {path}: {answer}");
                assert!(method != "HEAD" || answer.ends_with("\r\n\r\n"), "{answer}");
                // The refusal is one of a share: it is private to the visitor, who gets the cookie of the share with it.
                assert!(method == "POST" || (answer.contains("\r\nSet-Cookie: azp-bucket=") && (answer.contains("private") || answer.contains("no-store"))), "{answer}");
            }
        }
        assert!(fake.seen().is_empty(), "{:?}", fake.seen());
        assert!(ask(&format!("GET /page HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n")).starts_with("HTTP/1.1 200"));
    });
}

#[test]
fn an_answer_is_a_failure_of_the_version_only_when_it_is_its_own() {
    let of = |status, body_read, refused| fault_of(&bridge::Relayed { status, bytes: 0, refused, content: bridge::Content::Made, body_read, whole: true, version: None });
    assert_eq!(of(200, true, false), Fault::None);
    assert_eq!(of(404, true, false), Fault::None);
    assert_eq!(of(500, true, false), Fault::Version, "the app itself");
    assert_eq!(of(503, true, true), Fault::Runner, "it starts, or it has ended");
    assert_eq!(of(503, false, true), Fault::None, "the visitor left in the middle of the body");
    assert_eq!(of(413, false, true), Fault::None);
}

/// A site of plain pages gets its first version with an app: a visitor of the share and the holder of a preview link reach the app (the
/// installer of WordPress is behind such a link), everybody else gets the pages.
#[test]
fn an_app_behind_plain_pages_is_reached_by_its_share_and_by_a_preview_link() {
    let dir = TempDir::new("app-first");
    let keys = keyset();
    let (bytes, _) = container_with(&keys, &crate::fixtures::authored(""), SITE, 1, &[("index.html", b"plain page"), ("setup.php", b"SOURCE")]);
    let folder = store_of(&dir).versions_dir().join("1-test");
    crate::fixtures::decode(&open(bytes, &keys), &folder).unwrap();
    let plain = Arc::new(Site::load(&folder).unwrap());
    let text = wasix_text().replace("deny = [\"/xmlrpc.php\"]", "deny = [\"/xmlrpc.php\"]\npreview_only = [\"/setup.php\"]");
    let app = Arc::new(with_scripts(&dir, 2, &text));
    let request = |path: &str, cookie: &str| format!("GET {path} HTTP/1.1\r\nHost: {HOST}\r\n{cookie}Connection: close\r\n\r\n");

    let shared = Shared::new(None);
    shared.set_arc(Arc::clone(&plain));
    let preview = crate::rollout::Preview { token: crate::plan::token_hash(HOST, "tok1"), until: 1_800_000_100, site: Arc::clone(&app), of_key: false };
    shared.set_picture(crate::rollout::Picture { host: HOST.to_string(), previews: vec![preview], ..crate::rollout::Picture::default() });
    with_server(&dir, shared, |ask, fake| {
        let owner = "Cookie: azp-preview=tok1\r\n";
        for path in ["/", "/setup.php"] {
            let answer = ask(&request(path, owner));
            assert!(answer.starts_with("HTTP/1.1 200") && answer.ends_with("app says hi"), "{path}: {answer}");
        }
        assert_eq!(fake.seen().len(), 2, "{:?}", fake.seen());
        assert!(fake.seen()[1].contains("version=2"), "{:?}", fake.seen());
        // The second step of the installer is a POST, and a browser may send its cookies in two headers.
        let post = ask(&format!("POST /setup.php HTTP/1.1\r\nHost: {HOST}\r\nCookie: theme=dark\r\n{owner}Content-Length: 3\r\nConnection: close\r\n\r\na=b"));
        assert!(post.starts_with("HTTP/1.1 200") && fake.seen()[2].starts_with("POST /setup.php ") && fake.seen()[2].ends_with("body=a=b"), "{post} {:?}", fake.seen());
        assert!(ask(&request("/", "")).ends_with("plain page"));
        assert!(ask(&request("/xmlrpc.php", owner)).starts_with("HTTP/1.1 403"));
        let link = ask(&request("/?azp-preview=tok1", ""));
        assert!(link.starts_with("HTTP/1.1 302") && link.contains("Set-Cookie: azp-preview=tok1"), "{link}");
        assert_eq!(fake.seen().len(), 3, "{:?}", fake.seen());
    });

    let dir = TempDir::new("app-first-share");
    store_of(&dir);
    let shared = Shared::new(None);
    shared.set_arc(Arc::clone(&plain));
    shared.set_picture(crate::rollout::Picture { host: HOST.to_string(), split: Some(crate::rollout::Split { new: app, old: plain, percent: 50 }), ..crate::rollout::Picture::default() });
    with_server(&dir, shared, |ask, _| {
        let mut seen = std::collections::BTreeSet::new();
        for n in 0..60 {
            let answer = ask(&request("/", &format!("User-Agent: visitor {n}\r\n")));
            assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
            seen.insert(answer.rsplit("\r\n").next().unwrap().to_string());
        }
        assert_eq!(seen.into_iter().collect::<Vec<_>>(), ["app says hi", "plain page"]);
    });
}

#[test]
fn a_page_for_an_error_that_is_a_script_is_not_sent() {
    let dir = TempDir::new("app-error-page");
    let text = wasix_text().replace("deny = [\"/xmlrpc.php\"]", "error_403 = \"/config/mail.php\"\nerror_503 = \"/index.php\"\ndeny = [\"/xmlrpc.php\"]");
    let loaded = |number: u64, text: &str| Site::load_with(with_scripts(&dir, number, text).dir(), Some(&Limits::default())).unwrap();
    assert!(error_page(&loaded(2, &text.replace("/index.php", "/notes.txt"))).is_some(), "a page that is no script is there");
    let site = loaded(1, &text);
    assert!(error_page(&site).is_none());
    with_server(&dir, Shared::new(Some(site)), |ask, _| {
        let answer = ask(&format!("GET /xmlrpc.php HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n"));
        assert!(answer.starts_with("HTTP/1.1 403") && !answer.contains("SOURCE"), "{answer}");
    });
}

/// Strict-Transport-Security on the answers of the app: with a certificate of an authority, and not while the site is marked as one whose
/// certificate is its own issuer ([`crate::certs::vouched`]). The answers from memory: `a_static_site_on_a_certificate_that_is_its_own_issuer_...`
/// in the tests of [`crate::server`].
#[test]
fn the_answers_of_an_app_have_hsts_only_with_a_certificate_that_somebody_vouches_for() {
    use rustls::{pki_types::ServerName, ClientConnection, StreamOwned};

    use crate::{
        pki,
        server::Mode,
        tls::{self, Certificates, Policy},
    };

    let dir = TempDir::new("app");
    // Every visitor gets version 2, and what it denies is answered by the server and not on the way to the app.
    let closed = wasix_text().replace("deny = [\"/xmlrpc.php\"]", "deny = [\"/xmlrpc.php\", \"/inc/*\"]");
    let (old, new) = (Arc::new(version(&dir, 1)), Arc::new(with_scripts(&dir, 2, &closed)));
    let mark = store_of(&dir).state_dir().join("self-issued");
    std::fs::write(&mark, "").unwrap();

    let socket = socket_for(proxy_of(&dir).root());
    let _fake = fake_runner(&socket);
    let sites = Arc::new(Sites::with_runner(crate::fixtures::runner_link(socket)));
    let shared = Shared::new(None);
    shared.set_arc(Arc::clone(&old));
    shared.set_picture(crate::rollout::Picture { host: HOST.to_string(), split: Some(crate::rollout::Split { new, old, percent: 100 }), ..crate::rollout::Picture::default() });
    let shared = Arc::new(shared);
    sites.add(HOST, Arc::clone(&shared));
    let pki = pki::make(&[HOST], pki::LONG, 1);
    let certificates = Arc::new(Certificates::new());
    // The table and the mark of the site say the same, as the look at the certificate leaves them.
    let made = crate::clock::now();
    let own = crate::selfsigned::make(HOST, made, &mut azul_crypto::rng::OsRng).unwrap();
    let own = crate::certs::check(&own, &Limits::default(), Policy::Hybrid, made, Some(HOST)).unwrap();
    let leaf = own.key.cert[0].as_ref().to_vec();
    let trusting = pki::Pki { ca_der: leaf.clone(), leaf_der: leaf, chain_pem: Vec::new(), key_pem: Vec::new() };
    certificates.set(HOST, own);
    let config = tls::server_config(Arc::clone(&certificates), Policy::Hybrid).unwrap();
    let clock: Clock = Arc::new(|| 784_111_777);
    let server = Server::bind_mode("127.0.0.1", 0, Mode::Tls { config, certificates: Arc::clone(&certificates) }, sites, Limits::default(), clock).unwrap();
    let (addr, stop) = (server.addr(), server.stop_handle());
    let handle = thread::spawn(move || server.run());
    let ask = |trusted: &pki::Pki, path: &str| {
        let client = pki::client_config(trusted, rustls_rustcrypto::provider_hybrid(), &[&rustls::version::TLS13]);
        let sock = TcpStream::connect(addr).unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut stream = StreamOwned::new(ClientConnection::new(client, ServerName::try_from(HOST.to_string()).unwrap()).unwrap(), sock);
        stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
        let mut text = Vec::new();
        let _ = stream.read_to_end(&mut text);
        String::from_utf8_lossy(&text).to_string()
    };
    let is_right = |path: &str, answer: &str| if path == "/inc/x.php" { answer.starts_with("HTTP/1.1 403") } else { answer.ends_with("app says hi") };
    for path in ["/?p=3", "/inc/x.php"] {
        let marked = ask(&trusting, path);
        assert!(is_right(path, &marked) && !marked.contains("Strict-Transport-Security"), "{path}: {marked}");
    }
    certificates.set(HOST, tls::load(&pki.chain_pem, &pki.key_pem, &Limits::default(), Policy::Hybrid, 1_800_000_000).unwrap());
    std::fs::remove_file(&mark).unwrap();
    for path in ["/?p=3", "/inc/x.php"] {
        let good = ask(&pki, path);
        assert!(is_right(path, &good) && good.contains("Strict-Transport-Security: max-age=15552000"), "{path}: {good}");
    }
    // What the sign-in refuses for the app: the site is closed, because its settings cannot be read.
    let store = store_of(&dir);
    let access = crate::visitor::access::file(&store);
    std::fs::create_dir_all(access.parent().unwrap()).unwrap();
    std::fs::write(&access, "nonsense").unwrap();
    let _ = shared.visitor.look(&store, 784_111_777);
    let good = ask(&pki, "/?p=3");
    assert!(good.starts_with("HTTP/1.1 503") && good.contains("Strict-Transport-Security"), "{good}");
    std::fs::write(&mark, "").unwrap();
    let marked = ask(&pki, "/?p=3");
    assert!(marked.starts_with("HTTP/1.1 503") && !marked.contains("Strict-Transport-Security"), "{marked}");
    stop.stop();
    handle.join().unwrap();
}

/// The password of the database is for the relay alone: an app that asks for it by any name gets the one of its relay, or none.
#[test]
fn an_app_never_gets_the_password_of_the_database() {
    use crate::relay::{backend::BackendKind, store as relay_store};
    let dir = TempDir::new("app");
    let proxy = proxy_of(&dir);
    let site = proxy.ensure_site(HOST).unwrap();
    let cfg = relay_store::RelayConfig { engine: BackendKind::MySql, secret_name: "SHOP_DB".to_string(), ..Default::default() };
    relay_store::save_config(&site.relay_dir(), &cfg).unwrap();
    for name in ["SHOP_DB", "DB_PASSWORD"] {
        relay_store::secret_write(&proxy.root().join("secrets"), HOST, name, b"the real one").unwrap();
    }
    let link = RelayLink { socket: PathBuf::from("/x"), user: "azl".into(), password: "for the relay".into(), database: "wp".into(), port: None, client: None };
    let names = ["SHOP_DB".to_string(), "DB_PASSWORD".to_string()];
    let given = secrets_of(&proxy, HOST, &names, Some(&link), Lacking::Make).unwrap();
    assert!(given.iter().all(|(_, value)| value == "for the relay"), "{given:?}");
    // The file of a person: whatever `load_config` takes for the name is the name.
    let path = site.relay_dir().join("config.toml");
    let text = fs::read_to_string(&path).unwrap();
    for line in ["secret_name = \"SHOP_DB\" # the password of the shop", "secret_name = 'SHOP_DB'", "secret_name='SHOP_DB'#x", "secret_name = \"SHOP_DB\"\nengine = \"what\"", "secret_name = \"SHOP_DB\" # a\n[broken", "secret_name = SHOP_DB"] {
        fs::write(&path, text.replace("secret_name = \"SHOP_DB\"", line)).unwrap();
        assert_eq!(secrets_of(&proxy, HOST, &names[..1], Some(&link), Lacking::Make).unwrap()[0].1, "for the relay", "{line}");
        assert!(secrets_of(&proxy, HOST, &names[..1], None, Lacking::Make).is_err(), "{line}");
    }
    // A name that cannot be read: nothing that may be it is handed out, and what the proxy made itself is.
    fs::write(&path, text.replace("secret_name = \"SHOP_DB\"", "secret_name = \"SHOP DB\"")).unwrap();
    let error = secrets_of(&proxy, HOST, &names[..1], Some(&link), Lacking::Make).unwrap_err().words(HOST);
    assert!(error.contains("damaged") && !error.contains("the real one"), "{error}");
    assert_eq!(secrets_of(&proxy, HOST, &["WP_SECRET".to_string()], Some(&link), Lacking::Make).unwrap()[0].1.len(), 32);
    assert_eq!(secrets_of(&proxy, HOST, &["WP_SECRET".to_string()], Some(&link), Lacking::Make).unwrap()[0].1.len(), 32, "and a second time");
    fs::write(&path, &text).unwrap();
    let error = secrets_of(&proxy, HOST, &names[..1], None, Lacking::Make).unwrap_err().words(HOST);
    assert!(error.contains("SHOP_DB") && !error.contains("the real one"), "{error}");
    assert_eq!(secrets_of(&proxy, HOST, &names[1..], None, Lacking::Make).unwrap()[0].1, "the real one", "a name that no relay reads is the app's own");
}

/// Started before its database can be used, WordPress would run on a new and empty file of SQLite.
#[test]
fn an_app_waits_while_its_database_cannot_be_used() {
    use crate::relay::{service::SiteRelay, store as relay_store};
    let dir = TempDir::new("app");
    let site = version(&dir, 1);
    let store = store_of(&dir);
    relay_store::save_config(&store.relay_dir(), &relay_store::RelayConfig::default()).unwrap();
    let fake = fake_runner(&socket_for(store.base_root()));
    let shared = Shared::new(Some(site));
    let mut last = String::new();
    let mut look = |shared: &Shared| {
        fake.says(200, r#"{"sites":{},"relay_links":true}"#);
        sync(&store, shared, 1_000, &mut last, &mut |_| {});
        (fake.seen().iter().filter(|line| line.starts_with("POST /v1/version")).count(), ServiceState::load(&store.app_state_file()).map_or_else(String::new, |state| state.note))
    };
    let (started, note) = look(&shared);
    assert!(started == 0 && note.contains("waits for the database"), "before the relay is made: {note}");
    shared.set_relay(Some(Arc::new(SiteRelay::nobody())));
    let (started, note) = look(&shared);
    assert!(started == 0 && note.contains("waits for the database"), "with one that cannot be used: {note}");
    // The app runs on its database, and the proxy cannot say the way for a while: nothing is stopped, nothing is started.
    fake.says(200, &format!(r#"{{"sites":{{"{HOST}":{{"live":1,"versions":[{{"version":1,"state":"ready","relay":"0123456789abcdef"}}]}}}},"relay_links":true}}"#));
    let before = fake.seen().len();
    sync(&store, &shared, 1_001, &mut String::new(), &mut |_| {});
    assert!(!fake.seen()[before..].iter().any(|line| line.starts_with("POST")), "{:?}", fake.seen());
}

/// Lifecycle review of f1aafbdd26, row 13: a version that failed with a wrong database waited five minutes after the right one was there.
#[test]
fn a_version_that_failed_starts_at_once_with_another_database() {
    use crate::relay::service::SiteRelay;
    let dir = TempDir::new("app");
    let site = version(&dir, 1);
    let store = store_of(&dir);
    let fake = fake_runner(&socket_for(store.base_root()));
    let shared = Shared::new(Some(site));
    let link = RelayLink { socket: PathBuf::from("/x"), user: "azl".into(), password: "p".into(), database: "wp".into(), port: None, client: None };
    let failed = |relay: &str| format!(r#"{{"sites":{{"{HOST}":{{"live":0,"versions":[{{"version":1,"state":"failed","seconds":5,"reason":"ended 5 times","relay":"{relay}"}}]}}}},"relay_links":true}}"#);
    shared.set_relay(Some(Arc::new(SiteRelay::with_app(link.clone()))));
    for (relay, starts) in [(link.id(), false), ("0123456789abcdef".to_string(), true)] {
        fake.says(200, &failed(&relay));
        let before = fake.seen().len();
        sync(&store, &shared, 1_000, &mut String::new(), &mut |_| {});
        assert_eq!(fake.seen()[before..].iter().any(|line| line.starts_with("POST /v1/version")), starts, "{relay}: {:?}", fake.seen());
    }
}

#[test]
fn a_state_that_cannot_be_written_is_said_once_and_again_after_it_worked() {
    let dir = TempDir::new("app-full");
    let socket = dir.path().join("r").join("azrun.sock");
    fs::create_dir_all(dir.path().join("r")).unwrap();
    let fake = fake_runner(&socket);
    let (store, shared) = (store_of(&dir), Shared::new(Some(version(&dir, 1))));
    fake.says(200, &format!(r#"{{"sites":{{"{HOST}":{{"live":1,"versions":[{{"version":1,"state":"ready"}}]}}}}}}"#));
    let (mut last, mut said) = (String::new(), Vec::new());
    // A folder in the place of the file: it cannot be written, as on a disk that is full.
    fs::create_dir_all(store.app_state_file().join("x")).unwrap();
    for now in 0..5 {
        sync(&store, &shared, now, &mut last, &mut |line| said.push(line.to_string()));
    }
    let count = |said: &[String]| said.iter().filter(|line| line.contains("could not be written")).count();
    assert_eq!(count(&said), 1, "{said:?}");
    fs::remove_dir_all(store.app_state_file()).unwrap();
    sync(&store, &shared, 6, &mut last, &mut |line| said.push(line.to_string()));
    assert!(last.is_empty(), "{last}");
    fs::remove_file(store.app_state_file()).unwrap();
    fs::create_dir_all(store.app_state_file().join("x")).unwrap();
    sync(&store, &shared, 7, &mut last, &mut |line| said.push(line.to_string()));
    assert_eq!(count(&said), 2, "{said:?}");
}

#[test]
fn a_path_that_the_version_that_runs_keeps_from_visitors_is_denied_whoever_asks() {
    let dir = TempDir::new("app-denied");
    let shared = Shared::new(Some(version(&dir, 1)));
    let asked = |target: &str| raw::read_request(&mut Cursor::new(format!("GET {target} HTTP/1.1\r\nHost: {HOST}\r\n\r\n")), 4096).unwrap();
    let reach = |which: pass::Which, target: &str| reach(&shared, which, &asked(target), false, 100);
    let (live, one, nine) = (pass::Which::Live, pass::Which::OnSite(1), pass::Which::OnSite(9));
    assert_eq!([reach(live, "/xmlrpc.php"), reach(one, "/xmlrpc.php?a=1"), reach(one, "/%78mlrpc.php")], [Reach::Denied; 3]);
    assert_eq!([reach(live, "/index.php"), reach(one, "/any/page")], [Reach::Open; 2]);
    assert_eq!([reach(nine, "/index.php"), reach(nine, "/xmlrpc.php")], [Reach::NoVersion; 2], "a version that nobody is shown");
}

/// Another server has the version for others than this one: its app would work on other files, and a mail would go where it does not belong.
#[test]
fn a_preview_answers_no_visitor_of_the_site_of_another_server_and_the_site_no_preview() {
    let dir = TempDir::new("app-which");
    let shared = Shared::new(Some(version(&dir, 1)));
    let (two, three) = (Arc::new(version(&dir, 2)), Arc::new(version(&dir, 3)));
    let request = raw::read_request(&mut Cursor::new(format!("POST /order HTTP/1.1\r\nHost: {HOST}\r\nContent-Length: 0\r\n\r\n")), 4096).unwrap();
    let preview = |site: &Arc<Site>, until: u64| crate::rollout::Preview { token: crate::plan::token_hash(HOST, "tok1"), until, site: Arc::clone(site), of_key: false };
    shared.set_picture(crate::rollout::Picture { host: HOST.to_string(), previews: vec![preview(&two, 1_000), preview(&three, 50), preview(&shared.get().unwrap(), 1_000)], ..crate::rollout::Picture::default() });
    let reach = |which: pass::Which| reach(&shared, which, &request, false, 100);
    assert_eq!([pass::Which::Live, pass::Which::OnSite(1), pass::Which::Preview(2)].map(reach), [Reach::Open; 3]);
    assert_eq!([pass::Which::OnSite(2), pass::Which::Preview(1), pass::Which::Preview(3), pass::Which::OnSite(3)].map(reach), [Reach::NoVersion; 4], "the link of 3 has ended");
    // The version gets a share: it is one of the site for everybody.
    shared.set_picture(crate::rollout::Picture { host: HOST.to_string(), split: Some(crate::rollout::Split { new: Arc::clone(&two), old: shared.get().unwrap(), percent: 10 }), previews: vec![preview(&two, 1_000)], ..crate::rollout::Picture::default() });
    assert_eq!([pass::Which::OnSite(2), pass::Which::Preview(2)].map(reach), [Reach::Open, Reach::NoVersion]);
}

#[test]
fn each_start_of_a_runner_has_a_mark_of_its_own() {
    let dir = TempDir::new("runner-mark");
    let socket = socket_for(dir.path());
    std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
    assert_eq!(runner_mark(dir.path()), None);
    let first = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let mark = runner_mark(dir.path());
    assert!(mark.is_some() && runner_mark(dir.path()) == mark);
    std::thread::sleep(Duration::from_millis(20));
    std::fs::remove_file(&socket).unwrap();
    let _second = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    assert!(runner_mark(dir.path()).is_some() && runner_mark(dir.path()) != mark);
    drop(first);
}

/// A request of a visitor, as the limits see it.
fn plain(method: &str, path: &str) -> String {
    let length = if method == "POST" { "Content-Length: 0\r\n" } else { "" };
    format!("{method} {path} HTTP/1.1\r\nHost: {HOST}\r\nAccept-Language: de-DE\r\n{length}Connection: close\r\n\r\n")
}

/// The login of the WordPress template: until 2026-12-23 nothing read the limit, and a password could be tried without an end.
#[test]
fn the_sixth_login_in_a_minute_is_a_429_and_the_app_never_hears_of_it() {
    let dir = TempDir::new("app-limit");
    let text = format!("{}\n[[limit]]\nmatch = \"/wp-login.php\"\nmethod = \"POST\"\nper_address = \"5/min\"\n", wasix_text());
    with_server(&dir, Shared::new(Some(version_of(&dir, 1, &text))), |ask, fake| {
        for number in 1..=5 {
            assert!(ask(&plain("POST", "/wp-login.php")).ends_with("app says hi"), "try {number}");
        }
        let asked = fake.seen().len();
        for path in ["/wp-login.php", "/wp-login.php?x=1", "//wp-login.php", "/%77p-login.php", "/wp-login.php/x", "/a/../wp-login.php"] {
            let answer = ask(&plain("POST", path));
            assert!(answer.starts_with("HTTP/1.1 429") && answer.contains("no-store") && answer.contains("Zu viele Anfragen"), "{path}: {answer}");
            // The minute began with the server, a moment ago.
            let wait: u64 = answer.split("\r\nRetry-After: ").nth(1).unwrap().split("\r\n").next().unwrap().parse().unwrap();
            assert!((30..=72).contains(&wait), "{wait}");
        }
        assert_eq!(fake.seen().len(), asked, "{:?}", fake.seen());
        assert!(ask(&plain("GET", "/wp-login.php")).starts_with("HTTP/1.1 200"), "the page with the form is no try");
        assert!(ask(&plain("POST", "/wp-comments-post.php")).ends_with("app says hi"));
    });
}

/// A page from memory costs the app nothing: it is not counted, and one who is over the limit still gets it.
#[test]
fn a_limit_of_the_app_leaves_the_kept_pages_alone() {
    let dir = TempDir::new("app-limit-kept");
    let text = format!("{}\n[app_cache]\nttl = \"60s\"\n\n[[limit]]\nmatch = \"/*\"\nscope = \"app\"\nper_address = \"2/min\"\n", wasix_text());
    with_server(&dir, Shared::new(Some(version_of(&dir, 1, &text))), |ask, fake| {
        for _ in 0..6 {
            assert!(ask(&plain("GET", "/page/a")).ends_with("page 1"), "made once, and that is one request");
        }
        assert!(ask(&plain("GET", "/page/b")).ends_with("page 2"));
        for (method, path) in [("GET", "/page/c"), ("POST", "/page/a"), ("GET", "/other")] {
            let answer = ask(&plain(method, path));
            assert!(answer.starts_with("HTTP/1.1 429") && answer.contains("\r\nRetry-After: "), "{method} {path}: {answer}");
        }
        assert!(ask(&plain("GET", "/page/a")).ends_with("page 1") && ask(&plain("GET", "/static/a.css")).ends_with("body{}"));
        assert_eq!(fake.seen().len(), 2, "{:?}", fake.seen());
    });
}

/// A limit without a scope counts what comes from memory too: such a path does not take the fast way.
#[test]
fn a_limit_at_the_door_counts_files_and_kept_pages() {
    let dir = TempDir::new("app-limit-door");
    let text = format!(
        "{}\n[app_cache]\nttl = \"60s\"\n\n[[limit]]\nmatch = \"/static/*\"\nper_address = \"3/min\"\n\n[[limit]]\nmatch = \"/page/*\"\nper_address = \"4/min\"\n",
        wasix_text()
    );
    with_server(&dir, Shared::new(Some(version_of(&dir, 1, &text))), |ask, _| {
        for (path, most) in [("/static/a.css", 3), ("/page/a", 4)] {
            let states: Vec<bool> = (0..most + 2).map(|_| ask(&plain("GET", path)).starts_with("HTTP/1.1 200")).collect();
            assert_eq!(states, (0..most + 2).map(|number| number < most).collect::<Vec<_>>(), "{path}");
            assert!(ask(&plain("HEAD", path)).starts_with("HTTP/1.1 429"), "{path}");
        }
        assert!(ask(&plain("GET", "/other")).starts_with("HTTP/1.1 200"));
    });
}

/// Without its database the app makes a page of the answers that are kept: that is a request to the app like any other.
#[test]
fn a_limit_of_the_app_holds_while_its_database_is_away() {
    let dir = TempDir::new("app-limit-outage");
    let text = format!("{}\n[app_cache]\nttl = \"60s\"\n\n[[limit]]\nmatch = \"/*\"\nscope = \"app\"\nper_address = \"1/min\"\n", wasix_text());
    let shared = Shared::new(Some(version_of(&dir, 1, &text)));
    assert!(shared.kept.set_down(true).is_some());
    with_server(&dir, shared, |ask, fake| {
        assert!(ask(&plain("GET", "/page/html/1")).contains("<p>page 1</p>"));
        assert!(ask(&plain("GET", "/page/html/2")).starts_with("HTTP/1.1 503"));
        assert!(ask(&plain("GET", "/page/html/1")).contains("<p>page 1</p>"), "what is there costs the app nothing");
        assert_eq!(fake.seen().len(), 1, "{:?}", fake.seen());
    });
}

/// The runner gives a picture that somebody uploaded without asking the app: a gallery has more of them than an app has requests in a minute.
/// Where there is no such file the app answers, and it may say 200 there: that is a request like any other.
#[test]
fn a_file_of_a_folder_is_no_request_to_the_app() {
    let dir = TempDir::new("app-limit-folder");
    let folder = "[[routes.static]]\nprefix = \"/uploads/\"\nfrom = \"mount:uploads\"\n\n[run]\n";
    let text = format!(
        "{}\n[[run.mount]]\nguest = \"/data/uploads\"\npersist = \"uploads\"\nquota_mb = 64\n\n[[limit]]\nmatch = \"/*\"\nscope = \"app\"\nper_address = \"2/min\"\n",
        wasix_text().replacen("[run]\n", folder, 1)
    );
    with_server(&dir, Shared::new(Some(version_of(&dir, 1, &text))), |ask, _| {
        for number in 0..6 {
            let answer = ask(&plain("GET", &format!("/uploads/there-{number}.png")));
            assert!(answer.starts_with("HTTP/1.1 200") && !answer.contains("X-Azrun"), "{number}: {answer}");
        }
        for path in ["/uploads/?rest_route=/wp/v2/posts&search=1", "/uploads/2.png"] {
            assert!(ask(&plain("GET", path)).ends_with("app says hi"), "{path}");
        }
        for path in ["/uploads/?rest_route=/wp/v2/posts&search=3", "/uploads/4.png", "/other"] {
            assert!(ask(&plain("GET", path)).starts_with("HTTP/1.1 429"), "{path}");
        }
    });
}
