//! One connection to one node.
//!
//! It has three states, and they are three types:
//!
//! 1. [`Unproven`]: the encryption stands, and who is on the other side is not known. This type has
//!    no function that sends anything. It waits for the proof of the node on the one stream that the
//!    node may open, and checks it against the id that the caller was looking for.
//! 2. [`Proven`]: it is the node. The one thing that it takes is a `hello`: who we are.
//! 3. [`Link`]: the node has let us in. Each question has a stream of its own.
//!
//! So whoever answers at the address with another key learns that some device called, and nothing
//! more: no verb, no account, no credential.

use std::{
    ops::Deref,
    sync::{Arc, Mutex, MutexGuard, Weak},
    time::{Duration, Instant},
};

use azlin_contract::native::{ResponsePrefix, RESPONSE_PREFIX_BYTES};
use azlin_mesh::proof::{self, Claim, NoProof, NotWanted, CLIENT_EXPORTER, EXPORTER_BYTES};
use azlin_wire::{
    body::{Body, BodyLength},
    claimed::Claimed,
    frame::{room, FRAME_PREFIX_BYTES},
    question::{Answer, Answered, Ask},
    refuse::Refusal,
    verbs::{Hello, HelloAnswer},
};
use bytes::Bytes;
use noq::{
    Connecting, Connection, ReadError, ReadExactError, ReadToEndError, RecvStream, SendStream,
    VarInt, WriteError,
};

use crate::{
    fault::{Lost, NoLink},
    node::NodeId,
    tasks::Tasks,
    turns::held,
};

/// The value that only the two ends of one connection know.
pub(crate) type Exporter = [u8; EXPORTER_BYTES];

/// Closes a connection without a reason. To a stranger the reason would tell what this device was
/// looking for, and a node needs none.
fn close(connection: &Connection) {
    connection.close(VarInt::from_u32(0), b"");
}

/// A connection on which nobody has said who he is.
pub(crate) struct Unproven {
    connection: Connection,
}

impl Unproven {
    /// Does the handshake with whoever is at the address.
    pub(crate) async fn after(connecting: Connecting) -> Result<Unproven, NoLink> {
        Ok(Unproven {
            connection: connecting.await?,
        })
    }

    /// Waits for the proof, and checks that this is the node `wanted`. The caller limits the time.
    pub(crate) async fn prove(self, wanted: &NodeId, tasks: &Tasks) -> Result<Proven, NoLink> {
        match self.proven(*wanted, tasks).await {
            Ok(exporter) => Ok(Proven {
                connection: self.connection,
                exporter,
            }),
            Err(why) => {
                close(&self.connection);
                Err(why)
            }
        }
    }

    async fn proven(&self, wanted: NodeId, tasks: &Tasks) -> Result<Exporter, NoLink> {
        let mut exporter = [0u8; EXPORTER_BYTES];
        self.connection
            .export_keying_material(&mut exporter, CLIENT_EXPORTER, &[])
            .map_err(|_| NoLink::NoProof(NoProof::NotSigned))?;
        let mut stream = self.connection.accept_uni().await?;
        let bytes = match stream.read_to_end(proof::most_bytes()).await {
            Ok(bytes) => bytes,
            Err(ReadToEndError::TooLong) => return Err(NoLink::NoProof(NoProof::Malformed)),
            Err(ReadToEndError::Read(ReadError::ConnectionLost(error))) => return Err(error.into()),
            Err(ReadToEndError::Read(
                ReadError::Reset(_) | ReadError::ClosedStream | ReadError::ZeroRttRejected,
            )) => return Err(NoLink::Ended),
        };
        let checked = tasks.blocking(move || check(&bytes, &wanted, &exporter));
        checked.await.map_err(|_| NoLink::Ended)??;
        Ok(exporter)
    }
}

/// Whether `proof` is the proof of the node `wanted` for the connection with this `exporter`.
fn check(proof: &[u8], wanted: &NodeId, exporter: &Exporter) -> Result<(), NoLink> {
    let claim = Claim::read(proof).map_err(|why| match why {
        NoProof::OtherForm => NoLink::OtherVersion,
        NoProof::Malformed | NoProof::OtherKind(_) | NoProof::NotSigned => NoLink::NoProof(why),
    })?;
    claim
        .check_for_client(wanted, exporter)
        .map_err(|why| match why {
            NotWanted::OtherServer => NoLink::OtherNode,
            NotWanted::NoProof(why) => NoLink::NoProof(why),
        })
}

