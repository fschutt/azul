//! The transport under both protocols: frames on one connection between two endpoints, each
//! named by the 32-byte id the connection's handshake proved.
//!
//! A [`Dialer`] opens a [`Channel`] to a peer for one protocol (ALPN); a [`Listener`] hands out
//! the channels peers opened. Under iroh the id is the peer's Ed25519 endpoint key and QUIC's
//! handshake proves it; [`memory::Net`] stands in for the tests. Neither protocol trusts the
//! transport for more than that id: secrets and signatures do the rest.

use std::net::SocketAddr;

use crate::PairError;

/// An endpoint's id: under iroh its Ed25519 public key.
pub type EndpointId = [u8; 32];

/// An endpoint id in lowercase hex (what records and QR codes hold).
pub fn id_hex(id: &EndpointId) -> String {
    azlin_proto::hex(id)
}

/// An endpoint id from 64 hex digits.
pub fn id_from_hex(s: &str) -> Option<EndpointId> {
    if s.len() != 64 {
        return None;
    }
    azlin_proto::hex_decode(s)?.as_slice().try_into().ok()
}

/// Where a peer may be found: its id, the direct addresses last seen, a relay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerAddr {
    pub id: EndpointId,
    pub addrs: Vec<SocketAddr>,
    pub relay: Option<String>,
}

impl PeerAddr {
    pub fn of(id: EndpointId) -> PeerAddr {
        PeerAddr {
            id,
            addrs: Vec::new(),
            relay: None,
        }
    }
}

/// One connection: frames in order, in both directions.
#[async_trait::async_trait]
pub trait Channel: Send {
    /// The peer's id, as the transport proved it.
    fn peer(&self) -> EndpointId;
    /// The protocol both sides agreed on.
    fn alpn(&self) -> &[u8];
    /// Sends one frame (at most [`crate::MAX_FRAME`] bytes).
    async fn send(&mut self, frame: &[u8]) -> Result<(), PairError>;
    /// The next frame; [`PairError::Closed`] once the peer is gone.
    async fn recv(&mut self) -> Result<Vec<u8>, PairError>;
    /// Ends the connection after what was sent has been delivered (or a short wait).
    async fn close(&mut self);
}

/// The incoming side of an endpoint.
#[async_trait::async_trait]
pub trait Listener: Send + Sync {
    fn id(&self) -> EndpointId;
    /// The next channel a peer opened; `None` once the endpoint is closed.
    async fn accept(&self) -> Option<Box<dyn Channel>>;
}

/// The outgoing side of an endpoint.
#[async_trait::async_trait]
pub trait Dialer: Send + Sync {
    fn id(&self) -> EndpointId;
    /// A channel to `to` for `alpn`; refused when the peer does not serve that protocol.
    async fn dial(&self, to: &PeerAddr, alpn: &[u8]) -> Result<Box<dyn Channel>, PairError>;
}

/// The next frame of `ch`, or [`PairError::Timeout`] at `deadline`.
pub(crate) async fn recv_by(
    ch: &mut dyn Channel,
    deadline: tokio::time::Instant,
) -> Result<Vec<u8>, PairError> {
    tokio::time::timeout_at(deadline, ch.recv())
        .await
        .map_err(|_| PairError::Timeout)?
}

/// Refuses a channel of another protocol than `alpn`.
pub(crate) fn expect_alpn(ch: &dyn Channel, alpn: &[u8]) -> Result<(), PairError> {
    if ch.alpn() == alpn {
        Ok(())
    } else {
        Err(PairError::WrongAlpn(
            String::from_utf8_lossy(alpn).into_owned(),
        ))
    }
}

/// An in-memory network for the tests: endpoints by id, each serving a set of protocols, and a
/// record of every frame that crossed it (what a relay would see).
// a test network whose queues hold what one test sends (ARCH27 RF9's bound is for the product)
#[allow(clippy::disallowed_methods)]
pub mod memory {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use tokio::sync::mpsc;

    use super::{Channel, Dialer, EndpointId, Listener, PeerAddr};
    use crate::PairError;

    /// The network. Cloning it shares it.
    #[derive(Clone, Default)]
    pub struct Net {
        inner: Arc<Mutex<NetInner>>,
    }

    #[derive(Default)]
    struct NetInner {
        endpoints: HashMap<EndpointId, Served>,
        /// Every frame sent, in order.
        frames: Vec<Vec<u8>>,
        /// The last endpoint's token.
        tokens: u64,
    }

    /// What one listening endpoint serves and where its new channels go.
    struct Served {
        /// Which [`MemEndpoint`] this is: a dropped endpoint removes its own entry, never the
        /// one a later endpoint with the same id made.
        token: u64,
        alpns: Vec<Vec<u8>>,
        incoming: mpsc::UnboundedSender<MemChannel>,
        /// The peers it lets in; `None` lets anyone in (a pairing endpoint).
        allowed: Option<Vec<EndpointId>>,
    }

    impl Net {
        pub fn new() -> Net {
            Net::default()
        }

        fn lock(&self) -> std::sync::MutexGuard<'_, NetInner> {
            self.inner.lock().unwrap_or_else(|p| p.into_inner())
        }

