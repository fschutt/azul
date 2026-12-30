//! When many things may be deleted at once.

use super::*;
use crate::sources::{assess_sources, NoTime, SourceRules};
use crate::testing::{
    ahead, behind, good_round, ms, signed, steady, voter, voters, DAY, HOUR, MINUTE, NOON, RULES,
    SECOND,
};
use crate::voters::{Noted, VoterSays};

/// The first check was an hour before noon. Everything fits.
struct Case {
    group_time: WallTime,
    wall: WallTime,
    now: SteadyTime,
    check: SourceCheck,
    voters: VoterClocks,
    last: LastCheck,
}

fn heard(clocks: [WallTime; 3], at: SteadyTime) -> VoterClocks {
    let mut all = VoterClocks::new(&voters(3)).unwrap();
    for (number, clock) in (1..).zip(clocks) {
        assert_eq!(
            all.note(voter(number), VoterSays::Clock(clock), at),
            Noted::Taken
        );
    }
    all
}

impl Case {
    fn good() -> Case {
        let now = SteadyTime::after_start(HOUR);
        Case {
            group_time: NOON,
            wall: NOON,
            now,
            check: good_round(NOON, now),
            voters: heard([NOON; 3], now),
            last: LastCheck::At {
                time: NOON.earlier(HOUR),
                at: steady(0),
            },
        }
    }

    fn ask(&self, kind: MassKind) -> MassAnswer {
        let ask = MassAsk {
            kind,
            group_time: self.group_time.whole_secs(),
            wall: self.wall,
            now: self.now,
            check: &self.check,
            voters: &self.voters,
            last: self.last,
        };
        mass_deletion_gate(&ask, &RULES)
    }

    /// Why it waits. The kept check stays the same.
    fn waits(&self) -> MassWait {
        let answer = self.ask(MassKind::Purge);
        assert_eq!(answer.keep, self.last);
        answer.says.expect_err("it waits")
    }
}

#[test]
fn when_everything_fits_it_goes_on() {
    for kind in [
        MassKind::Purge,
        MassKind::LiveSetSweep,
        MassKind::LongDeleteQueue,
        MassKind::AccountErase,
    ] {
        let case = Case::good();
        let answer = case.ask(kind);
        let permit = answer.says.expect("it goes on");
        assert_eq!(permit.kind(), kind);
        assert_eq!(answer.keep, case.last);
    }
}

#[test]
fn a_permit_is_good_for_ten_minutes() {
    let case = Case::good();
    let permit = case.ask(MassKind::Purge).says.unwrap();
    let ten = case.now.later(ms(600_000));
    assert_eq!(permit.at(case.now), PermitSays::Good);
    assert_eq!(permit.at(ten), PermitSays::Good);
    assert_eq!(permit.at(ten.later(ms(1))), PermitSays::TooOld);
}

#[test]
fn the_time_servers_have_to_be_asked_for_it() {
    let mut case = Case::good();
    case.now = case.now.later(ms(60_001));
    assert_eq!(case.waits(), MassWait::SourcesNotAskedNow);
    // A check of a program that counted further.
    let mut case = Case::good();
    case.check = good_round(NOON, case.now.later(ms(1)));
    assert_eq!(case.waits(), MassWait::SourcesNotAskedNow);
}

#[test]
fn time_servers_that_disagree_stop_it() {
    let mut case = Case::good();
    let lie = NOON.later(DAY);
    let torn = [
        signed(1, NOON, case.now),
        signed(2, NOON, case.now),
        signed(3, lie, case.now),
        signed(4, lie, case.now),
    ];
    case.check = assess_sources(&torn, case.now, &SourceRules::PLAN);
    assert_eq!(
        case.waits(),
        MassWait::Untrusted(UntrustedWhy::NoTime(NoTime::SourcesDisagree))
    );

    case.check = assess_sources(&[], case.now, &SourceRules::PLAN);
    assert_eq!(
        case.waits(),
        MassWait::Untrusted(UntrustedWhy::NoTime(NoTime::TooFewOperators {
            heard: 0,
            needed: 3
        }))
    );
}

#[test]
fn a_wrong_clock_of_the_leader_stops_it() {
    let mut case = Case::good();
    case.wall = NOON.later(MINUTE);
    assert_eq!(
        case.waits(),
        MassWait::Untrusted(UntrustedWhy::TooFarOff(ahead(MINUTE)))
    );
}

#[test]
fn more_than_half_of_the_voters_have_to_fit() {
    let mut case = Case::good();
    let (late, early) = (NOON.later(MINUTE), NOON.earlier(MINUTE));
    case.voters = heard([NOON, NOON.later(ms(10_000)), late], case.now);
    assert!(case.ask(MassKind::Purge).says.is_ok());
    // One is ahead and one behind: the one in the middle fits, but it is alone.
    case.voters = heard([NOON, early, late], case.now);
    assert_eq!(case.waits(), MassWait::VotersDisagree { fit: 1, needed: 2 });
    // Nobody was heard lately.
    case.voters = heard([NOON; 3], steady(0));
    assert_eq!(case.waits(), MassWait::VotersDisagree { fit: 0, needed: 2 });
}

