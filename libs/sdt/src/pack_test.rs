use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    keys::OwnerKeys,
    sitemeta::{self, Mode, Options},
    suite::Suite,
    templates,
    text::hex,
    zip,
};

const NOW: u64 = 1_800_000_000;
const SITE_ID: [u8; 16] = [7; 16];

fn owner() -> OwnerKeys {
    OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap()
}

fn put(root: &Path, name: &str, text: &str) {
    put_bytes(root, name, text.as_bytes());
}

fn put_bytes(root: &Path, name: &str, bytes: &[u8]) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn write_template(dir: &Path, name: &str) {
    for (path, text) in templates::render(templates::find(name).unwrap(), "docs", None) {
        put(dir, &path, &text);
    }
}

/// The WordPress template with the files that the downloads of its `Next:` lines put there.
fn wordpress(dir: &Path) {
    write_template(dir, "wordpress");
    put(dir, "app/wp-includes/version.php", "<?php $wp_version = '7.2';");
    put(dir, "app/wp-content/db.php", "<?php // drop-in");
    put(dir, "app/wp-cron.php", "<?php // cron");
    put(dir, "app/index.php", "<?php require __DIR__ . '/wp-blog-header.php';");
}

/// The `azproxy.json` of a site that is written with tables here, because it is shorter.
fn site(dir: &Path, tables: &str) {
    put(dir, sitefile::FILE, &sitefile::json_of_signed(tables).unwrap());
}

/// The smallest site that a site file may be, with `extra` added.
fn minimal(extra: &str) -> String {
    format!("format = 2\n[site]\nname = \"T\"\nhosts = [\"t.example.org\"]\nkind = \"static\"\n{extra}\n")
}

struct Setup {
    version: Option<u64>,
    highest: Option<u64>,
    allow: Vec<String>,
    limits: Limits,
}

impl Default for Setup {
    fn default() -> Setup {
        Setup { version: None, highest: None, allow: Vec::new(), limits: Limits::default() }
    }
}

fn run_until(folder: &Path, out: &Path, until: Option<u64>) -> Result<Packaged> {
    let setup = Setup::default();
    let request = Request { folder, out, version: setup.version, allow: &setup.allow, now: NOW, until, generator: "azproxy 0.3.0", program_version: crate::pack::AZPROXY_VERSION, browser: None };
    pack(&request, &mut FixedLedger { site_id: SITE_ID, highest: setup.highest }, &owner(), &setup.limits, &mut OsRng)
}

fn run_with(folder: &Path, out: &Path, setup: &Setup) -> Result<Packaged> {
    let request = Request { folder, out, version: setup.version, allow: &setup.allow, now: NOW, until: None, generator: "azproxy 0.3.0", program_version: crate::pack::AZPROXY_VERSION, browser: None };
    pack(&request, &mut FixedLedger { site_id: SITE_ID, highest: setup.highest }, &owner(), &setup.limits, &mut OsRng)
}

fn run(folder: &Path, out: &Path) -> Result<Packaged> {
    run_with(folder, out, &Setup::default())
}

fn names(dir: &Path) -> Vec<String> {
    let mut found: Vec<String> = fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    found.sort();
    found
}

fn open(out: &Path, made: &Packaged) -> (FileSource, sdtfile::SdtFile) {
    let source = FileSource::open(out).unwrap();
    let options = OpenOptions { limits: Limits::default(), program_version: crate::pack::AZPROXY_VERSION.to_string(), publisher: Some(made.publisher) };
    let opened = sdtfile::open(&source, &options).unwrap();
    (source, opened)
}

fn fails(result: Result<Packaged>, code: &str, part: &str) -> SdtError {
    let error = result.unwrap_err();
    assert_eq!(error.code, code, "{error}");
    assert!(error.detail.contains(part), "{error}");
    error
}

#[test]
fn the_static_template_packages_and_the_file_reads_back_as_signed() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    write_template(dir.path(), "static");
    let out = out_dir.path().join("docs.sdt");
    let made = run(dir.path(), &out).unwrap();
    assert_eq!((made.name.as_str(), made.hosts.clone(), made.kind, made.version, made.site_id), ("docs", vec!["docs.example.org".to_string()], Kind::Static, 1, SITE_ID));
    assert_eq!(made.files, 4, "azproxy.json is the description, not a file of the site; the script of the browser check is one");
    assert_eq!(made.variants, 0, "the files are under 512 bytes");
    assert!(made.warnings.iter().any(|warning| warning.contains("docs.example.org is the example host of the templates")), "{:?}", made.warnings);
    assert_eq!(names(out_dir.path()), ["docs.sdt"], "no part file stays");
    assert_eq!(made.size, fs::metadata(&out).unwrap().len());
    let (source, opened) = open(&out, &made);
    let generated = opened.meta.generated.as_ref().unwrap();
    assert_eq!((generated.version, generated.built_at, generated.site_id.as_str()), (1, NOW, hex(&SITE_ID).as_str()));
    assert_eq!(opened.index.entries.len(), 2 + 4);
    assert_eq!(opened.build_id, made.build_id);
    let mut seen = Vec::new();
    opened.verify_all(&source, |entry, bytes| {
        seen.push((entry.name.clone(), bytes.len()));
        Ok(())
    }).unwrap();
    let check = format!("files/{}", browser_check::file_name(&browser_check::script(&browser_check::server_baseline())));
    assert_eq!(seen.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["files/404.html", "files/assets/site.css", check.as_str(), "files/index.html"]);
}

#[test]
fn the_text_that_is_signed_says_what_azproxy_json_says_and_then_come_the_generated_tables() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    write_template(dir.path(), "static");
    let out = out_dir.path().join("docs.sdt");
    let made = run(dir.path(), &out).unwrap();
    let (_, opened) = open(&out, &made);
    let authored = sitefile::parse(&fs::read_to_string(dir.path().join(sitefile::FILE)).unwrap(), crate::pack::AZPROXY_VERSION).unwrap().signed;
    let text = String::from_utf8(opened.meta_bytes.clone()).unwrap();
    assert!(text.starts_with(&authored));
    assert!(text[authored.len()..].starts_with(sitemeta::MARKER), "{text}");
    assert!(opened.index.find("files/azproxy.json").is_none(), "the site file is no file of the site");
}

#[test]
fn the_version_counts_up_from_the_highest_that_is_known() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    write_template(dir.path(), "static");
    let out = out_dir.path().join("docs.sdt");
    assert_eq!(run_with(dir.path(), &out, &Setup::default()).unwrap().version, 1);
    assert_eq!(run_with(dir.path(), &out, &Setup { highest: Some(3), ..Setup::default() }).unwrap().version, 4);
    assert_eq!(run_with(dir.path(), &out, &Setup { highest: Some(3), version: Some(9), ..Setup::default() }).unwrap().version, 9);
}

#[test]
fn a_version_that_does_not_rise_is_refused_and_leaves_the_old_file_alone() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    write_template(dir.path(), "static");
    let out = out_dir.path().join("docs.sdt");
    fs::write(&out, b"old file").unwrap();
    let error = run_with(dir.path(), &out, &Setup { highest: Some(7), version: Some(7), ..Setup::default() }).unwrap_err();
    assert_eq!(error.code, "sdt-pack-version");
    assert_eq!(error.detail, "version 7 is the highest build of docs.example.org on this computer; this build is 7 again: package without --version, or give a number above 7");
    let error = run_with(dir.path(), &out, &Setup { highest: Some(7), version: Some(2), ..Setup::default() }).unwrap_err();
    assert!(error.detail.contains("; this build is 2: package without --version"), "{error}");
    assert_eq!(fs::read(&out).unwrap(), b"old file");
    assert_eq!(names(out_dir.path()), ["docs.sdt"]);
}

#[test]
fn a_folder_that_is_none_or_has_no_site_file_says_how_to_make_one() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    let out = out_dir.path().join("x.sdt");
    let error = run(&dir.path().join("nope"), &out).unwrap_err();
    assert_eq!(error.code, "sdt-pack-folder");
    assert!(error.detail.contains("is not a folder that can be read: give the folder that holds azproxy.json, or make one: azproxy template init static nope"), "{error}");
    put(dir.path(), "afile", "x");
    let error = run(&dir.path().join("afile"), &out).unwrap_err();
    assert!(error.detail.contains("afile is not a folder") || error.detail.contains("/afile is not a folder"), "{error}");
    let docs = dir.path().join("docs");
    fs::create_dir_all(&docs).unwrap();
    let error = run(&docs, &out).unwrap_err();
    assert_eq!(error.code, "sdt-pack-folder");
    assert!(error.detail.ends_with("has no azproxy.json: azproxy template init static docs writes one"), "{error}");
    assert!(!out.exists());
}

#[test]
fn a_wrong_key_is_refused_with_its_line_and_path_before_a_file_is_written() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    site(dir.path(), &minimal("[[cache]]\nmatch = \"/a\"\nttl_s = \"1h\"\n"));
    put(dir.path(), "index.html", "x");
    let error = run(dir.path(), &out_dir.path().join("x.sdt")).unwrap_err();
    assert_eq!(error.code, "sdt-toml-key");
    assert!(error.detail.starts_with("azproxy.json line 4, cache[0].ttl_s: the key ttl_s is not known here; the nearest is ttl"), "{error}");
    assert!(names(out_dir.path()).is_empty());
}

#[test]
fn a_site_without_the_root_folder_lists_the_folders_that_are_there() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    site(dir.path(), &minimal("[package]\nroot = \"dist\"\n"));
    put(dir.path(), "build/index.html", "x");
    let error = run(dir.path(), &out_dir.path().join("x.sdt")).unwrap_err();
    assert_eq!(error.code, "sdt-pack-root");
    assert!(error.detail.contains("root \"dist\" does not exist") && error.detail.contains("the folders here are build"), "{error}");
}

