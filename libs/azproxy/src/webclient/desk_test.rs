use std::path::Path;

use azul_crypto::compat::sha256;
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    fixtures,
    http::{Body, Extras},
    limits::Limits,
    plan::Plan,
    rollout::{Picture, Split},
    webclient::{is_own, version_of},
};

pub const NOW: u64 = 1_800_000_000;

/// A packed app with three routes, an engine and a style of its own.
pub const APP: &str = r#"{ "format": 3, "site": { "name": "App", "hosts": ["site.example.org"], "kind": "app" },
  "pages": [{ "match": "/" }, { "match": "/about" }, { "match": "/user/:id" }],
  "rewrites": [{ "from": "/about", "to": "/pages/about.html", "only_if_missing": false }, { "from": "/user/:id", "to": "/index.html" }],
  "headers": [{ "match": "/*", "set": { "Referrer-Policy": "same-origin" } }],
  "client": { "app": { "shell": "/index.html", "state": { "persist": "none" } } } }"#;

pub fn app_files(css: &str) -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("index.html", b"<html><p>front</html>".to_vec()),
        ("pages/about.html", b"<html><p>about</html>".to_vec()),
        ("app.css", css.as_bytes().to_vec()),
        ("az/fw/engine-0a1b2c3d.wasm", vec![7; 3 * 1024 * 1024]),
        ("big.bin", vec![1; 3 * 1024 * 1024]),
        ("404.html", b"<html><p>not here</html>".to_vec()),
    ]
}

/// A PHP site whose pages run in the browser.
pub const PHP: &str = r#"{ "format": 3, "site": { "name": "P", "hosts": ["site.example.org"], "kind": "php", "php": { "runs": "browser" } },
  "pages": [{ "match": "/wp-admin/*", "runs": "server" }, { "match": "/blog/*", "render": "1h" }],
  "run": { "runtime": { "tool": "php", "version": "8.3.38", "sha256": "sha256-c34e6e4a190fed982fdc202b6e7324b657e12f6a05414e01abb5f4d3cf3b878c" }, "command": ["php", "-S", "127.0.0.1:${PORT}", "-t", "/app/public"], "mounts": [{ "guest": "/app", "from": "tree" }] },
  "routes": { "deny": ["/.git*", "/css/secret.css"], "preview_only": ["/install.php"], "static": ["/css/*"] },
  "app_cache": { "allow_cookies": ["_ga*"] },
  "redirects": [{ "from": "/old/:page", "to": "/new" }],
  "headers": [{ "match": "/*", "set": { "Referrer-Policy": "origin" } }, { "match": "/u/:id", "set": { "Link": "</x>; rel=x" } }] }"#;

pub fn php_site(runtime: bool) -> Vec<(&'static str, Vec<u8>)> {
    let mut files = vec![("index.php", b"<?php echo 1;".to_vec()), ("wp-config.php", b"<?php // config".to_vec()), ("css/a.css", b"a{}".to_vec()), ("css/secret.css", b"s{}".to_vec()), ("css/x.php", b"<?php".to_vec()), ("notes.txt", b"mine".to_vec())];
    if runtime {
        files.extend([("_azl/rt/0a1b/host.js", b"h".to_vec()), ("_azl/rt/0a1b/php.js", b"p".to_vec()), ("_azl/rt/0a1b/php.wasm", vec![0; 3 * 1024 * 1024]), ("_azl/rt/0a1b/intl.so", b"i".to_vec()), ("_azl/app/77.pak", b"pak".to_vec()), ("_azl/app/77/later.php", b"<?php".to_vec())]);
    }
    files
}

/// A version of a site from the text of its `azproxy.json`, as a proxy loads it.
pub fn load(dir: &Path, json: &str, version: u64, files: &[(&str, Vec<u8>)]) -> Site {
    let signed = azlin_sdt::sitefile::parse(json, fixtures::PROGRAM).unwrap_or_else(|error| panic!("{error}\n{json}")).signed;
    let keys = fixtures::keyset();
    let files: Vec<(&str, &[u8])> = files.iter().map(|(path, bytes)| (*path, bytes.as_slice())).collect();
    let (bytes, _) = fixtures::container_with(&keys, &signed, fixtures::SITE, version, &files);
    let at = dir.join(format!("v{version}"));
    fixtures::decode(&fixtures::open(bytes, &keys), &at).unwrap();
    Site::load_with(&at, Some(&Limits::default())).unwrap()
}

