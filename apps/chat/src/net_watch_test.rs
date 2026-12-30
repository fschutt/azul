//! What a device asks the service, and what it settles with the others alone. The devices, the service and the connections are the ones
//! of net_world_test.rs.

use super::*;

#[path = "net_world_test.rs"]
mod world;
use world::{Ids, World};

const TICK: u64 = 250;
const MINUTE: u64 = 60_000;
const HOUR: u64 = 60 * MINUTE;

#[test]
fn connected_devices_leave_the_service_alone() {
    let mut w = World::new(3, 2, true);
    w.run(MINUTE, TICK);
    for (a, b) in [(0, 1), (0, 2), (1, 2)] {
        assert!(w.connected(a, b), "{a} and {b}");
    }
    // The first message of a conversation makes its key, and keys come through the service.
    w.say(0, 0, "key of the first");
    w.say(0, 1, "key of the second");
    w.run(MINUTE, TICK);
    assert!(w.everybody_has(&["key of the first", "key of the second"]));
    let before: Vec<usize> = w.devices.iter().map(world::Device::count).collect();
    let posted = w.service.posted;
    for (i, text) in ["one", "two", "three"].into_iter().enumerate() {
        w.say(i, i % 2, text);
        w.run(5_000, TICK);
    }
    assert!(w.everybody_has(&["one", "two", "three"]));
    w.run(10 * MINUTE, TICK);
    let after: Vec<usize> = w.devices.iter().map(world::Device::count).collect();
    // Who writes after a quiet minute asks once who is in the conversation. Nothing else is asked.
    assert!(before.iter().zip(&after).all(|(b, a)| a - b <= 1), "{before:?} {after:?} {:?}", w.devices[0].requests);
    assert_eq!(w.service.posted, posted, "no message went to the service");
}

/// The record comes over the connection at once and cannot be opened: its key is new, and the service has the copy sealed to this device.
#[test]
fn the_first_message_of_a_conversation_is_read_at_once() {
    let mut w = World::new(3, 1, true);
    w.run(20 * MINUTE, TICK);
    assert!(w.connected(0, 1) && w.connected(0, 2) && w.connected(1, 2));
    w.say(1, 0, "first");
    w.run(4_000, TICK);
    assert!(w.everybody_has(&["first"]), "{:?} {:?}", w.devices[0].texts, w.devices[2].texts);
}

#[test]
fn a_connection_that_dies_in_the_middle_loses_no_message() {
    let mut w = World::new(2, 1, true);
    w.run(MINUTE, TICK);
    w.say(0, 0, "first");
    w.run(TICK, TICK);
    // The connection breaks without a word: what is sent now goes nowhere, and both ends still believe in it.
    w.sleep(1);
    w.wake(1);
    w.apart.insert((0, 1));
    w.say(0, 0, "second");
    w.say(1, 0, "third");
    w.run(3 * MINUTE, TICK);
    assert!(!w.connected(0, 1));
    assert!(w.everybody_has(&["first", "second", "third"]), "{:?} {:?}", w.devices[0].texts, w.devices[1].texts);
    // The same with a cut that both hear of, in the moment after the record went out.
    w.apart.clear();
    w.run(20 * MINUTE, TICK);
    assert!(w.connected(0, 1), "they found each other again");
    w.say(0, 0, "fourth");
    w.cut(|_| true);
    w.apart.insert((0, 1));
    w.run(3 * MINUTE, TICK);
    assert!(w.everybody_has(&["fourth"]));
}

#[test]
fn two_people_who_are_never_online_together_read_each_other() {
    let mut w = World::new(2, 1, true);
    // The first hears that the second joined: a message is sealed to the members its writer knows.
    w.run(MINUTE, TICK);
    w.stop(1);
    w.say(0, 0, "are you there");
    w.run(10_000, TICK);
    w.stop(0);
    w.start(1, false);
    w.run(10_000, TICK);
    w.say(1, 0, "now I am");
    w.run(10_000, TICK);
    w.stop(1);
    w.start(0, false);
    w.run(10_000, TICK);
    assert!(w.everybody_has(&["are you there", "now I am"]), "{:?} {:?}", w.devices[0].texts, w.devices[1].texts);
    // Both have both on their disks. The service forgets a message when the last of them has said so.
    w.stop(0);
    w.start(1, false);
    w.run(MINUTE, TICK);
    w.start(0, false);
    w.run(MINUTE, TICK);
    w.stop(1);
    w.start(1, false);
    w.run(MINUTE, TICK);
    assert_eq!(w.service.kept(), 0, "nothing is left on the service");
}

