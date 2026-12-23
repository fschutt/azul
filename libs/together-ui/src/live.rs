//! azul's endpoint under a document that several people write: its events go in, what is to be sent goes out. An app keeps
//! a [`Live`] beside its document and calls [`Live::pump`] from a timer, a few times a second.

use std::str::FromStr as _;

use azlin_together::{Files, Report, Setup, Together};
use azul::{
    iroh::{IrohConfig, IrohEndpoint, IrohEventKind, IrohRelayMode},
    str::String as AzString,
    vec::U8Vec,
};
use azul_room_core::find::Place;
use iroh_base::{EndpointAddr, EndpointId, RelayUrl};
use iroh_tickets::endpoint::EndpointTicket;

/// The protocol of these connections: AzChat's and AzMeet's are others, and never meet them.
const ALPN: &str = "azlin-together/1";
/// The largest message that is read: a line of a document on its way to the device it lies on.
const FRAME_MAX: u32 = 256 * 1024;
/// The track of the momentary messages.
const MOMENTS: u32 = 1;
/// After so long without a relay the endpoint is taken as it is (ms).
const NO_RELAY_MS: u64 = 10_000;
/// After an endpoint that did not come up the next one is tried after so long (ms).
const AGAIN_MS: u64 = 15_000;

/// Which relay finds the others and carries what has no direct way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Relay {
    /// The public ones, as for AzChat and AzMeet.
    Default,
    /// The one of the settings.
    At(String),
}

/// A place as the ticket azul's endpoint dials: the id and the relay, no address.
fn ticket(place: &Place) -> Option<String> {
    let addr = EndpointAddr::new(EndpointId::from_str(&place.node).ok()?);
    let addr = match &place.relay {
        Some(relay) => addr.with_relay_url(RelayUrl::from_str(relay).ok()?),
        None => addr,
    };
    Some(EndpointTicket::new(addr).to_string())
}

/// The place in the endpoint's own ticket, without the addresses of this device.
fn place(ticket: &str) -> Option<Place> {
    let addr = EndpointAddr::from(EndpointTicket::from_str(ticket.trim()).ok()?);
    let relay = addr.relay_urls().next().map(ToString::to_string);
    Some(Place { node: addr.id.to_string(), relay })
}

fn key_of(node: &str) -> Option<[u8; 32]> {
    EndpointId::from_str(node).ok().map(|id| *id.as_bytes())
}

/// A document that is open with others.
pub struct Live {
    pub together: Together,
    endpoint: Option<IrohEndpoint>,
    /// The key of this device for this document: its place stays the same.
    key: [u8; 32],
    relay: Relay,
    again: u64,
    /// This device is not to use the network (a test takes it away; a setting may, too).
    off: bool,
    /// Where this device can be reached.
    place: Option<Place>,
    /// When the endpoint came up, and when it was asked last for its relay.
    up_at: Option<u64>,
    asked_at: u64,
}

impl std::fmt::Debug for Live {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Live({:?})", self.together)
    }
}

impl Live {
    /// Opens the document `setup` names, as somebody called `name`. `key`: the secret key of this device's
    /// endpoint for this document, kept in the keyring.
    ///
    /// # Errors
    ///
    /// The invitation is none, or the device's own copy cannot be read.
    pub fn open(setup: Setup, name: &str, files: Box<dyn Files>, key: [u8; 32], relay: Relay) -> Result<Live, String> {
        let together = Together::open(setup, name, files)?;
        Ok(Live { together, endpoint: None, key, relay, again: 0, off: false, place: None, up_at: None, asked_at: 0 })
    }

    /// The place others dial, for an invitation. `None` until the endpoint is up.
    #[must_use]
    pub fn place(&self) -> Option<&Place> {
        self.place.as_ref()
    }

    /// Uses the network, or does not.
    pub fn set_off(&mut self, off: bool) {
        self.off = off;
        if off {
            if let Some(mut endpoint) = self.endpoint.take() {
                endpoint.close();
            }
            self.up_at = None;
            let gone: Vec<u64> = self.together.connected_to().iter().map(|c| c.0).collect();
            gone.into_iter().for_each(|handle| self.together.disconnected(handle));
        }
    }

