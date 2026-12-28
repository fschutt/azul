use super::*;
use crate::{
    ci_ask::Halt,
    end::{tests::report, Cause, HadBegun, StepEnd},
    refusal::Refusal,
    scratch::{Held, Scratch},
};

fn store_in(name: &str) -> Held<Store> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-away-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    let root = path.canonicalize().unwrap();
    Held::new(Store { root: root.clone() }, Scratch::new(root))
}

/// A job on another machine whose good answer has arrived: one artifact `out` with one file.
fn arrived(store: &Store) -> AwayRun {
    let job = store.create(&Spec { command: "@azci-ci x".to_string(), ..Spec::default() }).unwrap();
    Parts { src: store.root.join("src"), index: store.root.join("index"), given: Vec::new() }.write(&job).unwrap();
    remote::write(&job, &Record { node: "box".to_string(), job: Some("there".to_string()), ..Record::default() }).unwrap();
    let work = job.work();
    fs::create_dir_all(work.join("art/out")).unwrap();
    fs::write(work.join("art/out/app"), "bytes").unwrap();
    fs::write(job.log_path(), "12345").unwrap();
    let answer = Answer {
        ask: "q".to_string(),
        end: Ended::Code(0),
        report: report(&[("Build", StepEnd::Passed, "exit 0")]),
        artifacts: vec!["out".to_string()],
        files: ci_ask::rows_of(&work.join("art"), 9).unwrap(),
        log_bytes: 5,
        ..Answer::default()
    };
    fs::write(work.join(ci_ask::RESULT), answer.to_text()).unwrap();
    end(&job, Status::Passed, Some(0));
    let art = store.root.join("run/art/build");
    AwayRun { _hold: None, store: store.clone(), job, ask: "q".to_string(), art, dir: store.root.join("run"), id: "build".to_string(), fault: None, revivals: 0, silent_since: None }
}

fn end(job: &Job, status: Status, exit: Option<i32>) {
    job.write_state(&State { exit, started_ms: 1000, ended_ms: 8000, ..State::new(status) }).unwrap();
}

fn answer_with(run: &AwayRun, change: impl FnOnce(&mut Answer)) {
    let file = run.job.work().join(ci_ask::RESULT);
    let mut answer = Answer::parse(&fs::read_to_string(&file).unwrap()).unwrap();
    change(&mut answer);
    fs::write(file, answer.to_text()).unwrap();
}

#[test]
fn a_good_answer_passes_and_its_artifacts_are_where_the_next_jobs_look() {
    let store = store_in("good");
    let mut run = arrived(&store);
    let done = run.poll().unwrap();
    assert_eq!((done.end, done.seconds, done.note.as_str()), (Final::Passed, 7, ""));
    assert_eq!(run.fault(), None);
    assert_eq!(done.job, Some(run.job.code));
    assert_eq!(fs::read_to_string(done.art.unwrap().join("out/app")).unwrap(), "bytes");
}

#[test]
fn a_second_try_replaces_what_the_first_one_left() {
    let store = store_in("second");
    let mut run = arrived(&store);
    fs::create_dir_all(run.art.join("stale")).unwrap();
    assert_eq!(run.poll().unwrap().end, Final::Passed);
    assert!(!run.art.join("stale").exists());
}

#[test]
fn a_failed_job_is_failed_and_its_node_has_no_fault() {
    let store = store_in("failed");
    let mut run = arrived(&store);
    answer_with(&run, |a| {
        a.end = Ended::Code(1);
        a.report = report(&[("Build", StepEnd::Passed, "exit 0"), ("cargo test", StepEnd::Failed, "exit 101")]);
    });
    end(&run.job, Status::Failed, Some(1));
    assert_eq!(run.poll().unwrap().end, Final::Failed("step 2 cargo test: exit 101".to_string()));
    assert_eq!(run.fault(), None);
    // a job that the machine stopped says why, and it is not run again
    let mut run = arrived(&store);
    answer_with(&run, |a| {
        a.end = Ended::Halted(Halt::Full("the disk is full".to_string()));
    });
    end(&run.job, Status::Failed, Some(1));
    assert_eq!(run.poll().unwrap().end, Final::Failed("the disk is full".to_string()));
    assert_eq!(run.fault(), None);
    let mut run = arrived(&store);
    answer_with(&run, |a| a.end = Ended::Halted(Halt::Time("the job ran over 6 hours".to_string())));
    end(&run.job, Status::Failed, Some(1));
    assert_eq!(run.poll().unwrap().end, Final::TimedOut("the job ran over 6 hours".to_string()));
}

