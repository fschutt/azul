//! What a majority of the voters has reached.

use super::*;
use crate::testing::{ms, steady, voter, voters, Dice, HOUR, NOON, SECOND};

const RULES: VoterRules = VoterRules::PLAN;
const TARGET: LeaderTime = NOON.whole_secs();

/// Voters whose clocks were heard just now; `None` for one that was not.
fn heard(clocks: &[Option<WallTime>]) -> VoterClocks {
    let mut all = VoterClocks::new(&voters(clocks.len() as u64)).unwrap();
    for (number, clock) in (1..).zip(clocks) {
        if let Some(clock) = clock {
            assert_eq!(
                all.note(voter(number), VoterSays::Clock(*clock), steady(0)),
                Noted::Taken
            );
        }
    }
    all
}

fn passed(clocks: &[Option<WallTime>]) -> Passed {
    time_has_passed(TARGET, &heard(clocks), steady(0), &RULES)
}

#[test]
fn more_than_half_of_the_voters_decide() {
    let before = Some(NOON.earlier(ms(1)));
    let after = Some(NOON);
    let unknown = |heard, needed| Passed::Unknown { heard, needed };
    let table: &[(&[Option<WallTime>], Passed)] = &[
        // One voter decides alone.
        (&[after], Passed::Yes),
        (&[before], Passed::NotYet),
        (&[None], unknown(0, 1)),
        // Two of three.
        (&[after, before, before], Passed::NotYet),
        (&[after, after, before], Passed::Yes),
        (&[after, after, after], Passed::Yes),
        (&[after, None, None], unknown(1, 2)),
        // One is down. It does not agree, so both others have to.
        (&[after, before, None], Passed::NotYet),
        (&[after, after, None], Passed::Yes),
        // Three of five.
        (&[after, after, before, before, before], Passed::NotYet),
        (&[after, after, after, before, before], Passed::Yes),
        (&[after, after, before, None, None], Passed::NotYet),
        (&[after, after, None, None, None], unknown(2, 3)),
    ];
    for (clocks, wanted) in table {
        assert_eq!(passed(clocks), *wanted, "{clocks:?}");
    }
}

#[test]
fn a_fast_clock_does_not_make_time_pass() {
    let fast = Some(NOON.later(HOUR));
    assert_eq!(
        passed(&[
            fast,
            Some(NOON.earlier(SECOND)),
            Some(NOON.earlier(ms(2_000)))
        ]),
        Passed::NotYet
    );
    assert_eq!(
        passed(&[
            fast,
            Some(NOON.later(SECOND)),
            Some(NOON.earlier(ms(2_000)))
        ]),
        Passed::Yes
    );
}

#[test]
fn the_majority_clock_is_the_median_when_all_are_heard() {
    let mut dice = Dice::new(11);
    for _ in 0..1_000 {
        let count = [1usize, 3, 5][dice.below(3) as usize];
        let clocks: Vec<WallTime> = (0..count)
            .map(|_| NOON.later(ms(dice.below(20_000))))
            .collect();
        let all = heard(&clocks.iter().copied().map(Some).collect::<Vec<_>>());
        let mut sorted = clocks.clone();
        sorted.sort_unstable();
        assert_eq!(
            all.majority_clock(Whose::Compared, steady(0), &RULES),
            MajorityClock::Reached(sorted[count / 2])
        );
    }
}

#[test]
fn voters_that_are_down_never_make_it_later() {
    let mut dice = Dice::new(12);
    for _ in 0..1_000 {
        let mut clocks: Vec<Option<WallTime>> = (0..5)
            .map(|_| Some(NOON.later(ms(dice.below(20_000)))))
            .collect();
        let MajorityClock::Reached(all) =
            heard(&clocks).majority_clock(Whose::Compared, steady(0), &RULES)
        else {
            panic!("all five were heard");
        };
        clocks[dice.below(5) as usize] = None;
        clocks[dice.below(5) as usize] = None;
        match heard(&clocks).majority_clock(Whose::Compared, steady(0), &RULES) {
            MajorityClock::Reached(fewer) => assert!(fewer <= all),
            MajorityClock::TooFewHeard { .. } => panic!("three of five were heard"),
        }
    }
}

#[test]
fn an_old_heartbeat_does_not_count() {
    let all = heard(&[Some(NOON), Some(NOON), Some(NOON)]);
    let last_moment = SteadyTime::after_start(RULES.reading_lasts());
    assert_eq!(
        all.majority_clock(Whose::Compared, last_moment, &RULES),
        MajorityClock::Reached(NOON)
    );
    let too_late = last_moment.later(ms(1));
    assert_eq!(
        all.majority_clock(Whose::Compared, too_late, &RULES),
        MajorityClock::TooFewHeard {
            heard: 0,
            needed: 2
        }
    );
}

