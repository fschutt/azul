//! The door for `azlin/1`: UDP sockets, QUIC, and the frame around each question.
//!
//! What a stranger sends is read here and nowhere else, so this part has nothing worth taking. It holds
//! no key of the node, no disk and no name of the store; `gate_test.rs` reads its source for that.
//! For the one thing that needs the key, the proof of which node this is, it asks [`Prove`].
//!
//! On a server the door is a program of its own (`init/door.rs`), with [`far`] in the place of the store. A
//! server of the local test cluster has it in the program of the store.
//!
//! A connection goes like this:
//!
//! 1. TLS 1.3 with a hybrid key exchange. The key the node shows there is made anew at each start and
//!    names nobody.
//! 2. The node opens a stream of one direction and writes its proof: a signature over a value that only
//!    the two ends of this connection know. Until the client has checked it, the client sends nothing.
//! 3. The client asks, one question per stream, `hello` first. What it may ask before is for the verbs
//!    to say; how much it may ask before is said here ([`Limits`]).
//!
//! A connection stays on the address it began with. The kernel gives each packet to one of several sockets
//! by its addresses, so after a change of address it would arrive at a socket that does not know the
//! connection. A client whose address changes makes a new one.

#[cfg(target_os = "linux")]
pub mod far;
pub(super) mod length;
mod places;
mod stream;
mod window;
#[cfg(target_os = "linux")]
pub(super) mod words;

use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{EcdsaKeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};
use azlin_proto::contract4::native::Status;
use azlin_wire::open::ALPN;
use noq::crypto::rustls::QuicServerConfig;
use noq::{
    Connection, Endpoint, EndpointConfig, IdleTimeout, RecvStream, SendStream, ServerConfig,
    TokioRuntime, TransportConfig, VarInt,
};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::server::{AlwaysResolvesServerRawPublicKeys, NoServerSessionStorage};
use rustls::sign::CertifiedKey;
use tokio::sync::watch;
use tokio::task::JoinSet;
use tokio::time::{sleep_until, timeout, Instant};

use self::places::{Address, Entry, Full, Place, Places};
use self::stream::{code, read_question, Answer, NoQuestion, Rest};
use self::window::{Budget, Windows};
use super::between::{After, Behind, ComesFrom, ExporterValue, Link, NotProved, Out, Prove, Start};
use super::settings::{Limits, Settings};

/// The key exchanges that a computer of the future does not open: P-256 and X25519 with ML-KEM-768, P-384
/// with ML-KEM-1024, by their numbers in TLS.
const HYBRID: [u16; 3] = [0x11EB, 0x11EC, 0x11ED];

/// How long the node goes on without a word about connections it had no place for.
const SILENCE: Duration = Duration::from_secs(60);

