use super::*;

const SLOW: Rates = Rates {
    questions: Rate::InASecond(10),
    bytes: Rate::InASecond(1_000),
};

fn at(millis: u64) -> Millis {
    Millis::new(millis)
}

fn waits(millis: u64) -> Result<(), TooFast> {
    Err(TooFast { wait: at(millis) })
}

/// RED when the amount does not end, does not fill up again, or fills up beyond what is allowed at once.
#[test]
fn whoever_was_quiet_asks_a_little_more_at_once() {
    let pace = Pace::new(SLOW);
    let ask = |now| pace.ask(&"a", Needs::Question, at(now));
    for _ in 0..40 {
        ask(0).unwrap();
    }
    assert_eq!(ask(0), waits(100));
    assert_eq!(ask(99), waits(1));
    ask(100).unwrap();
    assert_eq!(ask(100), waits(100));
    // a day later it is the same as at the beginning
    let day = 24 * 3_600 * 1_000;
    for _ in 0..40 {
        ask(day).unwrap();
    }
    assert_eq!(ask(day), waits(100));
}

/// RED when somebody hears a time after which he is refused again: he would believe that the node is broken.
#[test]
fn whoever_waits_as_long_as_he_is_told_is_let_in() {
    for number in [1, 3, 7, 999, 1_000, 1_001] {
        let pace = Pace::new(Rates {
            questions: Rate::InASecond(number),
            ..SLOW
        });
        let mut now = 0;
        for _ in 0..number * 4 {
            pace.ask(&"a", Needs::Question, at(now)).unwrap();
        }
        for _ in 0..20 {
            let refused = pace.ask(&"a", Needs::Question, at(now)).unwrap_err();
            now += refused.wait.get();
            pace.ask(&"a", Needs::Question, at(now)).unwrap();
        }
    }
}

/// RED when a transfer that ran for long costs its customer nothing, or when it stops his small questions, too.
#[test]
fn whoever_moved_too_much_waits_with_the_next_object() {
    let pace = Pace::new(SLOW);
    pace.ask(&"a", Needs::QuestionAndBytes, at(0)).unwrap();
    // 4,000 bytes at once are allowed, and it was 7,000
    pace.moved(&"a", ByteSize::new(7_000), at(0));
    let ask = |needs, now| pace.ask(&"a", needs, at(now));
    assert_eq!(ask(Needs::QuestionAndBytes, 0), waits(3_000));
    ask(Needs::Question, 0).unwrap();
    assert_eq!(ask(Needs::QuestionAndBytes, 2_999), waits(1));
    ask(Needs::QuestionAndBytes, 3_000).unwrap();
}

/// The first bytes of somebody count as well, also when no question of him was counted before.
#[test]
fn bytes_without_a_question_count() {
    let pace = Pace::new(SLOW);
    pace.moved(&"a", ByteSize::new(5_000), at(0));
    assert_eq!(pace.ask(&"a", Needs::QuestionAndBytes, at(0)), waits(1_000));
}

#[test]
fn one_customer_takes_no_amount_of_another() {
    let pace = Pace::new(SLOW);
    for _ in 0..1_000 {
        pace.ask(&"a", Needs::Question, at(0)).ok();
    }
    pace.moved(&"a", ByteSize::gib(1), at(0));
    pace.ask(&"b", Needs::QuestionAndBytes, at(0)).unwrap();
}

/// Two questions read the clock and come in here the other way round. RED when the older time takes something away, or
/// fills the amount a second time.
#[test]
fn an_older_time_changes_nothing() {
    let pace = Pace::new(SLOW);
    for _ in 0..40 {
        pace.ask(&"a", Needs::Question, at(1_000)).unwrap();
    }
    assert_eq!(pace.ask(&"a", Needs::Question, at(500)), waits(100));
    assert_eq!(pace.ask(&"a", Needs::Question, at(1_000)), waits(100));
}

