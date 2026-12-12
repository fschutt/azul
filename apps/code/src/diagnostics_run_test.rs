//! The places a run of a tool found in the Problems list: a run replaces the one before it, the problems of the
//! workspace's operations stay, the cap is told.

use super::*;

fn found(n: usize) -> Vec<Problem> {
    (0..n)
        .map(|i| Problem {
            severity: Severity::Error,
            message: format!("error {i}"),
            file: Some(format!("src/f{i}.rs")),
            line: Some(i),
            column: Some(0),
            from_run: true,
        })
        .collect()
}

#[test]
fn a_run_takes_the_place_of_the_run_before_and_leaves_the_workspace_problems() {
    let mut d = Diagnostics::default();
    d.error("a.rs could not be read", Some("a.rs"));
    d.replace_run_problems(found(3));
    assert_eq!(d.problems().len(), 4);
    d.replace_run_problems(found(1));
    let messages: Vec<&str> = d.problems().iter().map(|p| p.message.as_str()).collect();
    assert_eq!(messages, ["a.rs could not be read", "error 0"]);
}

#[test]
fn the_first_place_a_run_printed_is_the_newest_in_the_list() {
    let mut d = Diagnostics::default();
    d.replace_run_problems(found(3));
    // the list shows the last entry first: the run's first place
    assert_eq!(d.problems().last().map(|p| p.message.as_str()), Some("error 0"));
}

#[test]
fn a_run_with_more_places_than_the_cap_is_cut_and_the_cut_is_counted() {
    let mut d = Diagnostics::default();
    d.replace_run_problems(found(MAX_RUN_PROBLEMS + 40));
    assert_eq!(d.problems().len(), MAX_RUN_PROBLEMS);
    assert_eq!(d.dropped_problems(), 40);
    assert_eq!(d.problems().last().map(|p| p.message.as_str()), Some("error 0"), "the first places are the ones kept");
}

#[test]
fn a_long_message_of_a_run_is_cut_like_any_other() {
    let mut d = Diagnostics::default();
    let mut long = found(1);
    long[0].message = "x".repeat(MAX_CHARS * 2);
    d.replace_run_problems(long);
    assert_eq!(d.problems()[0].message.chars().count(), MAX_CHARS);
}
