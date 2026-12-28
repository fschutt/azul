use std::path::Path;

use super::*;
use crate::scratch::{Held, Scratch};
use crate::clock::now_ms;
use crate::job::{Code, Spec};

/// The job of a small number, as a code.
fn c(n: u64) -> Code {
    Code::from_value(n).unwrap()
}

/// A store of its own under the target folder.
fn store(name: &str) -> Held<Store> {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/azci-tests").join(format!("{name}-{}-{}", std::process::id(), now_ms())));
    Held::new(Store { root: root.to_path_buf() }, root)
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

fn step(number: usize, end: StepEnd, exit: Option<i32>, guest: Option<Code>, label: &str) -> StepLine {
    StepLine { number, end: Some(end), ms: 1200, exit, job: guest, reason: String::new(), label: label.to_string() }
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
    let (three, four) = (c(3).to_string(), c(4).to_string());
    let args = parse_wait(&words(&[&three, &four, "--any", "--timeout", "30m", "--json"])).unwrap();
    assert_eq!(args.ids, vec![c(3), c(4)]);
    assert!(args.any && args.json);
    assert_eq!(args.timeout, Some(Duration::from_secs(1800)));
    // the same job twice is waited for once; the last of --any and --all counts
    let args = parse_wait(&words(&[&three, &three, "--any", "--all"])).unwrap();
    assert_eq!((args.ids, args.any), (vec![c(3)], false));
    // the dashes may be left out and the case does not matter
    let typed = three.replace('-', "").to_uppercase();
    assert_eq!(parse_wait(&words(&[&typed])).unwrap().ids, vec![c(3)]);
    assert!(parse_wait(&[]).unwrap_err().contains("which job"));
    assert!(parse_wait(&words(&["x"])).unwrap_err().contains("is not a job code"));
    assert!(parse_wait(&words(&["12"])).unwrap_err().contains("is not a job code. A job code looks like abc-defg-hij"));
    assert!(parse_wait(&words(&[&three, "--soon"])).unwrap_err().contains("unknown option --soon"));
    assert!(parse_wait(&words(&[&three, "--timeout"])).is_err());
    assert!(parse_wait(&words(&[&three, "--timeout", "3d"])).unwrap_err().contains("not a time"));
    let many: Vec<String> = (1..=65).map(|n| c(n).to_string()).collect();
    assert!(parse_wait(&many).unwrap_err().contains("at most 64"));
    assert_eq!(parse_wait(&many[..64]).unwrap().ids.len(), 64);
}

#[test]
fn watch_needs_no_job_and_has_no_any() {
    assert!(parse_watch(&[]).unwrap().ids.is_empty());
    let five = c(5).to_string();
    assert_eq!(parse_watch(&words(&[&five, "--json"])).unwrap().ids, vec![c(5)]);
    assert!(parse_watch(&words(&[&five, "--any"])).unwrap_err().contains("no --any"));
}

// ---------------------------------------------------------------------------------------------------------------
// the steps file

#[test]
fn a_step_line_survives_its_text_and_a_half_written_line_is_not_read() {
    let line = step(7, StepEnd::Failed, Some(2), Some(c(31)), "Run the tests\twith a tab");
    let parsed = StepLine::parse(line.to_text().trim_end()).unwrap();
    assert_eq!(parsed.label, "Run the tests with a tab");
    assert_eq!((parsed.number, parsed.exit, parsed.job, parsed.end), (7, Some(2), Some(c(31)), Some(StepEnd::Failed)));
    let none = StepLine::parse(&step(1, StepEnd::Skipped, None, None, "x").to_text()).unwrap();
    assert_eq!((none.exit, none.job), (None, None));
    // every end goes through the file, with its cause, and one that this azci does not know is no pass
    for end in StepEnd::all() {
        assert_eq!(StepLine::parse(step(1, end, None, None, "x").to_text().trim_end()).unwrap().end, Some(end));
    }
    let unknown = StepLine::parse("4\tgreen as can be\t12\t-\t-\t\tDeploy").unwrap();
    assert_eq!((unknown.end, unknown.event_word()), (None, Some("ended in a way that this azci does not know")));
    assert_eq!(StepLine::parse("3\tpassed\t12"), None);
    assert_eq!(StepLine::parse("three\tpassed\t12\t-\t-\t\tlabel"), None);

    let store = store("steps-file");
    let job = job(&store, "job build", Status::Running, None, 0);
    assert!(read_steps(&job).is_empty());
    append_step(&job, &step(1, StepEnd::Passed, Some(0), Some(c(8)), "Build")).unwrap();
    append_step(&job, &step(2, StepEnd::Skipped, None, None, "Maybe")).unwrap();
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
    let (text, code) = answer(&store, &outcome, Some(Duration::from_secs(1800)), false, Reader::Person);
    assert_eq!(code, STILL_RUNNING);
    assert_eq!(text, format!("still running after 30 min: {}. Call azci wait {} again.\nended: 1 passed", busy.code, busy.code));
}

#[test]
fn a_wait_for_any_comes_back_when_one_has_ended() {
    let store = store("wait-any");
    let done = job(&store, "echo a", Status::Passed, Some(0), 3100);
    let busy = job(&store, "sleep 1000", Status::Running, None, 0);
    // no timeout: it is the job that has ended that lets it go
    let outcome = wait_for(vec![busy.clone(), done.clone()], true, None);
    assert!(!outcome.timed_out);
    let (text, code) = answer(&store, &outcome, None, false, Reader::Person);
    assert_eq!(code, 0);
    assert_eq!(text, format!("jobs {}: 1 passed; still running: {}", done.code, busy.code));
}

#[test]
fn a_passed_job_is_one_line_as_it_always_was() {
    let store = store("wait-one");
    let done = job(&store, "echo a", Status::Passed, Some(0), 3100);
    let outcome = wait_for(vec![done.clone()], false, None);
    let (text, code) = answer(&store, &outcome, None, false, Reader::Person);
    assert_eq!((text.as_str(), code), (format!("job {}: passed, 3.1 s", done.code).as_str(), 0));
    // nothing else follows it: one line
    assert_eq!(text.lines().count(), 1);
}

#[test]
fn several_jobs_that_passed_are_one_line() {
    let store = store("wait-three");
    let jobs: Vec<Job> = (0..3).map(|_| job(&store, "echo a", Status::Passed, Some(0), 100)).collect();
    let ids: Vec<Code> = jobs.iter().map(|j| j.code).collect();
    let (text, code) = answer(&store, &wait_for(jobs, false, None), None, false, Reader::Person);
    assert_eq!(code, 0);
    assert_eq!(text, format!("jobs {} {} {}: 3 passed", ids[0], ids[1], ids[2]));
}

#[test]
fn a_failed_job_comes_with_its_step_its_exit_code_the_last_20_lines_and_the_command_for_the_log() {
    let store = store("wait-failed");
    let failed = job(&store, "cargo test -p azul-layout\necho second line", Status::Failed, Some(101), 3100);
    log(&failed, 30);
    let (text, code) = answer(&store, &wait_for(vec![failed.clone()], false, None), None, false, Reader::Person);
    assert_eq!(code, 101);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], format!("job {}: failed (exit 101), 3.1 s", failed.code));
    // the first line of a command of several lines, as `status` shows it
    assert_eq!(lines[1], "step: cargo test -p azul-layout ...");
    assert_eq!(lines[2], "exit: 101");
    assert_eq!(lines[3], "the last 20 lines of its log:");
    assert_eq!(lines[4], "  line 11");
    assert_eq!(lines[23], "  line 30");
    assert_eq!(lines[24], format!("the whole log: azci logs {}", failed.code));
    assert_eq!(lines.len(), 25);
    assert!(!text.contains("line 10\n"));
}

