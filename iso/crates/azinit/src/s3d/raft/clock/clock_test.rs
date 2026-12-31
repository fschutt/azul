//! What a server knows about the time: which clocks count, for how long, and what its status says.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::time_doc::{ClockDoubt, ClockState, Deletions, ServerAnswer};
use azlin_proto::units::{Millis, Secs};
use azlin_regbase::LeaderTime;
use azlin_timeguard::mass::MassWait;
use azlin_timeguard::rules::TimeRules;
use azlin_timeguard::sources::{NoTime, UntrustedWhy};
use azlin_timeguard::MassKind;

use super::servers::OwnMachine;
use super::testing::{keeper, wait_until_certain, Clock, Speaks, World, DAY};
use super::{
    ClockWord, Clocks, Doubt, Moment, NoServers, ServerClocks, TimeKeeper, TimeSays, Waits,
};

const MINUTE: Duration = Duration::from_secs(60);
const HOUR: Duration = Duration::from_secs(3_600);

/// Server 1 with this clock, which has asked the time servers once.
async fn knows(world: &Arc<World>, clock: &Arc<Clock>) -> Arc<TimeKeeper> {
    let time = keeper(1, clock);
    time.begin(world.clone());
    wait_until_certain(&time).await;
    time
}

fn date(clock: &Clock) -> LeaderTime {
    LeaderTime::from_secs(u64::try_from(clock.secs()).unwrap())
}

/// A server says now what its clock shows, and it trusts it.
fn shows(clock: &Clock) -> ClockWord {
    ClockWord::Shows(Millis::new(u64::try_from(clock.secs()).unwrap() * 1000))
}

/// Asks for a purge up to now. `voters` are the sets that have to agree.
async fn purge(time: &TimeKeeper, clock: &Clock, voters: &[&[u64]]) -> Result<(), Waits> {
    let voters: Vec<BTreeSet<u64>> = voters
        .iter()
        .map(|set| set.iter().copied().collect())
        .collect();
    time.permit(MassKind::Purge, &voters, date(clock))
        .await
        .map(drop)
}

/// A purge of a million versions is a thousand entries. RED when each of them makes a round of questions, and also when one round is good
/// for ever.
#[tokio::test]
async fn a_purge_in_many_pages_asks_the_time_servers_once() {
    let world = World::at_noon();
    let clock = world.clock(0);
    let time = knows(&world, &clock).await;
    assert_eq!(world.rounds(), 1, "the round of the start");
    for _page in 0..100 {
        assert_eq!(purge(&time, &clock, &[&[1]]).await, Ok(()));
    }
    assert_eq!(world.rounds(), 2);
    world.pass(9 * MINUTE);
    assert_eq!(purge(&time, &clock, &[&[1]]).await, Ok(()));
    assert_eq!(world.rounds(), 2);
    world.pass(2 * MINUTE);
    assert_eq!(purge(&time, &clock, &[&[1]]).await, Ok(()));
    assert_eq!(world.rounds(), 3, "the permit was eleven minutes old");
}

/// A permit is good for ten minutes, and a minute after it somebody sets the clock. RED when the next page of the purge goes on.
#[tokio::test]
async fn a_clock_that_jumps_ends_a_permit() {
    let world = World::at_noon();
    let clock = world.clock(0);
    let time = knows(&world, &clock).await;
    assert_eq!(purge(&time, &clock, &[&[1]]).await, Ok(()));
    clock.set_ahead(60);
    let answer = purge(&time, &clock, &[&[1]]).await;
    assert!(
        matches!(
            answer,
            Err(Waits::Clocks(MassWait::Untrusted(UntrustedWhy::TooFarOff(
                _
            ))))
        ),
        "{answer:?}"
    );
}

/// All clocks are right, and the entry names a date of tomorrow, because it was made by something else than the clock. RED when only the
/// clocks are compared and not the date, with a permit there or without one.
#[tokio::test]
async fn a_date_of_tomorrow_waits_even_when_the_clock_is_right() {
    let world = World::at_noon();
    let clock = world.clock(0);
    let time = knows(&world, &clock).await;
    let voters = [BTreeSet::from([1])];
    let tomorrow = LeaderTime::from_secs(u64::try_from(world.secs() + DAY).unwrap());
    for _twice in 0..2 {
        let answer = time.permit(MassKind::Purge, &voters, tomorrow).await;
        assert!(
            matches!(
                answer,
                Err(Waits::Clocks(MassWait::GroupTimeIsAhead(by))) if by == Millis::new(86_400_000)
            ),
            "{answer:?}"
        );
        assert_eq!(purge(&time, &clock, &[&[1]]).await, Ok(()));
    }
}

