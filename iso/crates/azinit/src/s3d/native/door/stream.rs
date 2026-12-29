//! One question on its stream: the first bytes and the header that come in, the body after them, and the
//! answer that goes out. Everything a client sends or takes has a limit in bytes and in time.

use std::sync::Arc;
use std::time::Duration;

use azlin_proto::budget::{Meter, Over};
use azlin_proto::contract4::native::{
    FrameError, RequestPrefix, ResponsePrefix, Status, REQUEST_PREFIX_BYTES,
};
use azlin_proto::units::{deadline_for, ByteSize, Millis};
use bytes::Bytes;
use noq::{ReadExactError, RecvStream, SendStream, VarInt};
use tokio::time::{timeout, Instant};

use super::window::{Transfer, Way, Windows};
use super::Limits;
use crate::s3d::native::between::{Asked, Body, Gone, Out};

/// How often a stream on which nothing moves is looked at.
const LOOK: Duration = Duration::from_secs(1);

/// A header with nothing in it: the empty map of CBOR.
const NOTHING: &[u8] = &[0xa0];

/// The number a stream or a connection ends with.
pub(super) fn code(status: Status) -> VarInt {
    VarInt::from_u32(u32::from(status.number()))
}

/// Why there is no question on a stream.
#[derive(Debug)]
pub(super) enum NoQuestion {
    /// These are not the first bytes of one. The client gets an answer.
    Wrong(FrameError),
    Gone(Gone),
}

impl From<FrameError> for NoQuestion {
    fn from(wrong: FrameError) -> NoQuestion {
        NoQuestion::Wrong(wrong)
    }
}

impl From<ReadExactError> for NoQuestion {
    fn from(error: ReadExactError) -> NoQuestion {
        match error {
            ReadExactError::FinishedEarly(_) => NoQuestion::Wrong(FrameError::Truncated),
            ReadExactError::ReadError(_) => NoQuestion::Gone(Gone::Left),
        }
    }
}

/// Reads the first bytes of a question and its header, and nothing of its body.
pub(super) async fn read_question(
    from: &mut RecvStream,
    within: Duration,
) -> Result<Asked, NoQuestion> {
    let read = async {
        let mut first = [0; REQUEST_PREFIX_BYTES];
        from.read_exact(&mut first).await?;
        // this refuses a length over the limit, so the memory for the header is small
        let prefix = RequestPrefix::parse(&first)?;
        let length = usize::try_from(prefix.header_len)
            .map_err(|_| FrameError::HeaderTooLong(prefix.header_len))?;
        let mut header = vec![0; length];
        from.read_exact(&mut header).await?;
        Ok(Asked {
            prefix,
            header: Bytes::from(header),
        })
    };
    timeout(within, read)
        .await
        .unwrap_or(Err(NoQuestion::Gone(Gone::TooSlow)))
}

/// Judges how fast one direction of a stream moves. Only the time counts that the node waited for the
/// client: a disk that is slow does not make the client slow.
#[derive(Debug)]
struct Pace {
    meter: Meter,
    waited: Duration,
}

impl Pace {
    fn new(limits: &Limits) -> Pace {
        Pace {
            meter: Meter::new(limits.pace, Millis::new(0)),
            waited: Duration::ZERO,
        }
    }

    /// `bytes` moved after the node had waited `this_time` for them.
    fn moved(&mut self, bytes: usize, this_time: Duration) -> Result<(), Gone> {
        self.waited = self.waited.saturating_add(this_time);
        self.meter
            .took(ByteSize::of_len(bytes), Millis::from_duration(self.waited))
            .map_err(too_slow)
    }

    /// Nothing has moved yet, and the node has waited `this_time`.
    fn still(&self, this_time: Duration) -> Result<(), Gone> {
        let now = self.waited.saturating_add(this_time);
        self.meter
            .waited(Millis::from_duration(now))
            .map_err(too_slow)
    }
}

fn too_slow(over: Over) -> Gone {
    log::debug!(target: "azlin::native", "a stream was ended: {}", over.name());
    Gone::TooSlow
}

/// One direction of a stream: its pace, and the large window once it has moved enough to need one.
#[derive(Debug)]
struct Flow {
    pace: Pace,
    windows: Arc<Windows>,
    way: Way,
    transfer: Option<Transfer>,
}

impl Flow {
    fn new(limits: &Limits, windows: Arc<Windows>, way: Way) -> Flow {
        Flow {
            pace: Pace::new(limits),
            windows,
            way,
            transfer: None,
        }
    }