        /// An endpoint with id `id` serving `alpns`.
        pub fn endpoint(&self, id: EndpointId, alpns: &[&[u8]]) -> MemEndpoint {
            let (tx, rx) = mpsc::unbounded_channel();
            let mut net = self.lock();
            net.tokens += 1;
            let token = net.tokens;
            net.endpoints.insert(
                id,
                Served {
                    token,
                    alpns: alpns.iter().map(|a| a.to_vec()).collect(),
                    incoming: tx,
                    allowed: None,
                },
            );
            drop(net);
            MemEndpoint {
                id,
                token,
                net: self.clone(),
                incoming: tokio::sync::Mutex::new(rx),
            }
        }

        /// Every frame that crossed the network, in order.
        pub fn frames(&self) -> Vec<Vec<u8>> {
            self.lock().frames.clone()
        }

        fn record(&self, frame: &[u8]) {
            self.lock().frames.push(frame.to_vec());
        }
    }

    /// One endpoint of a [`Net`]: it listens and dials.
    pub struct MemEndpoint {
        id: EndpointId,
        token: u64,
        net: Net,
        incoming: tokio::sync::Mutex<mpsc::UnboundedReceiver<MemChannel>>,
    }

    impl MemEndpoint {
        /// Lets only `peers` in (`None`: anyone), as an iroh endpoint's allowlist does: a peer
        /// that is not on it is cut off before its first frame reaches the protocol.
        pub fn set_allowed(&self, peers: Option<Vec<EndpointId>>) {
            if let Some(s) = self.net.lock().endpoints.get_mut(&self.id) {
                if s.token == self.token {
                    s.allowed = peers;
                }
            }
        }
    }

    impl Drop for MemEndpoint {
        fn drop(&mut self) {
            let mut net = self.net.lock();
            if net
                .endpoints
                .get(&self.id)
                .is_some_and(|s| s.token == self.token)
            {
                net.endpoints.remove(&self.id);
            }
        }
    }

    #[async_trait::async_trait]
    impl Listener for MemEndpoint {
        fn id(&self) -> EndpointId {
            self.id
        }

        async fn accept(&self) -> Option<Box<dyn Channel>> {
            let ch = self.incoming.lock().await.recv().await?;
            Some(Box::new(ch))
        }
    }

    #[async_trait::async_trait]
    impl Dialer for MemEndpoint {
        fn id(&self) -> EndpointId {
            self.id
        }

        async fn dial(&self, to: &PeerAddr, alpn: &[u8]) -> Result<Box<dyn Channel>, PairError> {
            let mut net = self.net.lock();
            let Some(served) = net.endpoints.get_mut(&to.id) else {
                return Err(PairError::Unreachable(super::id_hex(&to.id)));
            };
            if !served.alpns.iter().any(|a| a == alpn) {
                return Err(PairError::WrongAlpn(
                    String::from_utf8_lossy(alpn).into_owned(),
                ));
            }
            let (mine, theirs) = MemChannel::pair(self.id, to.id, alpn, &self.net);
            let allowed = served
                .allowed
                .as_ref()
                .is_none_or(|ids| ids.contains(&self.id));
            if allowed {
                // a listener that is gone drops the channel, which closes ours
                let _ = served.incoming.send(theirs);
            }
            drop(net);
            Ok(Box::new(mine))
        }
    }

    /// One end of an in-memory connection.
    pub struct MemChannel {
        peer: EndpointId,
        alpn: Vec<u8>,
        tx: Option<mpsc::UnboundedSender<Vec<u8>>>,
        rx: mpsc::UnboundedReceiver<Vec<u8>>,
        net: Net,
    }

    impl MemChannel {
        /// Two connected ends: the first is `a`'s (its peer is `b`), the second `b`'s.
        pub fn pair(
            a: EndpointId,
            b: EndpointId,
            alpn: &[u8],
            net: &Net,
        ) -> (MemChannel, MemChannel) {
            let (a_tx, b_rx) = mpsc::unbounded_channel();
            let (b_tx, a_rx) = mpsc::unbounded_channel();
            (
                MemChannel {
                    peer: b,
                    alpn: alpn.to_vec(),
                    tx: Some(a_tx),
                    rx: a_rx,
                    net: net.clone(),
                },
                MemChannel {
                    peer: a,
                    alpn: alpn.to_vec(),
                    tx: Some(b_tx),
                    rx: b_rx,
                    net: net.clone(),
                },
            )
        }
    }

    #[async_trait::async_trait]
    impl Channel for MemChannel {
        fn peer(&self) -> EndpointId {
            self.peer
        }

        fn alpn(&self) -> &[u8] {
            &self.alpn
        }

        async fn send(&mut self, frame: &[u8]) -> Result<(), PairError> {
            if frame.len() > crate::MAX_FRAME {
                return Err(PairError::Protocol("a frame over the size limit".into()));
            }
            self.net.record(frame);
            match &self.tx {
                Some(tx) => tx.send(frame.to_vec()).map_err(|_| PairError::Closed),
                None => Err(PairError::Closed),
            }
        }

        async fn recv(&mut self) -> Result<Vec<u8>, PairError> {
            self.rx.recv().await.ok_or(PairError::Closed)
        }

        async fn close(&mut self) {
            self.tx = None;
        }
    }
}
