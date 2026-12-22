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

/// `f`, run on this thread with its panic caught: `Err` instead of an unwinding thread (RF28 step
/// 1b). It is [`guard`] for code that is no future - init's probe of s3d's admin port runs rustls
/// on a thread of PID 1, and init's global panic hook (`init::panic`) re-executes PID 1 for any
/// panic that is not a guarded request's; while `f` runs the thread counts as one
/// ([`in_request`]), so the hook leaves its panic to this `catch_unwind`. It must wrap only the
/// closure that needs it: it is an unwinding window inside PID 1.
pub fn guard_sync<T>(f: impl FnOnce() -> T) -> Result<T, Panicked> {
    GUARDED.with(|g| g.set(g.get().saturating_add(1)));
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    GUARDED.with(|g| g.set(g.get().saturating_sub(1)));
    ran.map_err(|payload| {
        Panicked(
            LAST.with(|l| l.borrow_mut().take())
                .unwrap_or_else(|| payload_text(payload.as_ref())),
        )
    })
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

/// The question every panic hook of the binary asks first (ARCH27 C15): a guarded request's panic
/// (this thread is polling a [`guard`]ed future) is recorded for its guard and left to unwind
/// there, `true`; any other is the process's own (`false`: abort, or init's re-exec). Since both
/// hooks ([`install`]'s and init's, which replaces it in PID 1) ask it, the order they are put in
/// changes nothing.
pub fn catch_for_guard(info: &std::panic::PanicHookInfo<'_>) -> bool {
    if !in_request() {
        return false;
    }
    LAST.with(|l| *l.borrow_mut() = Some(info.to_string()));
    true
}

/// Puts the process's first panic hook in place: the default report, then an abort unless the
/// panic is a guarded request's ([`catch_for_guard`]). `main` calls it before any role starts.
pub fn install() {
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        report(info);
        if !catch_for_guard(info) {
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

    /// The variable that makes [`c15_hook_child`] act: the test runs in a process of its own,
    /// since the hook it installs aborts any other panic of the process.
    const CHILD: &str = "AZLIN_PANICS_TEST_CHILD";

    /// The child half of [`c15_with_the_hook_a_guarded_request_answers_and_any_other_panic_aborts`]:
    /// nothing unless [`CHILD`] says what to do.
    #[test]
    fn c15_hook_child() {
        let Ok(what) = std::env::var(CHILD) else {
            return;
        };
        install();
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        match what.as_str() {
            "guarded" => {
                let got = rt.block_on(guard(async {
                    if in_request() {
                        panic!("boom in a guarded request");
                    }
                    1
                }));
                match got {
                    Err(Panicked(why)) => println!("survived: {why}"),
                    Ok(v) => println!("not caught: {v}"),
                }
                println!("after the guarded panic");
            }
            "guarded_sync" => {
                // init's probe: a plain thread's closure, not a future
                let got = guard_sync(|| {
                    if in_request() {
                        panic!("boom in a guarded closure");
                    }
                    1
                });
                match got {
                    Err(Panicked(why)) => println!("survived: {why}"),
                    Ok(v) => println!("not caught: {v}"),
                }
                println!("after the guarded panic");
            }
            "loose" => {
                // a background loop's panic: never caught, the process ends
                let ends = what.len() == 5;
                rt.block_on(async {
                    if ends {
                        panic!("boom in a loop");
                    }
                });
                println!("after the loose panic");
            }
            _ => {}
        }
    }

    /// ARCH27 C15 (M05): "a panic answers 500, anything else aborts" held only by the order the
    /// hooks went in, and no test ever installed them. With [`install`]'s hook in place (in a
    /// process of its own), a guarded request's panic comes back as `Err` and the process goes on;
    /// any other aborts it.
    #[test]
    fn c15_with_the_hook_a_guarded_request_answers_and_any_other_panic_aborts() {
        let exe = std::env::current_exe().unwrap();
        let run = |what: &str| {
            std::process::Command::new(&exe)
                .args([
                    "--exact",
                    "util::panics::tests::c15_hook_child",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env(CHILD, what)
                .output()
                .unwrap()
        };
        let guarded = run("guarded");
        let out = String::from_utf8_lossy(&guarded.stdout);
        assert!(guarded.status.success(), "{:?}: {out}", guarded.status);
        assert!(
            out.contains("survived: ") && out.contains("boom in a guarded request"),
            "{out}"
        );
        assert!(out.contains("after the guarded panic"), "{out}");
        // RF28 step 1b: a closure on a plain thread (init's probe) is guarded the same way
        let sync = run("guarded_sync");
        let out = String::from_utf8_lossy(&sync.stdout);
        assert!(sync.status.success(), "{:?}: {out}", sync.status);
        assert!(
            out.contains("survived: ") && out.contains("boom in a guarded closure"),
            "{out}"
        );
        assert!(out.contains("after the guarded panic"), "{out}");
        let loose = run("loose");
        let out = String::from_utf8_lossy(&loose.stdout);
        assert!(!loose.status.success(), "the process went on: {out}");
        assert!(!out.contains("after the loose panic"), "{out}");
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            assert_eq!(
                loose.status.signal(),
                Some(6),
                "SIGABRT: {:?}",
                loose.status
            );
        }
    }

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

    /// RF28 step 1b: `guard_sync` catches a panic of a plain closure and says what it was; the
    /// thread is a request only while the closure runs; it nests with the async guard.
    #[test]
    fn x_ar4_1_a_closure_that_panics_is_caught_and_the_thread_goes_on() {
        let ok = guard_sync(|| (in_request(), 7));
        assert_eq!(ok, Ok((true, 7)));
        assert!(!in_request(), "the thread left the guard");
        let bad = guard_sync(|| {
            if in_request() {
                panic!("boom in a closure");
            }
            1
        });
        match bad {
            Err(Panicked(why)) => assert!(why.contains("boom in a closure"), "{why}"),
            Ok(v) => panic!("not caught: {v}"),
        }
        assert!(!in_request(), "the guard is left after a panic too");
        let nested = guard_sync(|| (guard_sync(|| panic!("inner")).is_err(), in_request()));
        assert_eq!(nested, Ok((true, true)), "the outer guard stays");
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