#[test]
fn a_job_that_ran_in_part_over_there_is_not_green_here_and_says_what_was_left_out() {
    let store = store_in("partly");
    let mut run = arrived(&store);
    answer_with(&run, |a| {
        a.end = Ended::Code(3);
        a.report = report(&[("Build", StepEnd::Passed, "exit 0"), ("Publish", StepEnd::LeftOut(Cause::Publishes), "")]);
    });
    end(&run.job, Status::Partly, Some(3));
    let done = run.poll().unwrap();
    assert_eq!((done.end.word(), done.end.reason().as_str()), ("partly", "left out: step 2 Publish: curl sends"));
    assert_eq!(run.fault(), None, "the machine did what it was asked");
    assert!(done.art.is_some(), "the files of the other steps are there");
}

/// The ways in which a result gets lost between the two machines. None of them is a pass, and each one says that the node lost the job.
#[test]
fn a_lost_or_broken_result_is_never_a_pass() {
    let store = store_in("lost");
    type Spoil = fn(&AwayRun);
    let ways: [(&str, Spoil); 11] = [
        // a report that does not say 0 makes the answer a failure, and the machine said that the job passed
        ("the answer says 0 and has no report", |r| answer_with(r, |a| a.report = Value::Null)),
        ("the answer says 0 and its report failed", |r| answer_with(r, |a| a.report = report(&[("Test", StepEnd::Failed, "exit 1")]))),
        ("the answer is missing", |r| fs::remove_file(r.job.work().join(ci_ask::RESULT)).unwrap()),
        ("the answer is cut", |r| fs::write(r.job.work().join(ci_ask::RESULT), "{\"v\":2,\"ask\":\"q\"").unwrap()),
        ("the answer of the first try", |r| answer_with(r, |a| a.ask = "first".to_string())),
        ("a file is missing", |r| fs::remove_file(r.job.work().join("art/out/app")).unwrap()),
        ("a file is another", |r| fs::write(r.job.work().join("art/out/app"), "other").unwrap()),
        ("the machine says failed, the answer 0", |r| end(&r.job, Status::Failed, Some(1))),
        ("the machine stopped reporting", |r| end(&r.job, Status::Lost, None)),
        ("the machine stopped the job", |r| end(&r.job, Status::Cancelled, None)),
        ("the machine has no record of it", |r| {
            note_fault(&r.job, &Fault::Lost("no record of the job".to_string()));
            end(&r.job, Status::Lost, None);
        }),
    ];
    for (what, spoil) in ways {
        let mut run = arrived(&store);
        spoil(&run);
        let done = run.poll().unwrap_or_else(|| panic!("{what}: the end is seen"));
        assert_ne!(done.end, Final::Passed, "{what}");
        assert!(matches!(run.fault(), Some(Fault::Lost(why)) if why.contains(&run.job.code.text())), "{what}: {:?}", run.fault());
        assert!(run.job.cancel_requested(), "{what}: what may still run there is stopped");
        assert_ne!(run.job.state().status, Status::Passed, "{what}: azci wait CODE must not say passed");
    }
}

/// The machine is named with its last contact, also when somebody else reads the folder later, and a word that nobody knows never lets the job start again.
#[test]
fn a_machine_that_stopped_answering_is_an_end_of_its_own() {
    let store = store_in("silent");
    let mut run = arrived(&store);
    let silent = Fault::StoppedAnswering(Silent { machine: "the box".to_string(), last_ms: Some(1_766_520_000_000), began: HadBegun::Yes, why: "no route".to_string() });
    note_fault(&run.job, &silent);
    end(&run.job, Status::Lost, None);
    let done = run.poll().unwrap();
    assert_ne!(done.end, Final::Passed);
    assert_eq!(done.job, Some(run.job.code), "the person finds the job by its code");
    assert_eq!(run.fault(), Some(silent.clone()));
    assert!(silent.text().starts_with("the box stopped answering, its last contact was at 2025-12-23T20:00:00Z (no route). The job had begun there"), "{}", silent.text());
    for word in ["stopped-answering", "stopped-answering soon box", "something-new box"] {
        fs::write(run.job.dir.join("fault"), word).unwrap();
        let Some(Fault::StoppedAnswering(silent)) = fault_of(&run.job) else { panic!("{word}") };
        assert_eq!((silent.machine.as_str(), silent.last_ms, silent.began), ("box", None, HadBegun::NotKnown), "{word}");
    }
}

#[test]
fn an_answer_that_says_0_with_a_report_that_does_not_is_failed() {
    let store = store_in("badreport");
    // the machine says failed too: it judged the same answer
    for (report, says) in [(Value::Null, "azci job ended with exit 0: 12345"), (report(&[("Test", StepEnd::Failed, "exit 1")]), "azci job ended with exit 0, and its report says \"failed\"")] {
        let mut run = arrived(&store);
        answer_with(&run, |a| a.report = report.clone());
        end(&run.job, Status::Failed, Some(1));
        assert_eq!(run.poll().unwrap().end, Final::Failed(says.to_string()), "{report}");
        assert_eq!(run.job.state().status, Status::Failed, "azci wait CODE says the same");
    }
}

