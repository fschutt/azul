//! Many streams in one WebSocket: the frames, the credit of each stream, and whose turn it is. No socket, no clock, no thread.
//!
//! One binary message is one frame: a byte of the kind, four bytes of the stream (big endian), the body. Each direction of a stream begins
//! with [`CREDIT`] bytes that the sender may send; the receiver gives more with [`Kind::Window`] when it has used some up. So a stream that
//! nobody reads stops itself and no other one, and what the server holds for a visitor has an upper end. A large answer goes out in pieces of
//! [`TURN`] bytes, one stream after the other, so a small one is never behind it for long.

use std::collections::{BTreeMap, VecDeque};

use serde_json::{json, Value};

use super::ws::{self, Fault};

/// The bytes that each side may send on a new stream before it gets a [`Kind::Window`].
pub const CREDIT: u32 = 65_536;
/// The longest body of a frame.
pub const MOST_BODY: usize = 65_536;
/// The bytes of a frame before its body.
pub const HEAD: usize = 5;
/// The longest text that opens a stream, and the longest token.
pub const MOST_OPEN: usize = 4 * 1024;
/// The bytes of one stream that go out before it is the turn of the next.
pub const TURN: usize = 16 * 1024;
/// The streams of one socket at the same moment.
pub const MOST_STREAMS: usize = 32;
/// The short frames (answers, refusals, credit) that wait for a client that does not read.
const MOST_NOTES: usize = 512;
/// What a piece takes beside its bytes, about.
pub const PIECE: usize = 48;
/// Credit goes back when this much was used.
const GIVE_BACK: u32 = CREDIT / 2;

/// The kinds of frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    Open = 1,
    Opened = 2,
    Data = 3,
    Window = 4,
    End = 5,
    Close = 6,
    Token = 7,
    Hello = 8,
    Leave = 9,
}

/// Why a stream is refused or ends: the code for programs, the sentence for people, and when it makes sense to try again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub code: &'static str,
    pub message: String,
    pub retry_after_s: Option<u64>,
}

impl Refusal {
    #[must_use]
    pub fn new(code: &'static str, message: &str) -> Refusal {
        Refusal { code, message: message.to_string(), retry_after_s: None }
    }

    #[must_use]
    pub fn after(code: &'static str, message: &str, seconds: u64) -> Refusal {
        Refusal { retry_after_s: Some(seconds.max(1)), ..Refusal::new(code, message) }
    }

    #[must_use]
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "error": self.code, "message": self.message });
        if let Some(seconds) = self.retry_after_s {
            out["retry_after"] = json!(seconds);
        }
        out
    }
}

/// What a frame of the page asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    /// A new stream, with the text that says what it is.
    Open { id: u32, text: Vec<u8> },
    Data { id: u32, bytes: Vec<u8> },
    /// No more bytes from the page on this stream.
    End { id: u32 },
    /// The page is done with a stream that is open.
    Close { id: u32 },
    /// The page has room for more bytes of this stream.
    Room { id: u32 },
    Token(Vec<u8>),
    /// A frame for a stream that is over.
    Nothing,
}

/// One stream, as the frames see it.
#[derive(Debug, Default)]
struct Flow {
    /// The bytes that may still be sent to the page.
    credit: u64,
    /// The bytes that the page may still send.
    allowance: u32,
    /// The bytes that were used up here and not given back yet.
    owed: u32,
    /// What waits to be sent. For datagrams each piece is one frame.
    out: VecDeque<Vec<u8>>,
    /// How much of the first piece went out already.
    sent: usize,
    waiting: usize,
    datagrams: bool,
    page_ended: bool,
    /// An END is to be sent after the bytes, or was.
    end: Option<bool>,
    /// A CLOSE is to be sent after the bytes; then the stream is gone.
    close: Option<Vec<u8>>,
}

impl Flow {
    /// Whether a frame of it can go out now.
    fn is_ready(&self) -> bool {
        match self.out.front() {
            Some(piece) if self.datagrams => self.credit >= piece.len() as u64,
            Some(_) => self.credit > 0,
            None => self.close.is_some() || self.end == Some(false),
        }
    }
}

/// The streams of one socket.
#[derive(Debug, Default)]
pub struct Mux {
    flows: BTreeMap<u32, Flow>,
    /// The highest id that was opened: a new one is above it.
    highest: u32,
    /// The stream that sent last.
    turn: u32,
    /// Frames that go before all bytes, in their order.
    notes: VecDeque<Vec<u8>>,
    /// The bytes that the page may have sent on streams before it knew that they were over.
    strays: u64,
}

/// A frame as one WebSocket message of the server.
fn write_frame(out: &mut Vec<u8>, kind: Kind, id: u32, body: &[u8]) {
    ws::write_head(out, ws::BINARY, HEAD + body.len());
    out.push(kind as u8);
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(body);
}