fn request(path: &str) -> Request {
    http::parse(format!("GET {path} HTTP/1.1\r\nHost: site.example.org").as_bytes()).unwrap()
}

fn ask_with(shared: &Shared, request: &Request, extras: &Extras) -> Option<Response> {
    answer(shared, request, &Visit { address: None, extras, secure: true }, NOW).map(|(response, _)| response)
}

fn ask(shared: &Shared, path: &str) -> Response {
    ask_with(shared, &request(path), &Extras::default()).unwrap_or_else(|| panic!("{path} is not answered here"))
}

fn text(response: &Response) -> String {
    match &response.body {
        Body::Memory { bytes, start, len } => String::from_utf8(bytes[*start..start + len].to_vec()).unwrap(),
        Body::Bytes(bytes) => String::from_utf8(bytes.clone()).unwrap(),
        other => panic!("{other:?}"),
    }
}

fn version_said(shared: &Shared) -> String {
    let said = text(&ask(shared, VERSION_PATH));
    said.strip_prefix("{\"v\":\"").and_then(|rest| rest.get(..VERSION_DIGITS)).unwrap_or_else(|| panic!("{said}")).to_string()
}

#[test]
fn the_version_the_list_and_the_scripts_are_answered_from_memory() {
    let dir = TempDir::new("azproxy-webclient");
    let shared = Shared::new(Some(load(dir.path(), APP, 1, &app_files("a"))));
    let version = version_said(&shared);
    let said = ask(&shared, VERSION_PATH);
    assert_eq!((said.status, said.header("Cache-Control"), said.header("Content-Type")), (200, Some("private, no-cache"), Some("application/json")));
    let tag = said.header("ETag").unwrap().to_string();
    let mut again = request(VERSION_PATH);
    again.if_none_match = Some(tag);
    let unchanged = ask_with(&shared, &again, &Extras::default()).unwrap();
    assert_eq!((unchanged.status, unchanged.body.len(), unchanged.header("Content-Length")), (304, 0, None));
    let list = ask(&shared, &format!("/_azl/m/{version}.json"));
    assert_eq!((list.status, list.header("Cache-Control")), (200, Some(FOREVER)));
    assert!(azlin_sdt::text::hex(&sha256(text(&list).as_bytes())).starts_with(&version), "the name of the list is the hash of its bytes: the script checks it");
    assert_eq!(ask(&shared, &format!("/_azl/m/{}.json", "0".repeat(32))).status, 404);
    let worker = ask(&shared, WORKER_PATH);
    assert_eq!((worker.header("Service-Worker-Allowed"), worker.header("Cache-Control"), worker.header("Content-Type")), (Some("/"), Some("private, no-cache"), Some("text/javascript; charset=utf-8")));
    let digest = azlin_sdt::text::hex(&sha256(text(&list).as_bytes()));
    assert_eq!(text(&worker), WORKER.replace(WORKER_SITE, &format!("const SITE = {{ now: \"{digest}\", before: [], clean: 0 }};")));
    assert_eq!(text(&ask(&shared, START_PATH)), START);
}

#[test]
fn a_browser_that_takes_br_or_gzip_gets_it() {
    let dir = TempDir::new("azproxy-webclient-br");
    let shared = Shared::new(Some(load(dir.path(), APP, 1, &app_files("a"))));
    for (header, word) in [("br, gzip", Some("br")), ("gzip", Some("gzip")), ("br;q=0, gzip;q=0.5", Some("gzip")), ("identity", None)] {
        let mut asked = request(START_PATH);
        asked.accept_encoding = Some(header.to_string());
        let response = ask_with(&shared, &asked, &Extras::default()).unwrap();
        assert_eq!(response.header("Content-Encoding"), word, "{header}");
        assert_eq!(response.header("Vary"), Some("Accept-Encoding"));
        assert_eq!(response.header("Content-Length").unwrap().parse::<u64>().unwrap(), response.body.len());
        assert_eq!(response.body.len() < START.len() as u64 / 2, word.is_some(), "{header}");
    }
}

