//! A connection whose writes must make progress within a deadline (REVIEW27 R24). hyper has no
//! write timeout: a client that stops reading leaves its connection, the response body behind it
//! (the chunks it holds, its key's request slot) and the task serving it waiting for ever. Wrapped
//! in [`WriteDeadline`], a write (or flush) that has not moved for the deadline fails with
//! `TimedOut`, hyper ends the connection and drops the body. A client that reads at all, however
//! slowly, keeps its connection.
//!
//! The read side has the same hole at the other end of a connection: hyper's header timeout starts
//! when its HTTP/1 connection starts to read a head, but the server that speaks HTTP/2 too
//! (`hyper_util`'s `auto::Builder`) first reads up to 24 bytes to tell the two apart, with no
//! timeout at all (hyper-util 0.1.21 `ReadVersion`: it polls the stream until the bytes are there). A
//! peer that connects and sends nothing - or the preface a byte a minute - held its task and its
//! permit for ever, TLS ports included: the handshake is bounded, what follows it was not.
//! [`FirstBytes`] bounds it.

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// `io` whose writes fail once one has waited `limit` without progress.
pub struct WriteDeadline<IO> {
    io: IO,
    limit: Duration,
    /// Armed while a write waits; disarmed by any progress.
    timer: Option<Pin<Box<tokio::time::Sleep>>>,
}

impl<IO> WriteDeadline<IO> {
    pub fn new(io: IO, limit: Duration) -> WriteDeadline<IO> {
        WriteDeadline {
            io,
            limit,
            timer: None,
        }
    }

    /// What a write that returned `polled` means: progress disarms the timer; a wait arms it
    /// and fails once it has run out.
    fn watch<T>(
        &mut self,
        cx: &mut Context<'_>,
        polled: Poll<io::Result<T>>,
    ) -> Poll<io::Result<T>> {
        match polled {
            Poll::Ready(r) => {
                self.timer = None;
                Poll::Ready(r)
            }
            Poll::Pending => {
                let limit = self.limit;
                let timer = self
                    .timer
                    .get_or_insert_with(|| Box::pin(tokio::time::sleep(limit)));
                match timer.as_mut().poll(cx) {
                    Poll::Ready(()) => {
                        self.timer = None;
                        Poll::Ready(Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            format!("the peer took nothing for {} s", limit.as_secs()),
                        )))
                    }
                    Poll::Pending => Poll::Pending,
                }
            }
        }
    }
}

impl<IO: AsyncRead + Unpin> AsyncRead for WriteDeadline<IO> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().io).poll_read(cx, buf)
    }
}

impl<IO: AsyncWrite + Unpin> AsyncWrite for WriteDeadline<IO> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let polled = Pin::new(&mut this.io).poll_write(cx, buf);
        this.watch(cx, polled)
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let polled = Pin::new(&mut this.io).poll_write_vectored(cx, bufs);
        this.watch(cx, polled)
    }

    fn is_write_vectored(&self) -> bool {
        self.io.is_write_vectored()
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let polled = Pin::new(&mut this.io).poll_flush(cx);
        this.watch(cx, polled)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().io).poll_shutdown(cx)
    }
}

/// How much `hyper_util` reads to tell HTTP/1 from HTTP/2: the length of the HTTP/2 preface
/// ("PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n"). After this much the version is known.
const SNIFF: azlin_proto::units::ByteSize = azlin_proto::units::ByteSize::new(24);

/// `io` whose first bytes must come within `limit` of its first read: until it has read
/// [`SNIFF`] or a line end (the first line of an HTTP/1 request), a read that waits
/// fails with `TimedOut` once `limit` has passed since the first wait, however slowly the peer sends
/// the bytes it does send. After that the stream is passed through: the request's head and the
/// rest are held to their own timeouts (hyper's header timeout, the HTTP/2 pings).
pub struct FirstBytes<IO> {
    io: IO,
    limit: Duration,
    /// Armed at the first wait for a byte; gone once the version could be told.
    timer: Option<Pin<Box<tokio::time::Sleep>>>,
    /// Bytes read so far, until `done`.
    seen: usize,
    /// The first bytes came (or the stream ended): nothing is watched any more.
    done: bool,
}

