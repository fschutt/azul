use std::net::{Ipv4Addr, TcpStream};

use super::*;
use crate::{
    sys,
    testkit::{plan, rig, start, test_limits},
};

fn get(port: u16, path: &str) -> (u16, String) {
    use std::io::Read;
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    write!(stream, "GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").unwrap();
    let mut text = String::new();
    let _ = stream.read_to_string(&mut text);
    let status = text.split_whitespace().nth(1).and_then(|code| code.parse().ok()).unwrap_or(0);
    (status, text.split_once("\r\n\r\n").map_or(String::new(), |(_, body)| body.to_string()))
}

fn wait_until(what: &str, mut condition: impl FnMut() -> bool) {
    for _ in 0..400 {
        if condition() {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}");
}

#[test]
fn an_app_starts_becomes_ready_and_gets_its_environment_without_the_parents() {
    let rig = rig(test_limits());
    let instance = start(&rig, plan(&rig, 1, "memory_mb = 64", ""));
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    let port = instance.port().unwrap();
    assert!(rig.ctx.limits.port_first <= port && port <= rig.ctx.limits.port_last);
    assert_eq!(get(port, "/ok"), (200, "ok".to_string()));
    assert_eq!(get(port, "/env?name=AZRUN_TEST_SECRET").1, "test-secret-value");
    assert_eq!(get(port, "/env?name=HOST_SEEN").1, "blog.test");
    assert_eq!(get(port, "/env?name=USER").1, "");
    let view = instance.view();
    assert_eq!((view["state"].as_str(), view["version"].as_u64()), (Some("ready"), Some(1)));
    instance.stop();
    assert!(instance.wait_ended(Duration::from_secs(10)));
    assert_eq!(instance.state(), State::Stopped);
    assert_eq!(rig.ctx.ports.leased(), 0, "the port is free again");
}

#[test]
fn a_request_is_admitted_while_ready_only_and_a_refusal_says_when_to_come_back() {
    let rig = rig(test_limits());
    let instance = start(&rig, plan(&rig, 1, "memory_mb = 64", "AZRUN_FAKE_APP_START_DELAY_MS = \"1500\""));
    let refusal = instance.enter().err().unwrap();
    assert_eq!((refusal.status, refusal.retry_after), (503, Some(5)), "{refusal:?}");
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    let held = instance.enter().unwrap();
    assert_eq!(instance.in_flight(), 1);
    drop(held);
    assert_eq!(instance.in_flight(), 0);
    instance.stop();
    assert!(instance.wait_ended(Duration::from_secs(10)));
    assert_eq!(instance.enter().err().unwrap().status, 503);
}

#[test]
fn an_app_that_dies_is_started_again_with_a_new_process() {
    let rig = rig(test_limits());
    let instance = start(&rig, plan(&rig, 1, "memory_mb = 64", ""));
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    let first_pid = instance.view()["pid"].as_u64().unwrap();
    let port = instance.port().unwrap();
    let _ = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).and_then(|mut stream| write!(stream, "GET /die HTTP/1.1\r\nHost: x\r\n\r\n"));
    wait_until("the restart", || instance.view()["restarts"].as_u64().unwrap_or(0) >= 1 && instance.state() == State::Ready);
    let view = instance.view();
    assert_ne!(view["pid"].as_u64().unwrap(), first_pid);
    assert!(view["last_end"].as_str().unwrap().contains("exit code 3"), "{view}");
    assert!(rig.site.logs.tail(50).iter().any(|line| line.contains("ended: the process ended on its own (exit code 3)")), "{:?}", rig.site.logs.tail(50));
    instance.stop();
    assert!(instance.wait_ended(Duration::from_secs(10)));
}

