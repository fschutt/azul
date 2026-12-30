//! One round of answers, and what follows from it for the clock of this server.

use super::*;
use crate::testing::{
    ahead, behind, good_round, ms, pool, signed, steady, Dice, DAY, HOUR, NOON, SECOND,
};

const RULES: SourceRules = SourceRules::PLAN;
const YEAR: Millis = Millis::new(365 * 86_400_000);

fn round(readings: &[SourceReading]) -> SourceCheck {
    assess_sources(readings, steady(0), &RULES)
}

fn at(readings: &[(u16, WallTime)]) -> SourceCheck {
    let readings: Vec<_> = readings
        .iter()
        .map(|(operator, time)| signed(*operator, *time, steady(0)))
        .collect();
    round(&readings)
}

fn ids(numbers: &[u16]) -> Vec<SourceId> {
    numbers
        .iter()
        .map(|number| SourceId::new(*number))
        .collect()
}

#[test]
fn one_operator_that_lies_does_not_move_the_time() {
    let lie = NOON.later(YEAR);
    let check = at(&[
        (1, NOON),
        (2, NOON.later(SECOND)),
        (3, lie),
        (4, NOON.later(SECOND)),
        (5, NOON),
    ]);
    assert_eq!(check.says(), SourcesSay::Time(NOON.later(SECOND)));
    assert_eq!(check.outliers(), ids(&[3]));

    // Whatever one of three says, and wherever the lie is, the time is one that an honest operator said.
    let mut dice = Dice::new(7);
    for _ in 0..500 {
        let lie = WallTime::from_millis(ms(dice.next() >> 8));
        let honest = [NOON, NOON.later(ms(dice.below(3_000)))];
        let SourcesSay::Time(time) = at(&[(1, honest[0]), (2, lie), (3, honest[1])]).says() else {
            panic!("two honest operators of three agree");
        };
        assert!(time >= honest[0] && time <= honest[1]);
    }
}

#[test]
fn two_of_five_that_tell_the_same_lie_do_not_move_the_time() {
    let lie = NOON.later(YEAR);
    let check = at(&[(1, lie), (2, NOON), (3, NOON), (4, lie), (5, NOON)]);
    assert_eq!(check.says(), SourcesSay::Time(NOON));
    assert_eq!(check.outliers(), ids(&[1, 4]));

    // Three of five that lie together win. More than half of the operators have to be honest; no rule changes that.
    assert_eq!(
        at(&[(1, lie), (2, lie), (3, lie), (4, NOON), (5, NOON)]).says(),
        SourcesSay::Time(lie)
    );
}

#[test]
fn half_of_the_operators_is_not_enough() {
    let lie = NOON.later(YEAR);
    let check = at(&[(1, NOON), (2, NOON), (3, lie), (4, lie)]);
    assert_eq!(check.says(), SourcesSay::Unknown(NoTime::SourcesDisagree));

    // Three that all say something else.
    let check = at(&[(1, NOON), (2, NOON.later(HOUR)), (3, NOON.later(DAY))]);
    assert_eq!(check.says(), SourcesSay::Unknown(NoTime::SourcesDisagree));
    assert_eq!(check.outliers(), ids(&[1, 3]));
}

#[test]
fn operators_count_and_servers_do_not() {
    let of = |operator: u16, source: u16| SourceReading {
        source: SourceId::new(source),
        ..signed(operator, NOON, steady(0))
    };
    // Three servers of one company.
    let check = round(&[of(1, 1), of(1, 2), of(1, 3)]);
    assert_eq!(
        check.says(),
        SourcesSay::Unknown(NoTime::TooFewOperators {
            heard: 1,
            needed: 3
        })
    );
    // Five servers of two companies.
    let check = round(&[of(1, 1), of(1, 2), of(2, 3), of(2, 4), of(2, 5)]);
    assert_eq!(
        check.says(),
        SourcesSay::Unknown(NoTime::TooFewOperators {
            heard: 2,
            needed: 3
        })
    );
    // Three companies.
    assert_eq!(
        round(&[of(1, 1), of(2, 2), of(3, 3)]).says(),
        SourcesSay::Time(NOON)
    );
}

