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
        args.iter().map(|s| s.to_string()).collect(),
        stream,
        None,
        Vec::new(),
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
        Some(JobEvent::Done(d)) => d,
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
        vec!["--json".to_string(), "config".to_string(), "show".to_string()],
        false,
        None,
        Vec::new(),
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
        ["--json", "--env", "trial", "config", "show"].iter().map(|s| s.to_string()).collect(),
        false,
        None,
        vars,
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
