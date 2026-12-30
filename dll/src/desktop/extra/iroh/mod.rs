//! `azul.iroh`: peer-to-peer QUIC connections with hole punching and relay fallback.
//!
//! The `IrohEndpoint` handle is always compiled; the iroh engine behind it needs the `iroh`
//! feature on a target its crypto provider builds for (`cfg(az_iroh_engine)`, see build.rs).
//! Delivery is poll-based: drain `recv` from a timer.

pub mod loadbalancer;
mod types;

#[cfg(az_iroh_engine)]
mod discovery;
#[cfg(az_iroh_engine)]
mod engine;
#[cfg(az_iroh_engine)]
mod limits;
#[cfg(az_iroh_engine)]
mod multicast_lock;
#[cfg(az_iroh_engine)]
mod nearby;
#[cfg(az_iroh_engine)]
mod platform;
#[cfg(az_iroh_engine)]
mod dns_wire;
#[cfg(az_iroh_bonjour)]
mod bonjour;
#[cfg(az_iroh_mdns)]
mod mdns;

use core::ffi::c_void;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

use azul_css::{AzString, StringVec, U8Vec};
use azul_layout::callbacks::ResultU8VecString;

pub use self::types::*;

/// A QUIC endpoint that dials and accepts peers by ticket and exchanges frames and messages with them.
///
/// Copies share one endpoint; it closes when the last copy is dropped or `close` is called.
#[repr(C)]
#[derive(Debug)]
pub struct IrohEndpoint {
    /// Opaque pointer to the underlying `IrohEndpoint` state.
    pub ptr: *mut c_void,
    /// Whether dropping this handle destroys the owned allocation (managed internally across copies and FFI calls).
    pub run_destructor: bool,
}

struct Inner {
    #[cfg(az_iroh_engine)]
    engine: Option<engine::Engine>,
    errors: Mutex<VecDeque<IrohEvent>>,
}

impl Clone for IrohEndpoint {
    fn clone(&self) -> Self {
        if self.ptr.is_null() {
            return Self::default();
        }
        unsafe { Arc::increment_strong_count(self.ptr.cast_const().cast::<Inner>()) };
        IrohEndpoint {
            ptr: self.ptr,
            run_destructor: true,
        }
    }
}

impl Default for IrohEndpoint {
    fn default() -> Self {
        IrohEndpoint {
            ptr: core::ptr::null_mut(),
            run_destructor: false,
        }
    }
}

impl Drop for IrohEndpoint {
    fn drop(&mut self) {
        if self.run_destructor && !self.ptr.is_null() {
            drop(unsafe { Arc::from_raw(self.ptr.cast_const().cast::<Inner>()) });
        }
        self.ptr = core::ptr::null_mut();
        self.run_destructor = false;
    }
}

impl IrohEndpoint {
    fn from_inner(inner: Inner) -> Self {
        IrohEndpoint {
            ptr: Arc::into_raw(Arc::new(inner)).cast_mut().cast::<c_void>(),
            run_destructor: true,
        }
    }

    fn failed(reason: String) -> Self {
        Self::from_inner(Inner {
            #[cfg(az_iroh_engine)]
            engine: None,
            errors: Mutex::new(VecDeque::from([IrohEvent::new(
                IrohEventKind::Error,
                0,
                reason,
            )])),
        })
    }

    fn inner(&self) -> Option<&Inner> {
        unsafe { self.ptr.cast_const().cast::<Inner>().as_ref() }
    }

    #[cfg(az_iroh_engine)]
    fn engine(&self) -> Option<&engine::Engine> {
        self.inner()?.engine.as_ref()
    }

    fn report(&self, reason: String) {
        if let Some(inner) = self.inner() {
            let mut errors = inner.errors.lock().unwrap_or_else(|e| e.into_inner());
            errors.push_back(IrohEvent::new(IrohEventKind::Error, 0, reason));
        }
    }

    /// Binds an endpoint; on failure, `is_bound` is `false` and the first `recv` yields an `Error` event.
    ///
    /// On Android, calling this before the activity exists (such as from a constructor or `main`) fails in the same way instead of aborting; bind from a callback after the window is created.
    ///
    /// # Arguments
    ///
    /// * `config` - Config parameter (`IrohConfig`, passed as `IrohConfig`).
    ///
    /// # Returns
    ///
    /// A new `IrohEndpoint` instance initialized via `bind` (for example `IrohEndpoint::bind(...)`).
    pub fn bind(config: IrohConfig) -> Self {
        #[cfg(az_iroh_engine)]
        {
            match engine::Engine::bind(&config) {
                Ok(engine) => Self::from_inner(Inner {
                    engine: Some(engine),
                    errors: Mutex::default(),
                }),
                Err(reason) => Self::failed(reason),
            }
        }
        #[cfg(not(az_iroh_engine))]
        {
            let _ = config;
            let reason = "this build has no iroh engine: rebuild azul-dll with --features iroh on a \
             target the transport supports";
            static ANNOUNCE: std::sync::Once = std::sync::Once::new();
            ANNOUNCE.call_once(|| eprintln!("[azul][iroh] IrohEndpoint::bind: {reason}"));
            Self::failed(reason.to_string())
        }
    }

