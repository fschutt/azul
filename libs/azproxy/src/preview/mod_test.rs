use azul_storage::testing::TempDir;

use super::*;
use crate::webclient::desk::tests::load;

const NOW: u64 = 1_800_000_000;
const PLAIN: &str = r#"{ "format": 3, "site": { "name": "S", "hosts": ["s.example.org"], "kind": "static" } }"#;
/// A site with an app that answers everything but the files in `public`.
const APP: &str = r#"{ "format": 3, "site": { "name": "N", "hosts": ["n.example.org"], "kind": "wasix" },
  "run": { "runtime": { "tool": "node-quickjs", "version": "0.2.5", "sha256": "sha256-812c1d8078e47291e1f024588d818aed4fedeaa3b8db03e411b5ea3a540ab124" }, "command": ["node", "/app/server/index.mjs"], "workdir": "/app", "env": { "PORT": "${PORT}" }, "mounts": [{ "guest": "/app", "from": "tree" }] },
  "routes": { "static": [{ "prefix": "/", "from": "folder:public" }] } }"#;

fn sites(dir: &TempDir, json: &str, files: &[(&str, &str)]) -> Sites {
    let files: Vec<(&str, Vec<u8>)> = files.iter().map(|(path, text)| (*path, text.as_bytes().to_vec())).collect();
    let sites = Sites::new();
    sites.add(bench::LOCAL_SITE, Arc::new(Shared::new(Some(load(dir.path(), json, 1, &files)))));
    sites
}

/// A preview with `--lan`.
fn preview() -> Preview {
    Preview::new("192.168.1.20".parse().unwrap(), 5)
}

/// A preview for this computer.
fn alone() -> Preview {
    Preview::new("127.0.0.1".parse().unwrap(), 5)
}

fn head(line: &str, headers: &str) -> Vec<u8> {
    format!("{line} HTTP/1.1\r\n{headers}").trim_end().as_bytes().to_vec()
}

fn text(response: &Response) -> String {
    let http::Body::Bytes(bytes) = &response.body else { panic!("{response:?}") };
    String::from_utf8(bytes.clone()).unwrap()
}

#[test]
fn only_a_request_for_this_computer_is_answered() {
    let dir = TempDir::new("azproxy-preview");
    let sites = sites(&dir, PLAIN, &[("index.html", "<h1>one</h1>")]);
    let status = |headers: &str| preview().first(&head("GET /", headers), &sites, NOW).map(|response| response.status);
    for host in ["localhost", "localhost:8080", "LOCALHOST.:8080", "shop.localhost:8080", "127.0.0.1:8080", "[::1]:8080", "192.168.1.20:8080"] {
        assert_eq!(status(&format!("Host: {host}\r\n")), None, "{host}");
    }
    for headers in ["Host: evil.example\r\n", "Host: s.example.org\r\n", "Host: localhost.evil.example\r\n", "Host: 192.168.1.21\r\n", "Host: 0x7f.1\r\n", "", "Host: localhost\r\nHost: evil.example\r\n", "Host: localhost\r\nhost : evil.example\r\n"] {
        assert_eq!(status(headers), Some(421), "{headers:?}");
    }
    // Also for the addresses of the preview itself: another page must not read the news.
    assert_eq!(preview().first(&head("GET /_azl/preview", "Host: evil.example\r\n"), &sites, NOW).unwrap().status, 421);
}

#[test]
fn the_tab_hears_of_a_new_version_and_of_a_folder_that_cannot_be_packed() {
    let dir = TempDir::new("azproxy-preview");
    let (sites, preview) = (sites(&dir, PLAIN, &[("index.html", "x")]), alone());
    let news = || serde_json::from_str::<serde_json::Value>(&text(&preview.first(&head("GET /_azl/preview", "Host: localhost\r\n"), &sites, NOW).unwrap())).unwrap();
    assert_eq!(news(), json!({ "turn": 5, "trouble": null }));
    preview.failed("azproxy.json: a comma is missing");
    assert_eq!(news(), json!({ "turn": 5, "trouble": "azproxy.json: a comma is missing" }));
    preview.took();
    assert_eq!(news(), json!({ "turn": 6, "trouble": null }));
    let worker = preview.first(&head("GET /sw.js", "Host: localhost\r\nService-Worker: script\r\n"), &sites, NOW).unwrap();
    assert_eq!(worker.status, 404);
}

