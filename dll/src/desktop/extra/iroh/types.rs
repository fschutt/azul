//! Plain data of the `azul.iroh` API, shared by the native engine and the wasm stub.

use azul_core::tls::TrustRoots;
use azul_css::{
    impl_option, impl_vec, impl_vec_clone, impl_vec_debug, impl_vec_partialeq, AzString,
    OptionStringVec, StringVec, U8Vec,
};

/// Where an endpoint may relay traffic when no direct UDP path to a peer exists.
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum IrohRelayMode {
    /// Direct paths only: peers must reach each other over the local network or public addresses.
    Disabled,
    /// The public relay servers operated by n0.
    Default,
    /// The relay server named in `IrohConfig::relay_url`.
    Custom,
}

impl Default for IrohRelayMode {
    fn default() -> Self {
        IrohRelayMode::Default
    }
}

/// Settings for `IrohEndpoint::bind`.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct IrohConfig {
    // The fields are ordered by decreasing alignment (azul-doc autofix refuses a struct whose
    // order wastes padding): the 8-byte ones, the 4-byte ones, then the 2- and 1-byte ones.
    /// Certificate authorities trusted for relay and other non-iroh TLS connections (defaults to `AppConfig::trust_roots`).
    ///
    /// - Configures public roots, pinned certificates, and distrusted roots so forged relay certificates are rejected; iroh peer connections authenticate by peer key.
    pub trust_roots: TrustRoots,
    /// Endpoint IDs permitted for incoming connections.
    ///
    /// - `None` (default): accepts any peer knowing the protocol name.
    /// - `Some(list)`: accepts only listed peers and rejects others before reading streams (emitting an `Error` event); an empty list accepts no incoming peers (dial-only).
    /// - Update while bound via `IrohEndpoint::set_allowed_peers` and `IrohEndpoint::clear_allowed_peers`.
    pub allowed_peers: OptionStringVec,
    /// Application protocol name. Only peers that bind the same name can connect.
    pub alpn: AzString,
    /// Relay server URL, used when `relay_mode` is `Custom`.
    pub relay_url: AzString,
    /// Short UTF-8 metadata string broadcast alongside this endpoint's ID and addresses during local discovery (default: empty, announcing only ID and addresses).
    ///
    /// - Capped at 245 UTF-8 bytes (DNS TXT limit after key); control characters and bidi overrides are stripped, and overflow is truncated at a char boundary (reported via `IrohEndpoint::local_discovery_status`).
    /// - Announced only on the local link while `local_discovery` is enabled; update while bound with `IrohEndpoint::set_advertised`.
    pub advertised: AzString,
    /// 32-byte secret key that fixes the endpoint id. Empty generates a new identity.
    pub secret_key: U8Vec,
    /// Relay fallback for peers without a direct path.
    pub relay_mode: IrohRelayMode,
    /// Largest inbound frame or message in bytes. Larger ones are dropped.
    pub max_frame_bytes: u32,
    /// Local UDP port, 0 for any free port.
    pub port: u16,
    /// Forces all traffic through the configured `relay_mode` relay without binding a UDP socket or hole-punching (requires a relay; `port` is ignored).
    pub relay_only: bool,
    /// Enables mDNS peer discovery and announcement on the local network without saved ticket addresses or a relay (default: `false`).
    ///
    /// - Off by default because the first announcement triggers the iOS/macOS Local Network permission prompt; enable via `IrohConfig::with_local_discovery` when starting a local-network feature.
    pub local_discovery: bool,
}

impl IrohConfig {
    /// Creates an `IrohConfig` for protocol `alpn` with default relays, a fresh identity, any free port, 16 MiB frames, and `local_discovery` disabled.
    ///
    /// - Enable `with_local_discovery(true)` when starting a local-network feature so iOS/macOS permission prompts appear in context rather than at launch.
    ///
    /// # Arguments
    ///
    /// * `alpn` - Alpn string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A newly constructed `IrohConfig` instance ready for configuration or use.
    pub fn create(alpn: AzString) -> Self {
        IrohConfig {
            alpn,
            relay_mode: IrohRelayMode::Default,
            relay_only: false,
            relay_url: AzString::from_const_str(""),
            advertised: AzString::from_const_str(""),
            secret_key: U8Vec::from_const_slice(&[]),
            trust_roots: TrustRoots::app_default(),
            allowed_peers: OptionStringVec::None,
            port: 0,
            max_frame_bytes: 16 * 1024 * 1024,
            local_discovery: false,
        }
    }

    /// Returns the config with `relay_mode` replaced.
    ///
    /// # Arguments
    ///
    /// * `relay_mode` - Relay mode parameter (`IrohRelayMode`, passed as `IrohRelayMode`).
    ///
    /// # Returns
    ///
    /// Updated `IrohConfig` with `relay mode` configured, allowing chained builder calls.
    pub fn with_relay_mode(mut self, relay_mode: IrohRelayMode) -> Self {
        self.relay_mode = relay_mode;
        self
    }

