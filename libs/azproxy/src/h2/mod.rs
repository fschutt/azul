//! HTTP/2 (RFC 9113) for the connections that the hot threads hold: many requests at once on one connection, so a visitor pays for one
//! handshake and not for six.
//!
//! - [`hpack`]: the compression of headers. [`pipe`]: a request that a thread answers, seen from both sides. [`out`]: what is to be sent.
//! - This file: one connection as a machine that takes bytes and gives bytes. It knows no socket and no clock.
//!
//! A request becomes the head of HTTP/1.1 that the rest of the program reads, so there is one judge of what it may do. An answer from memory
//! is put into frames here. An answer that a thread writes as HTTP/1.1 comes through a [`pipe::Pipe`] and is taken apart again.
//!
//! **What a client can make the server hold** is capped: a hundred requests at once with the ones it gave up, the headers of one by the
//! setting `header-bytes`, a body by what the thread has read of it, the answers by what the client has room for. A client that begins
//! requests to give them up, or that sends frames that carry nothing, is told to calm down and is gone.

use std::{
    collections::BTreeMap,
    sync::Arc,
};

pub mod hpack;
pub mod out;
pub mod pipe;

use hpack::Reader;
use out::Out;
use pipe::{Parsed, Pipe};

/// What a client of HTTP/2 says first.
pub static PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
/// The requests at the same moment.
pub const MOST_STREAMS: usize = 100;
/// The largest frame that is taken (the usual one), and the largest that is sent.
const FRAME_BYTES: usize = 16_384;
/// The room for the body of one request, and for all of them.
const STREAM_ROOM: u32 = 256 * 1024;
const CONNECTION_ROOM: u32 = 1024 * 1024;
/// No further piece of an answer is made while so many bytes of frames wait to be sent: a client that reads is asked again as soon as they are
/// gone, and one that does not read holds no more than this.
const MOST_WAITING: usize = 16 * 1024;
/// Nothing is read while so many wait: the answers to the frames of a client that reads nothing.
const MOST_UNSENT: usize = 64 * 1024;
/// The frames without use (an empty one, a ping, a change of settings) that a client may send for each request, and at the start.
const USELESS_AT_FIRST: u32 = 200;
const USELESS_FOR_EACH: u32 = 20;
/// How many useless frames one header list over the size limit counts as. The list is decoded to its end, because later requests refer to its entries,
/// and then dropped. A browser with too many cookies sends a few such lists; a client that goes on sending them loses its connection.
const USELESS_LIST: u32 = 5;
/// The requests that a client may give up before their answer is out, besides as many as were answered.
const GIVEN_UP: u32 = 100;
const MOST_WINDOW: i64 = (1 << 31) - 1;

mod kind {
    pub const DATA: u8 = 0;
    pub const HEADERS: u8 = 1;
    pub const PRIORITY: u8 = 2;
    pub const RESET: u8 = 3;
    pub const SETTINGS: u8 = 4;
    pub const PUSH: u8 = 5;
    pub const PING: u8 = 6;
    pub const GOAWAY: u8 = 7;
    pub const WINDOW: u8 = 8;
    pub const CONTINUATION: u8 = 9;
}

const END_STREAM: u8 = 1;
const ACK: u8 = 1;
const END_HEADERS: u8 = 4;
const PADDED: u8 = 8;
const WITH_PRIORITY: u8 = 32;

/// Why a stream or a connection ends, by the numbers of the standard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Why {
    Protocol = 1,
    Internal = 2,
    FlowControl = 3,
    StreamClosed = 5,
    FrameSize = 6,
    Refused = 7,
    Compression = 9,
    CalmDown = 11,
}

/// A request that came in whole, but for its body.
#[derive(Debug, PartialEq, Eq)]
pub struct Asked {
    pub stream: u32,
    /// The request as a head of HTTP/1.1, with the empty line that ends it.
    pub head: Vec<u8>,
    /// Whether a body follows.
    pub body: bool,
}

/// What is sent to a stream.
enum Reply {
    /// Nobody has answered yet.
    None,
    /// The body of a page, from this place on.
    Memory(Arc<[u8]>, usize),
    /// What a thread writes.
    Thread(Arc<Pipe>, Parsed),
}

