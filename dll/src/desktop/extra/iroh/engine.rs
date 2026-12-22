//! Tokio-backed iroh transport engine behind `IrohEndpoint`.
//!
//! Wire format (little-endian):
//! - Frame stream (one unidirectional QUIC stream per frame): `[1][track u32][sequence u64][payload..FIN]`
//! - Message stream (one unidirectional QUIC stream per direction): `[2]` followed by `[sequence u64][len u32][payload]`
//! - [`Engine::request`]: opens a bidirectional stream on a cached per-peer connection and reads until peer FIN.

use std::{
    collections::{BTreeMap, VecDeque},
    net::{Ipv4Addr, SocketAddr},
    ops::Bound,
    str::FromStr,
    sync::{
        atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering},
        Arc, Mutex, MutexGuard, OnceLock, PoisonError,
    },
};

use iroh::{
    address_lookup::UserData,
    endpoint::{presets, Connection, QuicTransportConfig, ReadToEndError, RecvStream, SendStream, VarInt},
    Endpoint, EndpointAddr, EndpointId, RelayMode, RelayUrl, SecretKey, Watcher,
};
use iroh_tickets::endpoint::EndpointTicket;
use tokio::{
    runtime::Runtime,
    sync::{mpsc, Notify, OwnedSemaphorePermit, Semaphore},
    task::JoinSet,
};

use azul_core::tls::TrustRoots;

use super::{
    discovery::{self, Held, LocalDiscovery, LocalDiscoveryState, Wanted},
    nearby::{advertised_text, Nearby, NearbyPeer, MAX_ADVERTISED_BYTES, MAX_NEARBY_PEERS},
    platform::{require_context, OsPlatform, Platform},
    types::{IrohConfig, IrohEvent, IrohEventKind, IrohPeerStats, IrohRelayMode},
};

const FRAME_STREAM: u8 = 1;
const MESSAGE_STREAM: u8 = 2;
/// QUIC send priority of a track's frames unless `set_track_priority` changed it. Higher goes
/// first when the link cannot carry everything at once.
const FRAME_PRIORITY: i32 = 0;
/// QUIC send priority of the message stream unless `set_message_priority` changed it: above
/// frames, so a reliable message is not held back by a stale frame.
const MESSAGE_PRIORITY: i32 = 1;
const CLOSED_BY_APP: u32 = 0;
const PROTOCOL_VIOLATION: u32 = 1;
/// The close code of a connection from a peer not in the allowed list.
const NOT_ALLOWED: u32 = 2;
/// The close code of a connection past [`MAX_PEERS`].
const TOO_MANY: u32 = 3;
/// How much of one peer's messages waits for the app, KiB; a message that is larger waits alone. The rest waits with the sender: its stream is
/// not read on until the app has taken some, so a peer that sends faster than the app reads (or that means harm) does not fill the memory.
/// (There is no sum over all peers: a peer that announces a long message and never sends it would hold the others' share of it.)
const MAX_WAITING_KIB: usize = 4 * 1024;
/// How much of one peer's frames is being read or waits for the app, KiB (two of the largest there may be, when that is more). A frame that has
/// no room is lost, as a frame may be: the next one is newer.
const MAX_FRAME_KIB: usize = 32 * 1024;
/// What a message counts for at least, KiB: many small ones are work too.
const MIN_MESSAGE_KIB: usize = 16;
/// Past this many events that wait for the app, errors are not told any more.
const MAX_WAITING_EVENTS: usize = 4_096;
/// Connections from others at once; one more is closed as it comes. One that has ended counts until the app has taken all it had sent, so that
/// one that comes, fills its room and goes, again and again, fills no memory either (and no message that has arrived is ever dropped for it).
const MAX_PEERS: usize = 128;
/// Tracks of one peer that are remembered; one more takes the place of the one that has been quiet longest.
const MAX_TRACKS: usize = 256;
/// How long [`Engine::disconnect`] waits for the messages that were sent before it to arrive.
const LAST_WORDS: std::time::Duration = std::time::Duration::from_millis(if cfg!(test) { 5_000 } else { 300 });
/// How long a request waits for the connection to its peer (inside the request's own time).
const REQUEST_CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

fn runtime() -> Result<&'static Runtime, String> {
    static RUNTIME: OnceLock<Result<Runtime, String>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("azul-iroh")
                .enable_all()
                .build()
                .map_err(|e| format!("could not start the iroh runtime: {e}"))
        })
        .as_ref()
        .map_err(Clone::clone)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The endpoint ids of `peers` (an endpoint id each, surrounding space ignored).
fn endpoint_ids(
    peers: impl IntoIterator<Item = impl AsRef<str>>,
) -> Result<std::collections::BTreeSet<EndpointId>, String> {
    peers
        .into_iter()
        .map(|peer| {
            let peer = peer.as_ref().trim();
            EndpointId::from_str(peer)
                .map_err(|e| format!("{peer:?} is not an endpoint id: {e}"))
        })
        .collect()
}

/// An advertised text (already cleaned and cut by [`advertised_text`]) as iroh's user data;
/// `None` for no text.
fn user_data_of(text: &str) -> Option<UserData> {
    if text.is_empty() {
        None
    } else {
        text.parse::<UserData>().ok()
    }
}

/// Starts local-network discovery as `config` asks (`discovery::wanted`): what it came to, and what
/// it keeps alive. A failure is a state, never an error of the bind.
fn start_local_discovery(
    config: &IrohConfig,
    endpoint: &Endpoint,
    discovery: &dyn LocalDiscovery,
    ignored: &Arc<AtomicU64>,
    nearby: &Arc<Nearby>,
) -> (LocalDiscoveryState, Option<Held>) {
    let announce = match discovery::wanted(config) {
        Wanted::Off => return (LocalDiscoveryState::Off, None),
        Wanted::Look => false,
        Wanted::LookAndAnnounce => discovery.can_announce(),
    };
    match discovery.start(endpoint, announce, ignored, nearby) {
        Ok(held) => (LocalDiscoveryState::On { announcing: announce }, held),
        Err(reason) => (LocalDiscoveryState::Unavailable(reason), None),
    }
}

/// Builds custom TLS trust roots for relays, lookups, and DoH without falling back to public CAs.
fn ca_tls_config(roots: &TrustRoots) -> Result<iroh::tls::CaTlsConfig, String> {
    Ok(iroh::tls::CaTlsConfig::custom_roots(roots.certificates()?))
}

pub(super) struct Engine {
    endpoint: Endpoint,
    alpn: Vec<u8>,
    state: Arc<State>,
    /// What local-network discovery does for this endpoint (`IrohConfig::local_discovery`).
    local: LocalDiscoveryState,
    /// The announced addresses that local discovery did not use (`discovery::sanitised`).
    ignored: Arc<AtomicU64>,
    /// The endpoints on the local network, as local discovery heard them.
    nearby: Arc<Nearby>,
    /// The length of the advertised text before it was cut to what an announcement holds
    /// (`nearby::advertised_text`); 0 when it was not cut.
    advertised_cut: AtomicU64,
    /// What local discovery keeps alive until the engine is dropped (Android's multicast lock).
    _held: Option<Held>,
}

#[derive(Default)]
struct State {
    max_frame: usize,
    events: Mutex<VecDeque<Waiting>>,
    /// The places of the connections from others ([`MAX_PEERS`]).
    seats: Seats,
    /// The newest frame of each track that the app has not taken, with its room.
    frames: Mutex<BTreeMap<(u64, u32), (IrohEvent, Vec<OwnedSemaphorePermit>)>>,
    /// [`Engine::close`] was called. (Set and read under the lock of the peers.)
    closed: AtomicBool,
    frame_cursor: Mutex<(u64, u32)>,
    peers: Mutex<BTreeMap<u64, Arc<Peer>>>,
    next_peer: AtomicU64,
    frame_sequences: Mutex<BTreeMap<u32, u64>>,
    message_sequence: AtomicU64,
    priorities: Arc<Priorities>,
    /// The connections of `request`, one per peer: no events, no frames, kept until they close.
    requests: Mutex<BTreeMap<EndpointId, Connection>>,
    /// The peers an incoming connection is accepted from; `None`: every peer
    /// (`IrohConfig::allowed_peers`, `IrohEndpoint::set_allowed_peers`).
    allowed: Mutex<Option<std::collections::BTreeSet<EndpointId>>>,
}

/// The places of the connections from others.
struct Seats(Arc<Semaphore>);

impl Default for Seats {
    fn default() -> Self {
        Self(Arc::new(Semaphore::new(MAX_PEERS)))
    }
}

/// An event that waits for the app, and what it holds until the app takes it.
struct Waiting {
    event: IrohEvent,
    place: Option<Place>,
}

/// The place of an event: a message's share of the peer's room, and the peer's seat, which is free when the last of its events is taken.
struct Place {
    _room: Option<OwnedSemaphorePermit>,
    _seat: Option<Arc<OwnedSemaphorePermit>>,
}

