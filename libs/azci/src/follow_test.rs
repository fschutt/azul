use std::path::Path;

use super::*;
use crate::job::{now_ms, Spec};

/// A store of its own under the target folder.
fn store(name: &str) -> Store {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/azci-tests").join(format!("{name}-{}-{}", std::process::id(), now_ms()));
    Store { root }
}

/// `watch_jobs_with`, with nobody who decides.
fn watch_jobs(jobs: &[Job], json: bool, timeout: Option<Duration>, out: &mut dyn FnMut(String)) -> bool {
    watch_jobs_with(jobs, json, timeout, out, &mut |_: &Job, _: &Event| Vec::new())
}

/// A job that is in `status` (`ms` long, when it has ended).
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

fn log(job: &Job, lines: usize) {
    let text: String = (1..=lines).map(|n| format!("line {n}\n")).collect();
    fs::write(job.log_path(), text).unwrap();
}

fn words(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn step(number: usize, state: &str, exit: Option<i32>, guest: Option<u64>, label: &str) -> StepLine {
    StepLine { number, state: state.to_string(), ms: 1200, exit, job: guest, label: label.to_string() }
}

fn snap(status: Status, exit: Option<i32>, steps: Vec<StepLine>) -> Snapshot {
    Snapshot { status, exit, ms: 5400, steps }
}

fn json_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("not JSON ({e}): {text}"))
}

// ---------------------------------------------------------------------------------------------------------------
// the arguments

#[test]
fn a_timeout_is_seconds_minutes_or_hours_and_a_day_at_most() {
    assert_eq!(parse_timeout("90s").unwrap(), (Duration::from_secs(90), None));
    assert_eq!(parse_timeout("30m").unwrap().0, Duration::from_secs(1800));
    assert_eq!(parse_timeout("2h").unwrap().0, Duration::from_secs(7200));
    assert_eq!(parse_timeout("45").unwrap().0, Duration::from_secs(45));
    // too long and too short are changed, and the note says so
    let (time, note) = parse_timeout("25h").unwrap();
    assert_eq!(time, Duration::from_secs(86_400));
    assert!(note.unwrap().contains("24 hours at most"));
    let (time, note) = parse_timeout("0").unwrap();
    assert_eq!(time, Duration::from_secs(1));
    assert!(note.is_some());
    // a huge number does not overflow
    assert!(parse_timeout("99999999999999999999h").unwrap_err().contains("not a time"));
    assert_eq!(parse_timeout("18446744073709551615h").unwrap().0, Duration::from_secs(86_400));
    for bad in ["", "m", "3d", "1.5h", "-5s", "ten"] {
        assert!(parse_timeout(bad).unwrap_err().contains("not a time"), "{bad}");
    }
}

#[test]
fn wait_takes_several_jobs_and_says_what_is_wrong() {
    let args = parse_wait(&words(&["3", "4", "--any", "--timeout", "30m", "--json"])).unwrap();
    assert_eq!(args.ids, vec![3, 4]);
    assert!(args.any && args.json);
    assert_eq!(args.timeout, Some(Duration::from_secs(1800)));
    // the same job twice is waited for once; the last of --any and --all counts
    let args = parse_wait(&words(&["3", "3", "--any", "--all"])).unwrap();
    assert_eq!((args.ids, args.any), (vec![3], false));
    assert!(parse_wait(&[]).unwrap_err().contains("which job"));
    assert!(parse_wait(&words(&["x"])).unwrap_err().contains("not a job number"));
    assert!(parse_wait(&words(&["1", "--soon"])).unwrap_err().contains("unknown option --soon"));
    assert!(parse_wait(&words(&["1", "--timeout"])).is_err());
    assert!(parse_wait(&words(&["1", "--timeout", "3d"])).unwrap_err().contains("not a time"));
    let many: Vec<String> = (1..=65).map(|n| n.to_string()).collect();
    assert!(parse_wait(&many).unwrap_err().contains("at most 64"));
    assert_eq!(parse_wait(&many[..64]).unwrap().ids.len(), 64);
}

#[test]
fn watch_needs_no_job_and_has_no_any() {
    assert!(parse_watch(&[]).unwrap().ids.is_empty());
    assert_eq!(parse_watch(&words(&["5", "--json"])).unwrap().ids, vec![5]);
    assert!(parse_watch(&words(&["5", "--any"])).unwrap_err().contains("no --any"));
}

