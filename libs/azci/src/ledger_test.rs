use std::{
    fs,
    path::Path,
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc,
    },
    thread,
};

use super::*;
use crate::{
    clock::now_ms,
    scratch::{Held, Scratch},
};

const T0: u64 = 1_700_000_000_000;

fn store(name: &str) -> Held<Store> {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/azci-tests").join(format!("ledger-{name}-{}-{}", std::process::id(), now_ms())));
    Held::new(Store { root: root.to_path_buf() }, root)
}

#[test]
fn the_looks_of_an_hour_are_a_window_that_slides_and_the_files_of_old_hours_go() {
    let store = store("ledger");
    let ledger = Ledger::global(&store);
    for k in 0..3 {
        assert_eq!(ledger.take(T0 + k * 1000, 3), Ok(k as u32 + 1));
    }
    assert_eq!(ledger.take(T0 + 3000, 3), Err(Full { until_ms: T0 + HOUR_MS, used: 3, failure: None }));
    assert_eq!(ledger.count(T0 + 3000), Ok(3), "a refused look stays out of the count");
    // a lower limit than the looks there are waits until enough of them are old; the oldest alone is too few
    assert_eq!(ledger.room(T0 + 3000, 2).unwrap_err(), Full { until_ms: T0 + 1000 + HOUR_MS, used: 3, failure: None });
    assert_eq!(ledger.room(T0 + HOUR_MS - 1, 3).unwrap_err().until_ms, T0 + HOUR_MS);
    assert_eq!(ledger.room(T0 + HOUR_MS, 3), Ok(()), "the first look is an hour old");
    assert_eq!(ledger.take(T0 + HOUR_MS, 3), Ok(3));
    // the files of hours that are over are gone after the next take
    assert_eq!(ledger.take(T0 + 3 * HOUR_MS, 3), Ok(1));
    let names: Vec<String> = fs::read_dir(store.root.join("watch").join("looks")).unwrap().flatten().filter_map(|e| e.file_name().into_string().ok()).collect();
    assert!(names.iter().all(|n| n == "lock" || n.parse::<u64>().unwrap() + 1 >= (T0 + 3 * HOUR_MS) / HOUR_MS), "{names:?}");
}

#[test]
fn five_watches_at_the_same_time_take_exactly_the_places_there_are() {
    let store = Arc::new(store("race"));
    let taken = Arc::new(AtomicU32::new(0));
    let handles: Vec<_> = (0..5)
        .map(|_| {
            let (store, taken) = (store.clone(), taken.clone());
            thread::spawn(move || {
                let ledger = Ledger::global(&store);
                for k in 0..10 {
                    if ledger.take(T0 + k, 7).is_ok() {
                        taken.fetch_add(1, Ordering::SeqCst);
                    }
                }
            })
        })
        .collect();
    for handle in handles {
        handle.join().unwrap();
    }
    assert_eq!(taken.load(Ordering::SeqCst), 7, "fifty tries, seven places");
    assert_eq!(Ledger::global(&store).count(T0 + 10), Ok(7));
}

#[test]
fn a_list_of_looks_that_is_in_use_is_waited_for_and_the_look_is_refused() {
    let store = store("busy");
    let ledger = Ledger::global(&store);
    let lock = store.root.join("watch").join("looks").join("lock");
    fs::create_dir_all(lock.parent().unwrap()).unwrap();
    let held = crate::fsio::lock_file(&lock).unwrap().unwrap();
    let full = ledger.take(T0, 5).unwrap_err();
    assert_eq!(full.until_ms, T0 + BUSY_MS);
    assert!(full.failure.as_deref().is_some_and(|f| f.contains("in use")), "{full:?}");
    assert_eq!(ledger.count(T0), Ok(0), "the count stays 0 while the list is in use");
    drop(held);
    assert_eq!(ledger.take(T0, 5), Ok(1));
    assert!(crate::fsio::lock_file_for(&lock, Duration::from_secs(5)).unwrap().is_some(), "the lock is released when the look is taken");
}

#[test]
fn a_lock_file_that_a_process_left_behind_is_free_at_once() {
    let store = store("left");
    let looks = store.root.join("watch").join("looks");
    fs::create_dir_all(&looks).unwrap();
    fs::write(looks.join("lock"), "").unwrap();
    assert_eq!(Ledger::global(&store).take(T0, 5), Ok(1));
}


#[test]
fn calls_taken_together_are_counted_and_calls_given_back_leave_the_count() {
    let store = store("calls");
    let ledger = Ledger::at(&store.root.join("calls"));
    assert_eq!(ledger.take_calls(T0, 10, 3), Ok(3));
    assert_eq!(ledger.take_calls(T0 + 1000, 10, 2), Ok(5));
    ledger.give_back(T0, 2).unwrap();
    assert_eq!(ledger.count(T0 + 1000), Ok(3));
    ledger.give_back(T0, 5).unwrap();
    assert_eq!(ledger.count(T0 + 1000), Ok(2), "only the calls of that millisecond go back");
}

#[test]
fn two_threads_that_take_calls_at_once_lose_none_of_them() {
    let store = Arc::new(store("calls-threads"));
    let handles: Vec<_> = (0..2)
        .map(|_| {
            let store = store.clone();
            thread::spawn(move || {
                let ledger = Ledger::at(&store.root.join("calls"));
                for _ in 0..200 {
                    ledger.take_calls(T0, 100_000, 1).unwrap();
                }
            })
        })
        .collect();
    for handle in handles {
        handle.join().unwrap();
    }
    assert_eq!(Ledger::at(&store.root.join("calls")).count(T0 + 1), Ok(400));
}

#[test]
fn a_ledger_that_cannot_be_read_gives_no_look_away() {
    let store = store("unread");
    let ledger = Ledger::at(&store.root.join("calls"));
    ledger.take(T0, 5).unwrap();
    // a folder in the place of the file: there, and not to be read
    let file = ledger.file(T0 / HOUR_MS);
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    assert!(ledger.count(T0 + 1).is_err());
    assert!(ledger.room(T0 + 1, 5).unwrap_err().failure.is_some());
    assert!(ledger.take(T0 + 1, 5).unwrap_err().failure.is_some());
    assert!(ledger.give_back(T0, 1).is_err());
}
