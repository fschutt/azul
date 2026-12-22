//! The whole local stack from one call, the parts that need no running stack: where it keeps its
//! keys (where the scripts find them too), the keys it makes once, the start it asks `dev up`
//! for, its marker, the state of its parts from their processes, a stack `dev up` alone started,
//! the check's outcome, and AzDrive's test profiles, whose secrets never reach the login keychain.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::*;
use crate::localcfg::{LocalConfig, Preset};
use crate::localstack::{Component, Found, LocalStack, PartState, StackRequest};

fn plan() -> LocalStack {
    let found = Found {
        checkout: true,
        workers_runner: true,
        relay: true,
        sqld: true,
    };
    LocalStack::plan(&LocalConfig::default(), &StackRequest::default(), &found).unwrap()
}

#[test]
fn the_stack_keeps_its_keys_where_the_scripts_find_them() {
    let p = StackPaths::of(Path::new("/s/dev"));
    assert_eq!(p.keys, Path::new("/s/dev/stack/keys"));
    assert_eq!(
        p.apps_db_token(),
        Path::new("/s/dev/stack/keys/apps-db/rw.jwt")
    );
    assert_eq!(
        p.apps_db_public(),
        Path::new("/s/dev/stack/keys/apps-db/jwt.pub.pem")
    );
    assert_eq!(
        p.control_rw(),
        Path::new("/s/dev/stack/keys/control-rw.jwt")
    );
    assert_eq!(
        p.issuer_keys(),
        Path::new("/s/dev/stack/keys/issuer-keys.json")
    );
    assert_eq!(p.apps_db_data(), Path::new("/s/dev/stack/apps-db"));
    assert_eq!(
        p.profile(TestProfile::A),
        Path::new("/s/dev/stack/profiles/a")
    );
    assert_eq!(
        p.profile(TestProfile::B),
        Path::new("/s/dev/stack/profiles/b")
    );
    assert_eq!(p.backups, Path::new("/s/dev/stack/backups"));
}

/// The apps' database has a key of its own (a Worker's token for it cannot open the control
/// plane's), made once; the Workers' token for the control plane is signed by its key.
#[test]
fn the_stacks_keys_are_made_once_and_signed_by_the_right_key() {
    let dir = tempfile::tempdir().unwrap();
    let p = StackPaths::of(dir.path());
    let control = azlin_proto::keys::Seed::generate();
    make_keys(&p, &control).unwrap();
    let first = std::fs::read_to_string(p.apps_db_token()).unwrap();
    let public = std::fs::read_to_string(p.apps_db_public()).unwrap();
    make_keys(&p, &control).unwrap();
    assert_eq!(
        std::fs::read_to_string(p.apps_db_public()).unwrap(),
        public,
        "kept"
    );
    assert_eq!(
        std::fs::read_to_string(p.apps_db_token()).unwrap(),
        first,
        "kept"
    );
    let apps_key = crate::localdb::public_key_of_pem(&public).unwrap();
    assert_ne!(
        apps_key,
        control.identity().verifying_key(),
        "a key of its own"
    );
    let control_rw = std::fs::read_to_string(p.control_rw()).unwrap();
    assert_eq!(control_rw.split('.').count(), 3, "a JWT");
    // C41: the watcher's token names its own tables; the token Worker's names none
    let claims = |jwt: &str| -> serde_json::Value {
        use base64::Engine;
        let body = jwt.split('.').nth(1).unwrap();
        let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(body)
            .unwrap();
        serde_json::from_slice(&raw).unwrap()
    };
    let watcher = claims(&std::fs::read_to_string(p.control_watcher()).unwrap());
    let rules = watcher["fine_grained_permissions"]
        .as_array()
        .expect("scoped");
    let tables: Vec<&str> = rules
        .iter()
        .flat_map(|r| r["t"].as_array().unwrap().iter())
        .filter_map(serde_json::Value::as_str)
        .collect();
    assert!(tables.contains(&"pages"), "{tables:?}");
    assert!(!tables.contains(&"drives"), "{tables:?}");
    assert_eq!(watcher["sub"], "watcher");
    assert!(claims(&control_rw)
        .get("fine_grained_permissions")
        .is_none_or(|v| v.is_null()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(p.apps_db_token())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "only its owner reads a token");
    }
}

