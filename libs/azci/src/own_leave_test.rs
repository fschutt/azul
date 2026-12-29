use std::cell::{Cell, RefCell};

use super::*;

/// What the machine answers, and how often it was asked.
struct Answers {
    now: RefCell<Result<(), Refusal>>,
    asked: Cell<u32>,
}

impl Answers {
    fn yes() -> Answers {
        Answers { now: RefCell::new(Ok(())), asked: Cell::new(0) }
    }

    fn ask(&self) -> Result<(), Refusal> {
        self.asked.set(self.asked.get() + 1);
        self.now.borrow().clone()
    }
}

#[test]
fn a_yes_that_was_taken_back_ends_the_command_within_seconds() {
    let answers = Answers::yes();
    let ask = || answers.ask();
    let leave = Leave::of_a_member(&ask);
    let began = Instant::now();
    // an hour, looked at ten times in a second
    for tenth in 0..36_000 {
        assert!(!leave.is_gone_at(began + Duration::from_millis(100 * tenth)));
    }
    assert!((700..=720).contains(&answers.asked.get()), "every five seconds: {}", answers.asked.get());
    let at = began + Duration::from_secs(3600);
    *answers.now.borrow_mut() = Err(Refusal::NativeNotHere);
    let gone = (0..100).find(|tenth| leave.is_gone_at(at + Duration::from_millis(100 * tenth))).expect("it ends");
    assert!(gone <= 61, "{gone} tenths of a second");
    // the reason stands beside the end, and a yes that comes back is too late for this command
    *answers.now.borrow_mut() = Ok(());
    assert!(leave.is_gone_at(at + Duration::from_secs(60)));
    assert_eq!(leave.end(BoxEnd::Cancelled), BoxEnd::TakenBack(Refusal::NativeNotHere));
    assert_eq!(leave.end(BoxEnd::Passed), BoxEnd::Passed, "it had ended by itself");
}

#[test]
fn one_no_between_two_writes_of_the_settings_ends_nothing() {
    let answers = Answers::yes();
    let ask = || answers.ask();
    let leave = Leave::of_a_member(&ask);
    let began = Instant::now();
    *answers.now.borrow_mut() = Err(Refusal::NativeNotHere);
    assert!(!leave.is_gone_at(began + EVERY * 2) && answers.asked.get() == 1);
    *answers.now.borrow_mut() = Ok(());
    assert!(!leave.is_gone_at(began + EVERY * 2 + AGAIN * 2) && answers.asked.get() == 2);
    assert_eq!(leave.end(BoxEnd::Cancelled), BoxEnd::Cancelled, "somebody else ended the job");
}

#[test]
fn a_command_of_the_person_is_ended_by_the_person_only() {
    let leave = Leave::of_the_person();
    assert!(!leave.is_gone_at(Instant::now() + Duration::from_secs(1 << 20)));
    assert_eq!(leave.end(BoxEnd::Cancelled), BoxEnd::Cancelled);
}
