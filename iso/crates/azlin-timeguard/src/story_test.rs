//! A group of three servers whose clocks jump: no file is purged before its day.

use azlin_regbase::{LeaderTime, VoterId};

use crate::clock::{Elapsed, SteadyTime, WallTime};
use crate::faults::{ClockFault, Jumped, TimeBook};
use crate::mass::{mass_deletion_gate, LastCheck, MassAsk, MassKind, MassWait};
use crate::sources::{assess_sources, SourceCheck};
use crate::stamp::{Held, How, Leadership, Stamp, Stamper};
use crate::testing::{
    ahead, behind, ms, voter, voters, Dice, DAY, HOUR, MINUTE, NOON, RULES, SECOND,
};
use crate::voters::{time_has_passed, Passed, VoterClocks};

struct Group {
    book: TimeBook,
    voters: VoterClocks,
    check: SourceCheck,
    leader: VoterId,
    stamper: Stamper,
    last_check: LastCheck,
}

impl Group {
    fn new(count: u64) -> Group {
        let ids = voters(count);
        let book = TimeBook::new(&ids, NOON);
        let mut group = Group {
            voters: VoterClocks::new(&ids).unwrap(),
            check: SourceCheck::not_asked(),
            leader: voter(1),
            stamper: Stamper::taking_office(voter(1), NOON.earlier(MINUTE).whole_secs(), RULES),
            last_check: LastCheck::Never,
            book,
        };
        group.ask_the_time_servers();
        group
    }

    fn ask_the_time_servers(&mut self) {
        self.check = assess_sources(
            &self.book.signed_answers(4),
            self.book.steady(),
            RULES.sources(),
        );
    }

    /// The heartbeats arrive and the leader writes an entry.
    fn entry(&mut self) -> Stamp {
        self.book
            .heartbeats(&mut self.voters, &self.check, RULES.sources());
        let wall = self.wall(self.leader);
        self.stamper
            .next(wall, self.book.steady(), &self.check, &mut self.voters)
    }

    fn wall(&self, voter: VoterId) -> WallTime {
        self.book.wall(voter).expect("a voter")
    }

    fn jump(&mut self, voter: VoterId, by: crate::clock::Offset) {
        assert_eq!(self.book.jump(ClockFault { voter, by }), Jumped::Yes);
    }

    /// NTP sets a clock right.
    fn set_right(&mut self, voter: VoterId) {
        let by = self.book.truth().seen_from(self.wall(voter));
        self.jump(voter, by);
    }

    /// The daily purge of what is due at `due`, or why it does not run.
    fn purge(&mut self, due: LeaderTime) -> Result<(), String> {
        if self.stamper.last() < due {
            return Err("the log is not that far".to_owned());
        }
        match time_has_passed(due, &self.voters, self.book.steady(), RULES.voters()) {
            Passed::Yes => {}
            other => return Err(format!("the voters say {other:?}")),
        }
        self.gate().map_err(|wait| wait.word().to_owned())
    }

    fn gate(&mut self) -> Result<(), MassWait> {
        self.ask_the_time_servers();
        let ask = MassAsk {
            kind: MassKind::Purge,
            group_time: self.stamper.last(),
            wall: self.wall(self.leader),
            now: self.book.steady(),
            check: &self.check,
            voters: &self.voters,
            last: self.last_check,
        };
        let answer = mass_deletion_gate(&ask, &RULES);
        self.last_check = answer.keep;
        answer.says.map(|_| ())
    }
}

#[test]
fn a_leader_whose_clock_jumps_a_day_purges_no_file_early() {
    let mut group = Group::new(3);
    let due = NOON.later(HOUR).later(HOUR).whole_secs();
    group.entry();
    assert_eq!(group.gate(), Err(MassWait::NoEarlierCheck));

    group.book.pass(MINUTE);
    group.jump(voter(1), ahead(DAY));
    // A leader that stamps what its clock shows would purge here, two hours early.
    assert!(group.wall(voter(1)).whole_secs() > due);

    for _ in 0..30 {
        group.book.pass(ms(2_000));
        let stamp = group.entry();
        assert!(
            matches!(stamp.how, How::Held(Held::OwnClock(_))),
            "{stamp:?}"
        );
        assert!(group.purge(due).is_err());
        assert!(matches!(group.gate(), Err(MassWait::Untrusted(_))));
    }

    // After a minute one of the others leads. Its clock is right, so time goes on.
    group.book.pass(ms(2_000));
    group.entry();
    let Leadership::HandOver { to, .. } =
        group.stamper.leadership(group.book.steady(), &group.voters)
    else {
        panic!("a leader without a clock hands over");
    };
    assert_ne!(to, voter(1));
    group.leader = to;
    group.stamper = Stamper::taking_office(to, group.stamper.last(), RULES);
    group.last_check = LastCheck::Never;
    let stamp = group.entry();
    assert_eq!(
        stamp,
        Stamp {
            time: group.book.truth().whole_secs(),
            how: How::Clock
        }
    );
    assert!(group.purge(due).is_err());

    // Two hours are over. The first question draws the line, the next one goes through.
    group.book.pass(HOUR);
    group.book.pass(HOUR);
    group.entry();
    assert_eq!(group.purge(due), Err("first-check".to_owned()));
    group.book.pass(MINUTE);
    group.entry();
    assert_eq!(group.purge(due), Ok(()));
    assert!(group.book.truth().whole_secs() >= due);
}