/// The test values the stack keeps in its own secrets repo sit on its port base (the mock host's
/// WebDAV stand-in, the watcher's test webhook, the control plane's database), each under a name
/// the Setup page knows; no provider's value, and no Workers' token without one.
#[test]
fn the_stacks_test_secrets_sit_on_its_port_base_under_names_the_setup_page_knows() {
    let found = Found {
        checkout: true,
        workers_runner: true,
        relay: true,
        sqld: true,
    };
    let mut cfg = LocalConfig::default();
    cfg.services.port_base = Some(18_080);
    let s = LocalStack::plan(&cfg, &StackRequest::default(), &found).unwrap();
    let v = dev_secret_values(&s, "a-token\n", "w-token\n");
    let get = |k: &str| v.iter().find(|(n, _)| n == k).map(|(_, x)| x.as_str());
    assert_eq!(get("offsite.url"), Some("http://127.0.0.1:18797/"));
    assert_eq!(get("offsite.user"), Some("azlin-local"));
    assert_eq!(
        get("watcher.discord_webhook"),
        Some("http://127.0.0.1:18799/discord/local")
    );
    assert_eq!(
        get("watcher.alert_webhook"),
        Some("http://127.0.0.1:18799/hook/local")
    );
    assert_eq!(
        get("watcher.healthchecks_ping"),
        Some("http://127.0.0.1:18799/ping/local")
    );
    assert_eq!(
        get("token-server.control_url"),
        Some("http://127.0.0.1:18080")
    );
    assert_eq!(get("watcher.control_url"), Some("http://127.0.0.1:18080"));
    assert_eq!(get("token-server.control_token"), Some("a-token"));
    assert_eq!(
        get("watcher.control_token"),
        Some("w-token"),
        "the watcher's own (C41)"
    );
    for (name, value) in &v {
        assert!(super::super::setup::secret_key_ok(name), "{name}");
        assert!(
            super::super::setup::KNOWN_SECRETS.contains(&name.as_str()),
            "{name}: the Setup page reports it"
        );
        assert!(!value.is_empty(), "{name}");
    }
    for provider in ["cloudflare.", "provider-", "token-server.turso_"] {
        assert!(
            !v.iter().any(|(n, _)| n.starts_with(provider)),
            "{provider}: the local environment uses none"
        );
    }
    let without = dev_secret_values(&s, "", "");
    assert!(
        !without.iter().any(|(n, _)| n.ends_with(".control_token")),
        "{without:?}"
    );
    assert!(without.iter().any(|(n, _)| n == "watcher.control_url"));
}

#[test]
fn the_start_is_the_preset_or_the_custom_shape() {
    let s = plan();
    let r = up_request(&s);
    assert_eq!(r.preset, Some(Preset::Stage0));
    assert!(!r.vms);
    assert_eq!((r.nodes, r.layout.clone()), (None, None));
    let mut custom = plan();
    custom.custom = Some(crate::localstack::CustomStart {
        nodes: Some(1),
        layout: Some("4+2".into()),
        disks_per_node: Some(8),
    });
    custom.vms = true;
    let r = up_request(&custom);
    assert_eq!(r.preset, None);
    assert_eq!(r.nodes, Some(1));
    assert_eq!(r.layout.as_deref(), Some("4+2"));
    assert_eq!(r.disks_per_node, Some(8));
    assert!(r.vms);
}

#[test]
fn the_marker_says_a_start_runs_then_why_it_failed() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(read_marker(dir.path()), None);
    mark(dir.path(), &Marker::starting(42, 1000));
    let m = read_marker(dir.path()).unwrap();
    assert_eq!((m.pid, m.failure.clone()), (42, None));
    mark(dir.path(), &m.failed("the relay did not come up"));
    assert_eq!(
        read_marker(dir.path()).unwrap().failure.as_deref(),
        Some("the relay did not come up")
    );
    clear_marker(dir.path());
    assert_eq!(read_marker(dir.path()), None);
}

/// A machine's processes as a test makes them up: pid files by name, and the pids that run.
struct Procs {
    pids: BTreeMap<&'static str, u32>,
    alive: Vec<u32>,
}

