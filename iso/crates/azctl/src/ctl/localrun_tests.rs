//! A run's local settings as the dev commands take them: the GUI's handed with the run, else the
//! CLI's variables; the ports, programs and folders they resolve to; the services a start runs.

use super::*;
use crate::ctl::dev::{self, UpOpts};
use crate::ctl::out::kind_of;
use crate::ctx::{begin, Io};
use crate::localcfg::{DbEngine, LocalConfig, Missing, Need, Role, Tool};

fn io() -> Io {
    Io::new(Vec::new(), Vec::new())
}

/// Settings whose state folder is `dir` (so no environment of the machine is read).
fn in_dir(dir: &std::path::Path) -> LocalConfig {
    let mut c = LocalConfig::default();
    c.paths.state_dir = Some(dir.to_path_buf());
    c
}

#[test]
fn the_settings_of_a_run_are_the_ones_it_was_handed_else_the_clis_variables() {
    let mut cfg = LocalConfig::default();
    cfg.vms.cpus = Some(6);
    let (_run, entered) = begin(io().with_local(cfg.clone()).with_var("AZLIN_VM_CPUS", "3"));
    assert_eq!(
        settings(),
        cfg,
        "a GUI's run takes its settings, not the variables"
    );
    drop(entered);
    let (_run, entered) = begin(io().with_var("AZLIN_VM_CPUS", "3"));
    assert_eq!(settings().vms.cpus, Some(3), "the CLI: its variables");
    drop(entered);
}

#[test]
fn a_service_with_a_port_of_its_own_listens_there_and_the_rest_on_the_base() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = in_dir(dir.path());
    cfg.services.token_server.port = Some(18_081);
    let (_run, entered) = begin(io().with_local(cfg));
    assert_eq!(dev::port(dev::TOKEN_PORT), 18_081);
    assert_eq!(dev::port(dev::LB_PORT), 9000);
    drop(entered);
    let mut based = in_dir(dir.path());
    based.services.port_base = Some(28_080);
    let (_run, entered) = begin(io().with_local(based));
    assert_eq!(dev::port(dev::LB_PORT), 29_000);
    assert_eq!(dev::port(dev::TOKEN_PORT), 28_081);
    drop(entered);
}

#[test]
fn the_program_dev_up_runs_is_the_one_the_settings_name_and_a_gone_one_is_said_in_their_words() {
    let dir = tempfile::tempdir().unwrap();
    let azinit = dir.path().join("azinit");
    std::fs::write(&azinit, b"").unwrap();
    let mut cfg = in_dir(dir.path());
    cfg.paths.azinit = Some(azinit.clone());
    let (_run, entered) = begin(io().with_local(cfg.clone()));
    assert_eq!(dev::azinit_exe().unwrap(), azinit);
    drop(entered);
    cfg.paths.azinit = Some(dir.path().join("gone"));
    let (_run, entered) = begin(io().with_local(cfg));
    let e = dev::azinit_exe().unwrap_err();
    drop(entered);
    assert_eq!(kind_of(&e), "not_configured");
    let said = e.to_string();
    assert!(said.contains("Local testing"), "the GUI's words: {said}");
    assert!(
        !said.contains("AZLIN_") && !said.contains('`'),
        "no terminal advice: {said}"
    );
    let (_run, entered) = begin(
        io().with_var("AZLIN_AZINIT", dir.path().join("gone"))
            .with_var("AZLIN_DEV_STATE", dir.path()),
    );
    let e = dev::azinit_exe().unwrap_err();
    drop(entered);
    assert!(
        e.to_string().contains("AZLIN_AZINIT"),
        "the CLI names its variable: {e}"
    );
}

#[test]
fn the_state_folder_is_the_one_the_settings_name() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("my-state");
    let mut cfg = LocalConfig::default();
    cfg.paths.state_dir = Some(state.clone());
    let (_run, entered) = begin(io().with_local(cfg));
    assert_eq!(dev::state_dir(), state);
    assert_eq!(dev::dev_json_path(), state.join("dev.json"));
    drop(entered);
}

fn opts() -> UpOpts {
    UpOpts {
        processes: true,
        nodes: 0,
        layout: "2+1".into(),
        no_token: false,
        fast_raft: false,
        disks_per_node: 2,
        extra_node_args: vec![],
        fault_proxy: false,
        canary_release: None,
        target: None,
        store: None,
    }
}