/// Servers 2 and 3 go and 4 and 5 come in. Until that is done the old voters and the new ones have to agree, each with a majority. RED when
/// one of the two sets is enough.
#[tokio::test]
async fn while_the_voters_change_both_sets_have_to_agree() {
    let world = World::at_noon();
    let clock = world.clock(0);
    let time = knows(&world, &clock).await;
    let both: [&[u64]; 2] = [&[1, 2, 3], &[1, 4, 5]];
    let one_of_three = Err(Waits::Clocks(MassWait::VotersDisagree {
        fit: 1,
        needed: 2,
    }));
    assert_eq!(purge(&time, &clock, &both).await, one_of_three);
    time.heard(2, shows(&clock));
    assert_eq!(purge(&time, &clock, &both).await, one_of_three);
    time.heard(4, ClockWord::Wrong);
    assert_eq!(purge(&time, &clock, &both).await, one_of_three);
    time.heard(5, shows(&clock));
    assert_eq!(purge(&time, &clock, &both).await, Ok(()));
}

/// Server 2 said six seconds ago that its clock is right, and is silent since then. RED when its old word still counts.
#[tokio::test]
async fn a_voter_that_was_not_heard_lately_does_not_count() {
    let world = World::at_noon();
    let clock = world.clock(0);
    let time = knows(&world, &clock).await;
    time.heard(2, shows(&clock));
    world.pass(Duration::from_secs(6));
    assert_eq!(
        purge(&time, &clock, &[&[1, 2, 3]]).await,
        Err(Waits::Clocks(MassWait::VotersDisagree {
            fit: 1,
            needed: 2
        }))
    );
    time.heard(2, shows(&clock));
    assert_eq!(purge(&time, &clock, &[&[1, 2, 3]]).await, Ok(()));
}

/// The way to the time servers breaks. What the server knows is good for a day for what it deletes on its own disks; a mass deletion asks
/// anew and waits at once. RED when the last time lasts for ever, or when one lost round forgets it.
#[tokio::test]
async fn without_an_answer_the_last_time_is_good_for_a_day() {
    let world = World::at_noon();
    let clock = world.clock(0);
    let time = knows(&world, &clock).await;
    world.servers(&[Speaks::Silent; 3]);
    world.pass(23 * HOUR);
    assert_eq!(
        purge(&time, &clock, &[&[1]]).await,
        Err(Waits::Clocks(MassWait::Untrusted(UntrustedWhy::NoTime(
            NoTime::TooFewOperators {
                heard: 0,
                needed: 3
            }
        ))))
    );
    assert!(matches!(time.now(), TimeSays::Certain(_)));
    assert_eq!(time.word(), shows(&clock));
    world.pass(2 * HOUR);
    assert_eq!(
        time.now(),
        TimeSays::NotCertain(Doubt::NotCompared(UntrustedWhy::CheckIsOld))
    );
    assert!(matches!(time.word(), ClockWord::NotCompared(_)));
}

/// The list of time servers in the map has a fault. RED when that reads as "all is well", or when the status does not say what is wrong.
#[tokio::test]
async fn a_cluster_that_can_ask_no_time_server_deletes_nothing_and_says_why() {
    let world = World::at_noon();
    let clock = world.clock(0);
    world.servers(&[]);
    let time = keeper(1, &clock);
    time.begin(world.clone());
    assert_eq!(
        purge(&time, &clock, &[&[1]]).await,
        Err(Waits::NoServers(NoServers::List("a key is none".into())))
    );
    let status = time.status();
    let ClockState::NotCertain {
        why: ClockDoubt::NoServers,
        text,
    } = &status.clock
    else {
        panic!("{status:?}");
    };
    assert!(
        text.contains("azctl map time-servers") && text.contains("a key is none"),
        "{text}"
    );
    assert!(
        matches!(&status.deletions, Deletions::Waiting { why, .. } if why == "no-servers"),
        "{status:?}"
    );
}

