//! No azul types here: the status light and the local environment's buttons, tested without a
//! window, from the fixtures the fake azctl answers with.

use super::*;
use crate::model::{self, AppsConfig, Body, DevNodeStatus, DevService, Parsed};

fn quick(text: &str) -> DevStatusDoc {
    match model::parse(text, Some(0)) {
        Parsed::Doc(d) => match d.body {
            Body::DevStatus(s) => s,
            other => panic!("not a dev status: {other:?}"),
        },
        other => panic!("not a document: {other:?}"),
    }
}

/// The words in English: a test thread has no window.
fn en() {
    crate::l10n::in_english();
}

fn v(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn a_running_environment_lights_green_with_its_node_count() {
    en();
    let d = quick(include_str!("../../fixtures/dev-status-quick.json"));
    let l = light(Some(&d), None, false, false, true);
    assert_eq!(l.state, LocalState::Running);
    assert_eq!(l.text, "Local environment: running (3 of 3 nodes)");
    assert_eq!(l.marker(), "running 3/3");
    assert!(l.state.runs() && !l.state.startable() && !l.state.busy());
}

#[test]
fn a_stopped_environment_offers_start_and_an_older_azctls_error_reads_as_stopped() {
    en();
    let d = quick(include_str!("../../fixtures/dev-status-stopped.json"));
    let l = light(Some(&d), None, false, false, true);
    assert_eq!(l.state, LocalState::Stopped);
    assert_eq!(l.text, "Local environment: stopped");
    assert!(l.state.startable());
    let none = Failure {
        kind: "no_environment".to_string(),
        message: "no running dev environment".to_string(),
        ..Failure::default()
    };
    assert_eq!(light(None, Some(&none), false, false, true).state, LocalState::Stopped);
}

#[test]
fn a_start_or_a_stop_that_runs_wins_over_what_azctl_said_last() {
    en();
    let d = quick(include_str!("../../fixtures/dev-status-stopped.json"));
    let starting = light(Some(&d), None, true, false, true);
    assert_eq!(starting.state, LocalState::Starting);
    assert!(starting.state.busy() && !starting.state.startable());
    let running = quick(include_str!("../../fixtures/dev-status-quick.json"));
    assert_eq!(
        light(Some(&running), None, false, true, true).state,
        LocalState::Stopping
    );
}

#[test]
fn a_failed_start_says_why_and_a_down_process_is_named() {
    en();
    let mut d = quick(include_str!("../../fixtures/dev-status-stopped.json"));
    d.state = "failed".to_string();
    d.failure = Some("sqld did not come up".to_string());
    let l = light(Some(&d), None, false, false, true);
    assert_eq!(l.state, LocalState::Failed);
    assert_eq!(l.detail.as_deref(), Some("sqld did not come up"));
    assert!(l.state.startable(), "a failed start can be tried again");
    let mut degraded = quick(include_str!("../../fixtures/dev-status-quick.json"));
    degraded.state = "degraded".to_string();
    degraded.nodes_up = 2;
    degraded.nodes[2].alive = false;
    degraded.services[2].alive = false;
    let l = light(Some(&degraded), None, false, false, true);
    assert_eq!(l.state, LocalState::Degraded);
    assert_eq!(l.text, "Local environment: 2 of 3 nodes up");
    assert_eq!(l.detail.as_deref(), Some("n3 and the token server are down"));
}

#[test]
fn without_azctl_the_light_says_so_and_never_shows_a_shell_command() {
    en();
    let l = light(None, None, false, false, false);
    assert_eq!(l.state, LocalState::NoAzctl);
    let words = format!("{} {}", l.text, l.detail.unwrap_or_default());
    assert!(!words.contains('`') && !words.contains("azctl dev"), "{words}");
    let unknown = light(None, None, false, false, true);
    assert_eq!(unknown.state, LocalState::Unknown);
}

#[test]
fn an_azctl_from_before_the_light_still_lights_by_its_nodes() {
    en();
    let d = DevStatusDoc {
        nodes_up: 0,
        nodes_total: 0,
        nodes: vec![DevNodeStatus {
            name: "n1".to_string(),
            alive: true,
            ..DevNodeStatus::default()
        }],
        services: vec![DevService::default()],
        ..DevStatusDoc::default()
    };
    let l = light(Some(&d), None, false, false, true);
    assert_eq!(l.state, LocalState::Running);
    assert_eq!(l.text, "Local environment: running (1 of 1 nodes)");
}

#[test]
fn start_checks_the_node_count_against_the_layout() {
    en();
    assert_eq!(
        up_args(false, "3", "2+1").expect("valid"),
        v(&["dev", "up", "--processes", "--nodes", "3", "--layout", "2+1"])
    );
    assert_eq!(
        up_args(true, " 6 ", " 4 + 2 ").expect("valid"),
        v(&["dev", "up", "--vms", "--nodes", "6", "--layout", "4+2"])
    );
    assert!(up_args(false, "three", "2+1").is_err());
    assert!(up_args(false, "0", "0+0").is_err());
    assert!(up_args(false, "13", "12+1").is_err(), "at most twelve");
    assert!(up_args(false, "4", "2+1").is_err(), "2+1 is three nodes");
    assert!(up_args(false, "3", "21").is_err(), "k+m");
    assert!(up_args(false, "1", "0+1").is_err(), "no data piece");
    assert_eq!(down_args(), v(&["dev", "down"]));
    assert_eq!(open_azdrive_args(), v(&["dev", "open-azdrive"]));
}

#[test]
fn a_test_drive_needs_a_tier_and_a_name() {
    en();
    assert_eq!(
        drive_create_args(" 100GB ", " Test drive ").expect("valid"),
        v(&["dev", "drive", "create", "--tier", "100GB", "--name", "Test drive"])
    );
    assert!(drive_create_args("", "x").is_err());
    assert!(drive_create_args("1TB", "  ").is_err());
}

#[test]
fn the_start_and_the_stop_are_known_by_their_labels() {
    en();
    assert!(is_start("dev up --processes --nodes 3 --layout 2+1"));
    assert!(!is_start("dev upgrade"));
    assert!(is_stop("dev down") && is_stop("dev down --wipe --yes"));
    assert!(!is_stop("dev drive delete d_1"));
}

#[test]
fn local_everywhere_is_azctl_on_dev_and_the_apps_on_the_local_environment() {
    en();
    let mut d = quick(include_str!("../../fixtures/dev-status-quick.json"));
    assert!(everywhere(Some("dev"), Some(&d)), "the fixture's config names local");
    assert!(!everywhere(Some("trial"), Some(&d)), "AzCtl itself is on trial");
    d.apps_config = Some(AppsConfig {
        uses_local: false,
        ..AppsConfig::default()
    });
    assert!(!everywhere(Some("dev"), Some(&d)), "the apps use another token server");
    d.apps_config = Some(AppsConfig {
        uses_local: true,
        names_local: false,
        ..AppsConfig::default()
    });
    assert!(
        !everywhere(Some("dev"), Some(&d)),
        "the apps' built-in default is local, but no file names it: Use local everywhere"
    );
    assert!(!everywhere(Some("dev"), None));
}

#[test]
fn the_sidebars_light_says_its_state_in_a_few_words_and_the_status_bar_says_all() {
    en();
    let running = quick(include_str!("../../fixtures/dev-status-quick.json"));
    let l = light(Some(&running), None, false, false, true);
    assert_eq!(l.short, "Running, 3 of 3 nodes");
    assert!(l.short.chars().count() <= 24, "fits the sidebar: {}", l.short);
    assert_eq!(l.text, "Local environment: running (3 of 3 nodes)");
    let stopped = quick(include_str!("../../fixtures/dev-status-stopped.json"));
    assert_eq!(light(Some(&stopped), None, false, false, true).short, "Stopped");
    assert_eq!(light(None, None, true, false, true).short, "Starting\u{2026}");
    assert_eq!(light(None, None, false, false, false).short, "No azctl");
}
