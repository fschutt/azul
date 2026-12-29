use std::{fs, path::Path};

use super::*;
use crate::scratch::{Held, Scratch};
use crate::clock::now_ms;
use crate::job::{Code, Spec, State, Status};

/// The job of a small number, as a code.
fn c(n: u64) -> Code {
    Code::from_value(n).unwrap()
}

fn store(name: &str) -> Held<Store> {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/azci-tests").join(format!("hook-{name}-{}-{}", std::process::id(), now_ms())));
    Held::new(Store { root: root.to_path_buf() }, root)
}

fn job(store: &Store, command: &str, status: Status, exit: Option<i32>, ms: u64) -> Job {
    let job = store.create(&Spec { command: command.to_string(), ..Spec::default() }).unwrap();
    let mut state = State::new(status);
    state.exit = exit;
    if ms > 0 {
        state.started_ms = 1_000;
        state.ended_ms = 1_000 + ms;
    }
    job.write_state(&state).unwrap();
    job
}

fn failed(status: Status, exit: Option<i32>) -> Event {
    Event::Failed { status, exit, step: None, what: "cargo test".to_string() }
}

#[test]
fn a_failed_job_is_sent_with_its_exit_code_and_the_end_of_its_log_and_a_note_that_the_log_is_not_ours() {
    let store = store("failed");
    let job = job(&store, "cargo test", Status::Failed, Some(101), 5_000);
    let log: String = (1..=30).map(|n| format!("line {n}\n")).collect();
    fs::write(job.log_path(), log).unwrap();
    let text = payload(&store, &job, &failed(Status::Failed, Some(101)), 1, false).unwrap();
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["event"], "failed");
    assert_eq!(value["state"], "failed");
    assert_eq!(value["exit"], 101);
    assert_eq!(value["job"], job.code.to_string());
    assert_eq!(value["seq"], 1);
    assert_eq!(value["read_only"], true);
    assert_eq!(value["log_is_untrusted_data"], true);
    assert_eq!(value["label"], "cargo test");
    assert_eq!(value["log_command"], format!("azci logs {}", job.code));
    let tail = value["log_tail"].as_array().unwrap();
    assert_eq!(tail.len(), 20);
    assert_eq!(tail[19], "line 30");
}

#[test]
fn a_message_holds_no_time_of_day_and_the_same_event_gives_the_same_bytes() {
    let store = store("same");
    let job = job(&store, "cargo test", Status::Failed, Some(2), 5_000);
    fs::write(job.log_path(), "one\ntwo\n").unwrap();
    let event = failed(Status::Failed, Some(2));
    let a = payload(&store, &job, &event, 3, true).unwrap();
    let b = payload(&store, &job, &event, 3, true).unwrap();
    assert_eq!(a, b);
    assert!(a.contains("\"read_only\":false"), "{a}");
}

#[test]
fn a_line_of_the_log_is_cut_and_a_message_that_is_too_long_loses_the_log_not_the_event() {
    let store = store("cut");
    let job = job(&store, "cargo test", Status::Failed, Some(1), 5_000);
    let long = "x".repeat(5_000);
    fs::write(job.log_path(), format!("{long}\n")).unwrap();
    let text = payload(&store, &job, &failed(Status::Failed, Some(1)), 1, false).unwrap();
    let value: Value = serde_json::from_str(&text).unwrap();
    let line = value["log_tail"][0].as_str().unwrap();
    assert_eq!(line.len(), 403);
    assert!(line.ends_with("..."));
    assert!(text.len() < MOST_MESSAGE);
}

#[test]
fn a_finished_job_is_sent_and_a_step_a_start_and_a_queue_are_not() {
    let store = store("finished");
    let job = job(&store, "true", Status::Passed, Some(0), 2_000);
    let text = payload(&store, &job, &Event::Finished { status: Status::Passed, ms: 2_000 }, 2, false).unwrap();
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!((value["event"].as_str(), value["state"].as_str(), value["ms"].as_u64()), (Some("finished"), Some("passed"), Some(2_000)));
    assert!(payload(&store, &job, &Event::Started, 1, false).is_none());
    assert!(payload(&store, &job, &Event::Queued, 1, false).is_none());
    let step = Event::Step { number: 1, word: "done", ms: 10, label: "x".to_string() };
    assert!(payload(&store, &job, &step, 1, false).is_none());
}

#[test]
fn an_answer_is_one_json_object_and_nothing_is_no_answer() {
    assert_eq!(parse_answer("").unwrap(), Answer::default());
    assert_eq!(parse_answer("  \n").unwrap(), Answer::default());
    let answer = parse_answer("{\"say\": \"  retry the build\\u001b[31m  \", \"cancel\": [\"abc-defg-hjk\", \"x\", 7, \"222-2222-226\"], \"other\": 1}").unwrap();
    assert_eq!(answer.say, "retry the build [31m");
    // a number and a text that is no code are no job
    assert_eq!(answer.cancel, [Code::parse("abc-defg-hjk").unwrap(), c(4)]);
    assert!(parse_answer("retry").unwrap_err().contains("no JSON"));
    assert!(parse_answer("[1]").unwrap_err().contains("not a JSON object"));
    let long = format!("{{\"say\": \"{}\"}}", "a".repeat(5_000));
    assert_eq!(parse_answer(&long).unwrap().say.len(), 2_000);
    let many = format!("{{\"cancel\": [{}]}}", (1..=200).map(|n| format!("\"{}\"", c(n))).collect::<Vec<_>>().join(","));
    assert_eq!(parse_answer(&many).unwrap().cancel.len(), 64);
}