#[test]
fn a_root_without_an_index_names_the_folders_that_have_one() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    site(dir.path(), &minimal("[package]\nroot = \"dist\"\n"));
    put(dir.path(), "dist/my-app/browser/index.html", "x");
    put(dir.path(), "dist/a.txt", "x");
    let error = run(dir.path(), &out_dir.path().join("x.sdt")).unwrap_err();
    assert_eq!(error.code, "sdt-pack-index");
    assert_eq!(error.detail, "root \"dist\" has no index.html; the folders that have one: dist/my-app/browser (set root to it)");
    fs::remove_file(dir.path().join("dist/my-app/browser/index.html")).unwrap();
    let error = run(dir.path(), &out_dir.path().join("x.sdt")).unwrap_err();
    assert!(error.detail.contains("no folder under it has one: build the site first"), "{error}");
}

#[test]
fn a_single_page_app_with_a_rewrite_packages_and_a_rewrite_to_a_missing_file_does_not() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    write_template(dir.path(), "spa");
    put(dir.path(), "dist/index.html", "<a href=\"/anything\">x</a>");
    put(dir.path(), "dist/assets/index-B3xK9aZq.js", "console.log(1)");
    let made = run(dir.path(), &out_dir.path().join("x.sdt")).unwrap();
    assert_eq!(made.files, 2);
    assert!(!made.warnings.iter().any(|warning| warning.contains("is not in the folder")), "a rewrite of /* finds every path: {:?}", made.warnings);
    fs::remove_file(dir.path().join("dist/index.html")).unwrap();
    put(dir.path(), "dist/home.html", "x");
    site(dir.path(), &minimal("[package]\nroot = \"dist\"\n[routes]\nindex = [\"home.html\"]\n[[rewrite]]\nfrom = \"/*\"\nto = \"/app.html\"\n"));
    let error = run(dir.path(), &out_dir.path().join("x.sdt")).unwrap_err();
    assert_eq!(error.code, "sdt-pack-file");
    assert!(error.detail.starts_with("azproxy.json rewrites[0]: the target /app.html is not in the folder (it would be dist/app.html)"), "{error}");
}

#[test]
fn rules_for_the_same_paths_are_a_choice_and_one_target_that_is_there_is_enough() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    let out = out_dir.path().join("x.sdt");
    let rule = |from: &str, to: &str, more: &str| format!("[[rewrite]]\nfrom = \"{from}\"\nto = \"{to}\"\n{more}");
    put(dir.path(), "index.html", "x");
    site(dir.path(), &minimal(&[rule("/*", "/shell.html", ""), rule("/*", "/index.html", "")].concat()));
    run(dir.path(), &out).unwrap();
    put(dir.path(), "shell.html", "x");
    run(dir.path(), &out).unwrap();
    site(dir.path(), &minimal(&[rule("/*", "/a.html", ""), rule("/*", "/b.html", "")].concat()));
    fails(run(dir.path(), &out), "sdt-pack-file", "azproxy.json rewrites[0]: the target /a.html is not in the folder");
    site(dir.path(), &minimal(&[rule("/app/*", "/a.html", ""), rule("/*", "/index.html", "")].concat()));
    fails(run(dir.path(), &out), "sdt-pack-file", "azproxy.json rewrites[0]: the target /a.html is not in the folder");
    site(dir.path(), &minimal(&[rule("/*", "/a.html", "only_if_missing = false\n"), rule("/*", "/index.html", "")].concat()));
    fails(run(dir.path(), &out), "sdt-pack-file", "azproxy.json rewrites[0]: the target /a.html is not in the folder");
    site(dir.path(), &minimal(&[rule("/*", "/*.html", ""), rule("/*", "/a.html", "")].concat()));
    fails(run(dir.path(), &out), "sdt-pack-file", "azproxy.json rewrites[1]: the target /a.html is not in the folder");
}

#[test]
fn the_templates_of_next_and_svelte_find_the_page_beside_its_name_and_warn_of_a_link_to_none() {
    for (name, root) in [("next", "out"), ("svelte", "build")] {
        let dir = TempDir::new("sdt-pack");
        let out_dir = TempDir::new("sdt-pack-out");
        write_template(dir.path(), name);
        put(dir.path(), &format!("{root}/index.html"), "<a href=\"/about\">a</a>\n<a href=\"/docs/start\">d</a>\n<a href=\"/gone\">g</a>\n");
        put(dir.path(), &format!("{root}/about.html"), "x");
        put(dir.path(), &format!("{root}/docs/start.html"), "x");
        put(dir.path(), &format!("{root}/404.html"), "x");
        let made = run(dir.path(), &out_dir.path().join("x.sdt")).unwrap_or_else(|error| panic!("{name}: {error}"));
        let broken: Vec<&String> = made.warnings.iter().filter(|warning| warning.contains("is not in the folder")).collect();
        assert_eq!(broken.len(), 1, "{name}: {:?}", made.warnings);
        assert!(broken[0].ends_with("index.html line 3: /gone is not in the folder"), "{name}: {broken:?}");
    }
}

#[test]
fn the_templates_of_remix_and_angular_take_a_build_with_and_without_the_page_of_the_browser() {
    // The names of what the build writes, by its settings: a page of the browser alone, both, or no start page that is written before.
    let builds: [(&str, &str, &[&str]); 5] = [
        ("remix", "build/client", &["index.html"]),
        ("remix", "build/client", &["index.html", "__spa-fallback.html"]),
        ("angular", "dist/APP/browser", &["index.html"]),
        ("angular", "dist/APP/browser", &["index.html", "index.csr.html"]),
        ("angular", "dist/APP/browser", &["index.csr.html"]),
    ];
    for (name, root, files) in builds {
        let dir = TempDir::new("sdt-pack");
        let out_dir = TempDir::new("sdt-pack-out");
        write_template(dir.path(), name);
        for file in files {
            put(dir.path(), &format!("{root}/{file}"), "<a href=\"/a/page/of/the/browser\">x</a>");
        }
        let made = run(dir.path(), &out_dir.path().join("x.sdt")).unwrap_or_else(|error| panic!("{name} {files:?}: {error}"));
        assert_eq!(made.files, files.len(), "{name} {files:?}");
        assert!(!made.warnings.iter().any(|warning| warning.contains("is not in the folder")), "{name} {files:?}: {:?}", made.warnings);
    }
}

#[test]
fn the_page_of_a_single_page_app_answers_no_link_to_a_file() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    write_template(dir.path(), "spa");
    put(dir.path(), "dist/index.html", "<a href=\"/users/7\">u</a>\n<script src=\"/assets/gone.js\"></script>\n");
    let made = run(dir.path(), &out_dir.path().join("x.sdt")).unwrap();
    let broken: Vec<&String> = made.warnings.iter().filter(|warning| warning.contains("is not in the folder")).collect();
    assert_eq!(broken, ["dist/index.html line 2: /assets/gone.js is not in the folder"], "{:?}", made.warnings);
    // The same with the folder as the target: its index is a page as well.
    let text = fs::read_to_string(dir.path().join("azproxy.json")).unwrap();
    put(dir.path(), "azproxy.json", &text.replace("\"to\": \"/index.html\"", "\"to\": \"/\""));
    let made = run(dir.path(), &out_dir.path().join("y.sdt")).unwrap();
    assert_eq!(made.warnings.iter().filter(|warning| warning.contains("is not in the folder")).count(), 1, "{:?}", made.warnings);
}

