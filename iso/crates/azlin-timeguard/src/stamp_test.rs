//! The time that a leader writes.

use azlin_proto::raft::leader_stamp;

use super::*;
use crate::testing::{
    ahead, good_round, ms, steady, voter, voters, Dice, DAY, HOUR, MINUTE, NOON, RULES, SECOND,
};

const ME: VoterId = voter(1);

/// A leader alone in its group, that starts at noon with a round of good answers.
struct Alone {
    stamper: Stamper,
    voters: VoterClocks,
    check: SourceCheck,
}

impl Alone {
    fn after(last: WallTime) -> Alone {
        Alone {
            stamper: Stamper::taking_office(ME, last.whole_secs(), RULES),
            voters: VoterClocks::new(&[ME]).unwrap(),
            check: good_round(NOON, steady(0)),
        }
    }

    /// The stamp when the clock shows `wall`, `count` milliseconds after noon.
    fn at(&mut self, wall: WallTime, count: u64) -> Stamp {
        self.stamper
            .next(wall, steady(count), &self.check, &mut self.voters)
    }
}

fn after_noon(count: u64) -> WallTime {
    NOON.later(ms(count))
}

#[test]
fn the_stamps_follow_a_good_clock() {
    let mut leader = Alone::after(NOON.earlier(SECOND));
    // 500 entries in a second, for ten seconds.
    for count in (0..10_000).step_by(2) {
        let stamp = leader.at(after_noon(count), count);
        assert_eq!(
            stamp,
            Stamp {
                time: after_noon(count).whole_secs(),
                how: How::Clock
            }
        );
    }
}

#[test]
fn a_clock_that_is_set_ahead_does_not_take_the_stamps_with_it() {
    let mut leader = Alone::after(NOON);
    assert_eq!(leader.at(NOON, 0).how, How::Clock);
    // Five seconds later the clock shows fourteen.
    let stamp = leader.at(after_noon(14_000), 5_000);
    assert_eq!(stamp.time, after_noon(5_000).whole_secs());
    assert_eq!(stamp.how, How::SlowedBySteadyClock(ms(14_000 - 5_002)));
    assert_eq!(stamp.tells(&RULES), Tells::Fine);
}

#[test]
fn many_entries_do_not_add_up_to_a_jump() {
    let mut leader = Alone::after(NOON);
    assert_eq!(leader.at(NOON, 0).how, How::Clock);
    // The clock is nine seconds ahead, and 30,000 entries are written in a minute. The stamps may have gained three hundredths of a second.
    for count in (2..=60_000).step_by(2) {
        let stamp = leader.at(after_noon(count + 9_000), count);
        assert!(
            stamp.time <= after_noon(count + 30).whole_secs(),
            "{count}: {stamp:?}"
        );
    }
}

#[test]
fn the_stamps_come_back_to_the_clock() {
    let mut leader = Alone::after(NOON);
    assert_eq!(leader.at(NOON, 0).how, How::Clock);
    // Nine seconds at 500 millionths take five hours.
    let five_hours = 5 * HOUR.get();
    let before = leader.at(after_noon(five_hours - 60_000 + 9_000), five_hours - 60_000);
    assert_eq!(before.how, How::SlowedBySteadyClock(ms(30)));
    assert_eq!(
        leader.at(after_noon(five_hours + 9_000), five_hours).how,
        How::Clock
    );
}

#[test]
fn a_clock_that_jumps_far_is_not_used_at_all() {
    let mut leader = Alone::after(NOON);
    assert_eq!(
        leader.at(after_noon(1_000), 1_000).time,
        after_noon(1_000).whole_secs()
    );
    for (count, wall) in [
        (2_000, after_noon(2_000).later(HOUR)),
        (3_000, after_noon(3_000).later(DAY)),
        (4_000, NOON.earlier(DAY)),
    ] {
        let stamp = leader.at(wall, count);
        // The same time again, whatever the clock shows.
        assert_eq!(stamp.time, after_noon(1_000).whole_secs());
        assert!(
            matches!(
                stamp.how,
                How::Held(Held::OwnClock(UntrustedWhy::TooFarOff(_)))
            ),
            "{stamp:?}"
        );
        assert_eq!(stamp.tells(&RULES), Tells::Page(Page::TimeUntrusted));
    }
    // The clock is right again: the stamps go on where time is.
    assert_eq!(
        leader.at(after_noon(5_000), 5_000),
        Stamp {
            time: after_noon(5_000).whole_secs(),
            how: How::Clock
        }
    );
}

