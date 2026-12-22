//! The transport between real devices: iroh. A connection is QUIC to the peer's Ed25519
//! endpoint key, direct or through a relay; its handshake proves the peer's id. Each connection
//! carries one bi-directional stream that the dialer opens and speaks on first; frames are
//! length-prefixed (4 bytes, big-endian).
//!
//! The pairing endpoint is LAN-only (no relay, no discovery) and lets anyone in, for the five
//! minutes of its code. The approval endpoint publishes its address through n0's discovery so
//! the phone finds it by id, and lets in only the paired phones ([`IrohEndpoint::set_allowed`]):
//! any other peer is closed right after the handshake, before a stream is read.

use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::Duration;

use crate::transport::{Channel, Dialer, EndpointId, Listener, PeerAddr};
use crate::{PairError, Secret32, MAX_FRAME};

/// How long a closing side waits for the peer to read what it sent.
const CLOSE_GRACE: Duration = Duration::from_secs(2);
/// How long a connection may take to open its stream after the handshake.
const STREAM_WAIT: Duration = Duration::from_secs(10);

/// Which relays an endpoint uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Relays {
    /// None: direct addresses only (pairing in one room).
    None,
    /// n0's public relays.
    N0,
    /// These relays (a self-hosted one).
    Custom(Vec<String>),
}

/// What an endpoint is bound with.
pub struct Setup {
    /// The endpoint's secret key: kept by the device, so its id stays the one its peers know.
    pub secret: Secret32,
    /// The protocols it serves ([`crate::ALPN_PAIR`], [`crate::ALPN_APPROVE`]); empty for an
    /// endpoint that only dials.
    pub alpns: Vec<Vec<u8>>,
    pub relays: Relays,
    /// Publish and look up addresses through n0's DNS, so a phone finds the computer by its id
    /// alone.
    pub discovery: bool,
    /// The root certificates (DER) that the TLS of the relays and the DNS servers is checked against;
    /// empty keeps iroh's own set.
    pub relay_roots: Vec<Vec<u8>>,
}

/// One iroh endpoint: it listens and dials.
pub struct IrohEndpoint {
    ep: iroh::Endpoint,
    /// The peers let in; `None` lets anyone in.
    allowed: Mutex<Option<Vec<EndpointId>>>,
}

/// Whether a phone could dial `a`: not loopback, not unspecified, not an IPv6 link-local
/// address (it needs a scope that differs between devices).
fn usable(a: &SocketAddr) -> bool {
    match a {
        SocketAddr::V4(v) => !v.ip().is_loopback() && !v.ip().is_unspecified(),
        SocketAddr::V6(v) => {
            !v.ip().is_loopback()
                && !v.ip().is_unspecified()
                && !v.ip().is_unicast_link_local()
                && v.scope_id() == 0
        }
    }
}

