//! No azul types here: how the runner turns azctl's output into lines and events, and a job of
//! the linked azctl from start to its last event.

use std::sync::{atomic::AtomicBool, Arc};

use super::*;

#[test]
fn bytes_become_lines_across_reads() {
    let mut b = LineBuffer::default();
    assert_eq!(b.push(b"one\ntw"), vec!["one".to_string()]);
    assert_eq!(b.push(b"o\r\nthree"), vec!["two".to_string()], "a CR before the LF is dropped");
    assert!(b.push(b"").is_empty());
    assert_eq!(b.finish(), Some("three".to_string()));
    let empty = LineBuffer::default();
    assert_eq!(empty.finish(), None);
    let mut many = LineBuffer::default();
    assert_eq!(
        many.push(b"a\nb\n\nc\n"),
        vec!["a".to_string(), "b".to_string(), String::new(), "c".to_string()]
    );
}

#[test]
fn a_line_with_invalid_utf8_is_kept() {
    let mut b = LineBuffer::default();
    assert_eq!(b.push(b"caf\xc3"), Vec::<String>::new(), "a character split across reads");
    assert_eq!(b.push(b"\xa9 \xff\n"), vec!["caf\u{e9} \u{fffd}".to_string()]);
}

#[test]
fn the_tail_keeps_the_last_lines_and_counts_them_all() {
    let mut t = Tail::new(3);
    for i in 0..5 {
        t.push(i.to_string());
    }
    assert_eq!(t.lines(), vec!["2".to_string(), "3".to_string(), "4".to_string()]);
    assert_eq!(t.total(), 5);
    let mut none = Tail::new(0);
    none.push("x".to_string());
    assert!(none.lines().is_empty());
    assert_eq!(none.total(), 1);
}

/// Runs `args` on the linked azctl the way a job thread does; every event it delivered.
fn job(args: &[&str], cancel: &Arc<AtomicBool>, stream: bool) -> Vec<JobEvent> {
    let mut events = Vec::new();
    drive(
        &Backend::Library,
        Work::Args(args.iter().map(|s| s.to_string()).collect()),
        stream,
        None,
        Vec::new(),
        None,
        cancel,
        |batch| {
            events.extend(batch);
            true
        },
        || false,
    );
    events
}

fn done_of(events: &[JobEvent]) -> &JobDone {
    match events.last() {
        Some(JobEvent::Done(d)) => d.as_ref(),
        other => panic!("the last event is not Done: {other:?}"),
    }
}

/// The job runs azctl in AzCtl's own process: no binary to find, nothing spawned.
#[test]
fn a_job_runs_the_linked_azctl_and_hands_back_its_stdout_and_exit_code() {
    let events = job(&["version"], &Arc::new(AtomicBool::new(false)), false);
    let done = done_of(&events);
    assert_eq!(done.exit, Some(0), "{done:?}");
    assert!(done.stdout.starts_with("azctl "), "{done:?}");
    assert!(!done.cancelled);
    assert_eq!(done.spawn_error, None);
}

#[test]
fn a_jobs_document_is_its_stdout_and_its_exit_code_azctls() {
    let events = job(&["--json", "no-such-command"], &Arc::new(AtomicBool::new(false)), false);
    let done = done_of(&events);
    assert_eq!(done.exit, Some(2), "{done:?}");
    let doc: serde_json::Value = serde_json::from_str(done.stdout.trim()).expect("one document");
    assert_eq!(doc["error"]["kind"], "usage", "{doc}");
}

