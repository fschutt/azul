//! The folder and the `.sdt` file of a web-lifted app: the rewrites in the order of the client, the route table, the tables for the browser, the
//! headers, and the refusals that leave no file and no folder behind. The two handwritten apps of `appdesc_test.rs` stand for the lifter.

use azul_crypto::{hash::sha256_parts, rng::OsRng};
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    app::{Load, Network, Persist},
    appdesc::{
        tests::{page_app, plain_app, tiny_app, ABOUT_HTML, INDEX_HTML},
        AppDescription, AppFile, RouteDesc,
    },
    pack::FixedLedger,
    pattern::Pattern,
    sdtfile::{self, OpenOptions},
    sitefile,
    sitemeta::{self, Kind, SiteMeta},
    source::FileSource,
    suite::Suite,
};

const NOW: u64 = 1_800_000_000;
const SITE_ID: [u8; 16] = [9; 16];

fn owner() -> OwnerKeys {
    OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap()
}

fn hash(content: &[u8]) -> String {
    format!("'sha256-{}'", base64_std(&sha256_parts(&[content])))
}

fn package_with(desc: &AppDescription, out_dir: &Path, keys: &OwnerKeys, highest: Option<u64>) -> Result<PackagedApp> {
    let request = AppRequest { out_dir, now: NOW, generator: "azproxy 0.2.0" };
    package_app(desc, &request, &mut FixedLedger { site_id: SITE_ID, highest }, keys, &Limits::default(), &mut OsRng)
}

fn package(desc: &AppDescription, out_dir: &Path) -> Result<PackagedApp> {
    package_with(desc, out_dir, &owner(), None)
}

fn folder_meta(desc: &AppDescription) -> (AppFolder, SiteMeta) {
    let dir = TempDir::new("sdt-app");
    let folder = write_app_folder(desc, &dir.path().join("site"), &Limits::default()).unwrap();
    let meta = sitefile::parse(&folder.site_text, AZPROXY_VERSION).unwrap().meta;
    (folder, meta)
}

fn names(dir: &Path) -> Vec<String> {
    let mut found: Vec<String> = fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    found.sort();
    found
}

fn path_with(desc: &AppDescription, start: &str) -> String {
    desc.files.iter().find(|file| file.path.starts_with(start)).unwrap().path.clone()
}

#[test]
fn the_inline_scripts_and_styles_of_a_page_are_hashes_and_data_blocks_and_files_are_not() {
    let found = scan_inline(INDEX_HTML.as_bytes(), "/index.html");
    assert_eq!(found.scripts, [hash(b"window.az=1")], "the script with a src and the json block have no hash");
    assert_eq!(found.styles, [hash(b"body{margin:0}")]);
    assert!(found.notes.is_empty());
    let none = scan_inline(b"<!DOCTYPE html><html><body><p>plain</p></body></html>", "/p.html");
    assert_eq!(none, Inline::default());
}

#[test]
fn the_scanner_reads_tags_in_any_case_with_quotes_comments_and_blocked_attributes() {
    let page = b"<!-- <script>no()</script> --><SCRIPT type=\"module\">import('/a')</SCRIPT><script type='text/plain'>x</script><script type=importmap>{}</script><img alt=\"a>b\" onerror=\"bad()\"><p style=\"color:red\">x</p><style media=screen> a{} </style><script></script><script>same()</script><script>same()</script>";
    let found = scan_inline(page, "/x.html");
    assert_eq!(found.scripts, [hash(b"import('/a')"), hash(b"{}"), hash(b"same()")], "the same text is one hash");
    assert_eq!(found.styles, [hash(b" a{} ")]);
    assert_eq!(found.notes.len(), 2);
    assert!(found.notes[0].contains("/x.html holds the event handler onerror in a <img> tag, and the content security policy blocks it"), "{:?}", found.notes);
    assert!(found.notes[1].contains("a style attribute in a <p> tag"), "{:?}", found.notes);
    let handlers = "<b onclick=\"a()\"></b>".repeat(5);
    let found = scan_inline(handlers.as_bytes(), "/h.html");
    assert_eq!(found.notes.len(), 4, "three are named and the count is said");
    assert!(found.notes[3].contains("holds 5 inline event handlers and style attributes in all"), "{:?}", found.notes);
}