impl<IO> FirstBytes<IO> {
    pub fn new(io: IO, limit: Duration) -> FirstBytes<IO> {
        FirstBytes {
            io,
            limit,
            timer: None,
            seen: 0,
            done: false,
        }
    }
}

impl<IO: AsyncRead + Unpin> AsyncRead for FirstBytes<IO> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if this.done {
            return Pin::new(&mut this.io).poll_read(cx, buf);
        }
        let before = buf.filled().len();
        match Pin::new(&mut this.io).poll_read(cx, buf) {
            Poll::Ready(Ok(())) => {
                let new = buf.filled().get(before..).unwrap_or(&[]);
                this.seen = this.seen.saturating_add(new.len());
                if new.is_empty()
                    || azlin_proto::units::ByteSize::of_len(this.seen) >= SNIFF
                    || new.contains(&b'\n')
                {
                    this.done = true;
                    this.timer = None;
                }
                Poll::Ready(Ok(()))
            }
            Poll::Ready(Err(e)) => Poll::Ready(Err(e)),
            Poll::Pending => {
                let limit = this.limit;
                let timer = this
                    .timer
                    .get_or_insert_with(|| Box::pin(tokio::time::sleep(limit)));
                match timer.as_mut().poll(cx) {
                    Poll::Ready(()) => {
                        this.done = true;
                        this.timer = None;
                        Poll::Ready(Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            format!("no request within {} s of the connection", limit.as_secs()),
                        )))
                    }
                    Poll::Pending => Poll::Pending,
                }
            }
        }
    }
}

