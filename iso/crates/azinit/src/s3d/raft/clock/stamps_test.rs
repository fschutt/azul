//! The time that a leader writes into the entries, with clocks and time servers of the test.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::time_doc::{ClockSaid, EntryTimes};
use azlin_proto::units::Millis;
use azlin_regbase::{LeaderTime, VoterId};
use azlin_timeguard::{Held, How, Leadership, Sure};

use super::super::testing::{keeper, wait_until_certain, Clock, Speaks, World, DAY, NOON};
use super::super::ClockWord;
use super::*;

/// So many seconds after noon.
fn at(secs: i64) -> LeaderTime {
    LeaderTime::from_secs(u64::try_from(NOON + secs).unwrap())
}

fn sets(voters: &[&[u64]]) -> Vec<BTreeSet<u64>> {
    let set = |voters: &&[u64]| voters.iter().copied().collect();
    voters.iter().map(set).collect()
}

/// Servers 2 and 3 answer now, and their clocks show this.
fn both_say(time: &TimeKeeper, word: fn(Millis) -> ClockWord, clock: &Clock) {
    for server in [2, 3] {
        let millis = u64::try_from(clock.secs()).unwrap() * 1000;
        time.heard(server, word(Millis::new(millis)));
    }
}

/// Server 1 knows the time and has just begun to lead, in term 4. The last entry of its log is ten seconds old.
async fn leads(world: &Arc<World>, clock: &Arc<Clock>) -> Arc<TimeKeeper> {
    let time = keeper(1, clock);
    time.begin(world.clone());
    wait_until_certain(&time).await;
    time.take_office(4, at(-10));
    time
}

/// The clock of the leader jumps a day ahead. RED when an entry gets a time of tomorrow: every wait of the group that ends until then would
/// be over.
#[tokio::test]
async fn a_clock_that_jumps_moves_no_entry() {
    let world = World::at_noon();
    let (clock, right) = (world.clock(0), world.clock(0));
    let time = leads(&world, &clock).await;
    let three = sets(&[&[1, 2, 3]]);
    both_say(&time, ClockWord::Shows, &right);
    let stamp = time.stamp(4, &three).unwrap();
    assert_eq!((stamp.time, stamp.sure), (at(0), Sure::Agreed));
    assert_eq!(time.status().entries, EntryTimes::Agreed);

    clock.set_ahead(DAY);
    for passed in [0, 30, 30] {
        world.pass(Duration::from_secs(passed));
        both_say(&time, ClockWord::Shows, &right);
        let stamp = time.stamp(4, &three).unwrap();
        assert_eq!((stamp.time, stamp.sure), (at(0), Sure::NotAgreed));
        assert!(matches!(stamp.how, How::Held(Held::OwnClock(_))));
    }
    assert!(matches!(
        time.status().entries,
        EntryTimes::StandStill { .. }
    ));
    // the two others have good clocks
    let to = VoterId::new(2);
    let leads = time.leadership(4, &three);
    assert!(matches!(leads, Leadership::HandOver { to: next, .. } if next == to));

    // somebody sets it right
    clock.set_ahead(0);
    both_say(&time, ClockWord::Shows, &right);
    let stamp = time.stamp(4, &three).unwrap();
    assert_eq!((stamp.time, stamp.sure), (at(60), Sure::Agreed));
    assert_eq!(time.leadership(4, &three), Leadership::Keep);
}

/// A firewall drops the answers of the time servers. RED when the time stands still then: nobody could sign in after a few minutes. RED too
/// when the group is sure of it, because then waits would end by clocks that nobody has compared.
#[tokio::test]
async fn without_signed_time_the_entries_go_on_and_no_wait_ends() {
    let world = World::at_noon();
    let clock = world.clock(0);
    let time = keeper(1, &clock);
    time.take_office(1, at(-10));
    let three = sets(&[&[1, 2, 3]]);
    for secs in [0, 60, 120] {
        both_say(&time, ClockWord::NotCompared, &clock);
        let stamp = time.stamp(1, &three).unwrap();
        assert_eq!((stamp.time, stamp.sure), (at(secs), Sure::NotAgreed));
        world.pass(Duration::from_secs(60));
    }
    assert!(matches!(
        time.status().entries,
        EntryTimes::NotAgreed { .. }
    ));
}