    /// Whether the endpoint is bound and not closed.
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    pub fn is_bound(&self) -> bool {
        #[cfg(az_iroh_engine)]
        {
            self.engine().is_some_and(|engine| engine.is_bound())
        }
        #[cfg(not(az_iroh_engine))]
        {
            false
        }
    }

    /// Public key identifying this endpoint, as lowercase hex. Empty when not bound.
    ///
    /// # Returns
    ///
    /// Computed `String` result (for example `"Hello"`).
    pub fn endpoint_id(&self) -> AzString {
        #[cfg(az_iroh_engine)]
        if let Some(engine) = self.engine() {
            return AzString::from_string(engine.endpoint_id());
        }
        AzString::from_const_str("")
    }

    /// The 32-byte identity key, for `IrohConfig::with_secret_key` on the next start. Empty when not bound.
    ///
    /// # Returns
    ///
    /// Resulting `U8Vec` value from `IrohEndpoint::secret_key`.
    pub fn secret_key(&self) -> U8Vec {
        #[cfg(az_iroh_engine)]
        if let Some(engine) = self.engine() {
            return U8Vec::from_vec(engine.secret_key());
        }
        U8Vec::from_const_slice(&[])
    }

    /// Dialing string with this endpoint's id and current addresses. Empty when not bound.
    ///
    /// # Returns
    ///
    /// Computed `String` result (for example `"Hello"`).
    pub fn ticket(&self) -> AzString {
        #[cfg(az_iroh_engine)]
        if let Some(engine) = self.engine() {
            return AzString::from_string(engine.ticket());
        }
        AzString::from_const_str("")
    }

    /// Dialing string with this endpoint's id and its relay, without its IP addresses. Empty when not bound, and while the endpoint has no relay. Who connects can still see the IP addresses, unless the endpoint is `relay_only`.
    ///
    /// # Returns
    ///
    /// The ticket string, or an empty string.
    pub fn relay_ticket(&self) -> AzString {
        #[cfg(az_iroh_engine)]
        if let Some(engine) = self.engine() {
            return AzString::from_string(engine.relay_ticket());
        }
        AzString::from_const_str("")
    }

    /// Endpoint ID that `ticket` names, as lowercase hex; an endpoint ID names itself. Empty when `ticket` is neither. The connection that `connect` makes comes from this ID.
    ///
    /// # Arguments
    ///
    /// * `ticket` - Ticket string or endpoint ID.
    ///
    /// # Returns
    ///
    /// The endpoint ID, or an empty string.
    pub fn id_in_ticket(&self, ticket: AzString) -> AzString {
        #[cfg(az_iroh_engine)]
        let id = AzString::from_string(engine::id_in_ticket(ticket.as_str()));
        #[cfg(not(az_iroh_engine))]
        let id = {
            let _ = ticket;
            AzString::from_const_str("")
        };
        id
    }

    /// The relays that `ticket` names, except iroh's public ones and those in `known`: `https://host:port/path/` each, without a user name. `connect` reaches every relay that a ticket names, and whoever runs it sees the IP address of this endpoint; an app that wants to ask first asks here. This connects to nobody. Empty when the ticket names no other relay, and for a text that is no ticket.
    ///
    /// # Arguments
    ///
    /// * `ticket` - Ticket string or endpoint ID.
    /// * `known` - URLs of the relays that need no question. A text that is no URL counts for nothing.
    ///
    /// # Returns
    ///
    /// The URLs of the relays that are not known.
    pub fn unknown_relays_in_ticket(&self, ticket: AzString, known: StringVec) -> StringVec {
        #[cfg(az_iroh_engine)]
        let relays: Vec<AzString> = engine::unknown_relays_in_ticket(ticket.as_str(), known.as_ref())
            .into_iter()
            .map(AzString::from_string)
            .collect();
        #[cfg(not(az_iroh_engine))]
        let relays: Vec<AzString> = {
            // drop: a build without the engine cannot connect, so it reaches no relay.
            let _ = (ticket, known);
            Vec::new()
        };
        StringVec::from_vec(relays)
    }