#[test]
fn a_failed_step_of_a_workflow_job_is_named_and_its_log_is_the_log_of_its_guest() {
    let store = store("wait-steps");
    let workflow = job(&store, "job build", Status::Failed, Some(1), 9000);
    let before = job(&store, "cargo fmt", Status::Passed, Some(0), 400);
    let guest = job(&store, "cargo build", Status::Failed, Some(2), 4000);
    fs::write(guest.log_path(), "compiling\nerror: no such crate\n").unwrap();
    append_step(&workflow, &step(1, StepEnd::Provided, None, None, "Check out")).unwrap();
    append_step(&workflow, &step(2, StepEnd::Passed, Some(0), Some(before.code), "Fonts")).unwrap();
    append_step(&workflow, &step(3, StepEnd::Failed, Some(2), Some(guest.code), "Build the binary")).unwrap();
    let found = digest(&store, &workflow, &workflow.state()).unwrap();
    assert_eq!(found.step, "Build the binary");
    assert_eq!(found.number, Some(3));
    assert_eq!(found.exit, Some(2));
    assert_eq!(found.log_job, guest.code);
    assert_eq!(found.tail, vec!["compiling".to_string(), "error: no such crate".to_string()]);
    let (text, code) = answer(&store, &wait_for(vec![workflow.clone()], false, None), None, false, Reader::Person);
    assert_eq!(code, 1);
    assert!(text.contains("\nstep 3: Build the binary\nexit: 2\nthe last 2 lines of its log:\n  compiling\n  error: no such crate\n"), "{text}");
    assert!(text.ends_with(&format!("the whole log: azci logs {}", guest.code)), "{text}");
}

