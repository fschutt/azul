//! The endpoint on the network: bound only inside a mesh command, with the local network for discovery and nothing else.
//!
//! No public relay and no DNS or pkarr lookup (the preset `Minimal`, not iroh's `N0`): those hand the ids of the machines and
//! when they talk to a third party. A relay is asked only when the person named one in `ci.toml` (`[mesh] relay`).

use std::{
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
    str::FromStr,
};

use iroh::{
    address_lookup::UserData,
    endpoint::{presets, BindOpts, Connection},
    Endpoint, EndpointAddr, EndpointId, RelayMode, RelayUrl,
};
use iroh_mdns_address_lookup::MdnsAddressLookup;

use super::{
    keys::Identity,
    limits::{ALPN, BOX_TAG, CONNECT_TIMEOUT, MDNS_SERVICE},
    util::s,
};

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

/// Binds an endpoint with the key of `identity`, on a port the system picks.
pub async fn bind(identity: &Identity, relay: Option<&str>, lan: Lan) -> Result<Bound, String> {
    bind_on(identity, relay, lan, None).await
}

/// Binds an endpoint on the UDP port `port` of every address of this machine (the listener service: the port stays the same from
/// one start to the next). A machine without IPv6 binds IPv4 only.
pub async fn bind_at(identity: &Identity, relay: Option<&str>, lan: Lan, port: u16) -> Result<Bound, String> {
    bind_on(identity, relay, lan, Some(port)).await
}

async fn bind_on(identity: &Identity, relay: Option<&str>, lan: Lan, port: Option<u16>) -> Result<Bound, String> {
    let mut builder = Endpoint::builder(presets::Minimal).secret_key(identity.secret.clone()).alpns(vec![ALPN.to_vec()]);
    if let Some(port) = port {
        builder = builder
            .bind_addr((Ipv4Addr::UNSPECIFIED, port))
            .map_err(|e| format!("the UDP port {port}: {e}"))?
            .bind_addr_with_opts((Ipv6Addr::UNSPECIFIED, port), BindOpts::default().set_is_required(false))
            .map_err(|e| format!("the UDP port {port}: {e}"))?;
    }
    builder = match relay {
        None => builder.relay_mode(RelayMode::Disabled),
        Some(url) => {
            let url = RelayUrl::from_str(url).map_err(|e| format!("the relay {url:?} of ci.toml is not an address: {e}"))?;
            builder.relay_mode(RelayMode::custom([url]))
        }
    };
    if lan == Lan::Announce {
        let tag = BOX_TAG.parse::<UserData>().map_err(|e| format!("the tag of a box: {e}"))?;
        builder = builder.user_data_for_address_lookup(tag);
    }
    let endpoint = builder.bind().await.map_err(|e| match port {
        Some(port) => format!("could not bind UDP port {port}: {e}\nNext: another program holds the port; `azci set port N` names another one"),
        None => format!("could not bind the endpoint: {e}"),
    })?;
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
                lan_note = Some(format!("the search of the local network did not start ({why}); name a machine with --box ID --at IP:PORT"));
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

/// Dials a box by its id; `hints` are addresses it was seen at (the local network's search finds it again when they are
/// old). Gives up after [`CONNECT_TIMEOUT`].
pub async fn connect(endpoint: &Endpoint, id: EndpointId, hints: &[SocketAddr]) -> Result<Connection, String> {
    let mut addr = EndpointAddr::new(id);
    for hint in hints {
        addr = addr.with_ip_addr(*hint);
    }
    match tokio::time::timeout(CONNECT_TIMEOUT, endpoint.connect(addr, ALPN)).await {
        Ok(Ok(conn)) => Ok(conn),
        Ok(Err(why)) => Err(format!("could not connect: {why}")),
        Err(_) => Err(format!("no answer within {} seconds", CONNECT_TIMEOUT.as_secs())),
    }
}

#[cfg(test)]
#[path = "endpoint_test.rs"]
mod tests;