/// One of three time servers lies: the other two decide, and the status names it. Three different times are no time at all.
#[tokio::test]
async fn one_time_server_that_lies_is_named_and_three_that_disagree_are_no_time() {
    let world = World::at_noon();
    let clock = world.clock(0);
    world.servers(&[Speaks::Truth, Speaks::Ahead(DAY), Speaks::Truth]);
    let time = knows(&world, &clock).await;
    let status = time.status();
    assert_eq!(status.clock, ClockState::Certain { ahead_ms: 0 });
    let said: Vec<ServerAnswer> = status.asked.into_iter().map(|one| one.said).collect();
    assert_eq!(
        said,
        [
            ServerAnswer::Time { clock_ahead_ms: 0 },
            ServerAnswer::OtherTime {
                clock_ahead_ms: -DAY * 1000
            },
            ServerAnswer::Time { clock_ahead_ms: 0 },
        ]
    );

    world.servers(&[Speaks::Truth, Speaks::Ahead(DAY), Speaks::Ahead(2 * DAY)]);
    assert_eq!(
        purge(&time, &clock, &[&[1]]).await,
        Err(Waits::Clocks(MassWait::Untrusted(UntrustedWhy::NoTime(
            NoTime::SourcesDisagree
        ))))
    );
    // that is news about the time itself: what was known before does not count any more
    let status = time.status();
    assert!(
        matches!(
            status.clock,
            ClockState::NotCertain {
                why: ClockDoubt::AnswersDisagree,
                ..
            }
        ),
        "{status:?}"
    );
}

/// An operator reads for how long deletions have been waiting. The clock that is wrong is not used to count it.
#[tokio::test]
async fn the_status_counts_how_long_deletions_wait() {
    let world = World::at_noon();
    let clock = world.clock(0);
    let time = knows(&world, &clock).await;
    assert_eq!(time.status().deletions, Deletions::NoneDue);
    assert_eq!(purge(&time, &clock, &[&[1]]).await, Ok(()));
    world.pass(30 * MINUTE);
    clock.set_ahead(400 * DAY);
    for _minute in 0..5 {
        assert!(purge(&time, &clock, &[&[1]]).await.is_err());
        world.pass(MINUTE);
    }
    let status = time.status();
    assert_eq!(status.deletions_for, Secs::new(300));
    assert_eq!(status.clock_for, Secs::new(300));
    clock.set_ahead(0);
    assert_eq!(purge(&time, &clock, &[&[1]]).await, Ok(()));
    let status = time.status();
    assert_eq!(status.deletions, Deletions::Allowed);
    assert_eq!(status.deletions_for, Secs::ZERO);
}

/// The two clocks of this machine: the one runs on, and the other shows the time that every other part of the program works with.
#[test]
fn the_clocks_of_this_server_are_those_of_the_program() {
    let before = crate::util::now();
    let first = ServerClocks.moment();
    let second = ServerClocks.moment();
    let after = crate::util::now();
    assert!(first.steady <= second.steady);
    let secs = i64::try_from(first.wall.whole_secs().as_secs()).unwrap();
    // another test of this program may move the clock for a moment
    if crate::util::clock_offset() == 0 {
        assert!(before <= secs && secs <= after, "{before} {secs} {after}");
    }
}

/// A cluster of a developer has no time servers. RED when a server whose clock a test has moved is trusted there: the test would pass
/// although the server deletes too early.
#[tokio::test]
async fn a_developers_cluster_finds_out_a_clock_that_was_moved() {
    /// The clocks of this machine, an hour ahead.
    struct Moved;
    impl Clocks for Moved {
        fn moment(&self) -> Moment {
            let now = ServerClocks.moment();
            Moment {
                wall: super::WallTime::from_millis(super::program_millis())
                    .later(Millis::new(3_600_000)),
                steady: now.steady,
            }
        }
    }
    let time = TimeKeeper::new(1, Arc::new(Moved), TimeRules::PLAN);
    time.begin(Arc::new(OwnMachine));
    let voters = [BTreeSet::from([1])];
    let answer = time
        .permit(MassKind::Purge, &voters, LeaderTime::from_secs(1))
        .await;
    assert!(
        matches!(
            answer,
            Err(Waits::Clocks(MassWait::Untrusted(UntrustedWhy::TooFarOff(
                _
            ))))
        ),
        "{answer:?}"
    );
}