#[test]
fn a_time_is_said_in_the_unit_a_person_uses() {
    assert_eq!(human(Duration::from_secs(90)), "90 s");
    assert_eq!(human(Duration::from_secs(600)), "10 min");
    assert_eq!(human(Duration::from_secs(7200)), "2 h");
}

// ---------------------------------------------------------------------------------------------------------------
// the steps file

#[test]
fn a_step_line_survives_its_text_and_a_half_written_line_is_not_read() {
    let line = step(7, "failed", Some(2), Some(31), "Run the tests\twith a tab");
    let parsed = StepLine::parse(line.to_text().trim_end()).unwrap();
    assert_eq!(parsed.label, "Run the tests with a tab");
    assert_eq!((parsed.number, parsed.exit, parsed.job, parsed.state.as_str()), (7, Some(2), Some(31), "failed"));
    let none = StepLine::parse(&step(1, "skipped", None, None, "x").to_text()).unwrap();
    assert_eq!((none.exit, none.job), (None, None));
    assert_eq!(StepLine::parse("3\tpassed\t12"), None);
    assert_eq!(StepLine::parse("three\tpassed\t12\t-\t-\tlabel"), None);

    let store = store("steps-file");
    let job = job(&store, "job build", Status::Running, None, 0);
    assert!(read_steps(&job).is_empty());
    append_step(&job, &step(1, "passed", Some(0), Some(8), "Build")).unwrap();
    append_step(&job, &step(2, "skipped", None, None, "Maybe")).unwrap();
    let mut file = fs::OpenOptions::new().append(true).open(job.steps_path()).unwrap();
    file.write_all(b"3\tpassed\t1").unwrap();
    let steps = read_steps(&job);
    assert_eq!(steps.iter().map(|s| s.number).collect::<Vec<_>>(), vec![1, 2]);
}

// ---------------------------------------------------------------------------------------------------------------
// wait

#[test]
fn a_wait_for_all_comes_back_when_the_time_is_out_and_says_what_runs() {
    let store = store("wait-all");
    let done = job(&store, "echo a", Status::Passed, Some(0), 3100);
    let busy = job(&store, "sleep 1000", Status::Running, None, 0);
    let outcome = wait_for(vec![done.clone(), busy.clone()], false, Some(Duration::from_millis(250)));
    assert!(outcome.timed_out);
    assert_eq!((outcome.ended.len(), outcome.running.len()), (1, 1));
    let (text, code) = answer(&store, &outcome, Some(Duration::from_secs(1800)), false);
    assert_eq!(code, STILL_RUNNING);
    assert_eq!(text, format!("still running after 30 min: {}. Call azci wait {} again.\nended: 1 passed", busy.number, busy.number));
}

#[test]
fn a_wait_for_any_comes_back_when_one_has_ended() {
    let store = store("wait-any");
    let done = job(&store, "echo a", Status::Passed, Some(0), 3100);
    let busy = job(&store, "sleep 1000", Status::Running, None, 0);
    // no timeout: it is the job that has ended that lets it go
    let outcome = wait_for(vec![busy.clone(), done.clone()], true, None);
    assert!(!outcome.timed_out);
    let (text, code) = answer(&store, &outcome, None, false);
    assert_eq!(code, 0);
    assert_eq!(text, format!("jobs {}: 1 passed; still running: {}", done.number, busy.number));
}

#[test]
fn a_passed_job_is_one_line_as_it_always_was() {
    let store = store("wait-one");
    let done = job(&store, "echo a", Status::Passed, Some(0), 3100);
    let outcome = wait_for(vec![done.clone()], false, None);
    let (text, code) = answer(&store, &outcome, None, false);
    assert_eq!((text.as_str(), code), (format!("job {}: passed, 3.1 s", done.number).as_str(), 0));
    // nothing else follows it: one line
    assert_eq!(text.lines().count(), 1);
}

