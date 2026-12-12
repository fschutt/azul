use super::*;

use std::time::Duration;

#[test]
fn a_token_says_stop_after_a_cancel_and_after_its_budget() {
    let board = Board::default();
    let (id, token) = board.start("kit-job-opening", "book.xlsx", None);
    assert_eq!(token.check(), Ok(()));
    assert!(board.cancel(id));
    assert_eq!(token.check(), Err(Stop::Cancelled));
    assert!(token.is_cancelled());

    let (_, short) = board.start("kit-job-opening", "slow.xlsx", Some(Duration::ZERO));
    assert_eq!(short.check(), Err(Stop::OutOfTime));
    // a cancel is told before the budget
    let (id, both) = board.start("kit-job-opening", "both.xlsx", Some(Duration::ZERO));
    board.cancel(id);
    assert_eq!(both.check(), Err(Stop::Cancelled));
}

#[test]
fn progress_is_clamped_and_keeps_the_last_word() {
    let (_, token) = Board::default().start("kit-job-opening", "a", None);
    assert_eq!(token.reported(), Progress { fraction: None, word: "" });
    token.progress(0.25, "kit-job-word-reading");
    assert_eq!(token.reported(), Progress { fraction: Some(0.25), word: "kit-job-word-reading" });
    token.progress(7.0, "kit-job-word-parsing");
    assert_eq!(token.reported().fraction, Some(1.0));
    token.progress(-1.0, "kit-job-word-parsing");
    assert_eq!(token.reported().fraction, Some(0.0));
    token.progress(f32::NAN, "kit-job-word-calculating");
    assert_eq!(token.reported(), Progress { fraction: None, word: "kit-job-word-calculating" });
    token.working("kit-job-word-unpacking");
    assert_eq!(token.reported(), Progress { fraction: None, word: "kit-job-word-unpacking" });
}

#[test]
fn the_line_shows_the_newest_job_that_was_not_stopped() {
    let board = Board::default();
    assert_eq!(board.line(), None);
    let (first, token) = board.start("kit-job-opening", "one.xlsx", None);
    token.progress(0.4, "kit-job-word-parsing");
    let line = board.line().expect("a line");
    assert_eq!((line.id, line.verb, line.subject.as_str(), line.percent(), line.others), (first, "kit-job-opening", "one.xlsx", Some(40), 0));
    let (second, _) = board.start("kit-job-saving", "two.xlsx", None);
    let line = board.line().expect("a line");
    assert_eq!((line.id, line.percent(), line.others), (second, None, 1));
    assert_eq!(board.running(), 2);
    // cancelling the one in front shows the one behind it again
    assert_eq!(board.cancel_newest(), Some(second));
    assert_eq!(board.line().map(|l| l.id), Some(first));
    assert_eq!((board.running(), board.detached()), (1, 1));
    assert!(!board.is_running(second));
    assert!(board.is_running(first));
}

#[test]
fn a_stopped_job_stays_on_the_board_until_its_result_arrives_and_the_result_is_ignored() {
    let board = Board::default();
    let (id, _) = board.start("kit-job-calculating", "big.xlsx", None);
    assert!(board.cancel(id));
    assert!(!board.cancel(id), "a job is stopped once");
    assert_eq!(board.line(), None);
    assert_eq!(board.detached(), 1);
    assert_eq!(board.finish(id), Some(Stop::Cancelled));
    assert_eq!(board.detached(), 0);
    assert_eq!(board.finish(id), None, "a result is taken once");
    let (done, _) = board.start("kit-job-opening", "ok.xlsx", None);
    assert_eq!(board.finish(done), None, "a job that ran to its end has no stop");
}