#[test]
fn an_app_that_never_gets_healthy_is_set_to_failed_after_its_tries_and_says_why() {
    let rig = rig(test_limits());
    let flags = rig.scratch.path().join("flags");
    std::fs::create_dir_all(&flags).unwrap();
    std::fs::write(flags.join("unhealthy"), b"").unwrap();
    let env = format!("AZRUN_FAKE_APP_FLAGS = \"{}\"", flags.display());
    let instance = start(&rig, plan(&rig, 1, "memory_mb = 64, start_seconds = 1", &env));
    let error = instance.wait_ready(Duration::from_secs(60)).unwrap_err();
    assert!(error.contains("ended 3 times") && error.contains("did not answer"), "{error}");
    assert!(matches!(instance.state(), State::Failed(_)));
    let refusal = instance.enter().err().unwrap();
    assert_eq!((refusal.status, refusal.retry_after), (503, Some(30)));
    assert!(refusal.text.contains("failed to start") && !refusal.text.contains("ended 3 times"), "a visitor does not hear why: {refusal:?}");
    assert_eq!(rig.ctx.ports.leased(), 0);
}

#[test]
fn a_health_check_that_fails_in_a_row_restarts_the_app() {
    let rig = rig(test_limits());
    let flags = rig.scratch.path().join("flags");
    std::fs::create_dir_all(&flags).unwrap();
    let env = format!("AZRUN_FAKE_APP_FLAGS = \"{}\"", flags.display());
    let mut plan = plan(&rig, 1, "memory_mb = 64", &env);
    plan.health.interval_seconds = 1;
    plan.health.fail_after = 2;
    let instance = start(&rig, plan);
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    let first_pid = instance.view()["pid"].as_u64().unwrap();
    std::fs::write(flags.join("unhealthy"), b"").unwrap();
    wait_until("the restart after two failed checks", || instance.view()["restarts"].as_u64().unwrap_or(0) >= 1);
    std::fs::remove_file(flags.join("unhealthy")).unwrap();
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    assert_ne!(instance.view()["pid"].as_u64().unwrap(), first_pid);
    assert!(instance.view()["last_end"].as_str().unwrap().contains("health check failed 2 times"), "{}", instance.view());
    instance.stop();
    assert!(instance.wait_ended(Duration::from_secs(10)));
}

/// A full cache of compiled files gets the next size, each with one new start, and at the largest size the app runs on.
#[test]
fn an_app_whose_cache_is_full_starts_anew_with_a_larger_one_until_it_has_the_largest() {
    let rig = rig(test_limits());
    let flags = rig.scratch.path().join("flags");
    std::fs::create_dir_all(&flags).unwrap();
    std::fs::write(flags.join("full"), b"").unwrap();
    let mut plan = plan(&rig, 1, "memory_mb = 1024", &format!("AZRUN_FAKE_APP_FLAGS = \"{}\"", flags.display()));
    plan.health.interval_seconds = 1;
    let instance = start(&rig, plan);
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    wait_until("the start with the larger cache", || instance.view()["restarts"].as_u64() == Some(1) && instance.state() == State::Ready);
    assert!(instance.view()["last_end"].as_str().unwrap().contains("it gets 256 MiB"), "{}", instance.view());
    thread::sleep(Duration::from_secs(3));
    assert_eq!(instance.view()["restarts"].as_u64(), Some(1), "256 MiB is the most for this app: {}", instance.view());
    instance.stop();
    assert!(instance.wait_ended(Duration::from_secs(10)));
}

#[test]
fn a_restart_that_is_asked_for_ends_the_process_and_starts_a_new_one() {
    let rig = rig(test_limits());
    let instance = start(&rig, plan(&rig, 1, "memory_mb = 64", ""));
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    let first_pid = instance.view()["pid"].as_u64().unwrap();
    instance.restart(Wish::Broken("a request ran over its time".to_string()));
    assert!(instance.port().is_none() && instance.state() == State::Starting, "the old process gets no request any more: {}", instance.view());
    wait_until("the restart", || instance.view()["restarts"].as_u64().unwrap_or(0) >= 1 && instance.state() == State::Ready);
    let view = instance.view();
    assert_ne!(view["pid"].as_u64().unwrap(), first_pid);
    assert_eq!(view["last_end"].as_str(), Some("a request ran over its time"));
    instance.stop();
    assert!(instance.wait_ended(Duration::from_secs(10)));
}

