//! Local-network peer discovery and multicast announcement for the iroh engine.
//!
//! Announces only the endpoint ID, public key, and link-usable addresses
//! ([`announced_on_the_link`]), never relay URLs. Received addresses are filtered by
//! [`usable_peer_addr`] and capped at [`MAX_ADDRESSES_PER_PEER`] ([`LocalLookup`]);
//! peer-supplied relays are ignored, and connections remain authenticated by endpoint ID.
//!
//! Uses mDNS (`mdns.rs`) everywhere except iOS (`bonjour.rs`).

use std::{
    borrow::Cow,
    net::{IpAddr, Ipv6Addr, SocketAddr},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

use iroh::{
    address_lookup::{
        AddrFilter, AddressLookup, EndpointData, EndpointInfo, Error as LookupError, Item,
    },
    Endpoint, EndpointId, TransportAddr,
};
use n0_future::{boxed::BoxStream, StreamExt};

use super::{nearby::Nearby, types::IrohConfig};

/// The most addresses of one announcement that a dial gets: a computer has a handful (an IPv4
/// address, a few IPv6 ones with their privacy variants); an announcement of hundreds is hostile.
pub(super) const MAX_ADDRESSES_PER_PEER: usize = 16;

/// Whatever a start of local discovery keeps alive for as long as the engine lives (Android's
/// multicast lock); it is dropped with the engine.
pub(super) type Held = Box<dyn std::any::Any + Send + Sync>;

/// What a config asks local discovery to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Wanted {
    /// Disabled, or running in `relay_only` mode without a UDP socket.
    Off,
    /// Look for peers, do not announce: an endpoint that accepts nobody is a client.
    Look,
    /// Look for peers and announce this endpoint.
    LookAndAnnounce,
}

/// What `config` asks for.
pub(super) fn wanted(config: &IrohConfig) -> Wanted {
    if !config.local_discovery || config.relay_only {
        return Wanted::Off;
    }
    let accepts_nobody = config
        .allowed_peers
        .as_ref()
        .is_some_and(|peers| peers.as_ref().is_empty());
    if accepts_nobody {
        Wanted::Look
    } else {
        Wanted::LookAndAnnounce
    }
}

/// What local discovery is doing for one engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum LocalDiscoveryState {
    /// Not asked for.
    Off,
    /// Running; `announcing` says whether this endpoint announces itself.
    On { announcing: bool },
    /// Asked for, and the network or the OS refused it. The endpoint works without it.
    Unavailable(String),
}

impl LocalDiscoveryState {
    /// The text of `IrohEndpoint::local_discovery_status`: it starts with `off`, `on` or
    /// `unavailable:`. `ignored` counts the announced addresses that were not believed.
    pub(super) fn status(&self, ignored: u64) -> String {
        match self {
            LocalDiscoveryState::Off => "off".to_string(),
            LocalDiscoveryState::On { announcing } => {
                let mut text = if *announcing {
                    "on".to_string()
                } else {
                    "on, looking only (this endpoint announces nothing: it accepts nobody, or the \
                     platform, iOS, never announces)"
                        .to_string()
                };
                if ignored > 0 {
                    text.push_str(&format!("; {ignored} announced addresses were not used"));
                }
                text
            }
            LocalDiscoveryState::Unavailable(reason) => format!("unavailable: {reason}"),
        }
    }
}

/// How an endpoint finds peers on the local network. The engine starts one once its endpoint is
/// bound; a test starts its own.
pub(super) trait LocalDiscovery: Send + Sync {
    /// Whether this platform can announce the endpoint at all. An iPhone does not: it is a client
    /// of the Mac, and Bonjour of an app without the multicast entitlement only browses.
    fn can_announce(&self) -> bool {
        true
    }

    /// Starts discovery for `endpoint` inside the engine runtime, notifying `nearby` of peer
    /// changes and counting rejected addresses in `ignored`. Errors leave the endpoint running without it.
    fn start(
        &self,
        endpoint: &Endpoint,
        announce: bool,
        ignored: &Arc<AtomicU64>,
        nearby: &Arc<Nearby>,
    ) -> Result<Option<Held>, String>;
}

