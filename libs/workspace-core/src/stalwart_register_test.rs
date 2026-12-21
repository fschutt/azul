use super::*;
use crate::{
    limits::Limits,
    stalwart_plan::{config_plan, drift_word, script_for_mode, Mode, Release, Spec, StepId},
};

fn spec() -> Spec {
    Spec::new("example.org", Release::default(), &Limits::default()).unwrap()
}

fn script(mode: Mode) -> String {
    script_for_mode(StepId::Configure, &spec(), "x86_64-unknown-linux-musl", mode).unwrap().script
}

#[test]
fn a_new_server_is_set_up_with_the_address_closed() {
    let plan = config_plan(&spec(), true);
    let line = plan.lines().find(|l| l.contains("allowedEndpoints")).expect("the line of the plan");
    let read: serde_json::Value = serde_json::from_str(line).unwrap();
    assert_eq!((read["object"].as_str(), read["@type"].as_str()), (Some("Http"), Some("update")));
    let rule = &read["value"]["allowedEndpoints"];
    assert_eq!((rule["match"]["0"]["if"].as_str(), rule["match"]["0"]["then"].as_str(), rule["else"].as_str()), (Some(RULE), Some("404"), Some("200")));
}

#[test]
fn a_look_says_it_and_changes_nothing_and_an_apply_closes_it() {
    let look = script(Mode::Check);
    assert!(look.contains("AZ-DRIFT=register:open"));
    // the text of the look and of the apply is the same script: a look ends before the first change
    let done = &look[..look.find("REPAIRED=0").unwrap()];
    assert!(look.contains("MODE=check\n") && done.trim_end().ends_with("fi"), "{done}");
    assert!(!done.contains("cli apply") && !done.contains("cli create"), "{done}");
    let apply = script(Mode::Apply);
    let done = &apply[..apply.find("with-certificate.ndjson").unwrap()];
    assert!(done.contains("cli apply --file") && done.contains("Action/ReloadSettings"), "{done}");
    assert_eq!(drift_word("register:open").key, "azworkspace-drift-register");
}

/// The answer of a real 1.3.2, and the one after the rule was set (2026-12-21).
#[cfg(unix)]
#[test]
fn only_a_server_without_any_rule_is_open() {
    let open = |answer: &str| {
        let text = format!("cli() {{ printf '%s\\n' '{}'; }}\nDRIFT=0\n{}", answer.replace('\'', "'\\''"), look());
        let out = std::process::Command::new("sh").arg("-euc").arg(text).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).contains("AZ-DRIFT=register:open")
    };
    assert!(open(r#"{"allowedEndpoints":{"match":{},"else":"200"},"id":"singleton"}"#));
    assert!(!open(r#"{"allowedEndpoints":{"match":{"0":{"if":"starts_with(path, '/auth/register')","then":"404"}},"else":"200"},"id":"singleton"}"#));
    assert!(!open(r#"{"allowedEndpoints":{"match":{"0":{"if":"remote_ip == '1.2.3.4'","then":"403"}},"else":"200"},"id":"singleton"}"#), "a rule of the owner stays");
    assert!(!open(""), "a server that does not answer is no finding");
}
