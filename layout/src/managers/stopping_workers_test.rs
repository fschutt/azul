use alloc::sync::Arc;
use core::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use azul_core::{
    refany::RefAny,
    task::{OptionThreadSendMsg, ThreadReceiver, ThreadSendMsg},
};

use super::*;
use crate::thread::{Thread, ThreadCallback, ThreadCallbackType, ThreadSender};

/// A window's workers, told to stop together as the last window goes away: the list the process waits on at its end.
/// `data` is the worker's own state, the `RefAny` its callback receives.
fn stopping(callback: ThreadCallbackType, data: RefAny) -> StoppingWorkers {
    let workers = StoppingWorkers::new();
    let mut threads = BTreeMap::new();
    threads.insert(
        ThreadId::unique(),
        Thread::create(data, RefAny::new(()), ThreadCallback::new(callback)),
    );
    workers.stop_all(&mut threads);
    assert!(threads.is_empty(), "the window's list is handed over");
    workers
}

/// Waits for `TerminateThread`, as every worker does; gives up after 30 seconds so that a lost message ends the test binary.
fn wait_for_terminate(receiver: &mut ThreadReceiver) {
    for _ in 0..30_000 {
        if let OptionThreadSendMsg::Some(ThreadSendMsg::TerminateThread) = receiver.recv() {
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

extern "C" fn worker_that_stops_at_once(
    _data: RefAny,
    _sender: ThreadSender,
    mut receiver: ThreadReceiver,
) {
    wait_for_terminate(&mut receiver);
}

/// A worker that takes a session down after it was told to stop, the way a video decoder destroys its Vulkan session.
/// Its data is an `Arc<AtomicBool>` it sets once the session is down.
extern "C" fn worker_that_takes_its_session_down(
    mut data: RefAny,
    _sender: ThreadSender,
    mut receiver: ThreadReceiver,
) {
    wait_for_terminate(&mut receiver);
    std::thread::sleep(Duration::from_millis(300));
    if let Some(session_down) = data.downcast_ref::<Arc<AtomicBool>>() {
        session_down.store(true, Ordering::SeqCst);
    }
}

/// A worker that never answers `TerminateThread` (a device read that never returns); the test lets it go at its end.
/// Its data is an `Arc<AtomicBool>` the test sets to release it.
extern "C" fn worker_that_never_ends(
    mut data: RefAny,
    _sender: ThreadSender,
    _receiver: ThreadReceiver,
) {
    for _ in 0..30_000 {
        if let Some(release) = data.downcast_ref::<Arc<AtomicBool>>() {
            if release.load(Ordering::SeqCst) {
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn the_end_of_an_app_with_no_stopping_worker_does_not_wait() {
    let workers = StoppingWorkers::new();
    let started = Instant::now();
    assert!(workers.join_all_within(Duration::from_secs(30)).is_empty());
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "no worker, no wait"
    );
}

#[test]
fn the_end_returns_as_soon_as_the_workers_are_gone_not_after_the_grace() {
    let workers = stopping(worker_that_stops_at_once, RefAny::new(()));
    let started = Instant::now();
    let unfinished = workers.join_all_within(Duration::from_secs(30));
    assert!(unfinished.is_empty(), "{unfinished:?}");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the grace is a limit, not a wait: returned after {:?}",
        started.elapsed()
    );
}

#[test]
fn the_end_waits_for_a_worker_that_is_still_taking_its_session_down() {
    let session_down = Arc::new(AtomicBool::new(false));
    let workers = stopping(
        worker_that_takes_its_session_down,
        RefAny::new(session_down.clone()),
    );
    let unfinished = workers.join_all_within(Duration::from_secs(30));
    assert!(unfinished.is_empty(), "{unfinished:?}");
    assert!(
        session_down.load(Ordering::SeqCst),
        "the process ended while the worker was still inside its session: the exit would have run the destructors under it"
    );
}

#[test]
fn a_worker_that_never_ends_costs_the_end_the_grace_once_and_is_named() {
    let release = Arc::new(AtomicBool::new(false));
    let workers = stopping(worker_that_never_ends, RefAny::new(release.clone()));
    let grace = Duration::from_millis(300);
    let started = Instant::now();
    let unfinished = workers.join_all_within(grace);
    let waited = started.elapsed();
    release.store(true, Ordering::SeqCst);

    assert!(
        waited >= grace,
        "returned after {waited:?}, before the grace"
    );
    assert!(
        waited < Duration::from_secs(10),
        "the wait is bounded by the grace: {waited:?}"
    );
    assert_eq!(unfinished.len(), 1, "{unfinished:?}");
    assert!(unfinished[0].contains("ThreadId"), "{unfinished:?}");
    assert!(
        unfinished[0].contains("azul-worker-"),
        "the OS thread carries its callback's name: {unfinished:?}"
    );
    // The list is emptied: a second end has no worker left to wait for.
    assert!(workers.join_all_within(grace).is_empty());
}
