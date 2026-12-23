//! The endpoint on the network: bound only inside a mesh command, with the local network for discovery and nothing else.
//!
//! No public relay and no DNS or pkarr lookup (the preset `Minimal`, not iroh's `N0`): those hand the ids of the machines and
//! when they talk to a third party. A relay is asked only when the person named one in `ci.toml` (`[mesh] relay`).
//!
//! The TLS 1.3 of QUIC takes a hybrid key exchange and no other (`azlin_tls::quic`), towards a relay as well: one that offers only a classical key exchange is
//! not reached.

use std::{
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
    str::FromStr,
    sync::Arc,
};

use azlin_mesh::me::PROTOCOL;

use iroh::{
    address_lookup::{self, AddressLookup, EndpointInfo, UserData},
    endpoint::{presets, BindOpts, Connection},
    Endpoint, EndpointAddr, EndpointId, RelayMode, RelayUrl,
};
use iroh_mdns_address_lookup::MdnsAddressLookup;

use super::{
    keys::Identity,
    limits::{BOX_TAG, CONNECT_TIMEOUT, MDNS_SERVICE},
    stranger,
    util::s,
};

/// The tag that a serving machine announces: the program, the name of its network and the short id of it (`azci1:box:home:a1b2c3`).
pub fn box_tag(network: &str, id: &str) -> String {
    format!("{BOX_TAG}:{network}:{id}")
}

/// The network that a tag announces, as its name and short id; `None` for a text that is no tag of a serving machine. A tag
/// without a network gives two empty texts.
pub fn parse_tag(text: &str) -> Option<(String, String)> {
    let rest = text.strip_prefix(BOX_TAG)?;
    if rest.is_empty() {
        return Some((String::new(), String::new()));
    }
    let mut parts = rest.strip_prefix(':')?.split(':');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(name), Some(id), None) if !name.is_empty() && !id.is_empty() => Some((name.to_string(), id.to_string())),
        _ => None,
    }
}

/// What the endpoint does on the local network.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lan {
    /// Nothing: the tests, which dial by address.
    Off,
    /// It looks for boxes (a laptop).
    Look,
    /// It announces itself as a box and looks (a box).
    Announce,
}

/// The endpoint and its mDNS handle.
pub struct Bound {
    pub endpoint: Endpoint,
    pub mdns: Option<MdnsAddressLookup>,
    /// Set when the search of the local network was asked for and could not start (a network without multicast, a sandbox): the
    /// endpoint works, machines are named with their address, and this says why the search is off.
    pub lan_note: Option<String>,
}

/// The relay that the person named, as a way to every machine that is dialed. The machines of one network name the same relay, so one that
/// cannot be reached at its addresses is met there, and the two then try for a direct way (iroh does that itself). Without it a machine
/// waits at the relay and nobody knocks.
#[derive(Clone, Debug)]
struct AtRelay(RelayUrl);

impl AddressLookup for AtRelay {
    fn resolve(&self, id: EndpointId) -> Option<n0_future::boxed::BoxStream<Result<address_lookup::Item, address_lookup::Error>>> {
        let info = EndpointInfo::new(id).with_relay_url(self.0.clone());
        Some(Box::pin(n0_future::stream::once(Ok(address_lookup::Item::new(info, "azci-relay", None)))))
    }
}

/// Binds an endpoint with the key of `identity`, on a port the system picks.
pub async fn bind(identity: &Identity, relay: Option<&str>, lan: Lan) -> Result<Bound, String> {
    bind_on(identity, relay, lan, None, None).await
}

/// Binds an endpoint on the UDP port `port` of every address of this machine (the listener service: the port stays the same from
/// one start to the next). A machine without IPv6 binds IPv4 only.
#[cfg(test)]
pub async fn bind_at(identity: &Identity, relay: Option<&str>, lan: Lan, port: u16) -> Result<Bound, String> {
    bind_on(identity, relay, lan, Some(port), None).await
}

