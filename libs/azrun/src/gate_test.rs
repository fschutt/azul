use std::{sync::mpsc, thread};

use super::*;

const SHORT: Duration = Duration::from_millis(60);
const LONG: Duration = Duration::from_secs(5);

#[test]
fn a_free_gate_lets_one_caller_through_and_takes_its_place() {
    let gate = Gate::new(1);
    let permit = gate.acquire(1, 8, LONG).unwrap();
    assert_eq!((gate.free(), permit.places()), (0, 1));
    drop(permit);
    assert_eq!(gate.free(), 1);
}

#[test]
fn a_second_caller_waits_for_the_first_and_then_gets_its_turn() {
    let gate = Gate::new(1);
    let first = gate.acquire(1, 8, LONG).unwrap();
    let (sender, receiver) = mpsc::channel();
    let waiter = {
        let gate = Arc::clone(&gate);
        thread::spawn(move || {
            let got = gate.acquire(1, 8, LONG).is_ok();
            sender.send(got).unwrap();
        })
    };
    assert!(receiver.recv_timeout(SHORT).is_err(), "the second caller must wait");
    assert_eq!(gate.waiting(), 1);
    drop(first);
    assert!(receiver.recv_timeout(LONG).unwrap());
    waiter.join().unwrap();
}

#[test]
fn a_caller_that_waits_too_long_is_turned_away_and_leaves_the_queue() {
    let gate = Gate::new(1);
    let _held = gate.acquire(1, 8, LONG).unwrap();
    assert_eq!(gate.acquire(1, 8, SHORT).unwrap_err(), Denied::Waited);
    assert_eq!(gate.waiting(), 0);
}

#[test]
fn a_full_queue_turns_a_caller_away_at_once() {
    let gate = Gate::new(1);
    let _held = gate.acquire(1, 1, LONG).unwrap();
    let queued = {
        let gate = Arc::clone(&gate);
        thread::spawn(move || gate.acquire(1, 1, Duration::from_millis(400)).is_err())
    };
    while gate.waiting() < 1 {
        thread::sleep(Duration::from_millis(5));
    }
    let started = Instant::now();
    assert_eq!(gate.acquire(1, 1, LONG).unwrap_err(), Denied::QueueFull);
    assert!(started.elapsed() < Duration::from_millis(300));
    assert!(queued.join().unwrap());
}

#[test]
fn a_job_that_takes_every_place_waits_for_the_requests_and_keeps_new_ones_out() {
    let gate = Gate::new(2);
    let request = gate.acquire(1, 8, LONG).unwrap();
    let (sender, receiver) = mpsc::channel();
    let job = {
        let gate = Arc::clone(&gate);
        thread::spawn(move || {
            let permit = gate.acquire(2, 8, LONG).unwrap();
            sender.send(permit.places()).unwrap();
            thread::sleep(Duration::from_millis(150));
        })
    };
    while gate.waiting() < 1 {
        thread::sleep(Duration::from_millis(5));
    }
    // A request that comes after the job holds its turn behind the job, though a place is free.
    assert_eq!(gate.acquire(1, 8, SHORT).unwrap_err(), Denied::Waited);
    drop(request);
    assert_eq!(receiver.recv_timeout(LONG).unwrap(), 2);
    job.join().unwrap();
    assert_eq!(gate.free(), 2);
}

#[test]
fn more_places_than_the_gate_has_are_taken_as_all_of_them() {
    let gate = Gate::new(2);
    assert_eq!(gate.acquire(9, 8, LONG).unwrap().places(), 2);
    assert_eq!(Gate::new(0).total(), 1);
}

/// Who writes goes before a reader who came a moment earlier, and nobody is overtaken for ever.
#[test]
fn a_writer_goes_before_a_reader_and_a_reader_before_a_page_made_ahead() {
    let gate = Gate::new(1);
    let held = gate.acquire(1, 8, LONG).unwrap();
    let (sender, receiver) = mpsc::channel();
    let mut callers = Vec::new();
    for (waiting, (rank, name)) in [(Rank::Ahead, "ahead"), (Rank::Reader, "reader"), (Rank::First, "writer"), (Rank::First, "second writer")].into_iter().enumerate() {
        let (gate_of, sender) = (Arc::clone(&gate), sender.clone());
        callers.push(thread::spawn(move || {
            let permit = gate_of.acquire_as(rank, 1, 8, Duration::from_secs(20)).unwrap();
            sender.send(name).unwrap();
            drop(permit);
        }));
        while gate.waiting() <= waiting {
            thread::sleep(Duration::from_millis(2));
        }
    }
    drop(held);
    for caller in callers {
        caller.join().unwrap();
    }
    assert_eq!(receiver.try_iter().collect::<Vec<_>>(), ["writer", "second writer", "reader", "ahead"]);
}

#[test]
fn a_place_that_is_added_lets_the_next_one_through_and_goes_again() {
    let gate = Gate::new(1);
    let first = gate.acquire(1, 8, LONG).unwrap();
    gate.add_place();
    let second = gate.acquire(1, 8, SHORT).unwrap();
    assert_eq!((gate.base(), gate.total(), gate.free()), (1, 2, 0));
    gate.take_place();
    drop(first);
    assert!(gate.acquire(1, 8, SHORT).is_err(), "one place is left and it is held");
    drop(second);
    assert_eq!((gate.total(), gate.free()), (1, 1));
    gate.take_place();
    assert_eq!(gate.total(), 1, "the places from the start stay");
    // "All of them" is what the gate has when the turn comes.
    let held = gate.acquire(1, 8, LONG).unwrap();
    let all = {
        let gate = Arc::clone(&gate);
        thread::spawn(move || gate.acquire(usize::MAX, 8, LONG).map(|permit| permit.places()))
    };
    while gate.waiting() < 1 {
        thread::sleep(Duration::from_millis(2));
    }
    gate.add_place();
    thread::sleep(SHORT);
    assert_eq!(gate.waiting(), 1);
    drop(held);
    assert_eq!(all.join().unwrap().unwrap(), 2);
}
