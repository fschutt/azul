use std::{collections::HashMap, path::Path, time::Instant};

use azlin_agent_kit::{
    caller::LONGEST_SESSION,
    sessions::{HINT_AGAIN_MS, MOST_SESSIONS},
};

use super::*;
use crate::scratch::{Held, Scratch};
use crate::clock::now_ms;
use crate::job::{Spec, State};

/// Who calls, with the variable of azci that decides: the rules are in the kit and have their tests there; these prove that azci's own names
/// are the ones the kit is asked with.
fn detect(var: &dyn Fn(&str) -> Option<String>) -> Caller {
    azlin_agent_kit::detect(OVERRIDE_VAR, var)
}

/// The folder of a session, as the guard makes it.
fn session_dir(store: &Store, session: Option<&str>) -> Option<std::path::PathBuf> {
    sessions(store).dir_of(session)
}

/// A store of its own under the target folder.
fn store(name: &str) -> Held<Store> {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/azci-tests").join(format!("agent-{name}-{}-{}", std::process::id(), now_ms())));
    Held::new(Store { root: root.to_path_buf() }, root)
}

fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    move |name| map.get(name).cloned()
}

fn agent(session: &str) -> Caller {
    Caller::Agent { session: Some(session.to_string()) }
}

/// A job with `command` in `status`. An ended job was `ms` long and started at `started`.
fn job(store: &Store, command: &str, status: Status, started: u64, ms: u64) -> Job {
    let job = store.create(&Spec { command: command.to_string(), ..Spec::default() }).unwrap();
    let mut state = State::new(status);
    state.started_ms = started;
    if status.is_final() {
        state.ended_ms = started + ms;
    }
    job.write_state(&state).unwrap();
    job
}

// ---------------------------------------------------------------------------------------------------------------
// who calls

#[test]
fn a_shell_with_no_marker_is_a_person() {
    assert_eq!(detect(&env(&[])), Caller::Person);
    assert_eq!(detect(&env(&[("HOME", "/home/a"), ("TERM", "xterm")])), Caller::Person);
    // a variable that only looks like one is none
    assert_eq!(detect(&env(&[("CLAUDE", "1"), ("CLAUDECODE_X", "1")])), Caller::Person);
}

#[test]
fn each_of_the_three_markers_alone_makes_an_agent() {
    for name in ["CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT"] {
        assert_eq!(detect(&env(&[(name, "1")])), Caller::Agent { session: None }, "{name}");
    }
    assert_eq!(detect(&env(&[("CLAUDE_CODE_SESSION_ID", "s-1")])), agent("s-1"));
    // the session id comes with the others
    let all = env(&[("CLAUDECODE", "1"), ("CLAUDE_CODE_ENTRYPOINT", "cli"), ("CLAUDE_CODE_SESSION_ID", "abc")]);
    assert_eq!(detect(&all), agent("abc"));
    assert_eq!(detect(&all).session(), Some("abc"));
    assert_eq!(Caller::Person.session(), None);
}

#[test]
fn a_session_id_that_is_empty_is_none_and_a_long_one_is_cut() {
    assert_eq!(detect(&env(&[("CLAUDECODE", "1"), ("CLAUDE_CODE_SESSION_ID", "  ")])), Caller::Agent { session: None });
    let long = "x".repeat(1000);
    let caller = detect(&env(&[("CLAUDE_CODE_SESSION_ID", &long)]));
    assert_eq!(caller.session().map(str::len), Some(LONGEST_SESSION));
}

#[test]
fn azci_agent_decides_when_it_is_set() {
    assert_eq!(detect(&env(&[("CLAUDECODE", "1"), ("AZCI_AGENT", "off")])), Caller::Person);
    assert_eq!(detect(&env(&[("CLAUDE_CODE_SESSION_ID", "s"), ("AZCI_AGENT", "0")])), Caller::Person);
    assert_eq!(detect(&env(&[("AZCI_AGENT", "on")])), Caller::Agent { session: None });
    // anything else is no decision
    assert_eq!(detect(&env(&[("AZCI_AGENT", "maybe")])), Caller::Person);
    assert_eq!(detect(&env(&[("AZCI_AGENT", "maybe"), ("CLAUDECODE", "1")])), Caller::Agent { session: None });
}

// ---------------------------------------------------------------------------------------------------------------
// the hint