#[test]
fn a_start_runs_the_services_that_are_on_and_its_own_flags_still_count() {
    let cfg = LocalConfig::default();
    let s = dev::starts(&cfg.services, &opts());
    assert!(s.token && s.lb && s.ca && s.sandbox);
    assert!(!s.proxy && !s.relay);
    let mut off = LocalConfig::default();
    off.services.token_server.enabled = Some(false);
    off.services.payment_sandbox.enabled = Some(false);
    off.services.relay.enabled = Some(true);
    let s = dev::starts(&off.services, &opts());
    assert!(!s.token && !s.sandbox && s.relay);
    let mut flags = opts();
    flags.no_token = true;
    flags.fault_proxy = true;
    let s = dev::starts(&cfg.services, &flags);
    assert!(!s.token, "--no-token");
    assert!(s.proxy, "--fault-proxy");
    assert!(cfg.services.on(Role::LoadBalancer));
}

#[test]
fn the_report_lists_every_path_with_what_is_used_its_version_and_the_problems() {
    let dir = tempfile::tempdir().unwrap();
    let sqld = dir.path().join("sqld");
    // a program that answers --version as sqld does
    std::fs::write(&sqld, "#!/bin/sh\necho 'sqld 0.24.32'\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&sqld, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut cfg = in_dir(dir.path());
    cfg.paths.sqld = Some(sqld.clone());
    cfg.db.engine = Some(DbEngine::Sqld);
    cfg.paths.azinit = Some(dir.path().join("gone"));
    cfg.services.relay.enabled = Some(true);
    cfg.services.relay.port = Some(9001);
    let (_run, entered) = begin(io().with_local(cfg));
    let r = report();
    drop(entered);
    let tools: Vec<Tool> = r.items.iter().map(|i| i.tool).collect();
    assert_eq!(tools, Tool::ALL);
    let s = r.items.iter().find(|i| i.tool == Tool::Sqld).unwrap();
    assert_eq!(s.used.as_ref().map(|c| c.path.clone()), Some(sqld));
    if cfg!(unix) {
        assert_eq!(s.version.as_deref(), Some("sqld 0.24.32"));
    }
    assert_eq!(s.need, Need::Always);
    let a = r.items.iter().find(|i| i.tool == Tool::Azinit).unwrap();
    assert!(
        a.used.is_none(),
        "the chosen one is gone: nothing is used in its place"
    );
    assert_eq!(
        a.need,
        Need::Optional,
        "azctl runs a process-mode node itself"
    );
    let relay = r.items.iter().find(|i| i.tool == Tool::IrohRelay).unwrap();
    assert_eq!(relay.need, Need::Always, "the relay is on");
    let fields: Vec<&str> = r.problems.iter().map(|p| p.field.as_str()).collect();
    assert!(fields.contains(&"paths.azinit"), "{fields:?}");
    assert!(fields.contains(&"services.relay.port"), "{fields:?}");
    assert!(!r.vm_profiles.is_empty());
}

#[test]
fn without_the_load_balancer_the_first_servers_address_is_the_endpoint() {
    let dir = tempfile::tempdir().unwrap();
    let (_run, entered) = begin(io().with_local(in_dir(dir.path())));
    assert_eq!(dev::endpoint_url(true), "http://127.0.0.1:9000");
    assert_eq!(dev::endpoint_url(false), "http://127.0.0.1:9001");
    drop(entered);
}

/// The built-in database is the default: sqld is a program the settings may name, needed only
/// when they choose it.
#[test]
fn sqld_is_needed_only_when_the_settings_choose_it() {
    let dir = tempfile::tempdir().unwrap();
    let (_run, entered) = begin(io().with_local(in_dir(dir.path())));
    let r = report();
    drop(entered);
    let s = r.items.iter().find(|i| i.tool == Tool::Sqld).unwrap();
    assert_eq!(
        s.need,
        Need::Optional,
        "the built-in database needs no sqld"
    );
    let mut chosen = in_dir(dir.path());
    chosen.db.engine = Some(DbEngine::Sqld);
    let (_run, entered) = begin(io().with_local(chosen));
    let r = report();
    drop(entered);
    let s = r.items.iter().find(|i| i.tool == Tool::Sqld).unwrap();
    assert_eq!(s.need, Need::Always);
}

/// `azctl build fetch` has sqld only for x86-64 Linux: a missing sqld points at the built-in
/// database first.
#[test]
fn a_missing_sqld_points_at_the_built_in_database() {
    let (_run, entered) = begin(io());
    let cli = missing(&Missing::NotFound(Tool::Sqld)).to_string();
    drop(entered);
    assert!(
        cli.contains("AZLIN_DEV_DB") && cli.contains("AZLIN_SQLD"),
        "{cli}"
    );
    assert!(!cli.contains("run `azctl build fetch`, or"), "{cli}");
    let (_run, entered) = begin(io().with_local(LocalConfig::default()));
    let gui = missing(&Missing::NotFound(Tool::Sqld)).to_string();
    drop(entered);
    assert!(gui.contains("built-in"), "{gui}");
    assert!(!gui.contains('`'), "no terminal advice in the GUI: {gui}");
}
