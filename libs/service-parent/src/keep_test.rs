use super::*;

const SHORT: Duration = Duration::from_millis(300);

#[test]
fn a_crash_starts_it_again_with_a_growing_pause_and_an_end() {
    let mut keeping = Keeping::default();
    let pauses: Vec<u64> = (0..MOST_IN_A_ROW)
        .map(|_| match keeping.next(Ended::Signal(11), SHORT, Asked::Nobody, &[]) {
            Next::Again(pause) => pause.as_secs(),
            other @ (Next::Over(_) | Next::GiveUp(_)) => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(pauses, [0, 1, 2, 4, 8, 16, 32, 60, 60, 60]);
    assert_eq!(keeping.next(Ended::Signal(11), SHORT, Asked::Nobody, &[]), Next::GiveUp(139));
}

#[test]
fn a_service_that_has_stood_is_never_given_up() {
    let mut keeping = Keeping::default();
    let _ = keeping.next(Ended::Signal(11), STOOD, Asked::Nobody, &[]);
    for _ in 0..3 * MOST_IN_A_ROW {
        assert!(matches!(keeping.next(Ended::Signal(11), SHORT, Asked::Nobody, &[]), Next::Again(_)));
    }
    assert_eq!(keeping.next(Ended::Signal(11), SHORT, Asked::Nobody, &[]), Next::Again(PAUSES[7]));
}

#[test]
fn a_service_that_somebody_asked_to_end_stays_ended() {
    for signal in [1, 2, 13, 15] {
        assert_eq!(Keeping::default().next(Ended::Signal(signal), QUIET, Asked::Nobody, &[]), Next::Over(128 + signal));
    }
}

#[test]
fn a_quiet_minute_clears_the_list() {
    let mut keeping = Keeping::default();
    for _ in 0..5 {
        let _ = keeping.next(Ended::Signal(6), SHORT, Asked::Nobody, &[]);
    }
    assert_eq!(keeping.next(Ended::Signal(6), QUIET, Asked::Nobody, &[]), Next::Again(Duration::ZERO));
    assert_eq!(keeping.next(Ended::Signal(6), SHORT, Asked::Nobody, &[]), Next::Again(Duration::from_secs(1)));
}

#[test]
fn what_the_person_typed_wrong_is_answered_once() {
    assert_eq!(Keeping::default().next(Ended::Code(64), SHORT, Asked::Nobody, &[]), Next::Over(64));
    assert_eq!(Keeping::default().next(Ended::Code(0), QUIET, Asked::Nobody, &[]), Next::Over(0));
    // The same code of a service that ran is no answer to a command.
    assert_eq!(Keeping::default().next(Ended::Code(74), STOOD, Asked::Nobody, &[]), Next::Again(Duration::ZERO));
}

#[test]
fn a_service_may_ask_for_a_new_start() {
    assert_eq!(Keeping::default().next(Ended::Code(75), SHORT, Asked::Nobody, &[75]), Next::Again(Duration::ZERO));
    assert_eq!(Keeping::default().next(Ended::Code(75), SHORT, Asked::Nobody, &[]), Next::Over(75));
}

#[test]
fn an_end_that_was_asked_for_is_an_end() {
    for ended in [Ended::Signal(15), Ended::Code(0), Ended::Code(1), Ended::NotKnown] {
        assert_eq!(Keeping::default().next(ended, QUIET, Asked::ToEnd, &[75]), Next::Over(ended.code()));
    }
}

#[test]
fn a_panic_and_an_abort_are_crashes() {
    for ended in [Ended::Code(101), Ended::Code(134), Ended::Signal(9), Ended::NotStarted, Ended::NotKnown] {
        assert_eq!(Keeping::default().next(ended, SHORT, Asked::Nobody, &[]), Next::Again(Duration::ZERO), "{ended:?}");
    }
}

#[test]
fn signals_have_names() {
    assert_eq!(crate::signal_text(11), "11 SIGSEGV");
    assert_eq!(crate::signal_text(6), "6 SIGABRT");
    assert_eq!(crate::signal_text(64), "64");
}