/// The `azproxy.json` of a server of JavaScript whose files for the browser lie in the folder `public`, with `more` keys.
fn node_site(dir: &Path, more: &str) {
    let run = r#""run": { "runtime": { "tool": "node-quickjs", "version": "0.2.5", "sha256": "sha256-812c1d8078e47291e1f024588d818aed4fedeaa3b8db03e411b5ea3a540ab124" }, "command": ["node", "/app/server/index.mjs"], "workdir": "/app", "env": { "PORT": "${PORT}" }, "mounts": [{ "guest": "/app", "from": "tree" }] }"#;
    put(dir, sitefile::FILE, &format!(r#"{{ "format": 3, "site": {{ "name": "N", "hosts": ["n.example.org"], "kind": "wasix" }}, {run}, "routes": {{ "static": [{{ "prefix": "/", "from": "folder:public" }}] }}{more} }}"#));
}

#[test]
fn the_folder_that_a_prefix_reads_is_there_and_its_files_are_judged_by_their_addresses() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    let out = out_dir.path().join("x.sdt");
    let immutable = r#", "cache": [{ "match": "/_nuxt/*", "ttl": "1y", "immutable": true }]"#;
    put(dir.path(), "server/index.mjs", "listen()");
    node_site(dir.path(), "");
    fails(run(dir.path(), &out), "sdt-pack-file", "folder:public is not in the folder (it would be public)");
    put(dir.path(), "public/_nuxt/entry.js", "x");
    node_site(dir.path(), immutable);
    fails(run(dir.path(), &out), "sdt-pack-cache", "/_nuxt/entry.js has no hash in its name");
    node_site(dir.path(), &format!(r#"{immutable}, "optimize": {{ "hashed_names": ["/_nuxt/*"] }}"#));
    assert!(!run(dir.path(), &out).unwrap().warnings.iter().any(|warning| warning.contains("a path of the package")));
    node_site(dir.path(), r#", "headers": [{ "match": "/public/_nuxt/*", "set": { "Referrer-Policy": "same-origin" } }]"#);
    let warnings = run(dir.path(), &out).unwrap().warnings;
    assert!(warnings.iter().any(|warning| warning.contains("/public/_nuxt/* is a path of the package") && warning.contains("the address /_nuxt/*")), "{warnings:?}");
    put(dir.path(), "public/_azl/start.js", "x");
    node_site(dir.path(), "");
    fails(run(dir.path(), &out), "sdt-pack-statements", "belongs to the proxy");
    fs::remove_file(dir.path().join("public/_azl/start.js")).unwrap();
    let text = fs::read_to_string(dir.path().join(sitefile::FILE)).unwrap();
    put(dir.path(), sitefile::FILE, &text.replace("\"routes\": {", "\"routes\": { \"deny\": [\"/public/_nuxt/*\"],"));
    fails(run(dir.path(), &out), "sdt-pack-file", "the address /_nuxt/*");
}

#[test]
fn the_code_of_a_server_is_not_given_with_the_files_for_the_browser() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    for file in ["public/server.mjs", "public/index.js", "server/index.mjs"] {
        put(dir.path(), file, "listen()");
    }
    node_site(dir.path(), "");
    let text = fs::read_to_string(dir.path().join(sitefile::FILE)).unwrap();
    let packed = |words: &str| {
        put(dir.path(), sitefile::FILE, &text.replace("\"/app/server/index.mjs\"", words));
        run(dir.path(), &out_dir.path().join("x.sdt"))
    };
    for words in [r#""/app/public/server.mjs""#, r#""public/server""#, r#""/app/public""#, r#""./public""#, r#""--import", "./public/server.mjs", "/app/server/index.mjs""#, r#""--trace-exit", "public""#] {
        fails(packed(words), "sdt-pack-file", "gives to everybody");
    }
    let long = "listen(); // the same words again\n".repeat(200);
    put(dir.path(), "server/index.mjs", &long);
    put(dir.path(), "public/index.js", &long);
    let made = packed(r#""/app/server/index.mjs", "/app/public/index.js""#).unwrap();
    assert_eq!((made.variants, made.fates.count(Step::Copies, Fate::Left(Why::Closed)), made.fates.count(Step::Texts, Fate::Left(Why::Closed))), (2, 1, 1), "nobody loads the code of the server: {}", made.fates.report());
    assert!(!made.list.iter().any(|file| file.path == "/server/index.mjs"), "{:?}", made.list);
}

#[test]
fn a_rewrite_whose_star_holds_the_first_slash_answers_a_link() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    put(dir.path(), "index.html", "<a href=\"/about.html\">a</a>\n<a href=\"/gone.html\">g</a>\n");
    put(dir.path(), "about/index.html", "x");
    site(dir.path(), &minimal("[[rewrite]]\nfrom = \"*.html\"\nto = \"/*\"\n"));
    let made = run(dir.path(), &out_dir.path().join("x.sdt")).unwrap();
    let broken: Vec<&String> = made.warnings.iter().filter(|warning| warning.contains("is not in the folder")).collect();
    assert_eq!(broken, ["index.html line 2: /gone.html is not in the folder"], "{:?}", made.warnings);
}

#[test]
fn error_pages_and_the_health_path_must_exist() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    put(dir.path(), "index.html", "x");
    site(dir.path(), &minimal("[routes]\nnot_found = \"/gone.html\"\n"));
    fails(run(dir.path(), &out_dir.path().join("x.sdt")), "sdt-pack-file", "azproxy.json routes.not_found: /gone.html is not in the folder (it would be gone.html)");
    site(dir.path(), &minimal("[health]\npath = \"/status.html\"\nexpect = [200]\n"));
    fails(run(dir.path(), &out_dir.path().join("x.sdt")), "sdt-pack-file", "azproxy.json health.path: /status.html names no file and no route");
    put(dir.path(), "status.html", "ok");
    run(dir.path(), &out_dir.path().join("x.sdt")).unwrap();
}

#[test]
fn a_name_that_looks_like_a_secret_is_refused_until_it_is_named() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    site(dir.path(), &minimal(""));
    put(dir.path(), "index.html", "x");
    put(dir.path(), ".env", "K=V");
    put(dir.path(), ".env.example", "K=");
    let out = out_dir.path().join("x.sdt");
    let error = fails(run(dir.path(), &out), "sdt-secret-name", ".env looks like a secret (it matches .env)");
    assert!(error.detail.contains("\"allow\": [\"/.env\"] in package"), "{error}");
    assert!(!out.exists());
    let named_by_flag = Setup { allow: vec![".env".to_string()], ..Setup::default() };
    assert_eq!(run_with(dir.path(), &out, &named_by_flag).unwrap().files, 3);
    site(dir.path(), &minimal("[package]\nallow = [\"/.env\"]\n"));
    assert_eq!(run(dir.path(), &out).unwrap().files, 3);
    site(dir.path(), &minimal("[package]\nexclude = [\".env\"]\n"));
    assert_eq!(run(dir.path(), &out).unwrap().files, 2);
}

#[test]
fn a_private_key_in_a_text_file_is_refused_with_its_line() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    site(dir.path(), &minimal(""));
    put(dir.path(), "index.html", "x");
    put(dir.path(), "notes.txt", &format!("my notes\n-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n", "MI1e".repeat(16)));
    let out = out_dir.path().join("x.sdt");
    let error = fails(run(dir.path(), &out), "sdt-pack-secret-content", "notes.txt line 2: holds a private key");
    assert!(error.detail.contains("\"allow\": [\"/notes.txt\"]"), "{error}");
    let named = Setup { allow: vec!["/notes.txt".to_string()], ..Setup::default() };
    run_with(dir.path(), &out, &named).unwrap();
}

/// The files of popular plugins of WordPress: a list of authorities, code that writes keys, and a README with a key to try things with.
#[test]
fn what_libraries_bring_is_told_from_a_secret_and_the_rest_is_listed_at_once() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    let out = out_dir.path().join("x.sdt");
    let key = |label: &str| format!("-----BEGIN {label}PRIVATE KEY-----\n{}\n-----END {label}PRIVATE KEY-----\n", "MI1e".repeat(16));
    site(dir.path(), &minimal(""));
    put(dir.path(), "index.html", "x");
    put(dir.path(), "lib/cacerts.pem", "# all\n-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n");
    put(dir.path(), "lib/PKCS8.php", "<?php\n/*\n * -----BEGIN ENCRYPTED PRIVATE KEY-----\n * -----BEGIN PRIVATE KEY-----\n */\nreturn \"-----BEGIN PRIVATE KEY-----\\r\\n\" . chunk_split($key, 64);\n");
    run(dir.path(), &out).unwrap();
    put(dir.path(), "lib/README.md", &format!("Example:\n{}", key("RSA ")));
    put(dir.path(), "lib/server.pem", &key(""));
    let all = |allow: &[String]| suspects(dir.path(), allow, AZPROXY_VERSION, &Limits::default()).unwrap();
    let error = fails(run(dir.path(), &out), "sdt-secret-name", "2 files look like secrets: lib/README.md (a private key on line 2), lib/server.pem (it matches *.pem)");
    assert!(error.detail.contains("--allow-found") && !error.detail.contains("needs --allow"), "{error}");
    put(dir.path(), ".env", "K=V");
    let error = fails(run(dir.path(), &out), "sdt-secret-name", "3 files look like secrets");
    assert!(error.detail.contains("but for .env: each of these needs --allow PATH"), "{error}");
    assert_eq!(all(&[]).iter().map(|one| (one.path.as_str(), one.is_own())).collect::<Vec<_>>(), [("/.env", true), ("/lib/README.md", false), ("/lib/server.pem", false)]);
    let named = crate::sitefill::allow(&fs::read_to_string(dir.path().join(sitefile::FILE)).unwrap(), &["/lib/README.md".to_string(), "/lib/server.pem".to_string()], AZPROXY_VERSION).unwrap();
    fs::write(dir.path().join(sitefile::FILE), named).unwrap();
    assert_eq!(all(&[".env".to_string()]), []);
    run_with(dir.path(), &out, &Setup { allow: vec![".env".to_string()], ..Setup::default() }).unwrap();
}

/// The admin of a server is asked about the files that hold a key, and not about the ones that have only the name of one.
#[test]
fn a_file_with_the_name_of_a_key_goes_in_and_the_admin_is_not_asked_about_it() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    let out = out_dir.path().join("x.sdt");
    let key = format!("-----BEGIN OPENSSH PRIVATE KEY-----\n{}\n-----END OPENSSH PRIVATE KEY-----\n", "b3BlbnNz".repeat(16));
    site(dir.path(), &minimal(""));
    put(dir.path(), "index.html", "x");
    put(dir.path(), "lib/id_rsa.php", "<?php\nreturn ['name' => 'RSA'];\n");
    put(dir.path(), "lib/cacerts.pem", "-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n");
    let asked = |made: &Packaged| {
        let (source, file) = open(&out, made);
        crate::asks::of(&file, &source).unwrap().of_group(crate::asks::Group::Exposed).map(|ask| ask.words.join(" ")).collect::<Vec<_>>()
    };
    assert_eq!(asked(&run(dir.path(), &out).unwrap()), Vec::<String>::new());
    put(dir.path(), "lib/logo.txt", &key);
    fails(run(dir.path(), &out), "sdt-pack-secret-content", "lib/logo.txt line 1: holds a private key");
    fs::remove_file(dir.path().join("lib/logo.txt")).unwrap();
    put(dir.path(), "lib/id_rsa.php", &key);
    let error = fails(run(dir.path(), &out), "sdt-secret-name", "lib/id_rsa.php looks like a secret (it matches id_*)");
    assert!(error.detail.contains("--allow /lib/id_rsa.php"), "{error}");
    let named = Setup { allow: vec!["/lib/id_rsa.php".to_string()], ..Setup::default() };
    assert_eq!(asked(&run_with(dir.path(), &out, &named).unwrap()), ["secret-file /lib/id_rsa.php"]);
}

