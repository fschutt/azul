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

/// Pieces of `size` bytes, `left` of them, counting what was read.
struct Endless {
    size: usize,
    left: usize,
    read: usize,
}

impl BodyPieces for Endless {
    async fn next_piece(&mut self) -> Option<Result<Vec<u8>, String>> {
        if self.left == 0 {
            return None;
        }
        self.left -= 1;
        self.read += 1;
        Some(Ok(vec![b'x'; self.size]))
    }
}

/// K7-9: a watcher host read whole answers (`bytes()`), however long: a webhook or crt.sh that
/// streamed without end held the run and its memory. The body is refused once it passes the cap,
/// and nothing after that piece is read; an answer within it comes whole.
#[test]
fn k7_9_an_answer_past_the_cap_is_refused_and_not_read_further() {
    let mut cx = Context::from_waker(Waker::noop());
    let mut long = Endless {
        size: 1024,
        left: usize::MAX,
        read: 0,
    };
    {
        // the pinned future holds `long` until the end of its block
        let mut fut = std::pin::pin!(read_capped(&mut long, 10 * 1024));
        let Poll::Ready(r) = fut.as_mut().poll(&mut cx) else {
            panic!("pending");
        };
        assert!(r.unwrap_err().contains("longer than"));
    }
    assert_eq!(long.read, 11, "read on past the cap");
    let mut short = Endless {
        size: 1000,
        left: 3,
        read: 0,
    };
    let mut fut = std::pin::pin!(read_capped(&mut short, 10 * 1024));
    let Poll::Ready(r) = fut.as_mut().poll(&mut cx) else {
        panic!("pending");
    };
    assert_eq!(r.unwrap().len(), 3000);
    assert!(declared_over(Some(" 9000000 "), MAX_REPLY_BYTES.to_usize()));
    assert!(!declared_over(Some("100"), MAX_REPLY_BYTES.to_usize()));
    assert!(!declared_over(None, MAX_REPLY_BYTES.to_usize()));
}
