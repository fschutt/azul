//! A connection between two members, over iroh.
//!
//! iroh brings the two machines together (QUIC, the local network, a relay that the person named) and encrypts with TLS 1.3, whose key exchange is
//! hybrid and nothing else (`azlin_tls::quic`). Who is at the other end says the proof of `azlin-mesh` on the first stream: a signature of suite 3
//! over the exporter of this very connection, by the keys whose digest the signed list names. The id of iroh is only where to dial.
//!
//! Every question is a stream of its own. It is a record [`Kind::Ask`] with a message of `talk.rs`, the body in records [`Kind::Data`], and
//! [`Kind::End`]. A machine does nothing before the end is there: that is what makes "it never left" true ([`Sent`]). Whether the other side is still a
//! member is looked up for every record, so a machine that was taken out gets and says nothing from that moment on.

use std::{
    io,
    net::SocketAddr,
    time::{Duration, Instant},
};

use azlin_mesh::{
    answer::{Sent, Why},
    me::PROTOCOL,
    open::{self, Open},
    proof::{EXPORTER, EXPORTER_BYTES},
    record::{Kind, Reply, PIECE},
    Id, Me,
};
use iroh::{
    endpoint::{Connection, ConnectionError, RecvStream, SendStream, VarInt},
    Endpoint, EndpointId,
};

use super::{
    endpoint,
    limits::*,
    talk::{Ask, Said},
};

/// One stream, both ways.
pub type Duplex = tokio::io::Join<RecvStream, SendStream>;

/// The close code for a machine that is no member (any more).
pub const NOT_A_MEMBER: u32 = 2;
/// The close code for a machine that comes when all places are taken.
pub const BUSY: u32 = 3;
/// The close code for a member that left: it is out of the list, so no record goes to it any more, and this is the answer.
pub const LEFT: u32 = 4;
/// The close code at the end of a talk.
const DONE: u32 = 0;

/// The time for the proofs of both sides, and for one record of a talk to get going.
const PROOF_TIME: Duration = Duration::from_secs(10);
const RECORD_TIME: Duration = Duration::from_secs(60);

/// The first byte of a piece of a log: the bytes as they are, or compressed with zstd.
const PLAIN: u8 = 0;
const PACKED: u8 = 1;
/// The most bytes of a log in one record. The receiver makes room for so many and no more.
pub const LOG_PIECE: usize = 128 << 10;

/// A question that got no answer that can be read.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoAnswer {
    /// Whether the other machine can have got the question whole.
    pub sent: Sent,
    pub why: Why,
}

impl NoAnswer {
    pub(super) fn never(code: &str, why: impl ToString) -> NoAnswer {
        NoAnswer { sent: Sent::No, why: Why::new(code, why.to_string()) }
    }

    fn maybe(code: &str, why: impl ToString) -> NoAnswer {
        NoAnswer { sent: Sent::Maybe, why: Why::new(code, why.to_string()) }
    }
}

impl std::fmt::Display for NoAnswer {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.why.fmt(out)
    }
}

impl From<NoAnswer> for String {
    fn from(none: NoAnswer) -> String {
        none.why.text
    }
}

fn exporter_of(conn: &Connection) -> io::Result<[u8; EXPORTER_BYTES]> {
    let mut bytes = [0u8; EXPORTER_BYTES];
    conn.export_keying_material(&mut bytes, EXPORTER, &[]).map_err(|_| io::Error::other("the connection gives no exporter"))?;
    Ok(bytes)
}

/// A connection whose two ends have proved who they are.
#[derive(Clone, Debug)]
pub struct Link {
    pub conn: Connection,
    /// Who is there. Every stream of the connection gets it from here.
    proven: std::sync::Arc<Open<()>>,
    own: Id,
}