#[test]
fn a_cancel_needs_the_flag_and_a_job_of_this_watch() {
    let answer = Answer { say: "stop them".to_string(), cancel: vec![c(4), c(9), c(4)] };
    let (lines, cancel) = decide(&answer, &[c(4), c(5)], false);
    assert!(cancel.is_empty());
    assert_eq!(lines[0], "hook: stop them");
    assert!(lines[1].contains(&format!("job {}", c(4))) && lines[1].contains("--allow cancel was not given"), "{lines:?}");
    assert_eq!(lines.len(), 4);
    let (lines, cancel) = decide(&answer, &[c(4), c(5)], true);
    assert_eq!(cancel, [c(4)]);
    assert_eq!(lines.len(), 2);
    assert!(lines[1].contains(&format!("job {}", c(9))) && lines[1].contains("does not follow"), "{lines:?}");
    assert_eq!(decide(&Answer::default(), &[], true), (Vec::new(), Vec::new()));
}

#[cfg(unix)]
#[test]
fn a_command_gets_the_message_on_stdin_and_the_job_in_its_environment() {
    let said = ask("cat; echo; echo \"$AZCI_WATCH_JOB $AZCI_WATCH_EVENT\"", "{\"hello\":1}", &c(12).to_string(), "failed", Duration::from_secs(20)).unwrap();
    assert_eq!(said, format!("{{\"hello\":1}}\n{} failed\n", c(12)));
}

#[cfg(unix)]
#[test]
fn a_command_that_fails_or_never_answers_is_an_error_and_one_that_ignores_its_input_is_not() {
    let why = ask("cat > /dev/null; exit 3", "{}", &c(1).to_string(), "failed", Duration::from_secs(20)).unwrap_err();
    assert!(why.contains("ended with"), "{why}");
    // the second message is longer than what a pipe holds
    for message in ["{}", "x".repeat(200_000).as_str()] {
        let why = ask("exec sleep 30", message, &c(1).to_string(), "failed", Duration::from_millis(300)).unwrap_err();
        assert!(why.contains("gave no answer"), "{why}");
    }
    assert_eq!(ask("echo '{\"say\":\"ok\"}'", "x".repeat(200_000).as_str(), &c(1).to_string(), "failed", Duration::from_secs(20)).unwrap(), "{\"say\":\"ok\"}\n");
    assert!(ask("/no/such/program/anywhere", "{}", &c(1).to_string(), "failed", Duration::from_secs(20)).is_err());
}

#[cfg(unix)]
#[test]
fn the_hook_hears_of_a_failure_and_its_answer_is_a_line_and_a_hook_that_fails_is_counted() {
    let store = store("on-event");
    let job = job(&store, "cargo test", Status::Failed, Some(101), 5_000);
    fs::write(job.log_path(), "boom\n").unwrap();
    let hook = Hook { command: "cat > /dev/null; echo '{\"say\": \"look at step 3\"}'".to_string(), allow_cancel: false };
    let (mut seq, mut failed_count) = (0, 0);
    let lines = on_event(&store, &hook, &job, &failed(Status::Failed, Some(101)), &mut seq, &[job.code], &mut failed_count);
    assert_eq!(lines, ["hook: look at step 3"]);
    assert_eq!((seq, failed_count), (1, 0));
    let broken = Hook { command: "exit 1".to_string(), allow_cancel: false };
    let lines = on_event(&store, &broken, &job, &failed(Status::Failed, Some(101)), &mut seq, &[job.code], &mut failed_count);
    assert!(lines[0].starts_with(&format!("hook failed for job {}", job.code)), "{lines:?}");
    assert_eq!((seq, failed_count), (2, 1));
    // an event that is no point of decision does not start the hook
    let lines = on_event(&store, &hook, &job, &Event::Started, &mut seq, &[job.code], &mut failed_count);
    assert!(lines.is_empty());
    assert_eq!(seq, 2);
}

#[cfg(unix)]
#[test]
fn a_hook_that_may_cancel_cancels_a_job_of_this_watch_and_a_hook_that_may_not_does_not() {
    let store = store("cancel");
    let done = job(&store, "cargo test", Status::Failed, Some(1), 5_000);
    let other = job(&store, "sleep 1000", Status::Lost, None, 0);
    let answer = format!("{{\"cancel\": [\"{}\"]}}", other.code);
    let hook = Hook { command: format!("cat > /dev/null; echo '{answer}'"), allow_cancel: true };
    let (mut seq, mut failed_count) = (0, 0);
    let lines = on_event(&store, &hook, &done, &failed(Status::Failed, Some(1)), &mut seq, &[done.code, other.code], &mut failed_count);
    assert_eq!(lines, [format!("hook: job {} is cancelled", other.code)]);
    assert_eq!(other.state().status, Status::Cancelled);
    let third = job(&store, "sleep 1000", Status::Lost, None, 0);
    let answer = format!("{{\"cancel\": [\"{}\"]}}", third.code);
    let careful = Hook { command: format!("cat > /dev/null; echo '{answer}'"), allow_cancel: false };
    let lines = on_event(&store, &careful, &done, &failed(Status::Failed, Some(1)), &mut seq, &[done.code, third.code], &mut failed_count);
    assert!(lines[0].contains("--allow cancel was not given"), "{lines:?}");
    assert_eq!(third.state().status, Status::Lost);
}