/// Why the door does not open.
#[derive(Debug, thiserror::Error)]
pub enum NoDoor {
    #[error("no socket")]
    NoSocket,
    #[error("a socket: {0}")]
    Socket(#[from] io::Error),
    #[error("TLS: {0}")]
    Tls(#[from] rustls::Error),
    #[error("TLS without a hybrid key exchange, or with one that is not hybrid")]
    NotHybrid,
    #[error("no key for TLS")]
    NoKey,
    #[error("TLS without AES-128-GCM, which begins every QUIC connection")]
    NoFirstCipher,
    #[error("a limit is out of range: {0}")]
    Limit(&'static str),
}

/// How TLS is spoken at the door.
pub struct Tls {
    /// Hybrid key exchanges only.
    pub provider: Arc<CryptoProvider>,
    /// The label under which both ends derive the value that the node signs.
    pub exporter: &'static [u8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Open,
    /// No new question is taken. Those that run get their answers.
    Closing,
}

/// The open door.
#[derive(Debug)]
pub struct Door {
    endpoints: Vec<Endpoint>,
    address: SocketAddr,
    places: Arc<Places>,
    phase: watch::Sender<Phase>,
}

/// What every connection needs.
struct Inside<B, P> {
    behind: B,
    prover: P,
    exporter: &'static [u8],
    limits: Limits,
    places: Arc<Places>,
    budget: Arc<Budget>,
    phase: watch::Receiver<Phase>,
    refused: Refused,
}

/// Opens the door on the sockets of `settings`. Questions go to `behind`.
///
/// # Errors
/// [`NoDoor`]. A key exchange that is not hybrid is refused and not left out: whoever set it would
/// believe that it is used.
pub fn open<B: Behind, P: Prove>(
    settings: Settings,
    tls: Tls,
    prover: P,
    behind: B,
) -> Result<Door, NoDoor> {
    let Settings { sockets, limits } = settings;
    let mut server = ServerConfig::with_crypto(Arc::new(tls_config(tls.provider)?));
    server
        .transport_config(Arc::new(transport(&limits)?))
        .migration(false)
        // those that wait for this program to look at them, and what they sent meanwhile
        .max_incoming(limits.strangers)
        .incoming_buffer_size(16 << 10)
        .incoming_buffer_size_total(16 << 20);
    let address = sockets.first().ok_or(NoDoor::NoSocket)?.local_addr()?;
    let mut endpoints = Vec::with_capacity(sockets.len());
    for socket in sockets {
        // Each endpoint has a secret of its own for the packets with which it ends connections that it
        // does not know. With one secret for all, a packet that arrives at the wrong socket would make
        // the node tell how to end the connection of somebody else.
        endpoints.push(Endpoint::new(
            EndpointConfig::default(),
            Some(server.clone()),
            socket,
            Arc::new(TokioRuntime),
        )?);
    }
    let (phase, looks) = watch::channel(Phase::Open);
    let places = Places::new(&limits);
    let inside = Arc::new(Inside {
        behind,
        prover,
        exporter: tls.exporter,
        limits,
        places: Arc::clone(&places),
        budget: Budget::new(limits.window),
        phase: looks,
        refused: Refused::default(),
    });
    for endpoint in &endpoints {
        tokio::spawn(let_in(Arc::clone(&inside), endpoint.clone()));
    }
    // the tests with whole nodes read the address from this line
    log::info!(target: "azlin::native", "azlin/1: open on {address}");
    log::info!(
        target: "azlin::native",
        "azlin/1: {} sockets, at most {} connections",
        endpoints.len(),
        limits.connections
    );
    Ok(Door {
        endpoints,
        address,
        places,
        phase,
    })
}

impl Door {
    /// The address and the port of the door.
    #[must_use]
    pub const fn address(&self) -> SocketAddr {
        self.address
    }

    /// Open connections now, and those among them that have not said who they are.
    #[must_use]
    pub fn connections(&self) -> (usize, usize) {
        self.places.count()
    }

    /// Takes no new connection and no new question, waits at most `within` for the answers that are on
    /// their way, and closes what is left. The clients go to another node.
    pub async fn close(self, within: Duration) {
        for endpoint in &self.endpoints {
            endpoint.set_server_config(None);
        }
        // nobody listens any more when all connections are over
        let _ = self.phase.send(Phase::Closing);
        let ended = async {
            for endpoint in &self.endpoints {
                endpoint.wait_all_draining().await;
            }
        };
        if timeout(within, ended).await.is_err() {
            log::warn!(target: "azlin::native", "azlin/1: {} connections closed in the middle of an answer", self.places.count().0);
        }
        for endpoint in &self.endpoints {
            endpoint.close(code(Status::Overloaded), b"");
        }
    }
}

fn tls_config(provider: Arc<CryptoProvider>) -> Result<QuicServerConfig, NoDoor> {
    let groups = &provider.kx_groups;
    if groups.is_empty()
        || groups
            .iter()
            .any(|group| !HYBRID.contains(&u16::from(group.name())))
    {
        return Err(NoDoor::NotHybrid);
    }
    let secret =
        EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &SystemRandom::new())
            .map_err(|_| NoDoor::NoKey)?;
    let secret = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(secret.as_ref().to_vec()));
    let key = provider.key_provider.load_private_key(secret)?;
    let public = key.public_key().ok_or(NoDoor::NoKey)?.as_ref().to_vec();
    let key = CertifiedKey::new(vec![CertificateDer::from(public)], key);
    let mut config = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(AlwaysResolvesServerRawPublicKeys::new(Arc::new(
            key,
        ))));
    config.alpn_protocols = vec![ALPN.to_vec()];
    // Every connection has a key exchange and a proof of its own. With a ticket a client could begin
    // where an earlier connection ended, and send before the node has proved itself.
    config.send_tls13_tickets = 0;
    config.session_storage = Arc::new(NoServerSessionStorage {});
    QuicServerConfig::try_from(config).map_err(|_| NoDoor::NoFirstCipher)
}

