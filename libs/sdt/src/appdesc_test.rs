//! The description of a web-lifted app: the names that carry a content hash, and what is refused. Two handwritten apps with different
//! layouts stand for the output of the lifter; no check names a file of today's lift.

use super::*;

pub(crate) const INDEX_HTML: &str = "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Tiny</title><style>body{margin:0}</style></head><body><script>window.az=1</script><script src=\"/az/loader.js\"></script><script type=\"application/json\" id=\"az-hydrate\">{\"a\":1}</script></body></html>\n";
pub(crate) const ABOUT_HTML: &str = "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>About</title></head><body><script>window.az=2</script></body></html>\n";

fn wasm(extra: &[u8]) -> Vec<u8> {
    let mut bytes = b"\0asm\x01\0\0\0".to_vec();
    bytes.extend_from_slice(extra);
    bytes
}

fn hashed(stem: &str, ext: &str, bytes: Vec<u8>, role: &str) -> AppFile {
    AppFile { path: content_name(stem, &bytes, ext), bytes, role: role.to_string(), hashed: true, framework: stem.starts_with(FRAMEWORK_DIR) }
}

fn plain(path: &str, bytes: &[u8], role: &str) -> AppFile {
    AppFile { path: path.to_string(), bytes: bytes.to_vec(), role: role.to_string(), ..AppFile::default() }
}

fn runtime(id: &str, file: &AppFile, load: &str) -> RuntimeDesc {
    RuntimeDesc { id: id.to_string(), src: file.path.clone(), load: load.to_string(), requires: vec!["wasm".to_string()] }
}

/// The first app: a loader, an engine, two layout modules, a shard, a callback, two pages, four routes.
pub(crate) fn tiny_app() -> AppDescription {
    let mini = hashed("/az/mini", "wasm", wasm(b"m"), "runtime");
    let home = hashed("/az/layout/layout_home", "wasm", wasm(b"h"), "layout");
    let user = hashed("/az/layout/layout_user", "wasm", wasm(b"u"), "layout");
    let runtimes = vec![runtime("azul-mini", &mini, "eager"), runtime("layout-home", &home, "eager"), runtime("layout-user", &user, "idle")];
    let route = |pattern: &str, layout: &str, first_paint: Option<&str>| RouteDesc { pattern: pattern.to_string(), layout: layout.to_string(), first_paint: first_paint.map(str::to_string), pages: Vec::new() };
    AppDescription {
        name: "Tiny".to_string(),
        app_id: "io.example.tiny".to_string(),
        hosts: vec!["tiny.test".to_string()],
        title: "Tiny".to_string(),
        lang: "en".to_string(),
        theme: "light".to_string(),
        mode: "dark".to_string(),
        version: None,
        start: "/".to_string(),
        shell: "/index.html".to_string(),
        routes: vec![
            route("/", "layout-home", Some("/index.html")),
            route("/about", "layout-home", Some("/pages/about.html")),
            route("/user/:id", "layout-user", None),
            route("/user/new", "layout-home", None),
        ],
        files: vec![
            plain("/index.html", INDEX_HTML.as_bytes(), "shell"),
            plain("/pages/about.html", ABOUT_HTML.as_bytes(), "shell"),
            plain("/az/loader.js", b"console.log(1);\n", "loader"),
            mini,
            home,
            user,
            hashed("/az/fn/draw", "wasm", wasm(b"s"), "shard"),
            hashed("/az/cb/on_click", "wasm", wasm(b"c"), "callback"),
            plain("/az/manifest.json", b"{\"mini\":1}\n", "manifest"),
            plain("/az/fallback.ttf", b"ttf", "font"),
        ],
        runtimes,
        persist: "idb".to_string(),
        quota_mb: 0,
        network: vec!["api.tiny.test".to_string()],
        permissions: vec!["camera".to_string()],
        requires: Vec::new(),
        icon: None,
        languages: vec!["en".to_string()],
        idle_controls: Vec::new(),
        site_file: None,
    }
}