#[test]
fn a_person_may_order_a_restart_more_often_than_an_app_may_fail() {
    let limits = test_limits();
    let (often, wait) = (limits.failed_starts as u64 + 1, Duration::from_secs(limits.restart_wait(1)));
    let rig = rig(limits);
    let instance = start(&rig, plan(&rig, 1, "memory_mb = 64", ""));
    for turn in 1..=often {
        instance.wait_ready(Duration::from_secs(30)).unwrap();
        instance.restart(Wish::Ordered);
        wait_until("the restart", || instance.view()["restarts"].as_u64() == Some(turn));
    }
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    assert_eq!((instance.state(), instance.view()["last_end"].as_str()), (State::Ready, Some("a restart was ordered")), "after {often} restarts, with pauses of {wait:?} for one that failed");
    instance.stop();
    assert!(instance.wait_ended(Duration::from_secs(10)));
}

#[test]
fn a_draining_instance_admits_nothing_new_and_stops_when_the_requests_in_flight_are_done() {
    let rig = rig(test_limits());
    let instance = start(&rig, plan(&rig, 1, "memory_mb = 64", ""));
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    let pid = instance.view()["pid"].as_u64().unwrap() as u32;
    let held = instance.enter().unwrap();
    instance.drain(30);
    assert_eq!(instance.state(), State::Draining);
    assert_eq!(instance.enter().err().unwrap().status, 503);
    assert!(!instance.wait_ended(Duration::from_millis(300)), "the request in flight holds the instance");
    drop(held);
    assert!(instance.wait_ended(Duration::from_secs(10)));
    assert_eq!(instance.state(), State::Stopped);
    wait_until("the process to be gone", || !sys::alive(pid) || std::fs::metadata(format!("/proc/{pid}")).is_err());
}

#[test]
fn a_draining_instance_is_ended_when_the_drain_time_runs_out() {
    let rig = rig(test_limits());
    let instance = start(&rig, plan(&rig, 1, "memory_mb = 64", ""));
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    let _held = instance.enter().unwrap();
    let started = Instant::now();
    instance.drain(1);
    assert!(instance.wait_ended(Duration::from_secs(15)));
    assert!(started.elapsed() >= Duration::from_secs(1));
}

#[test]
fn an_app_that_ran_well_and_filled_its_memory_starts_anew_between_two_requests() {
    if !cfg!(target_os = "linux") {
        return;
    }
    let rig = rig(Limits { ran_well_seconds: 0, ..test_limits() });
    let mut plan = plan(&rig, 1, "memory_mb = 64", "");
    plan.run.limits.memory_mb = 1;
    let instance = start(&rig, plan);
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    // A request is on: it keeps its process, however long it is over the limit.
    let place = instance.gate().acquire(1, 10, Duration::from_secs(20)).unwrap();
    let old = instance.port().unwrap();
    thread::sleep(Duration::from_secs(5));
    assert_eq!(instance.port(), Some(old), "{}", instance.view());
    let restarts = instance.view()["restarts"].as_u64().unwrap();
    drop(place);
    wait_until("the new start", || instance.view()["restarts"].as_u64().unwrap() > restarts);
    // The next one waits at the gate and finds the new process ready.
    let _place = instance.gate().acquire(1, 10, Duration::from_secs(20)).unwrap();
    assert!(instance.port().is_some_and(|new| new != old), "{}", instance.view());
    assert_eq!(instance.state(), State::Ready);
    instance.stop();
}

#[test]
fn an_app_over_its_memory_limit_for_the_grace_is_restarted() {
    if !cfg!(target_os = "linux") {
        return;
    }
    let rig = rig(test_limits());
    let mut plan = plan(&rig, 1, "memory_mb = 64", "");
    // The test program itself holds more than a mebibyte.
    plan.run.limits.memory_mb = 1;
    let instance = start(&rig, plan);
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    wait_until("the memory restart", || instance.view()["restarts"].as_u64().unwrap_or(0) >= 1);
    assert!(instance.view()["last_end"].as_str().unwrap().contains("MiB for 1 seconds and its limit is 1 MiB"), "{}", instance.view());
    instance.stop();
    assert!(instance.wait_ended(Duration::from_secs(10)));
}

