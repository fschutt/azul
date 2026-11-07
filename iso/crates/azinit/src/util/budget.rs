//! Bodies read under a budget (ARCH28 RF30 4a, class K27). A request body is the one thing a node
//! reads from a stranger for as long as the stranger likes: [`Metered`] wraps a body and judges it
//! with an [`azlin_proto::budget::Meter`] - never silent for the budget's idle limit, no slower than
//! its floor once the grace has passed, done within its total, no bigger than its maximum - and
//! ends it with the first thing that fails. The S3 front wraps every request body in it (a PUT's
//! stream and the XML bodies s3s reads whole alike), the cluster port reads its RPC bodies through
//! [`collect_metered`], and the admin port's `collect_capped` is the same idea with the size alone.
//!
//! The meter has no clock inside; the wrapper counts from its own start on tokio's clock, so a
//! test that pauses time drives it without a sleep.

use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use azlin_proto::budget::{Budget, Meter, Over};
use azlin_proto::units::{ByteSize, Millis};
use bytes::Bytes;
use http_body::{Body, Frame, SizeHint};
use http_body_util::BodyExt;

/// How often a body that sends nothing is looked at ([`Meter::waited`]): a silent body is judged
/// within this much of its budget's limit.
pub const TICK: Duration = Duration::from_secs(1);

/// Why a metered body ended before its end.
#[derive(Debug)]
pub enum Cut<E> {
    /// The body went over its budget: more bytes than allowed, silent for too long, too slow, or
    /// too long in all.
    Over(Over),
    /// The body itself failed (a connection that broke off, a frame that does not parse).
    Body(E),
}

impl<E: std::fmt::Display> std::fmt::Display for Cut<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Cut::Over(over) => write!(f, "the request body went over its budget: {}", over.name()),
            Cut::Body(e) => write!(f, "the request body broke: {e}"),
        }
    }
}

impl<E: std::fmt::Debug + std::fmt::Display> std::error::Error for Cut<E> {}

/// A body judged against a [`Budget`] as it is read.
pub struct Metered<B> {
    inner: B,
    meter: Meter,
    /// The clock the meter counts on: tokio's, from the start of the body.
    started: tokio::time::Instant,
    /// Fires when a body that sends nothing is next looked at.
    tick: Pin<Box<tokio::time::Sleep>>,
    /// The body ended, or went over its budget and said so once: it is over.
    ended: bool,
}

impl<B> Metered<B> {
    /// `inner`, judged against `budget` from now.
    pub fn new(inner: B, budget: Budget) -> Metered<B> {
        let started = tokio::time::Instant::now();
        Metered {
            inner,
            meter: Meter::new(budget, Millis::ZERO),
            started,
            tick: Box::pin(tokio::time::sleep_until(started + TICK)),
            ended: false,
        }
    }

    /// The bytes that have passed.
    pub fn carried(&self) -> ByteSize {
        self.meter.carried()
    }

    fn now(&self) -> Millis {
        Millis::from_duration(self.started.elapsed())
    }

    fn rearm(&mut self) {
        self.tick.as_mut().reset(tokio::time::Instant::now() + TICK);
    }
}

impl<B> Body for Metered<B>
where
    B: Body<Data = Bytes> + Unpin,
{
    type Data = Bytes;
    type Error = Cut<B::Error>;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        let this = &mut *self;
        if this.ended {
            return Poll::Ready(None);
        }
        match Pin::new(&mut this.inner).poll_frame(cx) {
            Poll::Ready(Some(Ok(frame))) => {
                // trailers carry no bytes: nothing moved
                if let Some(data) = frame.data_ref() {
                    let n = ByteSize::of_len(data.len());
                    if let Err(over) = this.meter.took(n, this.now()) {
                        this.ended = true;
                        return Poll::Ready(Some(Err(Cut::Over(over))));
                    }
                }
                this.rearm();
                Poll::Ready(Some(Ok(frame)))
            }
            Poll::Ready(Some(Err(e))) => {
                this.ended = true;
                Poll::Ready(Some(Err(Cut::Body(e))))
            }
            Poll::Ready(None) => {
                this.ended = true;
                Poll::Ready(None)
            }
            Poll::Pending => {
                // nothing moved: the timer asks the meter whether the silence, the whole or the open
                // window is over budget
                if this.tick.as_mut().poll(cx).is_ready() {
                    if let Err(over) = this.meter.waited(this.now()) {
                        this.ended = true;
                        return Poll::Ready(Some(Err(Cut::Over(over))));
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
    B::Error: std::fmt::Display,
{
    match Metered::new(body, budget).collect().await {
        Ok(all) => Ok(all.to_bytes()),
        Err(Cut::Over(over)) => Err(BodyError::Over(over)),
        Err(Cut::Body(e)) => Err(BodyError::Broken(e.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use azlin_proto::units::{Secs, Throughput};
    use futures::StreamExt;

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