/// The leader before this one was five seconds ahead. RED when an entry of the new leader is earlier than one that stands before it.
#[tokio::test]
async fn a_new_leader_writes_no_earlier_time_than_the_log_has() {
    let world = World::at_noon();
    let clock = world.clock(0);
    let time = keeper(1, &clock);
    time.begin(world.clone());
    wait_until_certain(&time).await;
    let alone = sets(&[&[1]]);
    assert_eq!(time.stamp(4, &alone), Err(NoStamp::NotInOffice));
    time.take_office(4, at(5));
    let stamp = time.stamp(4, &alone).unwrap();
    assert_eq!((stamp.time, stamp.sure), (at(5), Sure::NotAgreed));
    world.pass(Duration::from_secs(6));
    let stamp = time.stamp(4, &alone).unwrap();
    assert_eq!((stamp.time, stamp.sure), (at(6), Sure::Agreed));
}

/// The clock of the leader is a year ahead when it signs a pass for one hour. RED when there is a time for that: the pass would open the door
/// for a year.
#[tokio::test]
async fn a_leader_a_year_ahead_signs_with_no_time_at_all() {
    let world = World::at_noon();
    let clock = world.clock(0);
    let three = sets(&[&[1, 2, 3]]);
    let mine = Leads::Me {
        term: 4,
        voters: &three,
    };
    let time = leads(&world, &clock).await;
    // its clock fits the signed time, so it needs nobody else
    assert_eq!(time.to_sign(mine), Ok(at(0)));
    clock.set_ahead(365 * DAY);
    for leads in [mine, Leads::NotMe] {
        let none = time.to_sign(leads);
        assert!(matches!(none, Err(NotSigned::ClockIsWrong(_))), "{none:?}");
    }

    // the next one was started a moment ago and has asked nobody yet
    let time = keeper(1, &clock);
    let nobody = NoStamp::TooFewAnswer {
        heard: 1,
        needed: 2,
    };
    assert_eq!(time.to_sign(mine), Err(NotSigned::NoStamp(nobody)));
    // the voters are in this year
    both_say(&time, ClockWord::NotCompared, &world.clock(0));
    assert_eq!(time.to_sign(mine), Ok(at(0)));
    // signing makes no entry, and the leader has still to read its log
    assert!(!time.holds_office(4));
}