impl ProcLook for Procs {
    fn pid(&self, name: &str) -> Option<u32> {
        self.pids.get(name).copied()
    }
    fn alive(&self, pid: u32) -> bool {
        self.alive.contains(&pid)
    }
}

#[test]
fn each_parts_state_comes_from_its_processes_and_its_log_is_named() {
    let s = plan();
    let procs = Procs {
        pids: BTreeMap::from([
            ("sqld", 10),
            ("lb", 11),
            ("token", 12),
            ("worker-watcher", 13),
        ]),
        alive: vec![10, 12, 13, 21],
    };
    let nodes = vec![NodeProc {
        pid: Some(21),
        log: "/s/dev/nodes/n1/s3d.log".into(),
    }];
    let parts = part_statuses(&s, Path::new("/s/dev"), &procs, &nodes, &|_| None);
    let state = |c: Component| parts.iter().find(|p| p.component == c).unwrap().state;
    assert_eq!(state(Component::ControlDb), PartState::Running);
    assert_eq!(state(Component::Storage), PartState::Running);
    assert_eq!(
        state(Component::LoadBalancer),
        PartState::Failed,
        "its pid file outlived it"
    );
    assert_eq!(state(Component::TokenServer), PartState::Running);
    assert_eq!(state(Component::AppsDb), PartState::Stopped);
    assert_eq!(
        state(Component::Watcher),
        PartState::Failed,
        "its mock host (webhook, tick) is missing"
    );
    assert_eq!(state(Component::Relay), PartState::Off);
    let db = parts
        .iter()
        .find(|p| p.component == Component::ControlDb)
        .unwrap();
    assert_eq!(db.pids, [10]);
    assert_eq!(db.logs, ["/s/dev/sqld.log"]);
    assert_eq!(db.address.as_deref(), Some("http://127.0.0.1:8080"));
    let storage = parts
        .iter()
        .find(|p| p.component == Component::Storage)
        .unwrap();
    assert_eq!(storage.logs, ["/s/dev/nodes/n1/s3d.log"]);
    let starting = part_statuses(&s, Path::new("/s/dev"), &procs, &nodes, &|c| {
        (c == Component::TokenServer).then_some(false)
    });
    let token = starting
        .iter()
        .find(|p| p.component == Component::TokenServer)
        .unwrap();
    assert_eq!(
        token.state,
        PartState::Starting,
        "it runs and does not answer yet"
    );
}

/// A start of the recorded stack after a restart of the computer (or a crash) starts each part
/// that does not run, in the start's order, and leaves what runs alone.
#[test]
fn a_start_resumes_each_part_that_does_not_run_in_the_starts_order() {
    let s = plan();
    let procs = Procs {
        // the database's pid file outlived it; nothing else of the stack has one
        pids: BTreeMap::from([("sqld", 10), ("lb", 11)]),
        alive: vec![11],
    };
    let nodes = vec![NodeProc {
        pid: None,
        log: String::new(),
    }];
    let parts = part_statuses(&s, Path::new("/s/dev"), &procs, &nodes, &|_| None);
    let todo = resume_parts(&s, &parts);
    let on: Vec<Component> = s.running_order();
    let want: Vec<Component> = on
        .iter()
        .copied()
        .filter(|c| *c != Component::LoadBalancer)
        .collect();
    assert_eq!(todo, want, "all but the load balancer, which runs");
    assert_eq!(
        todo.first(),
        Some(&Component::ControlDb),
        "the database first"
    );
    let running: Vec<PartStatus> = parts
        .iter()
        .map(|p| PartStatus {
            state: if p.state == PartState::Off {
                PartState::Off
            } else {
                PartState::Running
            },
            ..p.clone()
        })
        .collect();
    assert!(resume_parts(&s, &running).is_empty(), "a stack that runs");
}

