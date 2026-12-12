use super::*;

use azul::str::String as AzString;

#[test]
fn the_engines_four_answers_are_three_cases_an_app_tells_apart() {
    assert_eq!(handed(ShareStatus::Shown), Handed::Shown);
    assert_eq!(
        handed(ShareStatus::Unsupported(AzString::from("this platform has no share sheet"))),
        Handed::Unavailable("this platform has no share sheet".to_string())
    );
    assert_eq!(
        handed(ShareStatus::Failed(AzString::from("no app can handle it"))),
        Handed::Problem("no app can handle it".to_string())
    );
    assert_eq!(
        handed(ShareStatus::Refused(AzString::from("the file is over 256 MiB"))),
        Handed::Problem("the file is over 256 MiB".to_string())
    );
}

#[test]
fn only_a_problem_has_a_reason_for_the_person_and_only_shown_is_shown() {
    let shown = Handed::Shown;
    let none = Handed::Unavailable("no sheet".to_string());
    let problem = Handed::Problem("no app can handle it".to_string());
    assert!(shown.is_shown() && !none.is_shown() && !problem.is_shown());
    assert_eq!((shown.problem(), none.problem()), (None, None), "a desktop has nothing to complain of");
    assert_eq!(problem.problem(), Some("no app can handle it"));
}

#[test]
fn a_log_line_says_one_word() {
    assert_eq!(Handed::Shown.word(), "shown");
    assert_eq!(Handed::Unavailable(String::new()).word(), "unavailable");
    assert_eq!(Handed::Problem(String::new()).word(), "problem");
}
