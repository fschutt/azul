use std::time::{Duration, Instant, SystemTime};

use super::*;

/// The clocks of a test: seconds after its start.
struct Clock {
    wall: SystemTime,
    steady: Instant,
}

impl Clock {
    fn new() -> Self {
        Clock { wall: SystemTime::now(), steady: Instant::now() }
    }

    fn at(&self, seconds: u64) -> Moment {
        let passed = Duration::from_secs(seconds);
        Moment { wall: self.wall + passed, steady: self.steady + passed }
    }
}

const PAGE: u64 = 1;
const POPUP: u64 = 2;

fn look(window: u64, has_focus: bool, in_front: InFront) -> Look {
    Look { window, has_focus, in_front, dialog: ForeignDialog::None }
}

/// The person works in the page of the app.
fn at_work(clock: &Clock, in_front: InFront) -> AwayWatch {
    let mut watch = AwayWatch::default();
    watch.look(look(PAGE, true, in_front), clock.at(0));
    watch
}

#[test]
fn another_program_in_front_is_an_absence_and_its_length_is_known_after_it() {
    let clock = Clock::new();
    for (away, here) in [(InFront::AnotherProgram, InFront::ThisProgram), (InFront::NotSaid, InFront::NotSaid)] {
        let mut watch = at_work(&clock, here);
        assert_eq!(watch.length(clock.at(9)), Duration::ZERO, "he is here");
        watch.look(look(PAGE, false, away), clock.at(10));
        assert_eq!(watch.length(clock.at(16)), Duration::from_secs(6));
        watch.look(look(PAGE, true, here), clock.at(17));
        assert_eq!(watch.length(clock.at(40)), Duration::from_secs(7), "the last one, once he is back");
    }
}

/// A Mac's file panel and menus take the focus from the window, and the program stays the one in front. A Windows dialog too.
#[test]
fn a_dialog_or_a_menu_of_the_program_is_no_absence() {
    let clock = Clock::new();
    let mut watch = at_work(&clock, InFront::ThisProgram);
    watch.look(look(PAGE, false, InFront::ThisProgram), clock.at(1));
    assert_eq!(watch.length(clock.at(60)), Duration::ZERO);
    // from the file panel he goes to another program: that is one
    watch.look(look(PAGE, false, InFront::AnotherProgram), clock.at(60));
    assert_eq!(watch.length(clock.at(66)), Duration::from_secs(6));
}

/// The window is minimised or hidden while the program stays the active one.
#[test]
fn a_program_that_shows_no_window_is_left() {
    let clock = Clock::new();
    let mut watch = at_work(&clock, InFront::ThisProgram);
    watch.look(look(PAGE, false, InFront::AnotherProgram), clock.at(1));
    assert_eq!(watch.length(clock.at(8)), Duration::from_secs(7));
}

#[test]
fn an_own_popup_with_the_focus_is_no_absence() {
    let clock = Clock::new();
    let mut watch = at_work(&clock, InFront::NotSaid);
    watch.look(look(PAGE, false, InFront::NotSaid), clock.at(1));
    watch.look(look(POPUP, true, InFront::NotSaid), clock.at(1));
    assert_eq!(watch.length(clock.at(30)), Duration::ZERO);
    // the page looks again, without the focus: the popup still has it
    watch.look(look(PAGE, false, InFront::NotSaid), clock.at(31));
    assert_eq!(watch.length(clock.at(40)), Duration::ZERO);
    watch.look(look(POPUP, false, InFront::NotSaid), clock.at(40));
    assert_eq!(watch.length(clock.at(46)), Duration::from_secs(6), "from the popup to another program");
}

#[test]
fn a_popup_that_closes_with_the_focus_does_not_keep_it() {
    let clock = Clock::new();
    let mut watch = at_work(&clock, InFront::NotSaid);
    watch.look(look(POPUP, true, InFront::NotSaid), clock.at(1));
    watch.window_closed(POPUP, clock.at(2));
    assert_eq!(watch.length(clock.at(8)), Duration::from_secs(6));
}

/// Touch ID is a window of another program: a sign-in that ends itself for that is worse than none.
#[test]
fn the_question_of_the_system_is_no_absence() {
    let clock = Clock::new();
    for (away, here) in [(InFront::AnotherProgram, InFront::ThisProgram), (InFront::NotSaid, InFront::NotSaid)] {
        let mut watch = at_work(&clock, here);
        watch.question_opens();
        watch.look(look(PAGE, false, away), clock.at(1));
        assert_eq!(watch.length(clock.at(50)), Duration::ZERO, "it is open");
        watch.question_closes(clock.at(50));
        // the focus is back a moment later
        watch.look(look(PAGE, true, here), clock.at(50));
        assert_eq!(watch.length(clock.at(90)), Duration::ZERO);
    }
}

