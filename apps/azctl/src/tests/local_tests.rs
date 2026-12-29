//! No azul types here: the status light and the local environment's buttons, tested without a
//! window, from the fixtures the fake azctl answers with.

use super::*;
use azctl::localcfg::LocalConfig;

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

fn v(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn a_running_environment_lights_green_with_its_node_count() {
    let _words = crate::l10n::in_english();
    let d = quick(include_str!("../../fixtures/dev-status-quick.json"));
    let l = light(Some(&d), None, false, false);
    assert_eq!(l.state, LocalState::Running);
    assert_eq!(l.text, "Local environment: running (3 of 3 nodes)");
    assert_eq!(l.marker(), "running 3/3");
    assert!(l.state.runs() && !l.state.startable() && !l.state.busy());
}

#[test]
fn a_stopped_environment_offers_start_and_an_older_azctls_error_reads_as_stopped() {
    let _words = crate::l10n::in_english();
    let d = quick(include_str!("../../fixtures/dev-status-stopped.json"));
    let l = light(Some(&d), None, false, false);
    assert_eq!(l.state, LocalState::Stopped);
    assert_eq!(l.text, "Local environment: stopped");
    assert!(l.state.startable());
    let none = Failure {
        kind: "no_environment".to_string(),
        message: "no running dev environment".to_string(),
        ..Failure::default()
    };
    assert_eq!(light(None, Some(&none), false, false).state, LocalState::Stopped);
}

#[test]
fn a_start_or_a_stop_that_runs_wins_over_what_azctl_said_last() {
    let _words = crate::l10n::in_english();
    let d = quick(include_str!("../../fixtures/dev-status-stopped.json"));
    let starting = light(Some(&d), None, true, false);
    assert_eq!(starting.state, LocalState::Starting);
    assert!(starting.state.busy() && !starting.state.startable());
    let running = quick(include_str!("../../fixtures/dev-status-quick.json"));
    assert_eq!(
        light(Some(&running), None, false, true).state,
        LocalState::Stopping
    );
}

#[test]
fn a_failed_start_says_why_and_a_down_process_is_named() {
    let _words = crate::l10n::in_english();
    let mut d = quick(include_str!("../../fixtures/dev-status-stopped.json"));
    d.state = "failed".to_string();
    d.failure = Some("sqld did not come up".to_string());
    let l = light(Some(&d), None, false, false);
    assert_eq!(l.state, LocalState::Failed);
    assert_eq!(l.detail.as_deref(), Some("sqld did not come up"));
    assert!(l.state.startable(), "a failed start can be tried again");
    let mut degraded = quick(include_str!("../../fixtures/dev-status-quick.json"));
    degraded.state = "degraded".to_string();
    degraded.nodes_up = 2;
    degraded.nodes[2].alive = false;
    degraded.services[2].alive = false;
    let l = light(Some(&degraded), None, false, false);
    assert_eq!(l.state, LocalState::Degraded);
    assert_eq!(l.text, "Local environment: 2 of 3 nodes up");
    assert_eq!(l.detail.as_deref(), Some("n3 and the token server are down"));
}

/// After a restart of the computer the environment is kept and nothing of it runs: the light
/// says so and offers Start (it comes back with its data) and Delete…, never a Stop.
#[test]
fn a_kept_environment_that_does_not_run_is_down_and_offers_start_and_delete() {
    let _words = crate::l10n::in_english();
    let mut d = quick(include_str!("../../fixtures/dev-status-quick.json"));
    d.state = "down".to_string();
    d.nodes_up = 0;
    for n in &mut d.nodes {
        n.alive = false;
        n.pid = None;
    }
    let l = light(Some(&d), None, false, false);
    assert_eq!(l.state, LocalState::Down);
    assert_eq!(l.text, "Local environment: not running; its data is kept");
    assert_eq!(l.marker(), "down 0/3");
    assert!(!l.state.runs() && !l.state.busy());
    assert_eq!(
        light_buttons(LocalState::Down),
        [LightButton::Resume],
        "wiping it is the Local page's"
    );
    assert_eq!(resume_args(), v(&["dev", "stack", "up"]), "the whole stack, not only the storage");
    assert!(is_start("dev stack up") && is_start("dev up"), "a resume counts as a start");
}

/// Each state offers what it can do, the main button first: never Stop while nothing runs.
#[test]
fn each_state_offers_its_own_buttons() {
    use LightButton::{Restart, Resume, Start, Stop};
    assert_eq!(light_buttons(LocalState::Degraded), [Restart, Stop]);
    assert_eq!(light_buttons(LocalState::Running), [Stop]);
    assert_eq!(light_buttons(LocalState::Failed), [Start]);
    assert_eq!(light_buttons(LocalState::Stopped), [Start]);
    assert!(light_buttons(LocalState::Starting).is_empty());
    assert!(light_buttons(LocalState::Stopping).is_empty());
    for st in [LocalState::Down, LocalState::Failed, LocalState::Stopped, LocalState::Unknown] {
        assert!(!light_buttons(st).contains(&Stop), "{st:?} offers no Stop");
    }
    assert_eq!(Resume.id(), crate::ids::LOCAL_START, "where Start was");
}

/// azctl is linked, so there is always something to ask: before its first answer the light is
/// only unknown, and its words never show a shell command.
#[test]
fn before_its_first_answer_the_light_is_unknown_and_names_no_command() {
    let _words = crate::l10n::in_english();
    let l = light(None, None, false, false);
    assert_eq!(l.state, LocalState::Unknown);
    let words = format!("{} {}", l.text, l.detail.unwrap_or_default());
    assert!(!words.contains('`') && !words.contains("azctl dev"), "{words}");
}

#[test]
fn an_azctl_from_before_the_light_still_lights_by_its_nodes() {
    let _words = crate::l10n::in_english();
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
    let l = light(Some(&d), None, false, false);
    assert_eq!(l.state, LocalState::Running);
    assert_eq!(l.text, "Local environment: running (1 of 1 nodes)");
}

#[test]
fn start_checks_the_node_count_against_the_layout() {
    let _words = crate::l10n::in_english();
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
    let _words = crate::l10n::in_english();
    assert_eq!(
        drive_create_args(" 100GB ", " Test drive ").expect("valid"),
        v(&["dev", "drive", "create", "--tier", "100GB", "--name", "Test drive"])
    );
    assert!(drive_create_args("", "x").is_err());
    assert!(drive_create_args("1TB", "  ").is_err());
}

#[test]
fn the_start_and_the_stop_are_known_by_their_labels() {
    let _words = crate::l10n::in_english();
    assert!(is_start("dev up --processes --nodes 3 --layout 2+1"));
    assert!(!is_start("dev upgrade"));
    assert!(is_stop("dev down") && is_stop("dev down --wipe --yes"));
    assert!(!is_stop("dev drive delete d_1"));
}

#[test]
fn local_everywhere_is_azctl_on_dev_and_the_apps_on_the_local_environment() {
    let _words = crate::l10n::in_english();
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
    let _words = crate::l10n::in_english();
    let running = quick(include_str!("../../fixtures/dev-status-quick.json"));
    let l = light(Some(&running), None, false, false);
    assert_eq!(l.short, "Running, 3 of 3 nodes");
    assert!(l.short.chars().count() <= 24, "fits the sidebar: {}", l.short);
    assert_eq!(l.text, "Local environment: running (3 of 3 nodes)");
    let stopped = quick(include_str!("../../fixtures/dev-status-stopped.json"));
    assert_eq!(light(Some(&stopped), None, false, false).short, "Stopped");
    assert_eq!(light(None, None, true, false).short, "Starting\u{2026}");
    assert_eq!(light(None, None, false, false).short, "Checking\u{2026}");
}

// ---- presets, adding storage ---------------------------------------------------------------------

use azctl::api::{Preset, UpRequest};

use crate::runner::Call;

/// A running environment's light: `mode`, `store`, the hot-plug controller.
fn running_quick(mode: &str, store: &str, hotplug: bool) -> DevStatusDoc {
    DevStatusDoc {
        state: "running".to_string(),
        mode: mode.to_string(),
        store: store.to_string(),
        hotplug,
        nodes_up: 1,
        nodes_total: 1,
        disks_per_node: 12,
        vm_memory_mb: 1024,
        ..DevStatusDoc::default()
    }
}

#[test]
fn the_start_offers_three_presets_and_custom_and_greys_out_what_the_machine_cannot_hold() {
    let _words = crate::l10n::in_english();
    let o = start_options(&LocalConfig::default(), true, Some(8192));
    let choices: Vec<StartChoice> = o.iter().map(|x| x.choice).collect();
    assert_eq!(choices, StartChoice::ALL.to_vec());
    assert!(o[0].fits && o[1].fits && o[3].fits, "{o:?}");
    assert!(!o[2].fits, "six VMs do not fit 8 GB");
    let why = o[2].why.clone().unwrap_or_default();
    assert!(why.starts_with("too little RAM") && why.contains("8 GB"), "{why}");
    assert!(!why.contains('`'), "{why}");
    assert!(start_options(&LocalConfig::default(), false, Some(8192)).iter().all(|x| x.fits), "as processes all fit");
    assert!(start_options(&LocalConfig::default(), true, None).iter().all(|x| x.fits), "nothing to check against");
    assert_eq!(o[1].detail, "Nodes: 1, disks per node: 12, layout 4+2, 2.5 GB per VM");
    let p = start_options(&LocalConfig::default(), false, Some(8192));
    assert_eq!(p[0].detail, "Nodes: 1, disks per node: 3, layout 1+0, each disk 1.1 GB");
    assert!(o[3].detail.is_empty(), "Custom shows its fields instead");
}

#[test]
fn a_preset_starts_as_the_typed_call_with_its_preset_and_the_mode() {
    let _words = crate::l10n::in_english();
    let call = start_call(&LocalConfig::default(), StartChoice::Preset(Preset::Stage0), true, "", "", Some(8192))
        .expect("stage 0 fits 8 GB");
    assert_eq!(
        call,
        Call::DevUp(UpRequest {
            preset: Some(Preset::Stage0),
            vms: true,
            ..UpRequest::default()
        })
    );
    assert_eq!(call.args(), v(&["dev", "up", "--vms", "--preset", "stage0"]));
    let e = start_call(&LocalConfig::default(), StartChoice::Preset(Preset::Cluster), true, "", "", Some(8192))
        .expect_err("a preset that does not fit does not start");
    assert!(e.contains("too little RAM"), "{e}");
}

#[test]
fn a_custom_start_checks_its_fields_as_before() {
    let _words = crate::l10n::in_english();
    let call = start_call(&LocalConfig::default(), StartChoice::Custom, false, "3", "2+1", Some(8192)).expect("valid");
    assert_eq!(
        call.args(),
        v(&["dev", "up", "--processes", "--nodes", "3", "--layout", "2+1"])
    );
    assert!(start_call(&LocalConfig::default(), StartChoice::Custom, false, "4", "2+1", None).is_err(), "2+1 is three nodes");
    assert!(start_call(&LocalConfig::default(), StartChoice::Custom, false, "13", "12+1", None).is_err());
    assert!(start_call(&LocalConfig::default(), StartChoice::Custom, true, "x", "2+1", None).is_err());
}

#[test]
fn the_choices_keep_their_place_in_the_form() {
    for (i, c) in StartChoice::ALL.iter().enumerate() {
        assert_eq!(c.index(), i);
        assert_eq!(StartChoice::of_index(i), *c);
    }
    assert_eq!(StartChoice::of_index(99), StartChoice::Custom);
    assert_eq!(StartChoice::of_index(0), StartChoice::Preset(Preset::Single), "the simplest first");
}

#[test]
fn add_disk_is_offered_unless_a_vm_cannot_take_one_or_an_add_runs() {
    let _words = crate::l10n::in_english();
    assert_eq!(disk_add_blocked(&running_quick("processes", "block", false), false), None);
    assert_eq!(disk_add_blocked(&running_quick("vms", "v1", true), false), None);
    assert_eq!(
        disk_add_blocked(&running_quick("vms", "block", false), false),
        Some("azctl-local-add-disk-no-hotplug")
    );
    assert_eq!(
        disk_add_blocked(&running_quick("processes", "block", false), true),
        Some("azctl-local-adding")
    );
}

#[test]
fn add_node_is_offered_on_the_v1_store_when_one_more_server_fits() {
    let _words = crate::l10n::in_english();
    let why = node_add_blocked(&running_quick("processes", "block", false), false, Some(8192))
        .expect("the block store keeps its nodes");
    assert!(why.contains("One server with many disks"), "names the start that adds servers: {why}");
    assert_eq!(node_add_blocked(&running_quick("processes", "v1", false), false, Some(8192)), None);
    let mut vm = running_quick("vms", "v1", true);
    vm.vm_memory_mb = 2560;
    let why = node_add_blocked(&vm, false, Some(8192)).expect("2.5 GB more do not fit 8 GB");
    assert!(why.starts_with("too little RAM: one more server needs about 2.5 GB"), "{why}");
    assert_eq!(node_add_blocked(&vm, false, Some(15_872)), None);
    assert!(node_add_blocked(&vm, true, Some(15_872)).is_some(), "one add at a time");
}

#[test]
fn add_disk_names_the_node_and_a_vms_size() {
    let _words = crate::l10n::in_english();
    assert_eq!(
        disk_add_call("n1", false, "4GiB"),
        Ok(Call::DevDiskAdd { node: "n1".into(), size: None }),
        "a directory disk has no size of its own"
    );
    assert_eq!(
        disk_add_call("n1", true, " 8GiB "),
        Ok(Call::DevDiskAdd { node: "n1".into(), size: Some("8GiB".into()) })
    );
    assert_eq!(
        disk_add_call("n1", true, ""),
        Ok(Call::DevDiskAdd { node: "n1".into(), size: None })
    );
    assert!(disk_add_call(" ", true, "").is_err());
    assert!(is_add("dev disk add") && is_add("dev node add") && !is_add("dev up"));
}

/// Custom's fields say what they start while they are typed: the servers, how many may fail,
/// how much of the space holds data; nothing while they do not read.
#[test]
fn customs_fields_say_what_the_layout_survives_and_keeps() {
    let _words = crate::l10n::in_english();
    assert_eq!(
        custom_preview("3", "2+1").as_deref(),
        Some("3 servers: 1 server may fail without losing data, 67 % of the disk space holds data")
    );
    assert_eq!(
        custom_preview("6", "4+2").as_deref(),
        Some("6 servers: 2 servers may fail without losing data, 67 % of the disk space holds data")
    );
    assert_eq!(
        custom_preview("1", "1+0").as_deref(),
        Some("1 server: no server may fail without losing data, 100 % of the disk space holds data")
    );
    assert_eq!(custom_preview("4", "2+1"), None, "2+1 needs 3");
}