#[test]
fn the_hint_comes_once_for_a_session_and_not_for_a_person() {
    let store = store("hint");
    let now = 1_000_000;
    assert_eq!(hint_once(&store, &Caller::Person, now), None);
    assert_eq!(hint_once(&store, &agent("one"), now), Some(HINT));
    assert_eq!(hint_once(&store, &agent("one"), now + 1000), None);
    assert_eq!(hint_once(&store, &agent("one"), now + 10 * HINT_AGAIN_MS), None);
    // another session has not had it
    assert_eq!(hint_once(&store, &agent("two"), now + 1000), Some(HINT));
    // the marker is a file of the store, named by a digest, not by the id
    let names: Vec<String> = fs::read_dir(store.root.join("agent")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names.len(), 2);
    assert!(names.iter().all(|n| n.len() == 24 && !n.contains("one") && !n.contains("two")), "{names:?}");
}

#[test]
fn a_caller_with_no_session_id_is_hinted_again_after_an_hour() {
    let store = store("hint-unknown");
    let caller = Caller::Agent { session: None };
    assert_eq!(hint_once(&store, &caller, 5_000), Some(HINT));
    assert_eq!(hint_once(&store, &caller, 6_000), None);
    assert_eq!(hint_once(&store, &caller, 5_000 + HINT_AGAIN_MS - 1), None);
    assert_eq!(hint_once(&store, &caller, 5_000 + HINT_AGAIN_MS), Some(HINT));
}

#[test]
fn a_session_id_can_not_name_another_folder() {
    let store = store("hint-escape");
    assert_eq!(hint_once(&store, &agent("../../../x"), 1), Some(HINT));
    assert_eq!(hint_once(&store, &agent("a/b\\c"), 1), Some(HINT));
    let names: Vec<_> = fs::read_dir(store.root.join("agent")).unwrap().flatten().collect();
    assert_eq!(names.len(), 2);
    assert!(!store.root.join("x").exists());
}

#[test]
fn the_oldest_session_folders_go_when_there_are_too_many() {
    let store = store("prune");
    for n in 0..MOST_SESSIONS + 5 {
        assert_eq!(hint_once(&store, &agent(&format!("session {n}")), 1), Some(HINT));
    }
    let left = fs::read_dir(store.root.join("agent")).unwrap().count();
    assert!(left <= MOST_SESSIONS, "{left}");
    assert!(left > MOST_SESSIONS - 10, "{left}");
}

// ---------------------------------------------------------------------------------------------------------------
// the guard

#[test]
fn the_third_look_at_a_running_job_is_answered_by_the_guard() {
    let store = store("guard");
    let now = 4_000_000;
    let j = job(&store, "sleep 600", Status::Running, now - 5_000, 0);
    let me = agent("s1");
    assert_eq!(poll_guard(&store, &me, &j, now, Advice::Cli), None);
    assert_eq!(poll_guard(&store, &me, &j, now + 1_000, Advice::Cli), None);
    let third = poll_guard(&store, &me, &j, now + 2_000, Advice::Cli).expect("the third look is answered");
    let n = j.code;
    assert!(third.starts_with(&format!("job {n}: running, ")), "{third}");
    assert!(third.contains("no estimate (no earlier passed run of this command)."), "{third}");
    assert!(third.contains(&format!("run `azci wait {n}` as a background command, it prints once, when the job ends.")), "{third}");
    assert!(third.lines().count() <= 3);
    // the same few lines every time, whatever time it is
    assert_eq!(poll_guard(&store, &me, &j, now + 3_000, Advice::Cli), Some(third.clone()));
    assert_eq!(poll_guard(&store, &me, &j, now + 30_000, Advice::Cli), Some(third));
}

#[test]
fn the_guard_knows_the_step_and_the_end_the_estimate_gives() {
    let store = store("guard-eta");
    // an earlier run of the same command that took 20 minutes
    job(&store, "make all", Status::Passed, 1_000, 1_200_000);
    let started = 3_600_000; // 01:00 UTC
    let j = job(&store, "make all", Status::Running, started, 0);
    follow::write_total(&j, 9).unwrap();
    for number in 1..=3 {
        follow::append_step(&j, &follow::StepLine { number, end: Some(crate::end::StepEnd::Passed), ms: 10, exit: Some(0), job: None, reason: String::new(), label: format!("step {number}") }).unwrap();
    }
    let me = agent("s2");
    let now = started + 600_000;
    assert_eq!(poll_guard(&store, &me, &j, now, Advice::Cli), None);
    assert_eq!(poll_guard(&store, &me, &j, now + 1, Advice::Cli), None);
    let text = poll_guard(&store, &me, &j, now + 2, Advice::Cli).unwrap();
    assert!(text.contains(", step 4 of 9, estimated end 01:20 UTC.\n"), "{text}");
    // past the end it says so, and does not invent a new end
    let late = poll_guard(&store, &me, &j, started + 1_500_000, Advice::Cli).unwrap();
    assert!(late.contains("estimated end 01:20 UTC (passed: it runs longer than its earlier runs)."), "{late}");
}