    #[must_use]
    pub fn is_off(&self) -> bool {
        self.off
    }

    fn endpoint(&mut self, now: u64) -> Option<IrohEndpoint> {
        if self.off || (self.endpoint.is_none() && now < self.again) {
            return None;
        }
        if self.endpoint.is_none() {
            self.again = now + AGAIN_MS;
            let config = IrohConfig::create(AzString::from(ALPN))
                .with_secret_key(U8Vec::from_vec(self.key.to_vec()))
                .with_max_frame_bytes(FRAME_MAX)
                .with_local_discovery(false);
            let config = match &self.relay {
                Relay::Default => config.with_relay_mode(IrohRelayMode::Default),
                Relay::At(url) => config.with_relay_mode(IrohRelayMode::Custom).with_relay_url(AzString::from(url.as_str())),
            };
            let endpoint = IrohEndpoint::bind(config);
            if !endpoint.is_bound() {
                return None;
            }
            self.endpoint = Some(endpoint);
        }
        self.endpoint.clone()
    }

    /// The endpoint is up before its relay is known, and a place without a relay leads nobody here from outside: it
    /// is asked until it has one. Without any for a while, the place is said as it is.
    fn find_place(&mut self, endpoint: &IrohEndpoint, now: u64) {
        let has_relay = self.place.as_ref().is_some_and(|p| p.relay.is_some());
        let Some(up_at) = self.up_at else { return };
        if now.saturating_sub(self.asked_at) < if has_relay { 30_000 } else { 300 } {
            return;
        }
        self.asked_at = now;
        let Some(found) = place(endpoint.ticket().as_str()) else { return };
        // (A guest calls the others: that goes without a relay of its own.)
        let enough = found.relay.is_some() || self.together.is_guest() || now.saturating_sub(up_at) > NO_RELAY_MS;
        if self.place.as_ref() != Some(&found) && enough {
            self.place = Some(found.clone());
            self.together.ready(found);
        }
    }

    /// Everything that came goes in, the document goes on, everything that is to be sent goes out.
    pub fn pump(&mut self, now: u64) -> Report {
        let endpoint = self.endpoint(now);
        if let Some(endpoint) = &endpoint {
            while let Some(event) = endpoint.recv().into_option() {
                match event.kind {
                    IrohEventKind::Ready => self.up_at = Some(now),
                    IrohEventKind::PeerConnected => match key_of(event.text.as_str()) {
                        Some(node) => self.together.connected(event.peer, node, now),
                        None => {
                            endpoint.disconnect(event.peer);
                        }
                    },
                    IrohEventKind::PeerDisconnected => self.together.disconnected(event.peer),
                    IrohEventKind::Message | IrohEventKind::Frame => self.together.message(event.peer, event.data.as_ref(), now),
                    _ => {}
                }
            }
        }
        if let Some(endpoint) = &endpoint {
            self.find_place(endpoint, now);
        }
        let report = self.together.tick(now);
        let (out, dials, hangups) = (self.together.take_out(), self.together.take_dials(), self.together.take_hangups());
        if let Some(endpoint) = &endpoint {
            for send in out {
                let bytes = U8Vec::from_vec(send.bytes.to_vec());
                if send.lasting {
                    endpoint.send_message(send.handle, bytes);
                } else {
                    endpoint.send_frame(send.handle, MOMENTS, bytes);
                }
            }
            for ticket in dials.iter().filter_map(ticket) {
                endpoint.connect(AzString::from(ticket));
            }
            for handle in hangups {
                endpoint.disconnect(handle);
            }
        }
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_becomes_a_ticket_without_an_address_and_comes_back() {
        let id = iroh_base::SecretKey::from_bytes(&[7; 32]).public().to_string();
        let there = Place { node: id, relay: Some(String::from("https://relay.example/")) };
        assert_eq!(place(&ticket(&there).unwrap()), Some(there.clone()));
        let addr = EndpointAddr::from(EndpointTicket::from_str(&ticket(&there).unwrap()).unwrap());
        assert_eq!(addr.ip_addrs().count(), 0);
        assert_eq!(ticket(&Place { node: "zz".into(), relay: None }), None);
    }
}