#[test]
fn a_follower_whose_clock_jumps_changes_no_stamp() {
    for by in [ahead(DAY), behind(DAY), ahead(ms(9_000)), behind(ms(9_000))] {
        let mut group = Group::new(3);
        group.entry();
        group.jump(voter(3), by);
        for _ in 0..100 {
            group.book.pass(ms(700));
            assert_eq!(
                group.entry(),
                Stamp {
                    time: group.book.truth().whole_secs(),
                    how: How::Clock
                },
                "{by:?}"
            );
        }
    }
}

/// Clocks jump by any distance, are set right again, and the leadership goes where the rule says. Whatever happens, the stamps never go
/// back, are never further than ten seconds ahead of the true time, and a leader's stamps never run faster than time does.
#[test]
fn stamps_hold_their_limits_over_any_run() {
    let mut held = 0u32;
    let mut handed_over = 0u32;
    for seed in 0..400 {
        let mut dice = Dice::new(seed);
        let count = [1, 3, 5][dice.below(3) as usize];
        let mut group = Group::new(count);
        let mut last = group.stamper.last();
        let mut office: Option<(WallTime, SteadyTime)> = None;
        for _ in 0..200 {
            group.book.pass(ms(dice.below(5_000)));
            let someone = voter(1 + dice.below(count));
            match dice.below(12) {
                0 => group.jump(someone, ahead(ms(dice.below(DAY.get())))),
                1 => group.jump(someone, behind(ms(dice.below(DAY.get())))),
                2 => group.jump(someone, ahead(ms(dice.below(12_000)))),
                3..=5 => group.set_right(someone),
                6 => group.ask_the_time_servers(),
                _ => {}
            }
            let stamp = group.entry();
            assert!(stamp.time >= last, "seed {seed}: the stamps went back");
            last = stamp.time;

            let (truth, now) = (group.book.truth(), group.book.steady());
            assert!(
                stamp.time <= truth.later(ms(10_000)).whole_secs(),
                "seed {seed}: {stamp:?} at {truth:?}"
            );

            match (stamp.how, office) {
                (How::Held(Held::OwnClock(_)), _) => held += 1,
                (_, None) => office = Some((group.wall(group.leader), now)),
                (_, Some((wall, since))) => {
                    let Elapsed::Passed(span) = now.since(since) else {
                        panic!("one steady clock");
                    };
                    let fastest = wall.later(span).later(ms(span.get() / 2_000)).whole_secs();
                    if !matches!(stamp.how, How::Held(_)) {
                        assert!(
                            stamp.time <= fastest,
                            "seed {seed}: {stamp:?} is faster than time"
                        );
                    }
                }
            }
            if let Leadership::HandOver { to, .. } = group.stamper.leadership(now, &group.voters) {
                assert_ne!(to, group.leader);
                group.leader = to;
                group.stamper = Stamper::taking_office(to, last, RULES);
                office = None;
                handed_over += 1;
            }
        }
    }
    // The runs did reach the cases that they are about.
    assert!(
        held > 1_000 && handed_over > 10,
        "held {held}, handed over {handed_over}"
    );
}

#[test]
fn time_goes_on_while_one_of_three_is_down() {
    let ids = voters(3);
    let mut group = Group::new(3);
    let mut two = TimeBook::new(&ids[..2], NOON);
    group.voters = VoterClocks::new(&ids).unwrap();
    for _ in 0..20 {
        two.pass(SECOND);
        group.book.pass(SECOND);
        two.heartbeats(&mut group.voters, &group.check, RULES.sources());
        let stamp = group.stamper.next(
            group.wall(voter(1)),
            group.book.steady(),
            &group.check,
            &mut group.voters,
        );
        assert_eq!(
            stamp,
            Stamp {
                time: group.book.truth().whole_secs(),
                how: How::Clock
            }
        );
    }
}