fn transport(limits: &Limits) -> Result<TransportConfig, NoDoor> {
    let small = limits.window.small;
    let window = |bytes: u64| VarInt::from_u64(bytes).map_err(|_| NoDoor::Limit("window"));
    let mut transport = TransportConfig::default();
    transport
        .max_concurrent_bidi_streams(VarInt::from_u32(limits.streams_of_a_stranger))
        // a client opens no stream of one direction and sends no datagram
        .max_concurrent_uni_streams(VarInt::from_u32(0))
        .datagram_receive_buffer_size(None)
        // the window of the connection holds for all its streams together, and is the smaller one
        .stream_receive_window(window(small.saturating_add(limits.window.large_to).get())?)
        .receive_window(window(small.get())?)
        .send_window(small.get())
        .max_idle_timeout(Some(
            IdleTimeout::try_from(limits.idle).map_err(|_| NoDoor::Limit("idle"))?,
        ))
        // the bit with which somebody on the way could measure the round trip
        .allow_spin(false);
    Ok(transport)
}

/// The connections that found no place, told once a minute and not one by one.
#[derive(Debug, Default)]
struct Refused {
    count: AtomicU64,
    told: Mutex<Option<Instant>>,
}

impl Refused {
    fn one(&self, full: Full) {
        let count = self.count.fetch_add(1, Ordering::Relaxed) + 1;
        let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        if told.is_none_or(|last| last.elapsed() >= SILENCE) {
            *told = Some(Instant::now());
            log::warn!(target: "azlin::native", "azlin/1: a connection found no place ({full:?}), {count} since the start");
        }
    }
}

/// Lets in who comes to one socket.
async fn let_in<B: Behind, P: Prove>(inside: Arc<Inside<B, P>>, endpoint: Endpoint) {
    while let Some(incoming) = endpoint.accept().await {
        let address = if incoming.remote_address_validated() {
            Address::Shown
        } else {
            Address::Written
        };
        let from = incoming.remote_address().ip();
        match inside.places.enter(from, address) {
            Entry::Come(place) => {
                let from = ComesFrom::of(from);
                tokio::spawn(connection(Arc::clone(&inside), incoming, from, place));
            }
            Entry::ShowAddress => {
                // refused only for one who has shown it, and such a one does not come here
                let _ = incoming.retry();
            }
            Entry::Full(full) => {
                inside.refused.one(full);
                incoming.refuse();
            }
        }
    }
}

/// One connection, from its first packet to its last answer. Its place is free when all of that is over.
async fn connection<B: Behind, P: Prove>(
    inside: Arc<Inside<B, P>>,
    incoming: noq::Incoming,
    from: ComesFrom,
    place: Place,
) {
    let Ok(connecting) = incoming.accept() else {
        return;
    };
    let Ok(Ok(connection)) = timeout(inside.limits.handshake, connecting).await else {
        return;
    };
    let link = match prove(&inside, &connection, from).await {
        Ok(link) => link,
        Err(why) => {
            log::warn!(target: "azlin::native", "azlin/1: a connection ended without the proof of this node: {why}");
            connection.close(code(Status::Overloaded), b"");
            return;
        }
    };
    let last = questions(&inside, &connection, link, place).await;
    connection.close(code(last), b"");
}

/// The node proves which one it is, before it reads a question.
async fn prove<B: Behind, P: Prove>(
    inside: &Inside<B, P>,
    connection: &Connection,
    from: ComesFrom,
) -> Result<Link, NotProved> {
    let mut exporter: ExporterValue = [0; 64];
    connection
        .export_keying_material(&mut exporter, inside.exporter, b"")
        .map_err(|_| NotProved::Failed("TLS gives no value to sign".to_string()))?;
    let told = async {
        let proof = inside.prover.prove(exporter).await?;
        let left = || NotProved::Failed("the client left".to_string());
        let mut stream = connection.open_uni().await.map_err(|_| left())?;
        stream.write_all(&proof).await.map_err(|_| left())?;
        // it is open until here, so there is something to end
        let _ = stream.finish();
        Ok(Link { exporter, from })
    };
    timeout(inside.limits.proof, told)
        .await
        // policy: without a proof within the time the connection ends, and no question is read on it
        .unwrap_or(Err(NotProved::Busy))
}

