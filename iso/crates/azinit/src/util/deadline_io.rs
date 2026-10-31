//! A connection whose writes must make progress within a deadline (REVIEW27 R24). hyper has no
//! write timeout: a client that stops reading leaves its connection, the response body behind it
//! (the chunks it holds, its key's request slot) and the task serving it waiting for ever. Wrapped
//! in [`WriteDeadline`], a write (or flush) that has not moved for the deadline fails with
//! `TimedOut`, hyper ends the connection and drops the body. A client that reads at all, however
//! slowly, keeps its connection.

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
}
