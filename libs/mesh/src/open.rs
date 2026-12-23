//! A link for programs that work with tokio, over any stream: TCP, or a stream of QUIC. The proofs, the records and the rules are the ones of
//! [`crate::link`], whose words about what the program does itself hold here too.
//!
//! - [`call`] and [`answer`] do the TLS as well, over a socket.
//! - [`call_on`] and [`answer_on`] prove both sides on a connection that has a TLS 1.3 of its own, and need its exporter ([`crate::proof::EXPORTER`]): QUIC by iroh,
//!   whose TLS must take hybrid key exchange only. [`Open::on`] is one more stream of that connection.
//! - The questions of the crate itself are answered by [`Kept::answer`](crate::kept::Kept::answer) and [`Shelf::answer`](crate::files::Shelf::answer), which read the
//!   disk: `spawn_blocking`. [`fetch`] is the other side of the files.
//! - [`Open::into_stream`] gives the stream to a program that speaks something else on it from then on, HTTP for example. It asks [`Me::member`] for every
//!   request itself, and ends the connection after [`LIFE`](crate::me::LIFE).

use std::{
    future::Future,
    net::{IpAddr, Ipv4Addr},
    sync::Arc,
    time::{Duration, Instant},
};

use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio_rustls::{client, server, TlsAcceptor, TlsConnector};

use crate::{
    fault::{Fault, Odd},
    files::{Came, Getting, NoSource, NotFetched, Source, Step},
    link::turned_away,
    me::{Me, Proven, PROTOCOL},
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

/// Answers a call on `socket`, until `deadline` at the latest.
///
/// # Errors
///
/// As [`crate::link::answer`].
pub async fn answer<S: Stream>(me: &Me, socket: S, deadline: Instant) -> Result<Open<server::TlsStream<S>>, Fault> {
    within(deadline, async {
        let stream = TlsAcceptor::from(Arc::clone(&me.answers)).accept(socket).await?;
        let exporter = exporter_of(stream.get_ref().1)?;
        answer_on(me, stream, &exporter, deadline).await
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

/// The other side of [`call_on`].
///
/// # Errors
///
/// As [`crate::link::answer`].
pub async fn answer_on<S: Stream>(me: &Me, mut stream: S, exporter: &[u8; EXPORTER_BYTES], deadline: Instant) -> Result<Open<S>, Fault> {
    within(deadline, async {
        let (who, own) = me.admit(&receive_proof(&mut stream).await?, exporter)?;
        send(&mut stream, PROOF, &own).await?;
        Ok(Open { stream, who })
    })
    .await
}

/// Fetches pieces of a file from the server of `link` until all are here, or until it is of no use any more. Several servers can give pieces of the same file at the
/// same time, each with its own call. Then [`Getting::finish`].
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
        let (next, step) = tokio::task::spawn_blocking(move || {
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

    /// The stream, for a program that speaks something else on it.
    pub fn into_stream(self) -> S {
        self.stream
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