#[test]
fn a_voter_that_does_not_trust_its_clock_agrees_to_no_time() {
    let mut all = heard(&[Some(NOON), Some(NOON), None]);
    assert_eq!(
        time_has_passed(TARGET, &all, steady(0), &RULES),
        Passed::Yes
    );
    assert_eq!(
        all.note(voter(2), VoterSays::NoTrustedClock, steady(1)),
        Noted::Taken
    );
    assert_eq!(
        time_has_passed(TARGET, &all, steady(1), &RULES),
        Passed::Unknown {
            heard: 1,
            needed: 2
        }
    );
}

/// Every voter shows a time behind the target, and more than half of them could not ask the signed time servers. RED when the wait ends:
/// whoever cuts the servers off from them and answers the NTP questions himself would have ended it.
#[test]
fn without_signed_time_no_wait_ends() {
    let late = NOON.later(HOUR);
    let word = |compared: bool| {
        if compared {
            VoterSays::Clock(late)
        } else {
            VoterSays::NotCompared(late)
        }
    };
    let ask = |compared: &[bool]| {
        let mut all = VoterClocks::new(&voters(compared.len() as u64)).unwrap();
        for (number, compared) in (1..).zip(compared) {
            let noted = all.note(voter(number), word(*compared), steady(0));
            assert_eq!(noted, Noted::Taken);
        }
        // For the time of an entry all of them count.
        assert_eq!(
            all.majority_clock(Whose::NotWrong, steady(0), &RULES),
            MajorityClock::Reached(late)
        );
        time_has_passed(TARGET, &all, steady(0), &RULES)
    };
    let unknown = |heard, needed| Passed::Unknown { heard, needed };
    assert_eq!(ask(&[false]), unknown(0, 1));
    assert_eq!(ask(&[false, false, false]), unknown(0, 2));
    assert_eq!(ask(&[true, false, false]), unknown(1, 2));
    assert_eq!(ask(&[true, true, false]), Passed::Yes);
    assert_eq!(ask(&[true]), Passed::Yes);
}

#[test]
fn a_voter_that_has_compared_its_clock_leads_before_one_that_has_not() {
    let mut all = VoterClocks::new(&voters(4)).unwrap();
    let me = voter(1);
    let next = |all: &VoterClocks| all.other_with_a_clock(me, steady(0), &RULES);
    assert_eq!(next(&all), None);
    for (number, says, wanted) in [
        (1, VoterSays::Clock(NOON), None),
        (2, VoterSays::NoTrustedClock, None),
        (3, VoterSays::NotCompared(NOON), Some(voter(3))),
        (4, VoterSays::Clock(NOON), Some(voter(4))),
    ] {
        assert_eq!(all.note(voter(number), says, steady(0)), Noted::Taken);
        assert_eq!(next(&all), wanted, "{number}");
    }
}

#[test]
fn who_is_not_a_voter_does_not_count() {
    let mut all = heard(&[Some(NOON.earlier(HOUR)), Some(NOON.earlier(HOUR)), None]);
    for stranger in 10..20 {
        assert_eq!(
            all.note(voter(stranger), VoterSays::Clock(NOON), steady(0)),
            Noted::NotAVoter
        );
    }
    assert_eq!(
        time_has_passed(TARGET, &all, steady(0), &RULES),
        Passed::NotYet
    );
    assert_eq!(all.count(), 3);
}

#[test]
fn heartbeats_that_overtake_each_other_leave_the_later_one() {
    let mut all = heard(&[None]);
    assert_eq!(
        all.note(
            voter(1),
            VoterSays::Clock(NOON.later(SECOND)),
            steady(1_000)
        ),
        Noted::Taken
    );
    assert_eq!(
        all.note(voter(1), VoterSays::Clock(NOON), steady(0)),
        Noted::OlderThanKnown
    );
    assert_eq!(
        all.majority_clock(Whose::Compared, steady(1_000), &RULES),
        MajorityClock::Reached(NOON.later(SECOND))
    );
}

#[test]
fn a_list_of_voters_is_checked() {
    assert_eq!(VoterClocks::new(&[]), Err(VotersFault::Nobody));
    assert_eq!(
        VoterClocks::new(&[voter(1), voter(2), voter(1)]),
        Err(VotersFault::Twice(voter(1)))
    );
    assert!(VoterClocks::new(&voters(MAX_VOTERS as u64)).is_ok());
    assert_eq!(
        VoterClocks::new(&voters(MAX_VOTERS as u64 + 1)),
        Err(VotersFault::TooMany)
    );
}