struct Peer {
    id: u64,
    conn: Connection,
    tracks: Mutex<BTreeMap<u32, Arc<Slot>>>,
    messages: mpsc::UnboundedSender<(u64, Vec<u8>)>,
    /// `disconnect` was called: what is queued is sent, and the connection closed.
    leaving: Notify,
    /// Room for received messages the app has not taken yet, KiB.
    room: Arc<Semaphore>,
    /// Room for its frames, KiB.
    frame_room: Arc<Semaphore>,
    /// `disconnect` was called: nothing more of the peer reaches the app. (Set and read under the lock of the events.)
    cut: AtomicBool,
    /// Its place among the connections from others (none: this side connected).
    seat: Option<Arc<OwnedSemaphorePermit>>,
    /// The newest frame of each track: its number, and when it came (a count).
    newest: Mutex<BTreeMap<u32, (u64, u64)>>,
    frames_sent: AtomicU64,
    frames_received: AtomicU64,
    frames_skipped: AtomicU64,
    /// The endpoint's send priorities.
    priorities: Arc<Priorities>,
    /// Messages accepted by `send_message` and not yet written to the message stream.
    messages_queued: AtomicU64,
    /// Their payload bytes.
    message_bytes_queued: AtomicU64,
}

#[derive(Default)]
struct Slot {
    pending: Mutex<Option<Outbound>>,
    wake: Notify,
}

struct Outbound {
    sequence: u64,
    data: Arc<[u8]>,
}

/// The send priorities of one endpoint, shared by all its connections: per track for frames,
/// one for the message stream.
struct Priorities {
    tracks: Mutex<BTreeMap<u32, i32>>,
    messages: AtomicI32,
}

impl Default for Priorities {
    fn default() -> Self {
        Priorities {
            tracks: Mutex::default(),
            messages: AtomicI32::new(MESSAGE_PRIORITY),
        }
    }
}

impl Priorities {
    /// The priority a new frame stream of `track` is opened at.
    fn frame(&self, track: u32) -> i32 {
        lock(&self.tracks)
            .get(&track)
            .copied()
            .unwrap_or(FRAME_PRIORITY)
    }

    /// The priority of the message stream.
    fn message(&self) -> i32 {
        self.messages.load(Ordering::Relaxed)
    }

    fn set_track(&self, track: u32, priority: i32) {
        lock(&self.tracks).insert(track, priority);
    }

    fn set_messages(&self, priority: i32) {
        self.messages.store(priority, Ordering::Relaxed);
    }
}

impl Engine {
    pub(super) fn bind(config: &IrohConfig) -> Result<Engine, String> {
        Self::bind_with(config, &*discovery::platform())
    }

    /// [`Engine::bind`] with the local-network discovery `discovery` (the system's, or a test's).
    pub(super) fn bind_with(
        config: &IrohConfig,
        discovery: &dyn LocalDiscovery,
    ) -> Result<Engine, String> {
        Self::bind_on(config, discovery, &OsPlatform)
    }

    /// [`Engine::bind_with`] on the platform `platform` (the system's, or a test's): before anything
    /// runs, a platform that has not got what the engine needs refuses (see `platform`).
    pub(super) fn bind_on(
        config: &IrohConfig,
        discovery: &dyn LocalDiscovery,
        platform: &dyn Platform,
    ) -> Result<Engine, String> {
        require_context(platform)?;
        let runtime = runtime()?;
        let alpn = config.alpn.as_str().as_bytes().to_vec();
        if alpn.is_empty() {
            return Err("IrohConfig.alpn is empty".to_string());
        }
        let relay_mode = match config.relay_mode {
            IrohRelayMode::Disabled => RelayMode::Disabled,
            IrohRelayMode::Default => RelayMode::Default,
            IrohRelayMode::Custom => {
                let url = config.relay_url.as_str();
                let url = RelayUrl::from_str(url)
                    .map_err(|e| format!("invalid relay url {url:?}: {e}"))?;
                RelayMode::custom([url])
            }
        };
        if config.relay_only && config.relay_mode == IrohRelayMode::Disabled {
            return Err(
                "IrohConfig.relay_only needs a relay: relay_mode Default or Custom".to_string(),
            );
        }
        let mut builder = Endpoint::builder(presets::Minimal)
            .alpns(vec![alpn.clone()])
            .relay_mode(relay_mode)
            // nobody opens a bidirectional stream to this side (`request` opens its own): what is sent on one would only lie there
            .transport_config(QuicTransportConfig::builder().max_concurrent_bidi_streams(VarInt::from_u32(0)).build())
            .ca_tls_config(ca_tls_config(&config.trust_roots)?);
        let allowed = match config.allowed_peers.as_ref() {
            Some(peers) => Some(endpoint_ids(peers.as_ref().iter().map(azul_css::AzString::as_str))?),
            None => None,
        };
        let key = config.secret_key.as_ref();
        if !key.is_empty() {
            let key: &[u8; 32] = key.try_into().map_err(|_| {
                format!("IrohConfig.secret_key must be 32 bytes, got {}", key.len())
            })?;
            builder = builder.secret_key(SecretKey::from_bytes(key));
        }
        if config.relay_only {
            // No IP transport: no UDP socket, no direct address in the ticket, no hole punching
            // (and no QUIC address discovery, which needs one). The relay carries every packet;
            // `port` names a UDP socket, so it does not apply.
            builder = builder.clear_ip_transports();
        } else if config.port != 0 {
            builder = builder
                .bind_addr(SocketAddr::from((Ipv4Addr::UNSPECIFIED, config.port)))
                .map_err(|e| format!("invalid port {}: {e}", config.port))?;
        }
        // What the endpoint says about itself on the local network: published to the local
        // lookups only (the endpoint has no others), and only while discovery announces it.
        let advertised = advertised_text(config.advertised.as_str());
        if let Some(user_data) = user_data_of(&advertised.text) {
            builder = builder.user_data_for_address_lookup(user_data);
        }
        let ignored = Arc::new(AtomicU64::new(0));
        // Local discovery starts inside the runtime (its lookups spawn tasks on it); a network
        // that refuses it leaves the endpoint as it was, bound without it.
        let (endpoint, local, held, nearby) = runtime.block_on(async {
            let endpoint = builder
                .bind()
                .await
                .map_err(|e| format!("could not bind the endpoint: {e}"))?;
            let nearby = Arc::new(Nearby::new(endpoint.id()));
            let (local, held) =
                start_local_discovery(config, &endpoint, discovery, &ignored, &nearby);
            Ok::<_, String>((endpoint, local, held, nearby))
        })?;
        let state = Arc::new(State {
            max_frame: config.max_frame_bytes as usize,
            next_peer: AtomicU64::new(1),
            allowed: Mutex::new(allowed),
            ..State::default()
        });
        runtime.spawn(accept_connections(endpoint.clone(), state.clone()));
        runtime.spawn(announce_ready(endpoint.clone(), state.clone()));
        Ok(Engine {
            endpoint,
            alpn,
            state,
            local,
            ignored,
            nearby,
            advertised_cut: AtomicU64::new(advertised.cut_from.map_or(0, |n| n as u64)),
            _held: held,
        })
    }

    /// Updates local-network advertised text (`IrohConfig::advertised`); an empty string clears it.
    pub(super) fn set_advertised(&self, text: &str) {
        let advertised = advertised_text(text);
        self.advertised_cut
            .store(advertised.cut_from.map_or(0, |n| n as u64), Ordering::Relaxed);
        if let Ok(runtime) = runtime() {
            // inside the runtime's context, as the lookups that are told expect to be
            let _inside = runtime.enter();
            self.endpoint
                .set_user_data_for_address_lookup(user_data_of(&advertised.text));
        }
    }

    /// The endpoints on the local network now, by endpoint id.
    pub(super) fn nearby_peers(&self) -> Vec<NearbyPeer> {
        self.nearby.list()
    }

    /// The sockets the endpoint is bound to (the Bonjour test compares ports).
    #[cfg(test)]
    pub(super) fn bound_sockets(&self) -> Vec<SocketAddr> {
        self.endpoint.bound_sockets()
    }

    /// What local-network discovery does for this endpoint (`IrohEndpoint::local_discovery_status`).
    pub(super) fn local_discovery_status(&self) -> String {
        let mut text = self.local.status(self.ignored.load(Ordering::Relaxed));
        let cut = self.advertised_cut.load(Ordering::Relaxed);
        if cut > 0 {
            text.push_str(&format!(
                "; the advertised text was cut from {cut} to {MAX_ADVERTISED_BYTES} bytes"
            ));
        }
        if let Some(reason) = self.nearby.trouble() {
            text.push_str(&format!("; looking for nearby endpoints failed: {reason}"));
        }
        let refused = self.nearby.refused();
        if refused > 0 {
            text.push_str(&format!(
                "; {refused} announcements of other endpoints were not listed (the list holds \
                 {MAX_NEARBY_PEERS})"
            ));
        }
        text
    }

    /// Restricts incoming connections to `peers` (`None` allows all); parse failures leave the set unchanged.
    pub(super) fn set_allowed_peers(&self, peers: Option<Vec<String>>) -> Result<(), String> {
        let allowed = match peers {
            Some(peers) => Some(endpoint_ids(peers.iter().map(String::as_str))?),
            None => None,
        };
        *lock(&self.state.allowed) = allowed;
        Ok(())
    }

    pub(super) fn is_bound(&self) -> bool {
        !self.endpoint.is_closed()
    }

