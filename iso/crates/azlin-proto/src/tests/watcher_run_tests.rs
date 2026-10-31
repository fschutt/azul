//! The order of a watcher host's cron run: the pages and the dead-man ping never wait for crt.sh.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::task::{Context, Poll, Waker};

use super::*;

/// A timer that ends once `fired` is set.
async fn timer(fired: &Cell<bool>) {
    std::future::poll_fn(|_| {
        if fired.get() {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await
}

/// ARCH27 K7-9 / TESTREVIEW27 (watcher lib.rs:290): a CT check that never answers (crt.sh hangs)
/// leaves the rules and the ping done at the first poll, and the run ends when the deadline does,
/// without the CT check's result.
#[test]
fn a_hanging_ct_check_does_not_delay_the_rules_or_the_ping() {
    let log: RefCell<Vec<String>> = RefCell::new(Vec::new());
    let fired = Cell::new(false);
    let ct_started = Cell::new(false);
    let rules = async {
        log.borrow_mut().push("rules".into());
        true
    };
    let ping = |ok: bool| {
        log.borrow_mut().push(format!("ping ok={ok}"));
        async {}
    };
    let ct = async {
        ct_started.set(true);
        // crt.sh never answers
        std::future::pending::<Result<usize, String>>().await
    };
    let mut run = std::pin::pin!(scheduled_run(rules, ping, ct, timer(&fired)));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(
        run.as_mut().poll(&mut cx).is_pending(),
        "the CT check hangs"
    );
    assert_eq!(
        *log.borrow(),
        vec!["rules".to_string(), "ping ok=true".to_string()],
        "the pages and the ping went out before the CT check"
    );
    assert!(
        ct_started.get(),
        "the CT check did start (the hang is real)"
    );
    assert!(run.as_mut().poll(&mut cx).is_pending(), "still hanging");
    fired.set(true);
    assert_eq!(
        run.as_mut().poll(&mut cx),
        Poll::Ready(None),
        "the deadline ends the run without the CT check's result"
    );
}

/// The same run with a CT check that answers: its result comes back, after the ping.
#[test]
fn a_ct_check_that_answers_runs_after_the_ping_and_returns_its_result() {
    let log: RefCell<Vec<&str>> = RefCell::new(Vec::new());
    let fired = Cell::new(false);
    let rules = async {
        log.borrow_mut().push("rules");
        false
    };
    let ping = |ok: bool| {
        log.borrow_mut()
            .push(if ok { "ping" } else { "ping /fail" });
        async {}
    };
    let ct = async {
        log.borrow_mut().push("ct");
        Ok::<usize, String>(3)
    };
    let mut run = std::pin::pin!(scheduled_run(rules, ping, ct, timer(&fired)));
    let mut cx = Context::from_waker(Waker::noop());
    assert_eq!(run.as_mut().poll(&mut cx), Poll::Ready(Some(Ok(3))));
    assert_eq!(*log.borrow(), vec!["rules", "ping /fail", "ct"]);
}