#[test]
fn a_page_that_is_cut_off_inside_a_tag_or_a_quote_gives_what_was_read_before_it() {
    for page in ["<script>a()</script><div class=\"x", "<script>a()</script><div", "<script>a()</script><", "<script>a()</script><div onclick", "<script>open()"] {
        let found = scan_inline(page.as_bytes(), "/c.html");
        assert!(found.scripts.len() <= 2, "{page}: {found:?}");
    }
    assert_eq!(scan_inline(b"<script>a()</script><div class=\"x", "/c.html").scripts, [hash(b"a()")]);
}

#[test]
fn the_routes_become_rewrites_in_the_order_the_client_takes_them() {
    let (folder, meta) = folder_meta(&tiny_app());
    let rules: Vec<(&str, &str, bool)> = meta.rewrites.iter().map(|rule| (rule.from.as_str(), rule.to.as_str(), rule.only_if_missing)).collect();
    assert_eq!(
        rules,
        [
            ("/user/new", "/index.html", true),
            ("/user/new/", "/index.html", true),
            ("/about", "/pages/about.html", false),
            ("/about/", "/pages/about.html", false),
            ("/user/:id", "/index.html", true),
            ("/user/:id/", "/index.html", true),
        ]
    );
    assert_eq!((folder.rewrites, folder.routes), (6, 4));
    // The first rule that takes a path gives the page; the client takes the route with the most literal segments.
    let take = |path: &str| meta.rewrites.iter().find(|rule| Pattern::parse(&rule.from).unwrap().matches(path).is_some()).map(|rule| rule.to.as_str());
    assert_eq!(take("/"), None, "the front page is the index file");
    assert_eq!(take("/about"), Some("/pages/about.html"));
    assert_eq!(take("/about/"), Some("/pages/about.html"), "the client drops the empty segment, so does the edge");
    assert_eq!(take("/user/new"), Some("/index.html"));
    assert_eq!(take("/user/new/"), Some("/index.html"));
    assert_eq!(take("/user/42"), Some("/index.html"));
    assert_eq!(take("/user/42/"), Some("/index.html"), "a trailing slash is the same route");
    assert_eq!(take("/user/"), None, "a parameter is a segment that is there");
    assert_eq!(take("/user/42/more"), None);
}

/// The program renders `/user/42` for itself, and any other user is answered with the page of the route.
#[test]
fn a_page_of_values_is_answered_before_the_route_it_belongs_to() {
    let desc = page_app();
    let (_, meta) = folder_meta(&desc);
    let take = |path: &str| meta.rewrites.iter().find(|rule| Pattern::parse(&rule.from).unwrap().matches(path).is_some()).map(|rule| (rule.to.as_str(), rule.only_if_missing));
    assert_eq!(take("/user/42"), Some(("/user/42/index.html", false)), "no redirect to a closing slash");
    assert_eq!(take("/user/7"), Some(("/app/route/user-id.html", true)));
    assert_eq!(take("/about"), Some(("/about/index.html", false)));
    let dir = TempDir::new("sdt-app");
    let made = package(&desc, dir.path()).unwrap();
    assert!(made.warnings.is_empty(), "{:?}", made.warnings);
    let site = dir.path().join("site");
    write_app_folder(&desc, &site, &Limits::default()).unwrap();
    let table = fs::read_to_string(site.join("app/routes.json")).unwrap();
    assert!(table.contains("\"first_paint\":\"/app/route/user-id.html\",\"pages\":[\"/user/42\"]"), "{table}");
}

/// What the author wrote stays, what the app knows is filled in, and what the app added is said.
#[test]
fn the_file_of_the_author_wins_and_the_rest_comes_from_the_app() {
    let mut desc = page_app();
    desc.site_file = Some("{ \"format\": 3, \"site\": { \"hosts\": [\"mine.example.org\"] }, \"pages\": [{ \"match\": \"/user/:id\", \"paths\": [\"/user/42\"] }] }".to_string());
    let (folder, meta) = folder_meta(&desc);
    assert_eq!((meta.site.hosts.as_slice(), meta.site.name.as_str()), (["mine.example.org".to_string()].as_slice(), "Pages"));
    assert_eq!(folder.added, ["/", "/about"]);
    assert!(meta.web.app);
    assert_eq!((meta.web.idle_controls, meta.web.icon.as_deref(), meta.web.languages.len()), (1, Some("/icon.png"), 2));
    desc.site_file = Some("{ \"format\": 3, \"pages\": [{ \"match\": \"/about\", \"render\": \"5m\" }] }".to_string());
    let dir = TempDir::new("sdt-app");
    let error = write_app_folder(&desc, &dir.path().join("site"), &Limits::default()).unwrap_err();
    assert!(error.detail.contains("pages[0].render"), "{}", error.detail);
    assert!(names(dir.path()).is_empty(), "nothing is written when the file of the author is refused");
}