#[test]
fn a_leader_without_signed_time_stamps_the_last_time_again() {
    let mut voters = VoterClocks::new(&[ME]).unwrap();
    let mut stamper = Stamper::taking_office(ME, NOON.whole_secs(), RULES);
    let stamp = stamper.next(
        after_noon(60_000),
        steady(60_000),
        &SourceCheck::not_asked(),
        &mut voters,
    );
    assert_eq!(stamp.time, NOON.whole_secs());
    assert!(matches!(
        stamp.how,
        How::Held(Held::OwnClock(UntrustedWhy::NoTime(_)))
    ));
}

#[test]
fn after_an_outage_the_group_has_the_right_time_at_once() {
    // The group was off for two days. The signed answers say how late it is, so the first entry has the right time.
    let mut leader = Alone::after(NOON.earlier(DAY).earlier(DAY));
    assert_eq!(
        leader.at(NOON, 0),
        Stamp {
            time: NOON.whole_secs(),
            how: How::Clock
        }
    );
    // From then on the steady clock counts.
    assert_eq!(
        leader.at(after_noon(8_000), 1_000).time,
        after_noon(1_000).whole_secs()
    );
}

#[test]
fn it_is_the_rule_of_today_for_a_leader_that_is_a_little_behind() {
    let mut dice = Dice::new(3);
    for _ in 0..1_000 {
        // The log is up to ten minutes ahead of the clock, or up to a day behind it.
        let log = after_noon(600_000)
            .earlier(ms(dice.below(86_400_000)))
            .whole_secs();
        let mut leader = Alone::after(WallTime::from_leader(log));
        let stamp = leader.at(NOON, 0);
        let today = leader_stamp(NOON.whole_secs().as_secs() as i64, log.as_secs() as i64);
        assert_eq!(stamp.time.as_secs() as i64, today);
        assert_eq!(
            stamp.tells(&RULES),
            if log == after_noon(600_000).whole_secs() {
                Tells::Page(Page::TimeJump)
            } else {
                Tells::Fine
            }
        );
    }
}

#[test]
fn the_time_of_the_log_never_goes_back() {
    // Some leader before this one wrote a time that is a day ahead. The rule of today would go back a day here.
    let mut leader = Alone::after(NOON.later(DAY));
    let stamp = leader.at(NOON, 0);
    assert_eq!(stamp.time, NOON.later(DAY).whole_secs());
    assert_eq!(stamp.how, How::Held(Held::LogIsAhead(DAY)));
    assert_eq!(stamp.tells(&RULES), Tells::Page(Page::TimeJump));
}

#[test]
fn a_clock_that_is_set_back_waits_until_time_has_caught_up() {
    let mut leader = Alone::after(NOON);
    assert_eq!(
        leader.at(after_noon(10_000), 10_000).time,
        after_noon(10_000).whole_secs()
    );
    let stamp = leader.at(after_noon(6_000), 11_000);
    assert_eq!(
        stamp,
        Stamp {
            time: after_noon(10_000).whole_secs(),
            how: How::Held(Held::LogIsAhead(ms(4_000)))
        }
    );
    assert_eq!(stamp.tells(&RULES), Tells::Fine);
    assert_eq!(
        leader.at(after_noon(10_000), 15_000),
        Stamp {
            time: after_noon(10_000).whole_secs(),
            how: How::Clock
        }
    );
    assert_eq!(
        leader.at(after_noon(11_000), 16_000),
        Stamp {
            time: after_noon(11_000).whole_secs(),
            how: How::Clock
        }
    );
}

/// A leader with others in its group.
fn with_others(clocks: &[(u64, VoterSays)]) -> (Stamper, VoterClocks, SourceCheck) {
    let mut all = VoterClocks::new(&voters(3)).unwrap();
    for (number, says) in clocks {
        assert_eq!(all.note(voter(*number), *says, steady(0)), Noted::Taken);
    }
    (
        Stamper::taking_office(ME, NOON.earlier(MINUTE).whole_secs(), RULES),
        all,
        good_round(NOON, steady(0)),
    )
}