    pub(super) fn endpoint_id(&self) -> String {
        self.endpoint.id().to_string()
    }

    pub(super) fn secret_key(&self) -> Vec<u8> {
        self.endpoint.secret_key().to_bytes().to_vec()
    }

    pub(super) fn ticket(&self) -> String {
        EndpointTicket::new(self.endpoint.addr()).to_string()
    }

    pub(super) fn connect(&self, ticket: &str) -> Result<(), String> {
        let ticket = ticket.trim();
        let addr = match EndpointTicket::from_str(ticket) {
            Ok(ticket) => EndpointAddr::from(ticket),
            Err(ticket_error) => EndpointId::from_str(ticket)
                .map(EndpointAddr::new)
                .map_err(|_| format!("not an endpoint ticket or id: {ticket_error}"))?,
        };
        if addr.id == self.endpoint.id() {
            return Err("the ticket belongs to this endpoint".to_string());
        }
        let runtime = runtime()?;
        let endpoint = self.endpoint.clone();
        let alpn = self.alpn.clone();
        let state = self.state.clone();
        runtime.spawn(async move {
            match endpoint.connect(addr, &alpn).await {
                Ok(conn) => adopt(&state, conn, None),
                Err(e) => state.push(IrohEvent::new(
                    IrohEventKind::Error,
                    0,
                    format!("could not connect: {e}"),
                )),
            }
        });
        Ok(())
    }

    /// Sends `data` to `peer` (endpoint ID or ticket) via `addresses` and `relay_url` on a new
    /// bidirectional stream and returns the response up to `max_frame_bytes`.
    ///
    /// Set `half_close` when the peer reads until EOF; leave `false` for protocols like HTTP/1.1
    /// that treat early FIN as an aborted request. Blocks up to `timeout` (call off the runtime).
    pub(super) fn request(
        &self,
        peer: &str,
        addresses: &[String],
        relay_url: &str,
        data: &[u8],
        half_close: bool,
        timeout: std::time::Duration,
    ) -> Result<Vec<u8>, String> {
        let peer = peer.trim();
        let mut addr = match EndpointTicket::from_str(peer) {
            Ok(ticket) => EndpointAddr::from(ticket),
            Err(_) => EndpointId::from_str(peer)
                .map(EndpointAddr::new)
                .map_err(|e| format!("{peer:?} is not an endpoint id or ticket: {e}"))?,
        };
        if addr.id == self.endpoint.id() {
            return Err("the endpoint id belongs to this endpoint".to_string());
        }
        for address in addresses.iter().map(|a| a.trim()).filter(|a| !a.is_empty()) {
            let socket = SocketAddr::from_str(address)
                .map_err(|e| format!("{address:?} is not a socket address (ip:port): {e}"))?;
            addr = addr.with_ip_addr(socket);
        }
        let relay_url = relay_url.trim();
        if !relay_url.is_empty() {
            let url = RelayUrl::from_str(relay_url)
                .map_err(|e| format!("invalid relay url {relay_url:?}: {e}"))?;
            addr = addr.with_relay_url(url);
        }
        let runtime = runtime()?;
        let endpoint = self.endpoint.clone();
        let alpn = self.alpn.clone();
        let state = self.state.clone();
        let data = data.to_vec();
        let timeout = timeout.max(std::time::Duration::from_secs(1));
        runtime.block_on(async move {
            let exchanged = exchange(&endpoint, &alpn, &state, addr, &data, half_close);
            match tokio::time::timeout(timeout, exchanged).await {
                Ok(answered) => answered,
                Err(_) => Err(format!("no answer within {} s", timeout.as_secs())),
            }
        })
    }

    pub(super) fn send_frame(&self, peer: Option<u64>, track: u32, data: &[u8]) -> bool {
        let targets: Vec<Arc<Peer>> = {
            let peers = lock(&self.state.peers);
            match peer {
                Some(id) => peers.get(&id).cloned().into_iter().collect(),
                None => peers.values().filter(|peer| peer.is_open()).cloned().collect(),
            }
        };
        let Ok(runtime) = runtime() else {
            return false;
        };
        if targets.is_empty() {
            return false;
        }
        let sequence = {
            let mut sequences = lock(&self.state.frame_sequences);
            let next = sequences.entry(track).or_insert(0);
            *next += 1;
            *next
        };
        let data: Arc<[u8]> = Arc::from(data);
        for peer in targets {
            peer.queue(
                runtime,
                track,
                Outbound {
                    sequence,
                    data: data.clone(),
                },
            );
        }
        true
    }

    pub(super) fn send_message(&self, peer: u64, data: &[u8]) -> bool {
        if u32::try_from(data.len()).is_err() {
            return false;
        }
        let Some(peer) = lock(&self.state.peers).get(&peer).filter(|peer| peer.is_open()).cloned() else {
            return false;
        };
        let sequence = self.state.message_sequence.fetch_add(1, Ordering::Relaxed) + 1;
        // Counted before it is queued, so the sending task never lowers a count it was not
        // raised for.
        peer.message_queued(data.len());
        if peer.messages.send((sequence, data.to_vec())).is_ok() {
            true
        } else {
            peer.message_left(data.len());
            false
        }
    }

    /// Frames of `track` (to every peer) leave at `priority` from the next frame on.
    pub(super) fn set_track_priority(&self, track: u32, priority: i32) {
        self.state.priorities.set_track(track, priority);
    }

    /// The message stream (to every peer) leaves at `priority` from the next message on.
    pub(super) fn set_message_priority(&self, priority: i32) {
        self.state.priorities.set_messages(priority);
    }

    pub(super) fn disconnect(&self, peer: u64) -> bool {
        // Out of the list at once: nothing more goes to it, not even what goes to everybody, and nothing more is taken from it.
        let Some(peer) = lock(&self.state.peers).remove(&peer) else {
            return false;
        };
        {
            let mut events = lock(&self.state.events);
            peer.cut.store(true, Ordering::Relaxed);
            events.retain(|waiting| waiting.event.kind != IrohEventKind::Message || waiting.event.peer != peer.id);
        }
        peer.room.close();
        lock(&self.state.frames).retain(|(of, _), _| *of != peer.id);
        for slot in lock(&peer.tracks).values() {
            lock(&slot.pending).take();
        }
        // What was sent before is on its way: a connection that is closed drops it. The sending task closes when it has arrived, and this one
        // when it does not.
        peer.leaving.notify_one();
        let conn = peer.conn.clone();
        match runtime() {
            Ok(runtime) => {
                runtime.spawn(async move {
                    let _ = tokio::time::timeout(LAST_WORDS, conn.closed()).await;
                    close_by_app(&conn);
                });
            }
            Err(_) => close_by_app(&conn),
        }
        true
    }

    pub(super) fn peer_count(&self) -> usize {
        // (one that has ended stays in the list until what it had sent is read)
        lock(&self.state.peers).values().filter(|peer| peer.is_open()).count()
    }

    pub(super) fn peer_endpoint_id(&self, peer: u64) -> Option<String> {
        lock(&self.state.peers)
            .get(&peer)
            .map(|peer| peer.conn.remote_id().to_string())
    }

    pub(super) fn peer_stats(&self, peer: u64) -> IrohPeerStats {
        let Some(peer) = lock(&self.state.peers).get(&peer).cloned() else {
            return IrohPeerStats::default();
        };
        let totals = peer.conn.stats();
        let mut stats = IrohPeerStats {
            connected: peer.conn.close_reason().is_none(),
            bytes_sent: totals.udp_tx.bytes,
            bytes_received: totals.udp_rx.bytes,
            lost_packets: totals.lost_packets,
            frames_sent: peer.frames_sent.load(Ordering::Relaxed),
            frames_received: peer.frames_received.load(Ordering::Relaxed),
            frames_skipped: peer.frames_skipped.load(Ordering::Relaxed),
            messages_queued: peer.messages_queued.load(Ordering::Relaxed),
            message_bytes_queued: peer.message_bytes_queued.load(Ordering::Relaxed),
            ..IrohPeerStats::default()
        };
        let paths = peer.conn.paths();
        if let Some(path) = paths.iter().find(|path| path.is_selected()) {
            stats.direct = path.is_ip();
            stats.rtt_us = u64::try_from(path.rtt().as_micros()).unwrap_or(u64::MAX);
            stats.cwnd_bytes = path.stats().cwnd;
        }
        stats
    }

    pub(super) fn recv(&self) -> Option<IrohEvent> {
        let next = lock(&self.state.events).pop_front();
        if let Some(Waiting { event, place }) = next {
            // the message is the app's: its room is free, and the sender's stream is read on
            drop(place);
            return Some(event);
        }
        // what changed on the local network since the app last asked
        if let Some(event) = self.nearby.take_event() {
            return Some(event);
        }
        let mut frames = lock(&self.state.frames);
        let mut cursor = lock(&self.state.frame_cursor);
        let key = frames
            .range((Bound::Excluded(*cursor), Bound::Unbounded))
            .next()
            .or_else(|| frames.iter().next())
            .map(|(key, _)| *key)?;
        *cursor = key;
        frames.remove(&key).map(|(event, _room)| event)
    }