/// Answers the questions of one connection until it ends, and says with which status it does.
async fn questions<B: Behind, P: Prove>(
    inside: &Arc<Inside<B, P>>,
    connection: &Connection,
    link: Link,
    mut place: Place,
) -> Status {
    let limits = &inside.limits;
    let guest = Arc::new(inside.behind.enter(link));
    let windows = Windows::new(connection.clone(), Arc::clone(&inside.budget));
    let mut phase = inside.phase.clone();
    let stranger_until = Instant::now() + limits.stranger;
    // The library gives a stream back when both sides have let go of it. This counts the work itself: a
    // question that the client took back runs on until the disks are left in order.
    let most = usize::try_from(limits.streams).unwrap_or(1).max(1);
    let mut running: JoinSet<After> = JoinSet::new();
    let last = loop {
        tokio::select! {
            asked = connection.accept_bi(), if running.len() < most => match asked {
                Ok((send, receive)) => {
                    running.spawn(question(
                        Arc::clone(inside),
                        Arc::clone(&guest),
                        Arc::clone(&windows),
                        send,
                        receive,
                    ));
                }
                Err(_) => break Status::Ok,
            },
            Some(done) = running.join_next(), if !running.is_empty() => match done {
                Ok(After::Same) => {}
                Ok(After::Known) => {
                    place.known();
                    connection.set_max_concurrent_bi_streams(VarInt::from_u32(limits.streams));
                }
                Ok(After::End(status)) => break status,
                Err(broken) => {
                    log::error!(target: "azlin::native", "azlin/1: the answer to a question broke off: {broken}");
                }
            },
            // it was not refused anything: a page that wanted the list of servers is simply done
            () = sleep_until(stranger_until), if place.is_stranger() => break Status::Ok,
            () = closing(&mut phase) => {
                while running.join_next().await.is_some() {}
                break Status::Overloaded;
            }
        }
    };
    if !running.is_empty() {
        connection.close(code(last), b"");
        while running.join_next().await.is_some() {}
    }
    last
}

/// Returns when the door closes.
async fn closing(phase: &mut watch::Receiver<Phase>) {
    while *phase.borrow_and_update() == Phase::Open {
        if phase.changed().await.is_err() {
            return;
        }
    }
}

/// One question, from its first byte to the last one of its answer.
async fn question<B: Behind, P: Prove>(
    inside: Arc<Inside<B, P>>,
    guest: Arc<B::Guest>,
    windows: Arc<Windows>,
    send: SendStream,
    mut receive: RecvStream,
) -> After {
    let limits = &inside.limits;
    let mut answer = Answer::new(send, limits, Arc::clone(&windows));
    let question = match read_question(&mut receive, limits.header).await {
        Ok(question) => question,
        Err(NoQuestion::Wrong(refusal)) => {
            match Start::refusal(refusal) {
                Ok(start) => {
                    if answer.begin(start).await.is_ok() {
                        // the client may have left meanwhile
                        let _ = answer.end();
                    }
                }
                Err(fault) => {
                    log::error!(target: "azlin::native", "azlin/1: a refusal cannot be written: {fault}");
                }
            }
            // it has ended when the client sent no more than this
            let _ = receive.stop(code(answer.status()));
            return After::Same;
        }
        Err(NoQuestion::Gone(why)) => {
            log::debug!(target: "azlin::native", "a stream ended without a question: {why:?}");
            return After::Same;
        }
    };
    answer.belongs_to(question.body());
    let mut body = Rest::new(receive, limits, windows, question.body());
    let after = inside
        .behind
        .answer(&guest, question, &mut body, &mut answer)
        .await;
    body.stop(answer.status());
    match (after, answer.still_large(limits)) {
        (After::End(_), _) => answer.arrived(limits.farewell).await,
        // its window is lent until the client has the last bytes; the next question does not wait for that
        (After::Same | After::Known, Some(within)) => {
            tokio::spawn(answer.arrived(within));
        }
        (After::Same | After::Known, None) => {}
    }
    after
}

#[cfg(test)]
#[path = "door_test.rs"]
mod tests;