#[test]
fn a_site_that_has_nothing_for_a_browser_removes_the_worker_of_before() {
    let dir = TempDir::new("azproxy-webclient-static");
    let site = r#"{ "format": 3, "site": { "name": "S", "hosts": ["site.example.org"], "kind": "static" } }"#;
    let shared = Shared::new(Some(load(dir.path(), site, 1, &app_files("a"))));
    let worker = ask(&shared, WORKER_PATH);
    assert_eq!((worker.status, text(&worker).as_str()), (200, OFF), "a 404 would leave the old worker in the browser");
    assert_eq!(text(&ask(&shared, VERSION_PATH)), "{\"kill\":{\"do\":\"off\"}}");
    assert_eq!(ask(&shared, START_PATH).status, 404);
}

/// After a start of the proxy the ports are open before a large site is loaded. "off" would take everything away that the visitors keep.
#[test]
fn a_site_that_is_not_loaded_yet_does_not_tell_the_browsers_to_forget_it() {
    let shared = Shared::new(None);
    let later = http::RETRY_SECONDS.to_string();
    for path in [WORKER_PATH, VERSION_PATH] {
        let response = ask(&shared, path);
        assert_eq!((response.status, response.header("Retry-After"), response.header("Cache-Control")), (503, Some(later.as_str()), Some("no-store")), "{path}");
    }
    // What the owner has switched off is off, whatever is loaded.
    shared.desk.tell(Told { switch: Switch::Off, clean: 0 });
    assert_eq!((text(&ask(&shared, WORKER_PATH)).as_str(), text(&ask(&shared, VERSION_PATH)).as_str()), (OFF, "{\"kill\":{\"do\":\"off\"}}"));
}

/// The owner looks at the first version of a site before anybody else can: its pages run in his browser as they will for everybody.
#[test]
fn a_preview_of_a_site_that_has_nothing_live_yet_has_its_worker() {
    let dir = TempDir::new("azproxy-webclient-first");
    let shared = Shared::new(None);
    let preview = Arc::new(load(dir.path(), APP, 1, &app_files("a")));
    let digest = preview.client().unwrap().digest.clone();
    let token = "ab".repeat(32);
    let grant = rollout::Preview { token: crate::plan::token_hash("site.example.org", &token), until: NOW + 60, site: preview, of_key: false };
    shared.set_picture(Picture { host: "site.example.org".to_string(), staged: true, previews: vec![grant], ..Picture::default() });
    let owner = Extras { cookie: Some(format!("{}={token}", http::PREVIEW_COOKIE)), ..Extras::default() };
    assert_eq!(site_line(&shared, &owner).0, digest[..32]);
    let said = ask_with(&shared, &request(VERSION_PATH), &owner).unwrap();
    assert_eq!((said.status, text(&said)), (200, format!("{{\"v\":\"{}\"}}", &digest[..32])));
    for path in [WORKER_PATH, VERSION_PATH] {
        assert_eq!(ask(&shared, path).status, 503, "{path}: nobody else hears that there is one");
    }
}

/// The scope of the worker is the whole site, which a browser allows for a script in a folder only with this header. Without it a browser refuses the script and
/// goes on with the one it has, and nobody notices.
#[test]
fn every_script_that_can_be_the_worker_may_have_the_whole_site() {
    let dir = TempDir::new("azproxy-webclient-scope");
    let shared = Shared::new(Some(load(dir.path(), APP, 1, &app_files("a"))));
    let scripts = |shared: &Shared| [ask(shared, WORKER_PATH), farewell(shared, &request(WORKER_PATH), 0).unwrap()];
    for switch in Switch::ALL {
        shared.desk.tell(Told { switch, clean: 0 });
        for script in scripts(&shared) {
            assert_eq!((script.status, script.header("Service-Worker-Allowed"), script.header("Cross-Origin-Resource-Policy")), (200, Some("/"), Some("same-origin")), "{switch:?}");
        }
    }
}