#[test]
fn immutable_is_for_files_whose_name_carries_a_hash() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    let out = out_dir.path().join("x.sdt");
    put(dir.path(), "index.html", "x");
    put(dir.path(), "assets/app.js", "a");
    put(dir.path(), "assets/app.3f9c1e2a.js", "b");
    site(dir.path(), &minimal("[[cache]]\nmatch = \"/index.html\"\nttl = \"1y\"\nimmutable = true\n"));
    let error = fails(run(dir.path(), &out), "sdt-pack-cache", "azproxy.json cache[0]: immutable is for files whose name changes with their content, and /index.html is a page, and a page changes under its address: let the pattern hit no page, or use \"ttl\": \"0\" with \"revalidate\": true");
    assert!(!error.detail.contains("hashed_names"), "no list makes a page a hashed file: {error}");
    site(dir.path(), &minimal("[[cache]]\nmatch = \"/assets/*\"\nttl = \"1y\"\nimmutable = true\n"));
    fails(run(dir.path(), &out), "sdt-pack-cache", "/assets/app.js has no hash in its name: use \"ttl\": \"0\"");
    site(dir.path(), &minimal("[[cache]]\nmatch = \"/assets/*\"\nttl = \"1y\"\nimmutable = true\n[optimize]\nhashed_names = [\"/assets/*\"]\n"));
    run(dir.path(), &out).unwrap();
    fs::remove_file(dir.path().join("assets/app.js")).unwrap();
    site(dir.path(), &minimal("[[cache]]\nmatch = \"/assets/*\"\nttl = \"1y\"\nimmutable = true\n"));
    run(dir.path(), &out).unwrap();
    site(dir.path(), &minimal("[[cache]]\nmatch = \"/assets/*\"\nttl = \"1y\"\nimmutable = true\n[optimize]\nhashed_names = \"off\"\n"));
    fails(run(dir.path(), &out), "sdt-pack-cache", "/assets/app.3f9c1e2a.js is not looked at: hashed_names is off");
}

#[test]
fn a_list_of_hashed_names_takes_no_pages() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    let out = out_dir.path().join("x.sdt");
    put(dir.path(), "index.html", "x");
    put(dir.path(), "docs/a.3f9c1e2a.html", "a");
    put(dir.path(), "assets/app.js", "a");
    site(dir.path(), &minimal("[optimize]\nhashed_names = [\"/docs/*\"]\n"));
    fails(run(dir.path(), &out), "sdt-pack-cache", "azproxy.json optimize.hashed_names: /docs/* names pages (/docs/a.3f9c1e2a.html)");
    put(dir.path(), "assets/demo.html", "d");
    site(dir.path(), &minimal("[optimize]\nhashed_names = [\"/assets/*\"]\n"));
    let made = run(dir.path(), &out).unwrap();
    assert!(made.warnings.iter().any(|line| line.contains("/assets/* also hits 1 pages (/assets/demo.html is the first)")), "{:?}", made.warnings);
    site(dir.path(), &minimal("[[cache]]\nmatch = \"/assets/*\"\nttl = \"1y\"\nimmutable = true\n[optimize]\nhashed_names = [\"/assets/*\"]\n"));
    fails(run(dir.path(), &out), "sdt-pack-cache", "/assets/demo.html is a page");
}

#[test]
fn a_cache_rule_that_hits_nothing_and_a_long_ttl_on_plain_names_are_warnings() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    put(dir.path(), "index.html", "x");
    put(dir.path(), "docs/a.html", "a");
    put(dir.path(), "docs/b.html", "b");
    site(dir.path(), &minimal("[[cache]]\nmatch = \"/nothing/*\"\nttl = \"1h\"\n[[cache]]\nmatch = \"/docs/*\"\nttl = \"7d\"\n"));
    let made = run(dir.path(), &out_dir.path().join("x.sdt")).unwrap();
    assert!(made.warnings.contains(&"azproxy.json cache[0]: the pattern /nothing/* matches no file of the folder".to_string()), "{:?}", made.warnings);
    assert!(
        made.warnings.contains(&"azproxy.json cache[1]: 2 files that /docs/* hits keep their name when their content changes (/docs/a.html is the first), and a visitor may see an old copy for up to 7d".to_string()),
        "{:?}",
        made.warnings
    );
}

#[test]
fn links_of_html_files_that_lead_nowhere_are_warnings_and_the_first_twenty_are_listed() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    site(dir.path(), &minimal(""));
    let mut page = String::from("<a href=\"/about/\">a</a>\n<a href=\"style.css\">s</a>\n<a href=\"/docs/a.html\">d</a>\n");
    for number in 0..25 {
        page.push_str(&format!("<img src=\"/img/{number}.png\">\n"));
    }
    // What the proxy answers itself is no link that leads nowhere.
    page.push_str("<script src=\"/_azl/azl.js\"></script>\n");
    put(dir.path(), "index.html", &page);
    put(dir.path(), "about/index.html", "x");
    put(dir.path(), "style.css", "x");
    put(dir.path(), "docs/a.html", "x");
    let made = run(dir.path(), &out_dir.path().join("x.sdt")).unwrap();
    let broken: Vec<&String> = made.warnings.iter().filter(|warning| warning.starts_with("index.html line ")).collect();
    assert_eq!(broken.len(), 20, "{:?}", made.warnings);
    assert!(made.warnings.contains(&"index.html line 4: /img/0.png is not in the folder".to_string()), "{:?}", made.warnings);
    assert!(made.warnings.contains(&"5 more links of HTML files point to files that are not in the folder".to_string()), "{:?}", made.warnings);
}

#[test]
fn big_text_files_get_br_and_gzip_variants_that_unpack_to_the_file() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    site(dir.path(), &minimal("[optimize]\nvariants = [\"br\", \"gzip\"]\n"));
    let page = "<p>the same line again and again</p>\n".repeat(200);
    put(dir.path(), "index.html", &page);
    put(dir.path(), "tiny.html", "<p>x</p>");
    let mut noise = Vec::new();
    let mut state: u32 = 12345;
    for _ in 0..4096 {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        noise.push((state >> 24) as u8);
    }
    put_bytes(dir.path(), "noise.txt", &noise);
    put_bytes(dir.path(), "photo.png", &vec![0u8; 4096]);
    let out = out_dir.path().join("x.sdt");
    let made = run(dir.path(), &out).unwrap();
    assert_eq!((made.files, made.variants), (4, 2), "{:?}", made.warnings);
    let (source, opened) = open(&out, &made);
    let br = opened.index.find("variants/br/index.html").unwrap();
    let gzip = opened.index.find("variants/gzip/index.html").unwrap();
    assert!(opened.index.find("variants/br/noise.txt").is_none() && opened.index.find("variants/gzip/photo.png").is_none() && opened.index.find("variants/br/tiny.html").is_none());
    assert_eq!(br.method, zip::Method::Stored);
    let packed_br = opened.read_verified(&source, br).unwrap();
    let packed_gzip = opened.read_verified(&source, gzip).unwrap();
    assert!(packed_br.len() * 20 < page.len() && packed_gzip.len() * 10 < page.len(), "{} {} of {}", packed_br.len(), packed_gzip.len(), page.len());
    assert_eq!(unpack_variant(Variant::Br, &packed_br, 1 << 20).unwrap(), page.as_bytes());
    assert_eq!(unpack_variant(Variant::Gzip, &packed_gzip, 1 << 20).unwrap(), page.as_bytes());
}

/// Counts what it is asked, and gives each file below `/img/` a form.
#[derive(Debug, Default)]
struct Counting {
    copies: std::sync::Mutex<std::collections::HashMap<(Vec<u8>, String), Vec<u8>>>,
    kept: std::sync::atomic::AtomicUsize,
    /// It says that nothing more fits.
    full: bool,
}

impl Optimizer for Counting {
    fn kept(&self, source: &[u8], how: &str) -> Kept {
        let Some(found) = self.copies.lock().unwrap().get(&(source.to_vec(), how.to_string())).cloned() else { return Kept::Nothing };
        self.kept.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Kept::Found(found)
    }

    fn keep(&self, source: &[u8], how: &str, made: &[u8]) -> Keeping {
        self.copies.lock().unwrap().insert((source.to_vec(), how.to_string()), made.to_vec());
        if self.full { Keeping::Failed(ErrorKind::StorageFull) } else { Keeping::Done }
    }

    fn optimize(&self, meta: &SiteMeta, files: &[crate::pack_walk::Walked]) -> Result<Optimized> {
        if !meta.optimize.pictures {
            return Ok(Optimized { fates: not_looked_at(meta, files), ..Optimized::default() });
        }
        let mut fates = Fates::default();
        fates.add(Step::Texts, "/a.css", Fate::Smaller);
        files.iter().filter(|file| file.path.starts_with("/img/")).for_each(|file| fates.add(Step::Pictures, &file.path, Fate::Smaller));
        let files: Vec<Extra> = files.iter().filter(|file| file.path.starts_with("/img/")).map(|file| Extra { path: format!("{PICTURES}avif{}", file.path), bytes: b"form".to_vec(), br: None }).collect();
        Ok(Optimized { files, fates, changed: vec![("/a.css".to_string(), b"a{}".to_vec())], ..Optimized::default() })
    }
}