/// A new cluster has one server, and a firewall that lets no question out to the time servers. RED when it gets no time to sign with: it would
/// never make its first keys, and nobody could ever sign in.
#[tokio::test]
async fn a_new_server_alone_can_sign_before_anybody_has_told_it_the_time() {
    let world = World::at_noon();
    let clock = world.clock(0);
    let alone = sets(&[&[1]]);
    let time = keeper(1, &clock);
    let mine = Leads::Me {
        term: 1,
        voters: &alone,
    };
    assert_eq!(time.to_sign(mine), Ok(at(0)));
    time.take_office(1, LeaderTime::from_secs(0));
    let stamp = time.stamp(1, &alone).unwrap();
    assert_eq!((stamp.time, stamp.sure), (at(0), Sure::NotAgreed));
    // the time servers do not answer
    world.servers(&[Speaks::Silent; 3]);
    time.begin(world.clone());
    let rounds = world.rounds();
    while world.rounds() == rounds {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    world.pass(Duration::from_secs(3600));
    assert_eq!(time.to_sign(mine), Ok(at(3600)));
}

/// Two entries are the first ones of a term at the same moment, and both let the leader read the log. RED when the second reading takes back
/// what the first entry has got already.
#[tokio::test]
async fn a_leader_takes_office_once_in_a_term() {
    let world = World::at_noon();
    let clock = world.clock(0);
    let time = leads(&world, &clock).await;
    let alone = sets(&[&[1]]);
    assert_eq!(time.stamp(4, &alone).unwrap().time, at(0));
    clock.set_ahead(-5);
    time.take_office(4, at(-10));
    time.take_office(3, at(-10));
    assert_eq!(time.stamp(4, &alone).unwrap().time, at(0));
    assert!(time.holds_office(4));
    assert!(!time.holds_office(5));
    time.take_office(5, at(0));
    assert_eq!(time.stamp(4, &alone), Err(NoStamp::NotInOffice));
    assert_eq!(time.stamp(5, &alone).unwrap().time, at(0));
}

/// Both others are silent for six seconds. RED when the entry gets the time of the one before it: that one can be of yesterday, and an entry
/// that begins a wait of a day would end it at once.
#[tokio::test]
async fn an_entry_gets_no_old_time_because_nobody_answers() {
    let world = World::at_noon();
    let clock = world.clock(0);
    let time = leads(&world, &clock).await;
    let three = sets(&[&[1, 2, 3]]);
    let nobody = Err(NoStamp::TooFewAnswer {
        heard: 1,
        needed: 2,
    });
    assert_eq!(time.stamp(4, &three), nobody);
    both_say(&time, ClockWord::Shows, &clock);
    assert!(time.stamp(4, &three).is_ok());
    world.pass(Duration::from_secs(6));
    assert_eq!(time.stamp(4, &three), nobody);
    // a server that answers and says that its clock is wrong is there: files are saved, and nobody is sure of the time
    for server in [2, 3] {
        time.heard(server, ClockWord::Wrong);
    }
    let stamp = time.stamp(4, &three).unwrap();
    assert_eq!((stamp.time, stamp.sure), (at(0), Sure::NotAgreed));
}

/// Servers 2 and 3 go, and 4 and 5 come in. RED when one of the two sets is enough to be sure of the time, or to go further than the other.
#[tokio::test]
async fn while_the_voters_change_the_slower_set_decides() {
    let world = World::at_noon();
    let (clock, slow) = (world.clock(0), world.clock(-7));
    let time = leads(&world, &clock).await;
    let both = sets(&[&[1, 2, 3], &[1, 4, 5]]);
    let says = |server, word: fn(Millis) -> ClockWord, clock: &Clock| {
        let millis = u64::try_from(clock.secs()).unwrap() * 1000;
        time.heard(server, word(Millis::new(millis)));
    };
    for server in [2, 3] {
        says(server, ClockWord::Shows, &clock);
    }
    for server in [4, 5] {
        says(server, ClockWord::Shows, &slow);
    }
    let stamp = time.stamp(4, &both).unwrap();
    assert_eq!((stamp.time, stamp.sure), (at(-7), Sure::Agreed));
    // the new ones have compared their clocks with nobody
    for server in [4, 5] {
        says(server, ClockWord::NotCompared, &clock);
    }
    let stamp = time.stamp(4, &both).unwrap();
    assert_eq!((stamp.time, stamp.sure), (at(0), Sure::NotAgreed));
}

/// The clock of one server of three is wrong. The time goes on, and the operator reads on the page of the leader which server it is. RED
/// when the page does not name it.
#[tokio::test]
async fn the_status_names_the_server_whose_clock_is_wrong() {
    let world = World::at_noon();
    let clock = world.clock(0);
    let time = leads(&world, &clock).await;
    both_say(&time, ClockWord::Shows, &clock);
    time.heard(3, ClockWord::Wrong);
    let stamp = time.stamp(4, &sets(&[&[1, 2, 3]])).unwrap();
    assert_eq!((stamp.time, stamp.sure), (at(0), Sure::Agreed));
    world.pass(Duration::from_secs(2));
    let others = time.status().others;
    let said: Vec<_> = others
        .into_iter()
        .map(|other| (other.server, other.said, other.ago.get()))
        .collect();
    let fits = ClockSaid::Fits {
        ahead_of_mine_ms: 0,
    };
    assert_eq!(said, [(2, fits, 2), (3, ClockSaid::Wrong, 2)]);
}

/// A test of a developer's cluster lets fifteen days go by, purges, and takes them back. RED when the entries after that have a time in the
/// future until the fifteen days are really over, or when the server deletes nothing because its clock moved.
#[tokio::test]
async fn a_test_can_let_days_go_by_and_take_them_back() {
    let world = World::at_noon();
    let clock = world.clock(0);
    let time = leads(&world, &clock).await;
    let alone = sets(&[&[1]]);
    world.pass(Duration::from_secs(15 * 86_400));
    time.moved_by_a_test().await;
    assert!(!time.holds_office(4));
    time.take_office(4, at(0));
    let stamp = time.stamp(4, &alone).unwrap();
    assert_eq!((stamp.time, stamp.sure), (at(15 * DAY), Sure::Agreed));

    clock.set_ahead(-60);
    time.moved_by_a_test().await;
    time.take_office(4, at(15 * DAY));
    let stamp = time.stamp(4, &alone).unwrap();
    assert_eq!(stamp.time, at(15 * DAY - 60));
}