#[test]
fn the_word_of_the_owner_reaches_the_browsers() {
    let dir = TempDir::new("azproxy-webclient-switch");
    let shared = Shared::new(Some(load(dir.path(), APP, 1, &app_files("a"))));
    let version = version_said(&shared);
    shared.desk.tell(Told { switch: Switch::Reload, clean: 0 });
    assert_eq!(text(&ask(&shared, VERSION_PATH)), format!("{{\"v\":\"{version}\",\"kill\":{{\"do\":\"reload\"}}}}"));
    assert_eq!(site_line(&shared, &Extras::default()).0, version);
    shared.desk.tell(Told { switch: Switch::Off, clean: 5 });
    assert_eq!(text(&ask(&shared, VERSION_PATH)), "{\"kill\":{\"do\":\"off\"}}");
    assert_eq!(text(&ask(&shared, WORKER_PATH)), OFF);
    // All three say the number of the clean start: the worker deletes what has another one, the script writes under it, a tab of before loads again.
    shared.desk.tell(Told { switch: Switch::On, clean: 1_800_000_000 });
    assert_eq!(text(&ask(&shared, VERSION_PATH)), format!("{{\"v\":\"{version}\",\"clean\":1800000000}}"));
    assert_eq!(site_line(&shared, &Extras::default()).2, 1_800_000_000);
    assert_eq!(text(&ask(&shared, START_PATH)), START.replace(START_CLEAN, "const CLEAN = 1800000000;"));
    shared.desk.tell(Told::default());
    assert_eq!(version_said(&shared), version);
}

/// What the worker says about the site: the name of the version of this visitor, the other ones, the number of the clean start.
fn site_line(shared: &Shared, extras: &Extras) -> (String, Vec<String>, u64) {
    let worker = text(&ask_with(shared, &request(WORKER_PATH), extras).unwrap());
    let line = worker.lines().find(|line| line.starts_with("const SITE = ")).unwrap_or_else(|| panic!("no line in {worker}"));
    let value = |name: &str, end: &str| line.split_once(&format!("{name}: ")).and_then(|(_, rest)| rest.split_once(end)).map(|(value, _)| value.to_string()).unwrap();
    let now: String = serde_json::from_str(&value("now", ",")).unwrap();
    assert_eq!(now.len(), 64, "{line}");
    let before: Vec<String> = serde_json::from_str(&format!("{}]", value("before", "]"))).unwrap();
    assert!(before.iter().all(|half| half.len() == 32), "{line}");
    (now[..VERSION_DIGITS].to_string(), before, value("clean", " }").parse().unwrap())
}

#[test]
fn the_line_of_the_proxy_stands_once_in_each_script() {
    assert_eq!((WORKER.matches(WORKER_SITE).count(), WORKER.matches("SITE = ").count()), (1, 1));
    assert_eq!((START.matches(START_CLEAN).count(), START.matches("CLEAN = ").count()), (1, 1));
}

/// The worker is the one thing in a browser that no script of a page can write, so it says which versions count.
#[test]
fn the_worker_names_the_version_of_this_visitor_and_not_the_name_of_another() {
    let dir = TempDir::new("azproxy-webclient-line");
    let shared = Shared::new(Some(load(dir.path(), APP, 1, &app_files("one"))));
    let digest = |shared: &Shared| azlin_sdt::text::hex(&sha256(text(&ask(shared, &format!("/_azl/m/{}.json", version_said(shared)))).as_bytes()));
    let one = digest(&shared);
    let first = text(&ask(&shared, WORKER_PATH));
    shared.set(load(dir.path(), APP, 2, &app_files("two")));
    let two = digest(&shared);
    let second = text(&ask(&shared, WORKER_PATH));
    assert_ne!(first, second, "a new version is a new worker, so the browser takes it");
    assert_eq!(site_line(&shared, &Extras::default()), (two[..32].to_string(), vec![one[32..].to_string()], 0));
    assert!(!second.contains(&one[..32]), "by its name the proxy would give out the files of the version before");
    // A preview: its visitor alone gets it named, and nobody else hears that there is one.
    let preview = Arc::new(load(dir.path(), APP, 3, &app_files("three")));
    let three = preview.client().unwrap().digest.clone();
    let token = "ab".repeat(32);
    let grant = rollout::Preview { token: crate::plan::token_hash("site.example.org", &token), until: NOW + 60, site: preview, of_key: false };
    shared.set_picture(Picture { host: "site.example.org".to_string(), previews: vec![grant], ..Picture::default() });
    let invited = Extras { cookie: Some(format!("{}={token}", http::PREVIEW_COOKIE)), ..Extras::default() };
    let (now, before, _) = site_line(&shared, &invited);
    assert_eq!((now.as_str(), before.len()), (&three[..32], 2));
    let everybody = text(&ask(&shared, WORKER_PATH));
    assert!(everybody.contains(&two) && !everybody.contains(&three[..32]) && !everybody.contains(&three[32..]));
}