#[test]
fn a_site_that_says_nothing_gets_copies_and_smaller_pictures_and_the_second_package_takes_the_kept_ones() {
    let (dir, out_dir) = (TempDir::new("sdt-pack"), TempDir::new("sdt-pack-out"));
    let pack_it = |tables: &str, optimizer: &Counting, name: &str| {
        site(dir.path(), &minimal(tables));
        let out = out_dir.path().join(name);
        let request = Request { folder: dir.path(), out: &out, version: None, allow: &[], now: NOW, until: None, generator: "azproxy", program_version: AZPROXY_VERSION, browser: None };
        let made = pack_smaller(&request, &[], Some(optimizer), &mut FixedLedger { site_id: SITE_ID, highest: None }, &owner(), &Limits::default(), &mut OsRng).unwrap();
        let (_, opened) = open(&out, &made);
        (made, opened)
    };
    for n in 0..20 {
        put(dir.path(), &format!("page{n}.html"), &format!("<p>page {n}</p>\n").repeat(200));
    }
    put(dir.path(), "index.html", "<img src=/img/a.jpg>");
    put(dir.path(), "img/a.jpg", "a photo");
    put(dir.path(), "a.css", "a  {  }");
    let optimizer = Counting::default();
    let (made, opened) = pack_it("", &optimizer, "one.sdt");
    assert_eq!((made.variants, made.fates.count(Step::Pictures, Fate::Smaller), optimizer.kept.load(std::sync::atomic::Ordering::SeqCst)), (40, 1, 0), "{:?}", made.warnings);
    assert_eq!(opened.index.find("files/_azl/pic/avif/img/a.jpg").unwrap().method, zip::Method::Stored);
    // The photo of 7 bytes goes out as "form", and the page of 20 bytes names it.
    assert_eq!(made.sent.page, Some(Bytes { before: 27, after: 24 }));
    assert!(made.sent.all.after * 10 < made.sent.all.before, "{:?}", made.sent);
    let photo = made.list.iter().find(|file| file.path == "/img/a.jpg").unwrap();
    assert_eq!((photo.bytes, photo.keep.for_a_year()), (Bytes { before: 7, after: 4 }, false));
    assert_eq!(made.list.len(), 23, "20 pages, the first page, the photo and the style: {:?}", made.list);
    assert_eq!(opened.index.find("files/a.css").unwrap().unpacked, 3, "the package has the smaller text");
    assert_eq!(fs::read(dir.path().join("a.css")).unwrap(), b"a  {  }", "and the folder the one of its owner");
    let (again, opened) = pack_it("", &optimizer, "two.sdt");
    assert_eq!((again.variants, optimizer.kept.load(std::sync::atomic::Ordering::SeqCst)), (40, 40));
    let names: Vec<&str> = opened.index.entries.iter().map(|entry| entry.name.as_str()).filter(|name| name.starts_with("variants/br/")).collect();
    assert!(names.windows(2).all(|pair| pair[0] < pair[1]), "{names:?}");
    // A site that is as large as a package may be stays whole; what only makes it smaller for a visitor has no room.
    let full = Limits { entries: made.files, ..Limits::default() };
    let out = out_dir.path().join("full.sdt");
    let request = Request { folder: dir.path(), out: &out, version: None, allow: &[], now: NOW, until: None, generator: "azproxy", program_version: AZPROXY_VERSION, browser: None };
    let tight = pack_smaller(&request, &[], Some(&optimizer), &mut FixedLedger { site_id: SITE_ID, highest: None }, &owner(), &full, &mut OsRng).unwrap();
    assert_eq!((tight.files, tight.variants, tight.fates.count(Step::Pictures, Fate::Left(Why::NoRoom)), tight.fates.count(Step::Pictures, Fate::Smaller)), (made.files, 40, 1, 0));
    assert!(tight.warnings.iter().any(|warning| warning.starts_with("1 smaller copies and pictures are left out")), "{:?}", tight.warnings);
    let (off, opened) = pack_it("[optimize]\nvariants = []\npictures = false\ntexts = false\n", &optimizer, "three.sdt");
    assert_eq!((off.variants, off.fates.count(Step::Pictures, Fate::Left(Why::TurnedOff)), off.fates.count(Step::Copies, Fate::Smaller)), (0, 1, 0));
    assert_eq!(off.fates.all(Step::Copies), off.files, "no file is left without a word");
    assert!(opened.index.find("files/_azl/pic/avif/img/a.jpg").is_none());
    assert_eq!(opened.index.find("files/a.css").unwrap().unpacked, 7);
}

#[test]
fn a_store_that_is_full_is_said_once_and_the_package_is_whole() {
    let (dir, out_dir) = (TempDir::new("sdt-pack"), TempDir::new("sdt-pack-out"));
    site(dir.path(), &minimal(""));
    put(dir.path(), "index.html", &"<p>one more line</p>\n".repeat(200));
    let out = out_dir.path().join("full.sdt");
    let request = Request { folder: dir.path(), out: &out, version: None, allow: &[], now: NOW, until: None, generator: "azproxy", program_version: AZPROXY_VERSION, browser: None };
    let made = pack_smaller(&request, &[], Some(&Counting { full: true, ..Counting::default() }), &mut FixedLedger { site_id: SITE_ID, highest: None }, &owner(), &Limits::default(), &mut OsRng).unwrap();
    assert_eq!(made.variants, 2);
    assert_eq!(made.warnings.iter().filter(|warning| warning.contains("2 smaller files could not be kept")).count(), 1, "{:?}", made.warnings);
    let plain = run(dir.path(), &out).unwrap();
    assert_eq!(plain.fates.all(Step::Copies), plain.files);
}

#[test]
fn the_same_folder_packs_to_the_same_variant_bytes() {
    let page = "<p>one more line</p>\n".repeat(300);
    assert_eq!(brotli_bytes(page.as_bytes()).unwrap(), brotli_bytes(page.as_bytes()).unwrap());
    assert_eq!(gzip_bytes(page.as_bytes()).unwrap(), gzip_bytes(page.as_bytes()).unwrap());
    assert_eq!(&gzip_bytes(b"x").unwrap()[..4], &[0x1f, 0x8b, 8, 0]);
    assert_eq!(&gzip_bytes(b"x").unwrap()[4..8], &[0, 0, 0, 0], "no time in the header");
}

#[test]
fn a_zstd_variant_is_refused_with_the_two_that_are_made() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    site(dir.path(), &minimal("[optimize]\nvariants = [\"br\", \"zstd\"]\n"));
    put(dir.path(), "index.html", "x");
    fails(run(dir.path(), &out_dir.path().join("x.sdt")), "sdt-pack-variant", "zstd is not made by this version of azproxy; br and gzip are");
}

#[test]
fn exclude_patterns_and_the_finder_file_leave_files_out() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    site(dir.path(), &minimal("[package]\nexclude = [\"*.map\", \"drafts/*\"]\n"));
    put(dir.path(), "index.html", "x");
    put(dir.path(), "app.js.map", "m");
    put(dir.path(), "drafts/a.html", "d");
    put(dir.path(), ".DS_Store", "junk");
    let made = run(dir.path(), &out_dir.path().join("x.sdt")).unwrap();
    assert_eq!(made.files, 1);
}

#[test]
fn a_file_in_the_folder_that_is_packaged_is_refused_unless_it_is_left_out() {
    let dir = TempDir::new("sdt-pack");
    site(dir.path(), &minimal(""));
    put(dir.path(), "index.html", "x");
    let out = dir.path().join("site.sdt");
    let error = fails(run(dir.path(), &out), "sdt-pack-out", "lies inside the folder that is packaged");
    assert!(error.detail.contains("package.exclude: [\"/site.sdt\"]"), "{error}");
    assert!(!out.exists());
    site(dir.path(), &minimal("[package]\nexclude = [\"*.sdt\"]\n"));
    let made = run(dir.path(), &out).unwrap();
    assert_eq!(made.files, 1);
    assert_eq!(run(dir.path(), &out).unwrap().files, 1, "the file of the run before is not taken in");
}

#[test]
fn a_run_that_stops_leaves_no_file_and_no_part_file() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    site(dir.path(), &minimal(""));
    put(dir.path(), "index.html", "x");
    put(dir.path(), ".env", "K=V");
    assert!(run(dir.path(), &out_dir.path().join("x.sdt")).is_err());
    assert!(names(out_dir.path()).is_empty());
    let mut tiny = Limits::default();
    tiny.entry_bytes = 4;
    put(dir.path(), "big.txt", "more than four bytes");
    fs::remove_file(dir.path().join(".env")).unwrap();
    let error = fails(run_with(dir.path(), &out_dir.path().join("x.sdt"), &Setup { limits: tiny, ..Setup::default() }), "sdt-too-large", "--limit entry-bytes=");
    assert!(error.detail.contains("big.txt"), "{error}");
    assert!(names(out_dir.path()).is_empty());
}

#[test]
fn the_wordpress_template_asks_for_wordpress_and_the_plugin_before_it_packages() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    write_template(dir.path(), "wordpress");
    let out = out_dir.path().join("x.sdt");
    let error = fails(run(dir.path(), &out), "sdt-pack-file", "app/wp-includes/version.php is not in the folder, and app/wp-config.php is");
    assert!(error.detail.contains("unpack the WordPress release"), "{error}");
    put(dir.path(), "app/wp-includes/version.php", "<?php $wp_version = '7.2';");
    let error = fails(run(dir.path(), &out), "sdt-pack-file", "azproxy.json run.jobs wp-cron command: /app/wp-cron.php is not in the folder");
    assert!(error.detail.contains("so it would be app/wp-cron.php"), "{error}");
    put(dir.path(), "app/wp-cron.php", "<?php // cron");
    put(dir.path(), "app/index.php", "<?php require __DIR__ . '/wp-blog-header.php';");
    // Without the file of the SQLite plugin it is packaged too: a site that goes live has a database of its own.
    assert!(run(dir.path(), &out).unwrap().warnings.iter().any(|warning| warning.contains("needs a MySQL or MariaDB database")));
    put(dir.path(), "app/wp-content/db.php", "<?php // drop-in");
    let made = run(dir.path(), &out).unwrap();
    assert!(!made.warnings.iter().any(|warning| warning.contains("MariaDB")), "{:?}", made.warnings);
    assert_eq!((made.kind, made.hosts.clone()), (Kind::Wasix, vec!["docs.example.org".to_string()]));
    let (_, opened) = open(&out, &made);
    let run = opened.meta.run.as_ref().unwrap();
    assert_eq!(run.command[0], "php");
    assert_eq!(opened.meta.package.root, "app");
    assert!(opened.index.find("files/wp-config.php").is_some() && opened.index.find("files/wp-content/mu-plugins/azrun.php").is_some());
}

#[test]
fn a_wp_config_with_a_written_password_is_refused_with_its_line() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    wordpress(dir.path());
    put(dir.path(), "app/wp-config.php", "<?php\n// settings\ndefine( 'DB_PASSWORD', 'hunter2' );\n");
    fails(run(dir.path(), &out_dir.path().join("x.sdt")), "sdt-pack-secret-content", "app/wp-config.php line 3: DB_PASSWORD holds a value; read it from the environment instead: getenv('DB_PASSWORD')");
}

