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

#[test]
fn the_work_waits_until_the_window_has_the_answer() {
    let check = Arc::new(SystemCheck::default());
    check.begin();
    let worker = {
        let check = check.clone();
        std::thread::spawn(move || check.confirm(&Words::new("azworkspace-kept-check-show")))
    };
    check.answered(BiometricResult::Authenticated);
    assert_eq!(worker.join().expect("the worker"), Ok(()));
}

#[test]
fn one_yes_shows_one_value_and_an_answer_nobody_asked_for_shows_none() {
    let check = SystemCheck::default();
    check.answered(BiometricResult::Authenticated);
    assert_eq!(check.wait(Duration::ZERO), Err(CheckError::Cancelled), "nobody asked");
    check.begin();
    check.answered(BiometricResult::Authenticated);
    check.answered(BiometricResult::Authenticated);
    assert_eq!(check.wait(Duration::ZERO), Ok(()));
    assert_eq!(check.wait(Duration::ZERO), Err(CheckError::Cancelled), "the yes is used up");
    check.begin();
    check.answered(BiometricResult::Authenticated);
    check.begin();
    assert_eq!(check.wait(Duration::ZERO), Err(CheckError::Cancelled), "the yes to an older question");
}

#[test]
fn a_computer_that_cannot_ask_is_known_after_its_first_answer() {
    let check = SystemCheck::default();
    assert!(check.can_ask());
    check.begin();
    check.answered(BiometricResult::Unavailable);
    assert_eq!(check.wait(Duration::ZERO), Err(CheckError::Unavailable));
    assert!(!check.can_ask());
}