/// Binds a serving machine that announces its network on the local network: `port` as in `bind_at` when given, else one the
/// system picks.
pub async fn bind_announcing(identity: &Identity, relay: Option<&str>, port: Option<u16>, network: &str, id: &str) -> Result<Bound, String> {
    bind_on(identity, relay, Lan::Announce, port, Some(box_tag(network, id))).await
}

async fn bind_on(identity: &Identity, relay: Option<&str>, lan: Lan, port: Option<u16>, tag: Option<String>) -> Result<Bound, String> {
    let mut builder = Endpoint::builder(presets::Minimal)
        .secret_key(identity.secret.clone())
        .crypto_provider(Arc::new(azlin_tls::quic::quic_provider()))
        .alpns(vec![PROTOCOL.to_vec(), stranger::ALPN.to_vec()]);
    if let Some(port) = port {
        builder = builder
            .bind_addr((Ipv4Addr::UNSPECIFIED, port))
            .map_err(|e| format!("the UDP port {port}: {e}"))?
            .bind_addr_with_opts((Ipv6Addr::UNSPECIFIED, port), BindOpts::default().set_is_required(false))
            .map_err(|e| format!("the UDP port {port}: {e}"))?;
    }
    let relay = relay.map(|url| RelayUrl::from_str(url).map_err(|e| format!("the relay {url:?} of ci.toml is not an address: {e}"))).transpose()?;
    builder = builder.relay_mode(relay.clone().map_or(RelayMode::Disabled, |url| RelayMode::custom([url])));
    if lan == Lan::Announce {
        let tag = tag.as_deref().unwrap_or(BOX_TAG).parse::<UserData>().map_err(|e| format!("the tag of a box: {e}"))?;
        builder = builder.user_data_for_address_lookup(tag);
    }
    let endpoint = builder.bind().await.map_err(|e| match port {
        Some(port) => format!("could not bind UDP port {port}: {e}\nNext: another program holds the port; `azci set port N` names another one"),
        None => format!("could not bind the endpoint: {e}"),
    })?;
    if let Some(url) = relay {
        endpoint.address_lookup().map_err(s)?.add(AtRelay(url));
    }
    let mut lan_note = None;
    let mdns = if lan == Lan::Off {
        None
    } else {
        let built = MdnsAddressLookup::builder().service_name(MDNS_SERVICE).advertise(lan == Lan::Announce).build(endpoint.id());
        match built {
            Ok(mdns) => {
                let services = endpoint.address_lookup().map_err(s)?;
                services.add(mdns.clone());
                Some(mdns)
            }
            Err(why) => {
                lan_note = Some(format!("the search of the local network did not start ({why}); name a machine with --at ID@IP:PORT"));
                None
            }
        }
    };
    Ok(Bound { endpoint, mdns, lan_note })
}

/// The first IPv4 port the endpoint listens on.
pub fn port_of(endpoint: &Endpoint) -> Option<u16> {
    endpoint.bound_sockets().iter().find(|socket| socket.is_ipv4()).map(SocketAddr::port)
}

/// Dials a machine by the id of its endpoint, for the words of `protocol` (`azlin_mesh::me::PROTOCOL` or [`stranger::ALPN`]); `hints` are addresses it was seen at (the local network's search finds it again when they are
/// old). Gives up after [`CONNECT_TIMEOUT`].
pub async fn connect(endpoint: &Endpoint, id: EndpointId, hints: &[SocketAddr], protocol: &[u8]) -> Result<Connection, String> {
    let mut addr = EndpointAddr::new(id);
    for hint in hints {
        addr = addr.with_ip_addr(*hint);
    }
    match tokio::time::timeout(CONNECT_TIMEOUT, endpoint.connect(addr, protocol)).await {
        Ok(Ok(conn)) => Ok(conn),
        Ok(Err(why)) => Err(format!("could not connect: {why}")),
        Err(_) => Err(format!("no answer within {} seconds", CONNECT_TIMEOUT.as_secs())),
    }
}

#[cfg(test)]
#[path = "endpoint_test.rs"]
mod tests;
