use std::{cell::RefCell, io::Cursor, path::Path};

use azlin_agent_kit::rpc::{MOST_MESSAGE_BYTES, MOST_TEXT_BYTES, TOKEN_BUDGET};
use azul_storage::testing::TempDir;
use serde_json::json;

use super::*;
use crate::{cli::Vars, keychain::Keychain, store::Store};

const NOW: u64 = 1_800_000_000;

/// Writes down the words of every command and answers as it was told; it knows the network `main`, the server `web1`, and `both`.
struct Fake {
    ran: RefCell<Vec<(String, u64)>>,
    answer: Ended,
}

impl Fake {
    fn new(exit: i32, out: &str, err: &str) -> Fake {
        Fake { ran: RefCell::new(Vec::new()), answer: Ended { exit, out: out.to_string(), err: err.to_string() } }
    }

    fn ran(&self) -> Vec<String> {
        self.ran.borrow().iter().map(|(line, _)| line.clone()).collect()
    }
}

impl Program for Fake {
    fn run(&self, words: &[String], now: u64) -> Ended {
        self.ran.borrow_mut().push((words.join(" "), now));
        self.answer.clone()
    }

    fn known(&self, name: &str) -> (bool, bool) {
        (matches!(name, "main" | "both"), matches!(name, "web1" | "both"))
    }
}

fn request(id: u64, method: &str, params: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string()
}

fn call(id: u64, tool: &str, args: Value) -> String {
    request(id, "tools/call", json!({ "name": tool, "arguments": args }))
}

/// Sends the lines as a client does and gives the answers.
fn ask(server: &Server<'_>, lines: &[String]) -> Vec<Value> {
    let mut out = Vec::new();
    server.serve(&mut Cursor::new(lines.join("\n").into_bytes()), &mut out, &|| NOW * 1000).unwrap();
    String::from_utf8(out).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect()
}

/// The text of one call, and whether it is a failed one.
fn one(server: &Server<'_>, tool: &str, args: Value) -> (String, bool) {
    let answer = ask(server, &[call(1, tool, args)]).remove(0);
    let result = &answer["result"];
    (result["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{answer}")).to_string(), result["isError"].as_bool().unwrap())
}

/// The command that a call runs on a server object that knows the names of [`Fake`].
fn line_of(tool: &str, args: Value) -> String {
    let fake = Fake::new(0, "ok\n", "");
    let (text, failed) = one(&Server { program: &fake, root: None }, tool, args);
    assert_eq!((text.as_str(), failed), ("ok", false));
    let ran = fake.ran.borrow();
    assert_eq!((ran.len(), ran[0].1), (1, NOW), "one command, with the time of the call");
    ran[0].0.clone()
}

/// What a call answers that must run nothing.
fn nothing_ran(tool: &str, args: Value) -> (String, bool) {
    let fake = Fake::new(0, "ok", "");
    let answer = one(&Server { program: &fake, root: None }, tool, args.clone());
    assert!(fake.ran().is_empty(), "{tool} {args}: {:?}", fake.ran());
    answer
}

