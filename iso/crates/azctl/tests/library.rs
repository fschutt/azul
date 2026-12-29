//! azctl as a library, as the AzCtl GUI calls it: a run writes to the writers it was handed and
//! never to the process, comes back with its exit code instead of ending the process, and runs
//! beside another run without the two mixing.

// ARCH30-3: the one place the test targets are excused (scripts/lints.py counts every other call): a test asks the file system it just
// built, and a failed stat fails its assertion. Production code is not under it: the lib built without `cfg(test)` still reports.
#![cfg_attr(
    test,
    allow(
        clippy::disallowed_methods,
        reason = "a test asserts on the files it made: a failed stat fails the assertion"
    )
)]

use std::io::Write;
use std::sync::{Arc, Mutex};

/// A writer the test reads back.
#[derive(Clone, Default)]
struct Sink(Arc<Mutex<Vec<u8>>>);

impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Sink {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

/// A config dir, a dev state dir and a keychain file of the test's own: nothing reads the
/// operator's.
fn isolated(dir: &std::path::Path) -> Vec<(String, String)> {
    let at = |p: &str| dir.join(p).display().to_string();
    vec![
        ("HOME".to_string(), at("home")),
        ("AZLIN_CONFIG_DIR".to_string(), at("config")),
        ("AZLIN_DEV_STATE".to_string(), at("dev")),
        ("AZLIN_KEYCHAIN".to_string(), "file".to_string()),
        ("AZLIN_KEYCHAIN_PASSPHRASE".to_string(), "test".to_string()),
    ]
}

/// `azctl <args>` in this process: the exit code, stdout, stderr.
fn run(args: &[&str], vars: &[(String, String)]) -> (i32, String, String) {
    let (out, err) = (Sink::default(), Sink::default());
    let mut io = azctl::Io::new(out.clone(), err.clone());
    for (k, v) in vars {
        io = io.with_var(k, v);
    }
    let code = azctl::run(args.iter().map(|s| s.to_string()).collect(), io);
    (code, out.text(), err.text())
}

/// The one JSON document a `--json` run printed.
fn document(stdout: &str) -> serde_json::Value {
    let lines: Vec<&str> = stdout.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(lines.len(), 1, "one document, got {stdout:?}");
    serde_json::from_str(lines[0]).unwrap()
}

#[test]
fn version_is_written_to_the_runs_stdout() {
    let (code, out, err) = run(&["version"], &[]);
    assert_eq!(code, 0);
    assert!(out.starts_with("azctl "), "{out:?}");
    assert!(err.is_empty(), "{err:?}");
}

#[test]
fn help_comes_back_with_exit_0_instead_of_ending_the_process() {
    // clap's own `exit` would end this test binary here
    let (code, out, _err) = run(&["--help"], &[]);
    assert_eq!(code, 0);
    assert!(out.contains("Usage:"), "{out:?}");
}

#[test]
fn a_command_that_does_not_parse_answers_a_usage_document_with_exit_2() {
    let (code, out, _err) = run(&["--json", "no-such-command"], &[]);
    assert_eq!(code, 2);
    let doc = document(&out);
    assert_eq!(doc["error"]["kind"], "usage", "{doc}");
}

#[test]
fn a_command_that_does_not_parse_in_text_mode_says_so_on_stderr_with_exit_2() {
    let (code, out, err) = run(&["no-such-command"], &[]);
    assert_eq!(code, 2);
    assert!(out.is_empty(), "{out:?}");
    assert!(err.contains("no-such-command"), "{err:?}");
}

#[test]
fn no_arguments_print_the_usage_on_stderr_with_exit_2() {
    let (code, out, err) = run(&[], &[]);
    assert_eq!(code, 2);
    assert!(out.is_empty(), "{out:?}");
    assert!(err.contains("usage") || err.contains("Usage"), "{err:?}");
}

#[test]
fn config_show_answers_its_document_for_the_runs_environment() {
    let dir = tempfile::tempdir().unwrap();
    let (code, out, err) = run(
        &["--json", "--env", "trial", "config", "show"],
        &isolated(dir.path()),
    );
    assert_eq!(code, 0, "{err}");
    let doc = document(&out);
    assert_eq!(doc["command"], "config show", "{doc}");
    assert_eq!(doc["env"], "trial", "{doc}");
}

#[test]
fn two_runs_at_once_each_get_their_own_document() {
    let dir = tempfile::tempdir().unwrap();
    let vars = isolated(dir.path());
    let handles: Vec<_> = ["trial", "live"]
        .into_iter()
        .map(|env| {
            let vars = vars.clone();
            std::thread::spawn(move || {
                let mut docs = Vec::new();
                for _ in 0..5 {
                    let (code, out, err) = run(&["--json", "--env", env, "config", "show"], &vars);
                    assert_eq!(code, 0, "{err}");
                    docs.push(document(&out));
                }
                (env, docs)
            })
        })
        .collect();
    for h in handles {
        let (env, docs) = h.join().unwrap();
        for doc in docs {
            assert_eq!(doc["env"], env, "the {env} run got {doc}");
        }
    }
}

#[test]
fn a_variable_handed_to_a_run_stays_out_of_the_process() {
    let dir = tempfile::tempdir().unwrap();
    let mut vars = isolated(dir.path());
    vars.push((
        "AZCTL_LIBRARY_TEST_ONLY_IN_THE_RUN".to_string(),
        "1".to_string(),
    ));
    let (code, _out, err) = run(&["--json", "--env", "trial", "config", "show"], &vars);
    assert_eq!(code, 0, "{err}");
    assert!(std::env::var("AZCTL_LIBRARY_TEST_ONLY_IN_THE_RUN").is_err());
}

#[test]
fn the_token_server_refuses_to_run_inside_another_program() {
    let (code, out, err) = run(&["token", "--help"], &[]);
    assert_eq!(code, 2);
    assert!(out.is_empty(), "{out:?}");
    assert!(err.contains("own process"), "{err:?}");
}

#[cfg(feature = "dev")]
#[test]
fn the_dev_servers_refuse_to_run_inside_another_program() {
    for role in ["dev-lb", "proxy", "acme-mock", "pay-sandbox"] {
        let (code, _out, err) = run(&[role], &[]);
        assert_eq!(code, 2, "{role}");
        assert!(err.contains("own process"), "{role}: {err:?}");
    }
}

/// The documents the AzCtl GUI reads typed are the library's own structs: its fixtures read into
/// them with the fields its pages show (`image_slug`, `uploaded_by`, `approvals`, not the names a
/// fixture once made up).
#[test]
fn the_guis_status_images_and_silences_fixtures_read_into_the_shared_types() {
    let status: azctl::api::StatusDoc =
        serde_json::from_str(include_str!("../../../../apps/azctl/fixtures/status.json")).unwrap();
    assert!(
        !status.blocks.is_empty() && !status.blocks[0].nodes.is_empty(),
        "{status:?}"
    );
    let images: azctl::api::ImagesDoc = serde_json::from_str(include_str!(
        "../../../../apps/azctl/fixtures/image-list.json"
    ))
    .unwrap();
    assert!(!images.images.is_empty());
    for i in &images.images {
        assert!(
            !i.image_slug.is_empty() && !i.uploaded_by.is_empty(),
            "{i:?}"
        );
    }
    assert!(images.images.iter().any(|i| i.approvals > 0), "{images:?}");
    let prepared = images.prepared.expect("the fixture prepares an image");
    assert!(
        !prepared.image_slug.is_empty() && !prepared.version.is_empty(),
        "{prepared:?}"
    );
    let silences: azctl::api::SilencesDoc = serde_json::from_str(include_str!(
        "../../../../apps/azctl/fixtures/alerts-silence-list.json"
    ))
    .unwrap();
    assert!(!silences.silences.is_empty());
    assert!(silences
        .silences
        .iter()
        .all(|s| !s.matchers.is_empty() && s.ends_at > s.starts_at));
}

/// A typed call is a run of its own like `run`: it answers its struct, or the error document's
/// fields, and prints nothing.
#[test]
fn a_typed_call_answers_the_error_documents_fields_and_prints_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut vars = isolated(dir.path());
    // a control plane nobody answers on
    vars.push((
        "AZLIN_TURSO_URL".to_string(),
        "http://127.0.0.1:9".to_string(),
    ));
    vars.push(("AZLIN_TURSO_TOKEN".to_string(), "test".to_string()));
    let io = |vars: &[(String, String)]| {
        let (out, err) = (Sink::default(), Sink::default());
        let mut io = azctl::Io::new(out.clone(), err);
        for (k, v) in vars {
            io = io.with_var(k, v);
        }
        (io, out)
    };
    let (i, out) = io(&vars);
    let f = azctl::api::status(i, Some("trial"), None).expect_err("nobody answers");
    assert_eq!(f.kind, "unreachable", "{f:?}");
    assert!(!f.message.is_empty());
    assert!(out.text().is_empty(), "{:?}", out.text());
    let (i, _) = io(&vars);
    assert_eq!(
        azctl::api::images(i, Some("trial"))
            .expect_err("nobody answers")
            .kind,
        "unreachable"
    );
    let (i, _) = io(&vars);
    assert_eq!(
        azctl::api::silences(i, Some("trial"))
            .expect_err("nobody answers")
            .kind,
        "unreachable"
    );
}

