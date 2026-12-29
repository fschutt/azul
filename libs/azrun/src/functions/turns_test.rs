use std::{
    sync::{mpsc::channel, Arc},
    thread,
    time::{Duration, Instant},
};

use super::*;

/// Waits until `count` threads stand in the line.
fn until_waiting(turns: &Turns, count: usize) {
    let until = Instant::now() + Duration::from_secs(20);
    while turns.waiting() < count {
        assert!(Instant::now() < until, "{} wait", turns.waiting());
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_site_with_many_programs_makes_another_wait_for_one_of_them() {
    let turns = Arc::new(Turns::new(1));
    let first = turns.wait("many.test");
    let (tell, told) = channel();
    let mut threads = Vec::new();
    for (at, site) in ["many.test", "many.test", "one.test", "many.test"].into_iter().enumerate() {
        let tell = tell.clone();
        threads.push(thread::spawn({
            let turns = Arc::clone(&turns);
            move || {
                let turn = turns.wait(site);
                tell.send(at).unwrap();
                drop(turn);
            }
        }));
        until_waiting(&turns, at + 1);
    }
    drop(first);
    for thread in threads {
        thread.join().unwrap();
    }
    // In the order in which they came.
    assert_eq!(told.try_iter().collect::<Vec<_>>(), [0, 1, 2, 3]);
}

#[test]
fn one_site_never_has_two_turns_and_the_others_go_past_it() {
    let turns = Arc::new(Turns::new(2));
    let first = turns.wait("many.test");
    let (tell, told) = channel();
    let again = {
        let (turns, tell) = (Arc::clone(&turns), tell.clone());
        thread::spawn(move || {
            let _turn = turns.wait("many.test");
            tell.send("many.test").unwrap();
        })
    };
    until_waiting(&turns, 1);
    // The second place is free, and the one that waits for it has a turn already.
    drop(turns.wait("one.test"));
    assert!(told.try_recv().is_err(), "one site has two turns");
    drop(first);
    again.join().unwrap();
    assert_eq!(told.recv().unwrap(), "many.test");
}
