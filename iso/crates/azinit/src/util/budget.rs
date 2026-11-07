//! Bodies read under a budget (ARCH28 RF30 4a, class K27). A request body is the one thing a node
//! reads from a stranger for as long as the stranger likes: [`Metered`] wraps a body and judges it
//! with an [`azlin_proto::budget::Meter`] - never silent for the budget's idle limit, no slower than
//! its floor once the grace has passed, done within its total, no bigger than its maximum - and
//! ends it with the first thing that fails. The S3 front wraps every request body in it (a PUT's
//! stream and the XML bodies s3s reads whole alike), the cluster port reads its RPC bodies through
//! [`collect_metered`], and a body read for its size alone - the admin port's, a peer's or a
//! provider's answer through `read_capped` - is the same reader under [`capped`]: a body that
//! declares more than its cap is refused before a byte is read, one that does not say is cut at
//! the frame that passes it (REVIEW28 X-AR4-20).
//!
//! The meter has no clock inside; the wrapper counts on tokio's clock, so a test that pauses time
//! drives it without a sleep. The clock it counts on ([`Clock`]) runs only while the node waits for
//! the sender: not before the node first asks for the body, and not while the node has the body's
//! last frame in hand. A GET's stream stops its own while it waits for the disks. The time one
//! side spends is never charged to the other.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};
use std::time::Duration;

use azlin_proto::budget::{Budget, Meter, Over};
use azlin_proto::units::{ByteSize, Millis, Secs};
use bytes::Bytes;
use http_body::{Body, Frame, SizeHint};
use http_body_util::BodyExt;

/// How often a body that sends nothing is looked at ([`Meter::waited`]): a silent body is judged
/// within this much of its budget's limit.
pub const TICK: Duration = Duration::from_secs(1);

/// A stopwatch that does not run while it is stopped (X-DELTA-NODE-DATA-22): a meter counts on
/// it, and the side of a transfer that is the node's own stops it for as long as it works. A GET's
/// client is not slow for the time the node took to read the next piece from its disks, and a
/// PUT's client is not slow for the time the node took to write the last one; before, the pace
/// counted both, and a node that was slow cut the honest clients it was slow for.
#[derive(Debug)]
pub struct Clock {
    started: tokio::time::Instant,
    /// The time spent stopped, before the stop that is on now.
    stopped: Duration,
    /// When the stop that is on began; none while it runs.
    since: Option<tokio::time::Instant>,
}

impl Clock {
    /// Running, from now.
    pub fn start() -> Clock {
        Clock {
            started: tokio::time::Instant::now(),
            stopped: Duration::ZERO,
            since: None,
        }
    }

    /// Not running, from now: it counts from the first [`Clock::go`].
    pub fn stopped() -> Clock {
        let now = tokio::time::Instant::now();
        Clock {
            started: now,
            stopped: Duration::ZERO,
            since: Some(now),
        }
    }

    /// Stops it if it runs; what passes now is not counted until [`Clock::go`].
    pub fn stop(&mut self) {
        if self.since.is_none() {
            self.since = Some(tokio::time::Instant::now());
        }
    }

    /// Runs it again if it was stopped.
    pub fn go(&mut self) {
        if let Some(since) = self.since.take() {
            self.stopped = self.stopped.saturating_add(since.elapsed());
        }
    }

    /// The time counted so far: the time since the start less the time stopped, and while it is
    /// stopped, what it was when it stopped.
    pub fn now(&self) -> Millis {
        let end = self.since.unwrap_or_else(tokio::time::Instant::now);
        Millis::from_duration(
            end.saturating_duration_since(self.started)
                .saturating_sub(self.stopped),
        )
    }
}

/// How a body that was cut tells the one who holds the flag, after the reader is gone: the
/// front answers a cut body `408` even where s3s, reading an XML body, answered `500` for the
/// error it met.
#[derive(Debug, Clone, Default)]
pub struct CutFlag(Arc<OnceLock<Over>>);

impl CutFlag {
    /// Why the body was cut, if it was.
    pub fn get(&self) -> Option<Over> {
        self.0.get().copied()
    }
}

/// Why a metered body ended before its end.
#[derive(Debug)]
pub enum Cut {
    /// The body went over its budget: more bytes than allowed, silent for too long, too slow, or
    /// too long in all.
    Over(Over),
    /// The body itself failed (a connection that broke off, a frame that does not parse).
    Body(Box<dyn std::error::Error + Send + Sync>),
}