/// A tab shows a version for days: the worker takes its list from the browser only when the proxy names it, also after a start and after two deploys.
#[test]
fn the_versions_of_before_are_named_after_a_start_of_the_proxy_and_not_after_a_clean_one() {
    let dir = TempDir::new("azproxy-webclient-before");
    let store = crate::store::Store::new(&dir.path().join("site"));
    std::fs::create_dir_all(store.state_dir()).unwrap();
    let shared = Shared::new(Some(load(dir.path(), APP, 1, &app_files("one"))));
    shared.set(load(dir.path(), APP, 2, &app_files("two")));
    shared.set(load(dir.path(), APP, 3, &app_files("three")));
    let (now, before, _) = site_line(&shared, &Extras::default());
    assert_eq!(before.len(), 2, "{before:?}");
    super::super::before::keep(&store, &shared.desk.before()).unwrap();
    let started = |place: &str| {
        let place = dir.path().join(place);
        std::fs::create_dir_all(&place).unwrap();
        let shared = Shared::new(None);
        shared.desk.recall(&store);
        shared.set(load(&place, APP, 3, &app_files("three")));
        shared
    };
    let again = started("again");
    assert_eq!(site_line(&again, &Extras::default()), (now, before, 0));
    // After a break-in no list of before counts, also when the word came while the proxy was not there.
    super::super::switch::take(&store, super::super::switch::Order::Clean, 1_800_000_000).unwrap();
    again.desk.tell(super::super::switch::load(&store));
    assert!(site_line(&again, &Extras::default()).1.is_empty());
    assert!(site_line(&started("third"), &Extras::default()).1.is_empty());
}

#[test]
fn each_side_of_a_share_gets_a_worker_with_its_own_version() {
    let dir = TempDir::new("azproxy-webclient-share-line");
    let shared = Shared::new(None);
    let split = Split { new: Arc::new(load(dir.path(), APP, 2, &app_files("two"))), old: Arc::new(load(dir.path(), APP, 1, &app_files("one"))), percent: 50 };
    shared.set_picture(Picture { plan: Plan::default(), complete: true, staged: true, host: "site.example.org".to_string(), split: Some(split), previews: Vec::new() });
    let mut seen = std::collections::BTreeSet::new();
    for agent in 0..40 {
        let extras = Extras { user_agent: Some(format!("browser {agent}")), ..Extras::default() };
        let worker = ask_with(&shared, &request(WORKER_PATH), &extras).unwrap();
        let cookie = worker.header("Set-Cookie").unwrap().split(';').next().unwrap().to_string();
        let kept = Extras { cookie: Some(cookie), user_agent: Some("another".to_string()), ..Extras::default() };
        let (now, before, _) = site_line(&shared, &kept);
        assert_eq!((now.clone(), before.len()), (site_line(&shared, &extras).0, 1));
        assert!(text(&ask_with(&shared, &request(VERSION_PATH), &kept).unwrap()).contains(&now), "the worker and the answer about the version say the same");
        seen.insert(now);
    }
    assert_eq!(seen.len(), 2);
}

#[test]
fn a_site_keeps_a_few_scripts_ready_and_not_one_for_each_version_it_ever_had() {
    let desk = Desk::default();
    let make = |n: u64| desk.made(START, START_CLEAN, numbered(n));
    let first = make(0);
    assert!(Arc::ptr_eq(&first, &make(0)), "made once");
    for n in 1..100 {
        make(n);
    }
    assert_eq!(desk.made.read().unwrap().len(), MADE);
    assert!(Arc::ptr_eq(&make(99), &make(99)) && !Arc::ptr_eq(&first, &make(0)));
}

#[test]
fn a_file_of_a_named_version_comes_from_that_version_as_long_as_it_is_held() {
    let dir = TempDir::new("azproxy-webclient-named");
    let shared = Shared::new(Some(load(dir.path(), APP, 1, &app_files("one"))));
    let one = version_said(&shared);
    shared.set(load(dir.path(), APP, 2, &app_files("two")));
    let two = version_said(&shared);
    assert_ne!(one, two);
    let file = |version: &str, path: &str| {
        let extras = http::extras(format!("GET {path} HTTP/1.1\r\nHost: site.example.org\r\nAzl-Version: {version}").as_bytes());
        answer(&shared, &request(path), &Visit { address: None, extras: &extras, secure: true }, NOW).and_then(|(_, site)| site).map(|site| site.version)
    };
    assert_eq!((file(&one, "/app.css"), file(&two, "/app.css")), (Some(1), Some(2)));
    assert_eq!(file(&one, "/pages/about.html"), Some(1), "a page is a file as well");
    assert_eq!(file(&one, "/missing.css"), None, "what the version does not have is an ordinary request");
    assert_eq!((file("zz", "/app.css"), file(&"0".repeat(32), "/app.css")), (None, None));
    let list = |version: &str| ask(&shared, &format!("/_azl/m/{version}.json")).status;
    assert_eq!((list(&one), list(&two)), (200, 200));
    shared.set(load(dir.path(), APP, 3, &app_files("three")));
    assert_eq!((file(&one, "/app.css"), file(&two, "/app.css"), list(&one)), (None, Some(2), 404), "the live version and the one before it");
}

