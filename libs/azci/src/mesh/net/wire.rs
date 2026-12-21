//! The frames on a stream of the mesh, and nothing else: `[kind u8][length u32 big endian][payload]`. Kind 1 is one JSON
//! message (a request, an answer, a signed job), kind 2 is a piece of a job's log, kind 3 such a piece compressed. All are capped: a peer that sends more
//! than the cap gets the stream closed and an error, never a crash. Peer input is never unwrapped.

use iroh::endpoint::{RecvStream, SendStream};
use serde_json::Value;

use super::{limits::*, util::s};

const KIND_JSON: u8 = 1;
const KIND_LOG: u8 = 2;
/// A piece of a log, compressed with zstd.
const KIND_PACKED: u8 = 3;
/// The most bytes of a log in one compressed piece. The receiver makes room for so many and no more.
pub const PACKED_CHUNK: usize = 256 << 10;

/// What arrived on a stream.
#[derive(Debug)]
pub enum Frame {
    Json(Value),
    Log(Vec<u8>),
}

async fn send_frame(send: &mut SendStream, kind: u8, payload: &[u8], cap: usize) -> Result<(), String> {
    if payload.len() > cap {
        return Err(format!("a message of {} bytes is over the cap of {cap} bytes", payload.len()));
    }
    let mut head = [0u8; 5];
    head[0] = kind;
    head[1..5].copy_from_slice(&(payload.len() as u32).to_be_bytes());
    send.write_all(&head).await.map_err(s)?;
    send.write_all(payload).await.map_err(s)
}

/// Sends one JSON message.
pub async fn send_json(send: &mut SendStream, value: &Value) -> Result<(), String> {
    let bytes = serde_json::to_vec(value).map_err(s)?;
    send_frame(send, KIND_JSON, &bytes, MAX_CONTROL).await
}

/// Sends a piece of a log, cut into messages of at most [`LOG_CHUNK`] bytes.
pub async fn send_log(send: &mut SendStream, bytes: &[u8]) -> Result<(), String> {
    for piece in bytes.chunks(LOG_CHUNK) {
        send_frame(send, KIND_LOG, piece, LOG_CHUNK).await?;
    }
    Ok(())
}

/// Sends a piece of a log compressed: what does not get smaller goes as it is.
pub async fn send_log_packed(send: &mut SendStream, bytes: &[u8]) -> Result<(), String> {
    for piece in bytes.chunks(PACKED_CHUNK) {
        match pack(piece) {
            Some(small) => send_frame(send, KIND_PACKED, &small, PACKED_CHUNK).await?,
            None => send_log(send, piece).await?,
        }
    }
    Ok(())
}

/// `piece` compressed, when that makes it smaller.
pub fn pack(piece: &[u8]) -> Option<Vec<u8>> {
    zstd::bulk::compress(piece, 3).ok().filter(|small| small.len() < piece.len())
}

/// A compressed piece as it was. More than [`PACKED_CHUNK`] bytes are refused before they are written.
pub fn unpack(small: &[u8]) -> Result<Vec<u8>, String> {
    zstd::bulk::decompress(small, PACKED_CHUNK).map_err(|e| format!("a compressed log message: {e}"))
}

/// The next frame. An error is a closed stream, a frame over its cap or a message that is no JSON.
pub async fn recv_frame(recv: &mut RecvStream) -> Result<Frame, String> {
    let mut head = [0u8; 5];
    recv.read_exact(&mut head).await.map_err(s)?;
    let len = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
    match head[0] {
        KIND_JSON => {
            if len > MAX_CONTROL {
                return Err(format!("a message of {len} bytes is over the cap of {MAX_CONTROL} bytes"));
            }
            let mut bytes = vec![0u8; len];
            recv.read_exact(&mut bytes).await.map_err(s)?;
            serde_json::from_slice(&bytes).map(Frame::Json).map_err(|e| format!("a message that is no JSON: {e}"))
        }
        KIND_LOG => {
            if len > LOG_CHUNK {
                return Err(format!("a log message of {len} bytes is over the cap of {LOG_CHUNK} bytes"));
            }
            let mut bytes = vec![0u8; len];
            recv.read_exact(&mut bytes).await.map_err(s)?;
            Ok(Frame::Log(bytes))
        }
        KIND_PACKED => {
            if len > PACKED_CHUNK {
                return Err(format!("a compressed log message of {len} bytes is over the cap of {PACKED_CHUNK} bytes"));
            }
            let mut bytes = vec![0u8; len];
            recv.read_exact(&mut bytes).await.map_err(s)?;
            unpack(&bytes).map(Frame::Log)
        }
        other => Err(format!("a frame of kind {other}, which this AzCI does not know")),
    }
}

/// The next frame, which must be a JSON message.
pub async fn recv_json(recv: &mut RecvStream) -> Result<Value, String> {
    match recv_frame(recv).await? {
        Frame::Json(value) => Ok(value),
        Frame::Log(_) => Err("a log message where a request was expected".to_string()),
    }
}

/// A text field of a message.
pub fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value.get(key).and_then(Value::as_str).ok_or_else(|| format!("the message has no text {key:?}"))
}

#[cfg(test)]
#[path = "wire_test.rs"]
mod tests;