#[test]
fn several_jobs_that_passed_are_one_line() {
    let store = store("wait-three");
    let jobs: Vec<Job> = (0..3).map(|_| job(&store, "echo a", Status::Passed, Some(0), 100)).collect();
    let ids: Vec<u64> = jobs.iter().map(|j| j.number).collect();
    let (text, code) = answer(&store, &wait_for(jobs, false, None), None, false);
    assert_eq!(code, 0);
    assert_eq!(text, format!("jobs {} {} {}: 3 passed", ids[0], ids[1], ids[2]));
}

#[test]
fn a_failed_job_comes_with_its_step_its_exit_code_the_last_20_lines_and_the_command_for_the_log() {
    let store = store("wait-failed");
    let failed = job(&store, "cargo test -p azul-layout\necho second line", Status::Failed, Some(101), 3100);
    log(&failed, 30);
    let (text, code) = answer(&store, &wait_for(vec![failed.clone()], false, None), None, false);
    assert_eq!(code, 101);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], format!("job {}: failed (exit 101), 3.1 s", failed.number));
    // the first line of a command of several lines, as `status` shows it
    assert_eq!(lines[1], "step: cargo test -p azul-layout ...");
    assert_eq!(lines[2], "exit: 101");
    assert_eq!(lines[3], "the last 20 lines of its log:");
    assert_eq!(lines[4], "  line 11");
    assert_eq!(lines[23], "  line 30");
    assert_eq!(lines[24], format!("the whole log: azci log {}", failed.number));
    assert_eq!(lines.len(), 25);
    assert!(!text.contains("line 10\n"));
}

#[test]
fn a_failed_step_of_a_workflow_job_is_named_and_its_log_is_the_log_of_its_guest() {
    let store = store("wait-steps");
    let workflow = job(&store, "job build", Status::Failed, Some(1), 9000);
    let guest = job(&store, "cargo build", Status::Failed, Some(2), 4000);
    fs::write(guest.log_path(), "compiling\nerror: no such crate\n").unwrap();
    append_step(&workflow, &step(1, "provided", None, None, "Check out")).unwrap();
    append_step(&workflow, &step(2, "passed", Some(0), Some(guest.number - 1), "Fonts")).unwrap();
    append_step(&workflow, &step(3, "failed", Some(2), Some(guest.number), "Build the binary")).unwrap();
    let found = digest(&store, &workflow, &workflow.state()).unwrap();
    assert_eq!(found.step, "Build the binary");
    assert_eq!(found.number, Some(3));
    assert_eq!(found.exit, Some(2));
    assert_eq!(found.log_job, guest.number);
    assert_eq!(found.tail, vec!["compiling".to_string(), "error: no such crate".to_string()]);
    let (text, code) = answer(&store, &wait_for(vec![workflow.clone()], false, None), None, false);
    assert_eq!(code, 1);
    assert!(text.contains("\nstep 3: Build the binary\nexit: 2\nthe last 2 lines of its log:\n  compiling\n  error: no such crate\n"), "{text}");
    assert!(text.ends_with(&format!("the whole log: azci log {}", guest.number)), "{text}");
}

#[test]
fn a_lost_job_is_a_failure_that_says_it_was_lost() {
    let store = store("wait-lost");
    let lost = job(&store, "sleep 1000", Status::Running, None, 0);
    // its supervisor beat once, long ago
    fs::write(lost.dir.join("alive"), "1").unwrap();
    let (text, code) = answer(&store, &wait_for(vec![lost.clone()], false, None), None, false);
    assert_eq!(code, 1);
    assert!(text.starts_with(&format!("job {}: lost", lost.number)), "{text}");
    assert!(text.contains("exit: none, the job was lost"), "{text}");
}

#[test]
fn only_three_digests_are_printed_and_the_rest_are_listed() {
    let store = store("wait-many");
    let jobs: Vec<Job> = (0..5)
        .map(|n| {
            let failed = job(&store, &format!("make part{n}"), Status::Failed, Some(3), 100);
            log(&failed, 2);
            failed
        })
        .collect();
    let (text, code) = answer(&store, &wait_for(jobs.clone(), false, None), None, false);
    assert_eq!(code, 3);
    assert!(text.starts_with(&format!("jobs {} {} {} {} {}: 5 failed", jobs[0].number, jobs[1].number, jobs[2].number, jobs[3].number, jobs[4].number)));
    assert_eq!(text.matches("the whole log: azci log").count(), 3);
    assert!(text.contains(&format!("job {} failed\nstep: make part0", jobs[0].number)));
    assert!(text.ends_with(&format!("2 more failed: azci log {}, azci log {}", jobs[3].number, jobs[4].number)), "{text}");
}