#[test]
fn each_side_of_a_share_has_its_own_version_and_the_visitor_stays_on_it() {
    let dir = TempDir::new("azproxy-webclient-share");
    let (old, new) = (load(dir.path(), APP, 1, &app_files("one")), load(dir.path(), APP, 2, &app_files("two")));
    let shared = Shared::new(None);
    let split = Split { new: Arc::new(new), old: Arc::new(old), percent: 50 };
    let names = [split.old.client().unwrap().version.clone(), split.new.client().unwrap().version.clone()];
    shared.set_picture(Picture { plan: Plan::default(), complete: true, staged: true, host: "site.example.org".to_string(), split: Some(split), previews: Vec::new() });
    let mut seen = [false, false];
    for agent in 0..40 {
        let extras = Extras { user_agent: Some(format!("browser {agent}")), ..Extras::default() };
        let first = ask_with(&shared, &request(VERSION_PATH), &extras).unwrap();
        let side = usize::from(text(&first).contains(&names[1]));
        assert!(text(&first).contains(&names[side]));
        seen[side] = true;
        let cookie = first.header("Set-Cookie").unwrap().split(';').next().unwrap().to_string();
        let again = ask_with(&shared, &request(VERSION_PATH), &Extras { cookie: Some(cookie), user_agent: Some("another".to_string()), ..Extras::default() }).unwrap();
        assert_eq!(text(&again), text(&first));
        assert_eq!(again.header("Set-Cookie"), None);
    }
    assert_eq!(seen, [true, true]);
}

#[test]
fn a_visitor_with_a_session_is_told_that_the_server_gives_the_pages() {
    let dir = TempDir::new("azproxy-webclient-session");
    let says = |shared: &Shared, cookie: &str| text(&ask_with(shared, &request(VERSION_PATH), &Extras { cookie: Some(cookie.to_string()), ..Extras::default() }).unwrap()).contains(",\"server\":true}");
    let php = Shared::new(Some(load(dir.path(), PHP, 1, &php_site(true))));
    for cookie in ["PHPSESSID=1", "azp-bucket=5.abc; wordpress_logged_in_0a=x", "_ga=1; theme=dark"] {
        assert!(says(&php, cookie), "{cookie}");
    }
    for cookie in ["", "azp-bucket=5.abc", "_ga_X1=1; azp-preview=y", " ; "] {
        assert!(!says(&php, cookie), "{cookie}");
    }
    let app = Shared::new(Some(load(dir.path(), APP, 2, &app_files("a"))));
    assert!(!says(&app, "PHPSESSID=1"));
}

#[test]
fn an_ordinary_request_is_not_answered_here() {
    let dir = TempDir::new("azproxy-webclient-other");
    let shared = Shared::new(Some(load(dir.path(), APP, 1, &app_files("a"))));
    for path in ["/", "/app.css", "/_azl/sql", "/_azl/line", "/_azl/auth/token", "/_azl/versions", "/_azl/", "/x/_azl/version", "/_azl/rt/0a/php.wasm"] {
        assert!(ask_with(&shared, &request(path), &Extras::default()).is_none(), "{path}");
    }
    let mut post = request(VERSION_PATH);
    post.method = Method::Options;
    assert!(ask_with(&shared, &post, &Extras::default()).is_none());
    let mut head = request(START_PATH);
    head.method = Method::Head;
    let head = ask_with(&shared, &head, &Extras::default()).unwrap();
    assert!(!head.send_body && head.header("Content-Length").is_some());
}

