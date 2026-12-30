#[path = "../../../scripts/ci/leave_out.rs"]
mod leave_out;

use leave_out::{leave_out, Needs};
use azul_storage::testing::TempDir;

use super::*;
use crate::text::base64_std;

#[test]
fn the_baselines_name_known_features_once_each() {
    let mut names: Vec<&str> = FEATURES.iter().map(|feature| feature.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), FEATURES.len());
    assert_eq!(server_baseline(), ["es2020"]);
    assert_eq!(client_baseline(), ["es2020", "service-worker", "wasm", "wasm-bulk-memory", "wasm-simd", "wasm-exnref"]);
    assert!(server_baseline().iter().chain(client_baseline().iter()).all(|name| feature(name).is_some()));
    assert!(feature("webgpu").is_none());
}

#[test]
fn the_script_is_es5_without_eval_and_without_a_request() {
    let text = script(&client_baseline());
    for banned in ["=>", "let ", "const ", "`", "class ", "eval(", "Function(", "?.", "??", "fetch(", "XMLHttpRequest", "import(", "innerHTML", "document.write"] {
        assert!(!text.contains(banned), "{banned} in the script");
    }
    assert!(text.is_ascii());
    assert!(text.contains(UPDATE_URL) && text.contains("Ihr Browser ist veraltet") && text.contains("Your browser is out of date"));
    for name in client_baseline() {
        assert!(text.contains(feature(name).unwrap().probe), "{name}");
    }
    assert!(!text.contains(feature("passkeys").unwrap().probe), "a feature off the list is not probed");
}

#[test]
fn the_name_and_the_hash_follow_the_bytes() {
    let server = script(&server_baseline());
    let client = script(&client_baseline());
    assert_eq!(server, script(&server_baseline()), "the same list makes the same bytes");
    assert_ne!(file_name(&server), file_name(&client));
    let name = file_name(&server);
    assert!(name.starts_with("azl-check.") && name.ends_with(".js") && name.len() == "azl-check.".len() + 8 + 3, "{name}");
    assert_eq!(hash_source(&server), format!("sha256-{}", base64_std(&sha256_parts(&[server.as_bytes()]))));
    assert_eq!(tag(&server, "/"), format!("<script src=\"/{name}\" integrity=\"{}\" defer></script>", hash_source(&server)));
}

#[test]
fn the_tag_goes_before_the_end_of_the_head_or_after_the_body_tag() {
    let tag = "<script src=\"/azl-check.00000000.js\"></script>";
    assert_eq!(inject(b"<html><HEAD><title>x</title></HEAD><body>y</body></html>", tag).unwrap(), format!("<html><HEAD><title>x</title>{tag}</HEAD><body>y</body></html>").into_bytes());
    assert_eq!(inject(b"<body class=\"a\">y</body>", tag).unwrap(), format!("<body class=\"a\">{tag}y</body>").into_bytes());
    assert_eq!(inject(b"<h1>a fragment</h1>", tag), None);
    assert_eq!(inject(format!("<head>{tag}</head>").as_bytes(), tag), None, "a page holds one check");
    assert_eq!(inject(b"<body", tag), None, "a body tag without its end");
    assert!(is_page("/index.html") && is_page("/A.HTM"));
    for other in ["/app.js", "/data.json", "/logo.svg", "/feed.xml", "/index.php", "/html"] {
        assert!(!is_page(other), "{other}");
    }
}

#[test]
fn the_csp_gains_the_hash_only_where_the_file_would_be_blocked() {
    let hash = "sha256-AAAA";
    assert_eq!(csp_with_hash("default-src 'self'; img-src *", hash), None, "'self' runs the file");
    assert_eq!(csp_with_hash("script-src 'self' https://cdn.example.org", hash), None);
    assert_eq!(csp_with_hash("img-src 'self'", hash), None, "nothing restricts scripts");
    assert_eq!(csp_with_hash("script-src 'nonce-r4nd' 'strict-dynamic'; object-src 'none'", hash).unwrap(), "script-src 'nonce-r4nd' 'strict-dynamic' 'sha256-AAAA'; object-src 'none'");
    assert_eq!(csp_with_hash("script-src 'sha256-BBBB'", hash).unwrap(), "script-src 'sha256-BBBB' 'sha256-AAAA'");
    assert_eq!(csp_with_hash("script-src 'sha256-AAAA'", hash), None, "the hash is there once");
    assert_eq!(csp_with_hash("script-src 'unsafe-inline'", hash), None, "a hash would stop the inline scripts");
    assert_eq!(csp_with_hash("default-src 'none'; style-src 'self'", hash).unwrap(), "default-src 'none'; style-src 'self'; script-src 'sha256-AAAA'");
    assert_eq!(csp_with_hash("default-src https://a.example.org 'strict-dynamic';", hash).unwrap(), "default-src https://a.example.org 'strict-dynamic'; script-src https://a.example.org 'strict-dynamic' 'sha256-AAAA'");
    let both = csp_with_hash("script-src-elem 'strict-dynamic'; script-src 'self'", hash).unwrap();
    assert_eq!(both, "script-src-elem 'strict-dynamic' 'sha256-AAAA'; script-src 'self'");
}