/// A Turso variable left in a shell points trial at another control database, never live: a live
/// run refuses and names it instead of connecting where it points (ENTERPRISE27 n10). The same for
/// every stand-in a trial run takes (K10-2..K10-6, ctl/env.rs `live_refused()`): a provider stand-in,
/// another domain, alert channels, the off-site login, a live
/// keychain entry.
#[test]
fn k10_a_live_run_refuses_the_stand_in_variables_a_trial_run_takes() {
    let dir = tempfile::tempdir().unwrap();
    for var in [
        "AZLIN_TURSO_URL",
        "AZLIN_TURSO_TOKEN",
        "AZLIN_TURSO_PLATFORM_API",
        "AZLIN_PROVIDER_API",
        "AZLIN_PROVIDER_FIXTURES",
        "AZLIN_DOMAIN",
        "AZLIN_DISCORD_WEBHOOK",
        "AZLIN_ALERT_WEBHOOK",
        "AZLIN_HEALTHCHECKS_PING",
        "AZLIN_ALERT_SECOND",
        "AZLIN_OFFSITE_USER",
        "AZLIN_OFFSITE_PASSWORD",
        "AZLIN_SECRET_LIVE_TURSO_TOKEN",
    ] {
        let mut vars = isolated(dir.path());
        vars.push((var.to_string(), "http://127.0.0.1:9".to_string()));
        let io = || {
            let mut io = azctl::Io::new(Sink::default(), Sink::default());
            for (k, v) in &vars {
                io = io.with_var(k, v);
            }
            io
        };
        let f = azctl::api::status(io(), Some("live"), None).expect_err("refused");
        assert_eq!(f.kind, "usage", "{var}: {f:?}");
        assert!(f.message.contains(var), "{var}: {}", f.message);
        let f = azctl::api::status(io(), Some("trial"), None)
            .expect_err("not configured or unreachable");
        assert_ne!(f.kind, "usage", "trial takes {var}: {f:?}");
    }
}

