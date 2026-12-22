//! The keys of the session tickets of TLS 1.3: a visitor who comes back shows a ticket and is spared the certificate and its signature. The
//! new connection makes a key exchange of its own all the same (`psk_dhe_ke`, with the hybrid groups), so whoever finds out a ticket key
//! later cannot read what was said. He could pose as the server to a client that holds a ticket of that key, until the ticket is over.
//!
//! The server keeps no list of visitors: the ticket holds the session, sealed with a key that only the servers know. A key seals for six
//! hours and opens for twelve. It is made from the random source of the system, lives in memory, and is never written to a file or a log.
//! The servers of a network tell each other their keys over the link between them ([`Tickets::own`], [`Tickets::learn`]), so a visitor whose
//! server is gone is known at the next one. They hold the same certificates already, so no server learns more by it than it has.

use std::{
    collections::HashMap,
    fmt,
    sync::{Arc, PoisonError, RwLock},
    time::{Duration, Instant},
};

use azul_crypto::{
    aead::{aead_open, aead_seal, AeadAlg, KEY_BYTES},
    limits::Limits,
    rng::OsRng,
    Rng,
};
use rustls::server::ProducesTickets;
use zeroize::Zeroizing;

/// How long a key seals new tickets, and how long it opens old ones.
pub const SEALS: Duration = Duration::from_secs(6 * 3600);
pub const OPENS: Duration = Duration::from_secs(12 * 3600);
const ID_BYTES: usize = 8;
/// The most bytes of a ticket that are looked at.
const MOST_TICKET: usize = 4 * 1024;
/// The most servers of a network whose keys are held, and the most keys of one.
const MOST_SERVERS: usize = 64;
const MOST_KEYS: usize = 3;
static LABEL: &[u8] = b"azproxy tls ticket 1";

/// A key, on its way between two servers of a network. It is wiped when it is dropped.
#[derive(Clone)]
pub struct Key {
    id: [u8; ID_BYTES],
    key: Arc<Zeroizing<[u8; KEY_BYTES]>>,
    /// When it opens nothing any more.
    until: Instant,
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key(..)")
    }
}

impl Key {
    fn new(rng: &mut dyn Rng, now: Instant) -> Option<Key> {
        let (mut id, mut key) = ([0u8; ID_BYTES], Zeroizing::new([0u8; KEY_BYTES]));
        rng.fill(&mut id).ok()?;
        rng.fill(&mut key[..]).ok()?;
        Some(Key { id, key: Arc::new(key), until: now + OPENS })
    }

    /// The parts for the link to another server: the id, the key and the seconds that it still opens.
    #[must_use]
    pub fn parts(&self, now: Instant) -> ([u8; ID_BYTES], &[u8; KEY_BYTES], u64) {
        (self.id, &self.key, self.until.saturating_duration_since(now).as_secs())
    }

    /// The key of these parts. One that would open for longer than any key may is cut to that.
    #[must_use]
    pub fn from_parts(id: [u8; ID_BYTES], key: [u8; KEY_BYTES], seconds: u64, now: Instant) -> Key {
        Key { id, key: Arc::new(Zeroizing::new(key)), until: now + Duration::from_secs(seconds).min(OPENS) }
    }

    fn label(&self) -> Vec<u8> {
        [LABEL, &self.id].concat()
    }
}

#[derive(Default)]
struct Ring {
    /// The keys of this server, the newest last.
    own: Vec<Key>,
    /// The keys of the others, by server.
    others: HashMap<String, Vec<Key>>,
}

/// The tickets of this server.
#[derive(Default)]
pub struct Tickets {
    ring: RwLock<Ring>,
}

impl fmt::Debug for Tickets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Tickets(..)")
    }
}

impl Tickets {
    /// The key that seals now: a new one when there is none that is young enough.
    fn sealing(&self, now: Instant) -> Option<Key> {
        let young = |ring: &Ring| ring.own.last().filter(|key| key.until.saturating_duration_since(now) > OPENS - SEALS).cloned();
        if let Some(key) = young(&self.ring.read().unwrap_or_else(PoisonError::into_inner)) {
            return Some(key);
        }
        let mut ring = self.ring.write().unwrap_or_else(PoisonError::into_inner);
        if let Some(key) = young(&ring) {
            return Some(key);
        }
        let key = Key::new(&mut OsRng, now)?;
        ring.own.retain(|key| key.until > now);
        ring.own.push(key.clone());
        Some(key)
    }

    /// The keys of this server that open tickets now, for the other servers of its network. There is always one.
    #[must_use]
    pub fn own(&self, now: Instant) -> Vec<Key> {
        let _ = self.sealing(now);
        self.ring.read().unwrap_or_else(PoisonError::into_inner).own.iter().filter(|key| key.until > now).cloned().collect()
    }

    /// The keys of another server, in the place of the ones it told before.
    pub fn learn(&self, server: &str, keys: Vec<Key>) {
        let now = Instant::now();
        let mut ring = self.ring.write().unwrap_or_else(PoisonError::into_inner);
        ring.others.retain(|_, keys| keys.iter().any(|key| key.until > now));
        if ring.others.len() < MOST_SERVERS || ring.others.contains_key(server) {
            ring.others.insert(server.to_string(), keys.into_iter().take(MOST_KEYS).collect());
        }
    }

    /// A server left the network: its tickets open nothing here any more.
    pub fn forget(&self, server: &str) {
        self.ring.write().unwrap_or_else(PoisonError::into_inner).others.remove(server);
    }

    fn seal_at(&self, plain: &[u8], now: Instant) -> Option<Vec<u8>> {
        let key = self.sealing(now)?;
        let sealed = aead_seal(AeadAlg::XChaCha20Poly1305, &key.key[..], &key.label(), plain, &Limits::default(), &mut OsRng).ok()?;
        Some([&key.id[..], &sealed].concat())
    }

    fn open_at(&self, ticket: &[u8], now: Instant) -> Option<Vec<u8>> {
        let (id, sealed) = ticket.split_at_checked(ID_BYTES).filter(|_| ticket.len() <= MOST_TICKET)?;
        let key = {
            let ring = self.ring.read().unwrap_or_else(PoisonError::into_inner);
            // The id of a key is no secret: it stands at the start of every ticket.
            let key = ring.own.iter().chain(ring.others.values().flatten()).find(|key| key.id == id && key.until > now)?.clone();
            key
        };
        let plain = aead_open(AeadAlg::XChaCha20Poly1305, &key.key[..], &key.label(), sealed, &Limits::default()).ok()?;
        Some(plain.to_vec())
    }
}

impl ProducesTickets for Tickets {
    fn enabled(&self) -> bool {
        true
    }

    fn lifetime(&self) -> u32 {
        u32::try_from(SEALS.as_secs()).unwrap_or(0)
    }

    fn encrypt(&self, plain: &[u8]) -> Option<Vec<u8>> {
        self.seal_at(plain, Instant::now())
    }

    fn decrypt(&self, ticket: &[u8]) -> Option<Vec<u8>> {
        self.open_at(ticket, Instant::now())
    }
}

#[cfg(test)]
#[path = "tickets_test.rs"]
mod tests;
