//! Real connections, made as azul's own endpoint makes them (dll/src/desktop/extra/iroh/engine.rs): QUIC to an
//! endpoint id, through a relay until a direct way is found, one stream for lasting messages and one for each
//! momentary one. What is lost, late, doubled and out of order is made here, above the connection.

use std::{
    collections::HashMap,
    str::FromStr,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{channel, Receiver, Sender},
        Arc, Mutex,
    },
    time::Duration,
};

use azul_room_core::find::Place;
use iroh::{
    endpoint::{presets, Connection},
    Endpoint, EndpointAddr, EndpointId, RelayMode, RelayUrl, SecretKey,
};
use tokio::{runtime::Runtime, sync::mpsc};

pub const ALPN: &[u8] = b"azlin-together/1";
const MAX: usize = 4 << 20;

pub enum Event {
    Up { handle: u64, node: [u8; 32] },
    Down { handle: u64 },
    Message { handle: u64, bytes: Vec<u8> },
}

/// What the way does to messages: of a thousand so many are lost, doubled, very late; the others take
/// `from` to `to` milliseconds.
#[derive(Clone, Copy)]
pub struct Noise {
    pub lost: u64,
    pub doubled: u64,
    pub late: u64,
    pub from: u64,
    pub to: u64,
}

struct Conn {
    conn: Connection,
    lasting: mpsc::UnboundedSender<Arc<[u8]>>,
}

pub struct Net {
    pub rt: Arc<Runtime>,
    pub endpoint: Endpoint,
    events: Receiver<Event>,
    tell: Sender<Event>,
    conns: Arc<Mutex<HashMap<u64, Conn>>>,
    next: Arc<AtomicU64>,
    off: Arc<AtomicBool>,
    noise: Noise,
    rng: u64,
    /// Of connections that ended.
    done: Arc<Mutex<(u64, u64)>>,
}