/// RED when an operator who sets a lower rate stops those for minutes who moved a lot before.
#[test]
fn a_lower_rate_makes_nobody_wait_for_minutes() {
    let pace = Pace::new(Rates::STANDARD);
    pace.moved(&"a", ByteSize::gib(5), at(0));
    pace.moved(&"b", ByteSize::gib(1), at(0));
    pace.moved(&"c", ByteSize::new(1), at(0));
    assert_eq!(pace.set(Ok(SLOW)), Heard::New(SLOW));
    for who in [&"a", &"b"] {
        let ask = |now| pace.ask(who, Needs::QuestionAndBytes, at(now));
        assert_eq!(ask(0), waits(4_000));
        ask(4_000).unwrap();
    }
    // who moved one byte owes no more than before
    pace.ask(&"c", Needs::QuestionAndBytes, at(0)).unwrap();
}

/// RED when a slip in the settings turns the limits off, or sets them back to what this program was built with.
#[test]
fn a_row_that_nobody_can_read_changes_no_rate() {
    let rates = Rates::read(Some("10"), Some(" 1000\n")).unwrap();
    assert_eq!(rates, SLOW);
    let pace = Pace::new(Rates::STANDARD);
    assert_eq!(pace.set(Ok(rates)), Heard::New(rates));
    assert_eq!(pace.set(Ok(rates)), Heard::Same);
    let long = "9".repeat(100);
    for text in ["", "ten", "-1", "1.5", "1099511627777", "0x10", &long] {
        for (questions, bytes) in [(text, "1"), ("1", text)] {
            let read = Rates::read(Some(questions), Some(bytes));
            let why = read.unwrap_err();
            assert!(why.to_string().len() < 200, "{why}");
            assert_eq!(pace.set(Err(why.clone())), Heard::NotRead(why));
        }
    }
    for _ in 0..40 {
        pace.ask(&"a", Needs::Question, at(0)).unwrap();
    }
    assert_eq!(pace.ask(&"a", Needs::Question, at(0)), waits(100));
}

/// A cluster without the rows has the rates of this program, and a 0 is the word of the operator.
#[test]
fn no_row_is_the_standard_and_a_zero_is_no_limit() {
    assert_eq!(Rates::read(None, None), Ok(Rates::STANDARD));
    let off = Rates::read(Some("0"), Some("0")).unwrap();
    assert_eq!(off.questions, Rate::NoLimit);
    let pace = Pace::new(off);
    pace.moved(&"a", ByteSize::MAX, at(0));
    for _ in 0..10_000 {
        pace.ask(&"a", Needs::QuestionAndBytes, at(0)).unwrap();
    }
    // switched on again, the amount begins full
    pace.set(Ok(SLOW));
    for _ in 0..40 {
        pace.ask(&"a", Needs::QuestionAndBytes, at(0)).unwrap();
    }
    assert_eq!(pace.ask(&"a", Needs::Question, at(0)), waits(100));
}

/// RED when everybody who was ever here stays in memory, or when somebody is forgotten who still has to wait.
#[test]
fn whoever_was_quiet_is_forgotten() {
    let pace = Pace::new(SLOW);
    pace.moved(&u64::MAX, ByteSize::mib(1), at(0));
    let customers = u64::try_from(KEPT).unwrap() * 3;
    for who in 0..customers {
        // each comes once, and a second later the next one
        pace.ask(&who, Needs::Question, at(who * 1_000)).unwrap();
        assert!(pace.kept() <= KEPT, "{}", pace.kept());
    }
    // 1 MiB at 1,000 bytes a second take 17 minutes, so he is forgotten after that and not before
    let pace = Pace::new(SLOW);
    pace.moved(&u64::MAX, ByteSize::mib(1), at(0));
    for who in 0..customers {
        pace.ask(&who, Needs::Question, at(who / 100)).unwrap();
    }
    let refused = pace.ask(&u64::MAX, Needs::QuestionAndBytes, at(1_000));
    refused.unwrap_err();
}