    pub(super) fn close(&self) {
        if self.endpoint.is_closed() {
            return;
        }
        // nobody makes room any more: the readers end, also those of a connection that comes in this moment (`adopt` looks)
        {
            let peers = lock(&self.state.peers);
            self.state.closed.store(true, Ordering::Relaxed);
            for peer in peers.values() {
                peer.room.close();
            }
        }
        let endpoint = self.endpoint.clone();
        if let Ok(runtime) = runtime() {
            runtime.spawn(async move { endpoint.close().await });
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.close();
    }
}

impl State {
    /// Whether an incoming connection from `peer` is accepted.
    fn accepts(&self, peer: &EndpointId) -> bool {
        lock(&self.allowed)
            .as_ref()
            .is_none_or(|allowed| allowed.contains(peer))
    }

    fn push(&self, event: IrohEvent) {
        let mut events = lock(&self.events);
        if event.kind == IrohEventKind::Error && events.len() >= MAX_WAITING_EVENTS {
            return;
        }
        events.push_back(Waiting { event, place: None });
    }

    /// A message of `peer` arrived: it waits for the app, with its `room`. `false`: the application has cut the peer off.
    fn push_message(&self, peer: &Peer, sequence: u64, data: Vec<u8>, room: OwnedSemaphorePermit) -> bool {
        let mut events = lock(&self.events);
        if peer.cut.load(Ordering::Relaxed) {
            return false;
        }
        events.push_back(Waiting {
            event: IrohEvent::payload(IrohEventKind::Message, peer.id, 0, sequence, data),
            place: Some(Place { _room: Some(room), _seat: peer.seat.clone() }),
        });
        true
    }

    /// `peer` is gone. (Its seat is free when the app has heard of it: somebody who comes and goes all the time leaves no pile of these.)
    fn push_gone(&self, peer: &Peer, reason: String) {
        lock(&self.events).push_back(Waiting {
            event: IrohEvent::new(IrohEventKind::PeerDisconnected, peer.id, reason),
            place: Some(Place { _room: None, _seat: peer.seat.clone() }),
        });
    }

    fn offer_frame(&self, peer: &Peer, track: u32, sequence: u64, data: Vec<u8>, room: Vec<OwnedSemaphorePermit>) {
        let count = peer.frames_received.fetch_add(1, Ordering::Relaxed);
        // (held from the look at the newest on: an older frame of another reader does not come between)
        let mut frames = lock(&self.frames);
        {
            let mut newest = lock(&peer.newest);
            if newest.get(&track).is_some_and(|(seen, _)| *seen >= sequence) {
                return;
            }
            if newest.len() >= MAX_TRACKS && !newest.contains_key(&track) {
                let quietest = newest.iter().min_by_key(|(_, (_, at))| *at).map(|(track, _)| *track);
                if let Some(quietest) = quietest {
                    newest.remove(&quietest);
                    frames.remove(&(peer.id, quietest));
                }
            }
            newest.insert(track, (sequence, count));
        }
        if lock(&self.peers).contains_key(&peer.id) {
            let event = IrohEvent::payload(IrohEventKind::Frame, peer.id, track, sequence, data);
            frames.insert((peer.id, track), (event, room));
        }
    }
}

impl Peer {
    fn is_open(&self) -> bool {
        self.conn.close_reason().is_none()
    }

    fn queue(self: &Arc<Self>, runtime: &Runtime, track: u32, frame: Outbound) {
        let slot = lock(&self.tracks)
            .entry(track)
            .or_insert_with(|| {
                let slot = Arc::new(Slot::default());
                runtime.spawn(send_frames(self.clone(), track, slot.clone()));
                slot
            })
            .clone();
        let mut pending = lock(&slot.pending);
        if self.cut.load(Ordering::Relaxed) {
            // (`disconnect` came between the look at the list and this)
            return;
        }
        let replaced = pending.replace(frame).is_some();
        drop(pending);
        if replaced {
            self.frames_skipped.fetch_add(1, Ordering::Relaxed);
        }
        slot.wake.notify_one();
    }

    /// A message of `bytes` joined the backlog.
    fn message_queued(&self, bytes: usize) {
        self.messages_queued.fetch_add(1, Ordering::Relaxed);
        self.message_bytes_queued
            .fetch_add(bytes as u64, Ordering::Relaxed);
    }