#[test]
fn the_board_stops_a_job_that_ran_out_of_time_from_the_outside() {
    let board = Board::default();
    let (slow, token) = board.start("kit-job-calculating", "slow.xlsx", Some(Duration::ZERO));
    let (fine, _) = board.start("kit-job-opening", "fine.xlsx", Some(Duration::from_secs(3600)));
    assert_eq!(board.expire(), vec![slow]);
    assert_eq!(board.expire(), Vec::<JobId>::new(), "a job is stopped once");
    assert_eq!(board.finish(slow), Some(Stop::OutOfTime));
    assert_eq!(token.check(), Err(Stop::OutOfTime));
    assert!(board.is_running(fine));
}

#[test]
fn cancel_all_stops_every_running_job() {
    let board = Board::default();
    let (_, a) = board.start("kit-job-opening", "a", None);
    let (_, b) = board.start("kit-job-opening", "b", None);
    assert_eq!(board.cancel_all(), 2);
    assert_eq!(board.cancel_all(), 0);
    assert_eq!((a.check(), b.check()), (Err(Stop::Cancelled), Err(Stop::Cancelled)));
}

#[test]
fn a_clone_of_the_board_is_the_same_board() {
    let board = Board::default();
    let other = board.clone();
    let (id, _) = other.start("kit-job-opening", "a", None);
    assert!(board.is_running(id));
    assert!(board.arm_poll());
    assert!(!other.arm_poll(), "the repaint timer starts once");
    board.disarm_poll();
    assert!(other.arm_poll());
}

#[test]
fn a_ticker_asks_once_in_a_while() {
    let board = Board::default();
    let (id, token) = board.start("kit-job-importing", "a", None);
    let mut ticker = token.ticker(3);
    board.cancel(id);
    // the cancel is seen at the third step, not before
    assert_eq!(ticker.tick(), Ok(()));
    assert_eq!(ticker.tick(), Ok(()));
    assert_eq!(ticker.tick(), Err(Stop::Cancelled));
    // a ticker of zero asks at every step
    let mut each = token.ticker(0);
    assert_eq!(each.tick(), Err(Stop::Cancelled));
}

#[test]
fn run_turns_the_work_into_an_outcome() {
    let board = Board::default();
    let (_, token) = board.start("kit-job-opening", "a", None);
    assert_eq!(run(&token, |_| Ok::<_, Failure>(7)), Outcome::Done(7));
    let said = Text::from(Phrase::new("kit-office-refuse-empty"));
    assert_eq!(run(&token, |_| Err::<u8, _>(said.clone().into())), Outcome::Failed(said));
    assert_eq!(run(&token, |_| Err::<u8, _>(Stop::OutOfTime.into())), Outcome::Stopped(Stop::OutOfTime));
    // the work stops itself with the question it asks of the token
    let (id, token) = board.start("kit-job-opening", "b", None);
    let outcome = run(&token, |t| {
        board.cancel(id);
        t.check()?;
        Ok(1)
    });
    assert_eq!(outcome, Outcome::Stopped(Stop::Cancelled));
    // a job stopped before it began does not begin
    let mut began = false;
    let outcome = run(&token, |_| {
        began = true;
        Ok(2)
    });
    assert_eq!((outcome, began), (Outcome::Stopped(Stop::Cancelled), false));
}

#[test]
fn a_panic_of_the_work_is_a_failure_in_a_build_that_unwinds() {
    let (_, token) = Board::default().start("kit-job-opening", "a", None);
    let outcome = run(&token, |_| -> Result<(), Failure> { panic!("the importer fell over") });
    match outcome {
        Outcome::Failed(text) => {
            let phrase = text.parts.iter().find_map(|p| match p {
                crate::phrase::Part::Phrase(phrase) => Some(phrase.clone()),
                crate::phrase::Part::Plain(_) => None,
            });
            let phrase = phrase.expect("a phrase");
            assert_eq!(phrase.key, "kit-job-panicked");
            assert_eq!(phrase.get("why"), Some(&crate::phrase::Arg::from("the importer fell over")));
        }
        other => panic!("not a failure: {other:?}"),
    }
}

