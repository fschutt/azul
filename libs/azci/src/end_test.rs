//! Every end, and what every reader makes of it. The two samples at the top are used by the tests of the readers too: a report and a summary that
//! are whole, so that no test writes one by hand.

use super::*;

/// A step of a report.
pub fn step(number: usize, label: &str, end: StepEnd, reason: &str) -> Value {
    json!({"n": number, "label": label, "state": end.tag(), "reason": reason})
}

fn left_at(number: usize, label: &str, cause: Cause, agreed: Agreed) -> Left {
    Left { number: Some(number), step: label.to_string(), cause, what: "curl sends".to_string(), agreed }
}

/// The report of `azci job --json` with these steps, as a job writes it.
pub fn report(steps: &[(&str, StepEnd, &str)]) -> Value {
    report_with(steps, Agreed::No)
}

/// [`report`] with what azci.json says about the steps that were left out.
pub fn report_with(steps: &[(&str, StepEnd, &str)], agreed: Agreed) -> Value {
    let ends: Vec<(usize, &str, StepEnd)> = steps.iter().enumerate().map(|(at, (label, end, _))| (at + 1, *label, *end)).collect();
    let left: Vec<Left> = ends.iter().filter_map(|(number, label, end)| if let StepEnd::LeftOut(cause) = end { Some(left_at(*number, label, *cause, agreed)) } else { None }).collect();
    let verdict = judge(ends.iter().map(|(number, label, end)| end.part(|cause| left_at(*number, label, cause, agreed))));
    let mut report = json!({
        "result": verdict.word(),
        "exit": verdict.exit_code(),
        "steps": steps.iter().enumerate().map(|(at, (label, end, reason))| step(at + 1, label, *end, reason)).collect::<Vec<_>>(),
        "left_out": left_to_json(&left),
        "caches": [],
    });
    Basis::default().put_into(&mut report);
    report
}

/// The summary of a run with these jobs, all of the file `file`.
pub fn summary(file: &str, jobs: &[(&str, Final, Vec<Left>)]) -> Value {
    let verdict = judge(jobs.iter().flat_map(|(id, end, without)| end.parts(id, without)));
    let rows: Vec<Value> = jobs
        .iter()
        .map(|(id, end, without)| {
            let mut row = json!({"id": id, "key": id, "file": file, "seconds": 3, "job": null, "node": "here", "note": "", "cache": ""});
            end.put_into(&mut row, without);
            Basis::default().put_into(&mut row);
            row
        })
        .collect();
    json!({"v": 2, "run": "aaaa-aaaa-aaaa", "event": "ci:push", "state": verdict.word(), "exit": verdict.exit_code(), "left_out": [], "missing": [], "seconds": 3, "jobs": rows})
}

fn some_left(cause: Cause) -> Left {
    left_at(4, "Publish", cause, Agreed::No)
}

