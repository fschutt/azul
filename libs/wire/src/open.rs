//! How a connection of `azlin/1` opens and how it ends.
//!
//! 1. The client connects over QUIC with TLS 1.3 and hybrid key exchange, and both sides name [`ALPN`]. The node's TLS key is a raw public key
//!    (RFC 7250) that is new at each start of the node. It proves nothing. There are no tickets and no data before the handshake is over.
//! 2. The node opens its first unidirectional stream, writes its proof (`azlin_mesh::proof`) and finishes the stream. The proof is signed with
//!    the node's own keys over the exporter of this connection, a value that only its two ends know.
//! 3. The client reads the proof and compares the node with the one that it wanted. Until then it opens no stream and sends nothing: a server
//!    in the middle learns that somebody called, and not who.
//! 4. The client sends `hello`, with a signature over the same exporter (`azlin_regbase::hello_message`) or as a stranger, and then its other
//!    questions, one on each bidirectional stream. Somebody who passes this `hello` on has another connection and so another exporter, and the
//!    signature does not hold there.
//!
//! A node may refuse a question before it has read the body. It writes its answer, finishes the stream, and stops the rest with the number of
//! the same status ([`End`]). The body of an `object_get` that breaks off ends with a reset and never with a finish, so a client does not take
//! half of a pack for the whole.

use azlin_contract::native::Status;

/// The name of the protocol in TLS.
pub static ALPN: &[u8] = b"azlin/1";

/// With which number a stream or a connection ends: the application error code of QUIC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// 0. Everything was said.
    Ordinary,
    /// The number of a status that is not `ok`.
    Refused(Status),
}

impl End {
    #[must_use]
    pub const fn of(status: Status) -> End {
        match status {
            Status::Ok => End::Ordinary,
            status => End::Refused(status),
        }
    }

    #[must_use]
    pub const fn number(self) -> u32 {
        match self {
            End::Ordinary => 0,
            End::Refused(status) => status.number() as u32,
        }
    }

    /// Nothing for a number that this protocol does not have. The other side is broken then, or no node.
    #[must_use]
    pub fn from_number(number: u64) -> Option<End> {
        Status::from_number(u16::try_from(number).ok()?).map(End::of)
    }
}