#[test]
fn a_stamp_is_not_later_than_what_most_voters_show() {
    let clock = |time| VoterSays::Clock(time);
    // Both others are behind the leader. The one that is less behind decides.
    let (mut stamper, mut all, check) = with_others(&[
        (2, clock(NOON.earlier(ms(3_000)))),
        (3, clock(NOON.earlier(ms(8_000)))),
    ]);
    let stamp = stamper.next(NOON, steady(0), &check, &mut all);
    assert_eq!(
        stamp,
        Stamp {
            time: NOON.earlier(ms(3_000)).whole_secs(),
            how: How::SlowedByVoters(ms(3_000))
        }
    );

    // One is behind and one ahead: the leader is in the middle.
    let (mut stamper, mut all, check) =
        with_others(&[(2, clock(NOON.earlier(HOUR))), (3, clock(NOON.later(HOUR)))]);
    assert_eq!(
        stamper.next(NOON, steady(0), &check, &mut all),
        Stamp {
            time: NOON.whole_secs(),
            how: How::Clock
        }
    );
}

#[test]
fn without_a_majority_there_is_no_new_time() {
    let (mut stamper, mut all, check) = with_others(&[(2, VoterSays::NoTrustedClock)]);
    let stamp = stamper.next(NOON, steady(0), &check, &mut all);
    assert_eq!(stamp.time, NOON.earlier(MINUTE).whole_secs());
    assert_eq!(
        stamp.how,
        How::Held(Held::TooFewVotersHeard {
            heard: 1,
            needed: 2
        })
    );
}

#[test]
fn a_leader_with_a_bad_clock_hands_over_after_a_minute() {
    let (mut stamper, mut all, check) = with_others(&[]);
    let second = |stamper: &mut Stamper, all: &mut VoterClocks, count: u64, wall: WallTime| {
        assert_eq!(
            all.note(voter(2), VoterSays::NoTrustedClock, steady(count)),
            Noted::Taken
        );
        assert_eq!(
            all.note(voter(3), VoterSays::Clock(after_noon(count)), steady(count)),
            Noted::Taken
        );
        stamper.next(wall, steady(count), &check, all)
    };
    let wrong = |count: u64| after_noon(count).later(HOUR);
    let how = second(&mut stamper, &mut all, 0, wrong(0)).how;
    let why = Held::OwnClock(UntrustedWhy::TooFarOff(ahead(HOUR)));
    assert_eq!(how, How::Held(why));
    assert_eq!(stamper.leadership(steady(0), &all), Leadership::Keep);
    second(&mut stamper, &mut all, 59_999, wrong(59_999));
    assert_eq!(stamper.leadership(steady(59_999), &all), Leadership::Keep);
    second(&mut stamper, &mut all, 60_000, wrong(60_000));
    // Not to voter 2: it does not trust its clock either.
    assert_eq!(
        stamper.leadership(steady(60_000), &all),
        Leadership::HandOver { to: voter(3), why }
    );

    // A good clock starts the minute anew.
    second(&mut stamper, &mut all, 61_000, after_noon(61_000));
    assert_eq!(stamper.leadership(steady(61_000), &all), Leadership::Keep);
    second(&mut stamper, &mut all, 62_000, wrong(62_000));
    assert_eq!(stamper.leadership(steady(62_000), &all), Leadership::Keep);
}

#[test]
fn a_single_voter_keeps_the_lead() {
    let mut leader = Alone::after(NOON);
    for count in [0, 60_000, 600_000] {
        let stamp = leader.at(after_noon(count).later(HOUR), count);
        assert!(matches!(stamp.how, How::Held(Held::OwnClock(_))));
        assert_eq!(
            leader.stamper.leadership(steady(count), &leader.voters),
            Leadership::Keep
        );
    }
}

#[test]
fn a_leader_that_is_no_longer_a_voter_goes_by_the_others() {
    let mut all = VoterClocks::new(&[voter(2), voter(3), voter(4)]).unwrap();
    for number in 2..=4 {
        assert_eq!(
            all.note(
                voter(number),
                VoterSays::Clock(NOON.earlier(SECOND)),
                steady(0)
            ),
            Noted::Taken
        );
    }
    let mut stamper = Stamper::taking_office(ME, NOON.earlier(MINUTE).whole_secs(), RULES);
    let stamp = stamper.next(NOON, steady(0), &good_round(NOON, steady(0)), &mut all);
    assert_eq!(
        stamp,
        Stamp {
            time: NOON.earlier(SECOND).whole_secs(),
            how: How::SlowedByVoters(SECOND)
        }
    );
}

#[test]
fn pages_have_words_that_stay() {
    assert_eq!(
        [Page::TimeJump.word(), Page::TimeUntrusted.word()],
        ["time-jump", "time-untrusted"]
    );
}