#[test]
fn a_client_is_told_the_six_tools_under_the_budget_of_tokens() {
    let fake = Fake::new(0, "", "");
    let answers = ask(&Server { program: &fake, root: None }, &[request(1, "initialize", json!({ "protocolVersion": "2025-06-18" })), request(2, "tools/list", json!({}))]);
    assert_eq!(answers[0]["result"]["serverInfo"]["name"], "azproxy");
    let tools = answers[1]["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.iter().map(|tool| tool["name"].as_str().unwrap()).collect::<Vec<_>>(), ["azproxy_sites", "azproxy_status", "azproxy_versions", "azproxy_deploy", "azproxy_rollout", "azproxy_rollback"]);
    assert!(tools.iter().all(|tool| tool["inputSchema"]["type"] == "object"), "every schema is JSON");
    assert!(rpc::tokens(&SPEC) <= TOKEN_BUDGET, "{} tokens", rpc::tokens(&SPEC));
}

#[test]
fn the_list_of_the_sites_is_site_list() {
    assert_eq!(line_of("azproxy_sites", json!({})), "site list");
    assert_eq!(line_of("azproxy_sites", json!({ "on": "main" })), "site list --network main");
}

#[test]
fn the_status_is_status() {
    assert_eq!(line_of("azproxy_status", json!({ "on": "" })), "status");
    assert_eq!(line_of("azproxy_status", json!({ "on": "web1" })), "status --proxy web1");
}

#[test]
fn the_versions_of_a_site_are_site_show() {
    assert_eq!(line_of("azproxy_versions", json!({ "site": "a.test", "on": "network:both" })), "site show a.test --network both");
    assert!(nothing_ran("azproxy_versions", json!({})).0.contains("site is needed"));
}

#[test]
fn a_deploy_is_staged_and_says_what_it_does_before_it_does_it() {
    let args = json!({ "path": "./my site", "site": "a.test", "on": "main" });
    let (text, failed) = nothing_ran("azproxy_deploy", args.clone());
    assert!(!failed && text.starts_with("Nothing was changed. This call puts ./my site on every server of the network main as a new version of a.test that no visitor sees yet"), "{text}");
    assert!(text.contains("the very first version of a site goes live for everybody at once") && text.ends_with("confirm: true."), "{text}");
    let mut sure = args;
    sure["confirm"] = json!(true);
    assert_eq!(line_of("azproxy_deploy", sure), "deploy ./my site --percent 0 --site a.test --network main");
    for path in ["--root", "-x", "https://drive.azlin.io/l/abc#pk=1", ""] {
        assert!(nothing_ran("azproxy_deploy", json!({ "path": path, "confirm": true })).1, "{path:?}");
    }
}

#[test]
fn a_rollout_step_names_who_will_see_the_version() {
    let step = |percent: u64, more: Value| {
        let mut args = json!({ "site": "a.test", "percent": percent, "on": "web1" });
        for (name, value) in more.as_object().unwrap() {
            args[name.as_str()] = value.clone();
        }
        args
    };
    let effect = |args: Value| nothing_ran("azproxy_rollout", args).0;
    assert!(effect(step(25, json!({ "version": 7 }))).contains("gives version 7 of a.test to 25 of every 100 visitors, on the server web1"));
    assert!(effect(step(100, json!({ "confirm": false }))).contains("gives the version that is staged of a.test to every visitor"));
    assert!(effect(step(0, json!({}))).contains("to no visitor"));
    assert_eq!(line_of("azproxy_rollout", step(25, json!({ "version": 7, "confirm": true }))), "deploy --percent 25 --site a.test --version 7 --proxy web1");
    for bad in [json!({ "site": "a.test", "confirm": true }), json!({ "site": "a.test", "percent": 101, "confirm": true }), json!({ "site": "a.test", "percent": -1, "confirm": true }), json!({ "percent": 5, "confirm": true })] {
        assert!(nothing_ran("azproxy_rollout", bad.clone()).1, "{bad}");
    }
    assert!(nothing_ran("azproxy_rollout", step(5, json!({ "confirm": "yes" }))).1, "only true confirms");
}

#[test]
fn a_rollback_says_that_every_visitor_goes_back() {
    let (text, failed) = nothing_ran("azproxy_rollback", json!({ "site": "a.test" }));
    assert!(!failed && text.contains("sends every visitor of a.test back to the version before, on the servers of the site"), "{text}");
    assert_eq!(line_of("azproxy_rollback", json!({ "site": "a.test", "confirm": true })), "rollback --site a.test");
}

#[test]
fn a_word_of_a_call_is_never_a_flag_of_the_command() {
    for (tool, args) in [
        ("azproxy_sites", json!({ "on": "--root" })),
        ("azproxy_sites", json!({ "on": "nobody" })),
        ("azproxy_sites", json!({ "on": "both" })),
        ("azproxy_sites", json!({ "on": "server:main" })),
        ("azproxy_sites", json!({ "on": 5 })),
        ("azproxy_versions", json!({ "site": "--json" })),
        ("azproxy_versions", json!({ "site": "a.test\n--root" })),
        ("azproxy_deploy", json!({ "path": "a\u{0}b", "confirm": true })),
        ("azproxy_deploy", json!({ "path": "x".repeat(MOST_WORD_BYTES + 1), "confirm": true })),
    ] {
        assert!(nothing_ran(tool, args.clone()).1, "{tool} {args}");
    }
}

#[test]
fn a_command_that_fails_is_a_failed_call_with_the_reason_and_a_long_answer_is_cut() {
    let fake = Fake::new(75, "web1 ok\n", &format!("{}\nazproxy: web2 does not answer\n", "é".repeat(4000)));
    let (text, failed) = one(&Server { program: &fake, root: None }, "azproxy_status", json!({}));
    assert!(failed && text.ends_with("azproxy: web2 does not answer\nweb1 ok") && text.len() < MOST_WHY_BYTES + 50, "{text}");
    let long = Fake::new(0, &"line of a site\n".repeat(2000), "");
    let (text, _) = one(&Server { program: &long, root: None }, "azproxy_sites", json!({}));
    assert!(text.len() < MOST_TEXT_BYTES + 200 && text.ends_with(SPEC.cut_note), "{}", text.len());
}

#[test]
fn an_unknown_tool_and_a_line_that_is_too_long_are_errors_and_the_next_message_is_answered() {
    let fake = Fake::new(0, "ok", "");
    let answers = ask(&Server { program: &fake, root: None }, &[call(1, "azproxy_remove", json!({ "site": "a.test", "confirm": true })), "x".repeat(MOST_MESSAGE_BYTES + 1), "not json".to_string(), call(4, "azproxy_sites", json!({}))]);
    assert_eq!((answers[0]["error"]["code"].as_i64(), answers[0]["error"]["message"].as_str()), (Some(-32602), Some("no tool azproxy_remove")));
    assert_eq!((answers[1]["error"]["code"].as_i64(), answers[2]["error"]["code"].as_i64()), (Some(-32600), Some(-32700)));
    assert_eq!(answers[3]["result"]["content"][0]["text"], "ok");
    assert_eq!(fake.ran(), ["site list"]);
}

/// A proxy of this computer in `lib` that takes the records of the control key of the home beside it, and the folder of a site.
fn proxy_here(dir: &TempDir) -> (Env, std::path::PathBuf, std::path::PathBuf) {
    let env = Env { home: Some(dir.path().join("home")), keychain: Keychain::files(), exe_dir: None, ssh_dir: None, #[cfg(feature = "install")] ssh: None, host_name: None, vars: Vars::default(), resolve: None, now: NOW, stdin: None, allow_classical_kex: false, heard: Default::default(), patience: Default::default(), cloudflare_api: None };
    let root = dir.path().join("lib");
    let run = |line: &[&str]| {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        assert_eq!(cli::run(&words(line), &env, &mut out, &mut err), 0, "{line:?}: {}", String::from_utf8_lossy(&err));
        String::from_utf8(out).unwrap()
    };
    let at = |path: &Path| path.display().to_string();
    run(&["keygen", "--root", &at(&root)]);
    let key = dir.path().join("control.pub");
    std::fs::write(&key, run(&["control-key"])).unwrap();
    run(&["trust", &at(&key), "--root", &at(&root)]);
    let site = dir.path().join("site");
    run(&["template", "init", "static", &at(&site)]);
    let text = std::fs::read_to_string(site.join("azproxy.json")).unwrap().replace("site.example.org", "pages.test");
    std::fs::write(site.join("azproxy.json"), text).unwrap();
    (env, root, site)
}

#[test]
fn the_tools_deploy_roll_out_and_roll_back_on_a_proxy_of_this_computer_and_print_no_secret() {
    let dir = TempDir::new("azproxy-mcp");
    let (env, root, site) = proxy_here(&dir);
    let here = Here { env: &env };
    let server = Server { program: &here, root: Some(root.display().to_string()) };
    let mut said = String::new();
    let mut go = |tool: &str, args: Value| {
        let (text, failed) = one(&server, tool, args);
        assert!(!failed, "{tool}: {text}");
        said.push_str(&text);
        text
    };
    let deploy = json!({ "path": site.display().to_string(), "confirm": true });
    go("azproxy_deploy", deploy.clone());
    std::fs::write(site.join("second.html"), "<h1>second</h1>").unwrap();
    let staged = go("azproxy_deploy", deploy);
    assert!(staged.contains("nobody sees it yet"), "{staged}");
    let store = Store::new(&root).site("pages.test").unwrap();
    // The signed record is in the plan of the site, which the proxy follows when it serves.
    let share = || crate::plan::Plan::load(&store).unwrap().rollout.map(|rollout| rollout.percent);
    assert_eq!(share(), Some(0));
    assert!(go("azproxy_sites", json!({})).contains("pages.test"));
    let versions = go("azproxy_versions", json!({ "site": "pages.test" }));
    assert!(versions.contains("pages.test") && versions.contains("staged"), "{versions}");
    go("azproxy_status", json!({}));
    assert!(go("azproxy_rollout", json!({ "site": "pages.test", "percent": 100, "confirm": true })).contains("live for everybody"));
    assert_eq!(share(), Some(100));
    // A running proxy makes the version of a share of 100 the live one; none runs in this test, so it is done here.
    store.set_current(&store.versions().pop().unwrap()).unwrap();
    assert!(one(&server, "azproxy_rollback", json!({ "site": "pages.test" })).0.starts_with("Nothing was changed."));
    assert_eq!(share(), Some(100));
    go("azproxy_rollback", json!({ "site": "pages.test", "confirm": true }));
    assert_eq!(share(), Some(0));
    assert!(one(&server, "azproxy_sites", json!({ "on": "main" })).1, "a server of one proxy has no other");
    // Every secret of the owner and of the proxy is a line of one of these files.
    for folder in [env.home.clone().unwrap(), root.clone()] {
        for entry in std::fs::read_dir(folder).unwrap().flatten().filter(|entry| entry.path().is_file()) {
            let text = std::fs::read_to_string(entry.path()).unwrap_or_default();
            for word in text.split_whitespace().filter(|word| word.len() >= 40) {
                assert!(!said.contains(word), "a line of {} is in an answer", entry.path().display());
            }
        }
    }
    assert!(!said.contains("azp-preview="), "no preview link");
}

#[test]
fn the_verb_prints_its_tools_and_serves_until_the_input_ends() {
    let dir = TempDir::new("azproxy-mcp");
    let (env, root, _) = proxy_here(&dir);
    let mut out = Vec::new();
    command(&env, None, true, &mut Cursor::new(Vec::new()), &mut out).unwrap();
    assert!(String::from_utf8(out).unwrap().contains("azproxy_rollout: Gives a version"));
    let mut out = Vec::new();
    let lines = format!("{}\n", call(1, "azproxy_sites", json!({})));
    assert_eq!(command(&env, Some(&root.display().to_string()), false, &mut Cursor::new(lines.into_bytes()), &mut out).unwrap(), 0);
    let answer: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(answer["result"]["isError"], false, "{answer}");
}