/// The local-network discovery of this platform: mDNS on raw multicast sockets, and on iOS (where
/// `az_iroh_mdns` is off, see build.rs) the system's Bonjour.
pub(super) fn platform() -> Box<dyn LocalDiscovery> {
    #[cfg(az_iroh_mdns)]
    {
        Box::new(super::mdns::MdnsDiscovery)
    }
    #[cfg(not(az_iroh_mdns))]
    {
        Box::new(super::bonjour::BonjourDiscovery)
    }
}

/// Returns whether an announced `addr` is directly dialable (non-zero port, routable on the
/// host, excluding unspecified, loopback, multicast, broadcast, and IPv6 link-local addresses).
pub(super) fn usable_peer_addr(addr: &SocketAddr) -> bool {
    if addr.port() == 0 {
        return false;
    }
    match addr.ip().to_canonical() {
        IpAddr::V4(ip) => {
            !(ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() || ip.is_broadcast())
        }
        IpAddr::V6(ip) => {
            !(ip.is_unspecified()
                || ip.is_loopback()
                || ip.is_multicast()
                || is_link_local_v6(&ip))
        }
    }
}

/// `fe80::/10`.
fn is_link_local_v6(ip: &Ipv6Addr) -> bool {
    (ip.segments()[0] & 0xffc0) == 0xfe80
}

/// Returns whether `addr` is appropriate to announce on the local link (excluding public STUN
/// server-reflexive IPv4 addresses and relay addresses).
pub(super) fn announced_on_the_link(addr: &TransportAddr) -> bool {
    match addr {
        TransportAddr::Ip(socket) => {
            usable_peer_addr(socket)
                && match socket.ip().to_canonical() {
                    IpAddr::V4(ip) => ip.is_private() || ip.is_link_local(),
                    IpAddr::V6(_) => true,
                }
        }
        _ => false,
    }
}

/// The filter the endpoint publishes through to the local link ([`announced_on_the_link`]).
pub(super) fn announce_filter() -> AddrFilter {
    AddrFilter::new(|addrs| {
        Cow::Owned(
            addrs
                .iter()
                .filter(|addr| announced_on_the_link(addr))
                .cloned()
                .collect(),
        )
    })
}

/// Filters an announcement down to at most [`MAX_ADDRESSES_PER_PEER`] usable direct addresses,
/// stripping relays and user data and adding excluded counts to `ignored`.
pub(super) fn sanitised(item: Item, ignored: &AtomicU64) -> Item {
    let id = item.endpoint_id();
    let provenance = item.provenance();
    let updated = item.last_updated();
    let mut kept: Vec<SocketAddr> = Vec::new();
    let mut left_out = 0u64;
    for addr in item.ip_addrs() {
        if kept.len() < MAX_ADDRESSES_PER_PEER && usable_peer_addr(addr) {
            kept.push(*addr);
        } else {
            left_out += 1;
        }
    }
    if left_out > 0 {
        ignored.fetch_add(left_out, Ordering::Relaxed);
    }
    let mut data = EndpointData::default();
    data.add_ip_addrs(kept);
    Item::new(EndpointInfo::from_parts(id, data), provenance, updated)
}

/// The lookup an endpoint gets for local discovery: `inner` finds the announcements, this keeps
/// what a dial may believe of them ([`sanitised`]).
#[derive(Debug)]
pub(super) struct LocalLookup<L> {
    inner: L,
    ignored: Arc<AtomicU64>,
    nearby: Arc<Nearby>,
}

impl<L> LocalLookup<L> {
    pub(super) fn new(inner: L, ignored: Arc<AtomicU64>, nearby: Arc<Nearby>) -> Self {
        LocalLookup {
            inner,
            ignored,
            nearby,
        }
    }
}

impl<L: AddressLookup> AddressLookup for LocalLookup<L> {
    fn publish(&self, data: &EndpointData) {
        self.inner.publish(data);
    }

    fn resolve(&self, endpoint_id: EndpointId) -> Option<BoxStream<Result<Item, LookupError>>> {
        let ignored = self.ignored.clone();
        let nearby = self.nearby.clone();
        let found = self.inner.resolve(endpoint_id)?;
        Some(Box::pin(found.map(move |found| {
            found.map(|item| {
                // an endpoint that a dial finds is on the network: the list hears it too
                nearby.seen(item.endpoint_info());
                sanitised(item, &ignored)
            })
        })))
    }
}

#[cfg(test)]
#[path = "discovery_test.rs"]
mod tests;
