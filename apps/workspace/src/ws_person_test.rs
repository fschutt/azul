use super::*;

#[test]
fn a_finger_or_the_password_is_a_yes_and_everything_else_is_not() {
    for yes in [BiometricResult::Authenticated, BiometricResult::FellBackToPasscode] {
        assert_eq!(meaning(yes), Ok(()));
    }
    assert_eq!(meaning(BiometricResult::Cancelled), Err(CheckError::Cancelled));
    for no in [BiometricResult::Failed, BiometricResult::Error, BiometricResult::LockedOut] {
        assert_eq!(meaning(no), Err(CheckError::Denied), "{no:?}");
    }
    for none in [BiometricResult::Unavailable, BiometricResult::NotEnrolled] {
        assert_eq!(meaning(none), Err(CheckError::Unavailable), "{none:?}");
    }
}

/// The question of a press, which must be asked.
fn ask_one(system: &Arc<SystemCheck>) -> Asked {
    match SystemCheck::begin(system) {
        Begun::Asked(asked) => asked,
        Begun::StillOpen => panic!("an older dialog is open"),
    }
}

#[test]
fn the_work_waits_until_the_window_has_the_answer() {
    let system = Arc::new(SystemCheck::default());
    let asked = ask_one(&system);
    let worker = std::thread::spawn(move || asked.confirm(&Words::new("azworkspace-kept-check-show")));
    system.answered(BiometricResult::Authenticated);
    assert_eq!(worker.join().expect("the worker"), Ok(()));
}

#[test]
fn one_yes_shows_one_value_and_an_answer_nobody_asked_for_shows_none() {
    let system = Arc::new(SystemCheck::default());
    system.answered(BiometricResult::Authenticated);
    assert_eq!(system.confirm(&Words::new("azworkspace-kept-check-show")), Err(CheckError::Cancelled), "nobody asked");
    let first = ask_one(&system);
    system.answered(BiometricResult::Authenticated);
    system.answered(BiometricResult::Authenticated);
    assert_eq!(first.system.wait(first.number, Duration::ZERO), Ok(()));
    assert_eq!(first.system.wait(first.number, Duration::ZERO), Err(CheckError::Cancelled), "the yes is used up");
}

#[test]
fn a_yes_counts_for_its_own_question_only() {
    let system = Arc::new(SystemCheck::default());
    let first = ask_one(&system);
    assert!(matches!(SystemCheck::begin(&system), Begun::StillOpen), "the dialog of the first one is open");
    // the work stopped waiting, and the dialog is still on the screen
    assert_eq!(system.wait(first.number, Duration::ZERO), Err(CheckError::Cancelled));
    assert!(matches!(SystemCheck::begin(&system), Begun::StillOpen));
    system.answered(BiometricResult::Authenticated);
    let second = ask_one(&system);
    assert_eq!(system.wait(second.number, Duration::ZERO), Err(CheckError::Cancelled), "the yes was for the first one");
    system.answered(BiometricResult::Authenticated);
    assert_eq!(system.wait(first.number, Duration::ZERO), Err(CheckError::Cancelled), "and this one is for the second");
    assert_eq!(system.wait(second.number, Duration::ZERO), Ok(()));
}

#[test]
fn a_computer_that_cannot_ask_is_known_after_its_first_answer() {
    let system = Arc::new(SystemCheck::default());
    assert!(system.can_ask());
    let asked = ask_one(&system);
    system.answered(BiometricResult::Unavailable);
    assert_eq!(system.wait(asked.number, Duration::ZERO), Err(CheckError::Unavailable));
    assert!(!system.can_ask() && !asked.can_ask());
}
