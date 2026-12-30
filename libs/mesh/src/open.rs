//! A link for programs that work with tokio, over any stream: TCP, or a stream of QUIC. The proofs, the records and the rules are the ones of
//! [`crate::link`], whose words about what the program does itself hold here too.
//!
//! - [`call`] and [`answer`] do the TLS as well, over a socket.
//! - [`call_on`] and [`answer_on`] prove both sides on a connection that has a TLS 1.3 of its own, and need its exporter ([`crate::proof::EXPORTER`]): QUIC by iroh,
//!   whose TLS must take hybrid key exchange only. [`Open::on`] is one more stream of that connection.
//! - A program that starts asks the other servers first ([`begin`]). What comes of it opens the [`Door`](crate::door::Door), without which nothing is answered.
//! - [`compare`] is the question about the list, with everything that follows from its answer.
//! - The questions of the crate itself are answered by [`Kept::answer`](crate::kept::Kept::answer) and [`Shelf::answer`](crate::files::Shelf::answer), which read the
//!   disk: `spawn_blocking`. [`fetch`] is the other side of the files.
//! - [`Open::into_stream`] gives the stream to a program that speaks something else on it from then on, HTTP for example. It stays a link of a member: a [`Watched`]
//!   stream reads and writes nothing for a server that was taken out, and has an end.

use std::{
    future::Future,
    io::{self, IoSlice},
    net::{IpAddr, Ipv4Addr},
    pin::Pin,
    sync::Arc,
    task::{ready, Context, Poll},
    time::{Duration, Instant},
};

use rustls::pki_types::ServerName;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf},
    task::{spawn_blocking, JoinSet},
    time::Sleep,
};
use tokio_rustls::{client, server, TlsAcceptor, TlsConnector};

use crate::{
    door::{Begun, Place, BEGIN_TIME},
    fault::{Fault, Odd},
    files::{Came, Getting, NoSource, NotFetched, Source, Step},
    kept::{news_of_both, Kept, Next, NotCompared},
    link::turned_away,
    list::{News, Server},
    me::{Me, Proven, LIFE, PROTOCOL},
    peer::Failed,
    proof::{self, EXPORTER, EXPORTER_BYTES},
    record::{head, read_head, Gathered, Kind, Reply, HEAD, MOST_RECORD, PIECE, PROOF},
    Id,
};

/// What a link runs on.
pub trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<S: AsyncRead + AsyncWrite + Unpin + Send> Stream for S {}

async fn within<T>(deadline: Instant, run: impl Future<Output = Result<T, Fault>>) -> Result<T, Fault> {
    tokio::time::timeout_at(deadline.into(), run).await.unwrap_or(Err(Fault::Late))
}

async fn send(stream: &mut impl Stream, kind: u8, bytes: &[u8]) -> Result<(), Fault> {
    stream.write_all(&head(kind, bytes.len())?).await?;
    stream.write_all(bytes).await?;
    Ok(stream.flush().await?)
}

async fn receive(stream: &mut impl Stream, most: usize) -> Result<(u8, Vec<u8>), Fault> {
    let mut head = [0u8; HEAD];
    stream.read_exact(&mut head).await?;
    let (kind, length) = read_head(head, most)?;
    let mut bytes = vec![0u8; length];
    stream.read_exact(&mut bytes).await?;
    Ok((kind, bytes))
}

async fn receive_proof(stream: &mut impl Stream) -> Result<Vec<u8>, Fault> {
    match receive(stream, proof::most_bytes()).await? {
        (PROOF, bytes) => Ok(bytes),
        _ => Err(Fault::Odd(Odd::Unsaid)),
    }
}

fn exporter_of<D>(tls: &rustls::ConnectionCommon<D>) -> Result<[u8; EXPORTER_BYTES], Fault> {
    if tls.alpn_protocol() != Some(PROTOCOL) {
        return Err(Fault::OtherVersion);
    }
    Ok(tls.export_keying_material([0u8; EXPORTER_BYTES], EXPORTER, None)?)
}

/// A link that is open: both sides have proved who they are.
pub struct Open<S> {
    stream: S,
    who: Proven,
}

impl<S> std::fmt::Debug for Open<S> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Open").field("network", &self.who.network).field("peer", &self.who.peer).finish_non_exhaustive()
    }
}

