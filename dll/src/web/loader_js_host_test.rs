//! The loader's host registry (B3 R3): the import `__az_host_request`, the handler registry, the
//! answer through `AzStartup_answer`, and the request entries it loads (R4). The string tests read
//! the generated loader; the node test runs its host-request part against a mock mini
//! (`host_request_harness.js`).
//!
//! Paths go through `crate::web`, so the file also runs from `dll/tests/web_loader_host.rs`.

use std::{path::Path, process::Command};

use crate::web::{
    eventloop::{REQUEST_STATUS_ANSWERED, REQUEST_STATUS_NO_ENTRIES, REQUEST_STATUS_PUMP_FAILED},
    loader_js::{generate_loader_js, host_request_js},
    REQUEST_ENTRIES,
};

/// `var NAME = N;` of a script, tolerating alignment padding.
fn js_var(js: &str, name: &str) -> u32 {
    let decl = js
        .lines()
        .map(str::trim_start)
        .find(|l| l.starts_with(&format!("var {name} ")) || l.starts_with(&format!("var {name}=")))
        .unwrap_or_else(|| panic!("the script declares no {name}"));
    let rhs = decl.split('=').nth(1).map(|r| r.trim().trim_end_matches(';').trim()).unwrap_or("");
    rhs.strip_prefix("0x")
        .map_or_else(|| rhs.parse().ok(), |hex| u32::from_str_radix(hex, 16).ok())
        .unwrap_or_else(|| panic!("could not parse a value from {decl:?}"))
}

#[test]
fn the_loader_carries_the_host_request_part_and_wires_the_import_into_both_import_objects() {
    let js = generate_loader_js();
    assert!(js.contains(host_request_js()), "the host-request part is in the loader");
    assert!(!js.contains("@@AZ_HOST_REQUEST_JS@@"), "the marker is replaced");
    assert_eq!(
        js.matches("__az_host_request: azHost.request,").count(),
        2,
        "mini's and every callback module's imports serve the request (not the stub Proxy)"
    );
    assert!(js.contains("var azHost = azMakeHostRegistry({"));
    assert!(js.contains("window.azRegisterHostHandler = azHost.register;"));
}

#[test]
fn the_registry_answers_later_through_mini_and_has_echo_built_in() {
    let js = host_request_js();
    assert!(js.contains("handlers['echo'] = function(args) { return args; };"), "echo is built in");
    assert!(js.contains("queueMicrotask"), "answers go in on a later microtask");
    assert!(js.contains("mini.AzStartup_answer("), "the answer goes to mini");
    assert!(js.contains("answer(id, empty, 0)"), "a missing or failed handler answers ok = 0");
    assert!(js.contains(".slice()"), "the message is copied before the lifted caller drops it");
    assert!(!js.contains("passkey"), "no passkey handler yet (a later task)");
}

#[test]
fn the_registry_status_bits_match_mini() {
    let js = host_request_js();
    assert_eq!(js_var(js, "AZ_REQUEST_STATUS_ANSWERED"), REQUEST_STATUS_ANSWERED);
    assert_eq!(js_var(js, "AZ_REQUEST_STATUS_PUMP_FAILED"), REQUEST_STATUS_PUMP_FAILED);
    assert_eq!(js_var(js, "AZ_REQUEST_STATUS_NO_ENTRIES"), REQUEST_STATUS_NO_ENTRIES);
    // the counter `azUnmatchedDispatches` reads and the dispatchers write (262488)
    assert_eq!(js_var(js, "AZ_UNMATCHED_DISPATCH_COUNT"), 0x40158);
}

#[test]
fn the_loader_loads_the_request_entries_by_their_names_and_hands_mini_their_slots() {
    let js = generate_loader_js();
    for (name, _) in REQUEST_ENTRIES {
        assert!(js.contains(&format!("'{name}'")), "the loader looks for {name}");
    }
    assert!(js.contains("await azLoadRequestEntries();"));
    assert!(js.contains("if (!entry.client_side)"), "a no-op module stays out of the table");
    assert!(js.contains(
        "azMini.AzStartup_setRequestEntries(azState, azRequestAnswerTableIdx, azRequestPumpTableIdx);"
    ));
    // the entries are instantiated before init, like every module (data segments)
    let load = js.find("await azLoadRequestEntries();").expect("loaded");
    let init = js.find("azState = azMini.AzStartup_init(0, 0);").expect("init");
    let set = js.find("azMini.AzStartup_setRequestEntries(").expect("set");
    assert!(load < init && init < set);
}

/// `node`, if the machine has it. `AZ_REQUIRE_NODE=1` turns a missing node into a failure.
fn node() -> Option<()> {
    if Command::new("node").arg("--version").output().is_ok() {
        return Some(());
    }
    assert!(
        std::env::var_os("AZ_REQUIRE_NODE").is_none(),
        "AZ_REQUIRE_NODE is set and node does not start"
    );
    eprintln!("SKIPPED: node is not on this machine; the string tests above still ran");
    None
}

#[test]
fn under_node_a_handler_is_called_with_the_args_and_answered_through_mini() {
    if node().is_none() {
        return;
    }
    let harness = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/web/host_request_harness.js");
    let out = Command::new("node")
        .arg(&harness)
        .env("AZ_HOST_JS_SRC", host_request_js())
        .output()
        .expect("node starts");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "the host-request harness failed:\n{}{stdout}",
        String::from_utf8_lossy(&out.stderr)
    );
    let line = stdout.trim();
    let checks: u32 = line
        .strip_prefix("ok ")
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("the harness printed {line:?}"));
    assert_eq!(checks, 18, "every check ran: {line}");
}