#[test]
fn uploads_and_database_files_in_the_tree_of_an_app_are_refused() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    wordpress(dir.path());
    let text = fs::read_to_string(dir.path().join(sitefile::FILE)).unwrap();
    assert!(text.contains("\"wp-content/uploads/*\",") && text.contains("\"*.sqlite\","));
    put(dir.path(), sitefile::FILE, &text.replacen("\"wp-content/uploads/*\",", "", 1));
    put(dir.path(), "app/wp-content/uploads/a.png", "png");
    let out = out_dir.path().join("x.sdt");
    let error = fails(run(dir.path(), &out), "sdt-pack-tree", "lives in the mount uploads, and the folder holds app/wp-content/uploads/a.png");
    assert!(error.detail.contains("package.exclude: [\"/wp-content/uploads/*\"]"), "{error}");
    put(dir.path(), sitefile::FILE, &text.replacen("\"*.sqlite\",", "", 1));
    fs::remove_file(dir.path().join("app/wp-content/uploads/a.png")).unwrap();
    put(dir.path(), "app/data.sqlite", "db");
    fails(run(dir.path(), &out), "sdt-pack-tree", "app/data.sqlite is a database file");
}

#[test]
fn the_files_that_the_command_names_must_be_in_the_folder() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    wordpress(dir.path());
    fs::remove_file(dir.path().join("app/azrun-router.php")).unwrap();
    fails(
        run(dir.path(), &out_dir.path().join("x.sdt")),
        "sdt-pack-file",
        "azproxy.json run.command: /app/azrun-router.php is not in the folder (the tree is mounted at /app, so it would be app/azrun-router.php)",
    );
    wordpress(dir.path());
    fs::remove_file(dir.path().join("app/azrun-503.html")).unwrap();
    fails(run(dir.path(), &out_dir.path().join("x.sdt")), "sdt-pack-file", "azproxy.json routes.error_503: /azrun-503.html is not in the folder");
}

#[test]
fn the_php_template_packages_and_a_folder_without_php_files_does_not() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    write_template(dir.path(), "php");
    let out = out_dir.path().join("x.sdt");
    assert_eq!(run(dir.path(), &out).unwrap().kind, Kind::Wasix);
    for name in ["app/index.php", "app/azrun-router.php"] {
        fs::remove_file(dir.path().join(name)).unwrap();
    }
    put(dir.path(), "app/readme.txt", "x");
    let settings = fs::read_to_string(dir.path().join("azproxy.json")).unwrap();
    put(dir.path(), "azproxy.json", &settings.replace(", \"/app/azrun-router.php\"", ""));
    fails(run(dir.path(), &out), "sdt-pack-file", "the folder after -t (/) holds no .php file");
}

#[test]
fn the_laravel_checks_ask_for_the_autoloader_and_for_a_clean_cache() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    write_template(dir.path(), "laravel");
    put(dir.path(), "public/index.php", "<?php");
    put(dir.path(), "artisan", "<?php");
    let out = out_dir.path().join("x.sdt");
    fails(run(dir.path(), &out), "sdt-pack-file", "vendor/autoload.php is not in the folder: run composer install --no-dev --optimize-autoloader");
    put(dir.path(), "vendor/autoload.php", "<?php");
    let root = fs::canonicalize(dir.path()).unwrap();
    put(dir.path(), "bootstrap/cache/config.php", &format!("<?php return ['path' => '{}/storage'];", root.display()));
    let error = fails(run(dir.path(), &out), "sdt-pack-file", "bootstrap/cache/config.php holds");
    assert!(error.detail.contains("run php artisan config:clear"), "{error}");
    put(dir.path(), "bootstrap/cache/config.php", "<?php return ['path' => '/app/storage'];");
    let made = run(dir.path(), &out).unwrap();
    assert_eq!(made.kind, Kind::Wasix);
    fs::write(dir.path().join(".env"), "APP_KEY=base64:abc").unwrap();
    assert_eq!(run(dir.path(), &out).unwrap().kind, Kind::Wasix, "the template leaves .env out");
}

#[test]
fn a_native_program_in_the_tree_of_an_app_is_a_warning() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    write_template(dir.path(), "php");
    put_bytes(dir.path(), "app/bin/tool", b"\x7fELF\x02\x01\x01\x00rest of the program");
    let made = run(dir.path(), &out_dir.path().join("x.sdt")).unwrap();
    assert!(made.warnings.contains(&"app/bin/tool is an ELF program: a guest cannot load native code, so the app cannot use it".to_string()), "{:?}", made.warnings);
}

#[test]
fn the_client_run_template_packages_and_its_runtime_file_must_exist() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    write_template(dir.path(), "az-app");
    let out = out_dir.path().join("x.sdt");
    let made = run(dir.path(), &out).unwrap();
    assert_eq!(made.kind, Kind::ClientRun);
    let (_, opened) = open(&out, &made);
    assert_eq!(opened.meta.client.as_ref().unwrap().app.as_ref().unwrap().shell, "/index.html");
    let text = sitefile::parse(&fs::read_to_string(dir.path().join(sitefile::FILE)).unwrap(), crate::pack::AZPROXY_VERSION).unwrap().signed;
    site(dir.path(), &format!("{text}\n[[client.runtimes]]\nid = \"engine\"\nsrc = \"/az/engine.wasm\"\nload = \"eager\"\nrequires = [\"wasm\"]\n"));
    fails(run(dir.path(), &out), "sdt-pack-file", "azproxy.json client.runtimes engine: src /az/engine.wasm is not in the folder (it would be az/engine.wasm)");
    put_bytes(dir.path(), "az/engine.wasm", b"\0asm\x01\0\0\0");
    assert_eq!(run(dir.path(), &out).unwrap().files, 3, "the shell, the engine and the script of the browser check");
    site(dir.path(), &format!("{text}\n[[client.runtimes]]\nid = \"engine\"\nsrc = \"/az/engine.wasm\"\nload = \"eager\"\nrequires = [\"wasm\"]\n[types]\nwasm = \"text/plain\"\n"));
    fails(run(dir.path(), &out), "sdt-pack-file", "/az/engine.wasm is served as text/plain and a .wasm file is application/wasm");
}

#[test]
fn a_shell_page_that_is_missing_is_named() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    write_template(dir.path(), "az-app");
    fs::remove_file(dir.path().join("index.html")).unwrap();
    put(dir.path(), "other.html", "x");
    fails(run(dir.path(), &out_dir.path().join("x.sdt")), "sdt-pack-file", "azproxy.json client.app.shell: /index.html is not in the folder (it would be index.html)");
}

#[test]
fn the_same_folder_with_the_same_key_and_time_makes_the_same_build() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    write_template(dir.path(), "static");
    let keys = owner();
    let mut made = Vec::new();
    for name in ["a.sdt", "b.sdt"] {
        let request = Request { folder: dir.path(), out: &out_dir.path().join(name), version: None, allow: &[], now: NOW, until: None, generator: "azproxy 0.3.0", program_version: crate::pack::AZPROXY_VERSION, browser: None };
        made.push(pack(&request, &mut FixedLedger { site_id: SITE_ID, highest: None }, &keys, &Limits::default(), &mut OsRng).unwrap());
    }
    assert_eq!((made[0].site_id, made[0].publisher, made[0].build_id, made[0].size), (made[1].site_id, made[1].publisher, made[1].build_id, made[1].size));
    assert_eq!(made[0].publisher, keys.publisher());
}

#[test]
fn a_file_is_packed_with_an_end_that_is_signed_into_it_and_an_end_that_is_not_after_the_build_is_refused() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    write_template(dir.path(), "static");
    let out = out_dir.path().join("docs.sdt");
    let end = NOW + 30 * 86_400;
    let made = run_until(dir.path(), &out, Some(end)).unwrap();
    let (_, opened) = open(&out, &made);
    let generated = opened.meta.generated.as_ref().unwrap();
    assert_eq!((generated.built_at, generated.valid_until), (NOW, Some(end)));
    // The end is in the signed text: another end is another file with another build id.
    let other_out = out_dir.path().join("other.sdt");
    let other = run_until(dir.path(), &other_out, Some(end + 1)).unwrap();
    assert_ne!(other.build_id, made.build_id);
    let none = run_until(dir.path(), &out_dir.path().join("none.sdt"), None).unwrap();
    let (_, opened) = open(&out_dir.path().join("none.sdt"), &none);
    assert_eq!(opened.meta.generated.as_ref().unwrap().valid_until, None, "a file with no end names none");
    for refused in [NOW, NOW - 1, 0] {
        let error = run_until(dir.path(), &out_dir.path().join("late.sdt"), Some(refused)).unwrap_err();
        assert_eq!(error.code, "sdt-pack-until", "{refused}: {error}");
        assert!(error.detail.contains("--valid-days"), "{error}");
    }
    assert!(!out_dir.path().join("late.sdt").exists(), "no file was written for a refused end");
}

