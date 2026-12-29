//! No azul types here: the Local stack card's checkboxes, the start they ask for, its buttons and
//! why one cannot act, the typed word Wipe needs, the states and the check in plain words, and the
//! status document as the fake azctl answers it.

use std::collections::BTreeMap;

use azctl::api::{CheckOutcome, CheckStep, Component, PartState, Preset, StackState, TestProfile};
use azctl::localcfg::LocalConfig;

use super::*;
use crate::local::StartChoice;
use crate::model::{self, Body, Parsed};

fn v(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn the_checkboxes_follow_local_testing_until_the_person_changes_one() {
    let cfg = LocalConfig::default();
    let mut chosen = BTreeMap::new();
    assert!(checked(&cfg, &chosen, None, Component::ControlDb));
    assert!(
        checked(&cfg, &chosen, None, Component::Watcher),
        "on by default"
    );
    assert!(
        !checked(&cfg, &chosen, None, Component::Relay),
        "off in Local testing"
    );
    let mut relay_on = LocalConfig::default();
    relay_on.services.relay.enabled = Some(true);
    assert!(
        checked(&relay_on, &chosen, None, Component::Relay),
        "the setting"
    );
    chosen.insert(Component::Relay, true);
    chosen.insert(Component::Watcher, false);
    assert!(
        checked(&cfg, &chosen, None, Component::Relay),
        "the person's choice"
    );
    assert!(!checked(&cfg, &chosen, None, Component::Watcher));
    assert!(is_fixed(Component::Storage) && !is_fixed(Component::Meet));
}

#[test]
fn the_start_carries_the_pages_shape_and_the_changes_against_local_testing() {
    let _words = crate::l10n::in_english();
    let cfg = LocalConfig::default();
    let chosen = BTreeMap::from([
        (Component::Relay, true),
        (Component::Meet, false),
        (Component::LoadBalancer, true),
    ]);
    let r = request(
        &cfg,
        &chosen,
        StartChoice::Preset(Preset::Cluster),
        true,
        "",
        "",
    )
    .unwrap();
    assert_eq!(r.preset, Preset::Cluster);
    assert!(r.vms);
    assert_eq!(r.with, [Component::Relay], "the load balancer is on anyway");
    assert_eq!(r.without, [Component::Meet]);
    assert_eq!(r.custom, None);
    let c = request(
        &cfg,
        &BTreeMap::new(),
        StartChoice::Custom,
        false,
        "6",
        "4+2",
    )
    .unwrap();
    let shape = c.custom.expect("a shape of one's own");
    assert_eq!(
        (shape.nodes, shape.layout.as_deref()),
        (Some(6), Some("4+2"))
    );
    assert!(request(
        &cfg,
        &BTreeMap::new(),
        StartChoice::Custom,
        false,
        "x",
        "4+2"
    )
    .is_err());
}

#[test]
fn each_button_is_a_command_line_the_library_answers() {
    let cfg = LocalConfig::default();
    let chosen = BTreeMap::from([(Component::Relay, true), (Component::Meet, false)]);
    let r = request(
        &cfg,
        &chosen,
        StartChoice::Preset(Preset::Cluster),
        false,
        "",
        "",
    )
    .unwrap();
    assert_eq!(
        start_args(&r),
        v(&[
            "dev",
            "stack",
            "up",
            "--processes",
            "--preset",
            "cluster",
            "--with",
            "relay",
            "--without",
            "meet"
        ])
    );
    let c = request(
        &cfg,
        &BTreeMap::new(),
        StartChoice::Custom,
        true,
        "6",
        "4+2",
    )
    .unwrap();
    assert_eq!(
        start_args(&c),
        v(&["dev", "stack", "up", "--vms", "--nodes", "6", "--layout", "4+2"])
    );
    assert_eq!(stop_args(), v(&["dev", "stack", "down"]));
    assert_eq!(wipe_args(), v(&["dev", "stack", "wipe", "--yes"]));
    assert_eq!(
        restart_args(Component::AppsDb),
        v(&["dev", "stack", "restart", "apps-db"])
    );
    assert_eq!(check_args(), v(&["dev", "stack", "check"]));
    assert_eq!(
        open_args(TestProfile::B),
        v(&["dev", "stack", "open-azdrive", "--profile", "b"])
    );
    assert_eq!(STATUS.to_vec(), v(&["dev", "stack", "status"]));
}

#[test]
fn wipe_goes_ahead_only_with_the_word_typed() {
    let _words = crate::l10n::in_english();
    assert!(wipe_ready("wipe"));
    assert!(wipe_ready(" WIPE "), "case and spaces aside");
    assert!(!wipe_ready("wip"));
    assert!(!wipe_ready(""));
}

#[test]
fn a_button_that_cannot_act_says_why() {
    let _words = crate::l10n::in_english();
    assert!(start_blocked(StackState::Running, None).is_some());
    assert!(start_blocked(StackState::Starting, None).is_some());
    assert_eq!(start_blocked(StackState::Stopped, None), None);
    assert_eq!(
        start_blocked(StackState::Failed, None),
        None,
        "a failed start may start again"
    );
    let why = start_blocked(StackState::Stopped, Some("sqld is not found")).unwrap();
    assert!(why.contains("sqld is not found"), "{why}");
    assert!(stop_blocked(StackState::Stopped).is_some());
    assert_eq!(stop_blocked(StackState::Degraded), None);
    assert!(check_blocked(StackState::Stopped).is_some());
    assert_eq!(check_blocked(StackState::Running), None);
    assert!(open_blocked(StackState::Stopped).is_some());
}

#[test]
fn the_check_reads_in_plain_words() {
    let _words = crate::l10n::in_english();
    let step = |name: &str, ok: bool, detail: &str| CheckStep {
        name: name.into(),
        ok,
        detail: detail.into(),
        ms: 1,
    };
    let good = CheckOutcome {
        ok: true,
        at: 1,
        steps: vec![
            step("a card paid", true, "ok"),
            step("a file in and out", true, "ok"),
        ],
    };
    let (ok, words) = check_words(&good);
    assert!(ok);
    assert!(words.contains("works") && words.contains('2'), "{words}");
    let bad = CheckOutcome {
        ok: false,
        at: 1,
        steps: vec![
            step("a card paid", true, "ok"),
            step("a file in and out", false, "403"),
        ],
    };
    let (ok, words) = check_words(&bad);
    assert!(!ok);
    assert!(
        words.contains("a file in and out") && words.contains("403"),
        "{words}"
    );
    assert!(!words.contains("azctl"), "plain words: {words}");
}

#[test]
fn every_part_and_every_state_has_its_words() {
    let _words = crate::l10n::in_english();
    let names: Vec<String> = Component::ALL.iter().map(|c| part_name(*c)).collect();
    for (c, n) in Component::ALL.iter().zip(&names) {
        assert!(!n.is_empty() && !n.starts_with("azctl-"), "{c:?}: {n}");
        let tip = part_tip(*c);
        assert!(
            !tip.starts_with("azctl-") && tip.len() > n.len(),
            "{c:?}: {tip}"
        );
    }
    let unique: std::collections::BTreeSet<&String> = names.iter().collect();
    assert_eq!(unique.len(), names.len(), "each part its own name");
    for s in [
        PartState::Off,
        PartState::Stopped,
        PartState::Starting,
        PartState::Running,
        PartState::Failed,
    ] {
        assert!(!part_state_words(s).starts_with("azctl-"), "{s:?}");
    }
    for s in [
        StackState::Stopped,
        StackState::Starting,
        StackState::Running,
        StackState::Degraded,
        StackState::Failed,
    ] {
        assert!(!stack_state_words(s).starts_with("azctl-"), "{s:?}");
    }
}

#[test]
fn the_last_lines_of_a_log_are_its_tail() {
    let dir = std::env::temp_dir().join(format!("azctl-stackcard-tail-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("relay.log");
    let text: String = (1..=100).map(|i| format!("line {i}\n")).collect();
    std::fs::write(&path, text).unwrap();
    assert_eq!(tail(&path, 3), v(&["line 98", "line 99", "line 100"]));
    assert!(tail(&dir.join("none.log"), 3).is_empty(), "no log yet");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_status_document_reads_into_the_card() {
    let parsed = model::parse(
        include_str!("../../fixtures/dev-stack-status.json"),
        Some(0),
    );
    let Parsed::Doc(d) = parsed else {
        panic!("not a document: {parsed:?}");
    };
    let Body::StackStatus(st) = d.body else {
        panic!("not the stack's status");
    };
    assert_eq!(st.state, StackState::Degraded);
    assert_eq!(st.parts.len(), Component::ALL.len());
    let watcher = st
        .parts
        .iter()
        .find(|p| p.component == Component::Watcher)
        .unwrap();
    assert_eq!(watcher.state, PartState::Failed);
    assert_eq!(watcher.logs.len(), 2, "the Worker and the mock host");
    assert!(!st.check.as_ref().unwrap().ok);
    let stopped = model::parse(
        include_str!("../../fixtures/dev-stack-status-stopped.json"),
        Some(0),
    );
    assert!(matches!(
        stopped,
        Parsed::Doc(model::Document {
            body: Body::StackStatus(_),
            ..
        })
    ));
}

/// Start all and Stop light the status light as the Start and the Teardown do, and the light
/// names the stack's parts in words when one is down.
#[test]
fn the_cards_start_and_stop_light_the_status_as_a_start_and_a_stop_do() {
    let _words = crate::l10n::in_english();
    assert!(crate::local::is_start("dev stack up"));
    assert!(crate::local::is_stop("dev stack down") && crate::local::is_stop("dev stack wipe"));
    assert!(
        !crate::local::is_start("dev stack status") && !crate::local::is_stop("dev stack check")
    );
    assert_eq!(
        crate::local::service_title("apps-db"),
        part_name(Component::AppsDb)
    );
    assert_eq!(
        crate::local::service_title("worker-meet"),
        part_name(Component::Meet)
    );
    assert!(
        !crate::local::service_title("hook").contains("hook"),
        "words, not a process name"
    );
}