impl std::fmt::Display for Cut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Cut::Over(over) => write!(f, "the request body went over its budget: {}", over.name()),
            Cut::Body(e) => write!(f, "the request body broke: {e}"),
        }
    }
}

impl std::error::Error for Cut {}

/// A body judged against a [`Budget`] as it is read.
pub struct Metered<B> {
    inner: B,
    meter: Meter,
    /// What the meter counts on: tokio's clock, which does not run before the reader first asks
    /// (a handler waiting for a slot, a client waiting for its `100 Continue`) and not while the
    /// reader has a frame in hand: what it does with the frame is its own time, not the sender's.
    clock: Clock,
    /// Fires when a body that sends nothing is next looked at.
    tick: Pin<Box<tokio::time::Sleep>>,
    /// The body ended, or went over its budget and said so once: it is over.
    ended: bool,
    /// The length the body declares was looked at (before its first frame).
    sized: bool,
    /// Set when the body goes over its budget.
    flag: CutFlag,
    /// Told once, when the body goes over its budget (a counter, a log line).
    report: Option<fn(Over)>,
}

impl<B> Metered<B> {
    /// `inner`, judged against `budget` from now.
    pub fn new(inner: B, budget: Budget) -> Metered<B> {
        Metered {
            inner,
            meter: Meter::new(budget, Millis::ZERO),
            clock: Clock::stopped(),
            tick: Box::pin(tokio::time::sleep_until(tokio::time::Instant::now() + TICK)),
            ended: false,
            sized: false,
            flag: CutFlag::default(),
            report: None,
        }
    }

    /// Calls `report` with the reason once, when the body goes over its budget.
    #[must_use]
    pub fn on_cut(mut self, report: fn(Over)) -> Metered<B> {
        self.report = Some(report);
        self
    }

    /// The flag that says why this body was cut, once it is.
    pub fn flag(&self) -> CutFlag {
        self.flag.clone()
    }

    fn cut(&mut self, over: Over) -> Poll<Option<Result<Frame<Bytes>, Cut>>> {
        self.ended = true;
        let _ = self.flag.0.set(over);
        if let Some(report) = self.report {
            report(over);
        }
        Poll::Ready(Some(Err(Cut::Over(over))))
    }

    /// The bytes that have passed.
    pub fn carried(&self) -> ByteSize {
        self.meter.carried()
    }

    fn rearm(&mut self) {
        self.tick.as_mut().reset(tokio::time::Instant::now() + TICK);
    }
}

impl<B> Body for Metered<B>
where
    B: Body<Data = Bytes> + Unpin,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    type Data = Bytes;
    type Error = Cut;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        let this = &mut *self;
        if this.ended {
            return Poll::Ready(None);
        }
        // A body that says up front that it is longer than the budget allows is refused before
        // its first byte is read: the declared branch (a `Content-Length`); the streamed branch,
        // for a body that does not say or lies, is the running total in `Meter::took`.
        if !this.sized {
            this.sized = true;
            if ByteSize::new(this.inner.size_hint().lower()) > this.meter.budget().max {
                return this.cut(Over::TooBig);
            }
        }
        // the reader is back: the time since it was handed the last frame was its own
        this.clock.go();
        match Pin::new(&mut this.inner).poll_frame(cx) {
            Poll::Ready(Some(Ok(frame))) => {
                // trailers carry no bytes: nothing moved
                if let Some(data) = frame.data_ref() {
                    let n = ByteSize::of_len(data.len());
                    if let Err(over) = this.meter.took(n, this.clock.now()) {
                        return this.cut(over);
                    }
                }
                this.rearm();
                // what the reader does with the frame is not the sender's time
                this.clock.stop();
                Poll::Ready(Some(Ok(frame)))
            }
            Poll::Ready(Some(Err(e))) => {
                this.ended = true;
                Poll::Ready(Some(Err(Cut::Body(e.into()))))
            }
            Poll::Ready(None) => {
                this.ended = true;
                Poll::Ready(None)
            }
            Poll::Pending => {
                // nothing moved: the timer asks the meter whether the silence, the whole or the open
                // window is over budget
                if this.tick.as_mut().poll(cx).is_ready() {
                    if let Err(over) = this.meter.waited(this.clock.now()) {
                        return this.cut(over);
                    }
                    this.rearm();
                    // polled again so that the new tick has this task's waker
                    let _ = this.tick.as_mut().poll(cx);
                }
                Poll::Pending
            }
        }
    }

    fn is_end_stream(&self) -> bool {
        self.ended || self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

/// Why [`collect_metered`] did not give the whole body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodyError {
    /// The body went over its budget: more bytes than allowed, silent for too long, too slow, or
    /// too long in all.
    Over(Over),
    /// The body itself failed (a connection that broke off, a frame that does not parse).
    Broken(String),
}