/// The second app has another layout: no loader, no shard, one layout module and the engine, a font and an icon, one route without a
/// pre-rendered page, a shell that is no `index.html`, no state kept, no host to fetch from.
pub(crate) fn plain_app() -> AppDescription {
    let core = hashed("/engine/core", "wasm", wasm(b"core"), "runtime");
    let main = hashed("/engine/main-layout", "wasm", wasm(b"main"), "layout");
    let runtimes = vec![runtime("core", &core, "eager"), runtime("main", &main, "eager")];
    AppDescription {
        name: "Plain".to_string(),
        hosts: vec!["plain.test".to_string()],
        title: "Plain".to_string(),
        lang: "de".to_string(),
        start: "/".to_string(),
        shell: "/app.html".to_string(),
        routes: vec![RouteDesc { pattern: "/".to_string(), layout: "main".to_string(), ..RouteDesc::default() }],
        files: vec![
            plain("/app.html", b"<!DOCTYPE html><html lang=\"de\"><head><title>Plain</title></head><body><script src=\"/engine/boot.js\"></script></body></html>\n", "shell"),
            plain("/engine/boot.js", b"boot();\n", "loader"),
            core,
            main,
            plain("/fonts/inter.woff2", b"wOF2", "font"),
            plain("/icon.png", b"\x89PNG", "icon"),
        ],
        runtimes,
        persist: "none".to_string(),
        ..AppDescription::default()
    }
}

fn refused(mutate: impl FnOnce(&mut AppDescription)) -> SdtError {
    let mut desc = tiny_app();
    mutate(&mut desc);
    validate(&desc, &Limits::default()).unwrap_err()
}

fn says(error: &SdtError, code: &str, part: &str) {
    assert_eq!(error.code, code, "{error}");
    assert!(error.detail.contains(part), "{} does not contain {part}", error.detail);
}

#[test]
fn the_two_handwritten_apps_pass_the_checks() {
    validate(&tiny_app(), &Limits::default()).unwrap();
    validate(&plain_app(), &Limits::default()).unwrap();
}

#[test]
fn a_content_name_carries_the_hash_of_its_bytes_and_the_edge_takes_it_as_hashed() {
    assert_eq!(content_name("/a", b"abc", "js"), "/a.ba7816bf8f01cfea.js", "the first 16 digits of the SHA-256");
    assert_ne!(content_name("/a", b"abc", "js"), content_name("/a", b"abd", "js"));
    assert_eq!(content_name("/a", b"abc", "js"), content_name("/a", b"abc", "js"));
    for number in 0u32..400 {
        let name = content_name("/az/cb/x", &number.to_le_bytes(), "wasm");
        assert!(is_hashed_name(&name), "{name}");
        let token = hash_token(&number.to_le_bytes());
        assert!((16..=40).contains(&token.len()) && token.bytes().any(|b| b.is_ascii_digit()) && token.bytes().any(|b| b.is_ascii_lowercase()), "{token}");
    }
}

#[test]
fn a_name_is_the_one_of_its_content_or_the_file_is_refused() {
    let error = refused(|desc| desc.files[3].path = "/az/mini.0123456789abcdef.wasm".to_string());
    let expected = content_name("/az/mini", &wasm(b"m"), "wasm");
    says(&error, "sdt-app-hash", &format!("the file /az/mini.0123456789abcdef.wasm is declared hashed and its name is not the one of its content: name it {expected}"));
    let error = refused(|desc| desc.files[2].path = "/az/loader.3f9c1e2a7b4d6e80.js".to_string());
    says(&error, "sdt-app-hash", "the name of /az/loader.3f9c1e2a7b4d6e80.js looks like a name with a content hash");
    says(&error, "sdt-app-hash", "and the edge would send the file as immutable");
    let error = refused(|desc| desc.files[3].hashed = false);
    says(&error, "sdt-app-hash", "declare it hashed");
    let error = refused(|desc| desc.files[3].bytes.push(1));
    says(&error, "sdt-app-hash", "declared hashed and its name is not the one of its content");
    // A file with no extension cannot carry a hash name.
    let error = refused(|desc| {
        desc.files[2] = AppFile { path: "/az/loader".to_string(), bytes: b"x".to_vec(), role: "loader".to_string(), hashed: true, ..AppFile::default() };
    });
    says(&error, "sdt-app-hash", "name it /az/loader.");
}