/// He signed out by an absence and signs in again: the old length does not count for the focus that the question takes and gives back.
#[test]
fn an_old_absence_is_forgotten_when_the_focus_goes_the_next_time() {
    let clock = Clock::new();
    let mut watch = at_work(&clock, InFront::ThisProgram);
    watch.look(look(PAGE, false, InFront::AnotherProgram), clock.at(1));
    watch.look(look(PAGE, true, InFront::ThisProgram), clock.at(11));
    assert_eq!(watch.length(clock.at(12)), Duration::from_secs(10));
    watch.question_opens();
    watch.look(look(PAGE, false, InFront::AnotherProgram), clock.at(12));
    assert_eq!(watch.length(clock.at(12)), Duration::ZERO);
    watch.question_closes(clock.at(13));
    watch.look(look(PAGE, true, InFront::ThisProgram), clock.at(13));
    assert_eq!(watch.length(clock.at(13)), Duration::ZERO);

    watch.look(look(PAGE, false, InFront::AnotherProgram), clock.at(20));
    watch.look(look(PAGE, true, InFront::ThisProgram), clock.at(30));
    // a menu
    watch.look(look(PAGE, false, InFront::ThisProgram), clock.at(31));
    watch.look(look(PAGE, true, InFront::ThisProgram), clock.at(32));
    assert_eq!(watch.length(clock.at(33)), Duration::ZERO);
}

#[test]
fn who_goes_away_while_the_question_is_open_is_away_from_its_end() {
    let clock = Clock::new();
    let mut watch = at_work(&clock, InFront::ThisProgram);
    watch.question_opens();
    watch.look(look(PAGE, false, InFront::AnotherProgram), clock.at(1));
    watch.question_closes(clock.at(20));
    assert_eq!(watch.length(clock.at(26)), Duration::from_secs(6));
}

/// A question or a dialog that nobody answers: after two minutes the person is away, since the moment he went.
#[test]
fn a_question_that_is_left_open_holds_for_two_minutes() {
    let clock = Clock::new();
    for dialog in [ForeignDialog::None, ForeignDialog::Open] {
        let mut watch = at_work(&clock, InFront::ThisProgram);
        if dialog == ForeignDialog::None {
            watch.question_opens();
        }
        let gone = Look { dialog, ..look(PAGE, false, InFront::AnotherProgram) };
        watch.look(gone, clock.at(1));
        // he comes back in between: the time begins anew
        watch.look(Look { dialog, ..look(PAGE, true, InFront::ThisProgram) }, clock.at(60));
        watch.look(gone, clock.at(61));
        watch.look(gone, clock.at(181));
        assert_eq!(watch.length(clock.at(181)), Duration::ZERO, "{dialog:?}");
        watch.look(gone, clock.at(182));
        assert_eq!(watch.length(clock.at(182)), Duration::from_secs(121), "{dialog:?}");
    }
}

/// Work that runs by itself reads the keyring: that keeps nobody at the app who left it.
#[test]
fn a_question_does_not_end_an_absence_that_runs() {
    let clock = Clock::new();
    let mut watch = at_work(&clock, InFront::ThisProgram);
    watch.look(look(PAGE, false, InFront::AnotherProgram), clock.at(1));
    watch.question_opens();
    watch.question_closes(clock.at(4));
    watch.look(Look { dialog: ForeignDialog::Open, ..look(PAGE, false, InFront::AnotherProgram) }, clock.at(5));
    assert_eq!(watch.length(clock.at(8)), Duration::from_secs(7));
}

/// The file dialog of another program (a picker that the person chose) is the app's own dialog.
#[test]
fn a_file_dialog_of_another_program_is_no_absence() {
    let clock = Clock::new();
    let mut watch = at_work(&clock, InFront::ThisProgram);
    let picker = Look { dialog: ForeignDialog::Open, ..look(PAGE, false, InFront::AnotherProgram) };
    watch.look(picker, clock.at(1));
    watch.look(picker, clock.at(30));
    assert_eq!(watch.length(clock.at(30)), Duration::ZERO);
    watch.look(look(PAGE, true, InFront::ThisProgram), clock.at(31));
    assert_eq!(watch.length(clock.at(31)), Duration::ZERO);
}

#[test]
fn a_program_that_starts_behind_another_one_was_not_left() {
    let clock = Clock::new();
    let mut watch = AwayWatch::default();
    watch.look(look(PAGE, false, InFront::AnotherProgram), clock.at(0));
    assert_eq!(watch.length(clock.at(60)), Duration::ZERO);
}

