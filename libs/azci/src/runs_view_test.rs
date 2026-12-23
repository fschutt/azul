use super::*;
use crate::{
    end::{Agreed, Cause, Left, StepEnd},
    job::{Spec, State},
    scratch::{Held, Scratch},
};

fn store(name: &str) -> Held<Store> {
    let root = Scratch::new(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/azci-tests").join(format!("runs-view-{name}-{}-{}", std::process::id(), crate::clock::now_ns())),
    );
    fs::create_dir_all(root.join("ci")).expect("the folder of the runs");
    Held::new(Store { root: root.to_path_buf() }, root)
}

fn job(store: &Store, command: &str, status: Status, log: &str) -> Job {
    let job = store.create(&Spec { command: command.to_string(), ..Spec::default() }).expect("a job");
    job.write_state(&State { exit: (status == Status::Failed).then_some(2), started_ms: 1_000, ended_ms: 4_000, ..State::new(status) }).expect("its state");
    fs::write(job.log_path(), log).expect("its log");
    job
}

fn new_run(store: &Store) -> (Code, std::path::PathBuf) {
    let (code, dir) = ci_run::new_run(store).expect("a run");
    fs::write(dir.join("run.pid"), "1").expect("its process");
    (code, dir)
}

#[test]
fn a_run_that_goes_shows_the_jobs_that_run_ended_and_wait() {
    let store = store("going");
    let (code, dir) = new_run(&store);
    note_run(&dir, "ci:push", Path::new("/src/shop"), Some("main"), &["build", "test (linux)", "deploy"], Value::Null);
    let built = job(&store, "build", Status::Passed, "ok\n");
    let testing = job(&store, "test", Status::Running, "running 3 tests\n");
    testing.beat();
    fs::write(dir.join("build.code"), built.code.to_string()).unwrap();
    fs::write(dir.join(format!("{}.code", ci_run::slug("test (linux)"))), testing.code.to_string()).unwrap();

    let rows = runs(&store, 20);
    assert_eq!(rows.len(), 1, "the jobs of the run stand in it, not beside it: {rows:?}");
    let run = &rows[0];
    assert_eq!((run.code.as_str(), run.title.as_str(), run.repository.as_str(), run.branch.as_str()), (code.to_string().as_str(), "ci:push", "shop", "main"));
    assert_eq!(run.standing, Standing::Running);
    let jobs: Vec<(&str, Standing)> = run.jobs.iter().map(|j| (j.name.as_str(), j.standing)).collect();
    assert_eq!(jobs, [("build", Standing::Passed), ("test (linux)", Standing::Running), ("deploy", Standing::Waiting)]);
    assert_eq!(run.jobs[2].code, None);
}

#[test]
fn a_run_that_ended_is_read_from_its_summary() {
    let store = store("ended");
    let (_, dir) = new_run(&store);
    let failed = job(&store, "test", Status::Failed, "boom\n");
    let mut summary = end::tests::summary("ci.yml", &[
        ("build", Final::Unchanged(Code::from_value(60).unwrap()), Vec::new()),
        ("test", Final::Failed("step 3 cargo\u{1b}[31m test\nfailed".to_string()), Vec::new()),
        ("publish", Final::Skipped("its `if:` is false".to_string()), Vec::new()),
    ]);
    summary["seconds"] = json!(42);
    for (at, job, node) in [(0, Value::Null, "here"), (1, json!(failed.code.to_string()), "build-1"), (2, json!("../../etc"), "")] {
        (summary["jobs"][at]["job"], summary["jobs"][at]["node"]) = (job, json!(node));
    }
    fs::write(dir.join("run.json"), summary.to_string()).unwrap();
    let run = runs(&store, 20).remove(0);
    assert_eq!((run.standing, run.seconds, run.title.as_str()), (Standing::Failed, 42, "ci:push"));
    assert_eq!(run.jobs[0], JobRow { name: "build".into(), standing: Standing::Unchanged, code: None, node: String::new(), seconds: 3, reason: String::new() });
    assert_eq!((run.jobs[1].node.as_str(), run.jobs[1].reason.as_str()), ("build-1", "step 3 cargo test failed"), "plain text on one line");
    assert_eq!((run.jobs[2].standing, run.jobs[2].code.as_deref()), (Standing::Skipped, None), "a code that is none is no path");
}

