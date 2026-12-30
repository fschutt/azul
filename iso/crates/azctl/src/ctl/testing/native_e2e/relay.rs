//! A relay for UDP between a client and one node, so that a test can cut the line at a chosen moment.
//!
//! ```text
//! client process  <-->  relay (in the test)  <-->  node process
//! ```
//!
//! The connection through it is encrypted from end to end, so the relay cannot read or change anything. It
//! counts the bytes of each direction and drops datagrams while a direction is shut, as a broken line does.
//! With it a test can say "the node has 2 MB of these 4 MB and gets no more" or "the answers of the node do
//! not arrive", and neither the node nor the client needs a switch for that.
//!
//! A client also reads where the nodes are in the signed map of the storage. So the map of the test has a
//! [`Front`] for each node, and with a relay behind it a client has no way around the relay.

use std::collections::BTreeMap;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use azlin_proto::units::ByteSize;
use serde::Serialize;
use tokio::net::UdpSocket;
use tokio::sync::watch;
use tokio::task::{JoinHandle, JoinSet};

/// The most clients that one relay serves: a client is one socket, and each run of the test has a few.
const CLIENTS_MAX: usize = 64;
/// The longest datagram of UDP.
const DATAGRAM_MAX: usize = 65_535;

/// Which direction a datagram takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    ToNode,
    ToClient,
}

/// What the relay lets pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Passes {
    /// Everything, both ways.
    All,
    /// Questions until this many bytes in all have gone to the node, then none. Answers always.
    QuestionsUpTo(u64),
    /// Questions, and no answer.
    NoAnswers,
    /// Nothing: the line is dead.
    Nothing,
}

/// The bytes that went through, by direction. What was dropped is not in them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Passed {
    pub to_node: u64,
    pub to_client: u64,
    /// Datagrams to the node that were dropped since the relay runs.
    pub questions_dropped: u64,
    /// Datagrams to the client that were dropped since the relay runs.
    pub answers_dropped: u64,
}

/// What passes now, and what has passed.
#[derive(Debug, Clone, Copy)]
struct Gate {
    passes: Passes,
    passed: Passed,
}

impl Gate {
    /// Whether this datagram goes on. It is counted either way.
    fn takes(&mut self, way: Way, length: ByteSize) -> bool {
        let bytes = length.get();
        let passed = &mut self.passed;
        let open = match (way, self.passes) {
            (_, Passes::All) | (Way::ToClient, Passes::QuestionsUpTo(_)) => true,
            (Way::ToNode, Passes::NoAnswers) => true,
            (Way::ToClient, Passes::NoAnswers) | (_, Passes::Nothing) => false,
            (Way::ToNode, Passes::QuestionsUpTo(limit)) => {
                passed.to_node.saturating_add(bytes) <= limit
            }
        };
        match (way, open) {
            (Way::ToNode, true) => passed.to_node += bytes,
            (Way::ToNode, false) => passed.questions_dropped += 1,
            (Way::ToClient, true) => passed.to_client += bytes,
            (Way::ToClient, false) => passed.answers_dropped += 1,
        }
        open
    }
}

/// What the tasks of the relay share.
struct Shared {
    gate: Mutex<Gate>,
    changed: watch::Sender<Passed>,
}

impl Shared {
    fn takes(&self, way: Way, datagram: &[u8]) -> bool {
        let length = ByteSize::of_len(datagram.len());
        let mut gate = self.gate.lock().unwrap_or_else(PoisonError::into_inner);
        let open = gate.takes(way, length);
        self.changed.send_replace(gate.passed);
        open
    }
}

/// A port of this computer that stays the same while relays to a node come and go behind it. While none
/// stands there, whatever arrives is lost, as on a line that leads nowhere.
pub struct Front {
    socket: std::net::UdpSocket,
    address: SocketAddr,
}

impl Front {
    /// A front at a port that the system picks.
    ///
    /// # Errors
    /// The system gives no socket.
    pub fn open() -> io::Result<Front> {
        let socket = std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
        socket.set_nonblocking(true)?;
        let address = socket.local_addr()?;
        Ok(Front { socket, address })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }
}

