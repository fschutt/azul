//! The WebSocket protocol (RFC 6455), the side of the server, as bytes in and bytes out: nothing here knows a socket.
//!
//! What a browser sends is masked, minimal and in order, so everything else ends the connection with the code of the RFC: a frame without a
//! mask, a length that is written longer than it needs to be, a reserved bit, a text message (the line has binary ones only), a control
//! frame that is long or in parts, a message over the cap. A message may come in parts; the parts are capped in bytes and in number. No
//! extension is taken, so no message is compressed: the size on the wire is the size in memory.

use crate::relay::{backend::base64_encode, mysql::sha1_digest};

/// The text that the answer to an upgrade is made with (RFC 6455, 1.3).
static GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// The most parts of one message: a browser cuts by size, and a part without bytes is only work.
const MOST_PARTS: u32 = 256;
/// The longest payload of a control frame (RFC 6455, 5.5).
const MOST_CONTROL: usize = 125;
/// A buffer larger than this is given back when nothing waits in it: ten thousand quiet sockets hold none.
const KEEP_BYTES: usize = 1024;

pub const BINARY: u8 = 2;
pub const CLOSE: u8 = 8;
pub const PING: u8 = 9;
pub const PONG: u8 = 10;

/// Why a connection ends: the code of the close frame and its reason, both for the other side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault {
    pub code: u16,
    pub reason: &'static str,
}

impl Fault {
    #[must_use]
    pub const fn protocol(reason: &'static str) -> Fault {
        Fault { code: 1002, reason }
    }
}

/// The value of `Sec-WebSocket-Accept` for a `Sec-WebSocket-Key`; `None` for a key that is not 16 bytes in base64.
#[must_use]
pub fn accept_key(key: &str) -> Option<String> {
    let bytes = key.as_bytes();
    let digit = |byte: &u8| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/');
    if bytes.len() != 24 || !bytes[..22].iter().all(digit) || &bytes[22..] != b"==" {
        return None;
    }
    Some(base64_encode(&sha1_digest(&[bytes, GUID.as_bytes()].concat())))
}

/// What the headers of an upgrade say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upgrade {
    /// The value of `Sec-WebSocket-Accept`.
    pub accept: String,
    /// The subprotocols, in the order of the client.
    pub protocols: Vec<String>,
}

/// Whether the request asks for a WebSocket at all.
#[must_use]
pub fn wants_upgrade(headers: &[(String, String)]) -> bool {
    has_word(headers, "Upgrade", "websocket")
}

fn values<'a>(headers: &'a [(String, String)], name: &'a str) -> impl Iterator<Item = &'a str> {
    headers.iter().filter(move |(have, _)| have.eq_ignore_ascii_case(name)).map(|(_, value)| value.trim())
}

fn has_word(headers: &[(String, String)], name: &str, word: &str) -> bool {
    values(headers, name).flat_map(|value| value.split(',')).any(|one| one.trim().eq_ignore_ascii_case(word))
}

/// Reads the headers of an upgrade (RFC 6455, 4.2.1). The origin is not looked at here.
///
/// # Errors
///
/// What is wrong with them, for a 400.
pub fn read_upgrade(headers: &[(String, String)]) -> Result<Upgrade, &'static str> {
    if !wants_upgrade(headers) || !has_word(headers, "Connection", "upgrade") {
        return Err("this address is a WebSocket");
    }
    let mut versions = values(headers, "Sec-WebSocket-Version");
    if versions.next() != Some("13") || versions.next().is_some() {
        return Err("the version of the WebSocket protocol is 13");
    }
    let mut keys = values(headers, "Sec-WebSocket-Key");
    let accept = keys.next().and_then(accept_key).filter(|_| keys.next().is_none()).ok_or("the key of the WebSocket is not one")?;
    // A body would be read as frames.
    if headers.iter().any(|(name, value)| name.eq_ignore_ascii_case("Transfer-Encoding") || (name.eq_ignore_ascii_case("Content-Length") && value.trim() != "0")) {
        return Err("an upgrade has no body");
    }
    let protocols = values(headers, "Sec-WebSocket-Protocol").flat_map(|value| value.split(',')).map(|one| one.trim().to_string()).filter(|one| !one.is_empty()).take(16).collect();
    Ok(Upgrade { accept, protocols })
}

/// What came from the other side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// A whole binary message.
    Message(Vec<u8>),
    Ping(Vec<u8>),
    Pong,
    /// The other side closes, with its code when it gave one.
    Close(Option<u16>),
}

/// Reads frames out of bytes that come in any cut.
#[derive(Debug)]
pub struct Reader {
    held: Vec<u8>,
    at: usize,
    /// The parts of a message that is not at its end, and how many there were.
    message: Option<(Vec<u8>, u32)>,
    /// The most bytes of one message.
    most: usize,
}

/// The head of a frame.
struct Head {
    last: bool,
    kind: u8,
    len: usize,
    mask: [u8; 4],
    /// The bytes of the head itself.
    size: usize,
}

impl Reader {
    #[must_use]
    pub fn new(most: usize) -> Reader {
        Reader { held: Vec::new(), at: 0, message: None, most }
    }

    /// Adds what was read. The caller reads all events that are in it before it adds more, so no more than one frame and one read is held.
    pub fn push(&mut self, bytes: &[u8]) {
        if self.at > 0 {
            self.held.drain(..self.at);
            self.at = 0;
        }
        self.held.extend_from_slice(bytes);
    }

    /// Whether a frame or a message has begun and is not at its end.
    #[must_use]
    pub fn is_inside(&self) -> bool {
        self.at < self.held.len() || self.message.is_some()
    }