/// FULLFLOW26's crashed stack (sqld, stage 0, 0 of 9 parts running) after a restart of the
/// computer: each pid file is from before the boot and names a process that runs now (this
/// test's), which must not count. Nothing of the stack runs, and a start resumes every part of
/// its plan in order (it answered "runs already" before).
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn a_crashed_stack_from_before_a_restart_resumes_every_part() {
    let dir = tempfile::tempdir().unwrap();
    let mut dev: DevJson =
        serde_json::from_str(include_str!("../../../../fixtures/stack-crashed/dev.json")).unwrap();
    let s: LocalStack = serde_json::from_str(include_str!(
        "../../../../fixtures/stack-crashed/stack.json"
    ))
    .unwrap();
    let node_dir = dir.path().join("nodes").join("n1");
    std::fs::create_dir_all(&node_dir).unwrap();
    dev.nodes[0].dir = node_dir.display().to_string();
    let boot = crate::ctl::procs::boot_time().expect("the boot reads");
    let before =
        std::time::UNIX_EPOCH + std::time::Duration::from_secs(u64::try_from(boot - 3600).unwrap());
    let mut files = vec![node_dir.join("s3d.pid")];
    for what in [
        "sqld",
        "lb",
        "acme",
        "sandbox",
        "token",
        "apps-db",
        "worker-watcher",
        "worker-meet",
        "mocks",
    ] {
        files.push(dir.path().join(format!("{what}.pid")));
    }
    for f in &files {
        std::fs::write(f, std::process::id().to_string()).unwrap();
        std::fs::File::options()
            .write(true)
            .open(f)
            .unwrap()
            .set_modified(before)
            .unwrap();
    }
    let look = InDir(dir.path().to_path_buf());
    let parts = part_statuses(&s, dir.path(), &look, &node_procs(&dev), &|_| None);
    let on: Vec<&PartStatus> = parts.iter().filter(|p| p.state != PartState::Off).collect();
    assert_eq!(on.len(), 9, "{parts:?}");
    assert!(
        on.iter().all(|p| p.state == PartState::Stopped),
        "a pid from before the boot runs nothing: {parts:?}"
    );
    assert_eq!(resume_parts(&s, &parts), s.running_order());
    assert!(
        look.ran("token") && look.ran("mocks"),
        "a start resumes them"
    );
}

/// After a restart of the computer the pid files are from before the boot: they name no
/// process, but the parts they belong to were started, and a start resumes them.
#[test]
fn a_stack_dev_up_alone_started_keeps_its_parts_over_a_restart() {
    struct Stale;
    impl ProcLook for Stale {
        fn pid(&self, _name: &str) -> Option<u32> {
            None
        }
        fn alive(&self, _pid: u32) -> bool {
            false
        }
        fn ran(&self, name: &str) -> bool {
            name == "token" || name == "acme"
        }
    }
    let s = plan_of_dev(
        &crate::ctl::dev::DevJson::default(),
        &LocalConfig::default(),
        &Stale,
    );
    assert!(s.on(Component::TokenServer) && s.on(Component::LocalCa));
    assert!(!s.on(Component::Relay));
}

/// A stack `dev up` alone started (no plan recorded): its parts are what dev.json and the pid
/// files say ran.
#[test]
fn a_stack_dev_up_alone_started_shows_what_it_runs() {
    let dev = crate::ctl::dev::DevJson {
        load_balancer: true,
        pay_sandbox: Some("http://127.0.0.1:8784".into()),
        iroh_relay: None,
        preset: Some("single".into()),
        mode: "vms".into(),
        ..Default::default()
    };
    let procs = Procs {
        pids: BTreeMap::from([("token", 12)]),
        alive: vec![12],
    };
    let s = plan_of_dev(&dev, &LocalConfig::default(), &procs);
    assert!(s.on(Component::ControlDb) && s.on(Component::Storage));
    assert!(s.on(Component::LoadBalancer) && s.on(Component::PaymentSandbox));
    assert!(s.on(Component::TokenServer), "its pid file");
    assert!(!s.on(Component::Relay) && !s.on(Component::AppsDb) && !s.on(Component::Meet));
    assert_eq!(s.preset, Preset::Single);
    assert!(s.vms);
}

