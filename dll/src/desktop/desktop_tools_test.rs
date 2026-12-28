//! A program of the desktop that hangs, fails or is missing holds nobody up.

use super::*;

fn seconds(n: u64) -> Patience {
    Patience::of(Duration::from_secs(n))
}

#[test]
fn a_program_that_answers_is_read_to_its_end() {
    let patience = seconds(20);
    assert_eq!(answer("sh", &["-c", "echo ' dark '"], &patience).as_deref(), Some("dark"));
    // more than a pipe holds
    let long = answer("sh", &["-c", "head -c 300000 /dev/zero | tr '\\0' x"], &patience);
    assert_eq!(long.map(|text| text.len()), Some(300_000));
    assert!(!patience.ran_out());
}

#[test]
fn a_program_that_fails_or_is_missing_has_no_answer_and_costs_no_patience() {
    let patience = seconds(20);
    assert_eq!(answer("sh", &["-c", "echo no such schema; exit 1"], &patience), None);
    assert_eq!(answer("azul-no-such-tool", &[], &patience), None);
    assert!(!patience.ran_out());
}

/// `gsettings` waited 25 seconds for a D-Bus service that did not come up, and the app had no window all that time.
#[test]
fn a_program_that_hangs_is_ended_and_the_questions_after_it_are_not_asked() {
    let patience = Patience::of(Duration::from_millis(200));
    let began = Instant::now();
    assert_eq!(answer("sleep", &["30"], &patience), None);
    assert!(patience.ran_out());
    for _ in 0..10 {
        assert_eq!(answer("sleep", &["30"], &patience), None);
    }
    assert!(began.elapsed() < Duration::from_secs(10), "{:?}", began.elapsed());
}

#[test]
fn a_part_that_ran_out_leaves_the_rest_its_time_and_is_told() {
    let whole = seconds(20);
    let part = whole.part(Duration::ZERO);
    assert_eq!(part.left(), None);
    assert!(whole.left().is_some());
    assert!(whole.ran_out(), "the reading is not whole");
}