impl IrohEndpoint {
    /// Binds an endpoint.
    ///
    /// # Errors
    ///
    /// A relay that is no URL, or a socket that does not open.
    pub async fn bind(setup: Setup) -> Result<IrohEndpoint, PairError> {
        use iroh::endpoint::presets;
        let mut b = if setup.discovery {
            iroh::Endpoint::builder(presets::N0)
        } else {
            iroh::Endpoint::builder(presets::Minimal)
        };
        b = match setup.relays {
            Relays::None => b.relay_mode(iroh::RelayMode::Disabled),
            Relays::N0 => b.relay_mode(iroh::RelayMode::Default),
            Relays::Custom(urls) => {
                let urls = urls
                    .iter()
                    .map(|u| {
                        u.parse::<iroh::RelayUrl>()
                            .map_err(|e| PairError::Invalid(format!("relay {u}: {e}")))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                b.relay_mode(iroh::RelayMode::Custom(iroh::RelayMap::from_iter(urls)))
            }
        };
        if !setup.relay_roots.is_empty() {
            let roots = setup
                .relay_roots
                .into_iter()
                .map(rustls_pki_types::CertificateDer::from);
            b = b.ca_tls_config(iroh::tls::CaTlsConfig::custom_roots(roots));
        }
        let ep = b
            .secret_key(iroh::SecretKey::from_bytes(setup.secret.as_bytes()))
            .alpns(setup.alpns)
            .bind()
            .await
            .map_err(|e| PairError::Unreachable(format!("the endpoint did not bind: {e}")))?;
        Ok(IrohEndpoint {
            ep,
            allowed: Mutex::new(None),
        })
    }

    /// The id its peers know it by.
    #[must_use]
    pub fn endpoint_id(&self) -> EndpointId {
        *self.ep.id().as_bytes()
    }

    /// The direct addresses a phone in the same network can dial. A freshly bound endpoint
    /// learns its interfaces' addresses within moments; this looks again every 100 ms for up
    /// to `wait` until there is one.
    pub async fn direct_addrs(&self, wait: Duration) -> Vec<SocketAddr> {
        let until = tokio::time::Instant::now() + wait;
        loop {
            let addrs: Vec<SocketAddr> =
                self.ep.addr().ip_addrs().copied().filter(usable).collect();
            if !addrs.is_empty() || tokio::time::Instant::now() >= until {
                return addrs;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Lets only `peers` in (`None`: anyone). Takes effect for the next connection; one
    /// already open stays.
    pub fn set_allowed(&self, peers: Option<Vec<EndpointId>>) {
        *self.allowed.lock().unwrap_or_else(|p| p.into_inner()) = peers;
    }

    fn lets_in(&self, peer: &EndpointId) -> bool {
        self.allowed
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .is_none_or(|ids| ids.contains(peer))
    }

    /// Closes the endpoint: every connection ends, [`Listener::accept`] answers `None`.
    pub async fn close(&self) {
        self.ep.close().await;
    }
}

#[async_trait::async_trait]
impl Listener for IrohEndpoint {
    fn id(&self) -> EndpointId {
        self.endpoint_id()
    }

    async fn accept(&self) -> Option<Box<dyn Channel>> {
        loop {
            let incoming = self.ep.accept().await?;
            let Ok(conn) = incoming.await else {
                continue;
            };
            let peer = *conn.remote_id().as_bytes();
            if !self.lets_in(&peer) {
                conn.close(iroh::endpoint::VarInt::from_u32(1), b"not paired");
                continue;
            }
            let alpn = conn.alpn().to_vec();
            match tokio::time::timeout(STREAM_WAIT, conn.accept_bi()).await {
                Ok(Ok((send, recv))) => {
                    return Some(Box::new(IrohChannel {
                        conn,
                        send,
                        recv,
                        peer,
                        alpn,
                    }))
                }
                _ => conn.close(iroh::endpoint::VarInt::from_u32(2), b"no stream"),
            }
        }
    }
}

#[async_trait::async_trait]
impl Dialer for IrohEndpoint {
    fn id(&self) -> EndpointId {
        self.endpoint_id()
    }

    async fn dial(&self, to: &PeerAddr, alpn: &[u8]) -> Result<Box<dyn Channel>, PairError> {
        let id = iroh::EndpointId::from_bytes(&to.id)
            .map_err(|e| PairError::Invalid(format!("endpoint id: {e}")))?;
        let mut addr = iroh::EndpointAddr::new(id);
        for a in &to.addrs {
            addr = addr.with_ip_addr(*a);
        }
        if let Some(url) = to
            .relay
            .as_deref()
            .and_then(|r| r.parse::<iroh::RelayUrl>().ok())
        {
            addr = addr.with_relay_url(url);
        }
        let conn = self
            .ep
            .connect(addr, alpn)
            .await
            .map_err(|e| PairError::Unreachable(e.to_string()))?;
        let peer = *conn.remote_id().as_bytes();
        let (send, recv) = conn
            .open_bi()
            .await
            .map_err(|e| PairError::Unreachable(e.to_string()))?;
        Ok(Box::new(IrohChannel {
            conn,
            send,
            recv,
            peer,
            alpn: alpn.to_vec(),
        }))
    }
}

/// One connection's stream.
struct IrohChannel {
    conn: iroh::endpoint::Connection,
    send: iroh::endpoint::SendStream,
    recv: iroh::endpoint::RecvStream,
    peer: EndpointId,
    alpn: Vec<u8>,
}

#[async_trait::async_trait]
impl Channel for IrohChannel {
    fn peer(&self) -> EndpointId {
        self.peer
    }

    fn alpn(&self) -> &[u8] {
        &self.alpn
    }

    async fn send(&mut self, frame: &[u8]) -> Result<(), PairError> {
        if frame.len() > MAX_FRAME {
            return Err(PairError::Protocol("a frame over the size limit".into()));
        }
        let len = (frame.len() as u32).to_be_bytes();
        self.send
            .write_all(&len)
            .await
            .map_err(|_| PairError::Closed)?;
        self.send
            .write_all(frame)
            .await
            .map_err(|_| PairError::Closed)
    }

    async fn recv(&mut self) -> Result<Vec<u8>, PairError> {
        let mut len = [0u8; 4];
        self.recv
            .read_exact(&mut len)
            .await
            .map_err(|_| PairError::Closed)?;
        let n = u32::from_be_bytes(len) as usize;
        if n > MAX_FRAME {
            return Err(PairError::Protocol("a frame over the size limit".into()));
        }
        let mut buf = vec![0u8; n];
        self.recv
            .read_exact(&mut buf)
            .await
            .map_err(|_| PairError::Closed)?;
        Ok(buf)
    }

    /// Finishes this side's stream and waits (briefly) until the peer finished its own, so the
    /// last frame is read before the connection goes; then closes it.
    async fn close(&mut self) {
        let _ = self.send.finish();
        let _ = tokio::time::timeout(CLOSE_GRACE, self.recv.read_to_end(MAX_FRAME)).await;
        self.conn
            .close(iroh::endpoint::VarInt::from_u32(0), b"done");
    }
}