#[test]
fn a_job_without_a_known_total_says_after_which_step() {
    let store = store("guard-after");
    let j = job(&store, "build", Status::Running, 1_000, 0);
    follow::append_step(&j, &follow::StepLine { number: 1, end: Some(crate::end::StepEnd::Passed), ms: 10, exit: Some(0), job: None, reason: String::new(), label: "a".into() }).unwrap();
    let me = agent("s3");
    for at in 0..2 {
        assert_eq!(poll_guard(&store, &me, &j, 10_000 + at, Advice::Cli), None);
    }
    assert!(poll_guard(&store, &me, &j, 10_005, Advice::Cli).unwrap().contains(", after step 1, "));
}

#[test]
fn asks_older_than_the_estimate_do_not_count() {
    let store = store("guard-window");
    job(&store, "slow", Status::Passed, 1_000, 1_200_000);
    let j = job(&store, "slow", Status::Running, 10_000_000, 0);
    let me = agent("s4");
    let t = 10_100_000;
    assert_eq!(poll_guard(&store, &me, &j, t, Advice::Cli), None);
    assert_eq!(poll_guard(&store, &me, &j, t + 1_000, Advice::Cli), None);
    // more than the 20 minutes of the estimate later, the two asks are out of the window
    assert_eq!(poll_guard(&store, &me, &j, t + 1_300_000, Advice::Cli), None);
    assert_eq!(poll_guard(&store, &me, &j, t + 1_301_000, Advice::Cli), None);
    assert!(poll_guard(&store, &me, &j, t + 1_302_000, Advice::Cli).is_some());
}

#[test]
fn a_job_that_has_ended_is_always_answered_as_it_is() {
    let store = store("guard-ended");
    let j = job(&store, "quick", Status::Running, 1_000, 0);
    let me = agent("s5");
    for at in 0..3 {
        poll_guard(&store, &me, &j, 2_000 + at, Advice::Cli);
    }
    assert!(poll_guard(&store, &me, &j, 2_010, Advice::Cli).is_some());
    let mut state = j.state();
    state.status = Status::Passed;
    state.exit = Some(0);
    state.ended_ms = 3_000;
    j.write_state(&state).unwrap();
    for at in 0..5 {
        assert_eq!(poll_guard(&store, &me, &j, 4_000 + at, Advice::Cli), None);
    }
}

#[test]
fn the_asks_of_one_session_job_and_caller_do_not_count_for_another() {
    let store = store("guard-apart");
    let a = job(&store, "a", Status::Running, 1_000, 0);
    let b = job(&store, "b", Status::Running, 1_000, 0);
    let me = agent("s6");
    for at in 0..2 {
        poll_guard(&store, &me, &a, 5_000 + at, Advice::Cli);
    }
    // another job, another session, no session and a person are not guarded by them
    assert_eq!(poll_guard(&store, &me, &b, 5_010, Advice::Cli), None);
    assert_eq!(poll_guard(&store, &agent("other"), &a, 5_011, Advice::Cli), None);
    for caller in [Caller::Person, Caller::Agent { session: None }] {
        for at in 0..6 {
            assert_eq!(poll_guard(&store, &caller, &a, 5_020 + at, Advice::Cli), None, "{caller:?}");
        }
    }
    assert!(poll_guard(&store, &me, &a, 5_100, Advice::Cli).is_some());
}

#[test]
fn the_asks_file_stays_short() {
    let store = store("guard-short");
    let j = job(&store, "long", Status::Running, 1_000, 0);
    let me = agent("s7");
    for at in 0..(3 * MOST_ASKS as u64) {
        poll_guard(&store, &me, &j, 10_000 + at, Advice::Cli);
    }
    let dir = session_dir(&store, Some("s7")).unwrap();
    let lines = fs::read_to_string(dir.join("asks")).unwrap().lines().count();
    assert!(lines <= 2 * MOST_ASKS && lines >= MOST_ASKS, "{lines}");
}