/// Opens a link on `socket` to the server `wanted` of `network`, until `deadline` at the latest.
///
/// # Errors
///
/// As [`crate::link::call`].
pub async fn call<S: Stream>(me: &Me, socket: S, network: &str, wanted: &Id, deadline: Instant) -> Result<Open<client::TlsStream<S>>, Fault> {
    me.may_call(network, wanted)?;
    within(deadline, async {
        // No name is sent and none is checked.
        let name = ServerName::IpAddress(IpAddr::V4(Ipv4Addr::LOCALHOST).into());
        let stream = TlsConnector::from(Arc::clone(&me.calls)).connect(name, socket).await?;
        let exporter = exporter_of(stream.get_ref().1)?;
        call_on(me, stream, &exporter, network, wanted, deadline).await
    })
    .await
}

/// Answers a call on `socket`, until the end of `place` at the latest.
///
/// # Errors
///
/// As [`crate::link::answer`].
pub async fn answer<S: Stream>(me: &Me, place: Place, socket: S) -> Result<Open<server::TlsStream<S>>, Fault> {
    within(place.deadline(), async {
        let stream = TlsAcceptor::from(Arc::clone(&me.answers)).accept(socket).await?;
        let exporter = exporter_of(stream.get_ref().1)?;
        answer_on(me, place, stream, &exporter).await
    })
    .await
}

/// Proves both sides on `stream`, the first one of a connection whose TLS 1.3 gave `exporter`.
///
/// # Errors
///
/// As [`crate::link::call`].
pub async fn call_on<S: Stream>(me: &Me, mut stream: S, exporter: &[u8; EXPORTER_BYTES], network: &str, wanted: &Id, deadline: Instant) -> Result<Open<S>, Fault> {
    me.may_call(network, wanted)?;
    within(deadline, async {
        send(&mut stream, PROOF, &me.call(network, wanted, exporter)?).await?;
        let who = me.meet(&receive_proof(&mut stream).await.map_err(turned_away)?, network, wanted, exporter)?;
        Ok(Open { stream, who })
    })
    .await
}

/// The other side of [`call_on`]. `place` is from before the TLS of the connection.
///
/// # Errors
///
/// As [`crate::link::answer`].
pub async fn answer_on<S: Stream>(me: &Me, place: Place, mut stream: S, exporter: &[u8; EXPORTER_BYTES]) -> Result<Open<S>, Fault> {
    within(place.deadline(), async {
        let (who, own) = me.admit(&receive_proof(&mut stream).await?, exporter)?;
        send(&mut stream, PROOF, &own).await?;
        place.proved(&who.network, &who.peer);
        Ok(Open { stream, who })
    })
    .await
}

/// Asks the server `other` which list it has, takes a newer one, and gives it the one that is here when it is behind. `ask` puts one question to that server and
/// reads the answer, whose body has at most [`crate::kept::MOST_ANSWER`] bytes. The program does it with every server now and then.
///
/// # Errors
///
/// Why this server does not know which list the other one has.
pub async fn compare<A>(kept: &Arc<Kept>, other: &Id, mut ask: impl FnMut(Vec<u8>) -> A) -> Result<News, Arc<NotCompared>>
where
    A: Future<Output = Result<Reply, Failed>>,
{
    let ended = |_| Arc::new(NotCompared::Ended);
    let take = |answer| {
        let (kept, other) = (Arc::clone(kept), *other);
        spawn_blocking(move || kept.take(&other, answer))
    };
    let asks = Arc::clone(kept);
    let question = spawn_blocking(move || asks.question()).await.map_err(ended)?;
    let first = take(ask(question).await).await.map_err(ended)??;
    match first.next {
        Next::Nothing => Ok(first.news),
        Next::Ask(more) => news_of_both(first.news, take(ask(more).await).await.unwrap_or_else(|_| Err(Arc::new(NotCompared::Ended)))),
    }
}

