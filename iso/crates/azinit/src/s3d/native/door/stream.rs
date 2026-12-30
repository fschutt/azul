//! One question on its stream: the first bytes and the header that come in, the body after them, and the
//! answer that goes out. Everything a client sends or takes has a limit in bytes and in time.

use std::sync::Arc;
use std::time::Duration;

use azlin_proto::budget::{Meter, Over};
use azlin_proto::contract4::native::{
    FrameError, RequestPrefix, Status, REQUEST_HEADER_MAX_BYTES, REQUEST_PREFIX_BYTES,
};
use azlin_proto::units::{deadline_for, ByteSize, Millis};
use azlin_wire::bad::Bad;
use azlin_wire::body::BodyLength;
use azlin_wire::open::End;
use azlin_wire::question::{room, Question};
use azlin_wire::refuse::{Refusal, UnsupportedVerb};
use bytes::Bytes;
use noq::{ReadExactError, RecvStream, SendStream, VarInt};
use tokio::time::{timeout, Instant};

use super::length::Measure;
use super::window::{Transfer, Way, Windows};
use super::Limits;
use crate::s3d::native::between::{Body, Broke, Gone, Out, Start};

/// How often a stream on which nothing moves is looked at.
const LOOK: Duration = Duration::from_secs(1);

/// The number a stream or a connection ends with.
pub(super) fn code(status: Status) -> VarInt {
    VarInt::from_u32(End::of(status).number())
}

/// Why there is no question on a stream.
#[derive(Debug)]
pub(super) enum NoQuestion {
    /// These are not the bytes of one. The client gets this answer.
    Wrong(Refusal),
    Gone(Gone),
}

impl From<Bad> for NoQuestion {
    fn from(bad: Bad) -> NoQuestion {
        NoQuestion::Wrong(bad.into())
    }
}

impl From<FrameError> for NoQuestion {
    fn from(wrong: FrameError) -> NoQuestion {
        match wrong {
            FrameError::UnknownVerb(_) => NoQuestion::Wrong(UnsupportedVerb {}.into()),
            FrameError::Truncated => Bad::CutOff.into(),
            FrameError::ReservedFlags(_) | FrameError::ZeroRttNotAllowed(_) => Bad::Flags.into(),
            FrameError::HeaderTooLong(bytes) => Bad::TooLong {
                bytes: u64::from(bytes),
                most: REQUEST_HEADER_MAX_BYTES,
            }
            .into(),
            // only an answer has a status
            FrameError::UnknownStatus(_) => Bad::NotAllowed { field: "status" }.into(),
        }
    }
}

impl From<ReadExactError> for NoQuestion {
    fn from(error: ReadExactError) -> NoQuestion {
        match error {
            ReadExactError::FinishedEarly(_) => Bad::CutOff.into(),
            ReadExactError::ReadError(_) => NoQuestion::Gone(Gone::Left),
        }
    }
}

/// Reads the first bytes of a question and its header. Of the body it reads nothing, and for a question
/// without one it sees that nothing follows.
pub(super) async fn read_question(
    from: &mut RecvStream,
    within: Duration,
) -> Result<Question, NoQuestion> {
    let read = async {
        let mut first = [0; REQUEST_PREFIX_BYTES];
        from.read_exact(&mut first).await?;
        let prefix = RequestPrefix::parse(&first)?;
        // the longest header that this verb can have, so the memory for it is small
        let mut header = vec![0; room(&prefix)?];
        from.read_exact(&mut header).await?;
        let question = Question::decode(prefix.verb, &header)?;
        if question.body() == BodyLength::None {
            match from.read_chunk(1).await {
                Ok(None) => {}
                Ok(Some(_)) => return Err(Bad::Body.into()),
                Err(_) => return Err(NoQuestion::Gone(Gone::Left)),
            }
        }
        Ok(question)
    };
    timeout(within, read)
        .await
        // policy: half a question is none, so what did not come within the time is refused
        .unwrap_or(Err(NoQuestion::Gone(Gone::TooSlow)))
}

/// Judges how fast one direction of a stream moves. Only the time counts that the node waited for the
/// client: a disk that is slow does not make the client slow, and neither does an answer in which there is
/// nothing to say for a while. Example: `watch` says 50 bytes every 20 seconds, and the client takes each of
/// them at once.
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

    /// Judges from here on as if the stream began now.
    fn begin_anew(&mut self) {
        *self = Pace {
            meter: Meter::new(*self.meter.budget(), Millis::new(0)),
            waited: Duration::ZERO,
        };
    }

    /// `bytes` moved after the node had waited `this_time` for them.
    fn moved(&mut self, bytes: ByteSize, this_time: Duration) -> Result<(), Gone> {
        self.waited = self.waited.saturating_add(this_time);
        self.meter
            .took(bytes, Millis::from_duration(self.waited))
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
    /// None: a row of documents that goes on for days. It would keep the large window for as long, and there is only
    /// so much of it for all connections.
    windows: Option<Arc<Windows>>,
    way: Way,
    transfer: Option<Transfer>,
}

impl Flow {
    fn new(limits: &Limits, windows: Option<Arc<Windows>>, way: Way) -> Flow {
        Flow {
            pace: Pace::new(limits),
            windows,
            way,
            transfer: None,
        }
    }

