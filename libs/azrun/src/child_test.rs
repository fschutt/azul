use super::*;
use crate::{limits::Limits, testkit::Scratch};

fn sh(script: &str) -> Line {
    Line { argv: vec!["/bin/sh".to_string(), "-c".to_string(), script.to_string()], env: vec![("PATH".to_string(), "/usr/bin:/bin".to_string()), ("MY_SECRET".to_string(), "hunter2-hunter2".to_string())], cwd: None }
}

fn logs() -> Arc<Logs> {
    Logs::open(None, &Limits::default())
}

#[test]
fn the_output_goes_to_the_log_with_the_secret_replaced_and_the_exit_code_is_read() {
    let logs = logs();
    let mut child = spawn(&sh("echo hello; echo \"key is $MY_SECRET\" >&2; exit 7"), &logs, &["hunter2-hunter2".to_string()], 4096).unwrap();
    let status = child.wait_for(Duration::from_secs(10), Duration::from_secs(1)).unwrap();
    assert_eq!(status.code(), Some(7));
    let text = logs.tail(10).join("\n");
    assert!(text.contains("app hello"), "{text}");
    assert!(text.contains("app-err key is ***") && !text.contains("hunter2"), "{text}");
    assert_eq!(describe(Some(status)), "exit code 7");
}

#[test]
fn the_environment_is_exactly_what_the_line_says() {
    let logs = logs();
    let mut line = sh("echo \"home=$HOME leak=$CARGO_MANIFEST_DIR$USER$LOGNAME x=$MY_SECRET\"");
    line.env.push(("HOME".to_string(), "/run-dir".to_string()));
    let mut child = spawn(&line, &logs, &[], 4096).unwrap();
    child.wait_for(Duration::from_secs(10), Duration::from_secs(1)).unwrap();
    let text = logs.tail(3).join("\n");
    assert!(text.contains("home=/run-dir leak= x=hunter2-hunter2"), "no variable of the parent's environment comes along: {text}");
}

#[test]
fn a_process_over_its_limit_is_ended_with_term_and_then_kill() {
    let logs = logs();
    let mut child = spawn(&sh("sleep 60"), &logs, &[], 4096).unwrap();
    let pid = child.pid();
    assert!(sys::alive(pid));
    let started = Instant::now();
    let result = child.wait_for(Duration::from_millis(200), Duration::from_secs(2));
    assert!(result.is_err(), "the limit ended it");
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(!sys::alive(pid) || child.try_wait().ok().flatten().is_some());
}

#[test]
fn a_process_that_ignores_term_is_killed_after_the_grace() {
    let logs = logs();
    let mut child = spawn(&sh("trap '' TERM; while true; do sleep 1; done"), &logs, &[], 4096).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let started = Instant::now();
    let status = child.end(Duration::from_millis(300));
    assert!(started.elapsed() < Duration::from_secs(5));
    let text = describe(status);
    assert!(text.contains("signal 9") || text.contains("exit code"), "{text}");
}

#[test]
fn what_the_process_started_ends_with_it() {
    let scratch = Scratch::new("child");
    let marker = scratch.path().join("grandchild.pid");
    let logs = logs();
    let script = format!("sleep 60 & echo $! > {}; wait", marker.display());
    let mut child = spawn(&sh(&script), &logs, &[], 4096).unwrap();
    for _ in 0..100 {
        if marker.exists() && std::fs::read_to_string(&marker).map_or(false, |text| !text.trim().is_empty()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let grandchild: u32 = std::fs::read_to_string(&marker).unwrap().trim().parse().unwrap();
    assert!(sys::alive(grandchild));
    child.end(Duration::from_secs(1));
    let mut gone = false;
    for _ in 0..100 {
        if !sys::alive(grandchild) {
            gone = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(gone, "the group was ended, with the process it started");
}

#[test]
fn a_program_that_does_not_exist_is_an_error_not_a_panic() {
    let line = Line { argv: vec!["/nonexistent/program".to_string()], env: vec![], cwd: None };
    assert!(spawn(&line, &logs(), &[], 4096).is_err());
    assert!(spawn(&Line { argv: vec![], env: vec![], cwd: None }, &logs(), &[], 4096).is_err());
}

#[test]
fn the_memory_of_a_running_process_is_read_on_linux() {
    let pid = std::process::id();
    let found = rss_kib(pid);
    if cfg!(target_os = "linux") {
        assert!(found.unwrap() > 100, "{found:?}");
    } else {
        assert!(found.is_none());
    }
}
