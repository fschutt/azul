use std::{
    sync::{mpsc::channel, Arc},
    thread,
    time::{Duration, Instant},
};

use super::*;

static GOES_ON: AtomicBool = AtomicBool::new(false);

/// The turn of a version that does not end.
fn turn_of<'a>(turns: &'a Turns, site: &str) -> Turn<'a> {
    match turns.wait(site, &GOES_ON) {
        Waited::Turn(turn) => turn,
        Waited::Over => panic!("{site} is not over"),
    }
}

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
    let first = turn_of(&turns, "many.test");
    let (tell, told) = channel();
    let mut threads = Vec::new();
    // Seven more versions of the first site, then one of another.
    for (at, site) in ["many.test"; 7].into_iter().chain(["one.test"]).enumerate() {
        let tell = tell.clone();
        threads.push(thread::spawn({
            let turns = Arc::clone(&turns);
            move || {
                let turn = turn_of(&turns, site);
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
    // The other site is the next one, and the versions of one site keep their order.
    assert_eq!(told.try_iter().collect::<Vec<_>>(), [7, 0, 1, 2, 3, 4, 5, 6]);
    assert!(turns.lock().last.is_empty(), "nothing is kept of sites that wait for nothing");
}

#[test]
fn one_site_never_has_two_turns_and_the_others_go_past_it() {
    let turns = Arc::new(Turns::new(2));
    let first = turn_of(&turns, "many.test");
    let (tell, told) = channel();
    let again = {
        let (turns, tell) = (Arc::clone(&turns), tell.clone());
        thread::spawn(move || {
            let _turn = turn_of(&turns, "many.test");
            tell.send("many.test").unwrap();
        })
    };
    until_waiting(&turns, 1);
    // The second place is free, and the one that waits for it has a turn already.
    drop(turn_of(&turns, "one.test"));
    assert!(told.try_recv().is_err(), "one site has two turns");
    drop(first);
    again.join().unwrap();
    assert_eq!(told.recv().unwrap(), "many.test");
}

/// The version before it is compiled for ten minutes. Who ended this one meanwhile does not wait for that.
#[test]
fn a_version_that_ended_leaves_the_line() {
    let turns = Arc::new(Turns::new(1));
    let first = turn_of(&turns, "many.test");
    let over = Arc::new(AtomicBool::new(false));
    let waits = {
        let (turns, over) = (Arc::clone(&turns), Arc::clone(&over));
        thread::spawn(move || matches!(turns.wait("one.test", &over), Waited::Over))
    };
    until_waiting(&turns, 1);
    over.store(true, Ordering::SeqCst);
    assert!(waits.join().unwrap(), "it has a turn");
    assert_eq!(turns.waiting(), 0);
    drop(first);
    assert!(turns.lock().last.is_empty());
}