#[test]
fn the_author_keys_are_taken_out_and_every_other_line_stays() {
    let text = "format = 2\n[package]\nroot = \"app\"\nbrowser_check = false # off\nbrowser_baseline = [\n  \"es2020\", # pages\n  \"wasm\",\n]\nexclude = [\"*.map\"]\n\n[routes]\nbrowser_check = 1\n";
    assert_eq!(strip_author_keys(text), "format = 2\n[package]\nroot = \"app\"\nexclude = [\"*.map\"]\n\n[routes]\nbrowser_check = 1\n", "a key of another table is that table's");
    let one_line = "[package]\nbrowser_baseline = [\"es2020\"]\nroot = \".\"";
    assert_eq!(strip_author_keys(one_line), "[package]\nroot = \".\"");
    let plain = "format = 2\r\n[package]\r\nroot = \".\"\r\n";
    assert_eq!(strip_author_keys(plain), plain);
}

/// The script in Node (`node`, or the one that `AZL_TEST_NODE` names) against a stub page: a new browser sees nothing, an old
/// one the bar in its language, a closed bar stays closed, and the WebAssembly probes are modules that a real engine accepts.
#[test]
fn the_script_runs_in_node_against_a_stub_page_and_a_closed_bar_stays_closed() {
    let node = std::env::var_os("AZL_TEST_NODE").unwrap_or_else(|| "node".into());
    // Node says where its program is: the test starts it without variables, and so without the PATH that found it here
    let Ok(said) = std::process::Command::new(&node).args(["-p", "process.execPath"]).output() else {
        leave_out(Needs::Node, "it does not start; AZL_TEST_NODE names another one");
        return;
    };
    assert!(said.status.success(), "{}", String::from_utf8_lossy(&said.stderr));
    let node = String::from_utf8(said.stdout).unwrap().trim().to_string();
    let dir = TempDir::new("sdt-browser-check");
    let server = dir.path().join("server.js");
    let client = dir.path().join("client.js");
    std::fs::write(&server, script(&server_baseline())).unwrap();
    std::fs::write(&client, script(&client_baseline())).unwrap();
    let probes: Vec<String> = FEATURES.iter().filter(|feature| feature.probe.starts_with("w([")).map(|feature| format!("[{:?}, {}]", feature.name, &feature.probe[2..feature.probe.len() - 1])).collect();
    let harness = format!("{HARNESS}\nvar probes = [{}];\n{MAIN}", probes.join(", "));
    let runner = dir.path().join("harness.cjs");
    std::fs::write(&runner, harness).unwrap();
    let run = |flags: &[&str]| {
        let mut command = std::process::Command::new(&node);
        command.args(flags).arg(&runner).arg(&server).arg(&client).env_clear();
        command.output().unwrap()
    };
    let mut output = run(&["--experimental-wasm-exnref"]);
    let exnref_flag = output.status.success();
    if !exnref_flag {
        output = run(&[]);
    }
    let text = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(output.status.success(), "{text}\n{}", String::from_utf8_lossy(&output.stderr));
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[..6], ["new: no bar", "old en: Your browser is out of date. Some features may not work. |Update|\u{d7}|https://azlin.io/docs/browsers", "old de: Ihr Browser ist veraltet. Einige Funktionen funktionieren m\u{f6}glicherweise nicht. |Aktualisieren", "closed: azl-browser-check=1, no bar", "closed again: no bar", "other site: bar"], "{text}");
    assert!(lines.contains(&"probe wasm-bulk-memory: true") && lines.contains(&"probe wasm-simd: true"), "{text}");
    assert!(lines.contains(&"probe broken: false"), "{text}");
    assert!(lines.contains(&"busy fast: no bar"), "a fast answer never shows the banner: {text}");
    assert!(lines.contains(&"busy slow: Busy, one moment \u{2026}|kept|gone"), "{text}");
    assert!(lines.contains(&"busy retry: Bitte versuchen Sie es in 3 s erneut. |Erneut versuchen|Bitte versuchen Sie es in 2 s erneut. |Erneut versuchen|retried 1|no bar"), "{text}");
    assert!(lines.contains(&"busy reload: null|1"), "{text}");
    if exnref_flag {
        assert!(lines.contains(&"probe wasm-exnref: true"), "{text}");
    }
}