impl Link {
    /// Calls the member `wanted`, which iroh dials at `dial`; `hints` are addresses it was seen at.
    pub async fn call(from: &Endpoint, me: &Me, network: &str, wanted: &Id, dial: EndpointId, hints: &[SocketAddr]) -> Result<Link, NoAnswer> {
        let conn = endpoint::connect(from, dial, hints, PROTOCOL).await.map_err(|why| NoAnswer::never("not-reached", why))?;
        let proving = async {
            let (send, recv) = conn.open_bi().await.map_err(io::Error::other)?;
            open::call_on(me, tokio::io::join(recv, send), &exporter_of(&conn)?, network, wanted, Instant::now() + PROOF_TIME).await
        };
        match proving.await {
            Ok(open) => Ok(Link { proven: std::sync::Arc::new(open.on(())), conn, own: *me.id() }),
            Err(error) => {
                let none = broke_off(&conn, Sent::No, "not-proven", error);
                conn.close(VarInt::from_u32(DONE), b"no proof");
                Err(none)
            }
        }
    }

    /// The other side of [`Link::call`]. A caller that is no member is told so by the close of the connection.
    pub async fn answer(conn: Connection, me: &Me) -> io::Result<Link> {
        let proving = async {
            let (send, recv) = tokio::time::timeout(PROOF_TIME, conn.accept_bi()).await.map_err(|_| io::Error::from(io::ErrorKind::TimedOut))?.map_err(io::Error::other)?;
            open::answer_on(me, tokio::io::join(recv, send), &exporter_of(&conn)?, Instant::now() + PROOF_TIME).await
        };
        match proving.await {
            Ok(open) => Ok(Link { proven: std::sync::Arc::new(open.on(())), conn, own: *me.id() }),
            Err(error) => {
                conn.close(VarInt::from_u32(NOT_A_MEMBER), b"not a member");
                Err(error)
            }
        }
    }

    /// The member at the other end.
    pub fn peer(&self) -> &Id {
        self.proven.peer()
    }

    /// This machine.
    pub const fn own(&self) -> &Id {
        &self.own
    }

    pub fn network(&self) -> &str {
        self.proven.network()
    }

    /// Whether another connection is to be made before the next question.
    pub fn is_due(&self) -> bool {
        self.proven.is_due() || self.is_gone()
    }

    pub fn is_gone(&self) -> bool {
        self.conn.close_reason().is_some()
    }

    /// Whether the other machine ended the connection with [`LEFT`].
    pub fn ended_as_left(&self) -> bool {
        closed_with(&self.conn) == Some(LEFT)
    }

    pub fn close(&self) {
        self.conn.close(VarInt::from_u32(DONE), b"done");
    }

    /// A stream for a question of this machine.
    pub async fn talk(&self) -> Result<Talk, NoAnswer> {
        let (send, recv) = self.conn.open_bi().await.map_err(|error| broke_off(&self.conn, Sent::No, "not-reached", error))?;
        Ok(Talk { open: self.proven.on(tokio::io::join(recv, send)), conn: self.conn.clone() })
    }

    /// The next question of the other machine.
    pub async fn next(&self) -> Result<Talk, ConnectionError> {
        let (send, recv) = self.conn.accept_bi().await?;
        Ok(Talk { open: self.proven.on(tokio::io::join(recv, send)), conn: self.conn.clone() })
    }

    /// Puts a question and takes the whole answer: its message and its body, which has at most `most` bytes.
    pub async fn ask(&self, ask: &Ask, body: &[u8], most: usize, wait: Duration) -> Result<(Said, Vec<u8>), NoAnswer> {
        let mut talk = self.talk().await?;
        talk.put(ask, body).await?;
        talk.whole(most, wait).await
    }

    /// Puts one of the questions of `azlin-mesh` itself.
    pub async fn ask_mesh(&self, question: &[u8], most: usize, wait: Duration) -> Result<Reply, NoAnswer> {
        let mut talk = self.talk().await?;
        talk.open.ask(question, most, wait).await.map_err(|error| broke_off(&self.conn, Sent::Maybe, "no-answer", error))
    }
}

/// Why there is no answer: the words of the other side when it closed the connection, else what went wrong here.
fn broke_off(conn: &Connection, sent: Sent, code: &str, why: impl ToString) -> NoAnswer {
    match closed_with(conn) {
        Some(NOT_A_MEMBER) => NoAnswer { sent, why: Why::new("not-a-member", "it does not have this machine in its list of members") },
        // a machine without a free place reads no question
        Some(BUSY) => NoAnswer::never("busy", "all its places are taken now"),
        Some(_) | None => NoAnswer { sent, why: Why::new(code, why.to_string()) },
    }
}