#[test]
fn the_checks_outcome_is_each_step_and_whether_all_passed() {
    let mut suite = crate::ctl::testing::Suite::new("purchase");
    suite.checks.push(crate::ctl::testing::Check {
        name: "a card checkout".into(),
        ok: true,
        outcome: crate::ctl::testing::Outcome::Passed,
        basis: Some(crate::ctl::testing::Basis::Text),
        unrun: None,
        detail: "paid".into(),
        ms: azlin_proto::units::Millis::new(30),
    });
    suite.checks.push(crate::ctl::testing::Check {
        name: "a file on the new drive".into(),
        ok: false,
        outcome: crate::ctl::testing::Outcome::Failed,
        basis: None,
        unrun: None,
        detail: "403".into(),
        ms: azlin_proto::units::Millis::new(5),
    });
    let c = outcome_of(&suite, 1_000);
    assert!(!c.ok);
    assert_eq!(c.at, 1_000);
    assert_eq!(c.steps.len(), 2);
    assert_eq!(
        c.first_failure().map(|s| s.name.as_str()),
        Some("a file on the new drive")
    );
}

#[test]
fn the_token_server_sells_a_signed_ladder_once_its_version_is_one_or_more() {
    assert_eq!(
        ladder_version(&serde_json::json!({"ladder": {"version": 3}})),
        Some(3)
    );
    assert_eq!(
        ladder_version(&serde_json::json!({"ladder": {"version": 0}})),
        Some(0)
    );
    assert_eq!(ladder_version(&serde_json::json!({"tiers": []})), None);
}

/// AzDrive on a test profile: its own data, drives, home and cache, and its secrets in the
/// profile's keyring file, never the login keychain (whose prompts flood a person testing); the
/// local endpoints; the sandbox's pages are plain http on this computer.
#[test]
fn azdrive_on_a_test_profile_keeps_its_secrets_in_the_profiles_keyring_file() {
    let p = StackPaths::of(Path::new("/s/dev"));
    let ends = Endpoints {
        token: "http://127.0.0.1:8081".into(),
        s3: "http://127.0.0.1:9000".into(),
        relay: Some("http://127.0.0.1:3340".into()),
        meet: Some("http://127.0.0.1:8790".into()),
    };
    let l = azdrive_launch(&p, TestProfile::A, &ends);
    let env: BTreeMap<&str, &str> = l
        .env
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    assert_eq!(env["AZ_KEYRING"], "file");
    assert_eq!(
        env["AZ_KEYRING_FILE"],
        "/s/dev/stack/profiles/a/keyring.json"
    );
    assert_eq!(
        env["AZLIN_CONFIG"],
        "/s/dev/stack/profiles/a/azlin-config.json"
    );
    assert_eq!(env["AZLIN_DATA"], "/s/dev/stack/profiles/a/data");
    assert_eq!(env["AZLIN_TOKEN_URL"], "http://127.0.0.1:8081");
    assert_eq!(env["AZLIN_S3_URL"], "http://127.0.0.1:9000");
    assert_eq!(env["AZLIN_PROFILE"], "local");
    assert!(env["AZ_E2E_ALLOW_HTTP"].contains("http://127.0.0.1:*"));
    let args = l.args.join(" ");
    for want in [
        "--data-dir /s/dev/stack/profiles/a/data",
        "--drives /s/dev/stack/profiles/a/drives.json",
        "--home /s/dev/stack/profiles/a/home",
        "--downloads /s/dev/stack/profiles/a/downloads",
        "--cache-dir /s/dev/stack/profiles/a/cache",
        "--token-url http://127.0.0.1:8081",
    ] {
        assert!(args.contains(want), "{want} in {args}");
    }
    let b = azdrive_launch(&p, TestProfile::B, &ends);
    let b_env: BTreeMap<&str, &str> = b
        .env
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    assert_eq!(
        b_env["AZ_KEYRING_FILE"], "/s/dev/stack/profiles/b/keyring.json",
        "another computer"
    );
    assert_eq!(l.log, PathBuf::from("/s/dev/stack/profiles/a/azdrive.log"));
}

#[test]
fn a_test_profiles_config_names_the_stacks_endpoints() {
    let ends = Endpoints {
        token: "http://127.0.0.1:18081".into(),
        s3: "http://127.0.0.1:19000".into(),
        relay: None,
        meet: Some("http://127.0.0.1:18790".into()),
    };
    let c = profile_config(&ends);
    assert_eq!(c["endpoints"]["profile"], "local");
    assert_eq!(c["endpoints"]["token"], "http://127.0.0.1:18081");
    assert_eq!(c["endpoints"]["s3"], "http://127.0.0.1:19000");
    assert_eq!(c["endpoints"]["meet"], "http://127.0.0.1:18790");
    assert!(
        c["endpoints"].get("relay").is_none(),
        "no relay: the public ones"
    );
    assert_eq!(TestProfile::parse("B"), Some(TestProfile::B));
    assert_eq!(TestProfile::parse("c"), None);
}

