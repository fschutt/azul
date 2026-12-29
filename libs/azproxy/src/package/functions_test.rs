use azlin_sdt::limits::Limits;
use azul_storage::testing::TempDir;

use super::*;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn shop(dir: &TempDir) {
    let app = dir.path().join("app/src");
    fs::create_dir_all(&app).unwrap();
    for (path, text) in [
        ("azproxy.json", include_str!("../../fixtures/shop/azproxy.json")),
        ("app/index.php", include_str!("../../fixtures/shop/app/index.php")),
        ("app/src/money.php", include_str!("../../fixtures/shop/app/src/money.php")),
        ("app/src/Db.php", include_str!("../../fixtures/shop/app/src/Db.php")),
        ("app/src/Cart.php", include_str!("../../fixtures/shop/app/src/Cart.php")),
        ("app/src/Payments.php", include_str!("../../fixtures/shop/app/src/Payments.php")),
        ("app/src/Checkout.php", include_str!("../../fixtures/shop/app/src/Checkout.php")),
    ] {
        fs::write(dir.path().join(path), text).unwrap();
    }
}

fn look(dir: &TempDir) -> Result<Halves, Failure> {
    let site = sitefile::read(dir.path(), VERSION, &Limits::default()).unwrap();
    prepare(dir.path(), &site.meta)
}

#[test]
fn the_shop_gets_its_loader_and_its_half_for_the_browser() {
    let dir = TempDir::new("pkg-fn");
    shop(&dir);
    // What an earlier run left goes.
    fs::create_dir_all(dir.path().join(".azproxy/browser/old")).unwrap();
    let halves = look(&dir).unwrap();
    assert_eq!(halves.own.len(), 1);
    assert_eq!(halves.own[0].0, FUNCTIONS_BOOT);
    assert!(String::from_utf8_lossy(&halves.own[0].1).contains("/src/Checkout.php"));
    let browser = dir.path().join(".azproxy/browser");
    assert!(browser.join("index.php").is_file() && !browser.join("src/Payments.php").exists() && !browser.join("old").exists());
    // The person's own files are as they were.
    assert_eq!(fs::read_to_string(dir.path().join("app/src/Checkout.php")).unwrap(), include_str!("../../fixtures/shop/app/src/Checkout.php"));
}

#[test]
fn a_function_that_must_stay_is_written_into_the_file_and_waits_for_a_person() {
    let dir = TempDir::new("pkg-fn");
    shop(&dir);
    let file = dir.path().join("azproxy.json");
    // The file as a person has it who does not know about server functions.
    let mut value: serde_json::Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    value.as_object_mut().unwrap().remove("server_functions");
    fs::write(&file, value.to_string()).unwrap();
    let error = look(&dir).unwrap_err();
    assert_eq!(error.code, "pkg-server-functions");
    assert!(error.message.contains("checkout.begin") && error.message.contains("proposed"), "{}", error.message);
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("\"proposed\"") && text.contains("Shop\\\\Checkout::begin"), "{text}");
    // Nothing is packaged before the person has said yes, and the second run adds nothing.
    let again = look(&dir).unwrap_err();
    assert!(again.message.contains("wait for you (checkout.begin)"), "{}", again.message);
    assert_eq!(fs::read_to_string(&file).unwrap(), text);
    let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
    value["server_functions"][0].as_object_mut().unwrap().remove("proposed");
    fs::write(&file, value.to_string()).unwrap();
    // No page calls the webhook, so it is not proposed. Its code would go to the browser with the rest of the class, and is stopped there.
    let hook = look(&dir).unwrap_err();
    assert!(hook.message.contains("src/Payments.php:14: it asks for PAY_HOOK_KEY"), "{}", hook.message);
    let paid = serde_json::json!({ "name": "checkout.paid", "code": "Shop\\Checkout::paid", "hook": ["Pay-Signature"] });
    value["server_functions"].as_array_mut().unwrap().push(paid);
    fs::write(&file, value.to_string()).unwrap();
    assert_eq!(look(&dir).unwrap().own.len(), 1);
}