    /// Returns the config relaying through the server at `url`.
    ///
    /// # Arguments
    ///
    /// * `url` - Target URL string (for example `"https://example.com/data.json"`).
    ///
    /// # Returns
    ///
    /// Updated `IrohConfig` with `relay url` configured, allowing chained builder calls.
    pub fn with_relay_url(mut self, url: AzString) -> Self {
        self.relay_mode = IrohRelayMode::Custom;
        self.relay_url = url;
        self
    }

    /// Returns the config that sends every packet through the relay (`relay_only`): no direct path, no hole punching.
    ///
    /// # Arguments
    ///
    /// * `relay_only` - Boolean flag controlling `relay_only` (`true` or `false`).
    ///
    /// # Returns
    ///
    /// Updated `IrohConfig` with `relay only` configured, allowing chained builder calls.
    pub fn with_relay_only(mut self, relay_only: bool) -> Self {
        self.relay_only = relay_only;
        self
    }

    /// Returns the config with a persisted 32-byte identity, as read from `IrohEndpoint::secret_key`.
    ///
    /// # Arguments
    ///
    /// * `secret_key` - Raw byte slice/buffer (`U8Vec`, for example `b"\x89PNG..."`).
    ///
    /// # Returns
    ///
    /// Updated `IrohConfig` with `secret key` configured, allowing chained builder calls.
    pub fn with_secret_key(mut self, secret_key: U8Vec) -> Self {
        self.secret_key = secret_key;
        self
    }

    /// Returns the config whose relays' TLS trusts `trust_roots` (a pinned set: a relay under
    /// any other authority is refused).
    ///
    /// # Arguments
    ///
    /// * `trust_roots` - Trust roots parameter (`TrustRoots`, passed as `TrustRoots`).
    ///
    /// # Returns
    ///
    /// Updated `IrohConfig` with `trust roots` configured, allowing chained builder calls.
    pub fn with_trust_roots(mut self, trust_roots: TrustRoots) -> Self {
        self.trust_roots = trust_roots;
        self
    }

    /// Returns the config that accepts incoming connections from these endpoint ids only (an
    /// app's paired devices); an empty list accepts nobody.
    ///
    /// # Arguments
    ///
    /// * `peers` - Peers parameter (`StringVec`, passed as `StringVec`).
    ///
    /// # Returns
    ///
    /// Updated `IrohConfig` with `allowed peers` configured, allowing chained builder calls.
    pub fn with_allowed_peers(mut self, peers: StringVec) -> Self {
        self.allowed_peers = OptionStringVec::Some(peers);
        self
    }

    /// Returns the config bound to the local UDP `port`.
    ///
    /// # Arguments
    ///
    /// * `port` - TCP or UDP port number (for example `8080`).
    ///
    /// # Returns
    ///
    /// Updated `IrohConfig` with `port` configured, allowing chained builder calls.
    pub fn with_port(mut self, port: u16) -> Self {
        self.port = port;
        self
    }

    /// Returns the config accepting inbound frames and messages up to `max_frame_bytes`.
    ///
    /// # Arguments
    ///
    /// * `max_frame_bytes` - Max frame bytes value as `u32` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// Updated `IrohConfig` with `max frame bytes` configured, allowing chained builder calls.
    pub fn with_max_frame_bytes(mut self, max_frame_bytes: u32) -> Self {
        self.max_frame_bytes = max_frame_bytes;
        self
    }

    /// Sets the local-network `advertised` metadata string (empty by default, announcing only endpoint ID and addresses; see `IrohConfig::advertised`).
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// Updated `IrohConfig` with `advertised` configured, allowing chained builder calls.
    pub fn with_advertised(mut self, text: AzString) -> Self {
        self.advertised = text;
        self
    }

    /// Enables or disables local-network mDNS peer discovery and announcements (default: `false`).
    ///
    /// - `false`: uses only ticket addresses and relays, avoids multicast and iOS/macOS Local Network permission prompts, and avoids holding Android's multicast lock.
    /// - `true`: discovers and announces endpoint ID and local addresses on the local link only (never routed, relay omitted); enable only when starting a local-network feature.
    /// - If `allowed_peers` is an empty list, discovery listens without announcing; ignored when `relay_only` is set; multicast failures are reported in `IrohEndpoint::local_discovery_status`.
    ///
    /// # Arguments
    ///
    /// * `local_discovery` - Boolean flag controlling `local_discovery` (`true` or `false`).
    ///
    /// # Returns
    ///
    /// Updated `IrohConfig` with `local discovery` configured, allowing chained builder calls.
    pub fn with_local_discovery(mut self, local_discovery: bool) -> Self {
        self.local_discovery = local_discovery;
        self
    }
}

/// What an `IrohEvent` reports.
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum IrohEventKind {
    /// The endpoint knows its addresses. `text` is its ticket.
    Ready,
    /// A connection was dialed or accepted. `text` is the remote endpoint id.
    PeerConnected,
    /// A connection closed. `text` is the reason.
    PeerDisconnected,
    /// The newest frame of a track. Frames that arrived while it was pending were skipped.
    Frame,
    /// A reliable message, delivered in the order the peer sent it.
    Message,
    /// A bind, dial or transport failure. `text` describes it.
    Error,
    /// Local-network peer announced itself or updated its advertised text.
    ///
    /// - `text` contains its endpoint ID, `data` holds its UTF-8 advertised string (possibly empty), and addresses are in `IrohEndpoint::nearby_peers`; peers are not dialed automatically.
    NearbyAppeared,
    /// An endpoint that was reported as `NearbyAppeared` is no longer announcing itself. `text`
    /// is its endpoint id.
    NearbyGone,
}

