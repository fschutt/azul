use super::*;
use crate::{limits::Limits, testkit::Scratch};

fn sh(script: &str) -> Line {
    Line { user: crate::users::SiteUser::Runner, argv: vec!["/bin/sh".to_string(), "-c".to_string(), script.to_string()], env: vec![("PATH".to_string(), "/usr/bin:/bin".to_string()), ("MY_SECRET".to_string(), "hunter2-hunter2".to_string())], cwd: None, panic_tag: None, walls: None }
}

fn logs() -> Arc<Logs> {
    Logs::open(None, &Limits::default())
}

#[test]
fn the_output_goes_to_the_log_with_the_secret_replaced_and_the_exit_code_is_read() {
    let logs = logs();
    let mut child = spawn(&sh("echo hello; echo \"key is $MY_SECRET\" >&2; exit 7"), &logs, &["hunter2-hunter2".to_string()], 4096, Place::NoCaps, &Caps::default()).unwrap();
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
    let mut child = spawn(&line, &logs, &[], 4096, Place::NoCaps, &Caps::default()).unwrap();
    child.wait_for(Duration::from_secs(10), Duration::from_secs(1)).unwrap();
    let text = logs.tail(3).join("\n");
    assert!(text.contains("home=/run-dir leak= x=hunter2-hunter2"), "no variable of the parent's environment comes along: {text}");
}

#[test]
fn a_process_over_its_limit_is_ended_with_term_and_then_kill() {
    let logs = logs();
    let mut child = spawn(&sh("sleep 60"), &logs, &[], 4096, Place::NoCaps, &Caps::default()).unwrap();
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
    let mut child = spawn(&sh("trap '' TERM; while true; do sleep 1; done"), &logs, &[], 4096, Place::NoCaps, &Caps::default()).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let started = Instant::now();
    let status = child.end(Duration::from_millis(300));
    assert!(started.elapsed() < Duration::from_secs(5));
    let text = describe(status);
    assert!(text.contains("signal 9 SIGKILL") || text.contains("exit code"), "{text}");
}

#[test]
fn what_the_process_started_ends_with_it() {
    let scratch = Scratch::new("child");
    let marker = scratch.path().join("grandchild.pid");
    let logs = logs();
    let script = format!("sleep 60 & echo $! > {}; wait", marker.display());
    let mut child = spawn(&sh(&script), &logs, &[], 4096, Place::NoCaps, &Caps::default()).unwrap();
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

/// A line that stands for the engine: the tag in its environment, as `engine::line` puts it there.
fn engine_sh(script: &str, tag: &str) -> Line {
    let mut line = sh(script);
    line.env.push((crate::host_panic::TAG_ENV.to_string(), tag.to_string()));
    line.panic_tag = Some(tag.to_string());
    line
}

#[test]
fn the_host_panic_of_the_engine_is_seen_in_its_error_output_and_the_guest_panic_is_not() {
    let tag = "0123456789abcdef0123456789abcdef";
    let script = "echo \"thread 'main' panicked at src/lib.rs:3:5:\" >&2; \
                  echo \"wasmer host panic [$WASMER_HOST_PANIC_TAG]: panicked at lib/wasix/src/a.rs:1:2: boom\" >&2; exit 0";
    let mut child = spawn(&engine_sh(script, tag), &logs(), &[], 4096, Place::NoCaps, &Caps::default()).unwrap();
    let status = child.wait_for(Duration::from_secs(10), Duration::from_secs(1)).unwrap();
    assert_eq!(status.code(), Some(0));
    assert_eq!(child.host_panic().as_deref(), Some("the engine panicked (host): panicked at lib/wasix/src/a.rs:1:2: boom"));
    // another tag, a panic message of the guest, and a line that is not the engine's
    let other = "echo \"thread 'main' panicked at src/lib.rs:3:5:\" >&2; \
                 echo 'wasmer host panic [fedcba9876543210fedcba9876543210]: panicked at x:1:1: y' >&2; \
                 echo \"says wasmer host panic [$WASMER_HOST_PANIC_TAG]: panicked at x:1:1: y\" >&2";
    let mut child = spawn(&engine_sh(other, tag), &logs(), &[], 4096, Place::NoCaps, &Caps::default()).unwrap();
    child.wait_for(Duration::from_secs(10), Duration::from_secs(1)).unwrap();
    assert_eq!(child.host_panic(), None);
    // a process that is not the engine is not looked at
    let mut child = spawn(&sh(&format!("echo 'wasmer host panic [{tag}]: panicked at x:1:1: y' >&2")), &logs(), &[], 4096, Place::NoCaps, &Caps::default()).unwrap();
    child.wait_for(Duration::from_secs(10), Duration::from_secs(1)).unwrap();
    assert_eq!(child.host_panic(), None);
}

#[test]
fn a_program_that_does_not_exist_is_an_error_not_a_panic() {
    let line = Line { user: crate::users::SiteUser::Runner, argv: vec!["/nonexistent/program".to_string()], env: vec![], cwd: None, panic_tag: None, walls: None };
    assert!(spawn(&line, &logs(), &[], 4096, Place::NoCaps, &Caps::default()).is_err());
    assert!(spawn(&Line { user: crate::users::SiteUser::Runner, argv: vec![], env: vec![], cwd: None, panic_tag: None, walls: None }, &logs(), &[], 4096, Place::NoCaps, &Caps::default()).is_err());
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