/// What the program writes without a lifter: pages, one style file of Azul, one of the app, no runtime.
pub(crate) fn page_app() -> AppDescription {
    let base = hashed("/az/fw/base", "css", b".az{all:unset}".to_vec(), "data");
    let page = |path: &str, text: &str| plain(path, format!("<!DOCTYPE html><html lang=\"en\"><head><title>P</title><link rel=\"stylesheet\" href=\"{}\"></head><body>{text}</body></html>", base.path).as_bytes(), "shell");
    let route = |pattern: &str, first_paint: &str| RouteDesc { pattern: pattern.to_string(), first_paint: Some(first_paint.to_string()), ..RouteDesc::default() };
    let user = RouteDesc { pages: vec![AppPage { path: "/user/42".to_string(), file: "/user/42/index.html".to_string() }], ..route("/user/:id", "/app/route/user-id.html") };
    AppDescription {
        name: "Pages".to_string(),
        hosts: vec!["pages.test".to_string()],
        title: "Pages".to_string(),
        lang: "en".to_string(),
        start: "/".to_string(),
        shell: "/index.html".to_string(),
        routes: vec![route("/", "/index.html"), route("/about", "/about/index.html"), user],
        files: vec![page("/index.html", "home"), page("/about/index.html", "about"), page("/app/route/user-id.html", "User"), page("/user/42/index.html", "User 42"), base.clone(), plain("/icon.png", b"\x89PNG", "icon")],
        persist: "none".to_string(),
        icon: Some("/icon.png".to_string()),
        languages: vec!["en".to_string(), "de".to_string()],
        idle_controls: vec![IdleControl { route: "/".to_string(), control: "button \"Save\"".to_string(), callback: "on_save".to_string() }],
        ..AppDescription::default()
    }
}

#[test]
fn an_app_without_a_lifter_is_pages_and_its_idle_controls_are_no_refusal() {
    assert_eq!(validate(&page_app(), &Limits::default()), Ok(()));
    let mut desc = page_app();
    desc.routes[0].layout = "home".to_string();
    says(&validate(&desc, &Limits::default()).unwrap_err(), "sdt-app-route", "names the layout \"home\", which is no runtime id");
}

#[test]
fn a_page_of_values_is_an_address_of_its_route_once_with_a_file() {
    let refused = |mutate: &dyn Fn(&mut RouteDesc)| {
        let mut desc = page_app();
        mutate(&mut desc.routes[2]);
        validate(&desc, &Limits::default()).unwrap_err()
    };
    says(&refused(&|route| route.pages[0].path = "/about".to_string()), "sdt-app-route", "/about is no address of the route /user/:id");
    says(&refused(&|route| route.pages[0].path = "/user/:id".to_string()), "sdt-app-route", "is no address");
    says(&refused(&|route| route.pages.push(route.pages[0].clone())), "sdt-app-route", "given twice");
    says(&refused(&|route| route.pages[0].file = "/none.html".to_string()), "sdt-app-route", "/none.html");
}

/// A visitor who has the framework keeps it over the versions of the app, so it is never mixed with the files of the app.
#[test]
fn the_files_of_the_framework_have_a_folder_of_their_own() {
    let refused = |mutate: &dyn Fn(&mut AppFile)| {
        let mut desc = page_app();
        mutate(&mut desc.files[4]);
        validate(&desc, &Limits::default()).unwrap_err()
    };
    says(&refused(&|file| file.framework = false), "sdt-app-hash", "/az/fw/");
    says(&refused(&|file| file.path = content_name("/az/css/base", &file.bytes, "css")), "sdt-app-hash", "/az/fw/");
    says(&refused(&|file| (file.path, file.hashed) = ("/az/fw/base.css".to_string(), false)), "sdt-app-hash", "/az/fw/");
    let mut desc = page_app();
    desc.icon = Some("/index.html".to_string());
    says(&validate(&desc, &Limits::default()).unwrap_err(), "sdt-app-icon", "/index.html");
}