#[test]
fn what_a_preview_does_not_run_is_said_by_name_and_the_files_are_shown() {
    let dir = TempDir::new("azproxy-preview");
    let app = sites(&dir, APP, &[("server/index.mjs", "x"), ("public/a.css", "a{}")]);
    let first = |line: &str, accept: &str| preview().first(&head(line, &format!("Host: localhost\r\nAccept: {accept}\r\n")), &app, NOW);
    assert!(first("GET /a.css", "*/*").is_none(), "a file of the site");
    let page = first("GET /cart", "text/html").unwrap();
    assert_eq!(page.status, 503);
    assert!(text(&page).contains("the app of the site (node-quickjs 0.2.5)") && text(&page).contains("<script data-turn=\"5\">"), "{}", text(&page));
    let form = first("POST /a.css", "*/*").unwrap();
    assert!(text(&form).starts_with("This address belongs to the app"), "a form goes to the app, also at the address of a file");
    for (path, words) in [("/_azl/fn/pay", "a server function"), ("/_azl/sql", "asks the database"), ("/_azl/line", "another server"), ("/_azl/auth/sign-in", "needs a sign-in")] {
        assert!(text(&first(&format!("GET {path}"), "*/*").unwrap()).contains(words), "{path}");
    }
    let named = Cannot::all_of(app.get(bench::LOCAL_SITE).unwrap().get().unwrap().meta.as_deref().unwrap());
    assert_eq!(named, [Cannot::App("node-quickjs 0.2.5".to_string())]);
}

#[test]
fn on_the_network_the_tab_hears_of_the_trouble_and_no_path_of_this_computer() {
    let dir = TempDir::new("azproxy-preview");
    let sites = sites(&dir, PLAIN, &[("index.html", "x")]);
    let shown = |preview: &Preview| {
        preview.failed("/home/anna/shop/azproxy.json cannot be read");
        text(&preview.first(&head("GET /_azl/preview", "Host: localhost\r\n"), &sites, NOW).unwrap())
    };
    assert!(shown(&alone()).contains("/home/anna/shop/azproxy.json cannot be read"));
    let far = shown(&preview());
    assert!(!far.contains("anna") && far.contains(TROUBLE_ON_THE_NETWORK), "{far}");
}

/// What a tab gets for `path` of a site with one page and one file.
fn dressed(headers: &str, path: &str) -> Response {
    dressed_by(&preview(), PLAIN, headers, path)
}

fn dressed_by(preview: &Preview, json: &str, headers: &str, path: &str) -> Response {
    let dir = TempDir::new("azproxy-preview");
    let site = Arc::new(load(dir.path(), json, 1, &[("index.html", b"<h1>one</h1>".to_vec()), ("a.css", b"a{}".to_vec())]));
    let asked = http::parse(&head(&format!("GET {path}"), &format!("Host: localhost\r\n{headers}"))).unwrap();
    preview.dressed(&asked, NOW, |asked| (http::respond(Some(&site), asked, NOW), Some(Arc::clone(&site)))).0
}

#[test]
fn a_page_ends_with_the_script_and_is_kept_nowhere() {
    let page = dressed("Accept: text/html\r\nAccept-Encoding: br, gzip\r\nRange: bytes=0-3\r\n", "/");
    assert_eq!((page.status, text(&page)), (200, format!("<h1>one</h1><script data-turn=\"5\">{SCRIPT}</script>")));
    assert_eq!(page.header("Content-Length"), Some(text(&page).len().to_string().as_str()));
    assert_eq!((page.header("Cache-Control"), page.header("ETag"), page.header("Content-Encoding")), (Some("no-store"), None, None));
    let missing = dressed("Accept: text/html\r\n", "/gone");
    assert_eq!(missing.status, 404);
    assert!(text(&missing).contains("<script data-turn=\"5\">"), "the tab comes back when the page is there");
}