#[test]
fn a_lost_job_is_a_failure_that_says_it_was_lost() {
    let store = store("wait-lost");
    let lost = job(&store, "sleep 1000", Status::Running, None, 0);
    // its supervisor beat once, long ago
    fs::write(lost.dir.join("alive"), "1").unwrap();
    let (text, code) = answer(&store, &wait_for(vec![lost.clone()], false, None), None, false, Reader::Person);
    assert_eq!(code, 1);
    assert!(text.starts_with(&format!("job {}: lost", lost.code)), "{text}");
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
    let (text, code) = answer(&store, &wait_for(jobs.clone(), false, None), None, false, Reader::Person);
    assert_eq!(code, 3);
    assert!(text.starts_with(&format!("jobs {} {} {} {} {}: 5 failed", jobs[0].code, jobs[1].code, jobs[2].code, jobs[3].code, jobs[4].code)));
    assert_eq!(text.matches("the whole log: azci log").count(), 3);
    assert!(text.contains(&format!("job {} failed\nstep: make part0", jobs[0].code)));
    assert!(text.ends_with(&format!("2 more failed: azci logs {}, azci logs {}", jobs[3].code, jobs[4].code)), "{text}");
}

#[test]
fn a_cancelled_job_is_not_a_failure_with_a_digest_but_not_green() {
    let store = store("wait-cancelled");
    let stopped = job(&store, "sleep 1000", Status::Cancelled, None, 2000);
    let (text, code) = answer(&store, &wait_for(vec![stopped.clone()], false, None), None, false, Reader::Person);
    assert_eq!(code, 130);
    assert_eq!(text, format!("job {}: cancelled, 2.0 s", stopped.code));
}

#[test]
fn the_json_answer_is_one_object_with_the_digest_in_it() {
    let store = store("wait-json");
    let failed = job(&store, "cargo test", Status::Failed, Some(101), 3100);
    log(&failed, 30);
    let busy = job(&store, "sleep 1000", Status::Running, None, 0);
    let (text, code) = answer(&store, &wait_for(vec![failed.clone()], false, None), None, true, Reader::Person);
    assert_eq!(code, 101);
    assert_eq!(text.lines().count(), 1, "one line");
    let value = json_of(&text);
    assert_eq!(value["state"], "failed");
    assert_eq!(value["exit"], 101);
    assert_eq!(value["running"], json!([]));
    let one = &value["jobs"][0];
    assert_eq!(one["id"], failed.code.to_string());
    assert_eq!(one["step"], "cargo test");
    assert_eq!(one["exit"], 101);
    assert_eq!(one["tail"].as_array().unwrap().len(), 20);
    assert_eq!(one["log"], format!("azci logs {}", failed.code));
    // a wait that ran out of time says running, with exit 10
    let outcome = wait_for(vec![busy.clone()], false, Some(Duration::from_millis(150)));
    let (text, code) = answer(&store, &outcome, Some(Duration::from_secs(1)), true, Reader::Person);
    let value = json_of(&text);
    assert_eq!((code, value["state"].as_str(), value["exit"].as_u64()), (10, Some("running"), Some(10)));
    assert_eq!(value["running"], json!([busy.code]));
}

