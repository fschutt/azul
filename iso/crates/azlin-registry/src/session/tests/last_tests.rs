//! What a question says about the one who asks: `last::classify` and `last::after`, with nothing but the row
//! of a device. (The same over the whole refresh is in `refresh_tests`.)

use azlin_regbase::CredentialNonce;
use azlin_seams::RestoreEpoch;

use crate::rows::{DeviceRow, LastGiven, LostCredential};
use crate::session::last::{after, classify, After, Asked, MAX_LOST};
use crate::session::Match;
use crate::testkit::{Fixture, SeededRng};

use super::support::{day, device_row, nonce};

/// The row says: the last question named `named`, was number `attempt`, and got `gave`. No answer was lost.
fn given(named: Option<u8>, attempt: u32, gave: u8) -> LastGiven {
    LastGiven {
        named: named.map(nonce),
        attempt,
        gave: nonce(gave),
        restores: RestoreEpoch::ZERO,
        lost: Vec::new(),
    }
}

/// The answer with this credential was lost, and the device asked again on that day.
fn lost(credential: u8, on: i64) -> LostCredential {
    LostCredential {
        credential: nonce(credential),
        on: day(on),
    }
}

/// The row of a device that has never asked.
fn new_device() -> DeviceRow {
    let fx = Fixture::personal();
    device_row(&fx, fx.device)
}

/// Question number `attempt` with the credential `named`, on this day. `gives` is ready for it.
fn asks(row: DeviceRow, named: Option<u8>, attempt: u32, gives: u8, on: i64) -> After {
    let asked = Asked::new(named.map(nonce), attempt);
    after(row, asked, nonce(gives), RestoreEpoch::ZERO, day(on))
}

/// The same, for a question that gets its credential: the row then.
fn gets(row: DeviceRow, named: Option<u8>, attempt: u32, gives: u8, on: i64) -> DeviceRow {
    match asks(row, named, attempt, gives, on) {
        After::Gives(row) => row,
        After::NotTheNewest { attempt } => panic!("the row is at question {attempt}"),
    }
}

/// The credentials that the row calls lost.
fn lost_in(row: &DeviceRow) -> &[LostCredential] {
    &row.last_given.as_ref().unwrap().lost
}

#[test]
fn a_question_is_judged_by_the_credential_that_it_names_and_by_its_number() {
    // the question before named 4, was the third one with it, and got 5
    let row = || Some(given(Some(4), 3, 5));
    // it was the very first one
    let first = || Some(given(None, 1, 5));
    let used_up = || Some(given(Some(4), u32::MAX, 5));
    let late = Match::NotTheNewest { attempt: 3 };
    let cases = [
        ("a new device", None, None, 1, Match::First),
        ("a new device names one", None, Some(4), 1, Match::First),
        ("the answer came", row(), Some(5), 1, Match::Current),
        ("a lost answer", row(), Some(4), 4, Match::LostAnswer),
        ("two lost ones", row(), Some(4), 9, Match::LostAnswer),
        ("the same question", row(), Some(4), 3, late),
        ("one before it", row(), Some(4), 1, late),
        ("an older credential", row(), Some(3), 4, Match::Reused),
        ("none, but it had one", row(), None, 4, Match::Reused),
        ("the first answer came", first(), Some(5), 1, Match::Current),
        ("it was lost", first(), None, 2, Match::LostAnswer),
        ("a made up one", first(), Some(4), 1, Match::Reused),
        (
            "no higher number",
            used_up(),
            Some(4),
            u32::MAX,
            Match::NumbersUsedUp,
        ),
        (
            "a program that counts anew",
            used_up(),
            Some(4),
            1,
            Match::NumbersUsedUp,
        ),
        ("its answer came", used_up(), Some(5), 1, Match::Current),
    ];
    for (what, row, named, attempt, expected) in cases {
        let asked = Asked::new(named.map(nonce), attempt);
        let got = classify(row.as_ref(), asked, RestoreEpoch::ZERO);
        assert_eq!(got, expected, "{what}");
    }
}

/// The registry was set back to the backup of yesterday. It does not know what it gave out since, so it
/// says nothing about any device until that device has asked once more.
#[test]
fn after_a_restore_every_device_is_new_again() {
    let restored = RestoreEpoch::new(1);
    for named in [None, Some(3), Some(4), Some(5), Some(9)] {
        let first = Asked::new(named.map(nonce), 1);
        let row = DeviceRow {
            last_given: Some(given(Some(4), 7, 5)),
            ..new_device()
        };
        let before = row.last_given.as_ref();
        assert_eq!(classify(before, first, restored), Match::First);
        let After::Gives(row) = after(row, first, nonce(10), restored, day(1)) else {
            panic!("a first question gets its credential");
        };
        assert_eq!(row.twice_on, None);
        // from then on it is judged as before
        let judged = |named| {
            let asked = Asked::new(Some(nonce(named)), 1);
            classify(row.last_given.as_ref(), asked, restored)
        };
        assert_eq!(judged(10), Match::Current);
        assert_eq!(judged(11), Match::Reused);
    }
}

