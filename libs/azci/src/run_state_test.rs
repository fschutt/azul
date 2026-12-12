use super::*;

fn ran(ok: bool) -> StepRun {
    StepRun { ran: Some(ok), ..StepRun::default() }
}

fn with(mut step: StepRun, id: &str, keeps: Keeps) -> StepRun {
    step.used.push(Used { id: id.to_string(), keeps });
    step
}

#[test]
fn a_step_that_ran_is_a_pass_or_a_fail() {
    assert_eq!(decide(&ran(true), Mode::BestEffort), (StepResult::Pass, None));
    assert_eq!(decide(&ran(false), Mode::BestEffort), (StepResult::Fail, None));
}

#[test]
fn a_same_workaround_makes_it_a_plain_pass_or_fail() {
    let step = with(ran(true), "rustc-wrapper-cache", Keeps::Same);
    assert_eq!(decide(&step, Mode::BestEffort).0, StepResult::Pass);
    assert_eq!(decide(&step, Mode::Strict).0, StepResult::Pass);
    let step = with(ran(false), "rustc-wrapper-cache", Keeps::Same);
    assert_eq!(decide(&step, Mode::BestEffort).0, StepResult::Fail);
}

#[test]
fn an_approximate_workaround_is_a_pass_approximated_or_in_strict_a_fail() {
    let step = with(with(ran(true), "a", Keeps::Same), "b", Keeps::Approximate);
    let (result, why) = decide(&step, Mode::BestEffort);
    assert_eq!(result, StepResult::PassApproximated);
    assert_eq!(why.as_deref(), Some("approximated by b"));
    let (result, why) = decide(&step, Mode::Strict);
    assert_eq!(result, StepResult::Fail);
    assert!(why.unwrap().contains("--strict"));
    assert_eq!(decide(&with(ran(false), "b", Keeps::Approximate), Mode::BestEffort).0, StepResult::Fail, "a failure is not softened");
}

#[test]
fn a_step_that_could_not_run_is_not_run_never_a_pass() {
    let (result, why) = decide(&StepRun::default(), Mode::BestEffort);
    assert_eq!(result, StepResult::NotRun);
    assert_eq!(why.as_deref(), Some("there is no way to run it"));
    let step = StepRun { no_way: Some("no tool for cobol".to_string()), ..StepRun::default() };
    assert_eq!(decide(&step, Mode::BestEffort).1.as_deref(), Some("no tool for cobol"));
    let blocked = StepRun { blocked_by: vec!["rustc-readonly-check".to_string()], ran: Some(true), ..StepRun::default() };
    let (result, why) = decide(&blocked, Mode::BestEffort);
    assert_eq!(result, StepResult::NotRun, "a workaround that is not available blocks the step even if it ran");
    assert!(why.unwrap().contains("rustc-readonly-check"));
}

#[test]
fn a_publisher_step_runs_only_when_it_is_asked_for() {
    let step = StepRun { class: Some(Class::Publisher), ran: Some(true), ..StepRun::default() };
    let (result, why) = decide(&step, Mode::BestEffort);
    assert_eq!(result, StepResult::NotRun);
    assert!(why.unwrap().contains("real secrets"));
    assert_eq!(decide(&step, Mode::Strict).0, StepResult::NotRun);
    let asked = StepRun { publish_asked: true, ..step };
    assert_eq!(decide(&asked, Mode::BestEffort).0, StepResult::Pass);
    let builder = StepRun { class: Some(Class::Builder), ran: Some(true), ..StepRun::default() };
    assert_eq!(decide(&builder, Mode::BestEffort).0, StepResult::Pass);
}

#[test]
fn the_flags_choose_the_mode() {
    assert_eq!(Mode::from_flags(false, false), Ok(Mode::BestEffort));
    assert_eq!(Mode::from_flags(false, true), Ok(Mode::BestEffort));
    assert_eq!(Mode::from_flags(true, false), Ok(Mode::Strict));
    assert!(Mode::from_flags(true, true).is_err());
}

#[test]
fn a_job_is_green_only_if_no_step_did_not_run() {
    use StepResult::*;
    assert_eq!(job_result(&[Pass, Pass]), JobResult::Green);
    assert_eq!(job_result(&[]), JobResult::Green);
    assert_eq!(job_result(&[Pass, PassApproximated]), JobResult::GreenApproximated);
    assert_eq!(job_result(&[Pass, NotRun]), JobResult::Incomplete);
    assert_eq!(job_result(&[PassApproximated, NotRun]), JobResult::Incomplete);
    assert_eq!(job_result(&[Fail, NotRun]), JobResult::Red);
    assert!(JobResult::Green.is_green() && JobResult::GreenApproximated.is_green());
    assert!(!JobResult::Incomplete.is_green() && !JobResult::Red.is_green());
}

#[test]
fn the_keys_read_back() {
    for r in StepResult::ALL {
        assert_eq!(StepResult::parse(r.key()), Some(r));
    }
    assert_eq!(StepResult::parse("maybe"), None);
    assert_eq!(StepResult::PassApproximated.name(), "pass (approximated)");
    assert_eq!(StepResult::NotRun.name(), "not run");
}

#[test]
fn the_summary_counts_steps_jobs_and_workarounds() {
    use StepResult::*;
    let jobs = vec![vec![Pass, Pass], vec![Pass, PassApproximated], vec![Pass, NotRun], vec![Fail]];
    let used = vec![
        Used { id: "b".to_string(), keeps: Keeps::Approximate },
        Used { id: "a".to_string(), keeps: Keeps::Same },
        Used { id: "a".to_string(), keeps: Keeps::Same },
        Used { id: "c".to_string(), keeps: Keeps::Same },
    ];
    let summary = Summary::of(&jobs, &used);
    assert_eq!(summary.steps_of(Pass), 4);
    assert_eq!(summary.steps_of(PassApproximated), 1);
    assert_eq!(summary.steps_of(NotRun), 1);
    assert_eq!(summary.steps_of(Fail), 1);
    assert_eq!(summary.jobs_of(JobResult::Green), 1);
    assert_eq!(summary.jobs_of(JobResult::GreenApproximated), 1);
    assert_eq!(summary.jobs_of(JobResult::Incomplete), 1);
    assert_eq!(summary.jobs_of(JobResult::Red), 1);
    assert!(!summary.is_green());
    assert_eq!(summary.workarounds.len(), 3, "each workaround once");
    assert_eq!(summary.workaround_line(), "ran with 3 workarounds (2 same, 1 approximated)");
    let text = summary.text();
    assert!(text.contains("1 not run") && text.contains("1 pass (approximated)") && text.contains("1 red"), "{text}");
    let json = summary.json();
    assert_eq!(json["steps"]["not_run"], 1);
    assert_eq!(json["green"], false);
    assert_eq!(json["workarounds"][0]["id"], "a");
}

#[test]
fn the_line_of_a_run_without_and_with_one_workaround() {
    assert_eq!(Summary::of(&[vec![StepResult::Pass]], &[]).workaround_line(), "ran with no workarounds");
    let one = [Used { id: "x".to_string(), keeps: Keeps::Approximate }];
    assert_eq!(Summary::of(&[], &one).workaround_line(), "ran with 1 workaround (approximated)");
    let one = [Used { id: "x".to_string(), keeps: Keeps::Same }];
    assert_eq!(Summary::of(&[], &one).workaround_line(), "ran with 1 workaround (same)");
    assert!(Summary::of(&[vec![StepResult::Pass], vec![StepResult::PassApproximated]], &[]).is_green());
}
