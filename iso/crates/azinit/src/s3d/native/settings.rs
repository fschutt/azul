//! What the door is started with. `s3d::main_with` makes this once from the node's settings; nothing in
//! `native/` looks at the environment, a file or a static for a setting.

use std::net::UdpSocket;
use std::time::Duration;

use azlin_proto::budget::Budget;
use azlin_proto::contract4::native::{
    BYTES_IN_FLIGHT_MAX_BYTES, CONNECTIONS_PER_NODE, OPEN_STREAMS_PER_CONNECTION,
};
use azlin_proto::units::{ByteSize, Secs, Throughput};

/// The settings of the door.
#[derive(Debug)]
pub struct Settings {
    /// Open sockets, all on one address and port. Each gets a queue of its own.
    pub sockets: Vec<UdpSocket>,
    pub limits: Limits,
}

/// How much one node takes from its clients at the same time, and how long it waits for them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Open connections, all together. The one after them is refused.
    pub connections: usize,
    /// Connections that have not said who they are (`hello`), all together.
    pub strangers: usize,
    /// The same from one address; an IPv6 client counts by the first half of its address.
    pub strangers_of_one_address: usize,
    /// So many strangers may stand there before a new one first has to show that it gets packets at the
    /// address it writes on them. Below that a connection costs one round trip less.
    pub strangers_on_trust: usize,
    /// The same from one address.
    pub strangers_on_trust_of_one_address: usize,
    /// Questions at the same time on a connection that has not said who it is.
    pub streams_of_a_stranger: u32,
    /// Questions at the same time on every other connection.
    pub streams: u32,
    pub window: Window,
    /// How long a connection has for the key exchange, and then again for the first bytes and the
    /// header of each question.
    pub handshake: Duration,
    /// How long the node takes at most to prove itself.
    pub proof: Duration,
    pub header: Duration,
    /// How long a connection may stay a stranger.
    pub stranger: Duration,
    /// A connection on which nothing moves for this long is over.
    pub idle: Duration,
    /// How long the last answer of a connection has to arrive before the connection is closed.
    pub farewell: Duration,
    /// How slowly a body may come, and an answer be taken.
    pub pace: Budget,
}

/// How many bytes may be under way on one connection.
///
/// What a client has sent and the node has not read yet lies in the memory of the node, and so does
/// what the node has sent and the client has not confirmed. So a connection begins with little, gets
/// more while something large moves, and gives it back afterwards. What all of them get together has an
/// end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    /// Of every connection, in each direction.
    pub small: ByteSize,
    /// The least that a transfer gets on top, however short the way is.
    pub large_from: ByteSize,
    /// The most, however long the way is.
    pub large_to: ByteSize,
    /// The speed one connection should reach: the window is what fits on the way at this speed.
    pub speed: Throughput,
    /// What all connections of the node get on top, together.
    pub all: ByteSize,
}

const MINUTE: Secs = Secs::new(60);

/// A body, or an answer: a minute of silence ends it, and after two minutes less than 8 KiB/s in a
/// minute. There is no limit for the whole: a slow line is not a fault.
const PACE: Budget = Budget {
    idle: MINUTE,
    total: None,
    floor: Some(Throughput::kib_per_sec(8)),
    window: MINUTE,
    grace: Secs::new(120),
    max: ByteSize::MAX,
};

impl Limits {
    /// The limits of a server with this much memory.
    #[must_use]
    pub fn for_memory(memory: ByteSize) -> Limits {
        // An idle connection costs some 20 KiB (its keys and its tables), and one that somebody fills on
        // purpose its two small windows.
        let fits = memory.pieces(ByteSize::kib(256));
        let connections = usize::try_from(fits.clamp(256, CONNECTIONS_PER_NODE)).unwrap_or(256);
        let strangers = (connections / 8).min(4096);
        Limits {
            connections,
            strangers,
            strangers_of_one_address: (strangers / 4).min(256),
            strangers_on_trust: strangers / 4,
            strangers_on_trust_of_one_address: 8,
            streams_of_a_stranger: 4,
            streams: u32::try_from(OPEN_STREAMS_PER_CONNECTION).unwrap_or(256),
            window: Window {
                small: ByteSize::kib(64),
                large_from: ByteSize::mib(2),
                large_to: ByteSize::new(BYTES_IN_FLIGHT_MAX_BYTES),
                speed: Throughput::mbit_per_sec(2500),
                all: ByteSize::new(memory.get() / 8).max(ByteSize::mib(64)),
            },
            handshake: Duration::from_secs(10),
            proof: Duration::from_secs(5),
            header: Duration::from_secs(10),
            stranger: Duration::from_secs(30),
            idle: Duration::from_secs(60),
            farewell: Duration::from_secs(5),
            pace: PACE,
        }
    }
}
