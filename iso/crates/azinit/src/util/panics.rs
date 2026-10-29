//! Panics in the image binary (ENTERPRISE27 M05). The binary unwinds, but only an s3d request may
//! end that way: a request's future runs inside [`guard`], which catches its panic, answers 500
//! (or drops the connection) and leaves the other requests running. A panic anywhere else - init,
//! logship, an s3d background loop, a blocking thread - still aborts the process, as before: the
//! hook [`install`] puts first aborts unless the panicking thread is polling a guarded future,
//! because a loop that silently ended would leave a node that looks alive. init installs its own
//! hook on top (`init::panic`), which re-executes PID 1 and aborts after it.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

thread_local! {
    /// How many guarded futures this thread is polling right now (they nest: a connection, then
    /// its request).
    static GUARDED: Cell<u32> = const { Cell::new(0) };
    /// The last caught panic's message and place, from the hook, for the guard to log.
    static LAST: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Whether this thread is polling a guarded future (a panic here unwinds to [`guard`]).
pub fn in_request() -> bool {
    GUARDED.with(|g| g.get() > 0)
}

/// A request's future panicked; its message and place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Panicked(pub String);

/// `fut`, its panic caught: `Err` instead of an unwinding thread.
pub fn guard<F: Future>(fut: F) -> Guarded<F> {
    Guarded {
        fut: Some(Box::pin(fut)),
    }
}

/// The future [`guard`] makes.
pub struct Guarded<F> {
    /// None once it panicked: a future that unwound is never polled again.
    fut: Option<Pin<Box<F>>>,
}

impl<F: Future> Future for Guarded<F> {
    type Output = Result<F::Output, Panicked>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        // the inner future is boxed, so `Guarded` is Unpin and needs no projection
        let this = self.get_mut();
        let Some(fut) = this.fut.as_mut() else {
            return Poll::Ready(Err(Panicked("polled after its panic".into())));
        };
        GUARDED.with(|g| g.set(g.get().saturating_add(1)));
        // the future is dropped right after a panic and never polled again, so what it held in
        // the middle of its work is not seen in a broken state
        let polled =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fut.as_mut().poll(cx)));
        GUARDED.with(|g| g.set(g.get().saturating_sub(1)));
        match polled {
            Ok(Poll::Ready(v)) => {
                this.fut = None;
                Poll::Ready(Ok(v))
            }
            Ok(Poll::Pending) => Poll::Pending,
            Err(payload) => {
                this.fut = None;
                let why = LAST
                    .with(|l| l.borrow_mut().take())
                    .unwrap_or_else(|| payload_text(payload.as_ref()));
                log::error!(target: "azlin::panic", "a request panicked and was answered with an error, the node goes on: {why}");
                Poll::Ready(Err(Panicked(why)))
            }
        }
    }
}

/// A panic's message from its payload (`panic!` gives a `&str` or a `String`).
fn payload_text(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "a panic without a message".to_string()
    }
}

/// Puts the process's first panic hook in place: the default report, then an abort unless the
/// panic is a guarded request's. `main` calls it before any role starts.
pub fn install() {
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        report(info);
        if in_request() {
            LAST.with(|l| *l.borrow_mut() = Some(info.to_string()));
        } else {
            std::process::abort();
        }
    }));
}

/// A hyper service whose call is [`guard`]ed: a panic answers what `on_panic` makes (a 500).
pub struct CatchPanic<S, R> {
    pub inner: S,
    pub on_panic: fn() -> R,
}

impl<S: Clone, R> Clone for CatchPanic<S, R> {
    fn clone(&self) -> Self {
        CatchPanic {
            inner: self.inner.clone(),
            on_panic: self.on_panic,
        }
    }
}

impl<S, Req, R> hyper::service::Service<Req> for CatchPanic<S, R>
where
    S: hyper::service::Service<Req, Response = R>,
    S::Future: Send + 'static,
    S::Error: Send + 'static,
    R: Send + 'static,
{
    type Response = R;
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = Result<R, S::Error>> + Send>>;

    fn call(&self, req: Req) -> Self::Future {
        let fut = self.inner.call(req);
        let on_panic = self.on_panic;
        Box::pin(async move {
            match guard(fut).await {
                Ok(answer) => answer,
                Err(_) => Ok(on_panic()),
            }
        })
    }
}

/// hyper's executor for the tasks a connection spawns (HTTP/2 streams), each [`guard`]ed.
#[derive(Clone, Copy, Debug, Default)]
pub struct GuardedExecutor;

impl<F> hyper::rt::Executor<F> for GuardedExecutor
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    fn execute(&self, fut: F) {
        tokio::spawn(guard(fut));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A request that panics comes back as `Err`, the thread goes on and is no longer in a
    /// request; a nested guard catches its own and leaves the outer one running.
    #[tokio::test]
    async fn a_panicking_request_is_caught_and_the_thread_goes_on() {
        let boom = guard(async {
            if in_request() {
                panic!("boom in a request");
            }
            1
        })
        .await;
        match boom {
            Err(Panicked(why)) => assert!(why.contains("boom in a request"), "{why}"),
            Ok(v) => panic!("not caught: {v}"),
        }
        assert!(!in_request(), "the guard is left");
        let outer = guard(async {
            let inner = guard(async { panic!("inner") }).await;
            (inner.is_err(), in_request())
        })
        .await;
        assert_eq!(outer, Ok((true, true)));
        assert_eq!(guard(async { 7 }).await, Ok(7));
    }

    /// A service that panics answers what `on_panic` makes instead of taking the connection
    /// (and, under `panic = "abort"`, the process) with it.
    #[tokio::test]
    async fn a_service_that_panics_answers_500() {
        use hyper::service::Service;
        #[derive(Clone)]
        struct Boom;
        impl Service<u32> for Boom {
            type Response = u16;
            type Error = std::convert::Infallible;
            type Future = Pin<Box<dyn Future<Output = Result<u16, Self::Error>> + Send>>;
            fn call(&self, req: u32) -> Self::Future {
                Box::pin(async move {
                    if req == 0 {
                        panic!("a bad request");
                    }
                    Ok(200)
                })
            }
        }
        let svc = CatchPanic {
            inner: Boom,
            on_panic: || 500u16,
        };
        assert_eq!(svc.call(1).await, Ok(200));
        assert_eq!(svc.call(0).await, Ok(500));
        assert_eq!(svc.call(2).await, Ok(200), "the service goes on");
    }
}