impl Default for IrohEventKind {
    fn default() -> Self {
        IrohEventKind::Error
    }
}

/// One event from `IrohEndpoint::recv`. Fields that do not apply to `kind` are zero or empty.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct IrohEvent {
    /// Connection handle, 0 when the event concerns no peer.
    pub peer: u64,
    /// Send counter of a `Frame` or `Message`. Gaps between frames are skipped frames.
    pub sequence: u64,
    /// Ticket, remote endpoint id or error text, depending on `kind`.
    pub text: AzString,
    /// Payload of a `Frame` or `Message`. For the `Error` of a dial that failed, the ticket that `IrohEndpoint::connect` was called with (UTF-8).
    pub data: U8Vec,
    /// Discriminant specifying which event occurred and which payload fields are populated.
    pub kind: IrohEventKind,
    /// Track of a `Frame`.
    pub track: u32,
}

impl IrohEvent {
    pub(crate) fn new(kind: IrohEventKind, peer: u64, text: String) -> Self {
        IrohEvent {
            peer,
            sequence: 0,
            text: AzString::from_string(text),
            data: U8Vec::from_const_slice(&[]),
            kind,
            track: 0,
        }
    }

    /// The dial of `ticket` failed. An app may have several dials on the way, and one may fail long after the app gave it up: the event says
    /// which one it is about.
    #[cfg(az_iroh_engine)]
    pub(crate) fn dial_failed(ticket: &str, why: String) -> Self {
        IrohEvent {
            data: U8Vec::from_vec(ticket.as_bytes().to_vec()),
            ..IrohEvent::new(IrohEventKind::Error, 0, why)
        }
    }

    pub(crate) fn payload(
        kind: IrohEventKind,
        peer: u64,
        track: u32,
        sequence: u64,
        data: Vec<u8>,
    ) -> Self {
        IrohEvent {
            peer,
            sequence,
            text: AzString::from_const_str(""),
            data: U8Vec::from_vec(data),
            kind,
            track,
        }
    }
}

impl_option!(
    IrohEvent,
    OptionIrohEvent,
    copy = false,
    [Debug, Clone, PartialEq]
);

/// One endpoint on the local network, as `IrohEndpoint::nearby_peers` lists it: what it
/// announced, cut down (see `IrohConfig::advertised`) and not dialed.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct IrohNearbyPeer {
    /// Its endpoint id: what `IrohEndpoint::connect` takes to dial it.
    pub endpoint_id: AzString,
    /// Sanitized advertised metadata from `IrohConfig::advertised`, or empty when unset.
    pub advertised: AzString,
    /// The `ip:port` addresses it announced that a dial can use, at most 16.
    pub addresses: StringVec,
}

impl_option!(
    IrohNearbyPeer,
    OptionIrohNearbyPeer,
    copy = false,
    [Debug, Clone, PartialEq]
);
impl_vec!(
    IrohNearbyPeer,
    IrohNearbyPeerVec,
    IrohNearbyPeerVecDestructor,
    IrohNearbyPeerVecDestructorType,
    IrohNearbyPeerVecSlice,
    OptionIrohNearbyPeer
);
impl_vec_debug!(IrohNearbyPeer, IrohNearbyPeerVec);
impl_vec_clone!(
    IrohNearbyPeer,
    IrohNearbyPeerVec,
    IrohNearbyPeerVecDestructor
);
impl_vec_partialeq!(IrohNearbyPeer, IrohNearbyPeerVec);

/// Path and throughput statistics of one connection.
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, Default)]
pub struct IrohPeerStats {
    /// Whether the connection is still open.
    pub connected: bool,
    /// Whether traffic flows over a direct UDP path rather than a relay.
    pub direct: bool,
    /// Smoothed round-trip time of the selected path, in microseconds.
    pub rtt_us: u64,
    /// Congestion window of the selected path, in bytes.
    pub cwnd_bytes: u64,
    /// Total payload and protocol bytes transmitted to this peer.
    pub bytes_sent: u64,
    /// Total payload and protocol bytes received from this peer.
    pub bytes_received: u64,
    /// Cumulative number of QUIC packets detected as lost on the active path.
    pub lost_packets: u64,
    /// Number of media or data frames sent over the connection.
    pub frames_sent: u64,
    /// Number of media or data frames received from the peer.
    pub frames_received: u64,
    /// Outbound frames replaced by a newer frame of the same track before they left.
    pub frames_skipped: u64,
    /// Messages `send_message` accepted for this peer that have not been handed to the
    /// connection yet: the outgoing backlog. It grows while the link is slower than the sender.
    pub messages_queued: u64,
    /// Payload bytes of `messages_queued`.
    pub message_bytes_queued: u64,
}

#[cfg(test)]
#[path = "types_test.rs"]
mod tests;
