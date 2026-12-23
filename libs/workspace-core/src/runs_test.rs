use super::*;
use crate::runs_fake::FakeRuns;

const NOW: u64 = 1_800_000_000;

#[test]
fn what_failed_is_shown_first_then_what_runs_then_the_last_that_started() {
    let runs = FakeRuns::sample(NOW).runs(RUNS_SHOWN).unwrap();
    let shown = |code: &str| {
        let run = runs.iter().find(|r| r.code == code).unwrap();
        job_to_show(&run.jobs).map(|i| run.jobs[i].name.clone())
    };
    assert_eq!(shown("k7m-q2xw-9bn").as_deref(), Some("test"), "the one that failed");
    assert_eq!(shown("84a-he6g-uqu").as_deref(), Some("test"), "the one that runs");
    assert_eq!(shown("3k8-syc9-3mq").as_deref(), Some("test"), "the last that started, not the one that was left out");
    assert_eq!(job_to_show(&[]), None);
    let steps = FakeRuns::sample(NOW).steps("p39-cfmb-ge8").unwrap();
    assert_eq!(step_to_show(&steps), Some(2));
    // a step whose time was over failed too
    let step = |state| RunStep { label: "x".to_string(), state, seconds: 1, code: Some("k7m-q2xw-9bn".to_string()), reason: String::new() };
    assert_eq!(step_to_show(&[step(RunState::Passed), step(RunState::TimedOut), step(RunState::Running), step(RunState::Skipped)]), Some(1));
}

#[test]
fn a_stop_ends_what_goes_and_leaves_the_rest_as_it_was() {
    let fake = FakeRuns::sample(NOW);
    fake.stop("84a-he6g-uqu").unwrap();
    let run = fake.runs(RUNS_SHOWN).unwrap().into_iter().find(|r| r.code == "84a-he6g-uqu").unwrap();
    assert_eq!(run.state, RunState::Cancelled);
    assert_eq!(run.jobs.iter().map(|j| j.state).collect::<Vec<_>>(), [RunState::Passed, RunState::Passed, RunState::Cancelled, RunState::Cancelled]);
    fake.stop("k7m-q2xw-9bn").unwrap();
    assert_eq!(fake.runs(RUNS_SHOWN).unwrap().iter().find(|r| r.code == "k7m-q2xw-9bn").unwrap().state, RunState::Failed);
    assert!(fake.stop("no-such-code").is_err());
}

#[test]
fn a_long_log_keeps_its_last_lines_and_a_duration_reads_as_a_clock() {
    let text: String = (0..LOG_LINES + 5).map(|i| format!("line {i}\n")).collect();
    let kept = log_lines(&text);
    assert_eq!((kept.lines().count(), kept.lines().next()), (LOG_LINES, Some("line 5")));
    assert_eq!(log_lines(""), "");
    assert_eq!([clock(5), clock(65), clock(3_727)], ["0:05", "1:05", "1:02:07"]);
}

#[test]
fn every_state_has_words_of_its_own() {
    let keys: std::collections::BTreeSet<String> = RunState::ALL.iter().map(|s| s.label().key).collect();
    assert_eq!(keys.len(), RunState::ALL.len());
    // only two ends are green
    let green: Vec<RunState> = RunState::ALL.into_iter().filter(|state| state.level() == Some(Level::Ok)).collect();
    assert_eq!(green, [RunState::Passed, RunState::Unchanged]);
}