#[test]
fn a_cancelled_job_is_not_a_failure_with_a_digest_but_not_green() {
    let store = store("wait-cancelled");
    let stopped = job(&store, "sleep 1000", Status::Cancelled, None, 2000);
    let (text, code) = answer(&store, &wait_for(vec![stopped.clone()], false, None), None, false);
    assert_eq!(code, 130);
    assert_eq!(text, format!("job {}: cancelled, 2.0 s", stopped.number));
}

#[test]
fn the_json_answer_is_one_object_with_the_digest_in_it() {
    let store = store("wait-json");
    let failed = job(&store, "cargo test", Status::Failed, Some(101), 3100);
    log(&failed, 30);
    let busy = job(&store, "sleep 1000", Status::Running, None, 0);
    let (text, code) = answer(&store, &wait_for(vec![failed.clone()], false, None), None, true);
    assert_eq!(code, 101);
    assert_eq!(text.lines().count(), 1, "one line");
    let value = json_of(&text);
    assert_eq!(value["state"], "failed");
    assert_eq!(value["exit"], 101);
    assert_eq!(value["running"], json!([]));
    let one = &value["jobs"][0];
    assert_eq!(one["id"], failed.number);
    assert_eq!(one["step"], "cargo test");
    assert_eq!(one["exit"], 101);
    assert_eq!(one["tail"].as_array().unwrap().len(), 20);
    assert_eq!(one["log"], format!("azci log {}", failed.number));
    // a wait that ran out of time says running, with exit 10
    let outcome = wait_for(vec![busy.clone()], false, Some(Duration::from_millis(150)));
    let (text, code) = answer(&store, &outcome, Some(Duration::from_secs(1)), true);
    let value = json_of(&text);
    assert_eq!((code, value["state"].as_str(), value["exit"].as_u64()), (10, Some("running"), Some(10)));
    assert_eq!(value["running"], json!([busy.number]));
}

// ---------------------------------------------------------------------------------------------------------------
// watch

#[test]
fn each_change_of_a_job_is_told_once_and_in_order() {
    let mut seen = Seen { what: "cargo test".to_string(), ..Seen::default() };
    assert_eq!(events(&mut seen, &snap(Status::Preparing, None, vec![])), vec![Event::Queued]);
    assert!(events(&mut seen, &snap(Status::Preparing, None, vec![])).is_empty());
    let one = step(1, "passed", Some(0), Some(4), "Build");
    assert_eq!(
        events(&mut seen, &snap(Status::Running, None, vec![one.clone()])),
        vec![Event::Started, Event::Step { number: 1, word: "done", ms: 1200, label: "Build".to_string() }]
    );
    assert!(events(&mut seen, &snap(Status::Running, None, vec![one.clone()])).is_empty());
    // a step that was left out ends in no time and is not worth a line; one that failed is
    let skipped = step(2, "skipped", None, None, "Maybe");
    let failed = step(3, "failed", Some(2), Some(5), "cargo test");
    let steps = vec![one.clone(), skipped, failed];
    assert_eq!(
        events(&mut seen, &snap(Status::Running, None, steps.clone())),
        vec![Event::Step { number: 3, word: "failed", ms: 1200, label: "cargo test".to_string() }]
    );
    assert_eq!(
        events(&mut seen, &snap(Status::Failed, Some(1), steps.clone())),
        vec![Event::Failed { status: Status::Failed, exit: Some(2), step: Some((3, "cargo test".to_string())), what: "cargo test".to_string() }]
    );
    assert!(seen.is_done());
    assert!(events(&mut seen, &snap(Status::Failed, Some(1), steps)).is_empty());
}