impl Mux {
    #[must_use]
    pub fn len(&self) -> usize {
        self.flows.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.flows.is_empty()
    }

    #[must_use]
    pub fn has(&self, id: u32) -> bool {
        self.flows.contains_key(&id)
    }

    /// Reads a message of the page. The bytes of a DATA count against what the page may send until [`Mux::used`] gives them back.
    ///
    /// # Errors
    ///
    /// [`Fault`] for what no client of this protocol sends: the socket ends.
    pub fn take(&mut self, mut message: Vec<u8>) -> Result<Asked, Fault> {
        let Some(head) = message.get(..HEAD) else { return Err(Fault::protocol("the frame has no head")) };
        let (kind, id) = (head[0], u32::from_be_bytes([head[1], head[2], head[3], head[4]]));
        message.drain(..HEAD);
        let body = message;
        if kind == Kind::Token as u8 {
            if id != 0 || body.is_empty() || body.len() > MOST_OPEN {
                return Err(Fault::protocol("the token frame is not one"));
            }
            return Ok(Asked::Token(body));
        }
        if id == 0 || id > i32::MAX as u32 {
            return Err(Fault::protocol("the number of the stream is not one"));
        }
        if kind == Kind::Open as u8 {
            if id <= self.highest || body.len() > MOST_OPEN {
                return Err(Fault::protocol("the stream was open before, or its text is too long"));
            }
            self.highest = id;
            self.flows.insert(id, Flow { credit: u64::from(CREDIT), allowance: CREDIT, ..Flow::default() });
            return Ok(Asked::Open { id, text: body });
        }
        if id > self.highest {
            return Err(Fault::protocol("the stream was never opened"));
        }
        if !(Kind::Data as u8..=Kind::Close as u8).contains(&kind) {
            return Err(Fault::protocol("the kind of the frame is not known"));
        }
        // It crossed with the end of the stream.
        let len = u32::try_from(body.len()).unwrap_or(u32::MAX);
        let Some(flow) = self.flows.get_mut(&id) else {
            if kind == Kind::Data as u8 {
                self.strays = self.strays.checked_sub(u64::from(len)).ok_or(Fault::protocol("bytes for a stream that is over"))?;
            }
            return Ok(Asked::Nothing);
        };
        if kind == Kind::Data as u8 {
            if len == 0 || flow.page_ended {
                return Err(Fault::protocol("bytes after the end, or a frame without any"));
            }
            flow.allowance = flow.allowance.checked_sub(len).ok_or(Fault::protocol("more bytes than the stream has credit for"))?;
            return Ok(Asked::Data { id, bytes: body });
        }
        if kind == Kind::Window as u8 {
            let more = <[u8; 4]>::try_from(body.as_slice()).map(u32::from_be_bytes).ok().filter(|more| *more > 0).ok_or(Fault::protocol("the credit is not a number"))?;
            flow.credit += u64::from(more);
            if flow.credit > i32::MAX as u64 {
                return Err(Fault::protocol("too much credit"));
            }
            return Ok(Asked::Room { id });
        }
        if kind == Kind::End as u8 {
            if flow.page_ended {
                return Err(Fault::protocol("the stream was ended before"));
            }
            flow.page_ended = true;
            return Ok(Asked::End { id });
        }
        self.flows.remove(&id);
        Ok(Asked::Close { id })
    }

    fn note(&mut self, kind: Kind, id: u32, body: &[u8]) {
        let mut out = Vec::with_capacity(HEAD + body.len() + 4);
        write_frame(&mut out, kind, id, body);
        self.notes.push_back(out);
    }

    /// Whether so many short frames wait that the client is not reading at all.
    #[must_use]
    pub fn is_stuffed(&self) -> bool {
        self.notes.len() > MOST_NOTES
    }

    /// A frame of the socket itself: HELLO or LEAVE.
    pub fn tell(&mut self, kind: Kind, body: &Value) {
        self.note(kind, 0, body.to_string().as_bytes());
    }

    /// The stream is open. `datagrams`: each piece that is sent is one frame.
    pub fn opened(&mut self, id: u32, datagrams: bool, body: &Value) {
        if let Some(flow) = self.flows.get_mut(&id) {
            flow.datagrams = datagrams;
            self.note(Kind::Opened, id, body.to_string().as_bytes());
        }
    }

    /// Queues bytes for the page. A datagram is at most [`MOST_BODY`] bytes.
    pub fn send(&mut self, id: u32, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        if let Some(flow) = self.flows.get_mut(&id).filter(|flow| flow.end.is_none() && flow.close.is_none()) {
            flow.waiting += bytes.len();
            // Many small answers are one piece: each piece costs memory of its own.
            match flow.out.back_mut().filter(|last| !flow.datagrams && last.len() + bytes.len() <= TURN) {
                Some(last) => last.extend_from_slice(&bytes),
                None => flow.out.push_back(bytes),
            }
        }
    }