#[test]
fn the_window_gets_every_reason_that_the_summary_has() {
    let store = store("reasons");
    let left = |step: &str, agreed: Agreed| Left { number: Some(4), step: step.to_string(), cause: Cause::Publishes, what: "cargo publish".to_string(), agreed };
    let row = |summary: &Value| {
        let (_, dir) = new_run(&store);
        fs::write(dir.join("run.json"), summary.to_string()).unwrap();
        ci_run_row(&store, Code::from_value(1).unwrap(), &dir, SystemTime::now(), SystemTime::now())
    };
    let mut summary = end::tests::summary("ci.yml", &[
        ("release", Final::Partly(vec![left("Publish", Agreed::No)]), Vec::new()),
        ("docs", Final::Passed, vec![left("Upload", Agreed::InAzciJson)]),
        ("scan", Final::LeftOut(Cause::OnlyOnGitHub, "only GitHub runs it".to_string()), Vec::new()),
        ("slow", Final::Passed, Vec::new()),
    ]);
    summary["jobs"][3]["note"] = json!("(second try: box: no answer)");
    summary["jobs"][3]["assumed"] = json!(true);
    summary["closed"] = json!([{"job": "slow", "host": "example.org"}]);
    let run = row(&summary);
    assert_eq!(run.standing, Standing::Partly);
    let said: Vec<(Standing, &str)> = run.jobs.iter().map(|job| (job.standing, job.reason.as_str())).collect();
    assert_eq!(said, [
        (Standing::Partly, "left out: step 4 Publish: cargo publish"),
        (Standing::Passed, "without: step 4 Upload: cargo publish"),
        (Standing::LeftOut, "only GitHub runs it"),
        (Standing::Passed, "(assumed); (second try: box: no answer)"),
    ]);
    assert_eq!(run.notes, ["slow: example.org is closed"]);
    // a workflow that nobody knows of whether it is for this branch, and files that did not arrive, are lines of the run
    let mut summary = end::tests::summary("ci.yml", &[("a", Final::Passed, Vec::new())]);
    summary["left_out"] = end::left_to_json(&[Left { number: None, step: "nightly.yml".to_string(), cause: Cause::BranchUnknown, what: String::new(), agreed: Agreed::No }]);
    summary["missing"] = json!(["the logs did not arrive"]);
    summary["state"] = json!("failed");
    let run = row(&summary);
    assert_eq!((run.standing, run.notes.len()), (Standing::Failed, 2), "{:?}", run.notes);
    // and a summary that says something else than its jobs says why it is not believed
    summary["state"] = json!("passed");
    let run = row(&summary);
    assert_eq!((run.standing, run.notes.len()), (Standing::Lost, 3), "{:?}", run.notes);
}

#[test]
fn a_cancelled_run_and_a_run_whose_process_is_gone_say_so() {
    let store = store("gone");
    let (_, dir) = new_run(&store);
    fs::write(dir.join("cancelled"), "").unwrap();
    assert_eq!(runs(&store, 20)[0].standing, Standing::Cancelled);
    fs::remove_file(dir.join("cancelled")).unwrap();
    let now = SystemTime::now();
    let look = |later: u64| ci_run_row(&store, Code::from_value(1).unwrap(), &dir, now, now + Duration::from_secs(later)).standing;
    assert_eq!(look(1), Standing::Running);
    assert_eq!(look(3600), Standing::Lost, "nothing changed for an hour");
}

