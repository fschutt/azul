use azworkspace_core::local_account::More;

use super::*;

#[test]
fn a_finger_or_the_password_is_a_yes_and_everything_else_is_not() {
    for yes in [BiometricResult::Authenticated, BiometricResult::FellBackToPasscode] {
        assert_eq!(meaning(yes), Ok(()));
    }
    assert_eq!(meaning(BiometricResult::Cancelled), Err(CheckError::Cancelled));
    assert_eq!(meaning(BiometricResult::Error), Err(CheckError::NotNow));
    for no in [BiometricResult::Failed, BiometricResult::LockedOut] {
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
    let worker = std::thread::spawn(move || asked.answer());
    system.answered(BiometricResult::Authenticated);
    assert_eq!(worker.join().expect("the worker"), Ok(()));
}

#[test]
fn one_yes_shows_one_value_and_an_answer_nobody_asked_for_shows_none() {
    let system = Arc::new(SystemCheck::default());
    system.answered(BiometricResult::Authenticated);
    assert_eq!(system.wait(0, Duration::ZERO), Err(CheckError::Cancelled), "nobody asked");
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

/// Somebody can break the question (he holds the reader for a finger with another program): nobody comes in by that.
#[test]
fn a_question_that_did_not_work_is_no_yes() {
    let _english = crate::l10n::in_english();
    let system = Arc::new(SystemCheck::default());
    for (result, said) in [
        (BiometricResult::Error, Said::No(Refusal::NotAsked)),
        (BiometricResult::Failed, Said::No(Refusal::WrongPassword)),
        (BiometricResult::LockedOut, Said::No(Refusal::WrongPassword)),
        (BiometricResult::Cancelled, Said::No(Refusal::Closed)),
        (BiometricResult::Unavailable, Said::No(Refusal::NobodyAsks)),
        (BiometricResult::Authenticated, Said::Yes),
    ] {
        let question = Question::InDialog(Arc::new(ask_one(&system)));
        system.answered(result);
        assert_eq!(question.wait(), said, "{result:?}");
    }
    assert!(!ws_look::say(&Refusal::NotAsked.words()).contains("azworkspace-"));
}

// ---- the password of the local account ----

/// A computer that checks passwords: "right" is the one.
#[derive(Debug)]
struct Computer(Checked);

impl Passwords for Computer {
    fn way(&self) -> PasswordWay {
        PasswordWay::Pam
    }

    fn check(&self, password: &Zeroizing<String>, _: More<'_>) -> Checked {
        if password.as_str() == "right" { Checked::Right } else { self.0.clone() }
    }
}

fn with_password(otherwise: Checked) -> Arc<SystemCheck> {
    Arc::new(SystemCheck::with(Arc::new(Computer(otherwise))))
}

fn types(system: &Arc<SystemCheck>, password: &str) {
    let job = SystemCheck::typed(system, Zeroizing::new(password.to_owned())).expect("the field waits");
    assert_eq!(system.password_field(), Some(PasswordField::Checks));
    assert!(SystemCheck::typed(system, Zeroizing::new("right".to_owned())).is_none(), "one password at a time");
    check_password(&job, &mut || {});
}

#[test]
fn a_computer_without_a_finger_asks_for_the_password() {
    for says in [BiometricResult::Unavailable, BiometricResult::NotEnrolled, BiometricResult::Error, BiometricResult::Failed, BiometricResult::LockedOut] {
        let system = with_password(Checked::Wrong);
        let question = Question::InDialog(Arc::new(ask_one(&system)));
        assert_eq!(system.password_field(), None);
        system.answered(says);
        assert_eq!(system.password_field(), Some(PasswordField::Waits), "{says:?}");
        types(&system, "wrong");
        assert_eq!(system.password_field(), Some(PasswordField::WasWrong), "{says:?}");
        types(&system, "right");
        assert_eq!(system.password_field(), None);
        assert_eq!(question.wait(), Said::Yes, "{says:?}");
    }
    let system = with_password(Checked::Wrong);
    let question = Question::InDialog(Arc::new(ask_one(&system)));
    system.answered(BiometricResult::Cancelled);
    assert_eq!((system.password_field(), question.wait()), (None, Said::No(Refusal::Closed)), "he said no: nothing else asks him");
}

#[test]
fn nothing_but_the_right_password_is_a_yes() {
    let closed = || Said::No(Refusal::Closed);
    // too many wrong ones
    let system = with_password(Checked::Wrong);
    let question = Question::InDialog(Arc::new(ask_one(&system)));
    system.answered(BiometricResult::Unavailable);
    assert!(SystemCheck::typed(&system, Zeroizing::new(String::new())).is_none(), "an empty one is none");
    for _ in 0..MOST_TRIES {
        types(&system, "wrong");
    }
    assert_eq!((system.password_field(), question.wait()), (None, Said::No(Refusal::WrongPassword)));
    // the computer cannot check it after all
    for (checked, said) in [
        (Checked::NotChecked(Cause::NoWay), Refusal::NobodyAsks),
        (Checked::NotChecked(Cause::NoPassword), Refusal::NoPassword),
        (Checked::NotChecked(Cause::NotAskedForIt), Refusal::NotChecked),
        (Checked::LockedOut, Refusal::WrongPassword),
    ] {
        let system = with_password(checked);
        let question = Question::InDialog(Arc::new(ask_one(&system)));
        system.answered(BiometricResult::Unavailable);
        types(&system, "wrong");
        assert_eq!(question.wait(), Said::No(said));
    }
    // he closes the field while the right one is checked
    let system = with_password(Checked::Wrong);
    let question = Question::InDialog(Arc::new(ask_one(&system)));
    system.answered(BiometricResult::Unavailable);
    let job = SystemCheck::typed(&system, Zeroizing::new("right".to_owned())).expect("the field waits");
    system.close_field();
    check_password(&job, &mut || {});
    assert_eq!(question.wait(), closed());
    // and its yes is none for the next question
    let next = ask_one(&system);
    system.answered(BiometricResult::Unavailable);
    check_password(&job, &mut || {});
    assert_eq!(system.password_field(), Some(PasswordField::Waits));
    system.close_field();
    assert_eq!(next.answer(), Err(CheckError::Cancelled));
}

/// A computer that wants the code of a phone after the password.
#[derive(Debug)]
struct WithPhone;

impl Passwords for WithPhone {
    fn way(&self) -> PasswordWay {
        PasswordWay::Pam
    }

    fn check(&self, password: &Zeroizing<String>, more: More<'_>) -> Checked {
        match more("Verification code:") {
            Some(code) if password.as_str() == "right" && code.as_str() == "123456" => Checked::Right,
            Some(_) => Checked::Wrong,
            None => Checked::NotChecked(Cause::AskedForMore),
        }
    }
}

/// Types the password, waits until the field shows the further question, and does `then` with it.
fn types_and_then(system: &Arc<SystemCheck>, then: impl FnOnce()) {
    let job = SystemCheck::typed(system, Zeroizing::new("right".to_owned())).expect("the field waits");
    let (shown, shows) = std::sync::mpsc::channel();
    let check = std::thread::spawn(move || check_password(&job, &mut || shown.send(()).expect("the test waits")));
    shows.recv().expect("the page is drawn anew");
    assert_eq!((system.password_field(), system.further_question().as_deref()), (Some(PasswordField::WaitsForMore), Some("Verification code:")));
    then();
    check.join().expect("the check ends");
}

#[test]
fn the_field_asks_for_the_code_that_the_computer_wants_too() {
    let system = Arc::new(SystemCheck::with(Arc::new(WithPhone)));
    let question = Question::InDialog(Arc::new(ask_one(&system)));
    system.answered(BiometricResult::Unavailable);
    let types = |code: &str| {
        assert!(SystemCheck::typed(&system, Zeroizing::new(String::new())).is_none());
        assert_eq!(system.password_field(), Some(PasswordField::WaitsForMore), "an empty answer is none");
        assert!(SystemCheck::typed(&system, Zeroizing::new(code.to_owned())).is_none(), "the check that asked takes it");
    };
    types_and_then(&system, || types("1"));
    assert_eq!((system.password_field(), system.further_question()), (Some(PasswordField::OneWasWrong), None));
    types_and_then(&system, || types("123456"));
    assert_eq!((system.password_field(), question.wait()), (None, Said::Yes));
}

/// Whoever knows only the password, or closes the question for the code, does not come in.
#[test]
fn without_the_code_nobody_comes_in() {
    let system = Arc::new(SystemCheck::with(Arc::new(WithPhone)));
    let question = Question::InDialog(Arc::new(ask_one(&system)));
    system.answered(BiometricResult::Unavailable);
    types_and_then(&system, || system.close_field());
    assert_eq!((system.further_question(), question.wait()), (None, Said::No(Refusal::Closed)));
    // the work that waited for the yes is over
    let asked = ask_one(&system);
    system.answered(BiometricResult::Unavailable);
    types_and_then(&system, || drop(asked));
    assert_eq!((system.password_field(), system.further_question()), (None, None));
}

/// Nobody types the code until the time is over: the question counts as closed, whoever of the two notices the end first. The computer did ask
/// for the password, so the page must not say that it asks for something else.
#[test]
fn a_code_that_nobody_types_closes_the_question() {
    let system = Arc::new(SystemCheck::with(Arc::new(WithPhone)));
    let asked = ask_one(&system);
    system.answered(BiometricResult::Unavailable);
    types_and_then(&system, || {
        // the check ends first
        system.checked(asked.number, &Checked::NotChecked(Cause::AskedForMore));
        assert_eq!(system.password_field(), Some(PasswordField::WaitsForMore));
        // then the work that waits for the yes
        assert_eq!(system.wait(asked.number, Duration::ZERO), Err(CheckError::Cancelled));
        // the check itself looks again when it is woken
        system.said.notify_all();
    });
    assert_eq!((system.password_field(), system.further_question()), (None, None));
    drop(asked);
    drop(ask_one(&system));
}

#[test]
fn a_question_that_nobody_waits_for_leaves_nothing_open() {
    // the work ended before the system answered: the dialog stands there, and no other question is asked
    let system = with_password(Checked::Wrong);
    drop(ask_one(&system));
    assert!(matches!(SystemCheck::begin(&system), Begun::StillOpen));
    system.answered(BiometricResult::Unavailable);
    assert_eq!(system.password_field(), None, "nobody waits for a password");
    // the work ended with the field open
    let asked = ask_one(&system);
    system.answered(BiometricResult::Unavailable);
    assert!(matches!(SystemCheck::begin(&system), Begun::StillOpen));
    assert_eq!(system.wait(asked.number, Duration::ZERO), Err(CheckError::Cancelled));
    assert_eq!(system.password_field(), None);
    let asked = ask_one(&system);
    system.answered(BiometricResult::Unavailable);
    drop(asked);
    assert_eq!(system.password_field(), None);
    drop(ask_one(&system));
}

#[test]
fn a_typed_password_is_never_printed() {
    let draft = crate::ws_person_ui::PasswordDraft::of("right");
    assert_eq!(format!("{draft:?}"), "PasswordDraft(***)");
}