/// A connection to a node that has proved which one it is, and that does not know us yet.
pub(crate) struct Proven {
    connection: Connection,
    exporter: Exporter,
}

impl Proven {
    /// The value to sign, for a device that says who it is on this connection.
    pub(crate) const fn exporter(&self) -> &Exporter {
        &self.exporter
    }

    /// Says `hello`. When the node does not let us in, the connection is closed. The bytes are the body of its refusal.
    pub(crate) async fn greet(
        self,
        hello: &Sending<Hello>,
        time: Duration,
    ) -> Result<Link, (NoLink, Vec<u8>)> {
        let why = match exchange(&self.connection, hello, time).await {
            Ok((Ok(node), _)) => {
                return Ok(Link {
                    connection: self.connection,
                    exporter: self.exporter,
                    node,
                    since: Instant::now(),
                    usage: Mutex::new(Usage {
                        running: 0,
                        last: Instant::now(),
                        is_over: false,
                    }),
                });
            }
            Ok((Err(why), body)) => {
                close(&self.connection);
                return Err((NoLink::Refused(why), body));
            }
            Err(Broke::Lost(Lost::Late)) => NoLink::Silent,
            Err(Broke::NotSent | Broke::Lost(_)) => match self.connection.close_reason() {
                Some(reason) => reason.into(),
                None => NoLink::Ended,
            },
        };
        close(&self.connection);
        Err((why, Vec::new()))
    }
}

/// How a link is used, for its end when nobody uses it.
struct Usage {
    running: usize,
    /// When the last question ended.
    last: Instant,
    /// It takes no question any more.
    is_over: bool,
}

/// A connection to a node that has let us in.
pub(crate) struct Link {
    connection: Connection,
    exporter: Exporter,
    /// What the node said about itself at the beginning.
    node: Claimed<HelloAnswer>,
    since: Instant,
    usage: Mutex<Usage>,
}

/// A question, ready to go out.
#[derive(Clone, Debug)]
pub(crate) struct Sending<Q> {
    /// The fixed part and the header.
    start: Bytes,
    body: Bytes,
    /// The most bytes of an answer that is a row of documents: its header names no length.
    rows: u64,
    question: std::marker::PhantomData<fn(Q)>,
}

impl<Q: Ask> Sending<Q> {
    /// None for fields that contradict each other, or a body that does not belong to them.
    pub(crate) fn new(question: Q, body: Bytes) -> Option<Sending<Q>> {
        question.body().fits(body.len() as u64).ok()?;
        Some(Sending {
            start: Bytes::from(question.start().ok()?),
            body,
            rows: 0,
            question: std::marker::PhantomData,
        })
    }

    /// The same question, for an answer that may be a row of documents with at most so many bytes.
    pub(crate) fn with_rows(self, most: u64) -> Sending<Q> {
        Sending { rows: most, ..self }
    }
}

/// Why a question on a link has no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Broke {
    /// It did not leave: the link was gone, or no stream was free in time.
    NotSent,
    /// It left, whole or in part.
    Lost(Lost),
}

/// An answer as it came, with its body. It ended in an ordinary way, so nothing of it is missing.
/// It is the word of the node, the refusal too.
pub(crate) type Reply<A> = (Result<Claimed<A>, Claimed<Refusal>>, Vec<u8>);

impl Link {
    pub(crate) const fn node(&self) -> &Claimed<HelloAnswer> {
        &self.node
    }

    /// The value that only the two ends of this connection know, for a signature that counts on it alone.
    pub(crate) const fn exporter(&self) -> &Exporter {
        &self.exporter
    }

    /// Whether it takes another question.
    pub(crate) fn is_good(&self, life: Duration) -> bool {
        self.connection.close_reason().is_none()
            && !self.usage().is_over
            && self.since.elapsed() < life
    }

    pub(crate) fn close(&self) {
        self.usage().is_over = true;
        close(&self.connection);
    }