    /// A message of `bytes` left the backlog: written to the stream, or never queued.
    fn message_left(&self, bytes: usize) {
        self.messages_queued.fetch_sub(1, Ordering::Relaxed);
        self.message_bytes_queued
            .fetch_sub(bytes as u64, Ordering::Relaxed);
    }
}

/// A connection becomes a peer. `seat`: its place among the connections from others (none for one this side made).
fn adopt(state: &Arc<State>, conn: Connection, seat: Option<OwnedSemaphorePermit>) {
    let id = state.next_peer.fetch_add(1, Ordering::Relaxed);
    let (messages, outbox) = mpsc::unbounded_channel();
    let peer = Arc::new(Peer {
        id,
        conn: conn.clone(),
        tracks: Mutex::default(),
        messages,
        leaving: Notify::new(),
        room: Arc::new(Semaphore::new(MAX_WAITING_KIB)),
        frame_room: Arc::new(Semaphore::new(frame_room_for(state.max_frame))),
        cut: AtomicBool::new(false),
        seat: seat.map(Arc::new),
        newest: Mutex::default(),
        frames_sent: AtomicU64::new(0),
        frames_received: AtomicU64::new(0),
        frames_skipped: AtomicU64::new(0),
        priorities: state.priorities.clone(),
        messages_queued: AtomicU64::new(0),
        message_bytes_queued: AtomicU64::new(0),
    });
    {
        let mut peers = lock(&state.peers);
        if state.closed.load(Ordering::Relaxed) {
            peer.room.close();
        }
        peers.insert(id, peer.clone());
    }
    state.push(IrohEvent::new(
        IrohEventKind::PeerConnected,
        id,
        conn.remote_id().to_string(),
    ));
    tokio::spawn(send_messages(peer.clone(), outbox));
    let reading = tokio::spawn(receive_streams(state.clone(), peer.clone()));
    let state = state.clone();
    tokio::spawn(async move {
        let reason = conn.closed().await;
        // What had arrived when the other side closed is the app's: it is read out as the app makes room for it, and the word that the peer is
        // gone comes after the last message. (After `disconnect` and `close` there is no room any more, and the readers end at once.)
        let _ = reading.await;
        lock(&state.peers).remove(&id);
        lock(&state.frames).retain(|(peer, _), _| *peer != id);
        state.push_gone(&peer, reason.to_string());
    });
}

/// The request connection to `addr`'s peer: the kept one while it is open, else a new one.
async fn request_connection(
    endpoint: &Endpoint,
    alpn: &[u8],
    state: &State,
    addr: EndpointAddr,
) -> Result<Connection, String> {
    let id = addr.id;
    if let Some(conn) = lock(&state.requests).get(&id) {
        if conn.close_reason().is_none() {
            return Ok(conn.clone());
        }
    }
    let conn = tokio::time::timeout(REQUEST_CONNECT_TIMEOUT, endpoint.connect(addr, alpn))
        .await
        .map_err(|_| {
            format!(
                "could not connect within {} s",
                REQUEST_CONNECT_TIMEOUT.as_secs()
            )
        })?
        .map_err(|e| format!("could not connect: {e}"))?;
    lock(&state.requests).insert(id, conn.clone());
    Ok(conn)
}

/// One request on a new bidirectional stream of `conn`: `Err(true)` when no stream could be
/// opened (the connection is gone), `Err(false)` for anything else.
async fn request_on(
    conn: &Connection,
    data: &[u8],
    half_close: bool,
    max: usize,
) -> Result<Vec<u8>, (bool, String)> {
    let (mut send, mut recv) = conn
        .open_bi()
        .await
        .map_err(|e| (true, format!("could not open a stream: {e}")))?;
    send.write_all(data)
        .await
        .map_err(|e| (false, format!("could not send the request: {e}")))?;
    if half_close {
        let _ = send.finish();
    }
    let answer = match recv.read_to_end(max).await {
        Ok(answer) => answer,
        Err(ReadToEndError::TooLong) => {
            let _ = recv.stop(VarInt::from_u32(PROTOCOL_VIOLATION));
            return Err((false, format!("the answer is larger than {max} bytes")));
        }
        Err(ReadToEndError::Read(e)) => {
            return Err((false, format!("the answer broke off: {e}")));
        }
    };
    if !half_close {
        let _ = send.finish();
    }
    Ok(answer)
}

/// A request to `addr`'s peer on its kept connection; once more on a new one when the kept one
/// turns out to be gone.
async fn exchange(
    endpoint: &Endpoint,
    alpn: &[u8],
    state: &State,
    addr: EndpointAddr,
    data: &[u8],
    half_close: bool,
) -> Result<Vec<u8>, String> {
    let id = addr.id;
    let conn = request_connection(endpoint, alpn, state, addr.clone()).await?;
    match request_on(&conn, data, half_close, state.max_frame).await {
        Ok(answer) => Ok(answer),
        Err((true, _)) => {
            lock(&state.requests).remove(&id);
            let conn = request_connection(endpoint, alpn, state, addr).await?;
            request_on(&conn, data, half_close, state.max_frame)
                .await
                .map_err(|(_, why)| why)
        }
        Err((false, why)) => Err(why),
    }
}

async fn accept_connections(endpoint: Endpoint, state: Arc<State>) {
    while let Some(incoming) = endpoint.accept().await {
        let state = state.clone();
        tokio::spawn(async move {
            match incoming.await {
                Ok(conn) if !state.accepts(&conn.remote_id()) => {
                    // Close before reading any stream so unlisted peers learn only the refusal.
                    let peer = conn.remote_id();
                    conn.close(VarInt::from_u32(NOT_ALLOWED), b"not an allowed peer");
                    state.push(IrohEvent::new(
                        IrohEventKind::Error,
                        0,
                        format!("refused a connection from {peer}: not an allowed peer"),
                    ));
                }
                Ok(conn) => match state.seats.0.clone().try_acquire_owned() {
                    Ok(seat) => adopt(&state, conn, Some(seat)),
                    Err(_) => {
                        conn.close(VarInt::from_u32(TOO_MANY), b"too many connections");
                        state.push(IrohEvent::new(
                            IrohEventKind::Error,
                            0,
                            format!("refused a connection from {}: there are {MAX_PEERS} already", conn.remote_id()),
                        ));
                    }
                },
                Err(e) => state.push(IrohEvent::new(
                    IrohEventKind::Error,
                    0,
                    format!("could not accept a connection: {e}"),
                )),
            }
        });
    }
}

async fn announce_ready(endpoint: Endpoint, state: Arc<State>) {
    let mut addr = endpoint.watch_addr();
    loop {
        let current = addr.get();
        if !current.is_empty() {
            let ticket = EndpointTicket::new(current).to_string();
            state.push(IrohEvent::new(IrohEventKind::Ready, 0, ticket));
            return;
        }
        tokio::select! {
            changed = addr.updated() => if changed.is_err() {
                return;
            },
            // (the watcher does not end with the endpoint)
            () = endpoint.closed() => return,
        }
    }
}

async fn send_frames(peer: Arc<Peer>, track: u32, slot: Arc<Slot>) {
    loop {
        tokio::select! {
            _ = slot.wake.notified() => {}
            _ = peer.conn.closed() => return,
        }
        let Some(frame) = lock(&slot.pending).take() else {
            continue;
        };
        let Ok(mut stream) = peer.conn.open_uni().await else {
            return;
        };
        let _ = stream.set_priority(peer.priorities.frame(track));
        let mut header = [0u8; 13];
        header[0] = FRAME_STREAM;
        header[1..5].copy_from_slice(&track.to_le_bytes());
        header[5..].copy_from_slice(&frame.sequence.to_le_bytes());
        if stream.write_all(&header).await.is_err() || stream.write_all(&frame.data).await.is_err()
        {
            continue;
        }
        if stream.finish().is_ok() {
            peer.frames_sent.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// What a message of `bytes` takes of its peer's room, KiB: one that is larger than the room takes all of it (and does not wait for ever).
fn kib_of(bytes: usize) -> u32 {
    bytes.div_ceil(1024).clamp(MIN_MESSAGE_KIB, MAX_WAITING_KIB) as u32
}

/// The room of one peer's frames, KiB, where a frame has at most `max_frame` bytes.
fn frame_room_for(max_frame: usize) -> usize {
    MAX_FRAME_KIB.max(max_frame.div_ceil(1024).saturating_mul(2)).min(Semaphore::MAX_PERMITS)
}

/// Reads a frame to its end, with room for each piece of it. `None`: it broke off, is too large, or there is no room for it.
async fn read_frame(peer: &Peer, stream: &mut RecvStream, max_frame: usize) -> Option<(Vec<u8>, Vec<OwnedSemaphorePermit>)> {
    let (mut data, mut rooms, mut room) = (Vec::new(), Vec::new(), 0);
    while let Some(piece) = stream.read_chunk(64 * 1024).await.ok()? {
        let size = data.len() + piece.len();
        let more = size.div_ceil(1024).saturating_sub(room);
        if size > max_frame {
            let _ = stream.stop(VarInt::from_u32(PROTOCOL_VIOLATION));
            return None;
        }
        if more > 0 {
            let Ok(permit) = peer.frame_room.clone().try_acquire_many_owned(u32::try_from(more).ok()?) else {
                let _ = stream.stop(VarInt::from_u32(CLOSED_BY_APP));
                peer.frames_skipped.fetch_add(1, Ordering::Relaxed);
                return None;
            };
            rooms.push(permit);
            room += more;
        }
        data.extend_from_slice(&piece);
    }
    Some((data, rooms))
}

fn close_by_app(conn: &Connection) {
    conn.close(
        VarInt::from_u32(CLOSED_BY_APP),
        b"disconnected by the application",
    );
}

async fn send_messages(peer: Arc<Peer>, mut outbox: mpsc::UnboundedReceiver<(u64, Vec<u8>)>) {
    let conn = &peer.conn;
    let mut stream: Option<SendStream> = None;
    let mut leaving = false;
    loop {
        let message = tokio::select! {
            next = outbox.recv() => match next {
                Some(message) => message,
                None => break,
            },
            () = peer.leaving.notified() => {
                leaving = true;
                break;
            }
            _ = conn.closed() => return,
        };
        if send_message(&peer, &mut stream, message).await.is_none() {
            return;
        }
    }
    // the application disconnects: what it had sent before goes first
    while let (true, Ok(message)) = (leaving, outbox.try_recv()) {
        if send_message(&peer, &mut stream, message).await.is_none() {
            return;
        }
    }
    if let Some(mut open) = stream {
        let _ = open.finish();
        if leaving {
            // (until the peer has all of it; `disconnect` does not wait for ever)
            let _ = open.stopped().await;
        }
    }
    if leaving {
        close_by_app(conn);
    }
}

/// Writes one message to the peer's message stream, which is opened for the first one. `None`: the connection is gone.
async fn send_message(
    peer: &Peer,
    stream: &mut Option<SendStream>,
    (sequence, data): (u64, Vec<u8>),
) -> Option<()> {
    if stream.is_none() {
        let mut opened = peer.conn.open_uni().await.ok()?;
        opened.write_all(&[MESSAGE_STREAM]).await.ok()?;
        *stream = Some(opened);
    }
    let open = stream.as_mut()?;
    // Per message, so `set_message_priority` applies to the open stream too.
    let _ = open.set_priority(peer.priorities.message());
    let mut header = [0u8; 12];
    header[..8].copy_from_slice(&sequence.to_le_bytes());
    header[8..].copy_from_slice(&(data.len() as u32).to_le_bytes());
    open.write_all(&header).await.ok()?;
    open.write_all(&data).await.ok()?;
    peer.message_left(data.len());
    Some(())
}

/// Reads the peer's streams until the connection has ended and everything that had arrived is read.
async fn receive_streams(state: Arc<State>, peer: Arc<Peer>) {
    let mut readers = JoinSet::new();
    loop {
        tokio::select! {
            stream = peer.conn.accept_uni() => match stream {
                Ok(stream) => {
                    readers.spawn(receive_stream(state.clone(), peer.clone(), stream));
                }
                Err(_) => break,
            },
            Some(_) = readers.join_next(), if !readers.is_empty() => {}
        }
    }
    while readers.join_next().await.is_some() {}
}

async fn receive_stream(state: Arc<State>, peer: Arc<Peer>, mut stream: RecvStream) {
    let mut kind = [0u8; 1];
    if stream.read_exact(&mut kind).await.is_err() {
        return;
    }
    match kind[0] {
        FRAME_STREAM => {
            let mut header = [0u8; 12];
            if stream.read_exact(&mut header).await.is_err() {
                return;
            }
            let track = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
            let mut sequence = [0u8; 8];
            sequence.copy_from_slice(&header[4..]);
            let Some((data, room)) = read_frame(&peer, &mut stream, state.max_frame).await else {
                return;
            };
            state.offer_frame(&peer, track, u64::from_le_bytes(sequence), data, room);
        }
        MESSAGE_STREAM => loop {
            let mut header = [0u8; 12];
            if stream.read_exact(&mut header).await.is_err() {
                return;
            }
            let mut sequence = [0u8; 8];
            sequence.copy_from_slice(&header[..8]);
            let length =
                u32::from_le_bytes([header[8], header[9], header[10], header[11]]) as usize;
            if length > state.max_frame {
                let _ = stream.stop(VarInt::from_u32(PROTOCOL_VIOLATION));
                return;
            }
            // (before the memory is taken, whatever number of streams the peer opens; it is given back when the app takes the message)
            let Ok(room) = peer.room.clone().acquire_many_owned(kib_of(length)).await else {
                return;
            };
            let mut data = vec![0u8; length];
            if stream.read_exact(&mut data).await.is_err() {
                return;
            }
            if !state.push_message(&peer, u64::from_le_bytes(sequence), data, room) {
                return;
            }
        },
        _ => {
            let _ = stream.stop(VarInt::from_u32(PROTOCOL_VIOLATION));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use azul_css::AzString;

    use super::*;

    fn local_endpoint() -> Engine {
        let config = IrohConfig::create(AzString::from_const_str("azul/iroh-test/1"))
            .with_relay_mode(IrohRelayMode::Disabled)
            .with_local_discovery(false);
        Engine::bind(&config).expect("a relay-less endpoint binds")
    }

    fn next_of(engine: &Engine, kind: IrohEventKind) -> IrohEvent {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            match engine.recv() {
                Some(event) if event.kind == kind => return event,
                Some(event) => {
                    assert_ne!(event.kind, IrohEventKind::Error, "{}", event.text.as_str())
                }
                None => {
                    assert!(Instant::now() < deadline, "no {kind:?} event within 20 s");
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
    }

    #[test]
    fn frames_and_messages_cross_a_local_connection() {
        let host = local_endpoint();
        let guest = local_endpoint();
        let ticket = next_of(&host, IrohEventKind::Ready).text;
        guest.connect(ticket.as_str()).expect("the ticket parses");
        let host_side = next_of(&host, IrohEventKind::PeerConnected).peer;
        let guest_side = next_of(&guest, IrohEventKind::PeerConnected).peer;
        assert_eq!(
            guest.peer_endpoint_id(guest_side).as_deref(),
            Some(host.endpoint_id().as_str())
        );

        assert!(guest.send_frame(Some(guest_side), 7, b"first frame"));
        let frame = next_of(&host, IrohEventKind::Frame);
        assert_eq!(frame.peer, host_side);
        assert_eq!(frame.track, 7);
        assert_eq!(frame.data.as_ref(), b"first frame");

        let messages: [&[u8]; 3] = [b"one", b"two", b"three"];
        for message in messages {
            assert!(host.send_message(host_side, message));
        }
        for message in messages {
            assert_eq!(
                next_of(&guest, IrohEventKind::Message).data.as_ref(),
                message
            );
        }

        assert!(guest.peer_stats(guest_side).connected);
        assert!(guest.disconnect(guest_side));
        assert_eq!(
            next_of(&host, IrohEventKind::PeerDisconnected).peer,
            host_side
        );
    }

    /// Two connected endpoints: the host and its number for the guest, the guest and its number for the host.
    fn connected() -> (Engine, u64, Engine, u64) {
        let (host, guest) = (local_endpoint(), local_endpoint());
        let ticket = next_of(&host, IrohEventKind::Ready).text;
        guest.connect(ticket.as_str()).expect("the ticket parses");
        let guest_at_host = next_of(&host, IrohEventKind::PeerConnected).peer;
        let host_at_guest = next_of(&guest, IrohEventKind::PeerConnected).peer;
        (host, guest_at_host, guest, host_at_guest)
    }

    #[test]
    fn a_message_sent_right_before_a_disconnect_arrives() {
        for _ in 0..5 {
            let (host, guest_at_host, guest, _) = connected();
            for message in [&b"one"[..], b"the last word"] {
                assert!(host.send_message(guest_at_host, message));
            }
            assert!(host.disconnect(guest_at_host));
            assert_eq!(next_of(&guest, IrohEventKind::Message).data.as_ref(), b"one");
            assert_eq!(next_of(&guest, IrohEventKind::Message).data.as_ref(), b"the last word");
            next_of(&guest, IrohEventKind::PeerDisconnected);
        }
    }

    #[test]
    fn a_peer_that_sends_faster_than_the_app_reads_waits_and_loses_nothing() {
        // many small ones, and some that are large
        for (count, bytes) in [(1_500u64, 8), (12, 1 << 20), (3, 9 << 20)] {
            let (host, guest_at_host, guest, _) = connected();
            let message = |i: u64| [&i.to_le_bytes()[..], &vec![7u8; bytes - 8]].concat();
            for i in 0..count {
                assert!(host.send_message(guest_at_host, &message(i)));
            }
            std::thread::sleep(Duration::from_millis(1_500));
            let waiting: usize = lock(&guest.state.events)
                .iter()
                .filter(|waiting| waiting.event.kind == IrohEventKind::Message)
                .map(|waiting| kib_of(waiting.event.data.as_ref().len()) as usize)
                .sum();
            assert!(waiting > 0 && waiting <= MAX_WAITING_KIB, "{waiting} KiB wait");
            assert!((lock(&guest.state.events).len() as u64) < count, "not all of them");
            for i in 0..count {
                assert_eq!(next_of(&guest, IrohEventKind::Message).data.as_ref(), &message(i)[..], "{i}");
            }
        }
    }

    /// Everything the engine tells until the peer is gone, waiting for each a while.
    fn until_gone(engine: &Engine) -> Vec<IrohEvent> {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut events: Vec<IrohEvent> = Vec::new();
        while events.last().is_none_or(|event| event.kind != IrohEventKind::PeerDisconnected) {
            assert!(Instant::now() < deadline, "the connection does not end");
            match engine.recv() {
                Some(event) => events.push(event),
                None => std::thread::sleep(Duration::from_millis(2)),
            }
        }
        events
    }

    /// The app was busy, the other side has sent and gone: all it had sent is there, more than has room at once, and then the word that it is gone.
    #[test]
    fn what_had_arrived_when_the_other_side_closed_is_read_by_an_app_that_looks_late() {
        for count in [1u64, 1_500] {
            let (host, guest_at_host, guest, _) = connected();
            for i in 0..count {
                assert!(host.send_message(guest_at_host, &i.to_le_bytes()));
            }
            // (it arrives, as far as there is room, and waits in the transport beyond that)
            std::thread::sleep(Duration::from_millis(1_000));
            assert!(host.disconnect(guest_at_host));
            std::thread::sleep(Duration::from_millis(1_000));
            assert_eq!(guest.peer_count(), 0, "it is not there any more");
            let events = until_gone(&guest);
            assert_eq!(events.len() as u64, count + 1);
            for (i, event) in events.iter().take(count as usize).enumerate() {
                assert_eq!((event.kind, event.data.as_ref()), (IrohEventKind::Message, &(i as u64).to_le_bytes()[..]), "{i}");
            }
        }
    }

    /// Somebody fills his room and goes, and a colleague says one word and goes: neither takes anything from the other.
    #[test]
    fn a_pile_of_one_that_is_gone_costs_nobody_elses_word() {
        let host = local_endpoint();
        let ticket = next_of(&host, IrohEventKind::Ready).text;
        let mut guests = Vec::new();
        for messages in [600u64, 1] {
            let guest = local_endpoint();
            guest.connect(ticket.as_str()).expect("the ticket parses");
            let host_at_guest = next_of(&guest, IrohEventKind::PeerConnected).peer;
            for i in 0..messages {
                assert!(guest.send_message(host_at_guest, &i.to_le_bytes()));
            }
            std::thread::sleep(Duration::from_millis(500));
            assert!(guest.disconnect(host_at_guest));
            guests.push(guest);
        }
        std::thread::sleep(Duration::from_millis(500));
        let mut heard = Vec::new();
        for _ in 0..2 {
            let events = until_gone(&host);
            heard.extend(events.iter().filter(|e| e.kind == IrohEventKind::Message).map(|e| e.peer));
        }
        let mut of_each: Vec<usize> = heard.iter().map(|peer| heard.iter().filter(|p| *p == peer).count()).collect();
        of_each.sort_unstable();
        of_each.dedup();
        assert_eq!(of_each, vec![1, 600]);
        assert_eq!(host.state.seats.0.available_permits(), MAX_PEERS, "and both seats are free");
    }

    #[test]
    fn the_largest_message_and_frame_there_may_be_have_room() {
        for max_frame in [0, 1, 64 * 1024, 64 << 20, u32::MAX as usize] {
            assert!((MIN_MESSAGE_KIB..=MAX_WAITING_KIB).contains(&(kib_of(max_frame) as usize)), "{max_frame}");
            assert!(max_frame.div_ceil(1024) <= frame_room_for(max_frame), "{max_frame}");
        }
    }

    /// Frames that the app does not take, on more tracks than are remembered: they are held to their room, the newest tracks are heard, and
    /// what the app takes makes room again.
    #[test]
    fn frames_nobody_takes_are_held_to_their_room_and_a_new_track_is_heard() {
        let (host, guest_at_host, guest, _) = connected();
        let frame = vec![5u8; 1 << 20];
        for track in 0..60 {
            assert!(host.send_frame(Some(guest_at_host), track, &frame));
        }
        std::thread::sleep(Duration::from_millis(3_000));
        let waiting: usize = lock(&guest.state.frames).values().map(|(event, _)| event.data.as_ref().len()).sum();
        assert!(waiting > 0 && waiting <= frame_room_for(guest.state.max_frame) * 1024, "{waiting} bytes");
        while guest.recv().is_some() {}
        for track in 100..100 + MAX_TRACKS as u32 + 40 {
            assert!(host.send_frame(Some(guest_at_host), track, b"small"));
            std::thread::sleep(Duration::from_millis(2));
        }
        let last = 100 + MAX_TRACKS as u32 + 39;
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            match guest.recv() {
                Some(event) if event.kind == IrohEventKind::Frame && event.track == last => break,
                Some(_) => {}
                None => {
                    assert!(Instant::now() < deadline, "the last track is not heard");
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
    }

    /// An app that never reads is gone: nothing of the engine stays behind for the messages it did not take, or for one that never came whole.
    #[test]
    fn an_engine_that_is_dropped_with_messages_unread_leaves_no_task_behind() {
        let (host, guest_at_host, guest, _) = connected();
        for _ in 0..1_000 {
            assert!(host.send_message(guest_at_host, &[1u8; 64]));
        }
        std::thread::sleep(Duration::from_millis(1_000));
        let state = Arc::downgrade(&guest.state);
        drop(guest);
        let deadline = Instant::now() + Duration::from_secs(20);
        while state.strong_count() > 0 {
            assert!(Instant::now() < deadline, "{} still hold the engine's state", state.strong_count());
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// An app disconnects a peer to be rid of it: what goes to everybody does not go to it any more, and nothing of it reaches the app, however
    /// long the connection stands for the last word.
    #[test]
    fn a_peer_that_was_disconnected_gets_nothing_and_says_nothing_more() {
        let kinds = |engine: &Engine| until_gone(engine).iter().map(|event| event.kind).collect::<Vec<_>>();
        for _ in 0..5 {
            let (host, guest_at_host, guest, host_at_guest) = connected();
            // what waits when it is thrown out is not heard either
            assert!(guest.send_message(host_at_guest, b"hello"));
            let deadline = Instant::now() + Duration::from_secs(20);
            while lock(&host.state.events).is_empty() {
                assert!(Instant::now() < deadline, "the message does not come");
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(host.send_message(guest_at_host, b"you are not welcome"));
            assert!(host.disconnect(guest_at_host));
            assert!(!host.send_frame(None, 1, b"sound for everybody"), "nobody is there");
            assert!(!host.send_message(guest_at_host, b"more"));
            assert_eq!(host.peer_count(), 0);
            for _ in 0..20 {
                let _ = guest.send_message(host_at_guest, b"let me in");
                let _ = guest.send_frame(None, 2, b"noise");
            }
            assert_eq!(kinds(&host), vec![IrohEventKind::PeerDisconnected]);
            assert_eq!(kinds(&guest), vec![IrohEventKind::Message, IrohEventKind::PeerDisconnected]);
        }
    }

    /// Frames default to priority 0 and messages to 1; raising a track above messages prioritizes it
    /// (e.g., audio over video) while other tracks and messages keep independent priorities.
    #[test]
    fn a_track_given_a_higher_priority_outranks_the_message_stream() {
        let priorities = Priorities::default();
        assert_eq!(priorities.frame(3), FRAME_PRIORITY);
        assert_eq!(priorities.message(), MESSAGE_PRIORITY);
        assert!(
            priorities.frame(3) < priorities.message(),
            "by default a message goes first"
        );

        priorities.set_track(3, 2);
        assert!(
            priorities.frame(3) > priorities.message(),
            "the audio track now goes first"
        );
        assert_eq!(
            priorities.frame(1),
            FRAME_PRIORITY,
            "other tracks keep the default"
        );

        priorities.set_messages(-1);
        assert!(priorities.frame(1) > priorities.message());
    }

    /// `peer_stats` tracks queued unsent messages/bytes until drained, while higher-priority frames preempt.
    #[test]
    fn the_message_backlog_is_reported_until_it_has_left() {
        const COUNT: u64 = 64;
        const SIZE: usize = 1 << 20;

        let host = local_endpoint();
        let guest = local_endpoint();
        let ticket = next_of(&host, IrohEventKind::Ready).text;
        guest.connect(ticket.as_str()).expect("the ticket parses");
        let host_side = next_of(&host, IrohEventKind::PeerConnected).peer;
        let _guest_side = next_of(&guest, IrohEventKind::PeerConnected).peer;

        let message = vec![7u8; SIZE];
        for _ in 0..COUNT {
            assert!(host.send_message(host_side, &message));
        }
        // 64 MiB take far longer to leave than to queue: right after queueing, most wait.
        let queued = host.peer_stats(host_side);
        assert!(
            queued.messages_queued > 0 && queued.messages_queued <= COUNT,
            "{queued:?}"
        );
        assert!(
            queued.message_bytes_queued > 0 && queued.message_bytes_queued <= COUNT * SIZE as u64,
            "{queued:?}"
        );

        host.set_track_priority(3, 2);
        assert!(host.send_frame(Some(host_side), 3, b"audio"));

        let mut messages = 0u64;
        let mut audio = false;
        let deadline = Instant::now() + Duration::from_secs(60);
        while messages < COUNT || !audio {
            match guest.recv() {
                Some(event) if event.kind == IrohEventKind::Message => {
                    assert_eq!(event.data.as_ref().len(), SIZE);
                    messages += 1;
                }
                Some(event) if event.kind == IrohEventKind::Frame => {
                    assert_eq!(event.track, 3);
                    assert_eq!(event.data.as_ref(), b"audio");
                    audio = true;
                }
                Some(event) => {
                    assert_ne!(event.kind, IrohEventKind::Error, "{}", event.text.as_str())
                }
                None => {
                    assert!(
                        Instant::now() < deadline,
                        "{messages} messages, audio frame: {audio}"
                    );
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
        }

        // Everything arrived, so everything was handed to the connection; the counters drop
        // right after each write, so allow them a moment.
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let left = host.peer_stats(host_side);
            if left.messages_queued == 0 && left.message_bytes_queued == 0 {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the backlog never drained: {left:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_malformed_ticket_is_rejected_before_dialing() {
        let endpoint = local_endpoint();
        assert!(endpoint.connect("not a ticket").is_err());
        assert!(endpoint.connect(&endpoint.endpoint_id()).is_err());
    }

    /// A relay that never answers (the discard port): binding does not wait for it.
    const SILENT_RELAY: &str = "http://127.0.0.1:9";

    /// `relay_only` binds no UDP socket and advertises no direct IP paths, routing all traffic via relay.
    #[test]
    fn a_relay_only_endpoint_binds_no_udp_socket_and_offers_no_direct_address() {
        let config = IrohConfig::create(AzString::from_const_str("azul/iroh-test/1"))
            .with_relay_url(AzString::from_const_str(SILENT_RELAY))
            .with_relay_only(true)
            .with_local_discovery(false);
        let relayed = Engine::bind(&config).expect("a relay-only endpoint binds");
        assert!(
            relayed.endpoint.bound_sockets().is_empty(),
            "a relay-only endpoint bound {:?}",
            relayed.endpoint.bound_sockets()
        );
        assert_eq!(relayed.endpoint.addr().ip_addrs().count(), 0);

        let direct = Engine::bind(&config.clone().with_relay_only(false)).expect("binds");
        assert!(
            !direct.endpoint.bound_sockets().is_empty(),
            "without relay_only the endpoint has a UDP socket"
        );
    }

    /// Test peer echoing `answer:<request>` on bidirectional streams (reading until EOF if prefixed
    /// with `*`, or until `\n` while keeping the stream open like HTTP/1.1). Returns `(id, addr)`.
    fn answering_peer() -> (String, String) {
        let runtime = runtime().expect("the runtime");
        let peer = runtime
            .block_on(
                Endpoint::builder(presets::Minimal)
                    .alpns(vec![b"azul/iroh-test/1".to_vec()])
                    .relay_mode(RelayMode::Disabled)
                    .bind(),
            )
            .expect("the peer binds");
        let port = peer
            .bound_sockets()
            .iter()
            .find(|socket| socket.is_ipv4())
            .expect("an IPv4 socket")
            .port();
        let id = peer.id().to_string();
        runtime.spawn(async move {
            while let Some(incoming) = peer.accept().await {
                tokio::spawn(async move {
                    let Ok(conn) = incoming.await else { return };
                    while let Ok((mut send, mut recv)) = conn.accept_bi().await {
                        tokio::spawn(async move {
                            let mut request = vec![0u8; 1];
                            if recv.read_exact(&mut request).await.is_err() {
                                return;
                            }
                            if request[0] == b'*' {
                                let Ok(rest) = recv.read_to_end(1024).await else {
                                    return;
                                };
                                request.extend_from_slice(&rest);
                            } else {
                                let mut byte = [0u8; 1];
                                while !request.ends_with(b"\n") {
                                    if recv.read_exact(&mut byte).await.is_err() {
                                        return;
                                    }
                                    request.push(byte[0]);
                                }
                            }
                            let mut answer = b"answer:".to_vec();
                            answer.extend_from_slice(&request);
                            let _ = send.write_all(&answer).await;
                            let _ = send.finish();
                            let _ = send.stopped().await;
                        });
                    }
                });
            }
        });
        (id, format!("127.0.0.1:{port}"))
    }

    /// `request` dials a peer by ID and socket across a reused connection for both open-stream and
    /// half-closed request styles.
    #[test]
    fn a_request_gets_the_answer_of_a_peer_dialed_by_id_at_its_socket() {
        let (id, socket) = answering_peer();
        let client = local_endpoint();
        let at = [socket];
        let timeout = Duration::from_secs(20);
        let answer = client
            .request(&id, &at, "", b"GET /a\n", false, timeout)
            .expect("the peer answers");
        assert_eq!(answer, b"answer:GET /a\n");
        let again = client
            .request(&id, &at, "", b"GET /b\n", false, timeout)
            .expect("the peer answers again");
        assert_eq!(again, b"answer:GET /b\n");
        let whole = client
            .request(&id, &at, "", b"*all of it", true, timeout)
            .expect("a peer that reads to the end answers once this side finished");
        assert_eq!(whole, b"answer:*all of it");
        assert!(client
            .request("not an id", &at, "", b"x\n", false, timeout)
            .is_err());
        assert!(client
            .request(
                &id,
                &[String::from("not a socket")],
                "",
                b"x\n",
                false,
                timeout
            )
            .is_err());
    }

    /// A peer that does not answer: the request gives up within its time.
    #[test]
    fn a_request_to_a_socket_nobody_answers_gives_up_within_its_time() {
        let silent = local_endpoint();
        let id = silent.endpoint_id();
        let client = local_endpoint();
        let started = Instant::now();
        let result = client.request(
            &id,
            &[String::from("127.0.0.1:9")],
            "",
            b"GET /\n",
            false,
            Duration::from_secs(2),
        );
        assert!(result.is_err(), "{result:?}");
        assert!(started.elapsed() < Duration::from_secs(15));
    }

    /// Binding with `relay_only` and `RelayMode::Disabled` fails because no transport remains.
    #[test]
    fn relay_only_without_a_relay_is_refused() {
        let config = IrohConfig::create(AzString::from_const_str("azul/iroh-test/1"))
            .with_relay_mode(IrohRelayMode::Disabled)
            .with_relay_only(true)
            .with_local_discovery(false);
        match Engine::bind(&config) {
            Ok(_) => panic!("a relay-only endpoint without a relay bound"),
            Err(reason) => assert!(reason.contains("relay"), "{reason}"),
        }
    }

    fn listed(ids: &[String]) -> azul_css::StringVec {
        azul_css::StringVec::from_vec(ids.iter().map(|id| AzString::from(id.clone())).collect())
    }

    /// The next event of `engine` that is no `Ready` or `Frame`, within 20 s.
    fn next_event(engine: &Engine) -> IrohEvent {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            match engine.recv() {
                Some(event) if matches!(event.kind, IrohEventKind::Ready) => {}
                Some(event) => return event,
                None => {
                    assert!(Instant::now() < deadline, "no event within 20 s");
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
    }

    /// When `allowed_peers` is set, unlisted peers are rejected before any stream is read.
    #[test]
    fn with_a_list_of_allowed_peers_an_unlisted_peer_is_refused_and_a_listed_one_accepted() {
        let paired = local_endpoint();
        let stranger = local_endpoint();
        let config = IrohConfig::create(AzString::from_const_str("azul/iroh-test/1"))
            .with_relay_mode(IrohRelayMode::Disabled)
            .with_local_discovery(false)
            .with_allowed_peers(listed(&[paired.endpoint_id()]));
        let host = Engine::bind(&config).expect("binds");
        let ticket = next_of(&host, IrohEventKind::Ready).text;

        stranger.connect(ticket.as_str()).expect("the ticket parses");
        let refusal = next_event(&host);
        assert_eq!(refusal.kind, IrohEventKind::Error, "{}", refusal.text.as_str());
        assert!(
            refusal.text.as_str().contains("not an allowed peer")
                && refusal.text.as_str().contains(&stranger.endpoint_id()),
            "{}",
            refusal.text.as_str()
        );
        assert_eq!(host.peer_count(), 0, "the stranger never became a peer");
        next_of(&stranger, IrohEventKind::PeerDisconnected);

        paired.connect(ticket.as_str()).expect("the ticket parses");
        let connected = next_of(&host, IrohEventKind::PeerConnected);
        assert_eq!(connected.text.as_str(), paired.endpoint_id());
        assert_eq!(host.peer_count(), 1);
    }

    /// Without a list the endpoint behaves as a general one: every peer that knows the
    /// protocol is accepted, and the app decides what it trusts.
    #[test]
    fn without_a_list_every_peer_that_knows_the_protocol_is_accepted() {
        let host = local_endpoint();
        let ticket = next_of(&host, IrohEventKind::Ready).text;
        let one = local_endpoint();
        let two = local_endpoint();
        one.connect(ticket.as_str()).expect("parses");
        let first = next_of(&host, IrohEventKind::PeerConnected).text;
        two.connect(ticket.as_str()).expect("parses");
        let second = next_of(&host, IrohEventKind::PeerConnected).text;
        let mut seen = [first.as_str().to_string(), second.as_str().to_string()];
        seen.sort();
        let mut expected = [one.endpoint_id(), two.endpoint_id()];
        expected.sort();
        assert_eq!(seen, expected);
    }

    /// A pairing that completes while the endpoint is bound lists the new device at once; an
    /// empty list accepts nobody.
    #[test]
    fn the_allowed_peers_can_be_set_while_the_endpoint_is_bound() {
        let host = local_endpoint();
        let ticket = next_of(&host, IrohEventKind::Ready).text;
        host.set_allowed_peers(Some(Vec::new()))
            .expect("the ids parse");
        let device = local_endpoint();
        device.connect(ticket.as_str()).expect("parses");
        let refusal = next_event(&host);
        assert_eq!(refusal.kind, IrohEventKind::Error, "{}", refusal.text.as_str());
        next_of(&device, IrohEventKind::PeerDisconnected);

        host.set_allowed_peers(Some(vec![device.endpoint_id()]))
            .expect("the ids parse");
        device.connect(ticket.as_str()).expect("parses");
        assert_eq!(
            next_of(&host, IrohEventKind::PeerConnected).text.as_str(),
            device.endpoint_id()
        );
    }

    fn pinned(ca: &azul_layout::tls_testing::TestCa) -> TrustRoots {
        TrustRoots::pinned(azul_css::StringVec::from_vec(vec![AzString::from(
            ca.cert_pem.clone(),
        )]))
    }

    /// Verifies relay TLS handshakes respect pinned `TrustRoots` while dialing a peer through the relay.
    fn relay_lets_through(
        relay: &str,
        roots: TrustRoots,
        seen: &std::sync::mpsc::Receiver<azul_layout::tls_testing::Seen>,
    ) -> Result<String, String> {
        while seen.try_recv().is_ok() {}
        let config = IrohConfig::create(AzString::from_const_str("azul/iroh-test/1"))
            .with_relay_url(AzString::from(relay.to_string()))
            .with_local_discovery(false)
            .with_trust_roots(roots);
        let engine = Arc::new(Engine::bind(&config).expect("binds"));
        let nobody = SecretKey::from_bytes(&[7u8; 32]).public().to_string();
        let asking = engine.clone();
        std::thread::spawn(move || {
            drop(asking.request(&nobody, &[], "", b"x", true, Duration::from_secs(8)));
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut refused = None;
        let outcome = loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match seen.recv_timeout(left) {
                Ok(Ok(line)) => break Ok(line),
                Ok(Err(why)) => refused = Some(why),
                Err(_) => break Err(refused.expect("the endpoint tried its relay")),
            }
        };
        engine.close();
        outcome
    }

    /// Relays presenting certificates outside the pinned `TrustRoots` fail the TLS handshake.
    #[test]
    fn a_relay_with_a_certificate_outside_the_pinned_set_is_refused() {
        let ours = azul_layout::tls_testing::TestCa::new("azul test root A");
        let forged = azul_layout::tls_testing::TestCa::new("azul test root B");
        let (port, seen) = azul_layout::tls_testing::serve_tls(forged.server_for_loopback());
        let relay = format!("https://127.0.0.1:{port}");
        let refused = relay_lets_through(&relay, pinned(&ours), &seen);
        assert!(refused.is_err(), "the handshake went through: {refused:?}");
        let public = relay_lets_through(&relay, TrustRoots::default(), &seen);
        assert!(public.is_err(), "no public root issued it: {public:?}");
        let accepted = relay_lets_through(&relay, pinned(&forged), &seen);
        assert!(accepted.is_ok(), "its own root is pinned: {accepted:?}");
    }

    /// A distrusted root is out of the relays' set: a relay under it is refused, one under
    /// another root of the set is reached.
    #[test]
    fn a_relay_under_a_distrusted_root_is_refused_and_one_under_another_root_reached() {
        let a = azul_layout::tls_testing::TestCa::new("azul test root A");
        let b = azul_layout::tls_testing::TestCa::new("azul test root B");
        let set = TrustRoots::pinned(azul_css::StringVec::from_vec(vec![
            AzString::from(a.cert_pem.clone()),
            AzString::from(b.cert_pem.clone()),
        ]))
        .with_distrusted(azul_css::StringVec::from_vec(vec![AzString::from(
            b.cert_pem.clone(),
        )]));
        let (port_b, seen_b) = azul_layout::tls_testing::serve_tls(b.server_for_loopback());
        let refused = relay_lets_through(&format!("https://127.0.0.1:{port_b}"), set.clone(), &seen_b);
        assert!(refused.is_err(), "b is distrusted: {refused:?}");
        let (port_a, seen_a) = azul_layout::tls_testing::serve_tls(a.server_for_loopback());
        let accepted = relay_lets_through(&format!("https://127.0.0.1:{port_a}"), set, &seen_a);
        assert!(accepted.is_ok(), "a stays trusted: {accepted:?}");
    }
}

#[cfg(test)]
#[path = "engine_test.rs"]
mod local_discovery_tests;