/// The computer slept behind another program: the wall clock knows of it.
#[test]
fn a_sleep_counts() {
    let clock = Clock::new();
    let mut watch = at_work(&clock, InFront::ThisProgram);
    watch.look(look(PAGE, false, InFront::AnotherProgram), clock.at(1));
    let woke = Moment { wall: clock.at(3600).wall, steady: clock.at(2).steady };
    assert_eq!(watch.length(woke), Duration::from_secs(3599));
}

/// The browser is in front with a sign-in that the app began: at the app, until the answer is there.
#[test]
fn a_sign_in_in_the_browser_is_no_absence_until_its_answer_comes() {
    let clock = Clock::new();
    for (away, here) in [
        (InFront::AnotherProgram, InFront::ThisProgram),
        (InFront::NotSaid, InFront::NotSaid),
    ] {
        let mut watch = at_work(&clock, here);
        watch.sign_in_begins(clock.at(1));
        watch.look(look(PAGE, false, away), clock.at(1));
        watch.look(look(PAGE, false, away), clock.at(31));
        assert_eq!(watch.length(clock.at(31)), Duration::ZERO);
        watch.sign_in_ends(clock.at(40));
        assert_eq!(
            watch.length(clock.at(46)),
            Duration::from_secs(6),
            "the person stayed in the browser"
        );
        watch.look(look(PAGE, true, here), clock.at(47));

        watch.look(look(PAGE, false, away), clock.at(50));
        assert_eq!(
            watch.length(clock.at(56)),
            Duration::from_secs(6),
            "a link that is only opened"
        );
    }
}

/// A tab that was closed on a computer: nobody tells, and the app waits for minutes. That holds nothing after two of them.
#[test]
fn a_sign_in_that_takes_too_long_holds_nothing_any_more() {
    let clock = Clock::new();
    let mut watch = at_work(&clock, InFront::ThisProgram);
    watch.sign_in_begins(clock.at(0));
    watch.look(look(PAGE, false, InFront::AnotherProgram), clock.at(2));
    watch.look(look(PAGE, false, InFront::AnotherProgram), clock.at(120));
    assert_eq!(watch.length(clock.at(120)), Duration::ZERO);
    watch.look(look(PAGE, false, InFront::AnotherProgram), clock.at(121));
    assert_eq!(
        watch.length(clock.at(121)),
        Duration::from_secs(119),
        "from where it would have begun"
    );

    watch.look(look(PAGE, true, InFront::ThisProgram), clock.at(130));
    watch.look(look(PAGE, false, InFront::AnotherProgram), clock.at(140));
    watch.look(look(PAGE, false, InFront::AnotherProgram), clock.at(146));
    assert_eq!(
        watch.length(clock.at(146)),
        Duration::from_secs(6),
        "still waited for, and held no more"
    );
}

/// The fingerprint or a file dialog, while the app still waits for a sign-in that nobody finished: they end as every other one, also
/// when the time of the sign-in runs out while they are open.
#[test]
fn a_forgotten_sign_in_makes_no_absence_of_a_question_or_a_dialog() {
    let clock = Clock::new();
    for opens in [110, 201] {
        let mut watch = at_work(&clock, InFront::ThisProgram);
        watch.sign_in_begins(clock.at(0));
        watch.look(look(PAGE, true, InFront::ThisProgram), clock.at(10));
        watch.question_opens();
        watch.look(look(PAGE, false, InFront::AnotherProgram), clock.at(opens));
        watch.question_closes(clock.at(opens + 20));
        watch.look(look(PAGE, true, InFront::ThisProgram), clock.at(opens + 20));
        assert_eq!(
            watch.length(clock.at(opens + 30)),
            Duration::ZERO,
            "question at {opens}"
        );

        let mut watch = at_work(&clock, InFront::ThisProgram);
        watch.sign_in_begins(clock.at(0));
        watch.look(look(PAGE, true, InFront::ThisProgram), clock.at(10));
        let open = Look {
            dialog: ForeignDialog::Open,
            ..look(PAGE, false, InFront::AnotherProgram)
        };
        watch.look(open, clock.at(opens));
        // closed, and the focus is not back yet
        watch.look(
            look(PAGE, false, InFront::AnotherProgram),
            clock.at(opens + 20),
        );
        watch.look(look(PAGE, true, InFront::ThisProgram), clock.at(opens + 20));
        assert_eq!(
            watch.length(clock.at(opens + 30)),
            Duration::ZERO,
            "dialog at {opens}"
        );
    }
}
