//! How much memory the peers of an endpoint may fill, counted in bytes: each connection for itself and all of them together, from its first byte
//! on, whoever it is. (Who a peer is only the app can say, and it says so after it has read what the peer sent.)
//!
//! Three things of a peer are held to a [`Room`]: its messages and its frames until the app has taken them, and what this side has for it until it
//! is sent. A peer always has a little room of its own ([`Size::own`]), which nobody can take from it; the rest comes from what all share
//! ([`Size::pool`]), of which one peer gets a part ([`Size::share`]). So strangers who fill the shared room slow a member down to his own room and
//! do not stop him. What has no room is not read: it waits with the sender.
//!
//! What the transport holds before it is read (a stream with a gap is never handed out) is bounded by the windows: a small one for everybody
//! ([`FIRST_WINDOW`]), a wide one for those the app dialed or listed, and for the first others ([`Limits::wide`]).

use std::{sync::Arc, time::Duration};

use iroh::endpoint::{Connection, QuicTransportConfig, VarInt};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore},
    time::Instant,
};

const KIB: usize = 1024;
const MIB: usize = 1024 * KIB;

/// What a message or a piece of a frame counts for besides its bytes: the event, its place in the queue.
pub(super) const OVERHEAD: usize = 512;
/// The most room of its own a peer has, bytes.
const MAX_OWN: usize = 256 * KIB;
/// What a connection may have on the way before it is known, bytes, and how many streams.
const FIRST_WINDOW: usize = 256 * KIB;
const FIRST_STREAMS: u32 = 16;

/// Handshakes at once, and how many of them before a peer has to show that its address is its own.
pub(super) const MAX_GREETING: usize = 64;
pub(super) const EASY_GREETING: usize = 16;
/// How long a handshake may take.
pub(super) const GREETING_TIME: Duration = Duration::from_secs(10);
/// Connections from others: so many in one moment, and so many more in each second. (Each leaves a trace in the transport for a minute.)
const BURST: f64 = 128.0;
const PER_SECOND: f64 = 16.0;

/// The bytes a second below which a large message is stuck, when others wait for the room it holds, and the time it has at least.
const STUCK_BELOW: u64 = 4 * 1024;
const STUCK_AFTER: Duration = Duration::from_secs(30);

/// How large the room for one thing is, bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Size {
    /// What each peer has for itself.
    pub(super) own: usize,
    /// The most one peer may have of the room of all.
    pub(super) share: usize,
    /// The room of all.
    pub(super) pool: usize,
}

/// The limits of one endpoint. They follow from the largest frame it takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Limits {
    /// The largest message or frame, bytes.
    pub(super) max_frame: usize,
    /// Connections from others at once. One that has ended counts until the app has taken what it sent.
    pub(super) seats: usize,
    /// The room for messages that came, and as much again for frames.
    pub(super) came: Size,
    /// The room for messages that go.
    pub(super) goes: Size,
    /// The wide window of a connection, bytes, and its streams at once.
    window: usize,
    streams: u32,
    /// So many connections from others that nobody has listed get it; those after them keep the first one, which is enough where the way is short.
    pub(super) wide: usize,
    /// What a connection may have sent that nobody has confirmed, bytes.
    unconfirmed: usize,
}

impl Limits {
    pub(super) fn of(max_frame: usize) -> Self {
        // (a semaphore counts to 512 Mi on a computer of 32 bits)
        let most = Semaphore::MAX_PERMITS.min(u32::MAX as usize);
        let max_frame = max_frame.min(most - OVERHEAD);
        let small = max_frame <= MIB;
        let own = max_frame.min(MAX_OWN) + OVERHEAD;
        // `times` of the largest frames, and at least `least`
        let room = |times: usize, least: usize| max_frame.saturating_mul(times).min(256 * MIB).max(least).max(max_frame + OVERHEAD);
        Limits {
            max_frame,
            seats: if small { 64 } else { 128 },
            came: Size { own, share: room(2, 4 * MIB), pool: room(4, 16 * MIB) },
            goes: Size { own, share: room(8, 4 * MIB), pool: room(16, 16 * MIB) },
            window: if small { MIB } else { 2 * MIB },
            streams: if small { 64 } else { 100 },
            wide: if small { 16 } else { 64 },
            unconfirmed: if small { MIB } else { 2 * MIB },
        }
    }

    /// What all peers from outside can fill together, bytes.
    #[cfg(test)]
    pub(super) fn total(&self) -> usize {
        let of = |size: &Size| self.seats * size.own + size.pool;
        2 * of(&self.came) + of(&self.goes) + self.seats * self.unconfirmed + self.wide * self.window + (self.seats - self.wide) * FIRST_WINDOW
    }
}

/// The transport of an endpoint: the first window for everybody. Nobody opens a bidirectional stream to this side (`request` opens its own), and
/// nobody sends datagrams: what came on them would only lie there.
pub(super) fn transport(limits: &Limits) -> QuicTransportConfig {
    QuicTransportConfig::builder()
        .max_concurrent_bidi_streams(VarInt::from_u32(0))
        .max_concurrent_uni_streams(VarInt::from_u32(FIRST_STREAMS))
        .receive_window(VarInt::from_u32(FIRST_WINDOW as u32))
        .send_window(limits.unconfirmed as u64)
        .datagram_receive_buffer_size(None)
        .build()
}

