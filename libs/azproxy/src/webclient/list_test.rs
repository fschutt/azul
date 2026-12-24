use azul_storage::testing::TempDir;

use super::*;
use crate::webclient::desk::tests::{app_files, load, php_site, APP, PHP};

fn read(site: &Site) -> Value {
    serde_json::from_str(&of(site).expect("a list")).unwrap()
}

#[test]
fn a_packed_app_lists_its_files_its_routes_and_what_it_needs_first() {
    let dir = TempDir::new("azproxy-list-app");
    let site = load(dir.path(), APP, 1, &app_files("a{}"));
    let list = read(&site);
    assert_eq!((list["azl"].as_u64(), list["kind"].as_str()), (Some(1), Some("app")));
    let names: Vec<&String> = list["files"].as_object().unwrap().keys().collect();
    assert_eq!(names, ["/404.html", "/app.css", "/az/fw/engine-0a1b2c3d.wasm", "/index.html", "/pages/about.html"], "big.bin is no framework file and too large to keep");
    assert_eq!(list["files"]["/app.css"], json!([azlin_sdt::text::hex(&azul_crypto::compat::sha256(b"a{}")), 3, "text/css; charset=utf-8"]));
    assert_eq!(list["start"], json!(["/az/fw/engine-0a1b2c3d.wasm", "/index.html", "/pages/about.html"]));
    assert_eq!(list["routes"], json!([["/", "/index.html"], ["/about", "/pages/about.html"], ["/user/:id", "/index.html"]]));
    assert_eq!((list["never"].clone(), list["headers"].clone()), (json!([]), json!([["/*", { "Referrer-Policy": "same-origin" }]])));
    assert!(list.get("php").is_none());
}

#[test]
fn a_picture_is_listed_with_its_other_forms_and_a_form_has_no_address() {
    let dir = TempDir::new("azproxy-list-forms");
    let mut files = app_files("a{}");
    files.extend([("a.png", vec![b'P'; 900]), ("_azl/pic/avif/a.png", vec![b'A'; 90]), ("_azl/pic/webp/a.png", vec![b'W'; 300]), ("b.png", vec![b'B'; 900])]);
    let list = read(&load(dir.path(), APP, 1, &files));
    let digest = |bytes: &[u8]| azlin_sdt::text::hex(&azul_crypto::compat::sha256(bytes));
    assert_eq!(list["files"]["/a.png"], json!([digest(&[b'P'; 900]), 900, "image/png"]));
    assert_eq!(list["forms"], json!({ "/a.png": [[digest(&[b'A'; 90]), 90, "image/avif"], [digest(&[b'W'; 300]), 300, "image/webp"]] }));
    assert!(!list["files"].as_object().unwrap().keys().any(|name| name.starts_with("/_azl/pic")));
    assert!(read(&load(dir.path(), APP, 2, &app_files("a{}"))).get("forms").is_none(), "a version without pictures says nothing of forms");
}

#[test]
fn the_list_is_the_same_for_the_same_files_and_another_for_others() {
    let dir = TempDir::new("azproxy-list-same");
    let (one, two, three) = (load(dir.path(), APP, 1, &app_files("a")), load(dir.path(), APP, 2, &app_files("a")), load(dir.path(), APP, 3, &app_files("b")));
    assert_eq!(of(&one), of(&two), "a build with a higher number and the same files is no new version for a browser");
    assert_ne!(of(&one), of(&three));
}

#[test]
fn a_php_site_lists_no_script_no_closed_file_and_nothing_that_only_the_server_may_say() {
    let dir = TempDir::new("azproxy-list-php");
    let mut files = php_site(true);
    files.push(("_azl/statements.toml", b"x".to_vec()));
    let list = read(&load(dir.path(), PHP, 1, &files));
    let names: Vec<&String> = list["files"].as_object().unwrap().keys().collect();
    assert_eq!(names, ["/_azl/app/77.pak", "/_azl/rt/0a1b/host.js", "/_azl/rt/0a1b/intl.so", "/_azl/rt/0a1b/php.js", "/_azl/rt/0a1b/php.wasm", "/css/a.css"], "no PHP source, no file outside the static folders, nothing that is denied");
    assert_eq!(list["start"], json!(["/_azl/rt/0a1b/php.wasm", "/_azl/rt/0a1b/php.js", "/_azl/rt/0a1b/host.js", "/_azl/app/77.pak"]));
    assert_eq!(list["pages"], json!([["/wp-admin/*", "server"], ["/blog/*", "browser"]]));
    assert_eq!(list["never"], json!(["/.git*", "/css/secret.css", "/install.php", "/old/*", "/u/*"]));
    assert_eq!(list["headers"], json!([["/*", { "Referrer-Policy": "origin" }]]));
    assert_eq!((list["php"]["runs"].as_str(), list["php"]["wasm"].as_str(), list["php"]["pak"].as_str()), (Some("browser"), Some("/_azl/rt/0a1b/php.wasm"), Some("/_azl/app/77.pak")));
}

#[test]
fn a_php_site_that_runs_on_the_server_or_has_no_runtime_has_no_list() {
    let dir = TempDir::new("azproxy-list-none");
    assert_eq!(of(&load(dir.path(), PHP, 1, &php_site(false))), None);
    let server = PHP.replace("\"runs\": \"browser\"", "\"runs\": \"server\"");
    assert_eq!(of(&load(dir.path(), &server, 2, &php_site(true))), None);
    let one_page = server.replace("\"render\": \"1h\"", "\"runs\": \"browser\"");
    assert_eq!(read(&load(dir.path(), &one_page, 3, &php_site(true)))["pages"], json!([["/wp-admin/*", "server"], ["/blog/*", "browser"]]));
}

#[test]
fn a_list_has_an_end() {
    let dir = TempDir::new("azproxy-list-many");
    let names: Vec<String> = (0..MAX_FILES + 50).map(|at| format!("f/{at:05}.txt")).collect();
    let mut files: Vec<(&str, Vec<u8>)> = names.iter().map(|name| (name.as_str(), b"x".to_vec())).collect();
    files.extend([("index.html", b"<html>".to_vec()), ("z/fw.txt", b"z".to_vec())]);
    let list = read(&load(dir.path(), APP, 1, &files));
    assert_eq!(list["files"].as_object().unwrap().len(), MAX_FILES);
}

#[test]
fn a_rule_with_a_name_is_widened_and_never_narrowed() {
    assert_eq!((widened("/a/:b/c"), widened("/:a"), widened("/a/*"), widened("*.html")), ("/a/*".to_string(), "/*".to_string(), "/a/*".to_string(), "*.html".to_string()));
}