// ---------------------------------------------------------------------------------------------------------------
// watch

#[test]
fn each_change_of_a_job_is_told_once_and_in_order() {
    let mut seen = Seen { what: "cargo test".to_string(), ..Seen::default() };
    assert_eq!(events(&mut seen, &snap(Status::Preparing, None, vec![])), vec![Event::Queued]);
    assert!(events(&mut seen, &snap(Status::Preparing, None, vec![])).is_empty());
    let one = step(1, StepEnd::Passed, Some(0), Some(c(4)), "Build");
    assert_eq!(
        events(&mut seen, &snap(Status::Running, None, vec![one.clone()])),
        vec![Event::Started, Event::Step { number: 1, word: "done", ms: 1200, label: "Build".to_string() }]
    );
    assert!(events(&mut seen, &snap(Status::Running, None, vec![one.clone()])).is_empty());
    // a step that was left out ends in no time and is not worth a line; one that failed is
    let skipped = step(2, StepEnd::Skipped, None, None, "Maybe");
    let failed = step(3, StepEnd::Failed, Some(2), Some(c(5)), "cargo test");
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
    let not_run = step(4, StepEnd::Held, None, None, "Deploy");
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
    let id = c(42).to_string();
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
    .map(|e| render(c(42), e, false))
    .collect();
    assert_eq!(lines[0], format!("{id} queued"));
    assert_eq!(lines[1], format!("{id} started"));
    assert_eq!(lines[2], format!("{id} step 3 done 1.2 s: {}...", "x".repeat(60)));
    assert_eq!(lines[3], format!("{id} failed exit 101 at step 4 \"cargo test\": azci wait {id}"));
    assert_eq!(lines[4], format!("{id} failed exit 2 \"make all\": azci wait {id}"));
    assert_eq!(lines[5], format!("{id} failed lost \"make all\": azci wait {id}"));
    assert_eq!(lines[6], format!("{id} finished passed 69.0 s"));
    assert!(lines.iter().all(|l| l.starts_with(&format!("{id} ")) && l.len() < 120 && !l.contains('\n')));
}

#[test]
fn a_line_of_watch_in_json_is_one_object_with_the_id_and_the_event() {
    let event = Event::Failed { status: Status::Failed, exit: Some(101), step: Some((4, "cargo test".to_string())), what: "x".to_string() };
    let id = c(42).to_string();
    let value = json_of(&render(c(42), &event, true));
    assert_eq!((value["id"].as_str(), value["event"].as_str(), value["exit"].as_i64(), value["step"].as_u64()), (Some(id.as_str()), Some("failed"), Some(101), Some(4)));
    assert_eq!(value["digest"], format!("azci wait {id}"));
    let value = json_of(&render(c(42), &Event::Step { number: 2, word: "done", ms: 5, label: "Fonts".to_string() }, true));
    assert_eq!((value["event"].as_str(), value["n"].as_u64(), value["state"].as_str()), (Some("step"), Some(2), Some("done")));
    for event in [Event::Queued, Event::Started, Event::Finished { status: Status::Passed, ms: 1 }] {
        assert_eq!(json_of(&render(c(7), &event, true))["id"], c(7).to_string());
    }
}