#[test]
fn a_role_that_is_unknown_is_refused_with_the_roles() {
    let error = refused(|desc| desc.files.push(plain("/az/x.bin", b"x", "plugin")));
    assert_eq!(error.code, "sdt-app-role");
    assert_eq!(error.detail, "Tiny: the file /az/x.bin has the role \"plugin\", and the roles are shell, loader, runtime, layout, callback, shard, image, font, icon, manifest and data");
}

#[test]
fn the_names_hosts_and_texts_of_an_app_are_checked() {
    says(&refused(|desc| desc.name = "Az Meet".to_string()), "sdt-app-name", "1 to 64 letters, digits, - and _");
    says(&refused(|desc| desc.name = String::new()), "sdt-app-name", "the name \"\"");
    says(&refused(|desc| desc.hosts.clear()), "sdt-app-host", "0 hosts are named and an app has 1 to 8");
    says(&refused(|desc| desc.hosts = vec!["Tiny.test".to_string()]), "sdt-app-host", "is no host name");
    says(&refused(|desc| desc.hosts = vec!["a.test".to_string(), "a.test".to_string()]), "sdt-app-host", "named twice");
    says(&refused(|desc| desc.mode = "sepia".to_string()), "sdt-app-text", "mode is light, dark or empty");
    says(&refused(|desc| desc.title = "a\nb".to_string()), "sdt-app-text", "title is text");
    says(&refused(|desc| desc.persist = "disk".to_string()), "sdt-app-persist", "opfs, idb and none");
    says(&refused(|desc| { desc.persist = "none".to_string(); desc.quota_mb = 5; }), "sdt-app-persist", "quota_mb is 5");
    says(&refused(|desc| desc.quota_mb = u64::MAX), "sdt-app-persist", "quota_mb is 18446744073709551615");
    says(&refused(|desc| desc.network = vec!["https://x.test".to_string()]), "sdt-app-network", "no plain host name");
    says(&refused(|desc| desc.permissions = vec!["teleport".to_string()]), "sdt-app-permission", "none of camera, microphone");
    says(&refused(|desc| desc.requires = vec!["gpu".to_string()]), "sdt-app-requires", "none of own-service-worker");
    says(&refused(|desc| desc.persist = "opfs".to_string()), "sdt-app-requires", "list \"opfs\"");
    says(&refused(|desc| desc.runtimes[0].requires = vec!["opfs".to_string()]), "sdt-app-requires", "the runtime azul-mini requires \"opfs\"");
}

#[test]
fn the_paths_of_the_files_are_plain_and_unique() {
    for bad in ["az/x.js", "/az//x.js", "/az/../x.js", "/az/./x.js", "/az/x y.js", "/az/\"x\".js", "/az/", "/azproxy.json", "/azproxy.schema.json", "/sdt.toml", "/sdt.sig", "/app/routes.json", "/az/back\\slash.js"] {
        let error = refused(|desc| desc.files.push(plain(bad, b"x", "data")));
        assert_eq!(error.code, "sdt-app-path", "{bad}: {error}");
    }
    says(&refused(|desc| desc.files.push(plain("/AZ/LOADER.js", b"x", "data"))), "sdt-app-path", "given twice");
    says(&refused(|desc| desc.files.push(plain("/az/loader.js/inner.js", b"x", "data"))), "sdt-app-path", "/az/loader.js is a file and a folder");
    let long = format!("/{}", "a".repeat(2100));
    says(&refused(|desc| desc.files.push(plain(&long, b"x", "data"))), "sdt-app-path", "cannot be in a page");
}

#[test]
fn the_shell_is_a_page_of_the_files() {
    says(&refused(|desc| desc.shell = "/missing.html".to_string()), "sdt-app-shell", "is not one of the files");
    says(&refused(|desc| desc.shell = "/az/loader.js".to_string()), "sdt-app-shell", "has the role \"loader\"");
}