struct Stream {
    /// The room that the client has for this answer.
    room: i64,
    reply: Reply,
    /// The number of `priority: u=N`: 0 goes first.
    urgency: u8,
    /// The body that is still to come: by length when the request said it.
    body: Body,
    /// The bytes of the body that the thread took and that the client was not told of.
    taken: u32,
    /// The room that is left for the body.
    room_in: i64,
    /// What the request said of its body: [`Body::Open`] is sent on in chunks.
    said: Body,
    /// The bytes of the body that came before anybody answers: a client sends them right behind the headers.
    early: Vec<u8>,
    /// The bytes of the body that no thread has read yet. They take room of the connection until they are read or given up.
    unread: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Body {
    /// All of it came.
    Over,
    /// So many bytes are to come.
    Length(u64),
    /// It is sent on in chunks.
    Open,
}

/// The headers of a request whose block has not come whole.
struct Partial {
    stream: u32,
    block: Vec<u8>,
    ends: bool,
    /// Trailers after a body.
    trailers: bool,
}

/// One connection.
pub struct Connection {
    /// What came and is no whole frame yet.
    input: Vec<u8>,
    greeted: bool,
    told: bool,
    reader: Reader,
    /// The most bytes of the headers of a request.
    most_head: usize,
    partial: Option<Partial>,
    streams: BTreeMap<u32, Stream>,
    /// The threads that still work for a stream that the client gave up.
    orphans: Vec<Arc<Pipe>>,
    last: u32,
    /// The stream whose piece was made last: the ones after it have their turn first.
    turn: u32,
    /// The room of the client for all answers, and for a new one.
    room: i64,
    room_first: i64,
    /// Bytes of bodies that were taken and that the client was not told of.
    taken: u32,
    room_in: i64,
    /// Frames that are to be sent.
    out: Out,
    /// The bytes of answers that were put into frames.
    made: u64,
    useless: u32,
    answered: u32,
    given_up: u32,
    /// Set when no new request is taken: the connection ends with the last answer.
    closing: bool,
    /// Set when the connection is over after what waits in `out`.
    over: bool,
}

/// The nine bytes before the payload of a frame. No frame is longer than [`FRAME_BYTES`].
fn frame_head(out: &mut Vec<u8>, length: usize, kind: u8, flags: u8, stream: u32) {
    let length = u32::try_from(length).unwrap_or(0).to_be_bytes();
    out.extend_from_slice(&[length[1], length[2], length[3], kind, flags]);
    out.extend_from_slice(&stream.to_be_bytes());
}

fn frame(out: &mut Vec<u8>, kind: u8, flags: u8, stream: u32, payload: &[&[u8]]) {
    frame_head(out, payload.iter().map(|part| part.len()).sum(), kind, flags, stream);
    payload.iter().for_each(|part| out.extend_from_slice(part));
}

/// Writes the headers of an answer: one frame, and more when the block is longer than one.
fn headers(out: &mut Vec<u8>, stream: u32, block: &[u8], ends: bool) {
    let end = if ends { END_STREAM } else { 0 };
    let mut parts = block.chunks(FRAME_BYTES).peekable();
    let first = parts.next().unwrap_or(&[]);
    frame(out, kind::HEADERS, end | if parts.peek().is_none() { END_HEADERS } else { 0 }, stream, &[first]);
    while let Some(part) = parts.next() {
        frame(out, kind::CONTINUATION, if parts.peek().is_none() { END_HEADERS } else { 0 }, stream, &[part]);
    }
}

fn number(bytes: &[u8]) -> u32 {
    bytes.iter().take(4).fold(0, |number, byte| number << 8 | u32::from(*byte))
}

/// The body of a frame without its padding.
fn without_padding(flags: u8, payload: &[u8]) -> Result<&[u8], Why> {
    if flags & PADDED == 0 {
        return Ok(payload);
    }
    let (length, rest) = payload.split_first().ok_or(Why::FrameSize)?;
    rest.len().checked_sub(usize::from(*length)).map(|end| &rest[..end]).ok_or(Why::Protocol)
}

/// The head of HTTP/1.1 for the fields of a request, its urgency and what its body is; `None` for a request that breaks a rule. `ends` says
/// that no body follows.
fn head_of(fields: &[(Vec<u8>, Vec<u8>)], ends: bool) -> Option<(Vec<u8>, u8, Body)> {
    let (mut method, mut path, mut authority, mut scheme) = (None, None, None, None);
    let mut lines: Vec<u8> = Vec::with_capacity(512);
    let mut cookies: Vec<u8> = Vec::new();
    let (mut length, mut urgency, mut host) = (None, 3u8, None);
    let mut plain = false;
    for (name, value) in fields {
        if value.iter().any(|byte| matches!(byte, b'\r' | b'\n' | 0)) || [value.first(), value.last()].iter().flatten().any(|byte| matches!(byte, b' ' | b'\t')) {
            return None;
        }
        if let Some(own) = name.strip_prefix(b":") {
            let slot = match own {
                b"method" => &mut method,
                b"path" => &mut path,
                b"authority" => &mut authority,
                b"scheme" => &mut scheme,
                _ => return None,
            };
            // Each once, and before the others.
            if plain || slot.replace(value).is_some() {
                return None;
            }
            continue;
        }
        plain = true;
        if name.is_empty() || !name.iter().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"!#$%&'*+-.^_`|~".contains(byte)) {
            return None;
        }
        match name.as_slice() {
            b"connection" | b"keep-alive" | b"proxy-connection" | b"transfer-encoding" | b"upgrade" => return None,
            b"te" if value.as_slice() != b"trailers" => return None,
            b"te" => {}
            b"host" => {
                if host.replace(value).is_some() {
                    return None;
                }
            }
            b"content-length" => {
                let text = std::str::from_utf8(value).ok().filter(|text| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))?;
                if length.replace(text.parse::<u64>().ok()?).is_some() {
                    return None;
                }
            }
            // A client may send them in parts, for the table: they are one line.
            b"cookie" => {
                if !cookies.is_empty() {
                    cookies.extend_from_slice(b"; ");
                }
                cookies.extend_from_slice(value);
            }
            _ => {
                if name.as_slice() == b"priority" {
                    urgency = value.split(|byte| *byte == b',').find_map(|part| match part.trim_ascii() {
                        [b'u', b'=', digit @ b'0'..=b'7'] => Some(digit - b'0'),
                        _ => None,
                    }).unwrap_or(urgency);
                }
                lines.extend_from_slice(name);
                lines.extend_from_slice(b": ");
                lines.extend_from_slice(value);
                lines.extend_from_slice(b"\r\n");
            }
        }
    }
    let (method, path) = (method?, path?);
    let host = match (authority, host) {
        (Some(authority), Some(host)) if !authority.eq_ignore_ascii_case(host) => return None,
        (Some(name), _) | (None, Some(name)) => name,
        (None, None) => return None,
    };
    let word = |text: &[u8]| !text.is_empty() && text.iter().all(u8::is_ascii_graphic);
    if scheme.is_none() || !method.iter().all(u8::is_ascii_uppercase) || !word(method) || !word(path) || !word(host) || method.as_slice() == b"CONNECT" {
        return None;
    }
    let mut head = Vec::with_capacity(lines.len() + 256);
    for part in [method, &b" "[..], path, b" HTTP/1.1\r\nHost: ", host, b"\r\n", &lines] {
        head.extend_from_slice(part);
    }
    if !cookies.is_empty() {
        head.extend_from_slice(b"Cookie: ");
        head.extend_from_slice(&cookies);
        head.extend_from_slice(b"\r\n");
    }
    let body = match (ends, length) {
        (true, None | Some(0)) => Body::Over,
        // A body was promised and none came.
        (true, Some(_)) => return None,
        (false, Some(length)) => Body::Length(length),
        (false, None) => Body::Open,
    };
    match (length, body) {
        (Some(length), _) => head.extend_from_slice(format!("Content-Length: {length}\r\n").as_bytes()),
        (None, Body::Open) => head.extend_from_slice(b"Transfer-Encoding: chunked\r\n"),
        _ => {}
    }
    head.extend_from_slice(b"\r\n");
    Some((head, urgency, body))
}