/// What each end of a step means for each reader: the word, whether it ran, whether it is a failure for the next step, whether `continue-on-error`
/// lets it pass, whether it is a blocker, `steps.X.outcome`, where it stands, and the exit code of a job that has only this step.
#[test]
fn every_end_of_a_step_has_one_meaning_for_every_reader() {
    type Row = (StepEnd, &'static str, bool, bool, bool, bool, Option<Outcome>, Standing, u8);
    let rows: [Row; 20] = [
        (StepEnd::Passed, "passed", true, false, false, false, Some(Outcome::Success), Standing::Passed, 0),
        (StepEnd::Failed, "failed", true, true, true, true, Some(Outcome::Failure), Standing::Failed, 1),
        (StepEnd::LetPass, "failed, let pass", true, false, false, true, Some(Outcome::Failure), Standing::Failed, 0),
        (StepEnd::NoResult, "no result", true, true, false, true, Some(Outcome::Failure), Standing::Failed, 1),
        (StepEnd::TimedOut, "timed out", true, true, true, true, Some(Outcome::Failure), Standing::TimedOut, 1),
        (StepEnd::OutOfMemory, "out of memory", true, true, false, true, Some(Outcome::Failure), Standing::Failed, 1),
        (StepEnd::OutOfMemoryTogether, "out of memory together", true, true, false, true, Some(Outcome::Failure), Standing::Failed, 1),
        (StepEnd::OutOfMemoryOfMachine, "machine out of memory", true, true, false, true, Some(Outcome::Failure), Standing::Failed, 1),
        (StepEnd::DiskFull, "disk full", true, true, false, true, Some(Outcome::Failure), Standing::Failed, 1),
        (StepEnd::OverLimit, "over its limit", true, true, false, true, Some(Outcome::Failure), Standing::Failed, 1),
        (StepEnd::JobTimedOut, "job timed out", true, true, false, true, Some(Outcome::Cancelled), Standing::TimedOut, 1),
        (StepEnd::Cancelled, "cancelled", true, true, false, true, Some(Outcome::Cancelled), Standing::Cancelled, 130),
        (StepEnd::Assumed, "assumed", false, false, false, false, Some(Outcome::Success), Standing::Passed, 0),
        (StepEnd::Provided, "provided", false, false, false, false, Some(Outcome::Success), Standing::Passed, 0),
        (StepEnd::Collected, "collected", false, false, false, false, Some(Outcome::Success), Standing::Passed, 0),
        (StepEnd::Skipped, "skipped", false, false, false, false, Some(Outcome::Skipped), Standing::Skipped, 0),
        (StepEnd::Held, "not run", false, false, false, false, Some(Outcome::Skipped), Standing::Skipped, 0),
        (StepEnd::NotReached, "not reached", false, false, false, false, None, Standing::Blocked, 3),
        (StepEnd::CouldNotRun, "could not run", false, false, false, true, None, Standing::Blocked, 3),
        // one row for every cause: none of them may ever be better than the others
        (StepEnd::LeftOut(Cause::Publishes), "left out", false, false, false, false, None, Standing::LeftOut, 3),
    ];
    let mut told = 0;
    for end in StepEnd::all() {
        let same = |row: &&Row| row.0 == end || matches!((row.0, end), (StepEnd::LeftOut(_), StepEnd::LeftOut(_)));
        let row = rows.iter().find(same).unwrap_or_else(|| panic!("{end:?} is not in the table"));
        let verdict = judge([end.part(some_left)]);
        let seen: Row = (row.0, end.word(), end.has_run(), end.is_failure(), end.may_be_let_pass(), end.is_a_blocker(), end.outcome(), end.standing(), verdict.exit_code());
        assert_eq!(seen, *row, "{end:?}");
        assert_eq!(StepEnd::of_tag(&end.tag()), Some(end), "the tag of {end:?} goes there and back");
        // only an end that is good by itself makes the job good
        assert_eq!(verdict.exit_code() == 0, matches!(verdict, Verdict::Passed { .. }), "{end:?}");
        told += 1;
    }
    assert_eq!(told, rows.len() - 1 + Cause::ALL.len(), "every end is in the table once");
    assert_eq!(StepEnd::of_tag("fine"), None, "a word that is not known is no end");
    assert_eq!(StepEnd::of_tag("left out"), None, "without its cause it is none either");
}

/// What the verdict of a job or of a run means: its word, the exit code, the mark beside the commit, the answer of the API, `needs.X.result`, whether
/// its files are whole.
#[test]
fn every_verdict_has_one_meaning_for_every_reader() {
    type Row = (Verdict, &'static str, u8, Mark, &'static str, Option<Outcome>, bool, Status);
    let rows: [Row; 9] = [
        (Verdict::Passed { without: Vec::new() }, "passed", 0, Mark::Success, "success", Some(Outcome::Success), true, Status::Passed),
        (Verdict::Passed { without: vec![some_left(Cause::Publishes)] }, "passed", 0, Mark::Success, "success", Some(Outcome::Success), true, Status::Passed),
        (Verdict::Partly(vec![some_left(Cause::Publishes)]), "partly", 3, Mark::Error, "failure", None, true, Status::Partly),
        (Verdict::Partly(vec![some_left(Cause::NotSupported)]), "partly", 3, Mark::Error, "failure", None, false, Status::Partly),
        (Verdict::Failed, "failed", 1, Mark::Failure, "failure", Some(Outcome::Failure), false, Status::Failed),
        (Verdict::TimedOut, "timed out", 1, Mark::Failure, "timed_out", Some(Outcome::Cancelled), false, Status::Failed),
        (Verdict::NotRun, "blocked", 3, Mark::Error, "failure", None, false, Status::Failed),
        (Verdict::Cancelled, "cancelled", 130, Mark::Error, "cancelled", Some(Outcome::Cancelled), false, Status::Cancelled),
        (Verdict::Lost, "lost", 1, Mark::Error, "failure", None, false, Status::Lost),
    ];
    for (verdict, word, exit, mark, answer, result, files, status) in rows {
        assert_eq!((verdict.word(), verdict.exit_code(), verdict.mark()), (word, exit, mark), "{verdict:?}");
        assert_eq!(verdict.standing().answer(), ("completed", Some(answer)), "{verdict:?}");
        assert_eq!((verdict.result(), verdict.keeps_files(), verdict.status()), (result, files, status), "{verdict:?}");
        // green is one thing, and every reader says it together
        let green = [verdict.exit_code() == 0, verdict.mark() == Mark::Success, answer == "success", verdict.result() == Some(Outcome::Success), verdict.status() == Status::Passed];
        assert!(green.iter().all(|one| *one == green[0]), "{verdict:?}: {green:?}");
    }
    let without = Verdict::Passed { without: vec![some_left(Cause::Publishes)] };
    assert_eq!(without.text(), "passed without: step 4 Publish: curl sends");
    assert_eq!(Verdict::Partly(without.left().to_vec()).text(), "partly, left out: step 4 Publish: curl sends");
}

fn code() -> Code {
    Code::from_value(214).expect("a code")
}

/// Every end of a job of a run, with what it means for the run and for the job that needs it.
#[test]
fn every_end_of_a_job_has_one_meaning_for_every_reader() {
    let why = || "why".to_string();
    // the end, the exit code of a run of this job, whether the next job starts, how a job that needs it ends else, whether it has a log
    let silent = |last_ms, began| Final::StoppedAnswering(Silent { machine: "box".to_string(), last_ms, began, why: why() });
    let rows: [(Final, u8, bool, &str, bool); 12] = [
        (Final::Passed, 0, true, "blocked", true),
        (Final::Partly(vec![some_left(Cause::NotSupported)]), 3, true, "blocked", true),
        (Final::Failed(why()), 1, false, "skipped", true),
        (Final::TimedOut(why()), 1, false, "skipped", true),
        (Final::Cancelled, 130, false, "skipped", true),
        (Final::Lost(why()), 1, false, "skipped", true),
        (silent(Some(1_766_000_000_000), HadBegun::Yes), 1, false, "skipped", true),
        (silent(None, HadBegun::NotKnown), 1, false, "skipped", true),
        (Final::Skipped(why()), 0, false, "skipped", false),
        (Final::LeftOut(Cause::OnlyOnGitHub, why()), 3, false, "left out", false),
        (Final::Blocked(why()), 3, false, "blocked", false),
        (Final::Unchanged(code()), 0, true, "blocked", false),
    ];
    for (end, exit, starts, next, log) in &rows {
        assert_eq!(judge(end.parts("a", &[])).exit_code(), *exit, "{end:?}");
        assert_eq!((end.starts_the_next(), end.of_the_next(why()).word(), end.has_a_log()), (*starts, *next, *log), "{end:?}");
        assert_eq!(end.may_be_remembered(), *end == Final::Passed, "{end:?}: only a pass is given instead of a run");
        // through the row of the summary and back
        let mut row = json!({});
        end.put_into(&mut row, &[]);
        assert_eq!(Final::of_row(&row).expect("a row"), (end.clone(), Vec::new()));
        assert!(end.standing().is_final());
    }
    for at in Standing::ALL {
        // a job that was lost, and two of a machine that stopped answering
        let ends = if at == Standing::Lost { 3 } else { usize::from(at.is_final()) };
        assert_eq!(rows.iter().filter(|row| row.0.standing() == at).count(), ends, "{at:?}");
        assert_eq!(Standing::of_word(at.word()), Some(at));
    }
    assert_eq!(Standing::named("fine"), Standing::Lost, "a word that is not known says nothing");
}

#[test]
fn the_worst_part_decides_and_nothing_at_all_is_no_pass() {
    let left = || Part::LeftOut(some_left(Cause::Publishes));
    let word = |parts: Vec<Part>| judge(parts).word();
    assert_eq!(word(Vec::new()), "blocked", "a job without a step is not green");
    assert_eq!(word(vec![Part::Skipped]), "passed", "a job whose steps are all skipped is a success on GitHub");
    assert_eq!(word(vec![Part::Passed, left(), Part::Passed]), "partly");
    // from the best to the worst: each is hidden by all behind it
    let order = [Part::Passed, left(), Part::NotRun, Part::Lost, Part::TimedOut, Part::Failed, Part::Cancelled];
    let words = ["passed", "partly", "blocked", "lost", "timed out", "failed", "cancelled"];
    for at in 0..order.len() {
        assert_eq!(word(order[..=at].to_vec()), words[at]);
        assert_eq!(word(order[..=at].iter().rev().cloned().collect()), words[at], "the order of the steps does not matter");
    }
}

#[test]
fn only_a_step_that_sends_something_out_can_be_agreed_and_all_of_them_have_to_be() {
    let named = vec!["Publish".to_string()];
    for cause in Cause::ALL {
        let mut left = some_left(cause);
        left.agree(&named);
        assert_eq!(left.agreed == Agreed::InAzciJson, cause.only_sends(), "{cause:?}");
        assert_eq!(judge([Part::Passed, Part::LeftOut(left)]).exit_code(), if cause.only_sends() { 0 } else { LEFT_OUT_EXIT }, "{cause:?}");
        assert_eq!(Cause::named(cause.word()), Some(cause));
        assert!(!cause.sentence().is_empty());
    }
    let mut other = left_at(5, "Upload", Cause::Publishes, Agreed::No);
    other.agree(&named);
    assert_eq!(other.agreed, Agreed::No, "azci.json does not name it");
    for mut told in [left_at(5, "Upload", Cause::Publishes, Agreed::InAzciJson), left_at(4, "Publish", Cause::IfUnknown, Agreed::InAzciJson)] {
        told.agree(&named);
        assert_eq!(told.agreed, Agreed::No, "the machine that ran the job says so, and azci.json does not: {told:?}");
    }
    let agreed = left_at(4, "Publish", Cause::Publishes, Agreed::InAzciJson);
    assert_eq!(judge([Part::LeftOut(agreed.clone()), Part::LeftOut(other)]).word(), "partly", "one that is not named is enough");
    // the job of a run is judged again when azci.json is read: only a job that ran can change
    let (end, without) = Final::Partly(vec![some_left(Cause::Publishes)]).judged_again(Vec::new(), |left| left.iter_mut().for_each(|one| one.agree(&named)));
    assert_eq!((end, without), (Final::Passed, vec![agreed.clone()]));
    let (end, _) = Final::Passed.judged_again(vec![agreed], |left| left[0].agreed = Agreed::No);
    assert_eq!(end.word(), "partly");
    let (end, _) = Final::Failed("x".to_string()).judged_again(Vec::new(), |_| panic!("a failed job is not looked at"));
    assert_eq!(end.word(), "failed");
}

#[test]
fn a_report_is_judged_again_and_one_that_says_another_thing_says_nothing() {
    let build = ("Build", StepEnd::Passed, "exit 0");
    let publish = ("Publish", StepEnd::LeftOut(Cause::Publishes), "it publishes");
    let whole = report(&[build, publish]);
    assert_eq!(of_report(&whole).expect("a verdict").word(), "partly");
    assert_eq!(of_job(Some(3), &whole).end.word(), "partly");
    let agreed = of_job(Some(0), &report_with(&[build, publish], Agreed::InAzciJson));
    assert_eq!((agreed.end, agreed.without.len()), (Final::Passed, 1));
    let good = report(&[build]);
    assert_eq!(of_job(Some(0), &good).end, Final::Passed);
    let failed = report(&[build, ("Test", StepEnd::Failed, "exit 2")]);
    assert_eq!(of_job(Some(1), &failed).end, Final::Failed("step 2 Test: exit 2".to_string()));
    let full = report(&[("Test", StepEnd::OutOfMemory, &Full::Memory(4096).text())]);
    assert_eq!(of_job(Some(1), &full).end, Final::Failed("step 1 Test: it used more than 4 GB of memory and was ended".to_string()));
    assert_eq!(of_job(Some(130), &Value::Null).end, Final::Cancelled, "one that was cancelled may have no report");

    let bent = |change: fn(&mut Value)| {
        let mut report = report(&[("Build", StepEnd::Passed, ""), ("Publish", StepEnd::LeftOut(Cause::Publishes), "")]);
        change(&mut report);
        report
    };
    let bad: [(&str, Option<i32>, Value); 13] = [
        ("no report", Some(0), Value::Null),
        ("a report without steps", Some(0), json!({"result": "passed"})),
        ("no step at all", Some(0), json!({"result": "passed", "steps": [], "left_out": []})),
        ("the report of a failure with exit 0", Some(0), failed.clone()),
        ("the report of a pass with exit 1", Some(1), good.clone()),
        ("a pass that a signal ended", None, good.clone()),
        ("the exit code of a pass for one that left out", Some(0), whole.clone()),
        ("another word than its steps", Some(0), bent(|report| report["result"] = json!("passed"))),
        ("a state that is not known", Some(3), bent(|report| report["steps"][0]["state"] = json!("fine"))),
        ("a step without a state", Some(3), bent(|report| report["steps"][0]["state"] = Value::Null)),
        ("no list of what was left out", Some(3), bent(|report| report["left_out"] = Value::Null)),
        ("a list that lacks the step", Some(3), bent(|report| report["left_out"] = json!([]))),
        ("no word on what it rests on", Some(3), bent(|report| report["approximated"] = Value::Null)),
    ];
    for (what, exit, report) in bad {
        let judged = of_job(exit, &report);
        assert!(matches!(judged.end, Final::Failed(_)), "{what}: {:?}", judged.end);
        assert!(judged.end.reason().starts_with("azci job ended with "), "{what}: {}", judged.end.reason());
    }
}

#[test]
fn a_summary_is_judged_again_and_one_that_says_another_thing_says_nothing() {
    let jobs = || vec![("build", Final::Passed, Vec::new()), ("test", Final::Partly(vec![some_left(Cause::NoAnswerHere)]), Vec::new())];
    let whole = summary("ci.yml", &jobs());
    assert_eq!(of_run(&whole).expect("a verdict").exit_code(), LEFT_OUT_EXIT);
    let bent = |change: fn(&mut Value)| {
        let mut document = summary("ci.yml", &jobs());
        change(&mut document);
        of_run(&document)
    };
    assert!(bent(|document| document["state"] = json!("passed")).is_err(), "another word than its jobs");
    assert!(bent(|document| document["state"] = Value::Null).is_err());
    assert!(bent(|document| document["jobs"] = Value::Null).is_err());
    assert!(bent(|document| document["missing"] = Value::Null).is_err());
    assert!(bent(|document| document["left_out"] = Value::Null).is_err());
    assert!(bent(|document| document["jobs"][1]["left_out"] = Value::Null).is_err());
    assert!(bent(|document| document["jobs"][0]["state"] = json!("running")).is_err(), "a job that still runs has no end");
    assert!(bent(|document| document["jobs"][0]["state"] = json!("fine")).is_err());
    // files that were asked for and did not arrive make the run red
    let mut missing = summary("ci.yml", &[("build", Final::Passed, Vec::new())]);
    missing["missing"] = json!(["the logs did not arrive"]);
    assert!(of_run(&missing).is_err(), "a summary that says passed and misses files says two things");
    missing["state"] = json!("failed");
    assert_eq!(of_run(&missing).expect("a verdict").exit_code(), 1);
    // what is no job of the run counts too
    let mut open = summary("ci.yml", &[("build", Final::Passed, Vec::new())]);
    open["left_out"] = left_to_json(&[Left { number: None, step: "nightly.yml".to_string(), cause: Cause::BranchUnknown, what: String::new(), agreed: Agreed::No }]);
    assert!(of_run(&open).is_err());
    open["state"] = json!("partly");
    assert_eq!(of_run(&open).expect("a verdict").exit_code(), LEFT_OUT_EXIT);
}

#[test]
fn what_was_used_up_goes_through_a_file_and_a_word_that_is_not_known_is_none() {
    for full in [Full::Memory(4096), Full::MemoryTogether(13926), Full::MemoryOfMachine, Full::Disk] {
        assert_eq!(Full::of_tag(&full.tag()), Some(full));
        assert!(full.end().is_failure() && !full.end().may_be_let_pass(), "{full:?}");
    }
    for tag in ["", "memory", "memory x", "memory-together", "swap 1", "disk 3"] {
        assert_eq!(Full::of_tag(tag), None, "{tag:?}");
    }
}

/// The files of azci that may write a result word of their own, with the reason. A word in any other file is a second opinion about an end.
const MAY_SAY: [(&str, &str); 8] = [
    ("job.rs", "the state of a job of the store, from which `Verdict::status` comes"),
    ("talk.rs", "the state of a job of the store on another machine, as it goes over the wire"),
    ("ci_remote.rs", "the note beside a job about the line to its machine"),
    ("lost.rs", "why a machine stopped to answer"),
    ("jobhook.rs", "the name of an event for a hook"),
    ("plan.rs", "the key of a list of numbers"),
    ("firewall.rs", "the level of the firewall of the machine"),
    ("ghwatch.rs", "the words of GitHub for a run of GitHub"),
];

/// The words that only azci has for an end. `passed`, `failed`, `skipped` and `cancelled` are words of GitHub, of compilers and of tests as well,
/// so they stand in more places.
const WORDS: [&str; 17] = [
    "partly", "timed out", "left out", "blocked", "lost", "unchanged", "no result", "failed, let pass", "not run", "not reached", "could not run", "job timed out", "out of memory",
    "out of memory together", "machine out of memory", "disk full", "waiting",
];

fn sources(folder: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(folder).expect("the sources").flatten() {
        let path = entry.path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|end| end == "rs") {
            found.push(path);
        }
    }
}

#[test]
fn the_words_of_the_ends_stand_in_one_file() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    sources(&root, &mut files);
    let name = |path: &std::path::Path| path.file_name().and_then(|name| name.to_str()).unwrap_or("").to_string();
    let files: Vec<_> = files.into_iter().filter(|path| !name(path).ends_with("_test.rs") && name(path) != "end.rs").collect();
    assert!(files.len() > 150, "only {} files were read", files.len());
    let mut second = Vec::new();
    for path in &files {
        if MAY_SAY.iter().any(|(file, _)| *file == name(path)) {
            continue;
        }
        let text = std::fs::read_to_string(path).expect("a source");
        for (at, line) in text.lines().enumerate().filter(|(_, line)| !line.trim_start().starts_with("//")) {
            if let Some(word) = WORDS.iter().find(|word| line.contains(&format!("\"{word}\""))) {
                second.push(format!("{}:{}: {word:?}", path.display(), at + 1));
            }
        }
    }
    assert!(second.is_empty(), "these lines have a word of their own for an end; ask end.rs for it:\n{}", second.join("\n"));
}
