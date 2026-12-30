use super::*;
use crate::testkit::{ToyDone, ToyNo};

type Answer = Ended<ToyDone, ToyNo>;

#[test]
fn an_answer_is_found_between_other_lines() {
    let answer = Answer::Done(ToyDone::Named("two\nlines".to_string()));
    let line = answer_line(&answer).unwrap();
    assert_eq!(line.lines().count(), 1);
    let printed = format!("Welcome to the server\nAZANSWER1 {{\"done\":\"old\"}}\n{line}bye\n");
    assert_eq!(read_answer::<Answer>(printed.as_bytes()), Ok(answer));
    assert!(is_answer(printed.as_bytes()) && is_answer(b"AZANSWER1 "));
    assert!(!is_answer(b"") && !is_answer(b"the word AZANSWER1 in a line\n"));
}

#[test]
fn nothing_and_nonsense_are_not_a_success() {
    for printed in ["", "Welcome\n", "sh: 1: azlin-root: not found\n"] {
        assert_eq!(read_answer::<Answer>(printed.as_bytes()), Err(NoAnswer::None));
    }
    for printed in ["AZANSWER1 ", "AZANSWER1 {}", "AZANSWER1 {\"done\":", "AZANSWER1 {\"done\":\"flying\"}"] {
        assert_eq!(read_answer::<Answer>(printed.as_bytes()), Err(NoAnswer::Unreadable));
    }
}

#[test]
fn every_program_reads_a_refusal_of_the_frame() {
    let line = answer_line(&Ended::<(), ()>::Refused(Refusal::Used { last: Number::new(9) })).unwrap();
    assert_eq!(read_answer::<Answer>(line.as_bytes()), Ok(Answer::Refused(Refusal::Used { last: Number::new(9) })));
}
