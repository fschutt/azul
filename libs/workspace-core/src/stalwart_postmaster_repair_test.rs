//! The look and the repair of a server that was set up before the plan made the `postmaster` group.

use super::*;
use crate::limits::Limits;
use crate::stalwart_plan::{drift_word, parse_check, script_for_mode, Mode, Release, Spec, StepId};

fn spec() -> Spec {
    Spec::new("Example.org", Release::default(), &Limits::default()).unwrap()
}

fn script(mode: Mode) -> String {
    script_for_mode(StepId::Configure, &spec(), "x86_64-unknown-linux-gnu", mode).unwrap().script
}

#[test]
fn the_group_line_names_the_domain_it_is_given() {
    let line = group_line("abc");
    assert_eq!(line["value"]["grp-postmaster"]["domainId"], "abc");
    assert_eq!(line["value"]["grp-postmaster"]["name"], POSTMASTER);
    assert_eq!(line["value"]["grp-postmaster"]["@type"], "Group");
    assert!(line["value"]["grp-postmaster"].get("credentials").is_none());
}

#[test]
fn the_look_of_the_configured_server_asks_for_the_account_and_reports_it_as_drift() {
    let check = script(Mode::Check);
    assert!(check.contains("cli query Account --json --fields emailAddress"), "{check}");
    assert!(check.contains("AZ-DRIFT=account:postmaster"), "{check}");
    assert!(!check.contains("@@"), "every placeholder is filled: {check}");
    // the look changes nothing: no apply, no file and no group line
    let look = look();
    assert!(!look.contains("cli apply") && !look.contains("mktemp") && !look.contains("Group"), "{look}");
}

#[test]
fn the_look_says_nothing_when_the_tool_did_not_answer() {
    let check = script(Mode::Check);
    assert!(check.contains("[ \"$ASKED\" = 1 ] && [ \"$HAS\" = 0 ]"), "a failed question is no finding: {check}");
}

#[test]
fn the_apply_of_the_configured_server_makes_the_group_from_the_id_of_the_domain() {
    let apply = script(Mode::Apply);
    assert!(apply.contains("cli query Domain --json --fields name"), "{apply}");
    assert!(apply.contains("\"@type\":\"Group\""), "{apply}");
    assert!(apply.contains("\"domainId\":\"'\"$ID\"'\""), "the id comes from the server: {apply}");
    assert!(apply.contains("cli apply --file \"$FILE\""), "{apply}");
    assert!(!apply.contains("@@"), "every placeholder is filled: {apply}");
    // an id is only taken when it is letters and digits
    assert!(apply.contains("[a-z0-9]*"), "{apply}");
}

#[test]
fn the_repair_stays_inside_the_configured_branch() {
    let apply = script(Mode::Apply);
    let at_repair = apply.find("cli apply --file \"$FILE\"").expect("the repair");
    let at_recovery = apply.find("with-certificate.ndjson").expect("the first-time path");
    assert!(at_repair < at_recovery, "it runs before the recovery session, which is for the first set-up only");
    let branch = &apply[..at_recovery];
    assert!(branch.contains("AZ-STATE=changed"), "it says it changed something: {branch}");
    assert!(branch.contains("exit 0"), "{branch}");
}

#[test]
fn the_repair_line_is_one_line_of_valid_json_with_the_id_between_the_quotes() {
    let repair = repair();
    let start = repair.find("printf '%s\\n' '").expect("printf") + "printf '%s\\n' '".len();
    let head_end = start + repair[start..].find('\'').unwrap();
    let head = &repair[start..head_end];
    let after = &repair[head_end..];
    let tail_start = after.find("\"$ID\"'").unwrap() + "\"$ID\"'".len();
    let tail = &after[tail_start..after[tail_start..].find('\'').unwrap() + tail_start];
    let line = format!("{head}abc123{tail}");
    let value: serde_json::Value = serde_json::from_str(&line).expect("one JSON object");
    assert_eq!(value, group_line("abc123"));
}

#[test]
fn a_look_that_found_the_missing_group_reads_as_drift_with_its_words() {
    let report = parse_check("AZ-DRIFT=account:postmaster\nAZ-STATE=drift\n", &Limits::default());
    assert_eq!(report.drift, vec!["account:postmaster".to_string()]);
    let word = drift_word("account:postmaster");
    assert_eq!(word.key, "azworkspace-drift-account");
    assert_eq!(word.get("what"), Some("postmaster"));
}

#[test]
fn no_secret_is_in_either_script() {
    for mode in [Mode::Check, Mode::Apply] {
        let text = script(mode);
        assert!(!text.contains("credentials\":{\"0\""), "the group has no login: {text}");
    }
}

/// The answers are the ones of a real 1.3.2 (`cli query Account --json --fields emailAddress`).
#[cfg(unix)]
#[test]
fn the_group_of_another_domain_is_not_the_one_of_this_domain() {
    let missing = |accounts: &str| {
        let text = format!("DOMAIN=second.test\ncli() {{ printf '%s\\n' '{accounts}'; }}\nDRIFT=0\n{}", look());
        let out = std::process::Command::new("sh").arg("-euc").arg(text).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).contains("AZ-DRIFT=account:postmaster")
    };
    assert!(missing(r#"{"emailAddress":"postmaster@example.test","id":"c"}"#));
    assert!(!missing(r#"{"emailAddress":"postmaster@example.test","id":"c"}
{"emailAddress":"postmaster@second.test","id":"j"}"#));
}