/// A route may call its value as the program likes: the rule for the edge has a name of its own, and the browser's table keeps the program's.
#[test]
fn the_names_of_values_are_the_ones_of_the_program() {
    let mut desc = page_app();
    desc.routes[2].pattern = "/user/:userId".to_string();
    let (_, meta) = folder_meta(&desc);
    let take = |path: &str| meta.rewrites.iter().find(|rule| Pattern::parse(&rule.from).unwrap().matches(path).is_some()).map(|rule| rule.to.as_str());
    assert_eq!((take("/user/7"), take("/user/42")), (Some("/app/route/user-id.html"), Some("/user/42/index.html")));
    assert_eq!(meta.web.pages.iter().map(|page| page.pattern.as_str()).collect::<Vec<_>>(), ["/", "/about", "/user/:userId"]);
    assert!(routes_json(&desc).contains("\"pattern\":\"/user/:userId\",\"params\":[\"userId\"]"));
}

/// A program that has many users: the packager writes rules up to its limit, and the pages are all there.
#[test]
fn more_pages_than_rules_are_still_packaged() {
    let mut desc = page_app();
    for number in 100..1000 {
        let path = format!("/user/{number}");
        let file = format!("{path}/index.html");
        desc.files.push(AppFile { path: file.clone(), bytes: b"<!DOCTYPE html><title>U</title>".to_vec(), role: "shell".to_string(), ..AppFile::default() });
        desc.routes[2].pages.push(crate::appdesc::AppPage { path, file });
    }
    let (folder, meta) = folder_meta(&desc);
    assert_eq!(meta.rewrites.len(), folder.rewrites);
    assert!(folder.rewrites <= sitemeta::MAX_RULES, "{}", folder.rewrites);
    assert_eq!(folder.files, 906);
}

#[test]
fn a_tie_goes_to_the_route_that_was_registered_first() {
    let mut desc = tiny_app();
    desc.routes = vec![
        RouteDesc { pattern: "/:a".to_string(), layout: "layout-home".to_string(), first_paint: Some("/pages/about.html".to_string()), pages: Vec::new() },
        RouteDesc { pattern: "/x".to_string(), layout: "layout-user".to_string(), ..RouteDesc::default() },
        RouteDesc { pattern: "/y".to_string(), layout: "layout-user".to_string(), ..RouteDesc::default() },
    ];
    desc.start = "/x".to_string();
    let (_, meta) = folder_meta(&desc);
    let froms: Vec<&str> = meta.rewrites.iter().map(|rule| rule.from.as_str()).collect();
    assert_eq!(froms, ["/x", "/x/", "/y", "/y/", "/:a", "/:a/"], "more literal segments first, then the order of registration");
    let first_paint = meta.rewrites.iter().find(|rule| rule.from == "/:a").unwrap();
    assert_eq!((first_paint.to.as_str(), first_paint.only_if_missing), ("/pages/about.html", true));
}

#[test]
fn the_route_table_is_a_plain_file_of_the_site_with_the_layout_of_each_route() {
    let desc = tiny_app();
    let dir = TempDir::new("sdt-app");
    let site = dir.path().join("site");
    write_app_folder(&desc, &site, &Limits::default()).unwrap();
    let text = fs::read_to_string(site.join("app/routes.json")).unwrap();
    let home = path_with(&desc, "/az/layout/layout_home");
    let user = path_with(&desc, "/az/layout/layout_user");
    let expected = r#"{"version":1,"app":{"name":"Tiny","id":"io.example.tiny","title":"Tiny","lang":"en","theme":"light","mode":"dark"},"shell":"/index.html","start":"/","routes":[{"pattern":"/","params":[],"layout":"layout-home","layout_url":"HOME","first_paint":"/index.html"},{"pattern":"/about","params":[],"layout":"layout-home","layout_url":"HOME","first_paint":"/pages/about.html"},{"pattern":"/user/:id","params":["id"],"layout":"layout-user","layout_url":"USER","first_paint":null},{"pattern":"/user/new","params":[],"layout":"layout-home","layout_url":"HOME","first_paint":null}]}
"#;
    assert_eq!(text, expected.replace("HOME", &home).replace("USER", &user));
    assert_eq!(names(&site), ["app", "az", "azproxy.json", "index.html", "pages"]);
    assert_eq!(fs::read(site.join("index.html")).unwrap(), INDEX_HTML.as_bytes());
    assert_eq!(fs::read(site.join("pages/about.html")).unwrap(), ABOUT_HTML.as_bytes());
}

