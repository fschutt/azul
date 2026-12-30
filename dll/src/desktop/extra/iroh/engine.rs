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
        atomic::{AtomicI32, AtomicU64, Ordering},
        Arc, Mutex, MutexGuard, OnceLock, PoisonError,
    },
};

use iroh::{
    address_lookup::UserData,
    endpoint::{presets, Connection, ReadToEndError, RecvStream, SendStream, VarInt},
    Endpoint, EndpointAddr, EndpointId, RelayMode, RelayUrl, SecretKey, Watcher,
};
use iroh_tickets::endpoint::EndpointTicket;
use tokio::{
    runtime::Runtime,
    sync::{mpsc, Notify, OwnedSemaphorePermit, Semaphore},
    task::JoinSet,
    time::Instant,
};

use azul_core::tls::TrustRoots;
use azul_css::AzString;

use super::{
    discovery::{self, Held, LocalDiscovery, LocalDiscoveryState, Wanted},
    limits::{self, Limits, Once, Pace, Room, Taken, OVERHEAD},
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
/// The close code of a connection of a peer not in the allowed list.
const NOT_ALLOWED: u32 = 2;
/// The close code of a connection for which there is no seat ([`Limits::seats`]).
const TOO_MANY: u32 = 3;
/// Errors about connections from others that wait for the app; past them no more are told.
const MAX_STRANGER_NEWS: usize = 64;
/// Tracks of one peer that are remembered; one more takes the place of the one that has been quiet longest.
const MAX_TRACKS: usize = 256;
/// The largest message that still goes out after [`Engine::disconnect`], when it is the last one: a word of why, bytes.
const LAST_WORD_BYTES: usize = 4 * 1024;
/// How long that one has to arrive.
const LAST_WORD_TIME: std::time::Duration = std::time::Duration::from_millis(if cfg!(test) { 5_000 } else { 300 });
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

/// Where `ticket` leads: the addresses it holds, or for a bare endpoint id that id without an address.
fn address_in(ticket: &str) -> Result<EndpointAddr, String> {
    let ticket = ticket.trim();
    match EndpointTicket::from_str(ticket) {
        Ok(ticket) => Ok(EndpointAddr::from(ticket)),
        Err(ticket_error) => EndpointId::from_str(ticket)
            .map(EndpointAddr::new)
            .map_err(|_| format!("not an endpoint ticket or id: {ticket_error}")),
    }
}

/// The endpoint id that `ticket` names, as lowercase hex; a bare id names itself. Empty for any other text.
pub(super) fn id_in_ticket(ticket: &str) -> String {
    address_in(ticket).map_or_else(|_| String::new(), |addr| addr.id.to_string())
}

/// The relays that `ticket` names and that are neither iroh's public ones nor in `known`, each once. They are compared, and written, in the
/// form that relays are compared in (`https://relay.example.com:8443/`): two spellings of one relay are one relay, a name or a password in
/// front of the host does not count, and another scheme, host, port or path is another relay. A relay for which there is no such form stands
/// as the ticket has it, and is never a known one. None for a ticket without a relay, and for a text that is no ticket.
pub(super) fn unknown_relays_in_ticket(ticket: &str, known: &[AzString]) -> Vec<String> {
    let Ok(addr) = address_in(ticket) else {
        return Vec::new();
    };
    let known: std::collections::BTreeSet<String> = RelayMode::Default
        .relay_map()
        .urls::<Vec<RelayUrl>>()
        .into_iter()
        .chain(known.iter().filter_map(|url| RelayUrl::from_str(url.as_str().trim()).ok()))
        .filter_map(|url| url.signature_canonical())
        .collect();
    let named: std::collections::BTreeSet<String> = addr
        .relay_urls()
        .map(|url| url.signature_canonical().unwrap_or_else(|| url.to_string()))
        .collect();
    named.difference(&known).cloned().collect()
}

/// The ticket of `addr` with its relay and without its IP addresses. Empty when it has no relay: nobody would be found by it.
fn relay_ticket_of(addr: &EndpointAddr) -> String {
    let relayed = addr.relay_urls().cloned().fold(EndpointAddr::new(addr.id), EndpointAddr::with_relay_url);
    if relayed.is_empty() {
        return String::new();
    }
    EndpointTicket::new(relayed).to_string()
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

struct State {
    limits: Limits,
    events: Mutex<VecDeque<Waiting>>,
    /// The newest frame of each track that the app has not taken, with its room.
    frames: Mutex<BTreeMap<(u64, u32), (IrohEvent, Vec<Taken>)>>,
    frame_cursor: Mutex<(u64, u32)>,
    peers: Mutex<BTreeMap<u64, Arc<Peer>>>,
    /// [`Engine::close`] was called. (Set and read under the lock of the peers.)
    closed: Once,
    /// The places of the handshakes that are going on, and of the connections from others.
    greeting: Arc<Semaphore>,
    seats: Arc<Semaphore>,
    /// The places of the errors about them that wait for the app.
    news: Arc<Semaphore>,
    /// The room of all peers together: for messages and for frames until the app takes them, and for messages until they are sent.
    pool_messages: Arc<Semaphore>,
    pool_frames: Arc<Semaphore>,
    pool_outbox: Arc<Semaphore>,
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

/// An event that waits for the app, and what it holds until the app takes it.
struct Waiting {
    event: IrohEvent,
    _held: HeldBack,
}

/// The room of a message, the seat of its peer (free when the last of the peer's events is taken: somebody who comes, sends and goes, again and
/// again, leaves no pile either), the place of an error.
#[derive(Default)]
struct HeldBack {
    _room: Option<Taken>,
    _seat: Option<Arc<OwnedSemaphorePermit>>,
    _news: Option<OwnedSemaphorePermit>,
}

struct Peer {
    id: u64,
    conn: Connection,
    tracks: Mutex<BTreeMap<u32, Arc<Slot>>>,
    messages: mpsc::UnboundedSender<Letter>,
    /// The application is done with it: nothing more of the peer reaches the app, and nothing more goes to it but a last word. (Set and read under
    /// the lock of the events, and under the one of a slot.)
    ended: Once,
    /// Its place among the connections from others (none: this side connected).
    seat: Option<Arc<OwnedSemaphorePermit>>,
    /// Its room for messages and frames the app has not taken, and for messages that are not sent.
    room_messages: Room,
    room_frames: Room,
    room_outbox: Room,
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

/// A message on its way out.
struct Letter {
    sequence: u64,
    data: Vec<u8>,
    _room: Taken,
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
        let limits = Limits::of(config.max_frame_bytes as usize);
        let mut builder = Endpoint::builder(presets::Minimal)
            .alpns(vec![alpn.clone()])
            .relay_mode(relay_mode)
            .transport_config(limits::transport(&limits))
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
        let state = Arc::new(State::new(limits, allowed));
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
    ///
    /// Who is not in the new list is out at once: the connections that came from them end, and so do those that this side made to somebody
    /// who was in the list before. Example: the owner of a shared folder removes a person whose computer is connected; nothing more of that person
    /// reaches the app and nothing more goes to them. A connection that the app itself makes to somebody who never was in a list stays.
    pub(super) fn set_allowed_peers(&self, peers: Option<Vec<String>>) -> Result<(), String> {
        let allowed = match peers {
            Some(peers) => Some(endpoint_ids(peers.iter().map(String::as_str))?),
            None => None,
        };
        let before = std::mem::replace(&mut *lock(&self.state.allowed), allowed.clone());
        let Some(allowed) = allowed else {
            return Ok(());
        };
        let was_removed = |who: &EndpointId| !allowed.contains(who) && before.as_ref().is_some_and(|before| before.contains(who));
        let out: Vec<u64> = lock(&self.state.peers)
            .values()
            .filter(|peer| {
                let who = peer.conn.remote_id();
                was_removed(&who) || (peer.seat.is_some() && !allowed.contains(&who))
            })
            .map(|peer| peer.id)
            .collect();
        // (inside the runtime's context, as the closing of a connection expects to be)
        let _inside = runtime()?.enter();
        for peer in out {
            self.state.end_not_allowed(peer);
        }
        lock(&self.state.requests).retain(|who, conn| {
            let stays = !was_removed(who);
            if !stays {
                conn.close(VarInt::from_u32(NOT_ALLOWED), b"not an allowed peer");
            }
            stays
        });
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

    pub(super) fn relay_ticket(&self) -> String {
        relay_ticket_of(&self.endpoint.addr())
    }

    pub(super) fn connect(&self, ticket: &str) -> Result<(), String> {
        let addr = address_in(ticket)?;
        if addr.id == self.endpoint.id() {
            return Err("the ticket belongs to this endpoint".to_string());
        }
        let runtime = runtime()?;
        let endpoint = self.endpoint.clone();
        let alpn = self.alpn.clone();
        let state = self.state.clone();
        runtime.spawn(async move {
            match endpoint.connect(addr, &alpn).await {
                Ok(conn) => {
                    adopt(&state, conn, None);
                }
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

    /// `false`: it was not taken. There is no such peer, or it has not read so much that there is no room for more.
    pub(super) fn send_message(&self, peer: u64, data: &[u8]) -> bool {
        if u32::try_from(data.len()).is_err() {
            return false;
        }
        let Some(peer) = lock(&self.state.peers).get(&peer).filter(|peer| peer.is_open()).cloned() else {
            return false;
        };
        let Some(room) = peer.room_outbox.try_take(data.len() + OVERHEAD) else {
            return false;
        };
        let sequence = self.state.message_sequence.fetch_add(1, Ordering::Relaxed) + 1;
        // Counted before it is queued, so the sending task never lowers a count it was not
        // raised for.
        peer.message_queued(data.len());
        if peer.messages.send(Letter { sequence, data: data.to_vec(), _room: room }).is_ok() {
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

    /// The peer is out, at once: what waits of it is not told, what waits for it is not sent. The connection itself stands a moment longer when the
    /// last thing that was said to it is a word (of why), so that the word arrives.
    pub(super) fn disconnect(&self, peer: u64) -> bool {
        let Some(peer) = lock(&self.state.peers).remove(&peer) else {
            return false;
        };
        self.state.forget(&peer);
        // the sending task closes the connection, and this one does when the word does not arrive
        let conn = peer.conn.clone();
        match runtime() {
            Ok(runtime) => {
                runtime.spawn(async move {
                    let _ = tokio::time::timeout(LAST_WORD_TIME, conn.closed()).await;
                    close_by_app(&conn);
                });
            }
            Err(_) => close_by_app(&conn),
        }
        true
    }

    pub(super) fn peer_count(&self) -> usize {
        // (one that has gone stays in the list until what it had sent is read)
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
        if let Some(waiting) = next {
            // (its room is free now, and the sender's stream is read on)
            return Some(waiting.event);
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
            self.state.closed.set();
            for peer in peers.values() {
                peer.ended.set();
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
    fn new(limits: Limits, allowed: Option<std::collections::BTreeSet<EndpointId>>) -> Self {
        let places = |count: usize| Arc::new(Semaphore::new(count));
        State {
            limits,
            events: Mutex::default(),
            frames: Mutex::default(),
            frame_cursor: Mutex::default(),
            peers: Mutex::default(),
            closed: Once::default(),
            greeting: places(limits::MAX_GREETING),
            seats: places(limits.seats),
            news: places(MAX_STRANGER_NEWS),
            pool_messages: places(limits.came.pool),
            pool_frames: places(limits.came.pool),
            pool_outbox: places(limits.goes.pool),
            next_peer: AtomicU64::new(1),
            frame_sequences: Mutex::default(),
            message_sequence: AtomicU64::new(0),
            priorities: Arc::default(),
            requests: Mutex::default(),
            allowed: Mutex::new(allowed),
        }
    }

    /// Whether an incoming connection from `peer` is accepted.
    fn accepts(&self, peer: &EndpointId) -> bool {
        lock(&self.allowed)
            .as_ref()
            .is_none_or(|allowed| allowed.contains(peer))
    }

    /// The application is done with `peer`: what waits of it is not told, and the frames that wait for it are not sent.
    fn forget(&self, peer: &Peer) {
        {
            let mut events = lock(&self.events);
            peer.ended.set();
            events.retain(|waiting| waiting.event.kind != IrohEventKind::Message || waiting.event.peer != peer.id);
        }
        lock(&self.frames).retain(|(of, _), _| *of != peer.id);
        for slot in lock(&peer.tracks).values() {
            lock(&slot.pending).take();
        }
    }

    /// Ends the connection of a peer that may not be connected any more: at once, without a last word.
    fn end_not_allowed(&self, peer: u64) {
        let Some(peer) = lock(&self.peers).remove(&peer) else {
            return;
        };
        // (closed before the sending task sees the end and closes with its own code)
        peer.conn.close(VarInt::from_u32(NOT_ALLOWED), b"not an allowed peer");
        self.forget(&peer);
    }

    fn push(&self, event: IrohEvent) {
        self.push_held(event, HeldBack::default());
    }

    fn push_held(&self, event: IrohEvent, held: HeldBack) {
        lock(&self.events).push_back(Waiting { event, _held: held });
        wake_app();
    }

    /// An error about a connection that somebody else made: whoever knocks a thousand times is told of a few times.
    fn push_about_stranger(&self, text: String) {
        if let Ok(place) = self.news.clone().try_acquire_owned() {
            self.push_held(IrohEvent::new(IrohEventKind::Error, 0, text), HeldBack { _news: Some(place), ..HeldBack::default() });
        }
    }

    /// `peer` is there, or gone.
    fn push_about(&self, peer: &Peer, kind: IrohEventKind, text: String) {
        self.push_held(IrohEvent::new(kind, peer.id, text), HeldBack { _seat: peer.seat.clone(), ..HeldBack::default() });
    }

    /// A message of `peer` arrived: it waits for the app, with its room. `false`: the application is done with the peer.
    fn push_message(&self, peer: &Peer, sequence: u64, data: Vec<u8>, room: Taken) -> bool {
        {
            let mut events = lock(&self.events);
            if peer.ended.is_set() {
                return false;
            }
            events.push_back(Waiting {
                event: IrohEvent::payload(IrohEventKind::Message, peer.id, 0, sequence, data),
                _held: HeldBack { _room: Some(room), _seat: peer.seat.clone(), _news: None },
            });
        }
        wake_app();
        true
    }

    fn offer_frame(&self, peer: &Peer, track: u32, sequence: u64, data: Vec<u8>, room: Vec<Taken>) {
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

/// The app's timer takes an event out, and the loop of an app that is not on the screen sleeps until something wakes it. The phone
/// is not kept awake for it: the word that a peer is still there comes three times a minute.
fn wake_app() {
    #[cfg(target_os = "android")]
    crate::desktop::shell2::android::wake_event_loop();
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
        let replaced = {
            let mut pending = lock(&slot.pending);
            if self.ended.is_set() {
                // (`disconnect` came between the look at the list and this)
                return;
            }
            pending.replace(frame).is_some()
        };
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

/// A connection becomes a peer, whose number is the answer. `seat`: its place among the connections from others (none for one this side made).
fn adopt(state: &Arc<State>, conn: Connection, seat: Option<OwnedSemaphorePermit>) -> u64 {
    let id = state.next_peer.fetch_add(1, Ordering::Relaxed);
    let (messages, outbox) = mpsc::unbounded_channel();
    let from_others = state.limits.seats - state.seats.available_permits();
    if seat.is_none() || from_others <= state.limits.wide || lock(&state.allowed).is_some() {
        limits::widen(&conn, &state.limits);
    }
    let peer = Arc::new(Peer {
        id,
        conn: conn.clone(),
        tracks: Mutex::default(),
        messages,
        ended: Once::default(),
        seat: seat.map(Arc::new),
        room_messages: Room::new(state.limits.came, &state.pool_messages),
        room_frames: Room::new(state.limits.came, &state.pool_frames),
        room_outbox: Room::new(state.limits.goes, &state.pool_outbox),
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
        if state.closed.is_set() {
            peer.ended.set();
        }
        peers.insert(id, peer.clone());
    }
    state.push_about(&peer, IrohEventKind::PeerConnected, conn.remote_id().to_string());
    tokio::spawn(send_messages(peer.clone(), outbox));
    let reading = tokio::spawn(receive_streams(state.clone(), peer.clone()));
    let state = state.clone();
    tokio::spawn(async move {
        let reason = conn.closed().await;
        // What had arrived when the other side closed is the app's: it is read out as the app makes room for it, and the word that the peer is
        // gone comes after the last message. (After `disconnect` and `close` the readers end at once.)
        let _ = reading.await;
        lock(&state.peers).remove(&id);
        lock(&state.frames).retain(|(peer, _), _| *peer != id);
        state.push_about(&peer, IrohEventKind::PeerDisconnected, reason.to_string());
    });
    id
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
    limits::widen(&conn, &state.limits);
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
    match request_on(&conn, data, half_close, state.limits.max_frame).await {
        Ok(answer) => Ok(answer),
        Err((true, _)) => {
            lock(&state.requests).remove(&id);
            let conn = request_connection(endpoint, alpn, state, addr).await?;
            request_on(&conn, data, half_close, state.limits.max_frame)
                .await
                .map_err(|(_, why)| why)
        }
        Err((false, why)) => Err(why),
    }
}

async fn accept_connections(endpoint: Endpoint, state: Arc<State>) {
    let mut pace = Pace::new(Instant::now());
    while let Some(incoming) = endpoint.accept().await {
        // Nobody knows who that is yet, and the address may be somebody else's. One that is ignored knocks again after a moment.
        let Ok(place) = state.greeting.clone().try_acquire_owned() else {
            incoming.ignore();
            continue;
        };
        if limits::MAX_GREETING - state.greeting.available_permits() > limits::EASY_GREETING && !incoming.remote_addr_validated() {
            let _ = incoming.retry();
            continue;
        }
        if !pace.may(Instant::now()) {
            incoming.ignore();
            continue;
        }
        let state = state.clone();
        tokio::spawn(async move {
            let greeted = tokio::time::timeout(limits::GREETING_TIME, async { incoming.await }).await;
            drop(place);
            match greeted {
                Ok(Ok(conn)) => take_in(&state, conn),
                Ok(Err(e)) => state.push_about_stranger(format!("could not accept a connection: {e}")),
                Err(_) => state.push_about_stranger("could not accept a connection: it took too long".to_string()),
            }
        });
    }
}

/// A connection from somebody else, whose key is known now.
fn take_in(state: &Arc<State>, conn: Connection) {
    let peer = conn.remote_id();
    if !state.accepts(&peer) {
        // Close before reading any stream so unlisted peers learn only the refusal.
        conn.close(VarInt::from_u32(NOT_ALLOWED), b"not an allowed peer");
        state.push_about_stranger(format!("refused a connection from {peer}: not an allowed peer"));
        return;
    }
    match state.seats.clone().try_acquire_owned() {
        Ok(seat) => {
            let id = adopt(state, conn, Some(seat));
            // The list may be a new one since the look at it above. `set_allowed_peers` ends the peers it finds, and this one was not there yet.
            if !state.accepts(&peer) {
                state.end_not_allowed(id);
            }
        }
        Err(_) => {
            conn.close(VarInt::from_u32(TOO_MANY), b"too many connections");
            state.push_about_stranger(format!("refused a connection from {peer}: there are {} already", state.limits.seats));
        }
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
            () = peer.ended.wait() => return,
            _ = peer.conn.closed() => return,
        }
        let Some(frame) = lock(&slot.pending).take() else {
            continue;
        };
        let sent = tokio::select! {
            sent = send_frame(&peer, track, &frame) => sent,
            // (the stream is given up with the half of the frame that has left)
            () = peer.ended.wait() => return,
        };
        match sent {
            Ok(()) => {
                peer.frames_sent.fetch_add(1, Ordering::Relaxed);
            }
            Err(true) => return,
            Err(false) => {}
        }
    }
}

/// One frame on a stream of its own. `Err(true)`: no stream can be opened, the connection is gone.
async fn send_frame(peer: &Peer, track: u32, frame: &Outbound) -> Result<(), bool> {
    let mut stream = GivenUp(peer.conn.open_uni().await.map_err(|_| true)?, false);
    let _ = stream.0.set_priority(peer.priorities.frame(track));
    let mut header = [0u8; 13];
    header[0] = FRAME_STREAM;
    header[1..5].copy_from_slice(&track.to_le_bytes());
    header[5..].copy_from_slice(&frame.sequence.to_le_bytes());
    stream.0.write_all(&header).await.map_err(|_| false)?;
    stream.0.write_all(&frame.data).await.map_err(|_| false)?;
    stream.1 = true;
    stream.0.finish().map_err(|_| false)
}

/// A stream that is reset when it is dropped before it was whole. (One that is only dropped is finished, and the half would be taken for all.)
struct GivenUp(SendStream, bool);

impl Drop for GivenUp {
    fn drop(&mut self) {
        if !self.1 {
            let _ = self.0.reset(VarInt::from_u32(CLOSED_BY_APP));
        }
    }
}

fn close_by_app(conn: &Connection) {
    conn.close(VarInt::from_u32(CLOSED_BY_APP), b"disconnected by the application");
}

async fn send_messages(peer: Arc<Peer>, mut outbox: mpsc::UnboundedReceiver<Letter>) {
    let conn = &peer.conn;
    let mut stream: Option<SendStream> = None;
    // whether the last thing that was sent is a word
    let mut said = false;
    let last = loop {
        let letter = tokio::select! {
            biased;
            () = peer.ended.wait() => break last_word(&peer, &mut outbox),
            _ = conn.closed() => return,
            next = outbox.recv() => match next {
                Some(letter) => letter,
                None => break None,
            },
        };
        let is_word = letter.data.len() <= LAST_WORD_BYTES;
        let (sent, last) = {
            let mut sending = std::pin::pin!(send_message(&peer, &mut stream, &letter));
            tokio::select! {
                biased;
                () = peer.ended.wait() => match last_word(&peer, &mut outbox) {
                    // this one is the last word
                    None if is_word => (sending.await, Some(None)),
                    word => (None, Some(word)),
                },
                sent = &mut sending => (sent, None),
            }
        };
        peer.message_left(letter.data.len());
        said = is_word && sent.is_some();
        match last {
            Some(word) => break word,
            None if sent.is_none() => return,
            None => {}
        }
    };
    if peer.ended.is_set() {
        if last.is_some() || !said {
            // (what still waits in the transport is not sent any more, and the half of a message is none)
            give_up(&mut stream);
        }
        if let Some(word) = &last {
            let _ = send_message(&peer, &mut stream, word).await;
            peer.message_left(word.data.len());
        }
    }
    if let Some(mut open) = stream {
        let _ = open.finish();
        if peer.ended.is_set() {
            // (until the peer has all of it; `disconnect` does not wait for ever)
            let _ = open.stopped().await;
        }
    }
    if peer.ended.is_set() {
        close_by_app(conn);
    }
}

/// The last message that waits, when it is a word; the others are not sent.
fn last_word(peer: &Peer, outbox: &mut mpsc::UnboundedReceiver<Letter>) -> Option<Letter> {
    let mut last: Option<Letter> = None;
    while let Ok(letter) = outbox.try_recv() {
        if let Some(before) = last.replace(letter) {
            peer.message_left(before.data.len());
        }
    }
    if let Some(large) = last.take_if(|letter| letter.data.len() > LAST_WORD_BYTES) {
        peer.message_left(large.data.len());
    }
    last
}

fn give_up(stream: &mut Option<SendStream>) {
    if let Some(mut open) = stream.take() {
        let _ = open.reset(VarInt::from_u32(CLOSED_BY_APP));
    }
}

/// Writes one message to the peer's message stream, which is opened for the first one. `None`: the connection is gone.
async fn send_message(peer: &Peer, stream: &mut Option<SendStream>, letter: &Letter) -> Option<()> {
    let is_new = stream.is_none();
    if is_new {
        // (kept from the first moment on: one that is dropped is finished, not given up)
        *stream = Some(peer.conn.open_uni().await.ok()?);
    }
    let open = stream.as_mut()?;
    if is_new {
        open.write_all(&[MESSAGE_STREAM]).await.ok()?;
    }
    // Per message, so `set_message_priority` applies to the open stream too.
    let _ = open.set_priority(peer.priorities.message());
    let mut header = [0u8; 12];
    header[..8].copy_from_slice(&letter.sequence.to_le_bytes());
    header[8..].copy_from_slice(&(letter.data.len() as u32).to_le_bytes());
    open.write_all(&header).await.ok()?;
    open.write_all(&letter.data).await.ok()
}

/// Reads the peer's streams until the connection has ended and everything that had arrived is read, or the application is done with the peer.
async fn receive_streams(state: Arc<State>, peer: Arc<Peer>) {
    let mut readers = JoinSet::new();
    loop {
        tokio::select! {
            () = peer.ended.wait() => break,
            stream = peer.conn.accept_uni() => match stream {
                Ok(stream) => {
                    readers.spawn(receive_stream(state.clone(), peer.clone(), stream));
                }
                Err(_) => break,
            },
            Some(_) = readers.join_next(), if !readers.is_empty() => {}
        }
    }
    tokio::select! {
        // (a reader that is dropped tells the peer to stop)
        () = peer.ended.wait() => {}
        () = async { while readers.join_next().await.is_some() {} } => {}
    }
}

async fn receive_stream(state: Arc<State>, peer: Arc<Peer>, mut stream: RecvStream) {
    let mut kind = [0u8; 1];
    if stream.read_exact(&mut kind).await.is_err() {
        return;
    }
    let max_frame = state.limits.max_frame;
    match kind[0] {
        FRAME_STREAM => {
            let mut header = [0u8; 12];
            if stream.read_exact(&mut header).await.is_err() {
                return;
            }
            let track = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
            let mut sequence = [0u8; 8];
            sequence.copy_from_slice(&header[4..]);
            if let Some((data, room)) = read_frame(&peer, &mut stream, max_frame).await {
                state.offer_frame(&peer, track, u64::from_le_bytes(sequence), data, room);
            }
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
            if length > max_frame {
                let _ = stream.stop(VarInt::from_u32(PROTOCOL_VIOLATION));
                return;
            }
            // (before the memory is taken, on whatever number of streams; it is given back when the app has the message)
            let Some(room) = peer.room_messages.take(length + OVERHEAD).await else {
                return;
            };
            let Some(data) = read_message(&peer, &mut stream, length).await else {
                return;
            };
            if !state.push_message(&peer, u64::from_le_bytes(sequence), data, room) {
                return;
            }
        },
        _ => {
            let _ = stream.stop(VarInt::from_u32(PROTOCOL_VIOLATION));
        }
    }
}

/// The `length` bytes of a message. One that has taken of the room of all, and does not come while that room is short, ends the connection: others
/// wait for it. `None`: it broke off.
async fn read_message(peer: &Peer, stream: &mut RecvStream, length: usize) -> Option<Vec<u8>> {
    let mut data = vec![0u8; length];
    let (mut got, began) = (0, Instant::now());
    while got < length {
        match tokio::time::timeout(limits::LOOK_AGAIN, stream.read(&mut data[got..])).await {
            Ok(Ok(Some(read))) => got += read,
            Ok(_) => return None,
            Err(_) => {}
        }
        let size = length + OVERHEAD;
        if !peer.room_messages.is_own(size) && limits::is_stuck(began, Instant::now(), got) && peer.room_messages.is_short(size) {
            peer.conn.close(VarInt::from_u32(PROTOCOL_VIOLATION), b"a message does not come");
            return None;
        }
    }
    Some(data)
}

/// Reads a frame to its end, with room for each piece of it. `None`: it broke off, is too large, or there is no room for it (a frame may be lost:
/// the next one is newer).
async fn read_frame(peer: &Peer, stream: &mut RecvStream, max_frame: usize) -> Option<(Vec<u8>, Vec<Taken>)> {
    let mut data: Vec<u8> = Vec::new();
    let mut rooms = vec![peer.room_frames.try_take(OVERHEAD)?];
    while let Some(piece) = stream.read_chunk(64 * 1024).await.ok()? {
        let size = data.len() + piece.len();
        if size > max_frame {
            let _ = stream.stop(VarInt::from_u32(PROTOCOL_VIOLATION));
            return None;
        }
        if size > data.capacity() {
            // (it grows by halves: what is counted is what the memory is)
            let capacity = size.max(data.capacity() / 2 * 3).min(max_frame);
            let Some(room) = peer.room_frames.try_take(capacity - data.capacity()) else {
                let _ = stream.stop(VarInt::from_u32(CLOSED_BY_APP));
                peer.frames_skipped.fetch_add(1, Ordering::Relaxed);
                return None;
            };
            rooms.push(room);
            data.reserve_exact(capacity - data.len());
        }
        data.extend_from_slice(&piece);
    }
    Some((data, rooms))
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

#[cfg(test)]
#[path = "flood_test.rs"]
mod flood_test;

#[cfg(test)]
#[path = "allowed_test.rs"]
mod allowed_test;