/// A stub page for the script: the DOM calls it makes, a `localStorage` per site, and the features it probes.
const HARNESS: &str = r#""use strict";
const fs = require("fs");
const vm = require("vm");
function element(tag) {
  return { tag, id: "", style: {}, attributes: {}, children: [], parentNode: null, href: "",
    setAttribute(name, value) { this.attributes[name] = value; },
    appendChild(child) { child.parentNode = this; this.children.push(child); return child; },
    insertBefore(child, before) { child.parentNode = this; const at = this.children.indexOf(before); this.children.splice(at < 0 ? 0 : at, 0, child); return child; },
    removeChild(child) { this.children = this.children.filter((have) => have !== child); child.parentNode = null; return child; },
    get firstChild() { return this.children[0] || null; },
    text() { return this.children.map((child) => child.data !== undefined ? child.data : child.text()).join("|"); } };
}
function clock() {
  let now = 0, seq = 0, list = [];
  const sorted = () => list.sort((a, b) => a.at - b.at || a.id - b.id);
  return {
    setTimeout(f, ms) { const id = ++seq; list.push({ id, at: now + ms, f, every: 0 }); return id; },
    setInterval(f, ms) { const id = ++seq; list.push({ id, at: now + ms, f, every: ms }); return id; },
    clear(id) { list = list.filter((t) => t.id !== id); },
    advance(ms) {
      const end = now + ms;
      for (;;) {
        sorted();
        const t = list[0];
        if (!t || t.at > end) break;
        now = t.at;
        if (t.every) t.at += t.every; else list.shift();
        t.f();
      }
      now = end;
    },
  };
}
function page(source, store, lang, old) {
  const body = element("body");
  body.appendChild(element("main"));
  const document = { body, documentElement: { lang },
    createElement: element, createTextNode: (data) => ({ data }),
    getElementById: (id) => body.children.find((child) => child.id === id) || null,
    addEventListener() {} };
  const localStorage = { getItem: (key) => (key in store ? store[key] : null), setItem: (key, value) => { store[key] = String(value); } };
  const timers = clock();
  const location = { reloads: 0, reload() { this.reloads++; } };
  const context = { document, localStorage, navigator: { language: "en-US", serviceWorker: {} }, WebAssembly, Uint8Array, location,
    setTimeout: timers.setTimeout, setInterval: timers.setInterval, clearTimeout: timers.clear, clearInterval: timers.clear };
  context.window = context;
  vm.createContext(context);
  if (old) vm.runInContext("delete globalThis.BigInt;", context);
  vm.runInContext(source, context);
  const bar = document.getElementById("azl-browser-check");
  const busyBar = () => document.getElementById("azl-busy");
  return { bar, body, busy: context.__azlBusy, busyBar, timers, location };
}
"#;

const MAIN: &str = r#"const server = fs.readFileSync(process.argv[2], "utf8");
const client = fs.readFileSync(process.argv[3], "utf8");
const site = {};
console.log("new: " + (page(server, site, "en", false).bar ? "bar" : "no bar"));
const en = page(server, site, "en", true).bar;
console.log("old en: " + en.text() + "|" + en.children[1].href);
const de = page(server, {}, "de-DE", true).bar;
console.log("old de: " + de.children[0].text() + "|" + de.children[1].text());
const shown = page(server, site, "en", true);
shown.bar.children[2].onclick();
console.log("closed: azl-browser-check=" + site["azl-browser-check"] + ", " + (shown.body.children.indexOf(shown.bar) < 0 ? "no bar" : "bar"));
console.log("closed again: " + (page(server, site, "en", true).bar ? "bar" : "no bar"));
console.log("other site: " + (page(server, {}, "en", true).bar ? "bar" : "no bar"));
for (const [name, bytes] of probes) console.log("probe " + name + ": " + WebAssembly.validate(new Uint8Array(bytes)));
console.log("probe broken: " + WebAssembly.validate(new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0, 1, 4, 1, 96, 0, 0, 3, 2, 1, 0, 10, 4, 1, 2, 0, 0])));
page(client, {}, "en", false);
const fast = page(server, {}, "en", false);
fast.busy.wait("a"); fast.timers.advance(900); fast.busy.done("a"); fast.timers.advance(5000);
console.log("busy fast: " + (fast.busyBar() ? "bar" : "no bar"));
const slow = page(server, {}, "en", false);
slow.busy.wait("b"); slow.busy.wait("c"); slow.timers.advance(1000);
const shownText = slow.busyBar() ? slow.busyBar().text() : "none";
slow.busy.done("b");
const afterOne = slow.busyBar() ? "kept" : "gone";
slow.busy.done("c");
console.log("busy slow: " + shownText + "|" + afterOne + "|" + (slow.busyBar() ? "kept" : "gone"));
const full = page(server, {}, "de-DE", false);
let retried = 0;
full.busy.busy(3, function () { retried++; });
const first = full.busyBar().text();
full.timers.advance(1000);
const second = full.busyBar().text();
full.busyBar().children[1].onclick();
console.log("busy retry: " + first + "|" + second + "|retried " + retried + "|" + (full.busyBar() ? "bar" : "no bar"));
const reload = page(server, {}, "en", false);
reload.busy.busy(0);
reload.busyBar().children[1].onclick();
console.log("busy reload: " + reload.busyBar.call() + "|" + reload.location.reloads);
"#;