    /// Dials the peer identified by `ticket` or endpoint ID; queues `PeerConnected` or `Error` events and returns `false` if dialing cannot start.
    ///
    /// # Arguments
    ///
    /// * `ticket` - Ticket string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// `true` if `connect` succeeded or matched, or `false` otherwise.
    pub fn connect(&self, ticket: AzString) -> bool {
        #[cfg(az_iroh_engine)]
        let result = match self.engine() {
            Some(engine) => engine.connect(ticket.as_str()),
            None => Err("the endpoint is not bound".to_string()),
        };
        #[cfg(not(az_iroh_engine))]
        let result: Result<(), String> = {
            let _ = ticket;
            Err("this build has no iroh engine".to_string())
        };
        match result {
            Ok(()) => true,
            Err(reason) => {
                self.report(reason);
                false
            }
        }
    }

    /// Sends `data` over a bidirectional stream to `endpoint_id` (using `addresses` and optional `relay_url`) and returns the peer's response. Blocking: call from a background thread.
    ///
    /// # Arguments
    ///
    /// * `endpoint_id` - Endpoint id string (for example `"Hello"`).
    /// * `addresses` - Addresses parameter (`StringVec`, passed as `StringVec`).
    /// * `relay_url` - Relay url string (for example `"https://example.com"`).
    /// * `data` - Raw byte slice/buffer (`U8Vec`, for example `b"\x89PNG..."`).
    /// * `half_close` - Boolean flag controlling `half_close` (`true` or `false`).
    /// * `timeout_secs` - Timeout secs value as `u32` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// `ResultU8VecString::Ok(...)` on success, or `Err(...)` describing what failed.
    pub fn request(
        &self,
        endpoint_id: AzString,
        addresses: StringVec,
        relay_url: AzString,
        data: U8Vec,
        half_close: bool,
        timeout_secs: u32,
    ) -> ResultU8VecString {
        #[cfg(az_iroh_engine)]
        let result = match self.engine() {
            Some(engine) => {
                let addresses: Vec<String> = addresses
                    .as_ref()
                    .iter()
                    .map(|a| a.as_str().to_string())
                    .collect();
                engine.request(
                    endpoint_id.as_str(),
                    &addresses,
                    relay_url.as_str(),
                    data.as_ref(),
                    half_close,
                    std::time::Duration::from_secs(u64::from(timeout_secs)),
                )
            }
            None => Err("the endpoint is not bound".to_string()),
        };
        #[cfg(not(az_iroh_engine))]
        let result: Result<Vec<u8>, String> = {
            let _ = (endpoint_id, addresses, relay_url, half_close, timeout_secs);
            drop(data);
            Err("this build has no iroh engine".to_string())
        };
        ResultU8VecString::from(result.map_err(AzString::from))
    }

    /// Queues a frame for one peer. A newer frame of the same track replaces one that has not left yet.
    ///
    /// # Arguments
    ///
    /// * `peer` - Peer value as `u64` (for example `0` or `1`).
    /// * `track` - Track value as `u32` (for example `0` or `1`).
    /// * `data` - Raw byte slice/buffer (`U8Vec`, for example `b"\x89PNG..."`).
    ///
    /// # Returns
    ///
    /// `true` if `send_frame` succeeded or matched, or `false` otherwise.
    pub fn send_frame(&self, peer: u64, track: u32, data: U8Vec) -> bool {
        #[cfg(az_iroh_engine)]
        if let Some(engine) = self.engine() {
            return engine.send_frame(Some(peer), track, data.as_ref());
        }
        let _ = (peer, track);
        drop(data);
        false
    }

    /// Queues a frame for every connected peer, replacing unsent frames of the track. False without peers.
    ///
    /// # Arguments
    ///
    /// * `track` - Track value as `u32` (for example `0` or `1`).
    /// * `data` - Raw byte slice/buffer (`U8Vec`, for example `b"\x89PNG..."`).
    ///
    /// # Returns
    ///
    /// `true` if `broadcast_frame` succeeded or matched, or `false` otherwise.
    pub fn broadcast_frame(&self, track: u32, data: U8Vec) -> bool {
        #[cfg(az_iroh_engine)]
        if let Some(engine) = self.engine() {
            return engine.send_frame(None, track, data.as_ref());
        }
        let _ = track;
        drop(data);
        false
    }