#[test]
fn a_job_that_is_found_ended_says_how_it_ended_and_nothing_before() {
    let mut seen = Seen::default();
    assert_eq!(events(&mut seen, &snap(Status::Passed, Some(0), vec![])), vec![Event::Finished { status: Status::Passed, ms: 5400 }]);
    let mut seen = Seen::default();
    let not_run = step(4, "not run", None, None, "Deploy");
    assert_eq!(
        events(&mut seen, &snap(Status::Passed, Some(0), vec![not_run])),
        vec![Event::Step { number: 4, word: "not run", ms: 1200, label: "Deploy".to_string() }, Event::Finished { status: Status::Passed, ms: 5400 }]
    );
    let mut seen = Seen { what: "sleep".to_string(), ..Seen::default() };
    assert_eq!(
        events(&mut seen, &snap(Status::Lost, None, vec![])),
        vec![Event::Failed { status: Status::Lost, exit: None, step: None, what: "sleep".to_string() }]
    );
}

#[test]
fn a_line_of_watch_starts_with_the_id_and_is_short() {
    let long = "x".repeat(200);
    let lines: Vec<String> = [
        Event::Queued,
        Event::Started,
        Event::Step { number: 3, word: "done", ms: 1200, label: long.clone() },
        Event::Failed { status: Status::Failed, exit: Some(101), step: Some((4, "cargo test".to_string())), what: "ignored".to_string() },
        Event::Failed { status: Status::Failed, exit: Some(2), step: None, what: "make all".to_string() },
        Event::Failed { status: Status::Lost, exit: None, step: None, what: "make all".to_string() },
        Event::Finished { status: Status::Passed, ms: 69_000 },
    ]
    .iter()
    .map(|e| render(42, e, false))
    .collect();
    assert_eq!(lines[0], "42 queued");
    assert_eq!(lines[1], "42 started");
    assert_eq!(lines[2], format!("42 step 3 done 1.2 s: {}...", "x".repeat(60)));
    assert_eq!(lines[3], "42 failed exit 101 at step 4 \"cargo test\": azci wait 42");
    assert_eq!(lines[4], "42 failed exit 2 \"make all\": azci wait 42");
    assert_eq!(lines[5], "42 failed lost \"make all\": azci wait 42");
    assert_eq!(lines[6], "42 finished passed 69.0 s");
    assert!(lines.iter().all(|l| l.starts_with("42 ") && l.len() < 120 && !l.contains('\n')));
}

#[test]
fn a_line_of_watch_in_json_is_one_object_with_the_id_and_the_event() {
    let event = Event::Failed { status: Status::Failed, exit: Some(101), step: Some((4, "cargo test".to_string())), what: "x".to_string() };
    let value = json_of(&render(42, &event, true));
    assert_eq!((value["id"].as_u64(), value["event"].as_str(), value["exit"].as_i64(), value["step"].as_u64()), (Some(42), Some("failed"), Some(101), Some(4)));
    assert_eq!(value["digest"], "azci wait 42");
    let value = json_of(&render(42, &Event::Step { number: 2, word: "done", ms: 5, label: "Fonts".to_string() }, true));
    assert_eq!((value["event"].as_str(), value["n"].as_u64(), value["state"].as_str()), (Some("step"), Some(2), Some("done")));
    for event in [Event::Queued, Event::Started, Event::Finished { status: Status::Passed, ms: 1 }] {
        assert_eq!(json_of(&render(7, &event, true))["id"], 7);
    }
}

#[test]
fn the_json_lines_keep_the_id_first_and_the_state_of_an_answer_first() {
    let store = store("json-order");
    let failed = job(&store, "cargo test", Status::Failed, Some(101), 3100);
    log(&failed, 3);
    let (text, _) = answer(&store, &wait_for(vec![failed.clone()], false, None), None, true);
    assert!(text.starts_with(&format!("{{\"state\":\"failed\",\"jobs\":[{{\"id\":{},\"state\":\"failed\",\"exit\":101", failed.number)), "{text}");
    assert_eq!(render(7, &Event::Queued, true), "{\"id\":7,\"event\":\"queued\"}");
    assert!(render(7, &Event::Finished { status: Status::Passed, ms: 1 }, true).starts_with("{\"id\":7,\"event\":\"finished\",\"state\":\"passed\""));
    let new = job(&store, "cargo check", Status::Preparing, None, 0);
    assert!(estimate(&store, &new, "here", 1).json().starts_with(&format!("{{\"id\":{},\"state\":\"queued\",\"node\":\"here\"", new.number)));
}

