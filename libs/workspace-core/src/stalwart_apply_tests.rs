//! The script that applies a plan to the running server: the settings are reloaded after the plan,
//! because a stored route or strategy is not used by the running server until they are (found on a
//! real Stalwart 1.2.4 by `azworkspace-vmrelay`).

use crate::stalwart_plan::{apply_script, mailbox_script};

const PLAN: &str = "{\"@type\":\"update\",\"object\":\"MtaOutboundStrategy\",\"value\":{}}\n";

#[test]
fn the_settings_are_reloaded_after_the_plan_is_taken_and_before_the_script_says_it_changed() {
    let script = apply_script(PLAN).unwrap();
    let apply = script.find("cli apply --file").expect("the plan is applied");
    let reload = script.find("cli create Action/ReloadSettings").expect("the settings are reloaded");
    let said = script.find("echo 'AZ-STATE=changed'").expect("the script says what it did");
    assert!(apply < reload && reload < said, "{script}");
    assert_eq!(script.matches("cli create Action/ReloadSettings").count(), 1);
}

#[test]
fn a_mailbox_is_live_when_it_is_saved_and_its_script_does_not_reload() {
    // accounts, domains and keys take effect as soon as they are saved (the docs of the server)
    let script = mailbox_script(PLAN).unwrap();
    assert!(!script.contains("ReloadSettings"), "{script}");
}

#[cfg(unix)]
#[test]
fn the_apply_script_is_valid_shell() {
    use std::io::Write;
    let dir = azul_storage::testing::TempDir::new("stalwart-apply-script");
    let path = dir.path().join("apply.sh");
    std::fs::File::create(&path).unwrap().write_all(apply_script(PLAN).unwrap().as_bytes()).unwrap();
    let out = std::process::Command::new("sh").arg("-n").arg(&path).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}