#[test]
fn a_page_says_which_version_it_is_of() {
    let dir = TempDir::new("azproxy-webclient-mark");
    let shared = Shared::new(Some(load(dir.path(), APP, 1, &app_files("a"))));
    let version = version_said(&shared);
    let site = shared.get().unwrap();
    let mut page = http::respond(Some(&site), &request("/"), NOW);
    mark(&mut page, &site, &request("/"));
    assert_eq!((page.header("Azl-Version"), page.header("Server-Timing")), (Some(version.as_str()), Some(format!("azl;desc=\"{version}\"").as_str())));
    let mut style = http::respond(Some(&site), &request("/app.css"), NOW);
    mark(&mut style, &site, &request("/app.css"));
    assert_eq!(style.header("Azl-Version"), None);
    // The browser has the page already: the lines of the 304 take the place of the ones it kept.
    for (path, is_page) in [("/", true), ("/index.html", true), ("/app.css", false)] {
        let mut again = request(path);
        again.if_none_match = http::respond(Some(&site), &request(path), NOW).header("ETag").map(str::to_string);
        let mut unchanged = http::respond(Some(&site), &again, NOW);
        assert_eq!((unchanged.status, unchanged.header("Content-Type")), (304, None), "{path}");
        mark(&mut unchanged, &site, &again);
        assert_eq!(unchanged.header("Azl-Version").is_some(), is_page, "{path}");
    }
}

#[test]
fn a_named_version_gives_no_file_of_the_proxy_and_no_script_of_the_site() {
    let dir = TempDir::new("azproxy-webclient-own");
    let mut files = app_files("a");
    files.push(("_azl/statements.toml", b"handles".to_vec()));
    let app = Shared::new(Some(load(dir.path(), APP, 1, &files)));
    let mut files = php_site(true);
    files.push(("_azl/statements.toml", b"handles".to_vec()));
    let php = Shared::new(Some(load(dir.path(), PHP, 2, &files)));
    for shared in [&app, &php] {
        let extras = Extras { azl_version: Some(version_said(shared)), ..Extras::default() };
        for path in ["/_azl/statements.toml", "//_azl/statements.toml", "/_azl/rt/../statements.toml", "/_azl/app/../../wp-config.php", "/wp-config.php", "/index.php", "/css/secret.css", "/.git/config"] {
            let mut asked = request("/");
            asked.path = path.to_string();
            assert!(ask_with(shared, &asked, &extras).is_none(), "{path}");
        }
    }
    let extras = Extras { azl_version: Some(version_said(&php)), ..Extras::default() };
    assert_eq!(ask_with(&php, &request("/_azl/app/77.pak"), &extras).unwrap().status, 200, "what is for the browser is given");
}

#[test]
fn only_the_plain_spelling_is_a_path_of_the_browser() {
    for path in ["/_azl/version", "/_azl/sw.js", "/_azl/start.js", "/_azl/m/0123.json", "/_azl/rt/0a/php.wasm", "/_azl/app/77/a/b.php"] {
        assert!(is_own(path) && !crate::relay::is_own(path), "{path}");
    }
    for path in ["/_azl/app/77/a/b.php/", "/_azl//app/77/a/b.php", "/x/../_azl/app/77/a/b.php", "/_azl/./app/77/a/b.php", "/_azl/rt/0a/php.wasm/"] {
        assert!(!is_own(path) && crate::relay::is_own(path), "{path}: an app would run the script that lies there");
    }
    for path in ["//_azl/version", "/_azl//version", "/_azl/./version", "/_azl/m/../statements.toml", "/_azl/m/x/../../statements.toml", "/_azl/rt/../statements.toml", "/_azl/app/../../wp-config.php", "/_azl/statements.toml", "/_azl/rt/list.toml", "/_azl/app/77/x.toml", "/_azl/sql"] {
        assert!(!is_own(path) && !is_file(path), "{path}");
    }
    for path in ["//_azl/version", "/_azl/m/../statements.toml", "/_azl/rt/../statements.toml", "/_azl/statements.toml", "/_azl/rt/list.toml", "/_azl/sql"] {
        assert!(crate::relay::is_own(path), "{path} belongs to the proxy, so no app gets it");
    }
}