#[test]
fn the_probe_returns_the_status_and_an_error_for_a_port_nobody_listens_on() {
    let rig = rig(test_limits());
    let instance = start(&rig, plan(&rig, 1, "memory_mb = 64", ""));
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    let port = instance.port().unwrap();
    assert_eq!(probe(&rig.ctx.callers, port, "x", "/ok", Duration::from_secs(5)).map(|said| said.status), Ok(200));
    assert_eq!(probe(&rig.ctx.callers, port, "x", "/unknown", Duration::from_secs(5)).map(|said| said.status), Ok(404));
    instance.stop();
    assert!(instance.wait_ended(Duration::from_secs(10)));
    assert!(probe(&rig.ctx.callers, port, "x", "/ok", Duration::from_millis(300)).is_err());
}

/// A page of ten seconds was asked for again every five, and the app never came up.
#[test]
fn an_app_with_a_slow_health_page_comes_up_and_stays_up() {
    let rig = rig(test_limits());
    let instance = start(&rig, plan(&rig, 1, "memory_mb = 64", "AZRUN_FAKE_APP_HEALTH_MS = \"6000\""));
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    assert_eq!((instance.view()["restarts"].as_u64(), instance.state()), (Some(0), State::Ready));
    instance.stop();
    assert!(instance.wait_ended(Duration::from_secs(20)));
    let (second, minute) = (Duration::from_secs(1), Duration::from_secs(60));
    assert_eq!(patience_after(second, minute), PROBE, "a quick app is found out as soon as before");
    assert_eq!(patience_after(second * 9, minute), second * 18);
    assert_eq!(patience_after(second * 50, minute), minute);
    assert_eq!(patience_after(second * 4, second * 5), PROBE);
}

#[test]
fn an_app_that_is_waited_for_can_be_stopped() {
    let rig = rig(test_limits());
    let instance = start(&rig, plan(&rig, 1, "memory_mb = 64", "AZRUN_FAKE_APP_HEALTH_MS = \"60000\""));
    thread::sleep(Duration::from_millis(1500));
    let began = Instant::now();
    instance.stop();
    assert!(instance.wait_ended(Duration::from_secs(20)));
    assert!(began.elapsed() < Duration::from_secs(20) && instance.state() == State::Stopped);
}

#[test]
fn the_job_line_has_no_port_and_the_same_environment() {
    let rig = rig(test_limits());
    let instance = start(&rig, plan(&rig, 1, "memory_mb = 64", ""));
    let line = instance.job_line(&["x".to_string()]).unwrap();
    assert!(line.env.iter().all(|(name, _)| name != "AZRUN_FAKE_APP_PORT"));
    assert!(line.env.iter().any(|(name, value)| name == "AZRUN_TEST_SECRET" && value == "test-secret-value"));
    instance.stop();
    assert!(instance.wait_ended(Duration::from_secs(10)));
}

/// Starts the app under a supervisor that has a fault in its first `faults` starts, one second after the app began.
fn start_with_faults(rig: &crate::testkit::Rig, faults: usize) -> Arc<Instance> {
    let plan = plan(rig, 1, "memory_mb = 64", "");
    let mounts = mounts::prepare(&rig.ctx.home, &plan, false, 1000).unwrap();
    let starts = std::sync::atomic::AtomicUsize::new(0);
    Instance::start_with(plan, &rig.ctx, &rig.site, mounts, false, move |instance| {
        assert!(starts.fetch_add(1, Ordering::SeqCst) >= faults, "a fault for the test");
        instance.supervise();
    })
    .unwrap()
}

#[test]
fn a_fault_in_the_supervisor_of_an_app_costs_a_new_start_and_not_the_runner() {
    let rig = rig(test_limits());
    let instance = start_with_faults(&rig, 1);
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    assert_eq!(get(instance.port().unwrap(), "/ok").0, 200);
    assert_eq!(instance.view()["restarts"].as_u64(), Some(1));
    instance.stop();
    assert!(instance.wait_ended(Duration::from_secs(10)));
}

#[test]
fn an_app_whose_supervisor_has_a_fault_each_time_fails_and_says_where() {
    let rig = rig(test_limits());
    let instance = start_with_faults(&rig, usize::MAX);
    assert!(instance.wait_ended(Duration::from_secs(30)));
    let State::Failed(why) = instance.state() else { panic!("{:?}", instance.state()) };
    assert!(why.contains("a fault at instance_test.rs:"), "{why}");
    assert_eq!(rig.ctx.ports.leased(), 0);
}