/// A question changes three things in the row: what it was about, the day the device was seen, and, for a copy
/// of the key only, the day of that.
#[test]
fn a_question_leaves_the_rest_of_the_row_alone() {
    let first = new_device();
    let seen = DeviceRow {
        last_given: Some(given(None, 1, 5)),
        last_seen: day(3),
        ..first.clone()
    };
    assert_eq!(gets(first, None, 1, 5, 3), seen);
    // the answer came
    let next = DeviceRow {
        last_given: Some(given(Some(5), 1, 6)),
        last_seen: day(4),
        ..seen.clone()
    };
    assert_eq!(gets(seen.clone(), Some(5), 1, 6, 4), next);
    // the answer was lost
    let again = DeviceRow {
        last_given: Some(LastGiven {
            lost: vec![lost(5, 4)],
            ..given(None, 2, 6)
        }),
        ..next.clone()
    };
    assert_eq!(gets(seen.clone(), None, 2, 6, 4), again);
    // somebody else has asked
    let twice = DeviceRow {
        twice_on: Some(day(4)),
        last_given: Some(given(Some(2), 1, 6)),
        ..next
    };
    assert_eq!(gets(seen, Some(2), 1, 6, 4), twice);
    // the line stays when the next question is a good one, and it names the newest such day
    let later = gets(twice, Some(6), 1, 7, 8);
    assert_eq!(later.twice_on, Some(day(4)));
    assert_eq!(gets(later, Some(1), 1, 8, 9).twice_on, Some(day(9)));
}

/// The example of the module: the laptop and a copy of its key, both from the credential 4.
#[test]
fn a_copy_shows_when_the_first_of_the_two_asks_again() {
    let row = gets(new_device(), None, 1, 4, 0);
    let row = gets(row, Some(4), 1, 5, 1);
    // the copy counts from 1 too, and hears where the row is
    let at_one = After::NotTheNewest { attempt: 1 };
    assert_eq!(asks(row.clone(), Some(4), 1, 6, 1), at_one);
    let row = gets(row, Some(4), 2, 6, 1);
    assert_eq!(row.twice_on, None, "it looks like a lost answer");
    assert!(row.is_lost(&nonce(5)) && !row.is_lost(&nonce(6)));
    let row = gets(row, Some(5), 1, 7, 2);
    assert_eq!(row.twice_on, Some(day(2)));
}

/// Somebody with a copy of the key knows the rule, and asks with the highest number there is. When the laptop asks,
/// his credential does not count as lost then. So the person hears of it at once.
#[test]
fn a_copy_that_asks_with_the_highest_number_is_a_line_too() {
    let row = gets(new_device(), None, 1, 4, 0);
    let row = gets(row, Some(4), u32::MAX, 5, 1);
    assert_eq!(row.twice_on, None, "nobody else has asked yet");
    let laptop = gets(row, Some(4), 1, 6, 2);
    assert_eq!(laptop.twice_on, Some(day(2)));
    assert!(!laptop.is_lost(&nonce(5)));
}

/// A laptop and a copy of its key ask in turns. Once it looks like a lost answer. After that it is a line for the
/// person, and neither of them ends the credential of the other one.
#[test]
fn two_computers_do_not_throw_each_other_out() {
    let row = gets(new_device(), None, 1, 4, 0);
    let row = gets(row, Some(4), 1, 5, 1);
    let mut row = gets(row, Some(4), 2, 6, 1);
    // each of them names the credential that it got itself, one after the other, for a while
    let (mut mine, mut theirs) = (5, 6);
    for gives in 7..60 {
        row = gets(row, Some(mine), 1, gives, 1);
        (mine, theirs) = (theirs, gives);
        for good in [mine, theirs] {
            assert!(!row.is_lost(&nonce(good)), "{good} after {gives}");
        }
    }
    assert_eq!(row.twice_on, Some(day(1)));
    assert_eq!(lost_in(&row), [lost(5, 1)]);
}

/// A lost credential is over after twelve hours, so the row can forget it. It keeps the last four for two days.
#[test]
fn the_row_forgets_a_lost_credential_after_two_days() {
    let row = gets(new_device(), None, 1, 10, 0);
    let row = gets(row, None, 2, 11, 0);
    let row = gets(row, None, 3, 12, 1);
    assert_eq!(lost_in(&row), [lost(10, 0), lost(11, 1)]);
    // any next question tidies up, not only one after a lost answer
    let next = gets(row.clone(), Some(12), 1, 13, 1);
    assert_eq!(lost_in(&next), [lost(10, 0), lost(11, 1)]);
    let next = gets(row.clone(), Some(12), 1, 13, 2);
    assert_eq!(lost_in(&next), [lost(11, 1)]);
    let next = gets(row.clone(), Some(12), 1, 13, 3);
    assert!(lost_in(&next).is_empty());
    // the clock of the servers was a day ahead and is right again
    let next = gets(row, Some(12), 1, 13, -1);
    assert_eq!(lost_in(&next).len(), 2);

    let mut row = gets(new_device(), None, 1, 20, 0);
    for attempt in 2..=7 {
        row = gets(row, None, attempt, 19 + u8::try_from(attempt).unwrap(), 0);
    }
    assert_eq!(MAX_LOST, 4);
    let last_four = [lost(22, 0), lost(23, 0), lost(24, 0), lost(25, 0)];
    assert_eq!(lost_in(&row), last_four);
}