#[test]
fn of_three_members_the_one_who_is_away_gets_it_later_and_only_for_him_the_service_keeps_it() {
    let mut w = World::new(3, 1, true);
    w.run(MINUTE, TICK);
    w.stop(2);
    w.run(MINUTE, TICK);
    w.say(0, 0, "for all three");
    w.run(5_000, TICK);
    assert_eq!(w.devices[1].texts, ["for all three"], "the one who is connected has it at once");
    assert_eq!((w.service.posted, w.service.kept()), (1, 1));
    // The writer is gone when the third one comes.
    w.stop(0);
    w.start(2, false);
    w.run(30_000, TICK);
    assert!(w.everybody_has(&["for all three"]));
    assert!(w.connected(1, 2), "the one who came dialed the other, who had asked nobody");
}

#[test]
fn a_phone_that_sleeps_has_everything_soon_after_it_wakes() {
    let mut w = World::new(2, 1, true);
    w.run(MINUTE, TICK);
    w.sleep(1);
    w.say(0, 0, "good night");
    w.run(20 * MINUTE, TICK);
    assert_eq!(w.service.kept(), 1, "nobody confirmed it, so the service has it");
    w.say(0, 0, "good morning");
    w.run(10 * MINUTE, TICK);
    w.wake(1);
    w.run(5_000, TICK);
    assert!(w.everybody_has(&["good night", "good morning"]), "{:?}", w.devices[1].texts);
}

#[test]
fn a_crash_before_the_word_came_back_sends_the_message_again_after_the_start() {
    let mut w = World::new(2, 1, true);
    w.stop(1);
    w.service.down = true;
    w.say(0, 0, "nobody hears this");
    w.run(MINUTE, TICK);
    w.stop(0);
    w.service.down = false;
    w.start(0, false);
    w.run(10_000, TICK);
    w.stop(0);
    w.start(1, false);
    w.run(MINUTE, TICK);
    assert!(w.everybody_has(&["nobody hears this"]));
}

#[test]
fn a_device_that_is_online_and_cannot_be_reached_is_heard_through_the_service_at_once() {
    let mut w = World::new(2, 1, true);
    // They know each other, and then the way between them is gone.
    w.run(MINUTE, TICK);
    w.apart.insert((0, 1));
    w.cut(|_| true);
    w.devices[0].front = true;
    w.run(2 * MINUTE, TICK);
    let start = w.now;
    w.say(1, 0, "through the service");
    while !w.everybody_has(&["through the service"]) {
        w.run(TICK, TICK);
        // The key is made first, and the service looks every two seconds.
        assert!(w.now - start < 5_000, "{} ms", w.now - start);
    }
}

#[test]
fn somebody_who_joined_a_moment_ago_is_taken_in_after_one_question() {
    let mut w = World::new(2, 1, true);
    w.run(MINUTE, TICK);
    let before = w.devices[0].count();
    // A third one with the link: the two have not heard of him.
    let mut third = World::new(1, 1, true).devices.pop().expect("a device");
    third.net = Net::new("https://meet.example");
    w.add(third);
    w.run(MINUTE, TICK);
    assert!(w.connected(0, 2) && w.connected(1, 2));
    assert!(w.devices[0].count() - before <= 4, "{:?}", w.devices[0].requests);
    w.say(2, 0, "hello all");
    w.run(20_000, TICK);
    w.say(0, 0, "welcome");
    w.run(20_000, TICK);
    assert!(w.everybody_has(&["hello all", "welcome"]), "{:?}", w.devices.iter().map(|d| d.texts.clone()).collect::<Vec<_>>());
}