#[test]
fn a_file_stays_as_it_is_and_is_asked_for_each_time() {
    let file = dressed("Accept: text/css\r\n", "/a.css");
    assert_eq!((file.status, file.header("Cache-Control"), file.header("Content-Length")), (200, Some("no-cache"), Some("3")));
    assert!(file.header("ETag").is_some());
    let page = dressed("Accept: */*\r\n", "/");
    assert_eq!(page.header("Content-Length"), Some("12"), "a program that reads the page gets no script");
}

#[test]
fn a_file_that_a_tab_opens_by_itself_is_not_kept_either() {
    let json = PLAIN.replace(" } }", " },\n  \"headers\": [{ \"match\": \"/*\", \"set\": { \"Cache-Control\": \"public, max-age=31536000\" } }] }");
    for accept in ["text/html,image/*", "text/css"] {
        let file = dressed_by(&preview(), &json, &format!("Accept: {accept}\r\n"), "/a.css");
        assert_eq!((file.status, file.header("Cache-Control")), (200, Some("no-cache")), "{accept}");
        assert!(!file.extra.iter().any(|(name, _)| name.eq_ignore_ascii_case("Cache-Control")), "{accept}");
    }
}

/// `{SCRIPT}` as the browser reads it out of the page: up to the first `</script`.
#[test]
fn the_script_is_read_out_of_a_page_as_it_is() {
    assert!(SCRIPT.is_ascii(), "the page may be in another character set, and the hash is over the text");
    assert!(!SCRIPT.contains("</script") && !SCRIPT.contains("<!--") && !SCRIPT.contains('\r'), "it would end early or read otherwise");
}

#[test]
fn a_strict_policy_lets_the_reload_through_and_everything_else_stays_as_on_a_server() {
    let dir = TempDir::new("azproxy-preview");
    let json = PLAIN.replace(" } }", " },\n  \"headers\": [{ \"match\": \"/*\", \"set\": { \"Content-Security-Policy\": \"default-src 'none'; script-src 'self'\", \"X-Robots-Tag\": \"noindex\" } }] }");
    let site = Arc::new(load(dir.path(), &json, 1, &[("index.html", b"<h1>one</h1>".to_vec())]));
    let asked = |accept: &str| http::parse(&head("GET /", &format!("Host: localhost\r\nAccept: {accept}"))).unwrap();
    let preview = preview();
    let answer = |accept: &str| preview.dressed(&asked(accept), NOW, |asked| (http::respond(Some(&site), asked, NOW), Some(Arc::clone(&site)))).0;
    let page = answer("text/html");
    let hash = &preview.hash;
    assert_eq!(page.header("Content-Security-Policy"), Some(format!("default-src 'none'; script-src 'self' {hash}; connect-src 'self'").as_str()));
    assert_eq!(page.header("X-Robots-Tag"), Some("noindex"));
    let said = preview.policies_to_say();
    assert!(said.len() == 1 && said[0].contains("connect-src"), "{said:?}");
    let _again = answer("text/html");
    assert_eq!(preview.policies_to_say(), Vec::<String>::new(), "it is said once");
    // What is no page has the header of the site.
    assert_eq!(answer("*/*").header("Content-Security-Policy"), Some("default-src 'none'; script-src 'self'"));
}

#[test]
fn a_page_with_a_policy_of_its_own_stays_as_it_is_and_the_terminal_says_so() {
    let dir = TempDir::new("azproxy-preview");
    let page = "<meta http-equiv=\"Content-Security-Policy\" content=\"script-src 'self'\"><h1>one</h1>";
    let site = Arc::new(load(dir.path(), PLAIN, 1, &[("index.html", page.as_bytes().to_vec())]));
    let preview = preview();
    let asked = http::parse(&head("GET /", "Host: localhost\r\nAccept: text/html")).unwrap();
    let answer = || preview.dressed(&asked, NOW, |asked| (http::respond(Some(&site), asked, NOW), Some(Arc::clone(&site)))).0;
    assert!(text(&answer()).starts_with(page));
    let _again = answer();
    let said = preview.policies_to_say();
    assert!(said.len() == 1 && said[0].contains("<meta> tag"), "said once: {said:?}");
}