    fn usage(&self) -> MutexGuard<'_, Usage> {
        held(&self.usage)
    }

    /// Closes it when nobody has used it for `idle`. Says how long it is until then, or `None` when
    /// it is closed.
    fn close_if_unused(&self, idle: Duration) -> Option<Duration> {
        if self.connection.close_reason().is_some() {
            return None;
        }
        let mut usage = self.usage();
        let unused = if usage.running > 0 {
            Duration::ZERO
        } else {
            usage.last.elapsed()
        };
        let left = idle.saturating_sub(unused);
        if left.is_zero() {
            // Under the same lock that a new question takes, so none begins on a link that ends.
            usage.is_over = true;
            close(&self.connection);
            return None;
        }
        Some(left)
    }

    /// Asks one question and waits for its answer, for at most `time`.
    pub(crate) async fn ask<Q: Ask>(
        &self,
        sending: &Sending<Q>,
        time: Duration,
    ) -> Result<Reply<Q::Answer>, Broke> {
        let _busy = Busy::new(self).ok_or(Broke::NotSent)?;
        exchange(&self.connection, sending, time).await
    }
}

async fn exchange<Q: Ask>(
    connection: &Connection,
    sending: &Sending<Q>,
    time: Duration,
) -> Result<Reply<Q::Answer>, Broke> {
    let end = tokio::time::Instant::now() + time;
    let (send, mut answer) = match tokio::time::timeout_at(end, connection.open_bi()).await {
        Ok(Ok(stream)) => stream,
        Ok(Err(_)) | Err(_) => return Err(Broke::NotSent),
    };
    let mut out = Outgoing {
        stream: send,
        is_whole: false,
    };
    let going = out.send(&sending.start, &sending.body);
    let coming = read::<Q::Answer>(&mut answer, sending.rows);
    let both = async {
        tokio::pin!(going, coming);
        // A node may answer before it has read the whole question, for example that a space is full.
        // Then the rest does not go out.
        tokio::select! {
            biased;
            reply = &mut coming => reply,
            sent = &mut going => {
                sent?;
                coming.await
            }
        }
    };
    match tokio::time::timeout_at(end, both).await {
        Ok(reply) => reply.map_err(Broke::Lost),
        Err(_) => Err(Broke::Lost(Lost::Late)),
    }
}

/// Counts a question on a link from its beginning to its end, whatever the end is.
struct Busy<L: Deref<Target = Link>>(L);

impl<L: Deref<Target = Link>> Busy<L> {
    fn new(link: L) -> Option<Busy<L>> {
        let mut usage = link.usage();
        if usage.is_over {
            return None;
        }
        usage.running += 1;
        drop(usage);
        Some(Busy(link))
    }
}

impl<L: Deref<Target = Link>> Drop for Busy<L> {
    fn drop(&mut self) {
        let mut usage = self.0.usage();
        usage.running = usage.running.saturating_sub(1);
        usage.last = Instant::now();
    }
}

/// The stream of a question on its way out.
///
/// The QUIC library ends a stream in the ordinary way when it is dropped. For a question that was
/// given up in the middle that would be wrong: the node would see a short question and not a cut
/// one. So whatever is not whole is reset.
struct Outgoing {
    stream: SendStream,
    is_whole: bool,
}

impl Outgoing {
    async fn send(&mut self, start: &Bytes, body: &Bytes) -> Result<(), Lost> {
        let sent = async {
            self.stream.write_chunk(start.clone()).await?;
            if body.is_empty() {
                return Ok(());
            }
            self.stream.write_chunk(body.clone()).await
        }
        .await;
        match sent {
            Ok(()) => {
                // drop: it fails only on a stream that the node has stopped, and then its answer is there
                let _ = self.stream.finish();
                self.is_whole = true;
                Ok(())
            }
            // The node has read enough. Its answer says why.
            Err(WriteError::Stopped(_)) => Ok(()),
            Err(
                WriteError::ConnectionLost(_)
                | WriteError::ClosedStream
                | WriteError::ZeroRttRejected,
            ) => Err(Lost::Ended),
        }
    }
}

impl Drop for Outgoing {
    fn drop(&mut self) {
        if !self.is_whole {
            // drop: it fails only on a stream that has ended already
            let _ = self.stream.reset(VarInt::from_u32(0));
        }
    }
}

