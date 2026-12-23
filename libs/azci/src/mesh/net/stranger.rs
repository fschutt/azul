//! The words with a machine that is no member yet. It can ask two things, which network this is and to join it (`pair.rs`), on a protocol of its own:
//! the protocol of the members (`link.rs`) answers nobody who has not proved that the signed list names him.
//!
//! A message is four bytes of length and JSON. There is no other kind, and the first one of a stream has at most [`MOST_ASKED`] bytes.

use iroh::endpoint::{Connection, RecvStream, SendStream};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;

/// The protocol. The number changes with a protocol that does not read the old one.
pub static ALPN: &[u8] = b"azci/join/2";
/// The most bytes of a message of the machine that asks: its public keys and one signature are in it.
pub const MOST_ASKED: usize = 64 << 10;
/// The most bytes of an answer: the signed list and the public keys of the owner are in it.
pub const MOST_ANSWERED: usize = 256 << 10;

/// What a machine that is no member asks.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum Asks {
    /// Which network is this?
    About,
    /// Let me in: see the protocol in `pair.rs`.
    Join { about: Value, keys: String, commit: String, net: Option<Net>, listen: Option<u16> },
    /// The nonce that `commit` promised, and the signature of the transcript.
    Reveal { nonce: String, sig: String },
    #[serde(other)]
    NotKnown,
}

/// A network by its name and its short id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Net {
    pub name: String,
    pub id: String,
}

/// What it is told.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum Tells {
    About { net: Net, members: usize, machine: String, id: String },
    Nonce { nonce: String, machine: String, id: String },
    /// A person accepted it. `list` is the signed list with the machine in it, `owner` the public keys of its owner.
    Accepted { list: String, owner: String, hints: Value },
    /// Nobody accepted it, or it cannot be asked for: why.
    Refused { why: String },
    #[serde(other)]
    NotKnown,
}

/// 32 bytes that only the two ends of this connection have: a machine in the middle has two connections, which give two others. The signature of a machine that
/// joins covers them.
pub fn bind_of(conn: &Connection) -> Result<[u8; 32], String> {
    let mut bytes = [0u8; 32];
    conn.export_keying_material(&mut bytes, b"EXPORTER-azci-join-2", &[]).map_err(|_| "the connection gives no exporter".to_string())?;
    Ok(bytes)
}

pub async fn send(stream: &mut SendStream, message: &impl Serialize) -> Result<(), String> {
    let bytes = serde_json::to_vec(message).map_err(|e| e.to_string())?;
    let length = u32::try_from(bytes.len()).ok().filter(|_| bytes.len() <= MOST_ANSWERED).ok_or_else(|| format!("a message of {} bytes is too long", bytes.len()))?;
    stream.write_all(&length.to_be_bytes()).await.map_err(|e| e.to_string())?;
    stream.write_all(&bytes).await.map_err(|e| e.to_string())
}

pub async fn receive<T: DeserializeOwned>(stream: &mut RecvStream, most: usize) -> Result<T, String> {
    let mut length = [0u8; 4];
    stream.read_exact(&mut length).await.map_err(|e| e.to_string())?;
    let length = usize::try_from(u32::from_be_bytes(length)).ok().filter(|length| *length <= most).ok_or_else(|| format!("a message of more than {most} bytes"))?;
    let mut bytes = vec![0u8; length];
    stream.read_exact(&mut bytes).await.map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|e| format!("a message that cannot be read: {e}"))
}