impl<IO: AsyncWrite + Unpin> AsyncWrite for FirstBytes<IO> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().io).poll_write(cx, buf)
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().io).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.io.is_write_vectored()
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().io).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().io).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A peer that stops reading: the writer's next write fails after the deadline instead of
    /// waiting for ever. One that reads keeps its writes going.
    #[tokio::test]
    async fn a_write_the_peer_does_not_take_fails_after_the_deadline() {
        let (near, mut far) = tokio::io::duplex(1024);
        let mut w = WriteDeadline::new(near, Duration::from_millis(200));
        let block = vec![7u8; 4096];
        // the peer reads: every write goes through
        let reader = tokio::spawn(async move {
            let mut got = vec![0u8; 8192];
            let mut n = 0;
            while n < 8192 {
                n += far.read(&mut got[n..]).await.unwrap();
            }
            far
        });
        w.write_all(&block).await.unwrap();
        w.write_all(&block).await.unwrap();
        let _far = reader.await.unwrap();
        // now nobody reads: the pipe fills and the write stalls
        let started = std::time::Instant::now();
        let stalled = w.write_all(&block).await;
        let err = stalled.unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut, "{err}");
        assert!(started.elapsed() >= Duration::from_millis(200));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    /// TESTREVIEW27 (deadline_io.rs, R24): the reader above drains at full speed, so a deadline
    /// armed once for the whole write would pass it too. A reader that takes 64 bytes every
    /// 100 ms, slower than the whole 8 KiB could ever go through in 200 ms, keeps its
    /// connection: every bit of progress rearms the deadline. Paused time: the clock moves only
    /// when every task waits.
    #[tokio::test(start_paused = true)]
    async fn a_slow_reader_that_keeps_taking_bytes_keeps_its_connection() {
        let (near, mut far) = tokio::io::duplex(64);
        let mut w = WriteDeadline::new(near, Duration::from_millis(200));
        let reader = tokio::spawn(async move {
            let mut got = Vec::new();
            let mut buf = [0u8; 64];
            while got.len() < 8192 {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let n = far.read(&mut buf).await.unwrap();
                got.extend_from_slice(&buf[..n]);
            }
            got
        });
        let started = tokio::time::Instant::now();
        let block: Vec<u8> = (0..8192u32).map(|i| (i % 251) as u8).collect();
        w.write_all(&block)
            .await
            .expect("a slow reader keeps its connection");
        let got = reader.await.unwrap();
        assert_eq!(got, block, "every byte went through, in order");
        assert!(
            started.elapsed() > Duration::from_secs(5),
            "it took far longer than one deadline: {:?}",
            started.elapsed()
        );
    }

    /// A peer that connects and sends nothing is cut off at the limit: the read fails with
    /// `TimedOut` and not a moment before; one that sends the first line of a request promptly is
    /// left alone however long it is silent afterwards; one that sends its first 24 bytes in time
    /// (the HTTP/2 preface) is left alone too. Paused time.
    #[tokio::test(start_paused = true)]
    async fn a_peer_that_sends_nothing_is_cut_off_and_one_that_spoke_is_not() {
        let limit = Duration::from_millis(200);
        // nothing at all
        let (near, far) = tokio::io::duplex(64);
        let mut r = FirstBytes::new(near, limit);
        let started = tokio::time::Instant::now();
        let mut buf = [0u8; 16];
        let err = r.read(&mut buf).await.unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut, "{err}");
        assert!(started.elapsed() >= limit && started.elapsed() < limit * 3);
        drop(far);
        // a request line in time, then silence for ten limits: the wrapper stays out of it
        let (near, mut far) = tokio::io::duplex(64);
        let mut r = FirstBytes::new(near, limit);
        far.write_all(b"GET / HTTP/1.1\r\n").await.unwrap();
        let n = r.read(&mut buf).await.unwrap();
        assert!(n > 0);
        let waited = tokio::time::timeout(limit * 10, r.read(&mut buf)).await;
        assert!(
            waited.is_err(),
            "silence after the first line is hyper's header timeout's, not ours"
        );
        // the HTTP/2 preface in two pieces inside the limit
        let (near, mut far) = tokio::io::duplex(64);
        let mut r = FirstBytes::new(near, limit);
        let preface = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
        far.write_all(&preface[..10]).await.unwrap();
        assert_eq!(r.read(&mut buf).await.unwrap(), 10);
        tokio::time::sleep(limit / 4).await;
        far.write_all(&preface[10..]).await.unwrap();
        let mut got = 10;
        while got < preface.len() {
            got += r.read(&mut buf).await.unwrap();
        }
        let waited = tokio::time::timeout(limit * 10, r.read(&mut buf)).await;
        assert!(
            waited.is_err(),
            "after the preface the stream is passed through"
        );
        // a stream that ends first is the peer's close, not a timeout
        let (near, far) = tokio::io::duplex(64);
        let mut r = FirstBytes::new(near, limit);
        drop(far);
        assert_eq!(r.read(&mut buf).await.unwrap(), 0);
    }

    /// The slowloris of the first bytes: a byte every 80 ms never reaches 24 bytes or a line end
    /// inside a 200 ms limit, and the limit counts from the first wait, not from the last byte -
    /// the connection is cut at the limit however slowly it is fed.
    #[tokio::test(start_paused = true)]
    async fn a_peer_that_trickles_the_first_bytes_is_cut_off_at_the_limit_all_the_same() {
        let limit = Duration::from_millis(200);
        let (near, mut far) = tokio::io::duplex(64);
        let mut r = FirstBytes::new(near, limit);
        let feeder = tokio::spawn(async move {
            for _ in 0..20 {
                if far.write_all(b"P").await.is_err() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(80)).await;
            }
        });
        let started = tokio::time::Instant::now();
        let mut buf = [0u8; 1];
        let ended = loop {
            match r.read(&mut buf).await {
                Ok(0) => break Ok(()),
                Ok(_) => {}
                Err(e) => break Err(e),
            }
        };
        let err = ended.expect_err("a byte every 80 ms is not a request");
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(
            started.elapsed() < Duration::from_millis(400),
            "cut at the limit, not 20 bytes later: {:?}",
            started.elapsed()
        );
        feeder.abort();
    }
}