impl Connection {
    /// A connection whose requests have at most `most_head` bytes of headers.
    #[must_use]
    pub fn new(most_head: usize) -> Connection {
        Connection {
            input: Vec::new(),
            greeted: false,
            told: false,
            reader: Reader::default(),
            most_head,
            partial: None,
            streams: BTreeMap::new(),
            orphans: Vec::new(),
            last: 0,
            turn: 0,
            room: 65_535,
            room_first: 65_535,
            taken: 0,
            room_in: i64::from(CONNECTION_ROOM),
            out: Out::default(),
            made: 0,
            useless: 0,
            answered: 0,
            given_up: 0,
            closing: false,
            over: false,
        }
    }

    /// The first frames of the server: its settings, and more room for bodies than the usual one.
    fn greet(&mut self) {
        let mut settings = Vec::new();
        for (name, value) in [(3u16, u32::try_from(MOST_STREAMS).unwrap_or(100)), (4, STREAM_ROOM), (6, u32::try_from(self.most_head).unwrap_or(u32::MAX))] {
            settings.extend_from_slice(&name.to_be_bytes());
            settings.extend_from_slice(&value.to_be_bytes());
        }
        frame(&mut self.out.own, kind::SETTINGS, 0, 0, &[&settings]);
        frame(&mut self.out.own, kind::WINDOW, 0, 0, &[&(CONNECTION_ROOM - 65_535).to_be_bytes()]);
        self.told = true;
    }