#[test]
fn a_mistake_stops_the_package_with_its_place() {
    let dir = TempDir::new("pkg-fn");
    shop(&dir);
    fs::write(dir.path().join("app/admin.php"), "<?php echo getenv('PAY_KEY');").unwrap();
    let error = look(&dir).unwrap_err();
    assert!(error.message.contains("admin.php:1: it asks for PAY_KEY"), "{}", error.message);
}

#[test]
fn a_site_that_runs_on_the_server_needs_no_split() {
    let dir = TempDir::new("pkg-fn");
    shop(&dir);
    let file = dir.path().join("azproxy.json");
    let text = fs::read_to_string(&file).unwrap().replace("\"runs\": \"browser\"", "\"runs\": \"server\"");
    fs::write(&file, &text).unwrap();
    let halves = look(&dir).unwrap();
    assert_eq!((halves.own.len(), dir.path().join(".azproxy").exists()), (1, false));
}

/// The half for the browser is made anew at each run. What a link leads to is neither removed nor written.
#[cfg(unix)]
#[test]
fn the_half_for_the_browser_is_never_written_through_a_link() {
    use std::os::unix::fs::symlink;
    let (dir, ann) = (TempDir::new("functions-link"), TempDir::new("functions-link-ann"));
    shop(&dir);
    fs::create_dir(ann.path().join("browser")).unwrap();
    fs::write(ann.path().join("browser/photo"), "of Ann").unwrap();
    let is_whole = || fs::read_to_string(ann.path().join("browser/photo")).unwrap() == "of Ann" && fs::read_dir(ann.path().join("browser")).unwrap().count() == 1;
    let out = dir.path().join(".azproxy");
    symlink(ann.path(), &out).unwrap();
    let failure = look(&dir).unwrap_err();
    assert!(failure.code == "folder-link" && failure.message.contains(&out.display().to_string()), "{}", failure.message);
    assert!(is_whole());
    fs::remove_file(&out).unwrap();
    fs::create_dir(&out).unwrap();
    symlink(ann.path().join("browser"), out.join("browser")).unwrap();
    look(&dir).unwrap();
    assert!(is_whole() && out.join("browser/index.php").is_file());
    assert!(fs::symlink_metadata(out.join("browser")).unwrap().is_dir(), "the link gave its place to a folder");
}

/// A site of files whose functions are in a program that it brings.
fn with_a_program(dir: &TempDir, env: &serde_json::Value, program: &[u8]) {
    fs::create_dir_all(dir.path().join("public/server")).unwrap();
    fs::write(dir.path().join("public/index.html"), "<p>hello").unwrap();
    fs::write(dir.path().join("public/server/pay.wasm"), program).unwrap();
    let file = serde_json::json!({
        "format": 3,
        "kind": "static",
        "site": { "name": "Pay", "hosts": ["pay.example.test"] },
        "package": { "root": "public" },
        "server_functions": [{ "name": "checkout.begin", "code": "files/server/pay.wasm::checkout_begin", "who": ["anon"], "env": env }],
    });
    fs::write(dir.path().join("azproxy.json"), file.to_string()).unwrap();
}

#[test]
fn the_packaging_names_a_variable_that_the_program_asks_for_and_no_function_has() {
    let dir = TempDir::new("pkg-fn");
    with_a_program(&dir, &serde_json::json!({ "PAY_KEY": "${secret:PAY_KEY}" }), &variables::tests::program(&["PAY_KEY", "PAY_ADDRESS"]));
    let halves = look(&dir).unwrap();
    assert!(halves.own.is_empty(), "the loader is for PHP");
    let [note] = halves.notes.as_slice() else { panic!("{:?}", halves.notes) };
    assert!(note.contains("PAY_ADDRESS") && note.contains("files/server/pay.wasm") && !note.contains("PAY_KEY"), "{note}");
    with_a_program(&dir, &serde_json::json!({ "PAY_KEY": "${secret:PAY_KEY}", "PAY_ADDRESS": "pay@example.test" }), &variables::tests::program(&["PAY_KEY", "PAY_ADDRESS"]));
    assert_eq!(look(&dir).unwrap().notes, Vec::<String>::new());
}