#[test]
fn the_tables_for_the_browser_name_the_shell_the_state_the_hosts_and_the_runtimes() {
    let desc = tiny_app();
    let (_, meta) = folder_meta(&desc);
    assert_eq!((meta.site.name.as_str(), meta.site.hosts.clone(), meta.site.kind), ("Tiny", vec!["tiny.test".to_string()], Kind::ClientRun));
    let client = meta.client.as_ref().unwrap();
    let app = client.app.as_ref().unwrap();
    assert_eq!((app.shell.as_str(), app.persist, app.quota_mb, app.network.clone()), ("/index.html", Persist::Idb, 0, Network::Hosts(vec!["api.tiny.test".to_string()])));
    let rows: Vec<(&str, &str, Load, Vec<String>)> = client.runtimes.iter().map(|row| (row.id.as_str(), row.src.as_str(), row.load, row.requires.clone())).collect();
    let wasm = vec!["wasm".to_string()];
    assert_eq!(
        rows,
        [
            ("azul-mini", path_with(&desc, "/az/mini").as_str(), Load::Eager, wasm.clone()),
            ("layout-home", path_with(&desc, "/az/layout/layout_home").as_str(), Load::Eager, wasm.clone()),
            ("layout-user", path_with(&desc, "/az/layout/layout_user").as_str(), Load::Idle, wasm),
        ]
    );
    assert!(client.requires.is_empty());
    assert_eq!(meta.optimize.hashed_names, sitemeta::Hashed::Detect);
}

#[test]
fn one_policy_for_every_path_hashes_the_inline_scripts_and_styles_of_all_pages_and_never_allows_inline_code() {
    let (_, meta) = folder_meta(&tiny_app());
    let rules: Vec<&str> = meta.headers.iter().map(|rule| rule.pattern.as_str()).collect();
    assert_eq!(rules, ["/*"], "the rules match the path of the request, and a deep link is answered with the shell");
    let set = &meta.headers[0].set;
    let policy = format!(
        "default-src 'none'; script-src 'self' 'wasm-unsafe-eval' {} {}; style-src 'self' {}; connect-src 'self' https://api.tiny.test wss://api.tiny.test; img-src 'self' data: blob:; font-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
        hash(b"window.az=1"),
        hash(b"window.az=2"),
        hash(b"body{margin:0}")
    );
    assert_eq!(
        set,
        &[
            ("X-Content-Type-Options".to_string(), "nosniff".to_string()),
            ("Referrer-Policy".to_string(), "same-origin".to_string()),
            ("Permissions-Policy".to_string(), "camera=(self), microphone=(), geolocation=(), payment=(), usb=(), serial=(), bluetooth=(), hid=()".to_string()),
            ("Content-Security-Policy".to_string(), policy.clone()),
        ]
    );
    assert!(!policy.contains("'unsafe-inline'") && !policy.contains("'unsafe-eval'"));
}

#[test]
fn cross_origin_isolation_is_a_requirement_and_the_edge_sends_its_two_headers() {
    let mut desc = tiny_app();
    desc.requires = vec!["cross-origin-isolation".to_string()];
    desc.permissions = vec!["microphone".to_string(), "display-capture".to_string()];
    let (_, meta) = folder_meta(&desc);
    let names: Vec<&str> = meta.headers[0].set.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["X-Content-Type-Options", "Referrer-Policy", "Permissions-Policy", "Content-Security-Policy"], "no rule repeats what the edge sends on every answer");
    let policy = &meta.headers[0].set[2].1;
    assert_eq!(policy, "camera=(), microphone=(self), geolocation=(), payment=(), usb=(), serial=(), bluetooth=(), hid=(), display-capture=(self)");
    assert_eq!(meta.client.unwrap().requires, ["cross-origin-isolation"]);
}