/// The start of a program: asks every other server of the list for a newer one, for at most [`BEGIN_TIME`], before anybody is answered; `own` is this server.
/// `ask` puts one question to one server ([`compare`]).
pub async fn begin<A>(kept: &Arc<Kept>, own: &Id, ask: impl Fn(&Server, Vec<u8>) -> A + Clone + Send + 'static) -> Begun
where
    A: Future<Output = Result<Reply, Failed>> + Send + 'static,
{
    let looks = Arc::clone(kept);
    // Without its list it asks nobody, and lets nobody in.
    let servers = spawn_blocking(move || looks.held().known().map(|known| known.list().servers.clone()).unwrap_or_default()).await.unwrap_or_default();
    let mut asked = JoinSet::new();
    for server in servers.into_iter().filter(|server| server.id != *own) {
        let (kept, ask) = (Arc::clone(kept), ask.clone());
        let id = server.id;
        asked.spawn(async move { compare(&kept, &id, move |words| ask(&server, words)).await.is_ok() });
    }
    let (count, mut answered, end) = (asked.len(), 0, tokio::time::Instant::now() + BEGIN_TIME);
    while let Ok(Some(ended)) = tokio::time::timeout_at(end, asked.join_next()).await {
        answered += usize::from(ended.is_ok_and(|is_answered| is_answered));
    }
    Begun::with(kept, count, answered)
}

/// Fetches pieces of a file from the server of `link` until all are here, or until it is of no use any more. Several servers can give pieces of the same file at the
/// same time, each with its own call. Then [`Getting::finish`]. There is no limit for the size here: the caller looks at the size in the sheet before it begins with
/// [`Getting::new`].
///
/// # Errors
///
/// Why this server gives no more, or the disk.
pub async fn fetch<S: Stream>(link: &mut Open<S>, getting: &Arc<Getting>, deadline: Instant) -> Result<(), NotFetched> {
    let name = link.peer().to_string();
    let leave = |why: NoSource| NotFetched::From(vec![(name.clone(), why)]);
    let mut source = Source::new(Arc::clone(getting));
    let mut came = Came::Nothing;
    loop {
        // It reads and writes the disk.
        let (next, step) = spawn_blocking(move || {
            let step = source.next(came);
            (source, step)
        })
        .await
        .map_err(|_| leave(NoSource::Ended))?;
        source = next;
        let step = step.map_err(|error| getting.disk(error))?;
        let left = deadline.checked_duration_since(Instant::now()).ok_or_else(|| leave(NoSource::Late))?;
        came = match step {
            Step::Ask(words) => match link.ask(&words, Step::MOST, left).await {
                Ok(reply) => Came::Reply(reply),
                Err(fault) => Came::Failed(Failed::NoAnswer(fault)),
            },
            Step::Wait(rest) => {
                tokio::time::sleep(rest.min(left)).await;
                Came::Nothing
            }
            Step::Whole => return Ok(()),
            Step::Leave(why) => return Err(leave(why)),
        };
    }
}

impl<S> Open<S> {
    /// The server on the other side.
    #[must_use]
    pub const fn peer(&self) -> &Id {
        &self.who.peer
    }

    #[must_use]
    pub fn network(&self) -> &str {
        &self.who.network
    }

    /// Whether it is time for a new connection: the caller looks before each question.
    #[must_use]
    pub fn is_due(&self) -> bool {
        self.who.is_due()
    }

    /// Another stream of the same connection: who is there was proved on this one.
    pub fn on<T>(&self, stream: T) -> Open<T> {
        Open { stream, who: self.who.clone() }
    }

    /// The stream, for a program that speaks something else on it. To be called in a runtime of tokio.
    pub fn into_stream(self) -> Watched<S> {
        Watched { stream: self.stream, who: self.who, look: Box::pin(tokio::time::sleep(LOOK)) }
    }
}

/// How often a stream that waits looks whether its server is still a member.
const LOOK: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 5_000 });
/// How long a [`Watched`] stream lives. A program closes it in good order before that, when [`Watched::is_due`] says so and no request runs.
pub const LONGEST: Duration = Duration::from_secs(LIFE.as_secs() + 600);

/// The stream of a link on which a program speaks something of its own. It looks itself whether the server on the other side is still a member: once that one is
/// taken out, not a byte comes in or goes out, and a stream on which nothing happens ends within 5 seconds. After [`LONGEST`] it ends in any case.
pub struct Watched<S> {
    stream: S,
    who: Proven,
    look: Pin<Box<Sleep>>,
}

impl<S> std::fmt::Debug for Watched<S> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Watched").field("network", &self.who.network).field("peer", &self.who.peer).finish_non_exhaustive()
    }
}

impl<S> Watched<S> {
    /// The server on the other side.
    #[must_use]
    pub const fn peer(&self) -> &Id {
        &self.who.peer
    }

    #[must_use]
    pub fn network(&self) -> &str {
        &self.who.network
    }

    /// Whether it is time for a new connection: no new request belongs on this one.
    #[must_use]
    pub fn is_due(&self) -> bool {
        self.who.is_due()
    }

    fn allows(&self) -> io::Result<()> {
        if self.who.since.elapsed() >= LONGEST {
            return Err(Fault::TooOld.into());
        }
        Ok(self.who.allows(Kind::Data)?)
    }
}

