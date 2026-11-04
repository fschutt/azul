//! A refusal the front answers before it reads a request's body (the drive's share of the node, a
//! control cache too old for writes, a signature) reaches the client: what is left of the body,
//! up to [`DRAIN_MAX`], is read before the answer goes out. A connection closed with the body
//! unread is reset, and the reset destroys the answer the client had not read yet: it saw
//! "connection reset" instead of the 503 and its Retry-After, or the 403 that tells it to refresh
//! its credentials (TESTROUND29: the writes of disk-returns, beside a load that spent the drive's
//! share, and of expired-sessions, while the cache was too old, ended as transport errors).

use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use azlin_proto::units::{ByteSize, Secs};
use bytes::Bytes;
use http_body::{Body, Frame, SizeHint};
use http_body_util::BodyExt;
use hyper::body::Incoming;

/// The most of a refused request's body read before the answer: a part of AzDrive's uploads (8
/// MiB) with room. A larger rest is not read: that connection is reset as before.
pub const DRAIN_MAX: ByteSize = ByteSize::mib(16);
/// How long the read of a refused request's body may take.
pub const DRAIN_WAIT: Secs = Secs::new(10);

type Slot = Arc<Mutex<Option<Incoming>>>;

/// A request's body as s3s reads it; the front keeps a hold of it ([`Left`]) for what s3s leaves.
pub struct Shared(Slot);

/// What s3s left of a request's body once the answer is ready.
pub struct Left(Slot);

/// `body` for s3s, and the front's hold on what it leaves.
pub fn share(body: Incoming) -> (Shared, Left) {
    let slot = Arc::new(Mutex::new(Some(body)));
    (Shared(slot.clone()), Left(slot))
}

impl Body for Shared {
    type Data = Bytes;
    type Error = hyper::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, hyper::Error>>> {
        let mut slot = self.0.lock().unwrap_or_else(|p| p.into_inner());
        match slot.as_mut() {
            Some(body) => Pin::new(body).poll_frame(cx),
            None => Poll::Ready(None),
        }
    }

    fn is_end_stream(&self) -> bool {
        let slot = self.0.lock().unwrap_or_else(|p| p.into_inner());
        slot.as_ref().is_none_or(Body::is_end_stream)
    }

    fn size_hint(&self) -> SizeHint {
        let slot = self.0.lock().unwrap_or_else(|p| p.into_inner());
        slot.as_ref()
            .map_or_else(|| SizeHint::with_exact(0), Body::size_hint)
    }
}

impl Left {
    /// Reads what is left of the body, within [`DRAIN_MAX`] and [`DRAIN_WAIT`], and drops it.
    /// Nothing is read while s3s still holds the body (an answer that streams it), when the client
    /// waits for a `100 Continue` before it sends the body (it sends nothing until then, so there
    /// is nothing to lose), or when more is left than the bound. The bytes read.
    pub async fn drain(self, expect_continue: bool) -> u64 {
        if expect_continue || Arc::strong_count(&self.0) > 1 {
            return 0;
        }
        let Some(mut body) = self.0.lock().unwrap_or_else(|p| p.into_inner()).take() else {
            return 0;
        };
        if body.is_end_stream()
            || body
                .size_hint()
                .exact()
                .is_some_and(|n| n > DRAIN_MAX.get())
        {
            return 0;
        }
        let mut read = 0u64;
        let _ = tokio::time::timeout(DRAIN_WAIT.to_duration(), async {
            while read <= DRAIN_MAX.get() {
                match body.frame().await {
                    Some(Ok(frame)) => {
                        if let Some(data) = frame.data_ref() {
                            read = read.saturating_add(data.len() as u64);
                        }
                    }
                    Some(Err(_)) | None => break,
                }
            }
        })
        .await;
        read
    }
}

/// Whether a request's head asks for `100 Continue` before its body.
pub fn expects_continue(headers: &http::HeaderMap) -> bool {
    headers
        .get(http::header::EXPECT)
        .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"100-continue"))
}