/// The code with which the other side closed the connection.
fn closed_with(conn: &Connection) -> Option<u32> {
    match conn.close_reason()? {
        ConnectionError::ApplicationClosed(closed) => u32::try_from(closed.error_code.into_inner()).ok(),
        _ => None,
    }
}

/// What a stream brought.
#[derive(Debug)]
pub enum Heard {
    Said(Said),
    Bytes(Vec<u8>),
    End,
}

/// A question that came.
#[derive(Debug)]
pub enum Question {
    /// One of `azlin-mesh`: its words.
    Mesh(Vec<u8>),
    Ask(Ask, Vec<u8>),
}

/// One question and its answer.
#[derive(Debug)]
pub struct Talk {
    open: Open<Duplex>,
    /// It knows why the connection ended.
    conn: Connection,
}

fn soon() -> Instant {
    Instant::now() + RECORD_TIME
}

impl Talk {
    /// The stream with its proof, for the files of `azlin-mesh` ([`open::fetch`]).
    pub const fn open(&mut self) -> &mut Open<Duplex> {
        &mut self.open
    }

    /// Sends a question whole. Until its last record nobody acts on it; from then on it may have come.
    pub async fn put(&mut self, ask: &Ask, body: &[u8]) -> Result<(), NoAnswer> {
        let words = serde_json::to_vec(ask).map_err(|error| NoAnswer::never("not-written", error))?;
        let mut sent = self.open.send(Kind::Ask, &words, soon()).await;
        for piece in body.chunks(PIECE) {
            if sent.is_ok() {
                sent = self.open.send(Kind::Data, piece, soon()).await;
            }
        }
        sent.map_err(|error| broke_off(&self.conn, Sent::No, "not-sent", error))?;
        self.open.send(Kind::End, &[], soon()).await.map_err(|error| broke_off(&self.conn, Sent::Maybe, "not-sent-whole", error))
    }

