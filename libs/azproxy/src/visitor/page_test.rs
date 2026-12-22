use std::{path::Path, process::Command};

use super::*;

fn text(response: &Response) -> String {
    match &response.body {
        http::Body::Bytes(bytes) => String::from_utf8(bytes.clone()).unwrap(),
        _ => String::new(),
    }
}

#[test]
fn nothing_that_a_visitor_or_an_owner_writes_becomes_markup() {
    let evil = "\"><script>alert(1)</script>'&";
    let words = Words::of(Some("de"));
    let shown = Shown { to: evil, password: true, mail: true, provider: Some(evil), passkey: true, new_account: true, invite: Some(evil), app: true, login: evil, wrong: Some(("wrong", 0)) };
    let session = Session { id: String::new(), subject: String::new(), began: 0, ends: 0, claims: serde_json::Map::new(), name: evil.to_string(), mark: String::new() };
    let pages = [sign_in(&words, evil, &shown, 200, 1), account(&words, evil, &session, &[(evil.to_string(), evil.to_string())], true, 1), message(&words, evil, 410, "link-old", 1), waiting(&words, evil, 3, 1)];
    for page in &pages {
        let body = text(page);
        assert!(!body.contains("<script>") && !body.contains("alert(1)</script>'"), "{body}");
        assert!(!body.contains("<style") && !body.contains(" onclick") && !body.contains(" style="), "the policy allows no style or script in the page: {body}");
        assert_eq!(page.header("Content-Security-Policy"), Some(POLICY));
        assert_eq!((page.header("Cache-Control"), page.header("Referrer-Policy")), (Some("no-store"), Some("same-origin")));
    }
}

#[test]
fn the_text_on_the_button_can_be_read_on_every_colour() {
    assert!(style(Some("#000000")).contains("--ink:#fff") && style(Some("#ffee00")).contains("--ink:#111"));
    assert!(style(None).starts_with(":root{--accent:#1f5fbf;--ink:#fff}"));
    assert!(style(Some("#äää")).starts_with(":root{--accent:#1f5fbf"));
}

/// Runs `azl_harness.js` under node, with the database client of the relay when `client` names it. `None` when this computer has no node;
/// `AZ_REQUIRE_NODE=1` makes that a failure, as in the tests of the site.
fn harness(client: Option<&Path>) -> Option<String> {
    if Command::new("node").arg("--version").output().is_err() {
        assert!(std::env::var_os("AZ_REQUIRE_NODE").is_none(), "AZ_REQUIRE_NODE is set and node does not start");
        eprintln!("SKIPPED: node is not on this computer");
        return None;
    }
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/visitor");
    let mut node = Command::new("node");
    node.arg(folder.join("azl_harness.js")).env("AZL_JS", folder.join("azl.js")).env_remove("AZL_CLIENT_JS");
    if let Some(client) = client {
        node.env("AZL_CLIENT_JS", client);
    }
    let out = node.output().expect("node starts");
    assert!(out.status.success(), "the harness failed: {}", String::from_utf8_lossy(&out.stderr));
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The checks of the harness, so that one that is dropped by mistake is seen.
const CHECKS: usize = 75;
const CHECKS_WITH_CLIENT: usize = 145;

#[test]
fn the_script_of_the_page_signs_in_and_keeps_the_token_to_itself() {
    if let Some(said) = harness(None) {
        assert_eq!(said, format!("ok {CHECKS}"));
    }
}

#[test]
fn the_script_and_the_database_client_share_window_azl_in_either_order() {
    // As long as the relay has no client there is nothing to share with; from then on the file has to be there.
    if !include_str!("../relay/mod.rs").contains("mod client;") {
        return;
    }
    let client = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/relay/client.js");
    assert!(client.is_file(), "the client of the relay has moved: name its new place here");
    if let Some(said) = harness(Some(&client)) {
        assert_eq!(said, format!("ok {CHECKS_WITH_CLIENT}"));
    }
}

#[test]
fn the_scripts_write_no_markup_and_run_no_text() {
    for (name, script) in [("azl.js", AZL_JS), ("sign-in.js", SIGN_IN_JS)] {
        for forbidden in ["innerHTML", "outerHTML", "insertAdjacentHTML", "document.write", "eval(", "new Function", "localStorage", "sessionStorage"] {
            assert!(!script.contains(forbidden), "{name} uses {forbidden}");
        }
    }
}