pub fn random(rng: &mut u64) -> u64 {
    *rng = rng.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *rng;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

pub fn runtime() -> Arc<Runtime> {
    Arc::new(tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("a runtime"))
}

/// Where `endpoint` can be reached now.
pub fn place(endpoint: &Endpoint) -> Place {
    let relay = endpoint.addr().relay_urls().next().map(|url| url.to_string());
    Place { node: endpoint.id().to_string(), relay }
}

/// An endpoint with a kept key, reachable through the public relays; `waits` until it is.
pub fn bind(rt: &Runtime, key: [u8; 32], alpn: &[u8], waits: bool) -> (Endpoint, Place) {
    bind_at(rt, key, alpn, waits, RelayMode::Default)
}

/// The same at one relay: a place that was written down once stays right.
pub fn bind_at(rt: &Runtime, key: [u8; 32], alpn: &[u8], waits: bool, relay: RelayMode) -> (Endpoint, Place) {
    rt.block_on(async {
        let endpoint = Endpoint::builder(presets::Minimal)
            .alpns(vec![alpn.to_vec()])
            .relay_mode(relay)
            .ca_tls_config(iroh::tls::CaTlsConfig::embedded())
            .secret_key(SecretKey::from_bytes(&key))
            .bind()
            .await
            .expect("an endpoint");
        if waits {
            let _ = tokio::time::timeout(Duration::from_secs(20), endpoint.online()).await;
        }
        let place = place(&endpoint);
        (endpoint, place)
    })
}

pub fn address(place: &Place) -> Option<EndpointAddr> {
    let addr = EndpointAddr::new(EndpointId::from_str(&place.node).ok()?);
    Some(match &place.relay {
        Some(relay) => addr.with_relay_url(RelayUrl::from_str(relay).ok()?),
        None => addr,
    })
}

fn adopt(
    conn: Connection,
    next: &AtomicU64,
    conns: &Arc<Mutex<HashMap<u64, Conn>>>,
    tell: &Sender<Event>,
    done: &Arc<Mutex<(u64, u64)>>,
) {
    let handle = next.fetch_add(1, Ordering::Relaxed);
    let (lasting, mut outbox) = mpsc::unbounded_channel::<Arc<[u8]>>();
    conns.lock().unwrap().insert(handle, Conn { conn: conn.clone(), lasting });
    let _ = tell.send(Event::Up { handle, node: *conn.remote_id().as_bytes() });
    let writer = conn.clone();
    tokio::spawn(async move {
        let Ok(mut stream) = writer.open_uni().await else { return };
        let _ = stream.set_priority(1);
        if stream.write_all(&[2]).await.is_err() {
            return;
        }
        while let Some(bytes) = outbox.recv().await {
            if stream.write_all(&(bytes.len() as u32).to_le_bytes()).await.is_err() || stream.write_all(&bytes).await.is_err() {
                return;
            }
        }
    });
    let (reader, say) = (conn.clone(), tell.clone());
    tokio::spawn(async move {
        while let Ok(mut stream) = reader.accept_uni().await {
            let say = say.clone();
            tokio::spawn(async move {
                let mut kind = [0u8; 1];
                if stream.read_exact(&mut kind).await.is_err() {
                    return;
                }
                if kind[0] == 1 {
                    if let Ok(bytes) = stream.read_to_end(MAX).await {
                        let _ = say.send(Event::Message { handle, bytes });
                    }
                    return;
                }
                let mut len = [0u8; 4];
                while stream.read_exact(&mut len).await.is_ok() {
                    let len = u32::from_le_bytes(len) as usize;
                    if len > MAX {
                        return;
                    }
                    let mut bytes = vec![0; len];
                    if stream.read_exact(&mut bytes).await.is_err() {
                        return;
                    }
                    let _ = say.send(Event::Message { handle, bytes });
                }
            });
        }
    });
    let (conns, tell, done) = (Arc::clone(conns), tell.clone(), Arc::clone(done));
    tokio::spawn(async move {
        conn.closed().await;
        let stats = conn.stats();
        {
            let mut done = done.lock().unwrap();
            done.0 += stats.udp_tx.bytes;
            done.1 += stats.udp_rx.bytes;
        }
        conns.lock().unwrap().remove(&handle);
        let _ = tell.send(Event::Down { handle });
    });
}

impl Net {
    pub fn new(rt: Arc<Runtime>, endpoint: Endpoint, noise: Noise, seed: u64) -> Net {
        let (tell, events) = channel();
        let net = Net {
            rt,
            endpoint,
            events,
            tell,
            conns: Arc::default(),
            next: Arc::new(AtomicU64::new(1)),
            off: Arc::default(),
            noise,
            rng: seed ^ 0x6e65_7400,
            done: Arc::default(),
        };
        let (endpoint, next, conns) = (net.endpoint.clone(), Arc::clone(&net.next), Arc::clone(&net.conns));
        let (tell, off, done) = (net.tell.clone(), Arc::clone(&net.off), Arc::clone(&net.done));
        net.rt.spawn(async move {
            while let Some(incoming) = endpoint.accept().await {
                let (next, conns, tell, off, done) = (next.clone(), conns.clone(), tell.clone(), off.clone(), done.clone());
                tokio::spawn(async move {
                    if let Ok(conn) = incoming.await {
                        if off.load(Ordering::Relaxed) {
                            conn.close(0u32.into(), b"off");
                        } else {
                            adopt(conn, &next, &conns, &tell, &done);
                        }
                    }
                });
            }
        });
        net
    }

    /// The next thing that happened, or nothing within `wait`.
    pub fn next(&self, wait: Duration) -> Option<Event> {
        self.events.recv_timeout(wait).ok()
    }

    pub fn dial(&self, place: &Place) {
        let Some(addr) = address(place).filter(|_| !self.off.load(Ordering::Relaxed)) else { return };
        let (endpoint, next, conns) = (self.endpoint.clone(), Arc::clone(&self.next), Arc::clone(&self.conns));
        let (tell, done) = (self.tell.clone(), Arc::clone(&self.done));
        self.rt.spawn(async move {
            if let Ok(Ok(conn)) = tokio::time::timeout(Duration::from_secs(12), endpoint.connect(addr, ALPN)).await {
                adopt(conn, &next, &conns, &tell, &done);
            }
        });
    }

    pub fn hang_up(&self, handle: u64) {
        if let Some(conn) = self.conns.lock().unwrap().get(&handle) {
            conn.conn.close(0u32.into(), b"bye");
        }
    }

    /// No network, or one again.
    pub fn set_off(&self, off: bool) {
        self.off.store(off, Ordering::Relaxed);
        if off {
            for conn in self.conns.lock().unwrap().values() {
                conn.conn.close(0u32.into(), b"off");
            }
        }
    }

    pub fn is_off(&self) -> bool {
        self.off.load(Ordering::Relaxed)
    }

    pub fn send(&mut self, handle: u64, bytes: &Arc<[u8]>, lasting: bool) {
        let chance = |rng: &mut u64, of: u64| random(rng) % 1000 < of;
        // (What goes over a stream is late, and neither lost nor doubled.)
        if !lasting && chance(&mut self.rng, self.noise.lost) {
            return;
        }
        let times = if !lasting && chance(&mut self.rng, self.noise.doubled) { 2 } else { 1 };
        for _ in 0..times {
            let span = self.noise.to.saturating_sub(self.noise.from).max(1);
            let mut wait = self.noise.from + random(&mut self.rng) % span;
            if chance(&mut self.rng, self.noise.late) {
                wait += 1_000 + random(&mut self.rng) % 3_000;
            }
            let (conns, bytes) = (Arc::clone(&self.conns), Arc::clone(bytes));
            self.rt.spawn(async move {
                tokio::time::sleep(Duration::from_millis(wait)).await;
                let conn = {
                    let conns = conns.lock().unwrap();
                    let Some(conn) = conns.get(&handle) else { return };
                    if lasting {
                        let _ = conn.lasting.send(bytes);
                        return;
                    }
                    conn.conn.clone()
                };
                if let Ok(mut stream) = conn.open_uni().await {
                    let _ = stream.write_all(&[1]).await;
                    let _ = stream.write_all(&bytes).await;
                    let _ = stream.finish();
                }
            });
        }
    }

    /// Bytes sent and received, with everything around them.
    pub fn bytes(&self) -> (u64, u64) {
        let done = *self.done.lock().unwrap();
        self.conns.lock().unwrap().values().fold(done, |all, c| {
            let stats = c.conn.stats();
            (all.0 + stats.udp_tx.bytes, all.1 + stats.udp_rx.bytes)
        })
    }

    /// Of the connections that are up: how many go directly, how many through a relay, and the longest way there and
    /// back in milliseconds.
    pub fn ways(&self) -> (usize, usize, u64) {
        let mut out = (0, 0, 0);
        for c in self.conns.lock().unwrap().values() {
            for path in c.conn.paths().iter().filter(|p| p.is_selected()) {
                if path.is_ip() {
                    out.0 += 1;
                } else {
                    out.1 += 1;
                }
                out.2 = out.2.max(path.rtt().as_millis() as u64);
            }
        }
        out
    }
}