    /// Sends a reliable message. The peer receives messages in the order they were sent.
    ///
    /// # Arguments
    ///
    /// * `peer` - Peer value as `u64` (for example `0` or `1`).
    /// * `data` - Raw byte slice/buffer (`U8Vec`, for example `b"\x89PNG..."`).
    ///
    /// # Returns
    ///
    /// `true` if `send_message` succeeded or matched, or `false` otherwise.
    pub fn send_message(&self, peer: u64, data: U8Vec) -> bool {
        #[cfg(az_iroh_engine)]
        if let Some(engine) = self.engine() {
            return engine.send_message(peer, data.as_ref());
        }
        let _ = peer;
        drop(data);
        false
    }

    /// Sets send priority for `track` across connected peers (higher values take precedence; returns `false` if unbound).
    ///
    /// # Arguments
    ///
    /// * `track` - Track value as `u32` (for example `0` or `1`).
    /// * `priority` - Priority value as `i32` (for example `0` or `-1`).
    ///
    /// # Returns
    ///
    /// `true` if `set_track_priority` succeeded or matched, or `false` otherwise.
    pub fn set_track_priority(&self, track: u32, priority: i32) -> bool {
        #[cfg(az_iroh_engine)]
        if let Some(engine) = self.engine() {
            engine.set_track_priority(track, priority);
            return true;
        }
        let _ = (track, priority);
        false
    }

    /// Sends messages, to every peer, at `priority` from the next message on (default 1, above frames at 0). False when not bound.
    ///
    /// # Arguments
    ///
    /// * `priority` - Priority value as `i32` (for example `0` or `-1`).
    ///
    /// # Returns
    ///
    /// `true` if `set_message_priority` succeeded or matched, or `false` otherwise.
    pub fn set_message_priority(&self, priority: i32) -> bool {
        #[cfg(az_iroh_engine)]
        if let Some(engine) = self.engine() {
            engine.set_message_priority(priority);
            return true;
        }
        let _ = priority;
        false
    }

    /// Restricts incoming connections to `peers` (an empty list rejects all peers). Returns `false` if any peer ID fails to parse or the endpoint is unbound.
    ///
    /// # Arguments
    ///
    /// * `peers` - Peers parameter (`StringVec`, passed as `StringVec`).
    ///
    /// # Returns
    ///
    /// `true` if `set_allowed_peers` succeeded or matched, or `false` otherwise.
    pub fn set_allowed_peers(&self, peers: StringVec) -> bool {
        #[cfg(az_iroh_engine)]
        if let Some(engine) = self.engine() {
            let peers = peers
                .as_ref()
                .iter()
                .map(|peer| peer.as_str().to_string())
                .collect();
            return engine.set_allowed_peers(Some(peers)).is_ok();
        }
        drop(peers);
        false
    }

    /// Clears the peer allowlist configured by `with_allowed_peers` or `set_allowed_peers` so future connections are accepted from any peer; returns `false` if unbound.
    ///
    /// # Returns
    ///
    /// `true` if `clear_allowed_peers` succeeded or matched, or `false` otherwise.
    pub fn clear_allowed_peers(&self) -> bool {
        #[cfg(az_iroh_engine)]
        if let Some(engine) = self.engine() {
            return engine.set_allowed_peers(None).is_ok();
        }
        false
    }

    /// Updates the local-network advertisement text while bound (applying the same sanitization and 245-byte limit as `IrohConfig::advertised`; `local_discovery_status` reports truncation). Passing an empty string stops advertising; returns `false` if unbound.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// `true` if `set_advertised` succeeded or matched, or `false` otherwise.
    pub fn set_advertised(&self, text: AzString) -> bool {
        #[cfg(az_iroh_engine)]
        if let Some(engine) = self.engine() {
            engine.set_advertised(text.as_str());
            return true;
        }
        drop(text);
        false
    }

    /// Returns endpoints currently announcing on the local network (up to 64 peers with 16 addresses each) backing `NearbyAppeared` and `NearbyGone` events, or empty if unbound.
    ///
    /// Does not initiate connections; pass a peer's endpoint ID to `connect` to dial it.
    ///
    /// # Returns
    ///
    /// Resulting `IrohNearbyPeerVec` value from `IrohEndpoint::nearby_peers`.
    pub fn nearby_peers(&self) -> IrohNearbyPeerVec {
        #[cfg(az_iroh_engine)]
        if let Some(engine) = self.engine() {
            return IrohNearbyPeerVec::from_vec(
                engine
                    .nearby_peers()
                    .iter()
                    .map(IrohNearbyPeer::from)
                    .collect(),
            );
        }
        IrohNearbyPeerVec::from_vec(Vec::new())
    }