#[test]
fn a_log_of_one_line_is_called_the_last_line() {
    let store = store("one-line");
    let failed = job(&store, "make", Status::Failed, Some(2), 1000);
    fs::write(failed.log_path(), "make: *** no rule\n").unwrap();
    let (text, _) = answer(&store, &wait_for(vec![failed], false, None), None, false);
    assert!(text.contains("\nthe last line of its log:\n  make: *** no rule\n"), "{text}");
}

#[test]
fn watching_ends_when_the_jobs_have_ended_and_comes_back_when_the_time_is_out() {
    let store = store("watch");
    let workflow = job(&store, "job build", Status::Passed, Some(0), 5000);
    append_step(&workflow, &step(1, "passed", Some(0), Some(2), "Build")).unwrap();
    append_step(&workflow, &step(2, "skipped", None, None, "Maybe")).unwrap();
    let mut lines = Vec::new();
    let ended = watch_jobs(&[workflow.clone()], false, None, &mut |line: String| lines.push(line));
    assert!(ended);
    let id = workflow.number;
    assert_eq!(lines, vec![format!("{id} step 1 done 1.2 s: Build"), format!("{id} finished passed 5.0 s")]);

    let busy = job(&store, "sleep 1000", Status::Running, None, 0);
    let mut lines = Vec::new();
    let ended = watch_jobs(&[busy.clone()], true, Some(Duration::from_millis(300)), &mut |line: String| lines.push(line));
    assert!(!ended);
    assert_eq!(lines.len(), 1);
    assert_eq!(json_of(&lines[0])["event"], "started");
}

// ---------------------------------------------------------------------------------------------------------------
// the estimate of `run --json`

#[test]
fn the_estimate_is_the_median_of_the_earlier_runs_of_the_command_and_counts_the_jobs_ahead() {
    let store = store("estimate");
    for ms in [60_000, 180_000, 120_000] {
        job(&store, "cargo test", Status::Passed, Some(0), ms);
    }
    // another command, and a failed run of this one, say nothing
    job(&store, "cargo build", Status::Passed, Some(0), 600_000);
    job(&store, "cargo test", Status::Failed, Some(1), 900_000);
    job(&store, "sleep 1000", Status::Running, None, 0);
    let new = job(&store, "cargo test", Status::Preparing, None, 0);
    let one = estimate(&store, &new, "here", 1);
    assert_eq!(one.eta_min, Some(2.0));
    assert_eq!(one.basis, "the median of 3 earlier passed runs of this command");
    assert_eq!((one.position, one.state, one.slots), (1, "queued", 1));
    let value = json_of(&one.json());
    assert_eq!((value["id"].as_u64(), value["node"].as_str(), value["over_slots"].as_bool()), (Some(new.number), Some("here"), Some(true)));
    assert_eq!(value["eta_min"], 2.0);
    // with room for the job ahead it is not over the slots
    assert_eq!(json_of(&estimate(&store, &new, "here", 4).json())["over_slots"], false);
}

#[test]
fn a_command_that_was_never_run_has_no_estimate_and_says_so() {
    let store = store("estimate-none");
    let new = job(&store, "make everything", Status::Running, None, 0);
    let one = estimate(&store, &new, "here", 2);
    assert_eq!((one.eta_min, one.position, one.state), (None, 0, "started"));
    assert_eq!(one.basis, "no earlier passed run of this command");
    let value = json_of(&one.json());
    assert!(value["eta_min"].is_null());
    assert_eq!(value["over_slots"], false);
    // a run of a few seconds is not rounded to nothing
    job(&store, "echo hi", Status::Passed, Some(0), 3000);
    let again = job(&store, "echo hi", Status::Preparing, None, 0);
    assert_eq!(estimate(&store, &again, "here", 2).eta_min, Some(0.1));
}

// ---------------------------------------------------------------------------------------------------------------
// what an agent is told

