use std::{sync::atomic::{AtomicUsize, Ordering}, thread};

use super::*;

const WAIT: Duration = Duration::from_secs(10);

#[test]
fn a_hundred_who_want_one_page_make_one_render() {
    let flights: Flights<u32, u32> = Flights::default();
    let (made, got) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let barrier = std::sync::Barrier::new(32);
    thread::scope(|scope| {
        for _ in 0..32 {
            scope.spawn(|| {
                barrier.wait();
                match flights.join(&7, WAIT) {
                    Join::Lead(lead) => {
                        made.fetch_add(1, Ordering::SeqCst);
                        assert!(flights.is_on(&7) && flights.begin(&7).is_none());
                        // Long enough for all the others to come.
                        thread::sleep(Duration::from_millis(300));
                        lead.end(5);
                    }
                    Join::Followed(end) => {
                        assert_eq!(end, Some(5));
                        got.fetch_add(1, Ordering::SeqCst);
                    }
                }
            });
        }
    });
    assert_eq!((made.load(Ordering::SeqCst), got.load(Ordering::SeqCst), flights.count()), (1, 31, 0));
}

#[test]
fn a_render_that_dies_leaves_nobody_waiting() {
    let flights: Flights<u32, u32> = Flights::default();
    thread::scope(|scope| {
        let lead = flights.begin(&1).unwrap();
        let waits = scope.spawn(|| matches!(flights.join(&1, WAIT), Join::Followed(None)));
        thread::sleep(Duration::from_millis(50));
        drop(lead);
        assert!(waits.join().unwrap());
    });
    assert!(flights.begin(&1).is_some(), "the next one may try");
}

#[test]
fn who_waits_waits_only_so_long() {
    let flights: Flights<u32, u32> = Flights::default();
    let _lead = flights.begin(&1).unwrap();
    assert!(matches!(flights.join(&1, Duration::from_millis(20)), Join::Followed(None)));
    assert!(matches!(flights.join(&2, Duration::ZERO), Join::Lead(_)), "another page is made at the same time");
}