#[test]
fn the_app_is_packaged_as_one_signed_file_and_no_work_folder_stays() {
    let desc = tiny_app();
    let dir = TempDir::new("sdt-app");
    let keys = owner();
    let made = package_with(&desc, dir.path(), &keys, None).unwrap();
    assert_eq!(made.path, dir.path().join("Tiny.sdt"));
    assert_eq!(names(dir.path()), ["Tiny.sdt"], "the folder of the app and the part file are gone");
    let packaged = &made.packaged;
    assert_eq!((packaged.name.as_str(), packaged.hosts.clone(), packaged.kind, packaged.version, packaged.site_id), ("Tiny", vec!["tiny.test".to_string()], Kind::ClientRun, 1, SITE_ID));
    assert_eq!((packaged.files, made.routes, made.rewrites), (desc.files.len() + 2, 4, 6), "the files, routes.json and the script of the browser check");
    assert_eq!(packaged.publisher, keys.publisher());
    assert!(made.warnings.iter().all(|warning| !warning.contains("is not in the folder")), "{:?}", made.warnings);
    let source = FileSource::open(&made.path).unwrap();
    let options = OpenOptions { limits: Limits::default(), program_version: AZPROXY_VERSION.to_string(), publisher: Some(packaged.publisher) };
    let opened = sdtfile::open(&source, &options).unwrap();
    assert_eq!(opened.build_id, packaged.build_id);
    let mut seen: Vec<String> = Vec::new();
    opened.verify_all(&source, |entry, _| {
        if entry.name.starts_with("files/") {
            seen.push(entry.name.clone());
        }
        Ok(())
    })
    .unwrap();
    seen.sort();
    let mut expected: Vec<String> = desc.files.iter().map(|file| format!("files{}", file.path)).collect();
    expected.push("files/app/routes.json".to_string());
    expected.push(format!("files/{}", crate::browser_check::file_name(&crate::browser_check::script(&crate::browser_check::server_baseline()))));
    expected.sort();
    assert_eq!(seen, expected);
    assert_eq!(opened.meta.client.as_ref().unwrap().runtimes.len(), 3);
}

#[test]
fn the_other_layout_packages_with_the_same_code() {
    let desc = plain_app();
    let dir = TempDir::new("sdt-app");
    let made = package(&desc, dir.path()).unwrap();
    assert_eq!(made.path, dir.path().join("Plain.sdt"));
    let source = FileSource::open(&made.path).unwrap();
    let options = OpenOptions { limits: Limits::default(), program_version: AZPROXY_VERSION.to_string(), publisher: Some(made.packaged.publisher) };
    let opened = sdtfile::open(&source, &options).unwrap();
    let meta = &opened.meta;
    let rules: Vec<(&str, &str, bool)> = meta.rewrites.iter().map(|rule| (rule.from.as_str(), rule.to.as_str(), rule.only_if_missing)).collect();
    assert_eq!(rules, [("/", "/app.html", true)], "the shell is no index.html, so the front page is answered with it");
    let app = meta.client.as_ref().unwrap().app.as_ref().unwrap();
    assert_eq!((app.shell.as_str(), app.persist, app.network.clone()), ("/app.html", Persist::None, Network::None));
    assert_eq!(meta.client.as_ref().unwrap().runtimes.len(), 2);
    let rules: Vec<&str> = meta.headers.iter().map(|rule| rule.pattern.as_str()).collect();
    assert_eq!(rules, ["/*"]);
    let csp = &meta.headers[0].set[3].1;
    assert!(csp.starts_with("default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; connect-src 'self'; img-src"), "{csp}");
    assert_eq!(meta.headers[0].set[2].1, "camera=(), microphone=(), geolocation=(), payment=(), usb=(), serial=(), bluetooth=(), hid=()");
}