    /// The next question of this stream, which begins within `wait`, with its body of at most `most` bytes.
    pub async fn question(&mut self, most: usize, wait: Duration) -> io::Result<Question> {
        let words = self.open.question(Instant::now() + wait).await?;
        if words.starts_with(b"mesh-") {
            return Ok(Question::Mesh(words));
        }
        let ask = serde_json::from_slice(&words).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, format!("a question that cannot be read: {error}")))?;
        let mut body = Vec::new();
        loop {
            match self.open.receive(soon()).await? {
                (Kind::Data, piece) if body.len() + piece.len() <= most => body.extend_from_slice(&piece),
                (Kind::Data, _) => return Err(io::Error::new(io::ErrorKind::InvalidData, format!("a question of more than {most} bytes"))),
                (Kind::End, _) => return Ok(Question::Ask(ask, body)),
                (Kind::Ask | Kind::Reply, _) => return Err(io::Error::new(io::ErrorKind::InvalidData, "a question that is not written as one")),
            }
        }
    }

    /// Sends a message of the answer. More can follow, until [`Talk::end`].
    pub async fn say(&mut self, said: &Said) -> io::Result<()> {
        let words = serde_json::to_vec(said).map_err(io::Error::other)?;
        self.open.send(Kind::Reply, &words, soon()).await
    }

    /// Sends bytes that belong to the message before them.
    pub async fn bytes(&mut self, bytes: &[u8]) -> io::Result<()> {
        for piece in bytes.chunks(PIECE) {
            self.open.send(Kind::Data, piece, soon()).await?;
        }
        Ok(())
    }

    /// Ends the answer.
    pub async fn end(&mut self) -> io::Result<()> {
        self.open.send(Kind::End, &[], soon()).await
    }

    /// The whole answer in one go.
    pub async fn reply(&mut self, said: &Said, body: &[u8]) -> io::Result<()> {
        self.say(said).await?;
        self.bytes(body).await?;
        self.end().await
    }

    /// Answers a question of `azlin-mesh` in its own way.
    pub async fn reply_mesh(&mut self, first: &str, body: &[u8]) -> io::Result<()> {
        self.open.reply(first.as_bytes(), body, &[], soon()).await
    }

    /// Sends a piece of a log, compressed where that makes it smaller and `pack` says so.
    pub async fn log(&mut self, bytes: &[u8], pack: bool) -> io::Result<()> {
        for piece in bytes.chunks(LOG_PIECE) {
            self.open.send(Kind::Data, &packed(piece, pack), soon()).await?;
        }
        Ok(())
    }

    /// The next record of the answer, within `wait`: a machine that stays silent for longer has stopped.
    pub async fn hear(&mut self, wait: Duration) -> Result<Heard, NoAnswer> {
        match self.open.receive(Instant::now() + wait).await {
            Ok((Kind::Reply, words)) => serde_json::from_slice(&words).map(Heard::Said).map_err(|error| NoAnswer::maybe("not-readable", format!("an answer that cannot be read: {error}"))),
            Ok((Kind::Data, bytes)) => Ok(Heard::Bytes(bytes)),
            Ok((Kind::End, _)) => Ok(Heard::End),
            Ok((Kind::Ask, _)) => Err(NoAnswer::maybe("not-readable", "a question where an answer was expected")),
            Err(error) if error.kind() == io::ErrorKind::TimedOut => Err(NoAnswer::maybe("silent", format!("it was silent for {} seconds", wait.as_secs()))),
            Err(error) => Err(broke_off(&self.conn, Sent::Maybe, "broke-off", error)),
        }
    }

    /// One message and its body, until the end of the answer.
    pub async fn whole(&mut self, most: usize, wait: Duration) -> Result<(Said, Vec<u8>), NoAnswer> {
        let until = Instant::now() + wait;
        let (mut first, mut body) = (None, Vec::new());
        loop {
            match (self.hear(until.saturating_duration_since(Instant::now())).await?, &first) {
                (Heard::Said(said), None) => first = Some(said),
                (Heard::Bytes(piece), Some(_)) if body.len() + piece.len() <= most => body.extend_from_slice(&piece),
                (Heard::Bytes(_), Some(_)) => return Err(NoAnswer::maybe("too-long", format!("an answer of more than {most} bytes"))),
                (Heard::End, Some(_)) => break,
                (Heard::Said(_), Some(_)) | (Heard::Bytes(_) | Heard::End, None) => return Err(NoAnswer::maybe("not-readable", "an answer that is not written as one")),
            }
        }
        first.map(|said| (said, body)).ok_or_else(|| NoAnswer::maybe("not-readable", "an answer without a message"))
    }

    /// Waits until the other side closes the stream: it is done with what it asked for, or gone. At most `most`.
    pub async fn until_closed(&mut self, most: Duration) {
        let until = Instant::now() + most;
        while self.open.receive(until).await.is_ok() {}
    }

    /// Waits until the other side has read everything, or is gone.
    pub async fn read_by_the_other(self, wait: Duration) {
        let (_, mut send) = self.open.into_stream().into_inner();
        // Both ends of this are fine: a stream that is finished already, and a machine that went away with what it wanted.
        if send.finish().is_ok() {
            // drop: whether the other side read it to the end changes nothing here
            let _ = tokio::time::timeout(wait, send.stopped()).await;
        }
    }
}

/// A piece of a log as it goes.
pub fn packed(piece: &[u8], pack: bool) -> Vec<u8> {
    let small = if pack { zstd::bulk::compress(piece, 3).ok().filter(|small| small.len() < piece.len()) } else { None };
    let (mark, bytes) = small.as_deref().map_or((PLAIN, piece), |small| (PACKED, small));
    let mut out = Vec::with_capacity(bytes.len() + 1);
    out.push(mark);
    out.extend_from_slice(bytes);
    out
}

/// A piece of a log as it was. More than [`LOG_PIECE`] bytes are refused before they are written.
pub fn unpacked(piece: &[u8]) -> Result<Vec<u8>, String> {
    match piece.split_first() {
        Some((&PLAIN, bytes)) if bytes.len() <= LOG_PIECE => Ok(bytes.to_vec()),
        Some((&PACKED, bytes)) => zstd::bulk::decompress(bytes, LOG_PIECE).map_err(|error| format!("a compressed piece of the log: {error}")),
        Some(_) | None => Err("a piece of the log that this azci does not know".to_string()),
    }
}

#[cfg(test)]
#[path = "link_test.rs"]
mod tests;