#[test]
fn a_runtime_row_names_a_module_that_is_there() {
    says(&refused(|desc| desc.runtimes[1].src = "/az/none.wasm".to_string()), "sdt-app-runtime", "which is not one of the files");
    says(&refused(|desc| desc.runtimes[1].src = "/az/loader.js".to_string()), "sdt-app-runtime", "has the role \"loader\"");
    says(&refused(|desc| desc.runtimes[1].id = "azul-mini".to_string()), "sdt-app-runtime", "given twice");
    says(&refused(|desc| desc.runtimes[1].id = "layout home".to_string()), "sdt-app-runtime", "1 to 64 letters, digits");
    says(&refused(|desc| desc.runtimes[1].load = "never".to_string()), "sdt-app-runtime", "eager, idle, visible and interaction");
    says(&refused(|desc| desc.runtimes[1].requires = vec!["gpu".to_string()]), "sdt-app-runtime", "requires \"gpu\"");
    let rows: Vec<RuntimeDesc> = (0..65).map(|number| RuntimeDesc { id: format!("r{number}"), ..tiny_app().runtimes[0].clone() }).collect();
    says(&refused(|desc| desc.runtimes = rows), "sdt-app-runtime", "65 runtime rows");
}

#[test]
fn the_routes_are_paths_with_names_that_name_a_layout_and_a_start() {
    says(&refused(|desc| desc.routes.clear()), "sdt-app-route", "0 routes are given");
    says(&refused(|desc| desc.routes[2].pattern = "user".to_string()), "sdt-app-route", "starting with /");
    says(&refused(|desc| desc.routes[2].pattern = "/user/*".to_string()), "sdt-app-route", "is a path of letters, digits");
    says(&refused(|desc| desc.routes[2].pattern = "/user//:id".to_string()), "sdt-app-route", "has an empty segment");
    assert!(refused_ok(|desc| desc.routes[2].pattern = "/user/:Id/:post-id".to_string()), "the names that Azul's routes know");
    for (pattern, why) in [("/user/:", "a name is 1 to 32"), ("/user/:1d", "a name is 1 to 32"), ("/user/:id/:id", "twice")] {
        says(&refused(|desc| desc.routes[2].pattern = pattern.to_string()), "sdt-app-route", why);
    }
    says(&refused(|desc| desc.routes[3].pattern = "/user/:name".to_string()), "sdt-app-route", "takes the same paths as an earlier route");
    says(&refused(|desc| desc.routes[1].pattern = "/".to_string()), "sdt-app-route", "takes the same paths as an earlier route");
    says(&refused(|desc| desc.routes[2].layout = "layout-none".to_string()), "sdt-app-route", "names the layout \"layout-none\", which is no runtime id");
    says(&refused(|desc| desc.routes[1].first_paint = Some("/pages/none.html".to_string())), "sdt-app-route", "which is not one of the files");
    says(&refused(|desc| desc.routes[1].first_paint = Some("/az/loader.js".to_string())), "sdt-app-route", "pre-rendered page has the role \"shell\"");
    says(&refused(|desc| desc.start = "/nowhere".to_string()), "sdt-app-route", "the start route \"/nowhere\"");
    let ok = refused_ok(|desc| desc.start = "/user/42".to_string());
    assert!(ok, "a start that one of the routes takes is fine");
}

fn refused_ok(mutate: impl FnOnce(&mut AppDescription)) -> bool {
    let mut desc = tiny_app();
    mutate(&mut desc);
    validate(&desc, &Limits::default()).is_ok()
}

#[test]
fn literal_segments_count_the_parts_of_a_route_that_are_no_parameter() {
    assert_eq!(literal_segments("/"), 0);
    assert_eq!(literal_segments("/user/:id"), 1);
    assert_eq!(literal_segments("/user/new"), 2);
    assert_eq!(literal_segments("/:a/:b"), 0);
    assert_eq!(literal_segments("/a/:x/b"), 2);
}