/// A site with a page, a script, a JSON file and an SVG, the browser check on with `baseline` (`None`: the key is not written).
fn checked_site(dir: &Path, package: &str, csp: &str) {
    site(dir, &minimal(&format!("[package]\n{package}\n[[header]]\nmatch = \"/*\"\nset = {{ Content-Security-Policy = \"{csp}\" }}\n")));
    put(dir, "index.html", "<!DOCTYPE html><html><head><title>t</title></head><body><p>hi</p></body></html>");
    put(dir, "app.js", "document.title = '</head>';");
    put(dir, "data.json", "{\"a\": \"</head>\"}");
    put(dir, "logo.svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"><head/></svg>");
    put(dir, "part.html", "<p>a fragment</p>");
}

fn entry_text(out: &Path, made: &Packaged, name: &str) -> Option<String> {
    let (source, opened) = open(out, made);
    let entry = opened.index.find(name)?;
    Some(String::from_utf8(opened.read_verified(&source, entry).unwrap()).unwrap())
}

#[test]
fn the_browser_check_goes_into_the_html_pages_only_and_its_hash_into_the_csp() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    checked_site(dir.path(), "browser_baseline = [\"es2020\"]", "default-src 'self'; script-src 'nonce-x' 'strict-dynamic'");
    let out = out_dir.path().join("x.sdt");
    let made = run(dir.path(), &out).unwrap();
    let script = browser_check::script(&["es2020"]);
    let name = browser_check::file_name(&script);
    let hash = browser_check::hash_source(&script);
    assert_eq!(made.files, 6, "the five files and the script");
    assert_eq!(entry_text(&out, &made, &format!("files/{name}")).unwrap(), script);
    assert_eq!(base64_hash(&script), hash, "the integrity of the tag is the hash of the file");
    let page = entry_text(&out, &made, "files/index.html").unwrap();
    assert_eq!(page, format!("<!DOCTYPE html><html><head><title>t</title><script src=\"/{name}\" integrity=\"{hash}\" defer></script></head><body><p>hi</p></body></html>"));
    assert_eq!(entry_text(&out, &made, "files/app.js").unwrap(), "document.title = '</head>';");
    assert_eq!(entry_text(&out, &made, "files/data.json").unwrap(), "{\"a\": \"</head>\"}");
    assert_eq!(entry_text(&out, &made, "files/logo.svg").unwrap(), "<svg xmlns=\"http://www.w3.org/2000/svg\"><head/></svg>");
    assert_eq!(entry_text(&out, &made, "files/part.html").unwrap(), "<p>a fragment</p>");
    let (_, opened) = open(&out, &made);
    let text = String::from_utf8(opened.meta_bytes.clone()).unwrap();
    assert!(!text.contains("browser_baseline") && !text.contains("browser_check"), "{text}");
    assert_eq!(opened.meta.headers[0].set[0].1, format!("default-src 'self'; script-src 'nonce-x' 'strict-dynamic' '{hash}'"), "the CSP still parses and gains exactly the hash");
    // What a reader of today reads: the generated tables cut off, the rest is a folder file with the keys of before.
    let authored = &text[..text.find(sitemeta::MARKER).unwrap()];
    let today = sitemeta::parse(authored, &Options { mode: Mode::Author, program_version: crate::pack::AZPROXY_VERSION.to_string() }, &Limits::default()).unwrap();
    assert_eq!((today.package.browser_check, today.package.browser_baseline), (true, None));
}

#[test]
fn a_page_that_a_service_worker_compares_gets_no_browser_check() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    checked_site(dir.path(), "browser_baseline = [\"es2020\"]", "default-src 'self'");
    let page = std::fs::read_to_string(dir.path().join("index.html")).unwrap();
    std::fs::write(dir.path().join("ngsw.json"), r#"{"hashTable":{"/index.html":"0a"}}"#).unwrap();
    let out = out_dir.path().join("x.sdt");
    let made = run(dir.path(), &out).unwrap();
    assert_eq!(entry_text(&out, &made, "files/index.html").unwrap(), page);
    assert!(made.warnings.iter().any(|line| line.starts_with("no browser check in /index.html: ")), "{:?}", made.warnings);
}

fn base64_hash(text: &str) -> String {
    format!("sha256-{}", crate::text::base64_std(&azul_crypto::hash::sha256_parts(&[text.as_bytes()])))
}

#[test]
fn the_browser_check_is_on_by_default_and_off_with_browser_check_false() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    checked_site(dir.path(), "root = \".\"", "default-src 'self'");
    let out = out_dir.path().join("x.sdt");
    let made = run(dir.path(), &out).unwrap();
    let name = browser_check::file_name(&browser_check::script(&browser_check::server_baseline()));
    assert_eq!(made.files, 6, "the script of the default list is in");
    assert!(entry_text(&out, &made, "files/index.html").unwrap().contains(&format!("<script src=\"/{name}\"")));
    assert_eq!(open(&out, &made).1.meta.headers[0].set[0].1, "default-src 'self'", "'self' runs the file: the CSP stays");
    // Only the busy banner: the file holds no check.
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    checked_site(dir.path(), "browser_check = false", "default-src 'self'");
    let out = out_dir.path().join("x.sdt");
    let made = run(dir.path(), &out).unwrap();
    let busy_only = browser_check::script_with(&[], true);
    assert!(busy_only.contains("__azlBusy") && !busy_only.contains("azl-browser-check"));
    assert_eq!(made.files, 6);
    assert_eq!(entry_text(&out, &made, &format!("files/{}", browser_check::file_name(&busy_only))).unwrap(), busy_only);
    assert_eq!(browser_check::script_with(&[], false), "", "neither: no script");
    for package in ["browser_check = false\nbusy_banner = false", "browser_check = false\nbrowser_baseline = [\"es2020\", \"wasm\"]\nbusy_banner = false", "browser_baseline = []\nbusy_banner = false"] {
        let dir = TempDir::new("sdt-pack");
        let out_dir = TempDir::new("sdt-pack-out");
        checked_site(dir.path(), package, "script-src 'strict-dynamic'");
        let out = out_dir.path().join("x.sdt");
        let made = run(dir.path(), &out).unwrap();
        assert_eq!(made.files, 5, "{package}");
        assert_eq!(entry_text(&out, &made, "files/index.html").unwrap(), "<!DOCTYPE html><html><head><title>t</title></head><body><p>hi</p></body></html>");
        let (_, opened) = open(&out, &made);
        assert_eq!(opened.meta.headers[0].set[0].1, "script-src 'strict-dynamic'");
        let text = String::from_utf8(opened.meta_bytes.clone()).unwrap();
        assert!(!text.contains("browser_") && !text.contains("busy_banner"), "{text}");
    }
}

#[test]
fn a_script_of_the_check_in_the_docroot_is_used_and_another_file_of_its_name_is_refused() {
    let dir = TempDir::new("sdt-pack");
    let out_dir = TempDir::new("sdt-pack-out");
    let script = browser_check::script(&browser_check::client_baseline());
    let name = browser_check::file_name(&script);
    site(dir.path(), &minimal("[package]\nroot = \"app\"\nbrowser_baseline = [\"es2020\", \"service-worker\", \"wasm\", \"wasm-bulk-memory\", \"wasm-simd\", \"wasm-exnref\"]\n"));
    put(dir.path(), "app/index.html", "x");
    put(dir.path(), "app/public/index.html", "<html><head></head><body>x</body></html>");
    put(dir.path(), &format!("app/public/{name}"), &script);
    let out = out_dir.path().join("x.sdt");
    let made = run(dir.path(), &out).unwrap();
    assert_eq!(made.files, 3, "no second copy at the top: {:?}", made.warnings);
    assert!(entry_text(&out, &made, "files/public/index.html").unwrap().contains(&format!("<script src=\"/{name}\"")));
    put(dir.path(), &format!("app/{name}"), "something else");
    fails(run(dir.path(), &out), "sdt-pack-browser-check", "is a file of the site and the name of the browser check");
}

#[test]
fn a_folder_with_only_an_sdt_toml_gets_an_azproxy_json_once_and_the_same_bytes_are_signed() {
    let (old, new, out_dir) = (TempDir::new("sdt-pack-old"), TempDir::new("sdt-pack-new"), TempDir::new("sdt-pack-out"));
    let toml = format!("# a comment\n{}", minimal("[[redirect]]\nfrom = \"/a\"\nto = \"/b\" # there\n"));
    put(old.path(), "sdt.toml", &toml);
    put(old.path(), "index.html", "x");
    site(new.path(), &toml);
    put(new.path(), "index.html", "x");
    let keys = owner();
    let go = |folder: &Path, name: &str| {
        let request = Request { folder, out: &out_dir.path().join(name), version: None, allow: &[], now: NOW, until: None, generator: "azproxy 0.3.0", program_version: crate::pack::AZPROXY_VERSION, browser: None };
        pack(&request, &mut FixedLedger { site_id: SITE_ID, highest: None }, &keys, &Limits::default(), &mut OsRng).unwrap()
    };
    let first = go(old.path(), "old.sdt");
    let path = old.path().join(sitefile::FILE);
    assert_eq!(first.made.as_deref(), Some(path.as_path()));
    assert_eq!(fs::read_to_string(old.path().join("sdt.toml")).unwrap(), toml, "the old file stays as it is");
    let other = go(new.path(), "new.sdt");
    assert_eq!(first.build_id, other.build_id, "both files give the same signed text");
    assert_eq!(other.made, None);
    let again = go(old.path(), "again.sdt");
    assert_eq!((again.made.clone(), again.build_id), (None, first.build_id));
    assert!(again.warnings.iter().any(|warning| warning.contains("sdt.toml is not read: azproxy.json beside it is the file of the site")), "{:?}", again.warnings);
    assert_eq!(first.files, 1, "index.html, and neither of the two site files");
    // What is written into the old file later is refused, not lost.
    put(old.path(), "sdt.toml", "broken");
    fails(run(old.path(), &out_dir.path().join("third.sdt")), "sdt-two-files", "sdt.toml was changed after azproxy.json");
}

#[test]
fn a_run_that_stops_says_that_the_new_file_is_there() {
    let (dir, out_dir) = (TempDir::new("sdt-pack"), TempDir::new("sdt-pack-out"));
    put(dir.path(), "sdt.toml", &minimal("[routes]\nnot_found = \"/gone.html\"\n"));
    put(dir.path(), "index.html", "x");
    let error = fails(run(dir.path(), &out_dir.path().join("x.sdt")), "sdt-pack-file", "azproxy.json routes.not_found: /gone.html is not in the folder");
    assert!(error.detail.contains("azproxy.json is new: it says what sdt.toml says"), "{error}");
    assert!(dir.path().join(sitefile::FILE).is_file());
}

#[test]
fn an_sdt_toml_that_is_wrong_is_refused_with_its_own_lines_and_no_file_is_made() {
    let (dir, out_dir) = (TempDir::new("sdt-pack"), TempDir::new("sdt-pack-out"));
    put(dir.path(), "sdt.toml", &minimal("[[cache]]\nmatch = \"/a\"\nttl_s = \"1h\"\n"));
    put(dir.path(), "index.html", "x");
    let error = fails(run(dir.path(), &out_dir.path().join("x.sdt")), "sdt-toml-key", "sdt.toml [[cache]] 1 line 8: the key ttl_s is not known here");
    assert!(!error.detail.contains("azproxy.json"), "{error}");
    assert!(!dir.path().join(sitefile::FILE).exists());
}

