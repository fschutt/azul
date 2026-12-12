use super::*;
use crate::runners::Compute;

#[test]
fn the_sample_has_three_runners_four_secret_names_and_three_agents() {
    let ws = sample_with_runners();
    assert_eq!(ws.runner_servers().len(), 3);
    assert_eq!(ws.runners.secrets.len(), 4);
    assert_eq!(ws.runners.agents.len(), 3);
}

#[test]
fn some_are_given_and_some_wait_for_somebody() {
    let ws = sample_with_runners();
    let rows = ws.runner_rows();
    assert_eq!(rows.iter().map(|r| r.secrets).collect::<Vec<_>>(), vec![2, 1, 0]);
    assert_eq!(rows.iter().map(|r| r.agents).collect::<Vec<_>>(), vec![1, 1, 0]);
    assert_eq!(ws.runners.agents.iter().filter(|a| !a.confirmed).count(), 1, "the nightly agent is not confirmed yet");
    assert_eq!(rows[2].duties, vec![Duty::Test], "the test runner does not build");
}

#[test]
fn only_the_second_runner_takes_part_in_compute_and_it_does_so_while_idle() {
    let ws = sample_with_runners();
    let on: Vec<bool> = ws.runner_rows().iter().map(|r| r.compute).collect();
    assert_eq!(on, vec![false, true, false]);
    let second = ws.runner_rows()[1].id.clone();
    assert_eq!(ws.runners.setting(&second).compute, Compute { on: true, idle_only: true, since: Some(day_of(1_800_000_000)) });
}

#[test]
fn the_sample_never_holds_a_secret_value() {
    let ws = sample_with_runners();
    assert!(ws.runners.secrets.iter().all(|s| !crate::runners::looks_like_value(&s.name)));
}

#[test]
fn the_sample_survives_a_save_and_a_load() {
    let ws = sample_with_runners();
    let text = serde_json::to_string(&ws).expect("the file");
    let back: Workspace = serde_json::from_str(&text).expect("the file read");
    assert_eq!(back.runners, ws.runners);
}

#[test]
fn the_saved_text_of_the_sample_has_no_word_that_stands_for_a_secret() {
    let text = serde_json::to_string(&sample_with_runners()).expect("the file");
    assert!(!text.contains("secret") && !text.contains("password"), "the same check as the tests of the other models");
}
