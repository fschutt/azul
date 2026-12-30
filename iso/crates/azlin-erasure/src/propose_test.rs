//! That the leader writes no step without a permit for it.

use azlin_proto::units::Millis;
use azlin_regbase::VoterId;
use azlin_timeguard::mass::MassAsk;
use azlin_timeguard::rules::TimeRules;
use azlin_timeguard::sources::{SourceId, SourceKind};
use azlin_timeguard::voters::Noted;
use azlin_timeguard::{
    assess_sources, mass_deletion_gate, LastCheck, OperatorId, SourceReading, SourceRules,
    VoterClocks, VoterSays, WallTime,
};

use super::*;
use crate::parts::OncePart;
use crate::steps::Stage;
use crate::testing::{account, at_day, due, place};

const HOUR: Millis = Millis::new(3_600_000);
const NOW: SteadyTime = SteadyTime::after_start(HOUR);

/// A permit from clocks that all fit.
fn permit(kind: MassKind) -> MassPermit {
    let wall = WallTime::from_leader(at_day(0));
    let answers = [1, 2, 3].map(|number| SourceReading {
        source: SourceId::new(number),
        kind: SourceKind::Roughtime,
        operator: OperatorId::new(number),
        time: wall,
        radius: Millis::new(3_000),
        read_at: NOW,
    });
    let voters = [1, 2, 3].map(VoterId::new);
    let mut clocks = VoterClocks::new(&voters).unwrap();
    for voter in voters {
        let noted = clocks.note(voter, VoterSays::Clock(wall), NOW);
        assert_eq!(noted, Noted::Taken);
    }
    let ask = MassAsk {
        kind,
        group_time: at_day(0),
        wall,
        now: NOW,
        check: &assess_sources(&answers, NOW, &SourceRules::PLAN),
        voters: &clocks,
        last: LastCheck::At {
            time: wall.earlier(HOUR),
            at: SteadyTime::after_start(Millis::ZERO),
        },
    };
    mass_deletion_gate(&ask, &TimeRules::PLAN).says.unwrap()
}

#[test]
fn a_good_permit_gives_both_commands() {
    let permit = permit(MassKind::AccountErase);
    let due = due(account(1), at_day(0));
    let begin = propose(Ask::Begin(&due), &permit, NOW).unwrap();
    let expected = Command::Begin {
        account: account(1),
        order: place(7),
    };
    assert_eq!(begin.command(), expected);
    let erasing = Erasing {
        account: account(2),
        stage: Stage::Once(OncePart::FIRST),
    };
    let on = propose(Ask::GoOn(&erasing), &permit, NOW).unwrap();
    let account = account(2);
    assert_eq!(on.command(), Command::GoOn { account });
}

#[test]
fn a_permit_for_something_else_or_an_old_one_gives_none() {
    let due = due(account(1), at_day(0));
    let ask = Ask::Begin(&due);
    for kind in [
        MassKind::Purge,
        MassKind::LiveSetSweep,
        MassKind::LongDeleteQueue,
    ] {
        let said = propose(ask, &permit(kind), NOW);
        assert_eq!(said, Err(NotProposed::OtherPermit(kind)));
    }
    let good = permit(MassKind::AccountErase);
    let minutes = |count: u64| NOW.later(Millis::new(count * 60_000));
    assert!(propose(ask, &good, minutes(9)).is_ok());
    let old = propose(ask, &good, minutes(11));
    assert_eq!(old, Err(NotProposed::PermitTooOld));
}