#[test]
fn an_entry_of_pages_that_never_counts_is_a_warning() {
    let (dir, out_dir) = (TempDir::new("sdt-pack"), TempDir::new("sdt-pack-out"));
    write_template(dir.path(), "php");
    let text = fs::read_to_string(dir.path().join(sitefile::FILE)).unwrap();
    put(dir.path(), sitefile::FILE, &text.replacen("\"package\"", "\"pages\": [{ \"match\": \"/*\", \"render\": \"1h\" }, { \"match\": \"/a\", \"render\": \"never\" }],\n  \"package\"", 1));
    let made = run(dir.path(), &out_dir.path().join("x.sdt")).unwrap();
    assert!(made.warnings.iter().any(|warning| warning.starts_with("pages[1] (\"/a\") never says how long its pages are kept: pages[0] (\"/*\") stands before it")), "{:?}", made.warnings);
}

/// A runtime of three bytes.
#[derive(Debug)]
struct Runtime(&'static str);

impl ForBrowser for Runtime {
    fn add(&self, meta: &SiteMeta, files: &[crate::pack_walk::Walked], sizes: &BTreeMap<String, u64>, _: &Limits) -> Result<Added> {
        assert!(meta.web.php_in_browser() && files.iter().any(|file| file.path == "/index.php"));
        let tagged = browser_check::insert(b"<head></head>", START_TAG, b"/_azl/start.js").unwrap().len() as u64;
        assert!(sizes["/about.html"] >= tagged, "PHP in the browser reads the page as it goes out: {sizes:?}");
        let bytes = b"php".repeat(400);
        Ok(Added { files: vec![Extra { path: self.0.to_string(), br: Some(brotli_bytes(&bytes)?), bytes }], warnings: vec!["a word".to_string()], prepend: Some("/app/_azl/prepend.php".to_string()) })
    }
}

#[test]
fn a_site_whose_php_runs_in_the_browser_gets_the_files_for_it_and_the_page_script() {
    let (dir, out_dir) = (TempDir::new("sdt-pack"), TempDir::new("sdt-pack-out"));
    write_template(dir.path(), "php");
    put(dir.path(), "app/about.html", "<head></head>");
    let out = out_dir.path().join("x.sdt");
    let file = dir.path().join(sitefile::FILE);
    let text = fs::read_to_string(&file).unwrap();
    let ask = |browser: Option<&dyn ForBrowser>| {
        let request = Request { folder: dir.path(), out: &out, version: None, allow: &[], now: NOW, until: None, generator: "azproxy 0.3.0", program_version: crate::pack::AZPROXY_VERSION, browser };
        pack(&request, &mut FixedLedger { site_id: SITE_ID, highest: None }, &owner(), &Limits::default(), &mut OsRng)
    };
    let on_server = ask(Some(&Runtime("/_azl/rt/1/php.wasm"))).unwrap();
    assert!(!entry_text(&out, &on_server, "files/about.html").unwrap().contains("/_azl/"), "the template runs on the server: nothing is added");
    put(dir.path(), sitefile::FILE, &text.replacen("\"runs\": \"server\"", "\"runs\": \"browser\"", 1));
    let without = ask(None).unwrap();
    assert!(without.warnings.iter().any(|warning| warning.starts_with("the PHP of this site runs on the server")), "{:?}", without.warnings);
    assert_eq!(without.files, on_server.files);
    let made = ask(Some(&Runtime("/_azl/rt/1/php.wasm"))).unwrap();
    assert_eq!((made.files, made.variants), (without.files + 1, without.variants + 1));
    assert!(made.warnings.contains(&"a word".to_string()));
    assert_eq!(entry_text(&out, &made, "files/_azl/rt/1/php.wasm").unwrap().len(), 1200);
    let (_, opened) = open(&out, &made);
    assert_eq!(opened.meta.run.as_ref().unwrap().command, ["php", "-d", "auto_prepend_file=/app/_azl/prepend.php", "-S", "127.0.0.1:${PORT}", "-t", "/app", "/app/azrun-router.php"]);
    let page = entry_text(&out, &made, "files/about.html").unwrap();
    assert!(page.contains("azl-check.") && page.ends_with(&format!("{START_TAG}</head>")), "{page}");
    fails(ask(Some(&Runtime("/elsewhere/php.wasm"))), "sdt-pack-own-path", "/elsewhere/php.wasm is not below /_azl/");
}

#[test]
fn a_packed_app_has_the_page_script_once_and_no_second_service_worker() {
    let (dir, out_dir) = (TempDir::new("sdt-pack"), TempDir::new("sdt-pack-out"));
    write_template(dir.path(), "az-app");
    put(dir.path(), "has.html", &format!("<head>{START_TAG}</head>"));
    let out = out_dir.path().join("x.sdt");
    let made = run(dir.path(), &out).unwrap();
    for page in ["index.html", "has.html"] {
        assert_eq!(entry_text(&out, &made, &format!("files/{page}")).unwrap().matches(START_TAG).count(), 1, "{page}");
    }
    put(dir.path(), "pwa.js", "navigator.serviceWorker.register('/sw.js')");
    fails(run(dir.path(), &out), "sdt-pack-service-worker", "pwa.js registers a service worker of its own");
    let allowed = Setup { allow: vec!["pwa.js".to_string()], ..Setup::default() };
    run_with(dir.path(), &out, &allowed).unwrap();
}

/// A static site whose functions are in a program that it brings: `azproxy.json`, a page, and the program at `/server/pay.wasm`.
fn site_with_a_program(dir: &Path, program: &[u8]) {
    put(dir, sitefile::FILE, include_str!("../testdata/contract-module.json"));
    put(dir, "index.html", "<!doctype html><title>Shop</title>");
    put_bytes(dir, "server/pay.wasm", program);
}

/// The smallest WebAssembly program: its letters and its version.
const PROGRAM: &[u8] = b"\0asm\x01\0\0\0";

/// The files of a site of files are for everybody. The program of its functions is not: it lies where the proxy gives nobody a file.
#[test]
fn the_program_of_the_functions_leaves_the_files_that_everybody_gets() {
    let (dir, out_dir) = (TempDir::new("sdt-pack"), TempDir::new("sdt-pack-out"));
    site_with_a_program(dir.path(), PROGRAM);
    let out = out_dir.path().join("x.sdt");
    let made = run(dir.path(), &out).unwrap();
    let (source, opened) = open(&out, &made);
    let mut programs = Vec::new();
    opened.verify_all(&source, |entry, bytes| {
        if bytes == PROGRAM {
            programs.push(entry.name.clone());
        }
        Ok(())
    }).unwrap();
    assert_eq!(programs, [format!("files{FUNCTIONS_MODULE}")]);
    assert!(opened.index.find("files/server/pay.wasm").is_none() && opened.index.find("files/index.html").is_some());
    assert_eq!(opened.meta.web.program(), Some(CodeProgram::Module("files/server/pay.wasm")), "the signed text says what azproxy.json says");
}

#[test]
fn a_program_of_the_functions_that_the_server_could_not_start_is_refused_when_it_is_packed() {
    let (dir, out_dir) = (TempDir::new("sdt-pack"), TempDir::new("sdt-pack-out"));
    let out = out_dir.path().join("x.sdt");
    let code = "sdt-pack-functions";
    // A component has the letters of a module and another version.
    for wrong in [&b"<?php"[..], b"", b"\0asm\x0d\0\x01\0"] {
        site_with_a_program(dir.path(), wrong);
        fails(run(dir.path(), &out), code, "files/server/pay.wasm, is no WebAssembly program that the server can start");
    }
    let file = dir.path().join("server/pay.wasm");
    fs::File::create(&file).unwrap().set_len(MODULE_MOST_BYTES + 1).unwrap();
    fails(run(dir.path(), &out), code, "and the most is 16");
    fs::remove_file(&file).unwrap();
    fails(run(dir.path(), &out), code, "is not in the folder: build it first");
    assert!(!out.exists());
}

#[test]
fn a_folder_with_the_paths_of_the_proxy_is_refused() {
    let (dir, out_dir) = (TempDir::new("sdt-pack"), TempDir::new("sdt-pack-out"));
    site(dir.path(), &minimal(""));
    put(dir.path(), "index.html", "x");
    put(dir.path(), "_azl/rt/x.js", "x");
    fails(run(dir.path(), &out_dir.path().join("x.sdt")), "sdt-pack-statements", "_azl/rt/x.js: the path /_azl/ of a site belongs to the proxy");
}

/// The other settings files, the folder of a version control, and what an editor leaves of a source file. The sentence names the file, and an example
/// of a settings file goes in without a word.
#[test]
fn settings_repositories_and_copies_of_source_files_are_refused_by_name() {
    for (name, rule) in [
        (".env.production", ".env.*"),
        (".svn/entries", ".svn/"),
        ("lib/db.php.bak", "a copy of a source file"),
        ("lib/.db.php.swp", "a copy of a source file"),
        ("server.key", "*.key"),
        ("shop.p12", "*.p12"),
    ] {
        let dir = TempDir::new("sdt-pack");
        let out_dir = TempDir::new("sdt-pack-out");
        site(dir.path(), &minimal(""));
        put(dir.path(), "index.html", "x");
        put(dir.path(), ".env.example", "K=");
        let out = out_dir.path().join("x.sdt");
        run(dir.path(), &out).unwrap();
        // The body of a key without its first line: what no text says of itself is judged by its name.
        put(dir.path(), name, "MIIEvQIBADANBgkqhkiG9w0BAQEFAASC");
        let error = fails(run(dir.path(), &out_dir.path().join("y.sdt")), "sdt-secret-name", &format!("{name} looks like a secret (it matches "));
        assert!(error.detail.contains(rule), "{error}");
        // What holds no key is none, whatever its name says.
        if name == "server.key" {
            put(dir.path(), name, "PK\u{3}\u{4}a talk");
            run(dir.path(), &out_dir.path().join("z.sdt")).unwrap();
        }
    }
}