/// Reads an answer. Each length is compared with the most that this answer can have before memory
/// is taken for it. `rows` is the most for a row of documents, as it is read here to its end.
async fn read<A: Answer>(stream: &mut RecvStream, rows: u64) -> Result<Reply<A>, Lost> {
    let answer = header_of::<A>(stream).await?;
    let body = body_of(stream, answer.body(), rows).await?;
    Ok((answer.done(), body))
}

/// Reads the body of an answer to its end.
async fn body_of(stream: &mut RecvStream, length: BodyLength, rows: u64) -> Result<Vec<u8>, Lost> {
    let most = match length {
        BodyLength::Frames { .. } => rows,
        BodyLength::None | BodyLength::Exactly(_) | BodyLength::UpTo(_) => length.most(),
    };
    let most = usize::try_from(most).map_err(|_| Lost::TooLong)?;
    let body = stream
        .read_to_end(most)
        .await
        .map_err(|error| match error {
            ReadToEndError::TooLong => Lost::TooLong,
            ReadToEndError::Read(error) => lost(&error),
        })?;
    match length {
        // Each document has its own length in front, and whoever reads the row compares them.
        BodyLength::Frames { .. } => {}
        BodyLength::None | BodyLength::Exactly(_) | BodyLength::UpTo(_) => {
            length.fits(body.len() as u64).map_err(|_| Lost::Odd)?;
        }
    }
    Ok(body)
}

/// Reads the header of an answer. The body is still to come.
async fn header_of<A: Answer>(stream: &mut RecvStream) -> Result<Claimed<Answered<A>>, Lost> {
    let mut prefix = [0u8; RESPONSE_PREFIX_BYTES];
    exactly(stream, &mut prefix).await?;
    let prefix = ResponsePrefix::parse(&prefix).map_err(|_| Lost::Odd)?;
    let mut header = vec![0u8; Answered::<A>::room(&prefix).map_err(|_| Lost::Odd)?];
    exactly(stream, &mut header).await?;
    Answered::<A>::decode(prefix.status, &header).map_err(|_| Lost::Odd)
}

/// A question that stays open: both sides go on saying something, one document after the other.
///
/// Whoever waits for the next document may stop waiting at any time, and nothing of it is lost: what has come lies in here.
pub(crate) struct Line {
    out: SendStream,
    /// What this side has said and what has not left yet.
    unsent: Vec<u8>,
    coming: RecvStream,
    /// The beginning of the next document.
    begun: Vec<u8>,
    /// When the other side said something last.
    heard: tokio::time::Instant,
    exporter: Exporter,
    _busy: Busy<Arc<Link>>,
}

/// Why nothing more comes on a [`Line`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LineEnd {
    /// The node has ended it in the ordinary way, after a whole document.
    Ordinary,
    /// It was silent for longer than it had said it would be, or the connection is gone, or it sent something that is no document.
    Broken,
}

impl Link {
    /// Asks a question that stays open. `first` is what this side says at once. A refusal comes with its body.
    pub(crate) async fn line<Q: Ask>(
        self: &Arc<Link>,
        question: &Q,
        first: Vec<u8>,
        time: Duration,
    ) -> Result<Result<(Claimed<Q::Answer>, Line), (Claimed<Refusal>, Vec<u8>)>, Broke> {
        let busy = Busy::new(Arc::clone(self)).ok_or(Broke::NotSent)?;
        let start = question.start().map_err(|_| Broke::NotSent)?;
        let opened = async {
            let opened = self.connection.open_bi().await;
            let (mut out, mut coming) = opened.map_err(|_| Broke::NotSent)?;
            // The node may refuse before it has read the question. Its answer says why.
            let sent = out.write_all(&start).await;
            match sent {
                Ok(()) | Err(WriteError::Stopped(_)) => {}
                Err(
                    WriteError::ConnectionLost(_)
                    | WriteError::ClosedStream
                    | WriteError::ZeroRttRejected,
                ) => return Err(Broke::Lost(Lost::Ended)),
            }
            let said = header_of::<Q::Answer>(&mut coming).await;
            let said = said.map_err(Broke::Lost)?;
            let length = said.body();
            Ok(match said.done() {
                Err(why) => {
                    let body = body_of(&mut coming, length, 0).await;
                    Err((why, body.map_err(Broke::Lost)?))
                }
                Ok(said) => {
                    let line = Line {
                        out,
                        unsent: first,
                        coming,
                        begun: Vec::new(),
                        heard: tokio::time::Instant::now(),
                        exporter: self.exporter,
                        _busy: busy,
                    };
                    Ok((said, line))
                }
            })
        };
        match tokio::time::timeout(time, opened).await {
            Ok(opened) => opened,
            Err(_) => Err(Broke::Lost(Lost::Late)),
        }
    }
}