#[test]
fn a_service_without_the_one_request_is_asked_as_before() {
    let mut w = World::new(2, 1, false);
    w.run(MINUTE, TICK);
    w.say(0, 0, "old service");
    w.run(10_000, TICK);
    assert!(w.everybody_has(&["old service"]));
    assert!(w.devices[0].requests.get("Announce").is_some_and(|n| *n >= 3) && w.devices[0].requests.get("Watch") == Some(&1), "{:?}", w.devices[0].requests);
}

/// The requests of device 0 in a day with ten conversations. The day is 24 hours with the app open, eight of them at the desk. A service
/// that does not know the one request is asked the way every service was asked before: an hour of it is counted, times 24.
///
/// How many there are depends on the ids of the devices, so they are the same in every run, once with each of the two as the one that asks
/// for both. With random ids it were 98 to 108, and a limit of 100 was passed in half of all runs.
#[test]
fn the_requests_of_a_day() {
    let day = |others_on: bool, knows_sync: bool, ids: Ids| {
        let mut w = World::with_ids(2, 10, knows_sync, ids);
        w.run(MINUTE, TICK);
        if !others_on {
            w.stop(1);
        }
        if !knows_sync {
            w.run(5 * MINUTE, TICK);
            let before = w.devices[0].count();
            w.run(HOUR, TICK);
            return 24 * (w.devices[0].count() - before);
        }
        // The first requests of the start count.
        for quarter in 0..24 * 4_u64 {
            let desk = (36..68).contains(&quarter);
            w.devices[0].front = desk;
            if desk && quarter % 2 == 0 {
                w.say(0, (quarter % 10) as usize, &format!("at {quarter}"));
            }
            w.run(10 * MINUTE, 1_000);
            w.devices[0].front = false;
            w.run(5 * MINUTE, 1_000);
        }
        println!("DAY {others_on} {ids:?} {:?}", w.devices[0].requests);
        w.devices[0].count()
    };
    let (asks, relies) = (day(true, true, Ids::FirstIsLowest), day(true, true, Ids::FirstIsHighest));
    let away = day(false, true, Ids::FirstIsLowest);
    let (connected_before, away_before) = (day(true, false, Ids::FirstIsLowest), day(false, false, Ids::FirstIsLowest));
    println!("DAY everybody connected: {connected_before} before, {asks} now for the one that asks, {relies} for the other");
    println!("DAY nobody else online: {away_before} before, {away} now");
    assert!(asks < 110 && relies < 110, "{asks} {relies}");
    assert!(away < 3_000, "{away}");
    assert!(connected_before > 50_000 && away_before > 100_000);
}

/// Five people in three conversations, and in each somebody more who is away: one device asks for all of them.
#[test]
fn of_five_connected_devices_one_asks_for_who_is_away() {
    let mut w = World::new(6, 3, true);
    w.run(MINUTE, TICK);
    w.stop(5);
    w.run(10 * MINUTE, TICK);
    let before: Vec<usize> = w.devices.iter().map(world::Device::count).collect();
    w.run(3 * HOUR, TICK);
    let asked: Vec<usize> = w.devices.iter().zip(&before).take(5).map(|(d, b)| d.count() - b).collect();
    println!("DAY three hours of five devices, one member away: {asked:?} requests");
    assert_eq!(asked.iter().filter(|n| **n > 10).count(), 1, "{asked:?}");
    // The one that asks goes: another one does. For some minutes others look too, as long as their list says that it is online.
    let asker = asked.iter().position(|n| *n > 10).unwrap();
    w.stop(asker);
    let before: Vec<usize> = w.devices.iter().map(world::Device::count).collect();
    w.run(3 * HOUR, TICK);
    let asked: Vec<usize> = w.devices.iter().zip(&before).take(5).map(|(d, b)| d.count() - b).collect();
    assert_eq!(asked.iter().filter(|n| **n > 10).count(), 1, "{asked:?}");
    // Who comes back is connected to all of them, and has what was written meanwhile.
    let writer = (0..5).find(|i| *i != asker).unwrap();
    w.say(writer, 0, "while you were away");
    w.run(MINUTE, TICK);
    w.start(5, false);
    w.run(MINUTE, TICK);
    assert!(w.devices[5].texts.iter().any(|t| t == "while you were away"));
}