/// K10: `AZLIN_KEYCHAIN` naming no key store (a typo) refuses the run, a typed call too, before
/// any secret is read or written elsewhere than asked.
#[test]
fn k10_a_run_refuses_an_unknown_keychain_name() {
    let dir = tempfile::tempdir().unwrap();
    let mut vars = isolated(dir.path());
    for (k, v) in vars.iter_mut() {
        if k == "AZLIN_KEYCHAIN" {
            *v = "macOS".to_string();
        }
    }
    let mut io = azctl::Io::new(Sink::default(), Sink::default());
    for (k, v) in &vars {
        io = io.with_var(k, v);
    }
    let f = azctl::api::status(io, Some("trial"), None).expect_err("refused");
    assert_eq!(f.kind, "usage", "{f:?}");
    assert!(f.message.contains("AZLIN_KEYCHAIN"), "{}", f.message);
}

/// K10 (TESTREVIEW27 library.rs:295): a command line run refuses the unknown key store name as the
/// typed call does (its own check, in `run`), with usage, and writes no key store of its own.
#[test]
fn k10_a_command_line_run_refuses_an_unknown_keychain_name() {
    let dir = tempfile::tempdir().unwrap();
    let mut vars = isolated(dir.path());
    for (k, v) in vars.iter_mut() {
        if k == "AZLIN_KEYCHAIN" {
            *v = "macOS".to_string();
        }
    }
    let (code, out, err) = run(&["--json", "--env", "trial", "status"], &vars);
    assert_ne!(code, 0, "{out} {err}");
    let doc = document(&out);
    assert_eq!(doc["error"]["kind"], "usage", "{doc} {err}");
    assert!(
        doc["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("AZLIN_KEYCHAIN")),
        "{doc}"
    );
    assert!(
        !dir.path().join("config").join("keychain.enc").exists(),
        "a refused run wrote a key store"
    );
}

/// K10 (TESTREVIEW27): a run whose environment is named like production but is not `live`, or
/// another spelling of live, is refused where the run takes its name: a typed call and a command
/// line alike, before anything connects.
#[test]
fn k10_a_run_on_a_production_named_env_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let io = || {
        let mut io = azctl::Io::new(Sink::default(), Sink::default());
        for (k, v) in isolated(dir.path()) {
            io = io.with_var(k, v);
        }
        io
    };
    for name in ["prod", "live-eu", "LIVE"] {
        let f = azctl::api::status(io(), Some(name), None).expect_err("refused");
        assert_eq!(f.kind, "usage", "{name}: {f:?}");
        assert!(f.message.contains(name), "{name}: {}", f.message);
    }
    let (code, out, err) = run(
        &["--json", "--env", "LIVE", "status"],
        &isolated(dir.path()),
    );
    assert_ne!(code, 0);
    let doc = document(&out);
    assert_eq!(doc["error"]["kind"], "usage", "{doc} {err}");
}