/// At the highest number each question counts and none ends a credential. No device counts that far by itself,
/// so there is a line for the person. The next credential starts the count anew.
#[test]
fn at_the_highest_number_each_question_gets_a_credential() {
    let row = gets(new_device(), None, 1, 4, 0);
    let row = gets(row, Some(4), 2, 5, 0);
    let mut row = gets(row, Some(4), u32::MAX, 6, 0);
    assert_eq!(lost_in(&row), [lost(5, 0)]);
    for (attempt, gives) in [(u32::MAX, 7), (1, 8), (u32::MAX - 1, 9), (0, 10)] {
        row = gets(row, Some(4), attempt, gives, 0);
        let expected = LastGiven {
            lost: vec![lost(5, 0)],
            ..given(Some(4), u32::MAX, gives)
        };
        assert_eq!(row.last_given, Some(expected));
        assert_eq!(row.twice_on, Some(day(0)));
    }
    let row = gets(row, Some(10), 1, 11, 0);
    assert_eq!(row.last_given.as_ref().unwrap().attempt, 1);
    let late = After::NotTheNewest { attempt: 1 };
    assert_eq!(asks(row, Some(10), 1, 12, 0), late);
}

/// One computer with a copy of the key.
struct Computer {
    /// The credential that it got last.
    holds: Option<CredentialNonce>,
    /// How often it has asked with it.
    asked: u32,
}

impl Computer {
    fn with(holds: Option<CredentialNonce>) -> Computer {
        Computer { holds, asked: 0 }
    }

    /// It asks, and once more when the row is at a higher number already. Its answer comes, or is lost on the
    /// way. Returns what the row says about the question that counted.
    fn asks(&mut self, row: &mut DeviceRow, gives: u8, answer_comes: bool) -> Match {
        let restores = RestoreEpoch::ZERO;
        loop {
            self.asked += 1;
            let asked = Asked::new(self.holds, self.asked);
            let says = classify(row.last_given.as_ref(), asked, restores);
            match after(row.clone(), asked, nonce(gives), restores, day(1)) {
                After::NotTheNewest { attempt } => {
                    assert_eq!(says, Match::NotTheNewest { attempt });
                    assert!(attempt >= self.asked);
                    self.asked = attempt;
                }
                After::Gives(next) => {
                    *row = next;
                    if answer_comes {
                        *self = Computer::with(Some(nonce(gives)));
                    }
                    return says;
                }
            }
        }
    }
}

/// A laptop loses as many answers as it likes, in any order, and starts its program anew in between. No
/// question of it looks like a copy, and the credential that it holds is always good.
#[test]
fn one_computer_never_looks_like_two() {
    let start = new_device();
    for seed in 0..500 {
        let mut rng = SeededRng::new(seed);
        let mut row = start.clone();
        let mut laptop = Computer::with(None);
        for step in 0..60 {
            if rng.below(5) == 0 {
                laptop.asked = 0;
            }
            let says = laptop.asks(&mut row, step, rng.below(3) > 0);
            assert_ne!(says, Match::Reused, "seed {seed}, question {step}");
            let is_lost = laptop.holds.is_some_and(|holds| row.is_lost(&holds));
            assert!(!is_lost, "seed {seed}, question {step}");
        }
        assert_eq!(row.twice_on, None, "seed {seed}");
    }
}

/// Two computers with one key: one of them gets an answer, then the other one asks. The next question of the
/// first one is seen, whatever else was lost.
#[test]
fn two_computers_are_seen_when_they_take_turns() {
    let start = new_device();
    let mut seen = 0;
    for seed in 0..500 {
        let mut rng = SeededRng::new(0x7000 + seed);
        let mut row = gets(start.clone(), None, 1, 200, 0);
        let copy = || Computer::with(Some(nonce(200)));
        let mut both = [copy(), copy()];
        // whose question the newest answer went to, and whether the other one has asked since
        let mut newest: Option<(usize, bool)> = None;
        for step in 0..60 {
            let who = usize::from(rng.below(2) == 1);
            let answer_comes = rng.below(3) > 0;
            let says = both[who].asks(&mut row, step, answer_comes);
            if newest == Some((who, true)) {
                assert_eq!(says, Match::Reused, "seed {seed}, question {step}");
                seen += 1;
            }
            newest = match newest {
                Some((other, _)) if other != who && !answer_comes => Some((other, true)),
                None if !answer_comes => None,
                Some(_) | None => Some((who, false)),
            };
        }
    }
    assert!(seen > 1_000, "{seen} questions were judged");
}
