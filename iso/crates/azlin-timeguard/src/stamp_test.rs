//! The time that a leader writes.

use azlin_proto::raft::leader_stamp;

use super::*;
use crate::sources::{assess_sources, NoTime};
use crate::testing::{
    ahead, good_round, ms, signed, steady, voter, voters, Dice, DAY, HOUR, MINUTE, NOON, RULES,
    SECOND,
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

/// The time of a stamp, and how it came about.
fn both(stamp: Stamp) -> (LeaderTime, How) {
    (stamp.time, stamp.how)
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
        assert_eq!(both(stamp), (after_noon(count).whole_secs(), How::Clock));
        assert_eq!(stamp.agreed, Passed::Yes);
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
        both(leader.at(after_noon(5_000), 5_000)),
        (after_noon(5_000).whole_secs(), How::Clock)
    );
}

/// A firewall drops the packets of the time servers, or three strangers have switched theirs off. RED when the time of the group stands still:
/// then new papers are "not yet issued", and nobody can sign in any more, because of somebody else's servers.
#[test]
fn without_signed_time_files_are_still_saved() {
    let mut leader = Alone::after(NOON);
    leader.check = SourceCheck::not_asked();
    let unknown = Passed::Unknown {
        heard: 0,
        needed: 1,
    };
    for count in (1_000..120_000).step_by(1_000) {
        let stamp = leader.at(after_noon(count), count);
        assert_eq!(both(stamp), (after_noon(count).whole_secs(), How::Clock));
        // No wait ends with these entries, and somebody is told.
        assert_eq!(stamp.agreed, unknown);
        assert_eq!(stamp.tells(&RULES), Tells::Page(Page::TimeUntrusted));
        assert_eq!(
            leader.stamper.leadership(steady(count), &leader.voters),
            Leadership::Keep
        );
    }

    // The clock jumps an hour in the meantime. The steady clock holds the stamps.
    let stamp = leader.at(after_noon(121_000).later(HOUR), 121_000);
    assert_eq!(stamp.time, after_noon(121_000).whole_secs());
    assert!(matches!(stamp.how, How::SlowedBySteadyClock(_)));
    assert_eq!(stamp.agreed, unknown);
    assert_eq!(stamp.tells(&RULES), Tells::Page(Page::TimeJump));

    // The time servers answer again.
    leader.check = good_round(after_noon(122_000), steady(122_000));
    let stamp = leader.at(after_noon(122_000), 122_000);
    assert_eq!(both(stamp), (after_noon(122_000).whole_secs(), How::Clock));
    assert_eq!(stamp.agreed, Passed::Yes);
    assert_eq!(stamp.tells(&RULES), Tells::Fine);
}

/// Two of four operators say tomorrow. Somebody lies, and nobody can say who, so the time stands still.
#[test]
fn time_servers_that_contradict_each_other_hold_the_time() {
    let mut leader = Alone::after(NOON);
    let tomorrow = NOON.later(DAY);
    let answers = [(1, NOON), (2, NOON), (3, tomorrow), (4, tomorrow)]
        .map(|(operator, time)| signed(operator, time, steady(0)));
    leader.check = assess_sources(&answers, steady(0), RULES.sources());
    let stamp = leader.at(after_noon(5_000), 5_000);
    let why = UntrustedWhy::NoTime(NoTime::SourcesDisagree);
    assert_eq!(
        both(stamp),
        (NOON.whole_secs(), How::Held(Held::OwnClock(why)))
    );
    assert_eq!(stamp.tells(&RULES), Tells::Page(Page::TimeUntrusted));
}

#[test]
fn after_an_outage_the_group_has_the_right_time_at_once() {
    // The group was off for two days. The signed answers say how late it is, so the first entry has the right time.
    let mut leader = Alone::after(NOON.earlier(DAY).earlier(DAY));
    assert_eq!(both(leader.at(NOON, 0)), (NOON.whole_secs(), How::Clock));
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
        both(stamp),
        (
            after_noon(10_000).whole_secs(),
            How::Held(Held::LogIsAhead(ms(4_000)))
        )
    );
    assert_eq!(stamp.tells(&RULES), Tells::Fine);
    assert_eq!(
        both(leader.at(after_noon(10_000), 15_000)),
        (after_noon(10_000).whole_secs(), How::Clock)
    );
    assert_eq!(
        both(leader.at(after_noon(11_000), 16_000)),
        (after_noon(11_000).whole_secs(), How::Clock)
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
        both(stamp),
        (
            NOON.earlier(ms(3_000)).whole_secs(),
            How::SlowedByVoters(ms(3_000))
        )
    );

    // One is behind and one ahead: the leader is in the middle.
    let (mut stamper, mut all, check) =
        with_others(&[(2, clock(NOON.earlier(HOUR))), (3, clock(NOON.later(HOUR)))]);
    assert_eq!(
        both(stamper.next(NOON, steady(0), &check, &mut all)),
        (NOON.whole_secs(), How::Clock)
    );
}

/// The servers have not reached the time servers yet. Two of them agree on a time, the third is a day ahead.
#[test]
fn without_signed_time_the_voters_hold_the_stamp() {
    let says = |time| VoterSays::NotCompared(time);
    let (mut stamper, mut all, _) =
        with_others(&[(2, says(NOON)), (3, says(NOON.earlier(ms(2_000))))]);
    let not_asked = SourceCheck::not_asked();
    let stamp = stamper.next(NOON.later(DAY), steady(0), &not_asked, &mut all);
    assert_eq!(both(stamp), (NOON.whole_secs(), How::SlowedByVoters(DAY)));
    let unknown = Passed::Unknown {
        heard: 0,
        needed: 2,
    };
    assert_eq!(stamp.agreed, unknown);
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
        both(stamp),
        (
            NOON.earlier(SECOND).whole_secs(),
            How::SlowedByVoters(SECOND)
        )
    );
}

#[test]
fn pages_have_words_that_stay() {
    assert_eq!(
        [Page::TimeJump.word(), Page::TimeUntrusted.word()],
        ["time-jump", "time-untrusted"]
    );
}
