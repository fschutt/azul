//! A cancellable request leaves the queue, drops its poll and resumes with its cancel result;
//! nothing else can be cancelled. (Under this crate's tests the queue is the test thread's own.)

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use azul_core::callbacks::Update;

use super::*;
use crate::callbacks::CallbackInfo;

extern "C" fn noop(_: RefAny, _: CallbackInfo, _: RefAny) -> Update {
    Update::DoNothing
}

/// Sets its flag when dropped: the poll's owner closing what it opened.
struct Owner(Arc<AtomicBool>);

impl Drop for Owner {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

fn open_poll(dropped: &Arc<AtomicBool>) -> PollFn {
    let owner = Owner(Arc::clone(dropped));
    Box::new(move || {
        let _ = &owner;
        None
    })
}

#[test]
fn a_cancelled_request_drops_its_poll_and_resumes_with_the_cancel_result() {
    let dropped = Arc::new(AtomicBool::new(false));
    let id = defer_cancellable(
        RefAny::new(()),
        ResumeCallback::create(noop),
        open_poll(&dropped),
        Box::new(|| RefAny::new(41u32)),
    );
    assert!(take_completed().is_empty(), "still open");
    assert_eq!(pending_count(), 1);

    assert!(cancel(id));
    assert!(dropped.load(Ordering::SeqCst), "the poll's owner was dropped");
    assert_eq!(pending_count(), 0);
    let mut completed = take_completed();
    assert_eq!(completed.len(), 1);
    let done = completed.remove(0);
    assert_eq!(done.request_id, id, "it resumes under its own id");
    let mut result = done.result;
    assert_eq!(result.downcast_ref::<u32>().map(|v| *v), Some(41));

    assert!(!cancel(id), "an ended request cannot be cancelled again");
}

#[test]
fn a_plain_deferred_request_and_an_unknown_id_are_not_cancelled() {
    let dropped = Arc::new(AtomicBool::new(false));
    let id = defer(RefAny::new(()), ResumeCallback::create(noop), open_poll(&dropped));
    assert!(!cancel(id));
    assert_eq!(pending_count(), 1, "it stays pending");
    assert!(!dropped.load(Ordering::SeqCst));
    assert!(!cancel(RequestId::invalid()));

    // leave the thread's queue empty for the next test on this thread
    let taken = queue::with_queue(|q| core::mem::take(&mut q.pending));
    drop(taken);
    assert!(dropped.load(Ordering::SeqCst));
}

#[test]
fn a_request_that_answered_is_no_longer_cancellable() {
    let id = defer_cancellable(
        RefAny::new(()),
        ResumeCallback::create(noop),
        Box::new(|| Some(RefAny::new(1u8))),
        Box::new(|| RefAny::new(2u8)),
    );
    let mut completed = take_completed();
    assert_eq!(completed.len(), 1);
    assert!(!cancel(id));
    let mut result = completed.remove(0).result;
    assert_eq!(result.downcast_ref::<u8>().map(|v| *v), Some(1), "the answer, not the cancel result");
}
