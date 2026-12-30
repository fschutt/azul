//! A future that nobody waits for any more ends, and one that is done says so.

use std::{
    sync::{atomic::AtomicBool, Arc},
    thread,
    time::{Duration, Instant},
};

use super::*;

#[test]
fn an_answer_comes_back() {
    let slow = async {
        tokio::time::sleep(STOP_LOOK * 3).await;
        7
    };
    assert_eq!(block_on_until(slow, &AtomicBool::new(false)).expect("the runtime"), Some(7));
}

/// The future is dropped, so what it holds is free: the folder of a client, for example.
#[test]
fn a_question_that_nobody_waits_for_ends() {
    let stop = Arc::new(AtomicBool::new(false));
    let presses_back = {
        let stop = Arc::clone(&stop);
        thread::spawn(move || {
            thread::sleep(STOP_LOOK);
            stop.store(true, Ordering::SeqCst);
        })
    };
    let held = Arc::new(());
    let holds = Arc::clone(&held);
    let never = async move {
        let _holds = holds;
        std::future::pending::<()>().await;
    };
    let began = Instant::now();
    assert_eq!(block_on_until(never, &stop).expect("the runtime"), None);
    assert!(began.elapsed() < Duration::from_secs(10));
    assert_eq!(Arc::strong_count(&held), 1, "the future still holds something");
    presses_back.join().expect("the other thread");
}