#[test]
fn the_json_lines_keep_the_id_first_and_the_state_of_an_answer_first() {
    let store = store("json-order");
    let failed = job(&store, "cargo test", Status::Failed, Some(101), 3100);
    log(&failed, 3);
    let (text, _) = answer(&store, &wait_for(vec![failed.clone()], false, None), None, true, Reader::Person);
    assert!(text.starts_with(&format!("{{\"state\":\"failed\",\"jobs\":[{{\"id\":\"{}\",\"state\":\"failed\",\"exit\":101", failed.code)), "{text}");
    assert_eq!(render(c(7), &Event::Queued, true), format!("{{\"id\":\"{}\",\"event\":\"queued\"}}", c(7)));
    assert!(render(c(7), &Event::Finished { status: Status::Passed, ms: 1 }, true).starts_with(&format!("{{\"id\":\"{}\",\"event\":\"finished\",\"state\":\"passed\"", c(7))));
    let new = job(&store, "cargo check", Status::Preparing, None, 0);
    assert!(estimate(&store, &new, "here", 1).json().starts_with(&format!("{{\"id\":\"{}\",\"state\":\"queued\",\"node\":\"here\"", new.code)));
}

#[test]
fn a_log_of_one_line_is_called_the_last_line() {
    let store = store("one-line");
    let failed = job(&store, "make", Status::Failed, Some(2), 1000);
    fs::write(failed.log_path(), "make: *** no rule\n").unwrap();
    let (text, _) = answer(&store, &wait_for(vec![failed], false, None), None, false, Reader::Person);
    assert!(text.contains("\nthe last line of its log:\n  make: *** no rule\n"), "{text}");
}

#[test]
fn watching_ends_when_the_jobs_have_ended_and_comes_back_when_the_time_is_out() {
    let store = store("watch");
    let workflow = job(&store, "job build", Status::Passed, Some(0), 5000);
    append_step(&workflow, &step(1, StepEnd::Passed, Some(0), Some(c(2)), "Build")).unwrap();
    append_step(&workflow, &step(2, StepEnd::Skipped, None, None, "Maybe")).unwrap();
    let mut lines = Vec::new();
    let ended = watch_jobs(&[workflow.clone()], false, None, &mut |line: String| lines.push(line));
    assert!(ended);
    let id = workflow.code;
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
    assert_eq!((value["id"].as_str(), value["node"].as_str(), value["over_slots"].as_bool()), (Some(new.code.to_string().as_str()), Some("here"), Some(true)));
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
fn the_help_and_the_skill_tell_an_agent_to_start_a_background_command_and_wait_with_one_call() {
    let wait = crate::help::find(&["wait"]).unwrap();
    let text = crate::help::command_text(wait);
    assert!(text.contains("Start it as a background command; one call answers for the whole job."), "{text}");
    let watch = crate::help::command_text(crate::help::find(&["watch"]).unwrap());
    assert!(watch.contains("Start it as a background command (the Monitor tool of Claude Code does)"), "{watch}");
    assert!(SKILL.contains("as a BACKGROUND command: `azci wait"));
    assert!(SKILL.contains("One `azci wait` answers for the whole job"));
    assert!(SKILL.contains("Exit 10 means the job still runs: call it again"));
    assert!(SKILL.starts_with("---\nname: azci\n"));
    let overview = crate::help::top_text();
    assert!(overview.contains("azci wait CODE"));
    assert!(overview.contains("azci watch CODE"));
    assert!(overview.contains("azci run --and-wait -- '<cmd>'"));
}

#[test]
fn the_skill_is_written_to_a_file_that_is_not_there_and_never_over_one_that_is() {
    let held = store("skill");
    let folder = held.root.clone();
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
    let held = store("skill-word");
    let folder = held.root.clone();
    fs::create_dir_all(&folder).unwrap();
    let file = folder.join("SKILL.md").display().to_string();
    skill("skill", &words(&["claude", "--to", &file])).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), SKILL);
    assert!(skill("skill", &words(&["claude", "--to", &file])).unwrap_err().contains("never replaced"));
    assert!(skill("skill", &[]).unwrap_err().contains("usage: azci skill claude [--to FILE]"));
    assert!(skill("skill", &words(&["cursor"])).unwrap_err().contains("only claude is built"));
    // the old word answers the same, and says its own word in the usage
    assert!(install(&[]).unwrap_err().contains("usage: azci install claude [--to FILE]"));
    assert!(crate::help::top_text().contains("azci skill claude"));
}