impl Line {
    pub(crate) const fn exporter(&self) -> &Exporter {
        &self.exporter
    }

    /// Says one more thing. It leaves while [`Line::hear`] waits.
    pub(crate) fn say(&mut self, framed: &[u8]) {
        self.unsent.extend_from_slice(framed);
    }

    /// Waits for the next document of the other side. `silent` is how long it may say nothing.
    pub(crate) async fn hear<D: Body>(&mut self, silent: Duration) -> Result<D, LineEnd> {
        let mut bytes = [0u8; 4096];
        loop {
            if let Some(document) = self.whole::<D>()? {
                return Ok(document);
            }
            let (out, coming) = (&mut self.out, &mut self.coming);
            let unsent = &self.unsent;
            tokio::select! {
                biased;
                sent = out.write(unsent), if !unsent.is_empty() => {
                    let sent = sent.map_err(|_| LineEnd::Broken)?;
                    self.unsent.drain(..sent.min(self.unsent.len()));
                }
                read = tokio::time::timeout_at(self.heard + silent, coming.read(&mut bytes)) => {
                    match read {
                        Ok(Ok(Some(count))) => {
                            self.heard = tokio::time::Instant::now();
                            self.begun.extend(bytes.iter().take(count));
                        }
                        Ok(Ok(None)) if self.begun.is_empty() => return Err(LineEnd::Ordinary),
                        Ok(Ok(None)) | Ok(Err(_)) | Err(_) => return Err(LineEnd::Broken),
                    }
                }
            }
        }
    }

    /// The next document, when all of it has come.
    fn whole<D: Body>(&mut self) -> Result<Option<D>, LineEnd> {
        let Some((prefix, rest)) = self.begun.split_first_chunk::<FRAME_PREFIX_BYTES>() else {
            return Ok(None);
        };
        let length = room::<D>(*prefix).map_err(|_| LineEnd::Broken)?;
        let Some(document) = rest.get(..length) else {
            return Ok(None);
        };
        let document = D::read(document).map_err(|_| LineEnd::Broken)?;
        self.begun.drain(..FRAME_PREFIX_BYTES + length);
        Ok(Some(document))
    }
}

/// Whoever goes away in the middle says so. A stream that ends in the ordinary way would tell the node that this side only has nothing more to
/// say.
impl Drop for Line {
    fn drop(&mut self) {
        // drop: it fails only on a stream that has ended already
        let _ = self.out.reset(VarInt::from_u32(0));
        // drop: the same, for the side of the node
        let _ = self.coming.stop(VarInt::from_u32(0));
    }
}

async fn exactly(stream: &mut RecvStream, into: &mut [u8]) -> Result<(), Lost> {
    stream.read_exact(into).await.map_err(|error| match error {
        ReadExactError::FinishedEarly(_) => Lost::Odd,
        ReadExactError::ReadError(error) => lost(&error),
    })
}

fn lost(error: &ReadError) -> Lost {
    match error {
        ReadError::Reset(_) => Lost::Cut,
        ReadError::ConnectionLost(_) | ReadError::ClosedStream | ReadError::ZeroRttRejected => {
            Lost::Ended
        }
    }
}

/// Closes a link that nobody has used for `idle`, and ends with it. One such task for each link: the
/// packets that keep a connection alive would otherwise go on as long as the program runs.
pub(crate) async fn close_when_unused(link: Weak<Link>, idle: Duration) {
    while let Some(left) = link.upgrade().and_then(|link| link.close_if_unused(idle)) {
        // A link in use has the whole time left, so this wakes no more often than once in `idle`.
        tokio::time::sleep(left.max(Duration::from_millis(10))).await;
    }
}