/// A running relay to one node. It ends when it is dropped.
pub struct Relay {
    address: SocketAddr,
    shared: Arc<Shared>,
    task: JoinHandle<()>,
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Relay {
    /// A relay to the node at `node`, on a port of this computer that the system picks.
    ///
    /// # Errors
    /// The system gives no socket.
    pub fn start(node: SocketAddr) -> io::Result<Relay> {
        Relay::behind(&Front::open()?, node)
    }

    /// A relay to the node at `node` that clients reach at `front`. What arrived there before is not
    /// passed on: it is from clients that have ended. At most one relay at a time stands behind a front.
    ///
    /// # Errors
    /// The system gives no second handle of the socket.
    pub fn behind(front: &Front, node: SocketAddr) -> io::Result<Relay> {
        let socket = front.socket.try_clone()?;
        let mut old = vec![0u8; DATAGRAM_MAX];
        while socket.recv_from(&mut old).is_ok() {}
        let address = front.address;
        let front = Arc::new(UdpSocket::from_std(socket)?);
        let shared = Arc::new(Shared {
            gate: Mutex::new(Gate {
                passes: Passes::All,
                passed: Passed::default(),
            }),
            changed: watch::Sender::new(Passed::default()),
        });
        let task = tokio::spawn(questions(front, node, Arc::clone(&shared)));
        Ok(Relay {
            address,
            shared,
            task,
        })
    }

    /// Where a client reaches the node through this relay.
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Sets what passes from the next datagram on.
    pub fn let_pass(&self, passes: Passes) {
        let mut gate = self
            .shared
            .gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        gate.passes = passes;
    }

    /// What has passed so far.
    pub fn passed(&self) -> Passed {
        *self.shared.changed.borrow()
    }

    /// Waits until `reached` says yes to what has passed; the answer is the count at that moment.
    ///
    /// # Errors
    /// It did not happen within `limit`; the text has the last count.
    pub async fn wait_until(
        &self,
        what: &str,
        limit: Duration,
        reached: impl FnMut(&Passed) -> bool,
    ) -> Result<Passed, String> {
        let mut changes = self.shared.changed.subscribe();
        let answer = match tokio::time::timeout(limit, changes.wait_for(reached)).await {
            Ok(Ok(passed)) => Ok(*passed),
            Ok(Err(_)) => Err("the relay ended".to_string()),
            Err(late) => Err(format!("not within {} ms: {late}", limit.as_millis())),
        };
        answer.map_err(|why| format!("{what}: {why} ({:?})", self.passed()))
    }
}

/// Takes the datagrams of the clients and passes them to the node. Each client gets a socket of its own
/// towards the node, so that the node sees as many clients as there are and answers each.
async fn questions(front: Arc<UdpSocket>, node: SocketAddr, shared: Arc<Shared>) {
    let mut clients: BTreeMap<SocketAddr, Arc<UdpSocket>> = BTreeMap::new();
    // ends with this task, and then every task in it ends too
    let mut tasks = JoinSet::new();
    let mut datagram = vec![0u8; DATAGRAM_MAX];
    loop {
        let Ok((bytes, client)) = front.recv_from(&mut datagram).await else {
            // on Windows an answer that found the client gone comes back as an error of this socket
            tokio::time::sleep(Duration::from_millis(1)).await;
            continue;
        };
        let back = match clients.get(&client) {
            Some(back) => Arc::clone(back),
            None if clients.len() >= CLIENTS_MAX => continue,
            None => {
                let Ok(back) = towards(node).await else {
                    continue;
                };
                let back = Arc::new(back);
                clients.insert(client, Arc::clone(&back));
                tasks.spawn(answers(
                    Arc::clone(&back),
                    Arc::clone(&front),
                    client,
                    Arc::clone(&shared),
                ));
                back
            }
        };
        let question = &datagram[..bytes];
        if shared.takes(Way::ToNode, question) {
            // drop: a node that was killed has no socket, so the datagram is lost, as on a real line
            let _ = back.send(question).await;
        }
    }
}

async fn towards(node: SocketAddr) -> io::Result<UdpSocket> {
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    socket.connect(node).await?;
    Ok(socket)
}

/// Passes what the node answers to one client.
async fn answers(
    back: Arc<UdpSocket>,
    front: Arc<UdpSocket>,
    client: SocketAddr,
    shared: Arc<Shared>,
) {
    let mut datagram = vec![0u8; DATAGRAM_MAX];
    loop {
        match back.recv(&mut datagram).await {
            Ok(bytes) => {
                let answer = &datagram[..bytes];
                if shared.takes(Way::ToClient, answer) {
                    // drop: a client that has gone has no socket, so its answer is lost, as on a real line
                    let _ = front.send_to(answer, client).await;
                }
            }
            // collapse-ok: no answer came, whatever the error is, and a line may lose any datagram. Most often it
            // is "connection refused": the node is down now, and it comes back at the same port. A socket that
            // never works again is for this client a node that does not answer, and it has to cope with that
            Err(_) => tokio::time::sleep(Duration::from_millis(1)).await,
        }
    }
}

#[cfg(test)]
#[path = "relay_tests.rs"]
mod tests;