    /// Ends the connection: the client hears why.
    fn end(&mut self, why: Why) {
        if !self.over {
            frame(&mut self.out.own, kind::GOAWAY, 0, 0, &[&self.last.to_be_bytes(), &(why as u32).to_be_bytes()]);
        }
        self.over = true;
        for stream in self.streams.values() {
            if let Reply::Thread(pipe, _) = &stream.reply {
                pipe.give_up();
            }
        }
        self.streams.clear();
    }

    /// Ends one request.
    pub fn reset(&mut self, stream: u32, why: Why) {
        if why != Why::Internal {
            // A client can have its requests ended by breaking a rule in each: that is giving them up by another way.
            self.given_up = self.given_up.saturating_add(1);
        }
        frame(&mut self.out.own, kind::RESET, 0, stream, &[&(why as u32).to_be_bytes()]);
        self.drop_stream(stream);
    }

    fn drop_stream(&mut self, stream: u32) {
        let Some(gone) = self.streams.remove(&stream) else { return };
        self.taken = self.taken.saturating_add(gone.unread);
        if let Reply::Thread(pipe, _) = gone.reply {
            pipe.give_up();
            self.orphans.push(pipe);
        }
    }

    /// Whether the connection is over: nothing more is to be read, and it is closed when everything is sent.
    #[must_use]
    pub fn is_over(&self) -> bool {
        self.over || (self.closing && self.streams.is_empty())
    }

    /// Whether no request is on.
    #[must_use]
    pub fn is_idle(&self) -> bool {
        self.streams.is_empty()
    }

    /// Takes no new request; the ones that are on are answered.
    pub fn close(&mut self) {
        if !self.closing && !self.over {
            self.closing = true;
            frame(&mut self.out.own, kind::GOAWAY, 0, 0, &[&self.last.to_be_bytes(), &0u32.to_be_bytes()]);
        }
    }

    /// Whether the client has room for more, and no frames wait that it does not take.
    #[must_use]
    pub fn wants_input(&self) -> bool {
        self.out.len() < MOST_UNSENT
    }