#[test]
fn the_folder_and_the_file_are_one_build_and_a_second_package_replaces_the_file_with_the_next_number() {
    let desc = tiny_app();
    let dir = TempDir::new("sdt-app");
    let keys = owner();
    let made = package_with(&desc, dir.path(), &keys, None).unwrap();
    let site = dir.path().join("site");
    write_app_folder(&desc, &site, &Limits::default()).unwrap();
    let out = dir.path().join("by-hand.sdt");
    let request = pack::Request { folder: &site, out: &out, version: None, allow: &[], now: NOW, until: None, generator: "azproxy 0.2.0", program_version: AZPROXY_VERSION, browser: None };
    let by_hand = pack::pack(&request, &mut FixedLedger { site_id: SITE_ID, highest: None }, &keys, &Limits::default(), &mut OsRng).unwrap();
    assert_eq!(by_hand.build_id, made.packaged.build_id, "azproxy package of the folder is the file that package_app writes");
    let again = package_with(&desc, dir.path(), &keys, Some(1)).unwrap();
    assert_eq!(again.packaged.version, 2);
    let source = FileSource::open(&again.path).unwrap();
    let options = OpenOptions { limits: Limits::default(), program_version: AZPROXY_VERSION.to_string(), publisher: Some(keys.publisher()) };
    assert_eq!(sdtfile::open(&source, &options).unwrap().build_id, again.packaged.build_id, "the file is the new one");
    let fixed = AppDescription { version: Some(7), ..desc };
    assert_eq!(package_with(&fixed, dir.path(), &keys, Some(1)).unwrap().packaged.version, 7);
}

#[test]
fn a_refused_app_leaves_no_file_and_no_folder() {
    let dir = TempDir::new("sdt-app");
    let mut desc = tiny_app();
    desc.hosts.clear();
    assert_eq!(package(&desc, dir.path()).unwrap_err().code, "sdt-app-host");
    assert!(names(dir.path()).is_empty());
    // The packager refuses after the folder is written: a file under a secret name. The folder of the app is removed.
    let mut desc = tiny_app();
    desc.files.push(AppFile { path: "/.env".to_string(), bytes: b"KEY=1".to_vec(), role: "data".to_string(), ..AppFile::default() });
    let error = package(&desc, dir.path()).unwrap_err();
    assert_eq!(error.code, "sdt-secret-name", "{error}");
    assert!(names(dir.path()).is_empty(), "{:?}", names(dir.path()));
}

#[test]
fn the_folder_for_the_file_is_there_and_the_folder_of_the_app_is_new() {
    let desc = tiny_app();
    let dir = TempDir::new("sdt-app");
    let request = AppRequest { out_dir: &dir.path().join("none"), now: NOW, generator: "azproxy 0.2.0" };
    let error = package_app(&desc, &request, &mut FixedLedger { site_id: SITE_ID, highest: None }, &owner(), &Limits::default(), &mut OsRng).unwrap_err();
    assert_eq!(error.code, "sdt-io");
    assert!(error.detail.contains("none is not a folder: make it first"), "{}", error.detail);
    assert!(!dir.path().join("none").exists(), "the folder is not made");
    let taken = dir.path().join("taken");
    fs::create_dir(&taken).unwrap();
    fs::write(taken.join("a.txt"), b"x").unwrap();
    let error = write_app_folder(&desc, &taken, &Limits::default()).unwrap_err();
    assert_eq!(error.code, "sdt-app-folder");
    assert!(error.detail.contains("holds files"), "{}", error.detail);
    let file = dir.path().join("file");
    fs::write(&file, b"x").unwrap();
    assert_eq!(write_app_folder(&desc, &file, &Limits::default()).unwrap_err().code, "sdt-app-folder");
    assert!(write_app_folder(&desc, &dir.path().join("empty-made"), &Limits::default()).is_ok());
    let empty = dir.path().join("empty");
    fs::create_dir(&empty).unwrap();
    assert!(write_app_folder(&desc, &empty, &Limits::default()).is_ok(), "an empty folder is taken");
}

#[test]
fn a_page_with_too_many_inline_scripts_and_a_policy_over_a_header_are_refused_with_the_number() {
    let mut desc = tiny_app();
    let scripts: String = (0..=MAX_INLINE).map(|number| format!("<script>run({number})</script>")).collect();
    desc.files[0].bytes = format!("<html><body>{scripts}</body></html>").into_bytes();
    let dir = TempDir::new("sdt-app");
    let error = write_app_folder(&desc, &dir.path().join("site"), &Limits::default()).unwrap_err();
    assert_eq!(error.code, "sdt-app-shell");
    assert!(error.detail.contains("holds 17 inline scripts and 0 inline styles, and the most is 16 of each"), "{}", error.detail);
    let mut desc = tiny_app();
    desc.network = (0..32).map(|number| format!("{}{number}.example.org", "h".repeat(50))).collect();
    let error = write_app_folder(&desc, &dir.path().join("site2"), &Limits::default()).unwrap_err();
    assert_eq!(error.code, "sdt-app-network");
    assert!(error.detail.contains("a header is at most 4096"), "{}", error.detail);
}