#[test]
fn an_operator_with_many_servers_has_one_voice() {
    // Four servers of operator 9 lie. They are one voice of four.
    let lie = NOON.later(YEAR);
    let mut readings: Vec<_> = (0..4)
        .map(|n| SourceReading {
            source: SourceId::new(90 + n),
            ..signed(9, lie, steady(0))
        })
        .collect();
    readings.extend([
        signed(1, NOON, steady(0)),
        signed(2, NOON, steady(0)),
        signed(3, NOON, steady(0)),
    ]);
    let check = round(&readings);
    assert_eq!(check.says(), SourcesSay::Time(NOON));
    assert_eq!(check.outliers(), ids(&[90, 91, 92, 93]));
}

#[test]
fn pools_have_no_voice() {
    // Any number of pools does not replace a signed operator.
    let mut readings: Vec<_> = (0..20).map(|n| pool(n, NOON, steady(0))).collect();
    readings.extend([signed(1, NOON, steady(0)), signed(2, NOON, steady(0))]);
    assert_eq!(
        round(&readings).says(),
        SourcesSay::Unknown(NoTime::TooFewOperators {
            heard: 2,
            needed: 3
        })
    );

    // All pools lie together, as they would when somebody sits on the line: the time stays, and the report names them.
    let lie = NOON.later(HOUR);
    let check = round(&[
        pool(1, lie, steady(0)),
        pool(2, lie, steady(0)),
        pool(3, lie, steady(0)),
        pool(4, lie, steady(0)),
        signed(1, NOON, steady(0)),
        signed(2, NOON, steady(0)),
        signed(3, NOON, steady(0)),
    ]);
    assert_eq!(check.says(), SourcesSay::Time(NOON));
    assert_eq!(check.pools(), PoolsSay::TooFew { fit: 0 });
    assert_eq!(check.outliers(), ids(&[101, 102, 103, 104]));

    assert_eq!(good_round(NOON, steady(0)).pools(), PoolsSay::Fit);
}

#[test]
fn answers_fit_when_the_times_they_allow_overlap() {
    // Each is exact to three seconds: six seconds apart touch, and a thousandth more does not.
    let near = NOON.later(ms(6_000));
    assert_eq!(at(&[(1, NOON), (2, NOON), (3, near)]).outliers(), ids(&[]));
    let far = NOON.later(ms(6_001));
    assert_eq!(at(&[(1, NOON), (2, NOON), (3, far)]).outliers(), ids(&[3]));
}

#[test]
fn an_answer_that_allows_every_time_does_not_count() {
    let vague = SourceReading {
        radius: RULES.radius.saturating_add(ms(1)),
        ..signed(3, NOON, steady(0))
    };
    let check = round(&[
        signed(1, NOON, steady(0)),
        signed(2, NOON, steady(0)),
        vague,
    ]);
    assert_eq!(
        check.says(),
        SourcesSay::Unknown(NoTime::TooFewOperators {
            heard: 2,
            needed: 3
        })
    );
    assert_eq!(check.outliers(), ids(&[3]));
}

#[test]
fn answers_are_carried_on_to_the_same_moment() {
    // The three answers came twenty seconds apart. All of them say the same when the way to the moment of the check is added.
    let now = steady(40_000);
    let readings = [
        signed(1, NOON, steady(0)),
        signed(2, NOON.later(ms(20_000)), steady(20_000)),
        signed(3, NOON.later(ms(40_000)), steady(40_000)),
    ];
    let check = assess_sources(&readings, now, &RULES);
    assert_eq!(check.says(), SourcesSay::Time(NOON.later(ms(40_000))));
    assert_eq!(check.outliers(), ids(&[]));
}

#[test]
fn answers_of_another_round_do_not_count() {
    let now = steady(100_000);
    let old = signed(1, NOON, steady(39_999));
    let from_the_future = signed(2, NOON, steady(100_001));
    let check = assess_sources(&[old, from_the_future, signed(3, NOON, now)], now, &RULES);
    assert_eq!(
        check.says(),
        SourcesSay::Unknown(NoTime::TooFewOperators {
            heard: 1,
            needed: 3
        })
    );
    assert_eq!(check.outliers(), ids(&[1, 2]));
}

#[test]
fn a_round_has_a_largest_size() {
    let many = |count: usize| -> Vec<_> {
        (0..count)
            .map(|n| signed(u16::try_from(n).unwrap(), NOON, steady(0)))
            .collect()
    };
    assert_eq!(round(&many(MAX_READINGS)).says(), SourcesSay::Time(NOON));
    assert_eq!(
        round(&many(MAX_READINGS + 1)).says(),
        SourcesSay::Unknown(NoTime::TooManyReadings)
    );
}