    /// Takes bytes of the client. The requests that are whole are in the answer.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Asked> {
        let mut asked = Vec::new();
        if self.over {
            return asked;
        }
        if !self.told {
            self.greet();
        }
        // Nothing is copied when whole frames come, which is nearly always.
        let held = std::mem::take(&mut self.input);
        let joined;
        let mut left = if held.is_empty() {
            bytes
        } else {
            joined = [&held[..], bytes].concat();
            &joined
        };
        if !self.greeted {
            let length = left.len().min(PREFACE.len());
            if left[..length] != PREFACE[..length] {
                self.end(Why::Protocol);
                return asked;
            }
            if length < PREFACE.len() {
                self.input = left.to_vec();
                return asked;
            }
            left = &left[length..];
            self.greeted = true;
        }
        while let Some((head, rest)) = left.split_at_checked(9) {
            let length = (number(&head[..4]) >> 8) as usize;
            if length > FRAME_BYTES {
                self.end(Why::FrameSize);
                return Vec::new();
            }
            let Some((payload, rest)) = rest.split_at_checked(length) else { break };
            let stream = number(&head[5..9]) & 0x7fff_ffff;
            let taken = self.take(head[3], head[4], stream, payload, &mut asked).and_then(|()| {
                // Begun and given up at once, again and again: each may have cost a render.
                if self.given_up > self.answered.saturating_add(GIVEN_UP) { Err(Why::CalmDown) } else { Ok(()) }
            });
            if let Err(why) = taken {
                self.end(why);
                return Vec::new();
            }
            left = rest;
        }
        self.input = left.to_vec();
        // A request that was given up in the same breath is work for nobody.
        asked.retain(|one| self.streams.contains_key(&one.stream));
        asked
    }

    fn take(&mut self, kind: u8, flags: u8, stream: u32, payload: &[u8], asked: &mut Vec<Asked>) -> Result<(), Why> {
        if self.partial.as_ref().is_some_and(|partial| kind != kind::CONTINUATION || partial.stream != stream) {
            return Err(Why::Protocol);
        }
        match kind {
            kind::DATA => self.data(flags, stream, payload),
            kind::HEADERS => {
                let mut block = without_padding(flags, payload)?;
                if flags & WITH_PRIORITY != 0 {
                    block = block.get(5..).ok_or(Why::FrameSize)?;
                }
                let trailers = stream <= self.last && self.streams.get(&stream).is_some_and(|stream| stream.body != Body::Over);
                if stream % 2 == 0 || (stream <= self.last && !trailers) {
                    return Err(if stream % 2 == 0 { Why::Protocol } else { Why::StreamClosed });
                }
                let partial = Partial { stream, block: block.to_vec(), ends: flags & END_STREAM != 0, trailers };
                if flags & END_HEADERS != 0 {
                    return self.request(partial, asked);
                }
                self.partial = Some(partial);
                Ok(())
            }
            kind::CONTINUATION => {
                let mut partial = self.partial.take().ok_or(Why::Protocol)?;
                partial.block.extend_from_slice(payload);
                // Packed headers that are twice as long as they may be when they are unpacked, or parts that carry nothing.
                if partial.block.len() > self.most_head * 2 || (payload.is_empty() && flags & END_HEADERS == 0) {
                    return Err(Why::CalmDown);
                }
                if flags & END_HEADERS != 0 {
                    return self.request(partial, asked);
                }
                self.partial = Some(partial);
                Ok(())
            }
            kind::RESET => {
                if payload.len() != 4 {
                    return Err(Why::FrameSize);
                }
                if stream == 0 || stream > self.last {
                    return Err(Why::Protocol);
                }
                if self.streams.contains_key(&stream) {
                    self.drop_stream(stream);
                    self.given_up = self.given_up.saturating_add(1);
                }
                Ok(())
            }
            kind::SETTINGS => {
                if stream != 0 {
                    return Err(Why::Protocol);
                }
                if payload.len() % 6 != 0 || (flags & ACK != 0 && !payload.is_empty()) {
                    return Err(Why::FrameSize);
                }
                if flags & ACK != 0 {
                    return Ok(());
                }
                self.useless(1)?;
                for setting in payload.chunks(6) {
                    let value = i64::from(number(&setting[2..]));
                    // The others are of no use here: nothing is pushed, no table is filled, no frame is larger than the smallest limit.
                    if setting[..2] == [0, 4] {
                        if value > MOST_WINDOW {
                            return Err(Why::FlowControl);
                        }
                        let more = value - self.room_first;
                        self.room_first = value;
                        for stream in self.streams.values_mut() {
                            stream.room += more;
                            if stream.room > MOST_WINDOW {
                                return Err(Why::FlowControl);
                            }
                        }
                    }
                }
                frame(&mut self.out.own, kind::SETTINGS, ACK, 0, &[]);
                Ok(())
            }
            kind::PING => {
                if stream != 0 {
                    return Err(Why::Protocol);
                }
                if payload.len() != 8 {
                    return Err(Why::FrameSize);
                }
                if flags & ACK == 0 {
                    self.useless(1)?;
                    frame(&mut self.out.own, kind::PING, ACK, 0, &[payload]);
                }
                Ok(())
            }
            kind::WINDOW => {
                if payload.len() != 4 {
                    return Err(Why::FrameSize);
                }
                let more = i64::from(number(payload) & 0x7fff_ffff);
                if stream == 0 {
                    self.room += more;
                    return if more == 0 { Err(Why::Protocol) } else if self.room > MOST_WINDOW { Err(Why::FlowControl) } else { Ok(()) };
                }
                if stream > self.last {
                    return Err(Why::Protocol);
                }
                if let Some(found) = self.streams.get_mut(&stream) {
                    found.room += more;
                    if more == 0 || found.room > MOST_WINDOW {
                        self.reset(stream, if more == 0 { Why::Protocol } else { Why::FlowControl });
                    }
                }
                Ok(())
            }
            kind::PRIORITY => {
                if payload.len() != 5 {
                    return Err(Why::FrameSize);
                }
                self.useless(1)
            }
            kind::GOAWAY => {
                self.closing = true;
                Ok(())
            }
            kind::PUSH => Err(Why::Protocol),
            // A kind that nobody knows is passed by.
            _ => self.useless(1),
        }
    }

    /// Counts a frame that brings nothing.
    fn useless(&mut self, count: u32) -> Result<(), Why> {
        self.useless = self.useless.saturating_add(count);
        let allowed = USELESS_AT_FIRST.saturating_add(self.answered.saturating_mul(USELESS_FOR_EACH));
        if self.useless > allowed { Err(Why::CalmDown) } else { Ok(()) }
    }

    fn request(&mut self, partial: Partial, asked: &mut Vec<Asked>) -> Result<(), Why> {
        let Partial { stream, block, ends, trailers } = partial;
        let fields = self.reader.read(&block, self.most_head).map_err(|_| Why::Compression)?;
        if trailers {
            // What a client says after a body is nothing that an app hears of; the body is over.
            if !ends {
                return Err(Why::Protocol);
            }
            if fields.is_none() {
                self.useless(USELESS_LIST)?;
            }
            self.body_over(stream);
            return Ok(());
        }
        self.last = stream;
        if self.closing {
            frame(&mut self.out.own, kind::RESET, 0, stream, &[&(Why::Refused as u32).to_be_bytes()]);
            return Ok(());
        }
        self.orphans.retain(|pipe| !pipe.is_over());
        if self.streams.len() + self.orphans.len() >= MOST_STREAMS {
            frame(&mut self.out.own, kind::RESET, 0, stream, &[&(Why::Refused as u32).to_be_bytes()]);
            return self.useless(1);
        }
        let Some(fields) = fields else {
            let mut block = Vec::new();
            hpack::status(&mut block, 431);
            headers(&mut self.out.own, stream, &block, true);
            if !ends {
                frame(&mut self.out.own, kind::RESET, 0, stream, &[&0u32.to_be_bytes()]);
            }
            return self.useless(USELESS_LIST);
        };
        let Some((head, urgency, body)) = head_of(&fields, ends) else {
            frame(&mut self.out.own, kind::RESET, 0, stream, &[&(Why::Protocol as u32).to_be_bytes()]);
            return self.useless(1);
        };
        self.streams.insert(stream, Stream { room: self.room_first, reply: Reply::None, urgency, body, taken: 0, room_in: i64::from(STREAM_ROOM), said: body, early: Vec::new(), unread: 0 });
        asked.push(Asked { stream, head, body: body != Body::Over });
        Ok(())
    }

    fn data(&mut self, flags: u8, stream: u32, payload: &[u8]) -> Result<(), Why> {
        let size = i64::try_from(payload.len()).unwrap_or(i64::MAX);
        let bytes = without_padding(flags, payload)?;
        if stream == 0 || stream > self.last {
            return Err(Why::Protocol);
        }
        self.room_in -= size;
        if self.room_in < 0 {
            return Err(Why::FlowControl);
        }
        let ends = flags & END_STREAM != 0;
        if bytes.is_empty() && !ends {
            self.useless(1)?;
        }
        // The padding, and everything for a request that is over, takes no room any more.
        let padding = u32::try_from(payload.len() - bytes.len()).unwrap_or(0);
        self.taken += padding;
        let count = u32::try_from(bytes.len()).unwrap_or(0);
        let Some(found) = self.streams.get_mut(&stream) else {
            self.taken += count;
            return Ok(());
        };
        found.taken += padding;
        found.room_in -= size;
        let fits = match &mut found.body {
            Body::Over => {
                self.taken += count;
                self.reset(stream, Why::StreamClosed);
                return Ok(());
            }
            Body::Length(left) => {
                let long = u64::from(count);
                let fits = long <= *left && (!ends || long == *left);
                *left = left.saturating_sub(long);
                fits
            }
            Body::Open => true,
        };
        if !fits || found.room_in < 0 {
            self.taken += count;
            self.reset(stream, if fits { Why::FlowControl } else { Why::Protocol });
            return Ok(());
        }
        match &found.reply {
            Reply::Thread(pipe, _) => {
                pipe.body(bytes, found.said == Body::Open);
                found.unread += count;
            }
            Reply::None => {
                found.early.extend_from_slice(bytes);
                found.unread += count;
            }
            // The answer comes from memory: nobody reads the body.
            Reply::Memory(..) => {
                self.taken += count;
                found.taken += count;
            }
        }
        if ends {
            self.body_over(stream);
        }
        Ok(())
    }

    fn body_over(&mut self, stream: u32) {
        let Some(found) = self.streams.get_mut(&stream) else { return };
        if matches!(found.body, Body::Length(left) if left > 0) {
            return self.reset(stream, Why::Protocol);
        }
        found.body = Body::Over;
        if let Reply::Thread(pipe, _) = &found.reply {
            pipe.body_over(found.said == Body::Open);
        }
    }

    /// Answers a request from memory: the block of its headers, and its body when it has one.
    pub fn answer(&mut self, stream: u32, block: &[u8], body: Option<&Arc<[u8]>>) {
        let Some(found) = self.streams.get_mut(&stream) else { return };
        let body = body.filter(|body| !body.is_empty());
        headers(&mut self.out.own, stream, block, body.is_none());
        match body {
            Some(body) => found.reply = Reply::Memory(Arc::clone(body), 0),
            None => self.answer_over(stream),
        }
    }

    /// A thread answers a request through this pipe. `head_only` says that its answer has no body.
    pub fn answer_by(&mut self, stream: u32, pipe: Arc<Pipe>, head_only: bool) {
        let Some(found) = self.streams.get_mut(&stream) else { return pipe.give_up() };
        // What came of the body before the thread did.
        pipe.body(&std::mem::take(&mut found.early), found.said == Body::Open);
        if found.said != Body::Over && found.body == Body::Over {
            pipe.body_over(found.said == Body::Open);
        }
        found.reply = Reply::Thread(pipe, Parsed::new(head_only));
    }

    /// The answer of a stream is out. A body that still comes is not wanted any more.
    fn answer_over(&mut self, stream: u32) {
        self.answered = self.answered.saturating_add(1);
        if self.streams.get(&stream).is_some_and(|found| found.body != Body::Over) {
            // No error: the answer is whole without the rest.
            frame(&mut self.out.own, kind::RESET, 0, stream, &[&0u32.to_be_bytes()]);
        }
        self.drop_stream(stream);
    }

    /// Tells the client of the room that threads made by reading.
    fn make_room(&mut self) {
        for (number, stream) in &mut self.streams {
            if let Reply::Thread(pipe, _) = &stream.reply {
                let read = pipe.take_read();
                stream.unread = stream.unread.saturating_sub(read);
                stream.taken += read;
                self.taken += read;
            }
            if stream.taken >= STREAM_ROOM / 4 && stream.body != Body::Over {
                frame(&mut self.out.own, kind::WINDOW, 0, *number, &[&stream.taken.to_be_bytes()]);
                stream.room_in += i64::from(stream.taken);
                stream.taken = 0;
            }
        }
        if self.taken >= CONNECTION_ROOM / 4 {
            frame(&mut self.out.own, kind::WINDOW, 0, 0, &[&self.taken.to_be_bytes()]);
            self.room_in += i64::from(self.taken);
            self.taken = 0;
        }
    }

    /// The requests that a thread works for, or that hold on to its answer.
    #[must_use]
    pub fn threads(&mut self) -> usize {
        self.orphans.retain(|pipe| !pipe.is_over());
        self.orphans.len() + self.streams.values().filter(|stream| matches!(stream.reply, Reply::Thread(..))).count()
    }

    /// The urgency of a request that nobody has answered yet: 0 goes first. `None` when the client gave it up.
    #[must_use]
    pub fn urgency(&self, stream: u32) -> Option<u8> {
        self.streams.get(&stream).map(|stream| stream.urgency)
    }

    /// Puts as much of the answers into frames as the client and the socket have room for. The answers that are urgent go first, and the ones that
    /// are as urgent as each other take turns, a frame each: a large file does not hold up the page that is asked for beside it. The caller takes
    /// the frames out of what [`Connection::out`] gives.
    pub fn fill(&mut self) {
        self.make_room();
        self.orphans.retain(|pipe| !pipe.is_over());
        let turn = self.turn;
        let mut order: Vec<(u8, bool, u32)> = self.streams.iter().filter(|(_, stream)| !matches!(stream.reply, Reply::None)).map(|(number, stream)| (stream.urgency, *number <= turn, *number)).collect();
        order.sort_unstable();
        let mut rest = &order[..];
        while let Some(&(urgency, ..)) = rest.first() {
            let end = rest.iter().position(|(other, ..)| *other != urgency).unwrap_or(rest.len());
            let (group, later) = rest.split_at(end);
            let mut on: Vec<u32> = group.iter().map(|(_, _, number)| *number).collect();
            while !on.is_empty() {
                let mut still = Vec::with_capacity(on.len());
                for number in on {
                    if self.out.len() >= MOST_WAITING {
                        return;
                    }
                    if self.piece(number) {
                        self.turn = number;
                        still.push(number);
                    }
                }
                on = still;
            }
            rest = later;
        }
    }

    /// Makes one frame of the answer of a stream. `false` when there is nothing to make now.
    fn piece(&mut self, number: u32) -> bool {
        let Some(stream) = self.streams.get_mut(&number) else { return false };
        let room = usize::try_from(stream.room.min(self.room).max(0)).unwrap_or(0).min(FRAME_BYTES);
        match &mut stream.reply {
            Reply::None => false,
            Reply::Memory(body, at) => {
                let part = &body[*at..];
                let count = part.len().min(room);
                if count == 0 {
                    return false;
                }
                let ends = count == part.len();
                frame_head(&mut self.out.own, count, kind::DATA, if ends { END_STREAM } else { 0 }, number);
                self.out.share(body, *at, *at + count);
                *at += count;
                self.made += count as u64 + 1;
                let count = i64::try_from(count).unwrap_or(0);
                (stream.room, self.room) = (stream.room - count, self.room - count);
                if ends {
                    self.answer_over(number);
                }
                true
            }
            Reply::Thread(pipe, parsed) => {
                match parsed.step(pipe, room) {
                    pipe::Step::Nothing => return false,
                    pipe::Step::Head { block, ends } => {
                        self.made += 1;
                        headers(&mut self.out.own, number, &block, ends);
                        if ends {
                            self.answer_over(number);
                        }
                    }
                    pipe::Step::Body { bytes, ends } => {
                        frame(&mut self.out.own, kind::DATA, if ends { END_STREAM } else { 0 }, number, &[&bytes]);
                        self.made += bytes.len() as u64 + 1;
                        let count = i64::try_from(bytes.len()).unwrap_or(0);
                        (stream.room, self.room) = (stream.room - count, self.room - count);
                        if ends {
                            self.answer_over(number);
                        }
                    }
                    pipe::Step::Broken => self.reset(number, Why::Internal),
                }
                true
            }
        }
    }

    /// The frames that are to be sent. Whoever sends them says how many bytes went out.
    pub fn out(&mut self) -> &mut Out {
        &mut self.out
    }

    /// The bytes of answers that were made: a number that stands still while the client takes nothing.
    #[must_use]
    pub fn made(&self) -> u64 {
        self.made
    }

    /// Whether an answer waits for room at the client, so that a client that makes none is found out.
    #[must_use]
    pub fn is_stuck(&self) -> bool {
        !self.out.is_empty() || self.streams.values().any(|stream| match &stream.reply {
            Reply::None => false,
            Reply::Memory(..) => true,
            Reply::Thread(pipe, _) => pipe.has_output(),
        })
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        for stream in self.streams.values() {
            if let Reply::Thread(pipe, _) = &stream.reply {
                pipe.give_up();
            }
        }
    }
}

#[cfg(test)]
#[path = "mod_test.rs"]
mod tests;
