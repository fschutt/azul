//! What the credential that a question names says about the one who asks: `last::classify` and
//! `last::after`, with nothing but the row of a device. (The same over the whole refresh is in
//! `refresh_tests`.)

use azlin_regbase::CredentialNonce;
use azlin_seams::RestoreEpoch;

use crate::rows::{DeviceRow, LastGiven};
use crate::session::last::{after, classify};
use crate::session::Match;
use crate::testkit::{Fixture, SeededRng};

use super::support::{day, device_row, nonce};

/// The row says: the question before named `named` and got `gave`.
fn given(named: Option<u8>, gave: u8, restores: u64) -> LastGiven {
    LastGiven {
        named: named.map(nonce),
        gave: nonce(gave),
        restores: RestoreEpoch::new(restores),
    }
}

/// The row of a device that has never asked.
fn new_device() -> DeviceRow {
    let fx = Fixture::personal();
    device_row(&fx, fx.device)
}

/// A question that names the credential `named` and gets `gives`, on this day.
fn asks(row: DeviceRow, named: Option<u8>, gives: u8, on: i64) -> DeviceRow {
    after(
        row,
        named.map(nonce),
        nonce(gives),
        RestoreEpoch::ZERO,
        day(on),
    )
}

#[test]
fn a_question_is_judged_by_the_credential_that_it_names() {
    let four_then_five = || Some(given(Some(4), 5, 0));
    let none_then_five = || Some(given(None, 5, 0));
    let cases = [
        ("a new device", None, None, Match::First),
        ("a new device names one", None, Some(4), Match::First),
        ("the answer came", four_then_five(), Some(5), Match::Current),
        (
            "the answer was lost",
            four_then_five(),
            Some(4),
            Match::LostAnswer,
        ),
        (
            "an older one, or a made up one",
            four_then_five(),
            Some(3),
            Match::Reused,
        ),
        (
            "none, from a device that had one",
            four_then_five(),
            None,
            Match::Reused,
        ),
        (
            "the very first answer came",
            none_then_five(),
            Some(5),
            Match::Current,
        ),
        (
            "the very first answer was lost",
            none_then_five(),
            None,
            Match::LostAnswer,
        ),
        (
            "one that nobody was given",
            none_then_five(),
            Some(4),
            Match::Reused,
        ),
    ];
    for (what, row, named, expected) in cases {
        let got = classify(row.as_ref(), named.map(nonce), RestoreEpoch::ZERO);
        assert_eq!(got, expected, "{what}");
    }
}

/// The registry was set back to the backup of yesterday. It does not know what it gave out since, so it
/// says nothing about any device until that device has asked once more.
#[test]
fn after_a_restore_every_device_is_new_again() {
    let row = given(Some(4), 5, 1);
    for named in [None, Some(3), Some(4), Some(5), Some(9)] {
        let named = named.map(nonce);
        let restored = RestoreEpoch::new(2);
        assert_eq!(classify(Some(&row), named, restored), Match::First);
        let next = LastGiven {
            named,
            gave: nonce(10),
            restores: restored,
        };
        assert_eq!(
            classify(Some(&next), Some(nonce(10)), restored),
            Match::Current,
            "from then on it is judged as before"
        );
        assert_eq!(
            classify(Some(&next), Some(nonce(11)), restored),
            Match::Reused
        );
    }
}

/// A question changes three things in the row: which credentials it was about, the day the device was seen,
/// and, for a copy of the key only, the day of that.
#[test]
fn a_question_leaves_the_rest_of_the_row_alone() {
    let first = new_device();
    let seen = DeviceRow {
        last_given: Some(given(None, 5, 0)),
        last_seen: day(3),
        ..first.clone()
    };
    assert_eq!(asks(first, None, 5, 3), seen);
    // the answer came
    let next = DeviceRow {
        last_given: Some(given(Some(5), 6, 0)),
        last_seen: day(4),
        ..seen.clone()
    };
    assert_eq!(asks(seen.clone(), Some(5), 6, 4), next);
    // somebody else has asked
    let twice = DeviceRow {
        twice_on: Some(day(4)),
        last_given: Some(given(Some(2), 6, 0)),
        ..next
    };
    assert_eq!(asks(seen, Some(2), 6, 4), twice);
    // the line stays when the next question is a good one, and it names the newest such day
    let later = asks(twice, Some(6), 7, 8);
    assert_eq!(later.twice_on, Some(day(4)));
    assert_eq!(asks(later, Some(1), 8, 9).twice_on, Some(day(9)));
}

/// The example of the module: the laptop and a copy of its key, both from the credential 4.
#[test]
fn a_copy_shows_when_the_first_of_the_two_asks_again() {
    let row = asks(new_device(), None, 4, 0);
    let row = asks(row, Some(4), 5, 1);
    let row = asks(row, Some(4), 6, 1);
    assert_eq!(row.twice_on, None, "it looks like a lost answer");
    let row = asks(row, Some(5), 7, 2);
    assert_eq!(row.twice_on, Some(day(2)));
}

/// One computer with a copy of the key.
struct Computer {
    /// The credential that it got last.
    holds: Option<CredentialNonce>,
}

impl Computer {
    /// It asks. Its answer comes, or is lost on the way. Returns what the row says about the question.
    fn asks(&mut self, row: &mut DeviceRow, gives: u8, answer_comes: bool) -> Match {
        let restores = RestoreEpoch::ZERO;
        let says = classify(row.last_given.as_ref(), self.holds, restores);
        *row = after(row.clone(), self.holds, nonce(gives), restores, day(1));
        if answer_comes {
            self.holds = Some(nonce(gives));
        }
        says
    }
}

/// A laptop loses as many answers as it likes, in any order. No question of it looks like a copy.
#[test]
fn one_computer_never_looks_like_two() {
    let start = new_device();
    for seed in 0..500 {
        let mut rng = SeededRng::new(seed);
        let mut row = start.clone();
        let mut laptop = Computer { holds: None };
        for step in 0..60 {
            let says = laptop.asks(&mut row, step, rng.below(3) > 0);
            assert_ne!(says, Match::Reused, "seed {seed}, question {step}");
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
        let mut row = asks(start.clone(), None, 200, 0);
        let copy = || Computer {
            holds: Some(nonce(200)),
        };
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