#[test]
fn a_log_that_is_ahead_stops_it() {
    // All clocks are right, but the log has tomorrow's date. What is due tomorrow would be deleted today.
    let mut case = Case::good();
    case.group_time = NOON.later(DAY);
    assert_eq!(case.waits(), MassWait::GroupTimeIsAhead(DAY));
    case.group_time = NOON.later(ms(10_000));
    assert!(case.ask(MassKind::Purge).says.is_ok());
    // A log that is behind deletes too late, which is safe.
    case.group_time = NOON.earlier(DAY);
    assert!(case.ask(MassKind::Purge).says.is_ok());
}

#[test]
fn the_first_check_of_a_leader_only_draws_the_line() {
    let mut case = Case::good();
    case.last = LastCheck::Never;
    let answer = case.ask(MassKind::Purge);
    assert_eq!(answer.says.unwrap_err(), MassWait::NoEarlierCheck);
    assert_eq!(
        answer.keep,
        LastCheck::At {
            time: NOON,
            at: case.now
        }
    );
    // The next tick has something to compare with.
    case.last = answer.keep;
    assert!(case.ask(MassKind::Purge).says.is_ok());

    // A check that was kept from another run of the program is none.
    case.last = LastCheck::At {
        time: NOON,
        at: case.now.later(HOUR),
    };
    let answer = case.ask(MassKind::Purge);
    assert_eq!(answer.says.unwrap_err(), MassWait::NoEarlierCheck);
    assert_eq!(
        answer.keep,
        LastCheck::At {
            time: NOON,
            at: case.now
        }
    );
}

#[test]
fn it_is_about_a_jump_and_not_about_how_long_ago_the_check_was() {
    let ago = |wall: Millis, by_steady_clock: Millis| {
        let mut case = Case::good();
        case.now = SteadyTime::after_start(by_steady_clock);
        case.check = good_round(NOON, case.now);
        case.voters = heard([NOON; 3], case.now);
        case.last = LastCheck::At {
            time: NOON.earlier(wall),
            at: steady(0),
        };
        case
    };
    let goes_on = |case: Case| assert!(case.ask(MassKind::Purge).says.is_ok());
    // Two hours by both clocks: the leader had a quiet time.
    goes_on(ago(HOUR.saturating_add(HOUR), HOUR.saturating_add(HOUR)));
    // An hour more than the steady clock has counted is allowed, and a thousandth of a second further is not.
    goes_on(ago(HOUR.saturating_add(MINUTE), MINUTE));
    let jumped = ago(HOUR.saturating_add(MINUTE).saturating_add(ms(1)), MINUTE);
    assert_eq!(
        jumped.waits(),
        MassWait::TimeJumped(ahead(HOUR.saturating_add(ms(1))))
    );
    // Backwards as well.
    let back = ago(SECOND, HOUR.saturating_add(MINUTE));
    assert_eq!(
        back.waits(),
        MassWait::TimeJumped(behind(HOUR.saturating_add(MINUTE).saturating_sub(SECOND)))
    );
}

#[test]
fn many_small_jumps_are_a_big_one() {
    // At each tick the time servers are 40 minutes further than they should be. The check of the first tick stays the one to compare with.
    let mut keep = LastCheck::At {
        time: NOON,
        at: steady(0),
    };
    let mut answers = Vec::new();
    for tick in 1..=3u64 {
        let now = SteadyTime::after_start(ms(tick * MINUTE.get()));
        let time = NOON.later(ms(tick * 41 * MINUTE.get()));
        let case = Case {
            group_time: time,
            wall: time,
            now,
            check: good_round(time, now),
            voters: heard([time; 3], now),
            last: keep,
        };
        let answer = case.ask(MassKind::Purge);
        keep = answer.keep;
        answers.push(answer.says.is_ok());
    }
    assert_eq!(answers, [true, false, false]);
}

#[test]
fn the_check_to_compare_with_is_renewed_after_thirty_days() {
    let month = ms(30 * DAY.get());
    let at = |span: Millis| {
        let mut case = Case::good();
        case.now = SteadyTime::after_start(span);
        case.check = good_round(NOON, case.now);
        case.voters = heard([NOON; 3], case.now);
        case.last = LastCheck::At {
            time: NOON.earlier(span),
            at: steady(0),
        };
        let answer = case.ask(MassKind::Purge);
        assert!(answer.says.is_ok());
        answer.keep == case.last
    };
    assert!(at(month));
    assert!(!at(month.saturating_add(ms(1))));
}

#[test]
fn who_is_told_and_in_which_word() {
    let told = |wait: MassWait| (wait.word(), wait.tells());
    let waits = [
        (
            MassWait::SourcesNotAskedNow,
            "sources-not-asked",
            Tells::Fine,
        ),
        (MassWait::NoEarlierCheck, "first-check", Tells::Fine),
        (
            MassWait::Untrusted(UntrustedWhy::CheckIsOld),
            "clock-untrusted",
            Tells::Page(Page::TimeUntrusted),
        ),
        (
            MassWait::VotersDisagree { fit: 0, needed: 2 },
            "voters-disagree",
            Tells::Page(Page::TimeUntrusted),
        ),
        (
            MassWait::GroupTimeIsAhead(DAY),
            "group-time-ahead",
            Tells::Page(Page::TimeJump),
        ),
        (
            MassWait::TimeJumped(ahead(DAY)),
            "time-jumped",
            Tells::Page(Page::TimeJump),
        ),
    ];
    for (wait, word, tells) in waits {
        assert_eq!(told(wait), (word, tells));
    }
    assert_eq!(
        MassWait::GroupTimeIsAhead(DAY).to_string(),
        "the time of the group is 86400 seconds ahead"
    );
}