#[test]
fn the_help_and_the_skill_tell_an_agent_to_start_a_background_command_and_never_loop_on_status() {
    for text in [WAIT_HELP, WATCH_HELP] {
        assert!(text.contains("Start it as a background command"), "{text}");
        assert!(text.contains("Never loop on `azci status`"), "{text}");
    }
    assert!(SKILL.contains("as a BACKGROUND command, never in a loop"));
    assert!(SKILL.contains("Never loop on `azci status`"));
    assert!(SKILL.contains("Exit 10 means the job still runs: call it again"));
    assert!(SKILL.starts_with("---\nname: azci\n"));
    let overview = crate::HELP;
    assert!(overview.contains("Start it as a background command; never loop on `status`"));
    assert!(overview.contains("never loop on `status`"));
    assert!(overview.contains("azci wait <job>... [--any|--all] [--timeout T] [--json]"));
    assert!(overview.contains("azci watch [<job>...] [--json]"));
    assert!(overview.contains("azci run --and-wait"));
}

#[test]
fn the_skill_is_written_to_a_file_that_is_not_there_and_never_over_one_that_is() {
    let folder = store("skill").root;
    fs::create_dir_all(&folder).unwrap();
    let file = folder.join("SKILL.md").display().to_string();
    install(&words(&["claude", "--to", &file])).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), SKILL);
    let again = install(&words(&["claude", "--to", &file])).unwrap_err();
    assert!(again.contains("never replaced"), "{again}");
    assert!(install(&words(&["cursor"])).unwrap_err().contains("only claude is built"));
    assert!(install(&[]).unwrap_err().contains("usage: azci install claude"));
    assert!(install(&words(&["claude", "--to"])).is_err());
}

#[test]
fn skill_is_the_word_and_install_claude_is_the_old_one_with_the_same_answers() {
    let folder = store("skill-word").root;
    fs::create_dir_all(&folder).unwrap();
    let file = folder.join("SKILL.md").display().to_string();
    skill("skill", &words(&["claude", "--to", &file])).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), SKILL);
    assert!(skill("skill", &words(&["claude", "--to", &file])).unwrap_err().contains("never replaced"));
    assert!(skill("skill", &[]).unwrap_err().contains("usage: azci skill claude [--to FILE]"));
    assert!(skill("skill", &words(&["cursor"])).unwrap_err().contains("only claude is built"));
    // the old word answers the same, and says its own word in the usage
    assert!(install(&[]).unwrap_err().contains("usage: azci install claude [--to FILE]"));
    assert!(crate::HELP.contains("azci skill claude [--to FILE]"));
}

// ---------------------------------------------------------------------------------------------------------------
// the hook of `watch`

#[test]
fn watch_takes_a_hook_and_an_allowance_and_wait_takes_neither() {
    let args = parse_watch(&words(&["5", "--hook", "my-agent --flag", "--allow", "cancel"])).unwrap();
    assert_eq!((args.ids, args.hook.as_deref(), args.allow), (vec![5], Some("my-agent --flag"), vec!["cancel".to_string()]));
    assert!(parse_watch(&words(&["5"])).unwrap().hook.is_none());
    assert!(parse_watch(&words(&["--allow", "cancel"])).unwrap_err().contains("give --hook too"));
    assert!(parse_watch(&words(&["--hook", "x", "--allow", "rerun"])).unwrap_err().contains("to nothing else"));
    assert!(parse_watch(&words(&["--hook"])).unwrap_err().contains("usage: azci watch"));
    assert!(parse_wait(&words(&["5", "--hook", "x"])).unwrap_err().contains("wait has no --hook"));
    assert!(parse_wait(&words(&["5", "--allow", "cancel"])).unwrap_err().contains("wait has no --hook"));
    assert!(WATCH_HELP.contains("--hook COMMAND") && WATCH_HELP.contains("--allow cancel"));
}

#[test]
fn the_lines_a_hook_gives_follow_the_line_of_the_event_that_it_heard() {
    let store = store("hook-lines");
    let failed = job(&store, "cargo test", Status::Failed, Some(101), 5_000);
    let mut lines = Vec::new();
    let mut heard = Vec::new();
    let ended = watch_jobs_with(
        &[failed.clone()],
        false,
        None,
        &mut |line: String| lines.push(line),
        &mut |job: &Job, event: &Event| {
            heard.push((job.number, matches!(event, Event::Failed { .. })));
            vec!["hook: look at it".to_string()]
        },
    );
    assert!(ended);
    assert_eq!(heard, [(failed.number, true)]);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[0].contains("failed") && lines[1] == "hook: look at it", "{lines:?}");
}