#[test]
fn one_command_is_a_run_of_one_job_and_the_guests_of_steps_are_no_runs() {
    let store = store("command");
    let guest = job(&store, "sh step-1.sh", Status::Failed, "the step\n");
    let whole = job(&store, "job test", Status::Failed, "");
    let line = |number, end: StepEnd, code, reason: &str| follow::StepLine { number, end: Some(end), ms: 1200, exit: None, job: code, reason: reason.to_string(), label: format!("step {number}") };
    follow::append_step(&whole, &line(1, StepEnd::Failed, Some(guest.code), "exit 2")).unwrap();
    follow::append_step(&whole, &line(2, StepEnd::Held, None, "")).unwrap();
    follow::append_step(&whole, &line(3, StepEnd::LeftOut(Cause::Publishes), None, "cargo publish")).unwrap();
    let rows = runs(&store, 20);
    assert_eq!(rows.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(), ["job test"]);
    assert_eq!((rows[0].jobs.len(), rows[0].jobs[0].reason.as_str(), rows[0].seconds), (1, "exit 2", 3));
    let steps = steps(&store, &whole.code.to_string());
    let said: Vec<_> = steps.iter().map(|s| (s.number, s.standing, s.reason.as_str())).collect();
    assert_eq!(said, [(1, Standing::Failed, "exit 2"), (2, Standing::Skipped, ""), (3, Standing::LeftOut, "cargo publish")]);
    assert_eq!(log(&store, steps[0].code.as_deref().unwrap(), 100).unwrap(), "the step\n");
}

#[test]
fn a_look_and_a_log_are_capped_and_a_name_that_is_no_code_is_refused() {
    let store = store("caps");
    for i in 0..6 {
        job(&store, &format!("command {i}"), Status::Passed, "0123456789");
    }
    assert_eq!(runs(&store, 4).len(), 4);
    let code = runs(&store, 1)[0].code.clone();
    assert_eq!(log(&store, &code, 4).unwrap(), "6789");
    for odd in ["", "../ci", "no-such-code"] {
        assert!(log(&store, odd, 10).is_err() && stop(&store, odd).is_err() && steps(&store, odd).is_empty(), "{odd}");
    }
}

#[test]
fn a_log_that_was_removed_says_why() {
    let store = store("removed");
    let job = job(&store, "x", Status::Passed, "text");
    job.remove_log("older than 30 days").unwrap();
    let why = log(&store, &job.code.to_string(), 10).unwrap_err();
    assert!(why.contains("older than 30 days"), "{why}");
}

#[test]
fn a_job_on_another_machine_whose_follower_ended_is_looked_at_and_nothing_is_started_for_it() {
    let store = store("follower");
    let job = store.create(&Spec { command: "cargo test".to_string(), ..Spec::default() }).expect("a job");
    job.write_state(&State { started_ms: 1_000, ..State::new(Status::Running) }).expect("its state");
    fs::write(job.log_path(), "so far\n").expect("its log");
    remote::write(&job, &remote::Record { node: "build-1".to_string(), job: Some("k7m-q2xw-9bn".to_string()), ..remote::Record::default() }).expect("the record");
    // the last word of the follower is long ago
    fs::write(job.dir.join("alive"), "1000").expect("its last beat");

    let code = job.code.to_string();
    let row = runs(&store, 5).remove(0);
    assert_eq!((row.standing, row.jobs[0].node.as_str()), (Standing::Lost, "build-1"));
    assert_eq!(log(&store, &code, 100).unwrap(), "so far\n");
    let why = stop(&store, &code).unwrap_err();
    assert!(why.contains("azci cancel"), "{why}");
    assert!(steps(&store, &code).is_empty());

    assert_eq!(fs::read_to_string(job.dir.join("alive")).unwrap(), "1000", "nobody said that it goes on");
    assert!(!job.dir.join("remote.err").exists(), "no program was started");
    assert_eq!(runs(&store, 5)[0].standing, Standing::Lost, "and it was not ended here either");
}