/// `conn` gets the wide window.
pub(super) fn widen(conn: &Connection, limits: &Limits) {
    conn.set_max_concurrent_uni_streams(VarInt::from_u32(limits.streams));
    conn.set_receive_window(VarInt::from_u32(limits.window as u32));
}

/// Something that happens once, and that anybody can wait for, before or after.
#[derive(Debug)]
pub(super) struct Once(Semaphore);

impl Default for Once {
    fn default() -> Self {
        Once(Semaphore::const_new(0))
    }
}

impl Once {
    pub(super) fn set(&self) {
        self.0.close();
    }

    pub(super) fn is_set(&self) -> bool {
        self.0.is_closed()
    }

    pub(super) async fn wait(&self) {
        let _closed = self.0.acquire().await;
    }
}

/// Room that is taken, until this is dropped.
#[derive(Debug, Default)]
pub(super) struct Taken {
    _own: Option<OwnedSemaphorePermit>,
    _shared: Option<[OwnedSemaphorePermit; 2]>,
}

/// The room of one peer for one thing.
#[derive(Debug)]
pub(super) struct Room {
    size: Size,
    own: Arc<Semaphore>,
    share: Arc<Semaphore>,
    pool: Arc<Semaphore>,
}

impl Room {
    /// (`pool` is the room of all, of `size.pool`.)
    pub(super) fn new(size: Size, pool: &Arc<Semaphore>) -> Self {
        Room { size, own: Arc::new(Semaphore::new(size.own)), share: Arc::new(Semaphore::new(size.share)), pool: pool.clone() }
    }

    /// Room for `bytes`, if there is some now.
    pub(super) fn try_take(&self, bytes: usize) -> Option<Taken> {
        let count = u32::try_from(bytes).ok()?;
        if let Ok(own) = self.own.clone().try_acquire_many_owned(count) {
            return Some(Taken { _own: Some(own), _shared: None });
        }
        let share = self.share.clone().try_acquire_many_owned(count).ok()?;
        let pool = self.pool.clone().try_acquire_many_owned(count).ok()?;
        Some(Taken { _own: None, _shared: Some([share, pool]) })
    }

    /// Room for `bytes`, when there is some. `None`: there never is.
    pub(super) async fn take(&self, bytes: usize) -> Option<Taken> {
        if let Some(taken) = self.try_take(bytes) {
            return Some(taken);
        }
        let count = u32::try_from(bytes).ok()?;
        let of_all = async {
            let share = self.share.clone().acquire_many_owned(count).await.ok()?;
            let pool = self.pool.clone().acquire_many_owned(count).await.ok()?;
            Some(Taken { _own: None, _shared: Some([share, pool]) })
        };
        match (self.is_own(bytes), bytes <= self.size.share) {
            (true, _) => tokio::select! {
                own = self.own.clone().acquire_many_owned(count) => Some(Taken { _own: Some(own.ok()?), _shared: None }),
                shared = of_all => shared,
            },
            (false, true) => of_all.await,
            (false, false) => None,
        }
    }

    /// Whether `bytes` have room without anybody else's doing.
    pub(super) fn is_own(&self, bytes: usize) -> bool {
        bytes <= self.size.own
    }

    /// Whether something as large as `bytes` could not have room of all now: others may be waiting for it.
    pub(super) fn is_short(&self, bytes: usize) -> bool {
        self.pool.available_permits() < bytes
    }

    /// What is taken of it, bytes.
    #[cfg(test)]
    pub(super) fn taken(&self) -> usize {
        self.size.own - self.own.available_permits() + self.size.share - self.share.available_permits()
    }
}

/// Whether a message is stuck: `got` bytes of it came since `began`. (Slow is not stuck, and it matters only when the room is short.)
pub(super) fn is_stuck(began: Instant, now: Instant, got: usize) -> bool {
    let time = now.saturating_duration_since(began);
    time >= STUCK_AFTER && (got as u64) < STUCK_BELOW.saturating_mul(time.as_secs())
}

/// How often it is looked at.
pub(super) const LOOK_AGAIN: Duration = Duration::from_secs(5);

/// How many connections from others are taken in a time.
#[derive(Debug)]
pub(super) struct Pace {
    left: f64,
    at: Instant,
}

impl Pace {
    pub(super) fn new(now: Instant) -> Self {
        Pace { left: BURST, at: now }
    }

    pub(super) fn may(&mut self, now: Instant) -> bool {
        self.left = (self.left + now.saturating_duration_since(self.at).as_secs_f64() * PER_SECOND).min(BURST);
        self.at = now;
        let may = self.left >= 1.0;
        if may {
            self.left -= 1.0;
        }
        may
    }
}

#[cfg(test)]
#[path = "limits_test.rs"]
mod limits_test;
