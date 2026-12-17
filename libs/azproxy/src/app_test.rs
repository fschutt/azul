use std::{
    io::{BufReader, Read, Write},
    net::{SocketAddr, TcpStream},
    os::unix::{fs::PermissionsExt, net::UnixListener},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

use azul_storage::testing::TempDir;

use super::*;
use crate::{
    fixtures::{container_with, keyset, open, HOST, PROGRAM, SITE},
    limits::Limits,
    server::{Clock, Server},
};

fn wasix_text() -> String {
    format!(
        "format = 2\nmin_azproxy = \"{PROGRAM}\"\n\n[site]\nname = \"App\"\nhosts = [\"{HOST}\"]\nkind = \"wasix\"\n\n[routes]\ndeny = [\"/xmlrpc.php\"]\n\n[[routes.static]]\nprefix = \"/static/\"\nfrom = \"tree\"\n\n\
         [run]\nruntime = {{ tool = \"php\", version = \"8.3.2102\", sha256 = \"sha256-{}\" }}\ncommand = [\"php\", \"-S\", \"127.0.0.1:${{PORT}}\"]\nsecrets = [\"WP_SECRET\"]\n\n[run.env]\nWP_SECRET = \"${{secret:WP_SECRET}}\"\n\n[[run.mount]]\nguest = \"/app\"\nfrom = \"tree\"\n",
        "f2".repeat(32)
    )
}

/// A proxy state folder with one decoded version of a site that has an app: `root/versions/1-test`.
fn version(dir: &TempDir, number: u64) -> Site {
    let keys = keyset();
    let files: [(&str, &[u8]); 3] = [("index.php", b"<?php echo 1;"), ("static/a.css", b"body{}"), ("wp-config.php", b"<?php")];
    let (bytes, _) = container_with(&keys, &wasix_text(), SITE, number, &files);
    let folder = dir.path().join("r").join("versions").join(format!("{number}-test"));
    crate::fixtures::decode(&open(bytes, &keys), &folder).unwrap();
    Site::load(&folder).unwrap()
}

/// What the fake runner was asked, one line for each call, and what it answers to a call of the state.
struct Fake {
    seen: Arc<Mutex<Vec<String>>>,
    state: Arc<Mutex<(u16, String)>>,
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
    let fake = Fake { seen: Arc::new(Mutex::new(Vec::new())), state: Arc::new(Mutex::new((404, r#"{"error":"none is announced"}"#.to_string()))) };
    let listener = UnixListener::bind(socket).unwrap();
    let (seen, state) = (Arc::clone(&fake.seen), Arc::clone(&fake.state));
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let Ok(request) = raw::read_request(&mut reader, 65536) else { continue };
            let length = request.header("Content-Length").and_then(|value| value.parse::<usize>().ok()).unwrap_or(0);
            let mut body = vec![0u8; length];
            reader.read_exact(&mut body).unwrap();
            let body = String::from_utf8_lossy(&body).to_string();
            let header = |name: &str| request.header(name).unwrap_or("-").to_string();
            if request.header("X-Azrun-Site").is_some() {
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
        }
    });
    fake
}

fn talk(addr: SocketAddr, raw_request: &str) -> String {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    stream.write_all(raw_request.as_bytes()).unwrap();
    let mut out = Vec::new();
    let _ = stream.read_to_end(&mut out);
    String::from_utf8_lossy(&out).to_string()
}

#[test]
fn the_socket_of_the_runner_follows_the_names_of_the_instance() {
    assert_eq!(socket_for(Path::new("/var/lib/azproxy")), PathBuf::from("/run/azrun/azrun.sock"));
    assert_eq!(socket_for(Path::new("/var/lib/azproxy-blog")), PathBuf::from("/run/azrun-blog/azrun.sock"));
    assert_eq!(socket_for(Path::new("/var/lib/azproxy-Bad_Name")), PathBuf::from("/var/lib/azproxy-Bad_Name/azrun.sock"));
    assert_eq!(socket_for(Path::new("/srv/azproxy-blog")), PathBuf::from("/srv/azproxy-blog/azrun.sock"));
    assert_eq!(socket_for(Path::new("/home/me/trial")), PathBuf::from("/home/me/trial/azrun.sock"));
}

#[test]
fn a_proxy_without_a_runner_says_what_to_install_and_one_with_a_socket_is_silent() {
    let dir = TempDir::new("app");
    let sentence = missing_runner(dir.path()).unwrap();
    assert!(sentence.contains("azproxy install --runner") && sentence.contains("sdt-kind-wasix") && sentence.contains("azrun.sock"), "{sentence}");
    fs::write(dir.path().join("azrun.sock"), b"").unwrap();
    assert_eq!(missing_runner(dir.path()), None);
}

#[test]
fn a_secret_that_has_no_file_is_made_once_and_kept_for_the_owner_alone() {
    let dir = TempDir::new("app");
    let names = vec!["WP_SECRET".to_string(), "OTHER".to_string()];
    let first = secrets_of(dir.path(), "blog.example.org", &names).unwrap();
    assert_eq!(first.len(), 2);
    assert!(first.iter().all(|(_, value)| value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())), "{first:?}");
    assert_ne!(first[0].1, first[1].1);
    assert_eq!(secrets_of(dir.path(), "blog.example.org", &names).unwrap(), first, "the next look reads the same values");
    let folder = dir.path().join("secrets").join("blog.example.org");
    assert_eq!(fs::metadata(&folder).unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(fs::metadata(folder.join("WP_SECRET")).unwrap().permissions().mode() & 0o777, 0o600);
    fs::write(folder.join("OTHER"), "set-by-the-owner\n").unwrap();
    assert_eq!(secrets_of(dir.path(), "blog.example.org", &names).unwrap()[1].1, "set-by-the-owner");
}

#[test]
fn the_group_of_the_runner_enters_the_state_folder_and_versions_and_cannot_list_them() {
    let dir = TempDir::new("app");
    let root = dir.path().join("r");
    fs::create_dir_all(root.join("versions")).unwrap();
    let group = fs::metadata(&root).unwrap().gid();
    open_the_way(&root, group).unwrap();
    for folder in [root.clone(), root.join("versions")] {
        assert_eq!(fs::metadata(&folder).unwrap().permissions().mode() & 0o777, 0o710, "{}", folder.display());
    }
    open_the_way(&root, group).unwrap();
    assert!(open_the_way(&dir.path().join("none"), group).unwrap_err().contains("none"));
}

#[test]
fn a_request_for_the_app_goes_to_the_runner_and_a_file_of_the_tree_is_answered_by_the_proxy() {
    let dir = TempDir::new("app");
    let site = version(&dir, 1);
    let fake = fake_runner(&socket_for(&dir.path().join("r")));
    let shared = Arc::new(Shared::new(Some(site)));
    let sites = Arc::new(Sites::new());
    sites.add(HOST, shared);
    // With a second site a host that names none is no site (the proxy gives a lone site to any host).
    sites.add("static.example.org", Arc::new(Shared::new(None)));
    let clock: Clock = Arc::new(|| 784_111_777);
    let server = Server::bind("127.0.0.1", 0, sites, Limits::default(), clock).unwrap();
    let (addr, stop) = (server.addr(), server.stop_handle());
    let handle = thread::spawn(move || server.run());

    let file = talk(addr, &format!("GET /static/a.css HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n"));
    assert!(file.starts_with("HTTP/1.1 200") && file.ends_with("body{}"), "{file}");
    assert!(fake.seen().is_empty(), "the proxy answered the file itself");

    let page = talk(addr, &format!("GET /?p=3 HTTP/1.1\r\nHost: {HOST}\r\nCookie: azp-bucket=zz; theme=dark\r\nConnection: close\r\n\r\n"));
    assert!(page.starts_with("HTTP/1.1 200") && page.ends_with("app says hi") && page.contains("Set-Cookie: app=1"), "{page} seen={:?}", fake.seen());
    let seen = fake.seen();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert!(seen[0].starts_with(&format!("GET /?p=3 site={HOST} version=- proto=http for=127.0.0.1 host={HOST}")), "{}", seen[0]);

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
    let root = dir.path().join("r");
    let fake = fake_runner(&socket_for(&root));
    let shared = Shared::new(Some(site));
    let store = Store::new(&root);
    let mut last = String::new();
    let mut said: Vec<String> = Vec::new();

    sync(&store, &shared, 784_111_777, &mut last, &mut |line| said.push(line.to_string()));
    let seen = fake.seen();
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert!(seen[0].starts_with("GET /v1/state?site=site.example.org"), "{}", seen[0]);
    assert!(seen[1].starts_with("POST /v1/version {") && seen[1].contains("\"mode\":\"live\"") && seen[1].contains("\"version\":1") && seen[1].contains("\"WP_SECRET\":\""), "{}", seen[1]);
    assert!(said.iter().any(|line| line.contains("announced to the runner as live")), "{said:?}");
    assert_eq!(fs::read(dir.path().join("r/versions/1-test/tree/index.php")).unwrap(), b"<?php echo 1;");
    assert!(dir.path().join("r/secrets").join(HOST).join("WP_SECRET").exists());

    // The runner holds the version, ready and live: the next look needs only the call of the state.
    fake.says(200, &format!(r#"{{"sites":{{"{HOST}":{{"live":1,"versions":[{{"version":1,"state":"ready"}},{{"version":7,"state":"ready"}}]}}}}}}"#));
    said.clear();
    sync(&store, &shared, 784_111_777, &mut last, &mut |line| said.push(line.to_string()));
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
    let store = Store::new(dir.path().join("r"));
    let mut last = String::new();
    let mut said: Vec<String> = Vec::new();
    for _ in 0..3 {
        sync(&store, &shared, 784_111_777, &mut last, &mut |line| said.push(line.to_string()));
    }
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].starts_with("app runner: "), "{said:?}");
    assert!(!last.is_empty());
}

#[test]
fn a_site_without_an_app_is_not_synced() {
    let dir = TempDir::new("app");
    let keys = keyset();
    let (bytes, _) = container_with(&keys, &crate::fixtures::authored(""), SITE, 1, &crate::fixtures::small_site());
    let folder = dir.path().join("r").join("versions").join("1-test");
    crate::fixtures::decode(&open(bytes, &keys), &folder).unwrap();
    let shared = Shared::new(Some(Site::load(&folder).unwrap()));
    let mut last = String::new();
    sync(&Store::new(dir.path().join("r")), &shared, 784_111_777, &mut last, &mut |line| panic!("said {line}"));
    assert!(last.is_empty());
}