// ---------------------------------------------------------------------------------------------------------------
// the hook of `watch`

#[test]
fn watch_takes_a_hook_and_an_allowance_and_wait_takes_neither() {
    let five = c(5).to_string();
    let args = parse_watch(&words(&[&five, "--hook", "my-agent --flag", "--allow", "cancel"])).unwrap();
    assert_eq!((args.ids, args.hook.as_deref(), args.allow), (vec![c(5)], Some("my-agent --flag"), vec!["cancel".to_string()]));
    assert!(parse_watch(&words(&[&five])).unwrap().hook.is_none());
    assert!(parse_watch(&words(&["--allow", "cancel"])).unwrap_err().contains("give --hook too"));
    assert!(parse_watch(&words(&["--hook", "x", "--allow", "rerun"])).unwrap_err().contains("to nothing else"));
    assert!(parse_watch(&words(&["--hook"])).unwrap_err().contains("usage: azci watch"));
    assert!(parse_wait(&words(&[&five, "--hook", "x"])).unwrap_err().contains("wait has no --hook"));
    assert!(parse_wait(&words(&[&five, "--allow", "cancel"])).unwrap_err().contains("wait has no --hook"));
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
            heard.push((job.code, matches!(event, Event::Failed { .. })));
            vec!["hook: look at it".to_string()]
        },
    );
    assert!(ended);
    assert_eq!(heard, [(failed.code, true)]);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[0].contains("failed") && lines[1] == "hook: look at it", "{lines:?}");
}

// ---------------------------------------------------------------------------------------------------------------
// the names of the failed tests

/// The output of `cargo test` for five tests of which two failed; one of them printed a line of its own that looks like a test line.
static LIBTEST_TWO_OF_FIVE: &str = "running 5 tests
test tests::adds ... ok
test tests::parses_empty ... FAILED
test tests::subtracts ... ok
test tests::keeps_order ... ok
test tests::rejects_long ... FAILED

failures:

---- tests::parses_empty stdout ----
thread 'tests::parses_empty' panicked at src/lib.rs:12:5:
assertion `left == right` failed
  left: 1
 right: 0
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace

---- tests::rejects_long stdout ----
thread 'tests::rejects_long' panicked at src/lib.rs:20:9:
test made_up::by_the_test ... FAILED
the input was too long

failures:
    tests::parses_empty
    tests::rejects_long

test result: FAILED. 3 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
";

#[test]
fn the_names_of_the_failed_tests_come_from_the_output_of_libtest_once_and_in_order() {
    let (names, more) = failed_tests(LIBTEST_TWO_OF_FIVE);
    assert_eq!(names, words(&["tests::parses_empty", "tests::rejects_long"]));
    assert_eq!(more, 0);
    // two binaries in one log, a should-panic test and a doc test; a name that comes again is the same name
    let two = "running 2 tests
test a::first ... FAILED
test a::second - should panic ... FAILED

failures:
    a::first
    a::second

test result: FAILED. 0 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

   Doc-tests demo
running 1 test
test src/lib.rs - parse (line 12) ... FAILED

failures:
    src/lib.rs - parse (line 12)

test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.10s
";
    assert_eq!(failed_tests(two), (words(&["a::first", "a::second", "src/lib.rs - parse (line 12)"]), 0));
    // a list with Windows line ends
    let crlf = "failures:\r\n    x::y\r\n\r\ntest result: FAILED. 0 passed; 1 failed\r\n";
    assert_eq!(failed_tests(crlf), (words(&["x::y"]), 0));
}