impl std::fmt::Display for BodyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BodyError::Over(over) => {
                write!(f, "the request body went over its budget: {}", over.name())
            }
            BodyError::Broken(why) => write!(f, "the request body broke: {why}"),
        }
    }
}

/// Reads a body under a [`Budget`] (ARCH28 RF30 4a): at most its `max` bytes, never silent for its
/// `idle`, no slower than its `floor` once the `grace` has passed, and done within its `total`.
/// The first thing that fails ends it. `collect_capped` bounds the size alone.
pub async fn collect_metered<B>(body: B, budget: Budget) -> Result<Bytes, BodyError>
where
    B: Body<Data = Bytes> + Unpin,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    match Metered::new(body, budget).collect().await {
        Ok(all) => Ok(all.to_bytes()),
        Err(Cut::Over(over)) => Err(BodyError::Over(over)),
        Err(Cut::Body(e)) => Err(BodyError::Broken(e.to_string())),
    }
}

/// The budget of a body read for its size alone: at most `max` bytes, no limit of time and no
/// floor of its own (the reader's caller bounds the time, as the admin port does with a timeout
/// around the read). What `collect_capped` and `read_capped` read under, so that a body is capped
/// by the one reader, [`Metered`], whatever carries it (REVIEW28 X-AR4-20).
pub const fn capped(max: ByteSize) -> Budget {
    Budget {
        // no limit: the idle limit is a time, and the caller bounds it
        idle: Secs::new(u64::MAX),
        total: None,
        floor: None,
        window: Secs::new(60),
        grace: Secs::new(60),
        max,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use azlin_proto::units::Throughput;
    use futures::StreamExt;
    use http_body_util::Full;

    /// A body of the frames `frames` (each after its pause), then the end, or silence for good.
    fn scripted(
        frames: Vec<(Duration, Vec<u8>)>,
        then_silent: bool,
    ) -> impl Body<Data = Bytes, Error = std::convert::Infallible> + Unpin {
        let sent = futures::stream::unfold(frames.into_iter(), |mut left| async move {
            let (pause, bytes) = left.next()?;
            tokio::time::sleep(pause).await;
            let frame = Frame::data(Bytes::from(bytes));
            Some((Ok::<_, std::convert::Infallible>(frame), left))
        });
        let ended: futures::stream::BoxStream<
            'static,
            Result<Frame<Bytes>, std::convert::Infallible>,
        > = if then_silent {
            futures::stream::pending().boxed()
        } else {
            futures::stream::empty().boxed()
        };
        http_body_util::StreamBody::new(Box::pin(sent.chain(ended)))
    }

    /// The shape of the S3 front's budget: a minute's idle limit and window, a grace of twice the
    /// idle limit so that a silent body is reported by the idle limit and the floor judges only
    /// bodies that keep sending.
    fn minute() -> Budget {
        Budget {
            idle: Secs::new(60),
            total: None,
            floor: Some(Throughput::kib_per_sec(8)),
            window: Secs::new(60),
            grace: Secs::new(120),
            max: ByteSize::mib(16),
        }
    }

    /// A body inside its budget passes whole, frame by frame, and its end is the end.
    #[tokio::test(start_paused = true)]
    async fn a_body_inside_its_budget_arrives_whole() {
        let frames: Vec<_> = (0..10)
            .map(|_| (Duration::from_secs(30), vec![1u8; 480 * 1024]))
            .collect();
        let got = collect_metered(scripted(frames, false), minute())
            .await
            .expect("bursts of 16 KiB/s against a floor of 8");
        assert_eq!(got.len(), 10 * 480 * 1024);
    }

    /// REVIEW28 B6-1 / X-AR4-14 through the wrapper: a body that sends nothing is cut at the idle
    /// limit - the XML body of a DeleteObjects that stops after its first bytes was read by s3s with
    /// no timeout at all.
    #[tokio::test(start_paused = true)]
    async fn a_silent_body_is_cut_at_its_idle_limit() {
        let started = tokio::time::Instant::now();
        let r = collect_metered(
            scripted(vec![(Duration::ZERO, b"<Delete>".to_vec())], true),
            minute(),
        )
        .await;
        assert_eq!(r, Err(BodyError::Over(Over::Idle)));
        let waited = started.elapsed();
        assert!(
            waited >= Duration::from_secs(60) && waited <= Duration::from_secs(63),
            "cut after {waited:?}"
        );
    }

    /// A byte every 59 s never trips the idle limit; the floor judges it at the first full window
    /// after the grace (here the third frame is the last to arrive: the window that ends at 178 s
    /// holds one byte), and the cut body stays cut.
    #[tokio::test(start_paused = true)]
    async fn a_crawling_body_is_cut_by_its_floor_and_stays_cut() {
        let crawl: Vec<_> = (0..100)
            .map(|_| (Duration::from_secs(59), vec![b'x']))
            .collect();
        let started = tokio::time::Instant::now();
        let mut body = Metered::new(scripted(crawl, false), minute());
        let mut passed = 0;
        let cut = loop {
            match body.frame().await {
                Some(Ok(_)) => passed += 1,
                other => break other,
            }
        };
        assert!(
            matches!(cut, Some(Err(Cut::Over(Over::TooSlow)))),
            "{cut:?} after {passed} frames"
        );
        let waited = started.elapsed();
        assert!(
            waited >= Duration::from_secs(120) && waited <= Duration::from_secs(185),
            "cut after {waited:?}, passed {passed}"
        );
        assert!(body.frame().await.is_none(), "a cut body is over");
        assert!(body.frame().await.is_none(), "and stays over");
    }

    /// The size and the total time are the budget's too.
    #[tokio::test(start_paused = true)]
    async fn the_size_and_the_total_time_are_bounded() {
        let small = Budget {
            max: ByteSize::new(100),
            ..minute()
        };
        let whole =
            collect_metered(scripted(vec![(Duration::ZERO, vec![1; 100])], false), small).await;
        assert_eq!(whole.map(|b| b.len()), Ok(100));
        let over =
            collect_metered(scripted(vec![(Duration::ZERO, vec![1; 101])], false), small).await;
        assert_eq!(over, Err(BodyError::Over(Over::TooBig)));
        let short = Budget {
            total: Some(Secs::new(20)),
            floor: None,
            ..minute()
        };
        let slow = (0..100)
            .map(|_| (Duration::from_secs(5), vec![0u8; 16]))
            .collect();
        let r = collect_metered(scripted(slow, false), short).await;
        assert_eq!(r, Err(BodyError::Over(Over::Total)));
    }

    /// The seconds a clock has counted, give or take the millisecond tokio's paused timers round to.
    fn counted(clock: &Clock, secs: u64) -> bool {
        let got = clock.now().get();
        got >= secs * 1000 && got <= secs * 1000 + 5
    }

    /// X-DELTA-NODE-DATA-22: a stopped clock does not count, stopping a stopped clock and going
    /// on a running one move nothing, and it is frozen while it is stopped.
    #[tokio::test(start_paused = true)]
    async fn a_clock_does_not_count_the_time_it_is_stopped() {
        let mut clock = Clock::start();
        tokio::time::sleep(Duration::from_secs(10)).await;
        assert!(counted(&clock, 10), "{:?}", clock.now());
        clock.stop();
        tokio::time::sleep(Duration::from_secs(100)).await;
        clock.stop();
        assert!(
            counted(&clock, 10),
            "frozen while stopped: {:?}",
            clock.now()
        );
        clock.go();
        clock.go();
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert!(counted(&clock, 15), "{:?}", clock.now());
    }

    /// X-DELTA-NODE-DATA-22 for a PUT's body: the time the node takes with a frame (writing it to
    /// its disks) is not the sender's. A sender of 16 KiB a second, against a node that takes 100 s
    /// per frame, is far above the floor of 8 KiB/s; judged by the wall clock it was under it from
    /// its third frame on (101 s of the node's time, 16 KiB) and was cut.
    #[tokio::test(start_paused = true)]
    async fn the_time_a_reader_holds_a_frame_is_not_charged_to_the_sender() {
        let frames: Vec<_> = (0..6)
            .map(|_| (Duration::from_secs(1), vec![0u8; 16 * 1024]))
            .collect();
        let mut body = Metered::new(scripted(frames, false), minute());
        let mut got = 0;
        while let Some(frame) = body.frame().await {
            frame.expect("a sender at 16 KiB/s is inside a floor of 8");
            got += 1;
            // the node writes the frame to its disks
            tokio::time::sleep(Duration::from_secs(100)).await;
        }
        assert_eq!(got, 6);
        assert_eq!(body.carried(), ByteSize::kib(96));
    }

    /// The time before the reader first asks - a handler waiting for a write slot, a client
    /// waiting for its `100 Continue` - is the node's, not the sender's: judged from the creation
    /// of the body, a sender of 16 KiB a second was too slow after ten minutes of the node's.
    #[tokio::test(start_paused = true)]
    async fn the_time_before_the_reader_first_asks_is_not_the_sender_s() {
        let frames: Vec<_> = (0..3)
            .map(|_| (Duration::from_secs(1), vec![0u8; 16 * 1024]))
            .collect();
        let mut body = Metered::new(scripted(frames, false), minute());
        tokio::time::sleep(Duration::from_secs(600)).await;
        let mut got = 0;
        while let Some(frame) = body.frame().await {
            frame.expect("a sender at 16 KiB/s is inside a floor of 8");
            got += 1;
        }
        assert_eq!(got, 3);
    }

    static TOLD: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    fn told(_: Over) {
        TOLD.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    /// A cut is told once - to the hook that counts it and to the flag the front reads - and a cut
    /// body that is polled again says nothing more.
    #[tokio::test(start_paused = true)]
    async fn a_cut_is_told_once_to_the_hook_and_the_flag() {
        let mut body = Metered::new(scripted(vec![], true), minute()).on_cut(told);
        let flag = body.flag();
        assert_eq!(flag.get(), None, "not cut yet");
        let first = body.frame().await;
        assert!(
            matches!(first, Some(Err(Cut::Over(Over::Idle)))),
            "{first:?}"
        );
        assert!(body.frame().await.is_none());
        assert!(body.frame().await.is_none());
        assert_eq!(TOLD.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(flag.get(), Some(Over::Idle));
    }

    /// A body that declares a length, and never sends a frame (polling it is recorded).
    struct Declared {
        len: u64,
        polled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }

    impl Body for Declared {
        type Data = Bytes;
        type Error = std::convert::Infallible;

        fn poll_frame(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
        ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
            self.polled.store(true, std::sync::atomic::Ordering::SeqCst);
            Poll::Pending
        }

        fn size_hint(&self) -> SizeHint {
            SizeHint::with_exact(self.len)
        }
    }

    /// REVIEW28 X-AR4-20 (the acceptance gate `one_read_capped_has_both_branches`): the one reader
    /// of a capped body has both branches and a test of each against the same function. A body
    /// that DECLARES more than its cap is refused before its first byte is read (the body here
    /// is never polled); one that does not say, or lies, is cut at the frame that passes the cap
    /// by the running total; one that fits, either way, arrives whole.
    #[tokio::test]
    async fn one_read_capped_has_both_branches() {
        let cap = capped(ByteSize::new(100));
        // the declared branch
        let polled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let declared = Declared {
            len: 101,
            polled: polled.clone(),
        };
        assert_eq!(
            collect_metered(declared, cap).await,
            Err(BodyError::Over(Over::TooBig))
        );
        assert!(
            !polled.load(std::sync::atomic::Ordering::SeqCst),
            "a body that declares too much is refused before a byte is read"
        );
        // the streamed branch: three frames of 40 say nothing of their total
        let frames = |n: usize| (0..n).map(|_| (Duration::ZERO, vec![1u8; 40])).collect();
        let streamed = collect_metered(scripted(frames(3), false), cap).await;
        assert_eq!(streamed, Err(BodyError::Over(Over::TooBig)), "120 > 100");
        let fits = collect_metered(scripted(frames(2), false), cap).await;
        assert_eq!(fits.map(|b| b.len()), Ok(80));
        // exactly the cap fits, declared or streamed
        let exact = Full::new(Bytes::from(vec![0u8; 100]));
        assert_eq!(collect_metered(exact, cap).await.map(|b| b.len()), Ok(100));
        let over = Full::new(Bytes::from(vec![0u8; 101]));
        assert_eq!(
            collect_metered(over, cap).await,
            Err(BodyError::Over(Over::TooBig))
        );
    }

    /// The body's own error is told apart from a budget's.
    #[tokio::test]
    async fn a_body_that_fails_is_broken_not_over_budget() {
        let failing = http_body_util::StreamBody::new(Box::pin(futures::stream::iter([Err::<
            Frame<Bytes>,
            _,
        >(
            "connection reset",
        )])));
        let r = collect_metered(failing, minute()).await;
        assert_eq!(r, Err(BodyError::Broken("connection reset".into())));
    }
}