#[test]
fn a_job_that_was_turned_away_goes_elsewhere_and_one_that_runs_has_no_end() {
    let store = store_in("turned");
    let mut run = arrived(&store);
    run.job.write_state(&State::new(Status::Running)).unwrap();
    run.job.beat();
    assert!(run.poll().is_none());
    note_fault(&run.job, &Fault::TurnedAway("the box runs 4 jobs already".to_string()));
    end(&run.job, Status::Failed, Some(127));
    assert!(run.poll().is_some_and(|done| done.job.is_none()));
    assert!(!run.job.dir.exists(), "it is no failed job of this machine");
    assert_eq!(run.fault(), Some(Fault::TurnedAway("the box runs 4 jobs already".to_string())));
}

#[test]
fn a_log_that_is_shorter_than_there_is_said() {
    let store = store_in("shortlog");
    let mut run = arrived(&store);
    answer_with(&run, |a| a.log_bytes = 900);
    let done = run.poll().unwrap();
    assert_eq!(done.end, Final::Passed, "the result is whole");
    assert_eq!(done.note, "(the log has 5 of 900 bytes)");
}

#[test]
fn a_member_takes_jobs_while_it_answers_and_runs_the_same_build() {
    let member = Member::new("box");
    assert!(member.fits().is_ok() && member.open().unwrap_err().contains("not answered yet"));
    let good = Facts { seen: Some(Instant::now()), protocol: ci_ask::PROTOCOL, engine: ci_cache::engine_mark(), slots: 4, ..Facts::default() };
    member.set(good.clone());
    assert!(member.fits().is_ok() && member.open().is_ok());
    member.set(Facts { closed: "its disk is low".to_string(), ..good.clone() });
    assert_eq!(member.open(), Err("its disk is low".to_string()));
    member.set(Facts { protocol: 0, ..good.clone() });
    assert!(member.fits().is_err());
    member.set(Facts { engine: "azci 0.0.1".to_string(), ..good.clone() });
    assert!(member.fits().is_err());
    member.set(Facts { takes: Takes::None(Refusal::Agent), ..good.clone() });
    assert_eq!(member.fits(), Err(NotHere::Refused(Refusal::Agent)));
    if let Some(old) = Instant::now().checked_sub(FRESH * 2) {
        member.set(Facts { seen: Some(old), ..good });
        member.silent("timed out".to_string());
        assert_eq!(member.open(), Err("it does not answer (timed out)".to_string()));
    }
}

#[test]
fn the_ref_of_a_run_goes_along_in_full_and_an_unknown_one_is_not_guessed() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let of = |at: Option<&RunRef>| variables_of(root, Some("push"), at);
    let tag = RunRef::parse("refs/tags/v1").unwrap();
    let sent = of(Some(&tag));
    for pair in [("GITHUB_REF", "refs/tags/v1"), ("GITHUB_REF_NAME", "v1"), ("GITHUB_REF_TYPE", "tag"), ("GITHUB_EVENT_NAME", "push")] {
        assert_eq!(sent.iter().filter(|(name, _)| name == pair.0).map(|(_, value)| value.as_str()).collect::<Vec<_>>(), [pair.1]);
    }
    assert!(!of(None).iter().any(|(name, _)| ci_ref::VARIABLES.contains(&name.as_str())), "the branch of this checkout is not the ref of the run");
    // what is sent is what the other machine takes, with the action of a pull request
    let pull = RunRef::parse("refs/pull/7/merge").unwrap().between(Some("main"), Some("topic")).unwrap().doing("opened").unwrap();
    let ask = Ask { run: "r".to_string(), file: "w.yml".to_string(), key: "a".to_string(), id: "a".to_string(), variables: of(Some(&pull)), ..Ask::default() };
    let read = Ask::parse(&ask.to_command()).unwrap();
    assert_eq!(crate::ci_ref::given(&|name| read.variables.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone())), Some(pull));
}

#[test]
fn a_member_reports_its_processor_its_load_and_why_it_takes_no_job() {
    let member = Member::new("box");
    assert_eq!(member.report(), None, "it has not answered");
    let good = Facts {
        seen: Some(Instant::now()),
        protocol: ci_ask::PROTOCOL,
        engine: ci_cache::engine_mark(),
        slots: 4,
        busy: 2,
        load: 0.25,
        report: Some(NodeReport::new("", Os::Linux, Arch::Arm64, 8)),
        ..Facts::default()
    };
    member.set(good.clone());
    let report = member.report().unwrap();
    assert_eq!((report.name.as_str(), report.arch, report.jobs_at_once, report.pressure, report.state), ("box", Arch::Arm64, Some(4), 750, plan::State::Open));
    member.set(Facts { closed: "its disk is low".to_string(), ..good });
    assert_eq!(member.report().unwrap().state, plan::State::Refuses("its disk is low".to_string()));
}