    fn moved(&mut self, bytes: ByteSize, this_time: Duration) -> Result<(), Gone> {
        self.pace.moved(bytes, this_time)?;
        match (&self.windows, &self.transfer) {
            (Some(windows), None) if self.pace.meter.carried() >= windows.large() => {
                self.transfer = Some(windows.begin(self.way));
            }
            (Some(_) | None, _) => {}
        }
        Ok(())
    }
}

/// What follows the header of a question, as long as the header says.
#[derive(Debug)]
pub(super) struct Rest {
    stream: RecvStream,
    flow: Flow,
    length: BodyLength,
    measure: Measure,
}

/// Whether what has this length goes on until one of the two sides wants no more.
fn has_no_end(length: BodyLength) -> bool {
    match length {
        BodyLength::None | BodyLength::Exactly(_) | BodyLength::UpTo(_) => false,
        BodyLength::Frames { .. } => true,
    }
}

impl Rest {
    pub(super) fn new(
        stream: RecvStream,
        limits: &Limits,
        windows: Arc<Windows>,
        length: BodyLength,
    ) -> Rest {
        let windows = (!has_no_end(length)).then_some(windows);
        Rest {
            stream,
            flow: Flow::new(limits, windows, Way::ToTheNode),
            length,
            measure: Measure::new(length),
        }
    }

    /// Tells the client to stop sending, with the number of the answer that it gets.
    pub(super) fn stop(mut self, status: Status) {
        // it has ended when the whole body came
        let _ = self.stream.stop(code(status));
    }
}

impl Body for Rest {
    async fn next(&mut self, most: usize) -> Result<Option<Bytes>, Broke> {
        // for a question without a body `read_question` has seen the end
        if self.length == BodyLength::None {
            return Ok(None);
        }
        // Between two documents of a row the client may be silent for as long as it likes, and the connection itself
        // notices when it is gone. In the middle of one it has begun something, and has to go on.
        let may_be_silent = self.measure.owes_nothing();
        let began = Instant::now();
        loop {
            match timeout(LOOK, self.stream.read_chunk(most.max(1))).await {
                Ok(Ok(Some(piece))) if piece.is_empty() => {}
                Ok(Ok(Some(piece))) => {
                    let size = ByteSize::of_len(piece.len());
                    let waited = if may_be_silent {
                        Duration::ZERO
                    } else {
                        began.elapsed()
                    };
                    self.flow.moved(size, waited).map_err(Broke::Gone)?;
                    // one byte too many is enough: the rest is not read
                    self.measure.piece(&piece).map_err(Broke::Wrong)?;
                    if self.measure.owes_nothing() {
                        self.flow.pace.begin_anew();
                    }
                    return Ok(Some(piece));
                }
                Ok(Ok(None)) => {
                    self.measure.end().map_err(Broke::Wrong)?;
                    return Ok(None);
                }
                // the client took the question back, or the connection is over
                Ok(Err(_)) => return Err(Broke::Gone(Gone::Left)),
                Err(_) if may_be_silent => {}
                Err(_) => {
                    let still = self.flow.pace.still(began.elapsed());
                    still.map_err(Broke::Gone)?;
                }
            }
        }
    }
}

/// How far an answer is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Silent,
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
    status: Status,
}

impl Answer {
    pub(super) fn new(stream: SendStream, limits: &Limits, windows: Arc<Windows>) -> Answer {
        Answer {
            stream,
            flow: Flow::new(limits, Some(windows), Way::ToTheClient),
            stage: Stage::Silent,
            status: Status::RetryAfter,
        }
    }

    /// The question behind this answer has a body of this length. Who sends a row without an end gets one back
    /// (`watch`, `replicate_stream`).
    pub(super) fn belongs_to(&mut self, body: BodyLength) {
        if has_no_end(body) {
            self.flow.windows = None;
        }
    }

    /// What the client was told. `retry_after` as long as it was told nothing: when the program that
    /// should have answered is gone, another try is the only advice.
    pub(super) const fn status(&self) -> Status {
        self.status
    }

    async fn send(&mut self, piece: Bytes) -> Result<(), Gone> {
        let mut one = [piece];
        let mut rest = one.as_mut_slice();
        let mut began = Instant::now();
        while rest.iter().any(|piece| !piece.is_empty()) {
            match timeout(LOOK, self.stream.write_many_chunks(&mut rest)).await {
                Ok(Ok(bytes)) => {
                    let size = ByteSize::of_len(bytes);
                    self.flow.moved(size, began.elapsed())?;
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
    async fn begin(&mut self, start: Start) -> Result<(), Gone> {
        self.stage = Stage::Open;
        self.status = start.status;
        self.send(start.bytes).await
    }

    async fn piece(&mut self, piece: Bytes) -> Result<(), Gone> {
        self.send(piece).await
    }

    async fn left(&mut self) {
        // with an error the connection is over
        let _ = self.stream.stopped().await;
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
        if self.stage != Stage::Whole {
            // an answer that the client has stopped already needs no end
            let _ = self.stream.reset(code(Status::RetryAfter));
        }
    }
}