#[test]
fn sixty_failures_give_forty_names_and_say_how_many_more_there_are() {
    let mut log = String::from("running 60 tests\n");
    for n in 0..60 {
        log.push_str(&format!("test t::case_{n:02} ... FAILED\n"));
    }
    log.push_str("\nfailures:\n");
    for n in 0..60 {
        log.push_str(&format!("    t::case_{n:02}\n"));
    }
    log.push_str("\ntest result: FAILED. 0 passed; 60 failed; 0 ignored\n");
    let (names, more) = failed_tests(&log);
    assert_eq!(names.len(), MOST_FAILED_TESTS);
    assert_eq!((names[0].as_str(), names[39].as_str(), more), ("t::case_00", "t::case_39", 20));
}

#[test]
fn what_a_test_prints_itself_gives_no_name_and_a_log_with_no_libtest_gives_none() {
    // a panic message that says FAILED, and the word in the middle of lines: none of it is a test line
    let own = "running 1 test
test net::connects ... FAILED

failures:

---- net::connects stdout ----
thread 'net::connects' panicked at src/net.rs:3:9:
connection FAILED: the server said test x ... FAILED but this is no test line
test forged::name ... FAILED

failures:
    net::connects

test result: FAILED. 0 passed; 1 failed
";
    assert_eq!(failed_tests(own), (words(&["net::connects"]), 0));
    let words_only = "the build FAILED\nerror: test failed, to rerun pass `-p demo --lib`\nFAILED\nsome test ... FAILED\n";
    assert_eq!(failed_tests(words_only), (Vec::<String>::new(), 0), "a line that does not start with `test ` is not a test");
    assert_eq!(failed_tests(""), (Vec::<String>::new(), 0));
    assert_eq!(failed_tests("make: *** [all] Error 2\n"), (Vec::<String>::new(), 0));
    // a name has no control character and at most 200 bytes
    let wild = format!("test a\u{1b}[31mb\u{7}c{} ... FAILED\ntest \u{1b}\u{7} ... FAILED\n", "x".repeat(300));
    let (names, _) = failed_tests(&wild);
    assert_eq!(names.len(), 1, "a name that is only control characters is no name");
    assert!(names[0].starts_with("a[31mbc") && names[0].len() <= 200 && !names[0].contains(char::is_control), "{:?}", names[0]);
}

#[test]
fn a_failed_job_in_the_json_answer_lists_its_failed_tests_and_how_many_more() {
    let store = store("wait-json-tests");
    let failed = job(&store, "cargo test", Status::Failed, Some(101), 3100);
    fs::write(failed.log_path(), LIBTEST_TWO_OF_FIVE).unwrap();
    let many = job(&store, "cargo test --all", Status::Failed, Some(101), 3100);
    let mut big = String::new();
    for n in 0..45 {
        big.push_str(&format!("test big::case_{n} ... FAILED\n"));
    }
    fs::write(many.log_path(), big).unwrap();
    let plain = job(&store, "make", Status::Failed, Some(2), 100);
    log(&plain, 3);
    let (text, code) = answer(&store, &wait_for(vec![failed.clone(), many.clone(), plain.clone()], false, None), None, true, Reader::Person);
    assert_eq!((code, text.lines().count()), (101, 1), "{text}");
    let value = json_of(&text);
    let jobs = value["jobs"].as_array().unwrap();
    assert_eq!(jobs[0]["failed_tests"], json!(["tests::parses_empty", "tests::rejects_long"]));
    assert_eq!(jobs[0]["failed_tests_more"], 0);
    assert_eq!(jobs[1]["failed_tests"].as_array().unwrap().len(), 40);
    assert_eq!(jobs[1]["failed_tests_more"], 5);
    assert_eq!(jobs[2]["failed_tests"], json!([]));
    assert_eq!(jobs[2]["failed_tests_more"], 0);
    // the fields are the ones of before besides these two; a passed job has neither
    assert_eq!(jobs[0]["step"], "cargo test");
    let passed = job(&store, "true", Status::Passed, Some(0), 100);
    let (text, _) = answer(&store, &wait_for(vec![passed], false, None), None, true, Reader::Person);
    assert!(json_of(&text)["jobs"][0].get("failed_tests").is_none(), "{text}");
}