#[test]
fn a_wait_of_under_a_minute_is_a_look_and_is_guarded_without_waiting() {
    let store = store("guard-wait");
    let j = job(&store, "forever", Status::Running, now_ms(), 0);
    let n = j.code.to_string();
    let me = agent("s8");
    let args = |timeout: &str| vec![n.clone(), "--timeout".to_string(), timeout.to_string()];
    // the first two waits are made, and run out after their second
    for _ in 0..2 {
        assert_eq!(follow::wait_command_as(&store, &args("1"), &me, now_ms()).unwrap(), follow::STILL_RUNNING);
    }
    // the third asks for 59 seconds: a wait that is made takes them, the guard answers at once; the bound is far from both, so that a
    // machine that is busy with other work stays inside the limit
    let began = Instant::now();
    assert_eq!(follow::wait_command_as(&store, &args("59"), &me, now_ms()).unwrap(), follow::STILL_RUNNING);
    assert!(began.elapsed() < std::time::Duration::from_secs(20), "the guard answers at once: {:?}", began.elapsed());
    let asks = fs::read_to_string(session_dir(&store, Some("s8")).unwrap().join("asks")).unwrap();
    assert_eq!(asks.lines().count(), 3);
    // a person is never guarded, and a wait of a minute or more is no look
    assert!(poll_guard(&store, &Caller::Person, &j, now_ms(), Advice::Cli).is_none());
    assert_eq!(LOOK_UNDER, Duration::from_secs(60));
}

// ---------------------------------------------------------------------------------------------------------------
// the table and the log

#[test]
fn an_agent_is_shown_the_running_jobs_first_and_ten_in_all() {
    let store = store("pick");
    let first = job(&store, "runs", Status::Running, 1_000, 0);
    let made: Vec<Job> = (0..11).map(|n| job(&store, &format!("done {n}"), Status::Passed, 1_000, 10)).collect();
    let (shown, left) = pick_jobs(store.jobs());
    assert_eq!(shown.len(), MOST_JOBS_LISTED);
    assert_eq!(shown[0].code, first.code);
    // then the newest, which were made last
    assert_eq!(shown[1].code, made[10].code);
    assert_eq!(shown[9].code, made[2].code);
    assert_eq!(left, 2);
    // fewer than ten: all of them
    let (shown, left) = pick_jobs(store.jobs().into_iter().take(3).collect());
    assert_eq!((shown.len(), left), (3, 0));
}

#[test]
fn a_long_log_is_its_tail_and_the_path_of_the_whole() {
    let short: String = (1..=5).map(|n| format!("line {n}\n")).collect();
    assert_eq!(log_for_agent(&short, "/x/log"), short);
    let long: String = (1..=300).map(|n| format!("line {n}\n")).collect();
    let shown = log_for_agent(&long, "/x/log");
    let mut lines = shown.lines();
    assert_eq!(lines.next(), Some("the log has 300 lines, the last 200 follow. The whole file: /x/log"));
    assert_eq!(lines.next(), Some("line 101"));
    assert_eq!(shown.lines().last(), Some("line 300"));
    assert_eq!(shown.lines().count(), 201);
    // exactly the limit is not cut
    let exact: String = (1..=MOST_LOG_LINES).map(|n| format!("line {n}\n")).collect();
    assert_eq!(log_for_agent(&exact, "/x/log"), exact);
}

#[test]
fn the_skill_tells_the_limits_of_the_cache_and_the_guard() {
    let skill = crate::follow::SKILL;
    for words in ["a request refreshes it", "STATE file", "the full price", "answered with the same few lines", "exit 10"] {
        assert!(skill.to_lowercase().contains(&words.to_lowercase()), "{words}");
    }
    assert!(HINT.contains("BACKGROUND") && HINT.contains("one call answers for the whole job") && HINT.contains("`azci skill claude` prints the skill"));
    assert!(HINT.contains("--on-finish resume") && HINT.contains("END YOUR TURN"));
    // the timers: what a resume and a keepalive cost
    assert!(skill.contains("one READ of the whole context at least") && skill.contains("--force-keepalive"));
    assert!(skill.contains("--check-every T") && skill.contains("--wake-after T") && skill.contains("--max-resumes N"));
}

#[test]
fn a_trust_check_sees_an_agent_even_when_the_override_says_off() {
    let off = env(&[("CLAUDECODE", "1"), ("AZCI_AGENT", "off")]);
    assert_eq!(detect(&off), Caller::Person);
    assert!(strict_from(&off).is_agent());
    assert!(strict_from(&env(&[("CLAUDE_CODE_SESSION_ID", "s"), ("AZCI_AGENT", "0")])).is_agent());
    assert!(strict_from(&env(&[("AZCI_AGENT", "on")])).is_agent());
    assert!(!strict_from(&env(&[("AZCI_AGENT", "off")])).is_agent());
    assert!(!strict_from(&env(&[])).is_agent());
}