#[test]
fn a_cancelled_typed_call_says_so() {
    let (out, err) = (Sink::default(), Sink::default());
    let io =
        azctl::Io::new(out, err).with_cancel(Arc::new(std::sync::atomic::AtomicBool::new(true)));
    let f = azctl::api::status(io, Some("trial"), None).expect_err("cancelled before it began");
    assert_eq!(f.kind, azctl::api::CANCELLED_KIND);
}

#[test]
fn a_cancelled_run_comes_back_with_the_cancelled_code_and_no_document() {
    let dir = tempfile::tempdir().unwrap();
    let (out, err) = (Sink::default(), Sink::default());
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let mut io = azctl::Io::new(out.clone(), err.clone()).with_cancel(cancel);
    for (k, v) in isolated(dir.path()) {
        io = io.with_var(k, v);
    }
    let code = azctl::run(
        ["--json", "--env", "trial", "config", "show"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
        io,
    );
    assert_eq!(code, azctl::CANCELLED);
    assert!(out.text().is_empty(), "{:?}", out.text());
}

/// The GUI greys out a preset this machine cannot hold: the library says which fit and why the
/// others do not, from the machine's memory alone (nothing starts).
#[test]
fn the_presets_say_which_fit_a_machine_and_why_the_others_do_not() {
    let settings = azctl::localcfg::LocalConfig::default();
    let fits = azctl::api::preset_fits(&settings, true, Some(8192));
    let names: Vec<&str> = fits.iter().map(|p| p.plan.preset.name()).collect();
    assert_eq!(names, ["single", "stage0", "cluster"]);
    assert!(fits[0].fit.fits && fits[1].fit.fits, "{fits:?}");
    assert!(!fits[2].fit.fits, "six VMs do not fit 8 GB");
    let why = fits[2].fit.reason.clone().unwrap_or_default();
    assert!(
        why.starts_with("too little RAM") && why.contains("this machine has 8 GB"),
        "{why}"
    );
    assert!(
        !why.contains("Linux PC"),
        "no advice for one machine: {why}"
    );
    assert!(azctl::api::preset_fits(&settings, false, Some(8192))
        .iter()
        .all(|p| p.fit.fits));
}

/// A start asked typed with a preset and other flags beside it is refused as the CLI refuses it,
/// before anything starts.
#[test]
fn a_typed_start_with_a_preset_and_a_layout_beside_it_is_a_usage_error() {
    let dir = tempfile::tempdir().unwrap();
    let (out, err) = (Sink::default(), Sink::default());
    let mut io = azctl::Io::new(out.clone(), err);
    for (k, v) in isolated(dir.path()) {
        io = io.with_var(k, v);
    }
    let req = azctl::api::UpRequest {
        preset: Some(azctl::api::Preset::Cluster),
        vms: false,
        layout: Some("2+1".to_string()),
        ..azctl::api::UpRequest::default()
    };
    let f = azctl::api::dev_up(io, &req).expect_err("a preset sets the layout");
    assert_eq!(f.kind, "usage", "{f:?}");
    assert!(out.text().is_empty());
}

/// Adding a disk or a server needs a running environment: without one the typed calls answer the
/// error the CLI's documents carry, and nothing is created.
#[test]
fn adding_storage_without_a_running_environment_says_there_is_none() {
    let dir = tempfile::tempdir().unwrap();
    let io = || {
        let mut io = azctl::Io::new(Sink::default(), Sink::default());
        for (k, v) in isolated(dir.path()) {
            io = io.with_var(k, v);
        }
        io
    };
    let f = azctl::api::dev_disk_add(io(), "n1", None).expect_err("nothing runs");
    assert_eq!(f.kind, "no_environment", "{f:?}");
    let f = azctl::api::dev_node_add(io(), None).expect_err("nothing runs");
    assert_eq!(f.kind, "no_environment", "{f:?}");
    let f =
        azctl::api::dev_disk_evacuate(io(), "n1", "azlin-data0", true).expect_err("nothing runs");
    assert_eq!(f.kind, "no_environment", "{f:?}");
    assert!(
        !dir.path().join("dev").join("nodes").exists(),
        "no disk was made"
    );
}

/// The rebalance view's poll and its stream need a running environment too; a tracker turns
/// the polls into a rate without a node asked.
#[test]
fn the_moves_need_a_running_environment_and_the_tracker_needs_no_node() {
    let dir = tempfile::tempdir().unwrap();
    let mut io = azctl::Io::new(Sink::default(), Sink::default());
    for (k, v) in isolated(dir.path()) {
        io = io.with_var(k, v);
    }
    let f = azctl::api::rebalance(io).expect_err("nothing runs");
    assert_eq!(f.kind, "no_environment", "{f:?}");
    let mut t = azctl::api::Tracker::default();
    let doc = |at_ms, moved, left| azctl::api::RebalanceDoc {
        at_ms,
        state: azctl::api::MoveState::Rebalancing,
        moved_bytes: moved,
        remaining_bytes: left,
        ..azctl::api::RebalanceDoc::default()
    };
    t.push(doc(0, 0, 1000));
    let v = t.push(doc(1_000, 100, 900));
    assert_eq!(v.rate, Some(100));
    assert_eq!(v.eta_secs, Some(azlin_proto::units::Secs::new(9)));
}

/// `azctl lb` is the operator's command for the Cloudflare load balancer and DNS (`lb sync` in the
/// runbooks), as `azctl --help` lists it. The local stack's balancer is a server role of its own
/// and must not take the name, or `azctl lb sync` starts a balancer that refuses `sync`.
#[test]
fn lb_is_the_operators_command_and_not_the_local_balancer() {
    let (code, out, err) = run(&["lb", "--help"], &[]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("sync"), "{out:?}");
}

/// A run brings the stack it needs, so a program may call it from any thread: here one of 1 MiB.
/// clap's parsers of the whole command tree alone take more than the 2 MiB of a spawned thread
/// in a debug build.
#[test]
fn a_run_works_on_a_thread_with_a_small_stack() {
    let dir = tempfile::tempdir().unwrap();
    let vars = isolated(dir.path());
    let worker = std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(move || run(&["--json", "--env", "trial", "config", "show"], &vars))
        .unwrap();
    let (code, out, err) = worker.join().unwrap();
    assert_eq!(code, 0, "{err}");
    assert!(document(&out).is_object(), "{out:?}");
}

/// TESTREVIEW27 prices_tests.rs:457: a confirmed restore names the export file its plan opened and
/// that file's SHA-256 (the plan's `details.sha256`); the same name holding other bytes since the
/// plan is refused before anything is read from it or written anywhere. The bytes the plan saw go
/// past that check (and on to the export's own reading).
#[test]
fn restore_refuses_a_file_changed_since_its_plan() {
    let dir = tempfile::tempdir().unwrap();
    let io = || {
        let mut io = azctl::Io::new(Sink::default(), Sink::default());
        for (k, v) in isolated(dir.path()) {
            io = io.with_var(k, v);
        }
        io
    };
    let file = dir.path().join("turso-trial-2026-10-29.azlb");
    std::fs::write(&file, b"the export the plan opened").unwrap();
    let planned = azlin_proto::sigv4::sha256_hex(b"the export the plan opened");
    std::fs::write(&file, b"another export under the same name").unwrap();
    let f = azctl::api::golive_backup_restore(
        io(),
        Some("trial"),
        Some(&file),
        Some(&planned),
        None,
        azctl::api::OldMaster::Needed,
        false,
    )
    .expect_err("refused");
    assert_eq!(f.kind, "refused", "{f:?}");
    assert!(
        f.message.contains("changed since its plan"),
        "{}",
        f.message
    );
    // the bytes the plan saw: past the check, refused by what follows (no export to decrypt)
    std::fs::write(&file, b"the export the plan opened").unwrap();
    let f = azctl::api::golive_backup_restore(
        io(),
        Some("trial"),
        Some(&file),
        Some(&planned),
        None,
        azctl::api::OldMaster::Needed,
        false,
    )
    .expect_err("not an export");
    assert!(!f.message.contains("changed since its plan"), "{f:?}");
}

/// REVIEW28 C2-11 (a): `backup restore --into-env` takes the environment's name through the rule
/// `--env` has. `Live`, `LIVE`, `prod` and `live-eu` were trials to the live guard (no question, no
/// audit row), and the restore went on to connect them, with the shell's `AZLIN_TURSO_URL` when one
/// was set. Now each is a usage error before any file is read, and `live` itself refuses a stand-in
/// variable of the shell before it asks anything.
#[test]
fn c2_11_a_restore_target_is_an_environment_name_the_rule_accepts() {
    let dir = tempfile::tempdir().unwrap();
    let vars = isolated(dir.path());
    let restore = |into: &str, vars: &[(String, String)]| {
        run(
            &[
                "--json",
                "--yes",
                "backup",
                "restore",
                "--from",
                "/nowhere/export.azlb",
                "--into-env",
                into,
                "--force",
            ],
            vars,
        )
    };
    for into in ["Live", "LIVE", "prod", "live-eu"] {
        let (code, out, err) = restore(into, &vars);
        let doc = document(&out);
        assert_eq!(code, 2, "{into}: {doc} {err}");
        assert_eq!(doc["error"]["kind"], "usage", "{into}: {doc}");
        assert!(
            doc["error"]["message"]
                .as_str()
                .is_some_and(|m| m.contains(into)),
            "{into}: {doc}"
        );
    }
    let mut stand_in = vars.clone();
    stand_in.push((
        "AZLIN_TURSO_URL".to_string(),
        "http://127.0.0.1:9".to_string(),
    ));
    let (code, out, err) = restore("live", &stand_in);
    let doc = document(&out);
    assert_eq!(code, 2, "{doc} {err}");
    assert_eq!(doc["error"]["kind"], "usage", "{doc}");
    assert!(
        doc["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("AZLIN_TURSO_URL")),
        "{doc}"
    );
}