#[test]
fn a_worker_thread_reports_and_the_ui_reads_without_waiting() {
    let board = Board::default();
    let (id, token) = board.start("kit-job-calculating", "big.xlsx", None);
    let (went, wait) = std::sync::mpsc::channel::<()>();
    let (seen, seen_rx) = std::sync::mpsc::channel::<()>();
    let worker = std::thread::spawn(move || {
        run(&token, |t| {
            t.progress(0.5, "kit-job-word-calculating");
            seen.send(()).unwrap();
            wait.recv().unwrap();
            t.check()?;
            Ok("done")
        })
    });
    seen_rx.recv().unwrap();
    assert_eq!(board.line().and_then(|l| l.percent()), Some(50));
    board.cancel(id);
    went.send(()).unwrap();
    assert_eq!(worker.join().unwrap(), Outcome::Stopped(Stop::Cancelled));
    assert_eq!(board.finish(id), Some(Stop::Cancelled));
}

#[test]
fn the_keys_of_a_stop_are_messages_of_the_kit() {
    assert_eq!(Stop::Cancelled.key(), "kit-job-cancelled");
    assert_eq!(Stop::OutOfTime.key(), "kit-job-out-of-time");
}

#[test]
fn a_fixed_job_is_shown_without_cancel_and_no_cancel_reaches_it() {
    let board = Board::default();
    let (save, token) = board.start_fixed("kit-job-saving", "book.xlsx");
    let line = board.line().expect("a line");
    assert_eq!((line.id, line.can_cancel), (save, false));
    assert!(!board.cancel(save));
    assert_eq!(board.cancel_newest(), None);
    assert_eq!(board.cancel_all(), 0);
    assert_eq!(token.check(), Ok(()));
    // an ordinary job in front of it can be cancelled, and the save is the line again afterwards
    let (open, _) = board.start("kit-job-opening", "other.xlsx", None);
    assert_eq!(board.line().map(|l| (l.id, l.can_cancel)), Some((open, true)));
    assert_eq!(board.cancel_newest(), Some(open));
    assert_eq!(board.line().map(|l| l.id), Some(save));
    assert_eq!(board.finish(save), None);
}

#[test]
fn the_line_says_its_facts_as_data() {
    let board = Board::default();
    let (_, token) = board.start("kit-job-opening", "book.xlsx", None);
    let said = board.line().expect("a line").said();
    assert_eq!(said.head, Phrase::new("kit-job-opening").arg("name", "book.xlsx"));
    assert_eq!((said.word, said.percent, said.seconds, said.others), (None, None, None, 0));
    token.progress(0.42, "kit-job-word-calculating");
    let (_, _) = board.start("kit-job-saving", "other.xlsx", None);
    let said = board.line().expect("a line").said();
    assert_eq!((said.head.key.as_str(), said.others), ("kit-job-saving", 1), "the newest is in front");
    // a line of a job that has taken a while carries the seconds
    let old = Line {
        id: JobId(1),
        verb: "kit-job-calculating",
        subject: String::from("big.xlsx"),
        progress: Progress { fraction: Some(0.42), word: "kit-job-word-calculating" },
        elapsed: Duration::from_secs(7),
        others: 0,
        can_cancel: true,
    };
    let said = old.said();
    assert_eq!((said.word, said.percent, said.seconds), (Some("kit-job-word-calculating"), Some(42), Some(7)));
    let fresh = Line { elapsed: Duration::from_millis(1_900), ..old };
    assert_eq!(fresh.said().seconds, None);
}

#[test]
fn a_quiet_job_is_not_on_the_line_until_it_has_run_a_while() {
    let board = Board::default();
    let (id, token) = board.start_quiet("kit-job-calculating", "book.xlsx");
    assert_eq!(board.line(), None, "an edit that calculates in a blink is no news");
    assert_eq!(board.running(), 1, "the repaint timer still has it to wait for");
    assert!(board.is_running(id));
    assert!(!board.cancel(id), "nothing cancels it");
    assert_eq!(token.check(), Ok(()));
    assert_eq!(board.finish(id), None);
    assert_eq!(QUIET_FOR, Duration::from_secs(1));
}