impl<S: Stream> AsyncRead for Watched<S> {
    fn poll_read(mut self: Pin<&mut Self>, context: &mut Context<'_>, into: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let this = &mut *self;
        while this.look.as_mut().poll(context).is_ready() {
            this.allows()?;
            this.look.as_mut().reset(tokio::time::Instant::now() + LOOK);
        }
        let before = into.filled().len();
        ready!(Pin::new(&mut this.stream).poll_read(context, into))?;
        // It may have waited for these bytes, and the server was taken out meanwhile. Nothing of them stays with the program.
        if let Err(error) = this.allows() {
            into.filled_mut()[before..].fill(0);
            into.set_filled(before);
            return Poll::Ready(Err(error));
        }
        Poll::Ready(Ok(()))
    }
}

impl<S: Stream> AsyncWrite for Watched<S> {
    fn poll_write(mut self: Pin<&mut Self>, context: &mut Context<'_>, bytes: &[u8]) -> Poll<io::Result<usize>> {
        self.allows()?;
        Pin::new(&mut self.stream).poll_write(context, bytes)
    }

    fn poll_write_vectored(mut self: Pin<&mut Self>, context: &mut Context<'_>, bytes: &[IoSlice<'_>]) -> Poll<io::Result<usize>> {
        self.allows()?;
        Pin::new(&mut self.stream).poll_write_vectored(context, bytes)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(context)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(context)
    }
}

impl<S: Stream> Open<S> {
    /// As [`crate::link::Link::send`].
    ///
    /// # Errors
    ///
    /// The same.
    pub async fn send(&mut self, kind: Kind, bytes: &[u8], deadline: Instant) -> Result<(), Fault> {
        let allowed = self.who.allows(kind);
        self.who.note(allowed)?;
        // Until it is sent whole; a dropped call stops in the middle of a record.
        self.who.is_broken = true;
        within(deadline, send(&mut self.stream, kind.byte(), bytes)).await?;
        self.who.is_broken = false;
        Ok(())
    }

    /// As [`crate::link::Link::receive`]. A call that is dropped before its end leaves the link of no use.
    ///
    /// # Errors
    ///
    /// The same.
    pub async fn receive(&mut self, deadline: Instant) -> Result<(Kind, Vec<u8>), Fault> {
        if self.who.is_broken {
            return Err(Fault::Broken);
        }
        // Until it is read whole; a dropped call stops in the middle of a record.
        self.who.is_broken = true;
        let (kind, bytes) = within(deadline, receive(&mut self.stream, MOST_RECORD)).await?;
        let kind = Kind::of(kind).ok_or(Fault::Odd(Odd::Kind))?;
        self.who.is_broken = false;
        let allowed = self.who.allows(kind);
        self.who.note(allowed).map(|()| (kind, bytes))
    }

    /// As [`crate::link::Link::question`].
    ///
    /// # Errors
    ///
    /// The same.
    pub async fn question(&mut self, deadline: Instant) -> Result<Vec<u8>, Fault> {
        let (kind, question) = self.receive(deadline).await?;
        self.who.note(if kind == Kind::Ask { Ok(question) } else { Err(Fault::Odd(Odd::NoQuestion)) })
    }

    /// As [`crate::link::Link::reply`].
    ///
    /// # Errors
    ///
    /// The same.
    pub async fn reply(&mut self, first: &[u8], body: &[u8], end: &[u8], deadline: Instant) -> Result<(), Fault> {
        self.send(Kind::Reply, first, deadline).await?;
        for piece in body.chunks(PIECE) {
            self.send(Kind::Data, piece, deadline).await?;
        }
        self.send(Kind::End, end, deadline).await
    }

    /// As [`crate::link::Link::ask`]; the whole answer comes within `wait`.
    ///
    /// # Errors
    ///
    /// The same.
    pub async fn ask(&mut self, words: &[u8], most: usize, wait: Duration) -> Result<Reply, Fault> {
        let deadline = Instant::now() + wait;
        self.send(Kind::Ask, words, deadline).await?;
        let mut gathered = Gathered::new(most);
        loop {
            let (kind, bytes) = self.receive(deadline).await?;
            let next = gathered.take(kind, bytes);
            if let Some(answer) = self.who.note(next)? {
                return Ok(answer);
            }
        }
    }
}

#[cfg(test)]
#[path = "open_test.rs"]
mod tests;