    /// The bytes that are held.
    #[must_use]
    pub fn held(&self) -> usize {
        self.held.capacity() + self.message.as_ref().map_or(0, |(bytes, _)| bytes.capacity())
    }

    /// The head of the next frame, when all of it is there.
    fn head(&self) -> Result<Option<Head>, Fault> {
        let bytes = &self.held[self.at..];
        let [first, second, ..] = *bytes else { return Ok(None) };
        if first & 0x70 != 0 {
            return Err(Fault::protocol("a reserved bit is set"));
        }
        if second & 0x80 == 0 {
            return Err(Fault::protocol("the frame is not masked"));
        }
        let (last, kind) = (first & 0x80 != 0, first & 0x0F);
        let (len, at) = match second & 0x7F {
            126 => {
                let Some(raw) = bytes.get(2..4) else { return Ok(None) };
                let len = u64::from(u16::from_be_bytes([raw[0], raw[1]]));
                if len < 126 {
                    return Err(Fault::protocol("the length is not written the short way"));
                }
                (len, 4)
            }
            127 => {
                let Some(raw) = bytes.get(2..10) else { return Ok(None) };
                let len = raw.iter().fold(0u64, |sum, byte| (sum << 8) | u64::from(*byte));
                if len <= 0xFFFF || len >> 63 != 0 {
                    return Err(Fault::protocol("the length is not written the short way"));
                }
                (len, 10)
            }
            short => (u64::from(short), 2),
        };
        // Said before the payload comes: nothing of a frame that is too long is held.
        let so_far = if kind == 0 { self.message.as_ref().map_or(0, |(parts, _)| parts.len()) } else { 0 };
        let room = if kind >= CLOSE { MOST_CONTROL } else { self.most.saturating_sub(so_far) };
        if len > room as u64 {
            return Err(if kind >= CLOSE { Fault::protocol("the control frame is too long") } else { Fault { code: 1009, reason: "the message is too long" } });
        }
        let Some(mask) = bytes.get(at..at + 4) else { return Ok(None) };
        Ok(Some(Head { last, kind, len: usize::try_from(len).unwrap_or(usize::MAX), mask: [mask[0], mask[1], mask[2], mask[3]], size: at + 4 }))
    }

    /// The next event; `None` when more bytes are needed.
    ///
    /// # Errors
    ///
    /// [`Fault`]: the connection ends with it.
    pub fn next(&mut self) -> Result<Option<Event>, Fault> {
        loop {
            let Some(head) = self.head()? else { break };
            let from = self.at + head.size;
            let Some(payload) = self.held.get(from..from + head.len) else { break };
            let mut payload = payload.to_vec();
            unmask(&mut payload, head.mask);
            self.at = from + head.len;
            if head.kind >= CLOSE && !head.last {
                return Err(Fault::protocol("a control frame is in parts"));
            }
            match head.kind {
                0 => {
                    let Some((mut message, parts)) = self.message.take() else { return Err(Fault::protocol("a part of no message")) };
                    if parts >= MOST_PARTS {
                        return Err(Fault { code: 1008, reason: "the message has too many parts" });
                    }
                    message.extend_from_slice(&payload);
                    if head.last {
                        return Ok(Some(Event::Message(message)));
                    }
                    self.message = Some((message, parts + 1));
                }
                BINARY if self.message.is_some() => return Err(Fault::protocol("a message begins inside another one")),
                BINARY if head.last => return Ok(Some(Event::Message(payload))),
                BINARY => self.message = Some((payload, 1)),
                1 => return Err(Fault { code: 1003, reason: "the line has binary messages only" }),
                CLOSE => {
                    if payload.len() == 1 {
                        return Err(Fault::protocol("the close frame has half a code"));
                    }
                    return Ok(Some(Event::Close(payload.get(..2).map(|code| u16::from_be_bytes([code[0], code[1]])))));
                }
                PING => return Ok(Some(Event::Ping(payload))),
                PONG => return Ok(Some(Event::Pong)),
                _ => return Err(Fault::protocol("the kind of the frame is not known")),
            }
        }
        if self.at >= self.held.len() {
            self.at = 0;
            if self.held.capacity() > KEEP_BYTES {
                self.held = Vec::new();
            } else {
                self.held.clear();
            }
        }
        Ok(None)
    }
}

fn unmask(bytes: &mut [u8], mask: [u8; 4]) {
    let mut parts = bytes.chunks_exact_mut(4);
    for part in &mut parts {
        for (byte, key) in part.iter_mut().zip(mask) {
            *byte ^= key;
        }
    }
    for (byte, key) in parts.into_remainder().iter_mut().zip(mask) {
        *byte ^= key;
    }
}

/// Writes the head of a frame of the server (whole, not masked) for a payload of `len` bytes.
pub fn write_head(out: &mut Vec<u8>, kind: u8, len: usize) {
    out.push(0x80 | kind);
    match (u8::try_from(len), u16::try_from(len)) {
        (Ok(short), _) if short < 126 => out.push(short),
        (_, Ok(middle)) => {
            out.push(126);
            out.extend_from_slice(&middle.to_be_bytes());
        }
        _ => {
            out.push(127);
            out.extend_from_slice(&(len as u64).to_be_bytes());
        }
    }
}

/// A close frame with a code and a reason (at most 123 bytes of it).
pub fn write_close(out: &mut Vec<u8>, code: u16, reason: &str) {
    let mut end = reason.len().min(MOST_CONTROL - 2);
    while !reason.is_char_boundary(end) {
        end -= 1;
    }
    write_head(out, CLOSE, end + 2);
    out.extend_from_slice(&code.to_be_bytes());
    out.extend_from_slice(&reason.as_bytes()[..end]);
}

#[cfg(test)]
#[path = "ws_test.rs"]
mod tests;