    fn moved(&mut self, bytes: usize, this_time: Duration) -> Result<(), Gone> {
        self.pace.moved(bytes, this_time)?;
        if self.transfer.is_none() && self.pace.meter.carried() >= self.windows.large() {
            self.transfer = Some(self.windows.begin(self.way));
        }
        Ok(())
    }
}

/// What follows the header of a question. Dropping it tells the client to stop sending.
#[derive(Debug)]
pub(super) struct Rest {
    stream: RecvStream,
    flow: Flow,
}

impl Rest {
    pub(super) fn new(stream: RecvStream, limits: &Limits, windows: Arc<Windows>) -> Rest {
        Rest {
            stream,
            flow: Flow::new(limits, windows, Way::ToTheNode),
        }
    }
}

impl Body for Rest {
    async fn next(&mut self, most: usize) -> Result<Option<Bytes>, Gone> {
        let began = Instant::now();
        loop {
            match timeout(LOOK, self.stream.read_chunk(most.max(1))).await {
                Ok(Ok(Some(piece))) if piece.is_empty() => {}
                Ok(Ok(Some(piece))) => {
                    self.flow.moved(piece.len(), began.elapsed())?;
                    return Ok(Some(piece));
                }
                Ok(Ok(None)) => return Ok(None),
                // the client took the question back, or the connection is over
                Ok(Err(_)) => return Err(Gone::Left),
                Err(_) => self.flow.pace.still(began.elapsed())?,
            }
        }
    }
}

/// How far an answer is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Open,
    /// Every byte of it is on its way.
    Whole,
}

/// The answer to a question. Dropping it before [`Out::end`] cuts it off.
#[derive(Debug)]
pub(super) struct Answer {
    stream: SendStream,
    flow: Flow,
    stage: Stage,
}

impl Answer {
    pub(super) fn new(stream: SendStream, limits: &Limits, windows: Arc<Windows>) -> Answer {
        Answer {
            stream,
            flow: Flow::new(limits, windows, Way::ToTheClient),
            stage: Stage::Open,
        }
    }

    async fn send(&mut self, piece: Bytes) -> Result<(), Gone> {
        let mut one = [piece];
        let mut rest = one.as_mut_slice();
        let mut began = Instant::now();
        while rest.iter().any(|piece| !piece.is_empty()) {
            match timeout(LOOK, self.stream.write_many_chunks(&mut rest)).await {
                Ok(Ok(bytes)) => {
                    self.flow.moved(bytes, began.elapsed())?;
                    began = Instant::now();
                }
                Ok(Err(_)) => return Err(Gone::Left),
                Err(_) => self.flow.pace.still(began.elapsed())?,
            }
        }
        Ok(())
    }

    /// Waits until the client has confirmed the whole answer, or left. After `within` the rest is thrown
    /// away.
    pub(super) async fn arrived(mut self, within: Duration) {
        if timeout(within, self.stream.stopped()).await.is_err() {
            self.stage = Stage::Open;
        }
    }

    /// How long the client may take for what is still under way, when that is so much that it has the
    /// large window. None: it is little, and the connection needs no word about it.
    pub(super) fn still_large(&self, limits: &Limits) -> Option<Duration> {
        self.flow.transfer.as_ref()?;
        let floor = limits.pace.floor?;
        let slowest = deadline_for(limits.window.large_to, floor, limits.pace.idle);
        Some(slowest.to_duration())
    }
}

impl Out for Answer {
    async fn begin(&mut self, status: Status, header: Bytes) -> Result<(), Gone> {
        let header = if header.is_empty() {
            Bytes::from_static(NOTHING)
        } else {
            header
        };
        // a header past what 32 bits count does not exist: the verbs cut their lists long before
        let header_len = u32::try_from(header.len()).map_err(|_| Gone::Left)?;
        let first = ResponsePrefix { status, header_len }.to_bytes();
        self.send(Bytes::copy_from_slice(&first)).await?;
        self.send(header).await
    }

    async fn piece(&mut self, piece: Bytes) -> Result<(), Gone> {
        self.send(piece).await
    }

    fn end(&mut self) -> Result<(), Gone> {
        self.stream.finish().map_err(|_| Gone::Left)?;
        self.stage = Stage::Whole;
        Ok(())
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        // Without this the library would end the stream in the ordinary way, and half an object would look
        // like a whole one.
        if self.stage == Stage::Open {
            // an answer that the client has stopped already needs no end
            let _ = self.stream.reset(code(Status::RetryAfter));
        }
    }
}