    /// Returns local-network discovery status (`"off"`, `"on"`, or `"unavailable: <reason>"` when multicast or permissions are denied), or empty if unbound; the endpoint operates normally without local discovery.
    ///
    /// # Returns
    ///
    /// Computed `String` result (for example `"Hello"`).
    pub fn local_discovery_status(&self) -> AzString {
        #[cfg(az_iroh_engine)]
        if let Some(engine) = self.engine() {
            return AzString::from_string(engine.local_discovery_status());
        }
        AzString::from_const_str("")
    }

    /// Closes the connection to `peer`. Returns false when no such connection is open.
    ///
    /// # Arguments
    ///
    /// * `peer` - Peer value as `u64` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// `true` if `disconnect` succeeded or matched, or `false` otherwise.
    pub fn disconnect(&self, peer: u64) -> bool {
        #[cfg(az_iroh_engine)]
        if let Some(engine) = self.engine() {
            return engine.disconnect(peer);
        }
        let _ = peer;
        false
    }

    /// Number of open connections.
    ///
    /// # Returns
    ///
    /// Computed `usize` result (for example `0` or `1`).
    pub fn peer_count(&self) -> usize {
        #[cfg(az_iroh_engine)]
        if let Some(engine) = self.engine() {
            return engine.peer_count();
        }
        0
    }

    /// Endpoint id of the peer behind a connection handle. Empty when the connection is gone.
    ///
    /// # Arguments
    ///
    /// * `peer` - Peer value as `u64` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// Computed `String` result (for example `"Hello"`).
    pub fn peer_endpoint_id(&self, peer: u64) -> AzString {
        #[cfg(az_iroh_engine)]
        if let Some(id) = self
            .engine()
            .and_then(|engine| engine.peer_endpoint_id(peer))
        {
            return AzString::from_string(id);
        }
        let _ = peer;
        AzString::from_const_str("")
    }

    /// Path and throughput statistics of a connection. All zero when the connection is gone.
    ///
    /// # Arguments
    ///
    /// * `peer` - Peer value as `u64` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// Resulting `IrohPeerStats` value from `IrohEndpoint::peer_stats`.
    pub fn peer_stats(&self, peer: u64) -> IrohPeerStats {
        #[cfg(az_iroh_engine)]
        if let Some(engine) = self.engine() {
            return engine.peer_stats(peer);
        }
        let _ = peer;
        IrohPeerStats::default()
    }

    /// Takes the next event. Connection events and messages come first, then the newest frame of each track in turn.
    ///
    /// # Returns
    ///
    /// `OptionIrohEvent::Some(IrohEvent)` when available, or `OptionIrohEvent::None` if absent.
    pub fn recv(&self) -> OptionIrohEvent {
        let Some(inner) = self.inner() else {
            return OptionIrohEvent::None;
        };
        if let Some(error) = inner
            .errors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop_front()
        {
            return OptionIrohEvent::Some(error);
        }
        #[cfg(az_iroh_engine)]
        if let Some(event) = inner.engine.as_ref().and_then(|engine| engine.recv()) {
            return OptionIrohEvent::Some(event);
        }
        OptionIrohEvent::None
    }

    /// Closes the endpoint and its connections for every copy of this handle, then releases this copy.
    pub fn close(&mut self) {
        #[cfg(az_iroh_engine)]
        if let Some(engine) = self.engine() {
            engine.close();
        }
        if self.run_destructor && !self.ptr.is_null() {
            drop(unsafe { Arc::from_raw(self.ptr.cast_const().cast::<Inner>()) });
        }
        self.ptr = core::ptr::null_mut();
        self.run_destructor = false;
    }
}

/// Asks for the networks of the phone once, before a file of somebody else is read.
///
/// The first time `netdev` is asked on Android, it takes the panic hook away for a moment. After a decoder stopped on a damaged file nobody
/// may do that any more: `std` holds the lock of the hook from then on (`azlin_contain`), and the whole network code would wait for ever.
#[cfg(all(az_iroh_engine, target_os = "android"))]
pub(crate) fn ask_for_the_networks_once() {
    // the answer is not needed: from now on it knows whether Java can be asked
    drop(netdev::get_interfaces());
}

// netdev and n0-dns-resolver call SCNetworkInterface*/SCDynamicStore* without declaring the framework.
#[cfg(all(az_iroh_engine, target_os = "macos"))]
#[link(name = "SystemConfiguration", kind = "framework")]
extern "C" {}

#[cfg(test)]
#[path = "mod_test.rs"]
mod tests;