    /// The pieces that wait for this stream.
    #[must_use]
    pub fn pieces(&self, id: u32) -> usize {
        self.flows.get(&id).map_or(0, |flow| flow.out.len())
    }

    /// `count` bytes that came on this stream were used up: the page may send as many again.
    pub fn used(&mut self, id: u32, count: usize) {
        let Some(flow) = self.flows.get_mut(&id) else { return };
        flow.owed = flow.owed.saturating_add(u32::try_from(count).unwrap_or(u32::MAX));
        if flow.owed >= GIVE_BACK && !flow.page_ended {
            let owed = std::mem::take(&mut flow.owed);
            flow.allowance = flow.allowance.saturating_add(owed);
            self.note(Kind::Window, id, &owed.to_be_bytes());
        }
    }

    /// No more bytes for the page on this stream after the ones that wait.
    pub fn end(&mut self, id: u32) {
        if let Some(flow) = self.flows.get_mut(&id) {
            flow.end.get_or_insert(false);
        }
    }

    /// Ends the stream after the bytes that wait; `None` is a good end.
    pub fn close(&mut self, id: u32, why: Option<&Refusal>) {
        if let Some(flow) = self.flows.get_mut(&id) {
            flow.close.get_or_insert_with(|| why.map_or_else(Vec::new, |why| why.to_json().to_string().into_bytes()));
        }
    }

    /// Ends the stream now: what waits is thrown away.
    pub fn cut(&mut self, id: u32, why: &Refusal) {
        if self.gone(id) {
            self.note(Kind::Close, id, why.to_json().to_string().as_bytes());
        }
    }

    /// Takes a stream out that the server ended: what the page sent on it meanwhile is dropped when it comes.
    fn gone(&mut self, id: u32) -> bool {
        let flow = self.flows.remove(&id);
        self.strays += flow.as_ref().map_or(0, |flow| u64::from(flow.allowance));
        flow.is_some()
    }

    /// The bytes that wait for this stream.
    #[must_use]
    pub fn waiting(&self, id: u32) -> usize {
        self.flows.get(&id).map_or(0, |flow| flow.waiting)
    }

    /// The memory of what waits for all streams.
    #[must_use]
    pub fn held(&self) -> usize {
        let of = |pieces: &VecDeque<Vec<u8>>| pieces.iter().map(|piece| piece.capacity() + PIECE).sum::<usize>();
        self.flows.values().map(|flow| of(&flow.out)).sum::<usize>() + of(&self.notes)
    }

    /// The streams that have bytes for the page and no credit to send them.
    pub fn stuck(&self) -> impl Iterator<Item = u32> + '_ {
        self.flows.iter().filter(|(_, flow)| !flow.out.is_empty() && !flow.is_ready()).map(|(id, _)| *id)
    }

    /// Whether [`Mux::next`] has something.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        !self.notes.is_empty() || self.flows.values().any(Flow::is_ready)
    }

    /// Writes the next frame. Returns the stream whose bytes went out, and whether it is gone now; `None` when nothing can go.
    pub fn next(&mut self, out: &mut Vec<u8>) -> Option<(u32, bool)> {
        if let Some(note) = self.notes.pop_front() {
            out.extend_from_slice(&note);
            if self.notes.is_empty() {
                self.notes = VecDeque::new();
            }
            return Some((0, false));
        }
        let ready = |range: (std::ops::Bound<u32>, std::ops::Bound<u32>)| self.flows.range(range).find(|(_, flow)| flow.is_ready()).map(|(id, _)| *id);
        use std::ops::Bound::{Excluded, Included, Unbounded};
        let id = ready((Excluded(self.turn), Unbounded)).or_else(|| ready((Unbounded, Included(self.turn))))?;
        self.turn = id;
        let flow = self.flows.get_mut(&id)?;
        if let Some(front) = flow.out.front() {
            let rest = &front[flow.sent..];
            let most = if flow.datagrams { rest.len() } else { rest.len().min(TURN).min(usize::try_from(flow.credit).unwrap_or(usize::MAX)) };
            write_frame(out, Kind::Data, id, &rest[..most]);
            if most == rest.len() {
                flow.out.pop_front();
                flow.sent = 0;
            } else {
                flow.sent += most;
            }
            flow.credit -= most as u64;
            flow.waiting -= most;
            return Some((id, false));
        }
        if let Some(body) = flow.close.take() {
            write_frame(out, Kind::Close, id, &body);
            self.gone(id);
            return Some((id, true));
        }
        flow.end = Some(true);
        write_frame(out, Kind::End, id, &[]);
        Some((id, false))
    }
}

#[cfg(test)]
#[path = "mux_test.rs"]
mod tests;