/// What azctl says on stderr is the job's progress, and its last lines stay with the end.
#[test]
fn a_jobs_stderr_is_its_progress_and_its_tail() {
    let events = job(&["no-such-command"], &Arc::new(AtomicBool::new(false)), false);
    let progress: Vec<&String> = events
        .iter()
        .filter_map(|e| match e {
            JobEvent::Progress(lines) => Some(lines),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(progress.iter().any(|l| l.contains("no-such-command")), "{events:?}");
    let done = done_of(&events);
    assert_eq!(done.exit, Some(2));
    assert!(done.stderr_tail.iter().any(|l| l.contains("no-such-command")), "{done:?}");
    assert!(done.stdout.is_empty(), "{done:?}");
}

#[test]
fn a_streaming_job_hands_its_stdout_over_as_lines() {
    let events = job(&["version"], &Arc::new(AtomicBool::new(false)), true);
    let lines: Vec<&String> = events
        .iter()
        .filter_map(|e| match e {
            JobEvent::Lines(lines) => Some(lines),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(lines.iter().any(|l| l.starts_with("azctl ")), "{events:?}");
    assert!(done_of(&events).stdout.is_empty(), "a stream keeps no whole stdout");
}

/// Cancel sets the run's flag: the command stops, the job ends cancelled, with no exit code.
#[test]
fn a_cancelled_job_ends_cancelled_without_an_exit_code() {
    let cancel = Arc::new(AtomicBool::new(true));
    let events = job(&["--json", "config", "show"], &cancel, false);
    let done = done_of(&events);
    assert!(done.cancelled, "{done:?}");
    assert_eq!(done.exit, None);
}

/// The window going away cancels the job the same way.
#[test]
fn a_job_whose_window_is_gone_is_cancelled() {
    let cancel = Arc::new(AtomicBool::new(false));
    let mut events = Vec::new();
    drive(
        &Backend::Library,
        Work::Args(vec!["--json".to_string(), "config".to_string(), "show".to_string()]),
        false,
        None,
        Vec::new(),
        None,
        &cancel,
        |batch| {
            events.extend(batch);
            true
        },
        || true,
    );
    assert!(cancel.load(std::sync::atomic::Ordering::Relaxed));
    assert!(done_of(&events).cancelled);
}

/// A job's variables are the run's own (a secret a form hands azctl, never on its command line):
/// azctl sees them, AzCtl's process does not.
#[test]
fn a_jobs_variables_reach_its_run_and_stay_out_of_the_process() {
    let dir = std::env::temp_dir().join(format!("azctl-runner-vars-{}", std::process::id()));
    let at = |p: &str| dir.join(p).display().to_string();
    let vars = vec![
        ("AZLIN_CONFIG_DIR".to_string(), at("config")),
        ("AZLIN_DEV_STATE".to_string(), at("dev")),
        ("AZLIN_KEYCHAIN".to_string(), "file".to_string()),
        ("AZLIN_KEYCHAIN_PASSPHRASE".to_string(), "test".to_string()),
        ("AZLIN_TURSO_URL".to_string(), "libsql://handed-by-the-job.example".to_string()),
    ];
    let mut events = Vec::new();
    drive(
        &Backend::Library,
        Work::Args(["--json", "--env", "trial", "config", "show"].iter().map(|s| s.to_string()).collect()),
        false,
        None,
        vars,
        None,
        &Arc::new(AtomicBool::new(false)),
        |batch| {
            events.extend(batch);
            true
        },
        || false,
    );
    let _ = std::fs::remove_dir_all(&dir);
    let done = done_of(&events);
    assert_eq!(done.exit, Some(0), "{done:?}");
    let doc: serde_json::Value = serde_json::from_str(done.stdout.trim()).expect("one document");
    assert_eq!(doc["effective"]["turso_url"], "libsql://handed-by-the-job.example", "{doc}");
    assert!(std::env::var("AZLIN_TURSO_URL").map_or(true, |v| !v.contains("handed-by-the-job")));
}

/// The commands the library answers typed: the page's fetch names its command, the job calls
/// the library's function instead of reading a document.
#[test]
fn status_images_and_silences_are_typed_calls_and_nothing_else_is() {
    let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<String>>();
    assert_eq!(Call::of_args(&a(&["status"])), Some(Call::Status { block: None }));
    assert_eq!(Call::of_args(&a(&["status", "b1"])), Some(Call::Status { block: Some("b1".into()) }));
    assert_eq!(Call::of_args(&a(&["image", "list"])), Some(Call::Images));
    assert_eq!(Call::of_args(&a(&["alerts", "silence", "list"])), Some(Call::Silences));
    assert_eq!(Call::of_args(&a(&["alert", "silence", "list"])), Some(Call::Silences), "azctl's alias");
    for other in [&["status", "b1", "--extra"][..], &["image", "list", "--all"], &["alerts", "list"], &["disks"]] {
        assert_eq!(Call::of_args(&a(other)), None, "{other:?}");
    }
    // the same command line for the E2E's fake and for the markers
    for call in [Call::Status { block: None }, Call::Status { block: Some("b1".into()) }, Call::Images, Call::Silences] {
        assert_eq!(Call::of_args(&call.args()), Some(call.clone()));
    }
}

/// A typed call runs in-process like any job and ends with the library's answer, not a
/// document on stdout: here the error's fields of a control plane nobody answers on.
#[test]
fn a_typed_job_ends_with_the_librarys_answer() {
    let dir = std::env::temp_dir().join(format!("azctl-runner-typed-{}", std::process::id()));
    let at = |p: &str| dir.join(p).display().to_string();
    let vars = vec![
        ("HOME".to_string(), at("home")),
        ("AZLIN_CONFIG_DIR".to_string(), at("config")),
        ("AZLIN_DEV_STATE".to_string(), at("dev")),
        ("AZLIN_KEYCHAIN".to_string(), "file".to_string()),
        ("AZLIN_KEYCHAIN_PASSPHRASE".to_string(), "test".to_string()),
        ("AZLIN_TURSO_URL".to_string(), "http://127.0.0.1:9".to_string()),
        ("AZLIN_TURSO_TOKEN".to_string(), "test".to_string()),
    ];
    let mut events = Vec::new();
    drive(
        &Backend::Library,
        Work::Call { call: Call::Status { block: None }, env: Some("trial".into()) },
        false,
        None,
        vars,
        None,
        &Arc::new(AtomicBool::new(false)),
        |batch| {
            events.extend(batch);
            true
        },
        || false,
    );
    let _ = std::fs::remove_dir_all(&dir);
    let done = done_of(&events);
    assert!(done.stdout.is_empty(), "{done:?}");
    match &done.answer {
        Some(Err(f)) => assert_eq!(f.kind, "unreachable", "{f:?}"),
        other => panic!("not the library's error: {other:?}"),
    }
}

/// The commands a job runs start azctl again as AzCtl itself (`--cli`), never as a binary
/// named azctl.
#[test]
fn azctl_again_is_azctl_itself_with_the_cli_switch() {
    let c = self_command();
    assert_eq!(c.prefix, vec![crate::args::CLI_SWITCH.to_string()]);
    assert_eq!(
        c.program,
        std::env::current_exe().expect("the test binary"),
        "the running program, whatever its name"
    );
}

/// The E2E's fake azctl is the only program a job ever spawns, and only when the E2E names it.
#[test]
fn the_backend_is_the_library_unless_the_e2e_names_its_fake() {
    assert_eq!(Backend::from_var(None), Backend::Library);
    assert_eq!(Backend::from_var(Some("".into())), Backend::Library);
    assert_eq!(
        Backend::from_var(Some("/repo/apps/azctl/e2e/fake_azctl.py".into())),
        Backend::Fake(std::path::PathBuf::from("/repo/apps/azctl/e2e/fake_azctl.py"))
    );
}

/// K10-5 as the window takes its backend ([`Backend::of_this_build`], what `of_this_process`
/// asks with `AZCTL_E2E_FAKE`): this build runs the named fake exactly when it has `dev`.
#[test]
fn k10_5_this_build_takes_the_fake_exactly_with_dev() {
    let fake = Some(std::ffi::OsString::from("/tmp/anything"));
    let want = if cfg!(feature = "dev") {
        Backend::Fake(std::path::PathBuf::from("/tmp/anything"))
    } else {
        Backend::Library
    };
    assert_eq!(Backend::of_this_build(fake), want);
    assert_eq!(Backend::of_this_build(None), Backend::Library);
}

/// K10-5: a build without the `dev` feature (a release AzCtl) never spawns the program
/// `AZCTL_E2E_FAKE` names; only the E2E's build does.
#[test]
fn k10_5_a_release_build_never_runs_the_e2e_fake() {
    let fake = || Some(std::ffi::OsString::from("/tmp/anything"));
    assert_eq!(Backend::for_build(false, fake()), Backend::Library);
    assert_eq!(
        Backend::for_build(true, fake()),
        Backend::Fake(std::path::PathBuf::from("/tmp/anything"))
    );
}

/// The Local page's start, its disk and server adds, an evacuation's plan and run and the moves
/// are typed calls too; what the typed start does not take stays a command line.
#[test]
fn the_local_environments_starts_adds_evacuations_and_moves_are_typed_calls() {
    use azctl::api::{Preset, UpRequest};
    let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<String>>();
    let up = Call::DevUp(UpRequest {
        preset: Some(Preset::Single),
        ..UpRequest::default()
    });
    assert_eq!(up.args(), a(&["dev", "up", "--processes", "--preset", "single"]));
    assert_eq!(
        Call::of_args(&a(&["dev", "up", "--processes", "--nodes", "3", "--layout", "2+1"])),
        Some(Call::DevUp(UpRequest {
            nodes: Some(3),
            layout: Some("2+1".into()),
            ..UpRequest::default()
        }))
    );
    assert_eq!(Call::of_args(&a(&["dev", "up", "--vms", "--fault-proxy"])), None);
    assert_eq!(Call::of_args(&a(&["dev", "up", "--nodes", "x"])), None);
    let evacuate = |dry_run| Call::DevDiskEvacuate {
        node: "n1".into(),
        disk: "azlin-data0".into(),
        dry_run,
    };
    let words = ["dev", "disk", "evacuate", "--node", "n1", "--disk", "azlin-data0"];
    let with = |last: &str| {
        let mut w = a(&words);
        w.push(last.to_string());
        w
    };
    assert_eq!(Call::of_args(&with("--dry-run")), Some(evacuate(true)));
    assert_eq!(Call::of_args(&with("--yes")), Some(evacuate(false)));
    assert_eq!(Call::of_args(&a(&words)), None, "a run without its confirm is no typed call");
    let calls = [
        up,
        Call::DevUp(UpRequest::default()),
        Call::DevUp(UpRequest {
            nodes: Some(6),
            layout: Some("4+2".into()),
            vms: true,
            disks_per_node: Some(2),
            preset: None,
        }),
        Call::DevDiskAdd { node: "n1".into(), size: None },
        Call::DevDiskAdd { node: "n2".into(), size: Some("8GiB".into()) },
        Call::DevNodeAdd,
        evacuate(true),
        evacuate(false),
        Call::Rebalance,
    ];
    for call in calls {
        assert_eq!(Call::of_args(&call.args()), Some(call.clone()), "{call:?}");
    }
    assert_eq!(Call::Rebalance.command(), "dev rebalance");
    assert_eq!(Call::DevUp(UpRequest::default()).command(), "dev up");
    assert_eq!(Call::DevNodeAdd.args(), a(&["dev", "node", "add"]));
}

/// A key store in memory that counts how often its owner is asked to unlock the signing keys.
#[derive(Default)]
struct CountingKeys {
    items: std::sync::Mutex<std::collections::BTreeMap<String, String>>,
    confirms: std::sync::atomic::AtomicUsize,
}

impl azctl::api::KeyStore for CountingKeys {
    fn get(&self, name: &str) -> Option<String> {
        self.items.lock().unwrap().get(name).cloned()
    }
    fn set(&self, name: &str, value: &str) -> Result<(), String> {
        self.items.lock().unwrap().insert(name.to_string(), value.to_string());
        Ok(())
    }
    fn delete(&self, name: &str) -> Result<(), String> {
        self.items.lock().unwrap().remove(name);
        Ok(())
    }
    fn confirm(&self, _reason: &str) -> Result<(), String> {
        self.confirms.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }
}

/// What AzCtl runs when it starts (the configuration, the status light, the first page) and
/// what the read-only pages fetch (Overview, Health, Customers' payments, Finance) never unlock
/// a signing key; one signing operation unlocks once, and a second one right after asks nobody.
#[test]
fn startup_and_the_read_only_pages_never_unlock_and_a_signature_unlocks_once() {
    use crate::pages::{Filters, Page, QUICK};
    let dir = std::env::temp_dir().join(format!("azctl-runner-keys-{}", std::process::id()));
    let at = |p: &str| dir.join(p).display().to_string();
    let vars = [
        ("HOME", at("home")),
        ("AZLIN_CONFIG_DIR", at("config")),
        ("AZLIN_DEV_STATE", at("dev")),
        ("AZLIN_TURSO_URL", "http://127.0.0.1:9".to_string()),
    ];
    let store = Arc::new(CountingKeys::default());
    let keys = Arc::new(azctl::api::Keyring::new(store.clone()));
    keys.set("trial/turso-token", "a token").unwrap();
    keys.set("trial/token-master", "g1:AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=").unwrap();
    keys.set("trial/map-key", "g0:BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=").unwrap();
    keys.set("trial/jwt-seed", "base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=").unwrap();
    keys.lock();
    let run = |args: Vec<String>| {
        let mut io = azctl::Io::new(std::io::sink(), std::io::sink()).with_keyring(keys.clone());
        for (k, v) in &vars {
            io = io.with_var(*k, v);
        }
        azctl::run(args, io)
    };
    let job = |words: &[String]| {
        let mut args: Vec<String> = ["--json", "--env", "trial"].iter().map(|s| s.to_string()).collect();
        args.extend(words.iter().cloned());
        args
    };
    let mut reads: Vec<Vec<String>> = vec![
        vec!["config".into(), "show".into()],
        QUICK.iter().map(|s| s.to_string()).collect(),
    ];
    let mut pages = vec![(Page::default(), Filters::default()), (Page::Overview, Filters::default())];
    pages.push((Page::Health, Filters::default()));
    pages.push((Page::Customers, Filters { customers_tab: 3, ..Filters::default() }));
    for tab in 0..=6 {
        pages.push((Page::Finance, Filters { finance_tab: tab, ..Filters::default() }));
    }
    for (page, filters) in &pages {
        // the inputs' check asks kernel.org and the CVE feeds, and reads no secret
        reads.extend(page.fetches(filters).into_iter().map(|f| f.args).filter(|a| a.first().map(String::as_str) != Some("build")));
    }
    for words in &reads {
        run(job(words));
        assert_eq!(store.confirms.load(std::sync::atomic::Ordering::SeqCst), 0, "{words:?} unlocked a signing key");
    }
    let sign: Vec<String> = ["--env", "trial", "jwt"].iter().map(|s| s.to_string()).collect();
    assert_eq!(run(sign.clone()), 0, "the signature");
    assert_eq!(store.confirms.load(std::sync::atomic::Ordering::SeqCst), 1, "one signature, one unlock");
    assert_eq!(run(sign), 0);
    assert_eq!(store.confirms.load(std::sync::atomic::Ordering::SeqCst), 1, "a burst asks once");
    let _ = std::fs::remove_dir_all(&dir);
}

/// K10-1: AzCtl as shipped (`cargo build -r -p AzCtl`, no feature named) is no dev build.
/// `default = ["dev"]` made it one: the shipped window trusted the local dev release key and the
/// run key as release keys for image checks, approval chains and downgrade permissions.
#[test]
fn k10_1_the_shipped_build_names_no_dev_feature() {
    let manifest = include_str!("../../Cargo.toml");
    let features = &manifest[manifest.find("[features]").expect("a [features] table")..];
    let default = features
        .lines()
        .find(|l| l.trim_start().starts_with("default"))
        .expect("a default line");
    assert!(
        !default.contains("dev"),
        "AzCtl's default features name dev: {default}"
    );
}

/// K10-1, from the library AzCtl links: the azctl in AzCtl is a dev build exactly when AzCtl is
/// built with `dev` (its only way to name azctl/dev), so the shipped build (no feature, as
/// azctl-standalone.yml builds and tests it) neither makes nor trusts the local dev release key and
/// the run key (`dev_build` is the cfg(feature = "dev") azctl's `trusted_pubkeys` follows). It
/// holds and means something in both builds: no ignore.
#[test]
fn k10_1_the_linked_azctl_is_a_dev_build_exactly_when_azctl_is_built_with_dev() {
    let dir = std::env::temp_dir().join(format!("azctl-k10-1-{}", std::process::id()));
    let keys = std::sync::Arc::new(azctl::api::Keyring::new(std::sync::Arc::new(CountingKeys::default())));
    let io = azctl::Io::new(std::io::sink(), std::io::sink())
        .with_keyring(keys)
        .with_var("HOME", dir.join("home"))
        .with_var("AZLIN_CONFIG_DIR", dir.join("config"))
        .with_var("AZLIN_DEV_STATE", dir.join("dev"))
        .with_var("AZLIN_TURSO_URL", "http://127.0.0.1:9");
    let doc = azctl::api::release_keys(io, Some("trial")).expect("the release keys document");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(doc.dev_build, cfg!(feature = "dev"), "{doc:?}");
}