#[test]
fn ten_seconds_off_the_signed_time_is_too_far() {
    let check = good_round(NOON, steady(0));
    let health = |wall: WallTime| check.health(wall, steady(0), &RULES);
    assert_eq!(
        health(NOON.later(ms(10_000))),
        ClockHealth::Trusted(ahead(ms(10_000)))
    );
    assert_eq!(
        health(NOON.earlier(ms(10_000))),
        ClockHealth::Trusted(behind(ms(10_000)))
    );
    assert_eq!(
        health(NOON.later(ms(10_001))),
        ClockHealth::Untrusted(UntrustedWhy::TooFarOff(ahead(ms(10_001))))
    );
    assert_eq!(
        health(NOON.earlier(ms(10_001))),
        ClockHealth::Untrusted(UntrustedWhy::TooFarOff(behind(ms(10_001))))
    );
}

#[test]
fn a_clock_that_jumps_is_noticed_before_the_next_round() {
    let check = good_round(NOON, steady(0));
    // Half an hour later, by a steady clock.
    let now = steady(1_800_000);
    let true_time = NOON.later(ms(1_800_000));
    assert_eq!(
        check.health(true_time, now, &RULES),
        ClockHealth::Trusted(ahead(ms(0)))
    );
    assert_eq!(
        check.health(true_time.later(HOUR), now, &RULES),
        ClockHealth::Untrusted(UntrustedWhy::TooFarOff(ahead(HOUR)))
    );
}

#[test]
fn without_a_round_no_clock_is_compared() {
    let not_asked = SourceCheck::not_asked();
    assert_eq!(
        not_asked.health(NOON, steady(0), &RULES),
        ClockHealth::NotCompared(UntrustedWhy::NoTime(NoTime::NotAsked))
    );

    let check = good_round(NOON, steady(0));
    let last_moment = SteadyTime::after_start(DAY);
    assert_eq!(
        check.health(NOON.later(DAY), last_moment, &RULES),
        ClockHealth::Trusted(ahead(ms(0)))
    );
    assert_eq!(
        check.health(
            NOON.later(DAY).later(ms(1)),
            last_moment.later(ms(1)),
            &RULES
        ),
        ClockHealth::NotCompared(UntrustedWhy::CheckIsOld)
    );

    let before_a_restart = good_round(NOON, steady(5_000));
    assert_eq!(
        before_a_restart.health(NOON, steady(4_999), &RULES),
        ClockHealth::NotCompared(UntrustedWhy::NotTheSameClock)
    );
}

/// "Nobody answered" says little about the clock. "They contradict each other" says that somebody lies.
#[test]
fn a_silent_time_server_is_not_a_wrong_clock() {
    let silent = assess_sources(&[], steady(0), &RULES);
    let why = UntrustedWhy::NoTime(NoTime::TooFewOperators {
        heard: 0,
        needed: 3,
    });
    assert_eq!(
        silent.health(NOON, steady(0), &RULES),
        ClockHealth::NotCompared(why)
    );
    let lie = NOON.later(DAY);
    let torn = at(&[(1, NOON), (2, NOON), (3, lie), (4, lie)]);
    assert_eq!(
        torn.health(NOON, steady(0), &RULES),
        ClockHealth::Untrusted(UntrustedWhy::NoTime(NoTime::SourcesDisagree))
    );
}

#[test]
fn a_round_without_answers_does_not_end_the_last_one() {
    let good = good_round(NOON, steady(0));
    let unanswered = assess_sources(&[], steady(1_000), &RULES);
    assert_eq!(good.clone().followed_by(unanswered.clone()), good);
    assert_eq!(
        SourceCheck::not_asked().followed_by(unanswered.clone()),
        unanswered
    );

    // Operators that contradict each other are news: the last result no longer counts.
    let lie = NOON.later(DAY);
    let torn = at(&[(1, NOON), (2, NOON), (3, lie), (4, lie)]);
    assert_eq!(good.clone().followed_by(torn.clone()), torn);

    let next = good_round(NOON.later(HOUR), SteadyTime::after_start(HOUR));
    assert_eq!(torn.followed_by(next.clone()), next);
    assert_eq!(good.followed_by(next.clone()), next);
}