/// `dev stack up --dry-run`: every part that starts, in order, with its address; what is left
/// out and why; the operator's steps; the check when asked.
#[test]
fn the_up_plan_lists_each_part_in_order_with_its_address_and_what_is_left_out() {
    let mut s = plan();
    s.check = true;
    if let Some(m) = s.parts.iter_mut().find(|p| p.component == Component::Meet) {
        m.on = false;
        m.why_not = Some("it needs the checkout".into());
    }
    let a = plan_action(&s);
    assert_eq!(a.action, "dev stack up");
    assert!(a.dry_run);
    let steps = a.steps.join("\n");
    let at = |w: &str| steps.find(w).unwrap_or_else(|| panic!("{w} in\n{steps}"));
    assert!(at("the control plane's database") < at("the storage servers"));
    assert!(at("the storage servers") < at("the token server"));
    assert!(at("the token server") < at("the operator's first steps"));
    assert!(at("the operator's first steps") < at("check"));
    assert!(steps.contains("http://127.0.0.1:8080"), "{steps}");
    assert!(
        a.warnings
            .iter()
            .any(|w| w.contains("AzMeet's server") && w.contains("checkout")),
        "{:?}",
        a.warnings
    );
}

fn words(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn the_command_lines_of_the_stack_parse() {
    use clap::Parser;
    for line in [
        "azctl dev stack up",
        "azctl dev stack up --preset cluster --vms --with relay,fault-proxy --without meet --check",
        "azctl dev stack up --nodes 1 --layout 4+2 --disks-per-node 12 --processes --token-worker --port-base 18080",
        "azctl dev stack up --dry-run",
        "azctl dev stack down",
        "azctl --yes dev stack wipe",
        "azctl dev stack status --ask",
        "azctl dev stack restart apps-db",
        "azctl dev stack check",
        "azctl dev stack open-azdrive --profile b",
    ] {
        let r = crate::ctl::Cli::try_parse_from(line.split_whitespace());
        assert!(r.is_ok(), "`{line}`: {:?}", r.err().map(|e| e.to_string()));
    }
    let both = crate::ctl::Cli::try_parse_from(words(&[
        "azctl",
        "dev",
        "stack",
        "up",
        "--token-worker",
        "--token-native",
    ]));
    assert!(both.is_err(), "the token server is one or the other");
}

#[test]
fn a_request_is_the_preset_or_a_shape_of_ones_own_and_the_parts_asked_for() {
    let r = request_of(&UpArgs {
        preset: Some("cluster".into()),
        vms: true,
        with: Some("relay, fault-proxy".into()),
        without: Some("meet".into()),
        token_native: true,
        check: true,
        ..UpArgs::default()
    })
    .unwrap();
    assert_eq!(r.preset, Preset::Cluster);
    assert!(r.vms && r.check);
    assert_eq!(r.with, [Component::Relay, Component::FaultProxy]);
    assert_eq!(r.without, [Component::Meet]);
    assert_eq!(r.token_worker, Some(false));
    assert_eq!(r.custom, None);
    let custom = request_of(&UpArgs {
        nodes: Some(1),
        layout: Some("4+2".into()),
        disks_per_node: Some(8),
        ..UpArgs::default()
    })
    .unwrap();
    assert_eq!(
        custom.custom,
        Some(crate::localstack::CustomStart {
            nodes: Some(1),
            layout: Some("4+2".into()),
            disks_per_node: Some(8),
        })
    );
    let both = request_of(&UpArgs {
        preset: Some("stage0".into()),
        nodes: Some(3),
        ..UpArgs::default()
    });
    assert!(both.is_err(), "a preset sets the shape itself");
    let unknown = request_of(&UpArgs {
        with: Some("nothing".into()),
        ..UpArgs::default()
    });
    assert!(unknown.is_err());
    let huge = request_of(&UpArgs {
        preset: Some("huge".into()),
        ..UpArgs::default()
    });
    assert!(huge.is_err());
}