/// A rule for all addresses, or the page for a missing file, leads to a script of the site: its source is no answer, whatever the address says.
#[test]
fn an_address_of_the_runtime_gives_the_file_that_lies_there_and_no_other() {
    let dir = TempDir::new("azproxy-webclient-source");
    let rewrite = PHP.replace("\"redirects\":", "\"rewrites\": [{ \"from\": \"/*\", \"to\": \"/index.php\" }], \"redirects\":");
    let missing = PHP.replace("\"preview_only\":", "\"not_found\": \"/404.php\", \"preview_only\":");
    let mut files = php_site(true);
    files.push(("404.php", b"<?php echo 'not here';".to_vec()));
    for (version, json) in [(1, rewrite), (2, missing)] {
        assert_ne!(json, PHP);
        let site = load(dir.path(), &json, version, &files);
        for path in ["/_azl/rt/x", "/_azl/app/x", "/_azl/app/77/x.php", "/_azl/rt/0a1b/"] {
            let said = http::respond(Some(&site), &request(path), NOW);
            assert!(said.status == 404 && !matches!(&said.body, Body::Memory { bytes, .. } if bytes.windows(5).any(|part| part == b"<?php")) && !matches!(said.body, Body::File { .. }), "{version} {path}: {} {:?}", said.status, said.body);
        }
        assert_eq!(http::respond(Some(&site), &request("/_azl/app/77/later.php"), NOW).status, 200);
        let shared = Shared::new(None);
        shared.set(site);
        let extras = Extras { azl_version: Some(version_said(&shared)), ..Extras::default() };
        assert!(ask_with(&shared, &request("/_azl/rt/x"), &extras).is_none());
    }
}

#[test]
fn a_file_of_a_named_version_is_for_this_visitor_and_only_while_the_version_may_be_seen() {
    let dir = TempDir::new("azproxy-webclient-seen");
    let site = |deny: &str| PHP.replace("\"/css/secret.css\"]", &format!("\"/css/secret.css\"{deny}]")).replace("\"redirects\":", "\"cache\": [{ \"match\": \"*.css\", \"ttl\": \"1h\" }], \"redirects\":");
    let files = |text: &str| {
        let mut files = php_site(true);
        files.push(("css/b.css", text.as_bytes().to_vec()));
        files
    };
    let shared = Shared::new(Some(load(dir.path(), &site(""), 1, &files("one"))));
    let one = version_said(&shared);
    let named = |version: &str, path: &str, now: u64| {
        let extras = Extras { azl_version: Some(version.to_string()), ..Extras::default() };
        answer(&shared, &request(path), &Visit { address: None, extras: &extras, secure: true }, now).map(|(response, _)| response)
    };
    let style = named(&one, "/css/a.css", NOW).unwrap();
    assert!(style.header("Cache-Control").is_some_and(|value| value.starts_with("private")), "{:?}", style.headers);
    assert!(style.headers.iter().any(|(name, value)| *name == "Vary" && value == "Azl-Version"), "a front must not give it to somebody with another version");
    // The live version closes the style: the version before does not open it.
    shared.set(load(dir.path(), &site(", \"/css/a.css\""), 2, &files("two")));
    assert!(named(&one, "/css/a.css", NOW).is_none() && named(&one, "/css/b.css", NOW).is_some());
    // A preview ends, and the word of the owner ends all of it.
    let preview = Arc::new(load(dir.path(), PHP, 3, &files("three")));
    let three = preview.client().unwrap().version.clone();
    let until = NOW + 60;
    shared.set_picture(Picture { host: "site.example.org".to_string(), previews: vec![rollout::Preview { token: [1; crate::plan::HASH_BYTES], until, site: preview, of_key: false }], ..Picture::default() });
    assert!(named(&three, "/css/b.css", until - 1).is_some() && named(&three, "/css/b.css", until).is_none());
    for word in [Switch::Reload, Switch::Off] {
        shared.desk.tell(Told { switch: word, clean: 0 });
        assert!(named(&one, "/css/b.css", NOW).is_none(), "{word:?}");
    }
}

#[test]
fn a_named_version_is_32_digits_and_nothing_else() {
    assert_eq!(version_of(" 0123456789abcdef0123456789abcdef ").as_deref(), Some("0123456789abcdef0123456789abcdef"));
    for wrong in ["", "0123456789ABCDEF0123456789abcdef", "0123456789abcdef0123456789abcde", "0123456789abcdef0123456789abcdef0", "../../../../etc/passwd/xxxxxxxxxx"] {
        assert_eq!(version_of(wrong), None, "{wrong}");
    }
}
