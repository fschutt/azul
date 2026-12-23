//! Three servers in one process, each with its own keys, list, port and client: what a write to the others comes to when all is well, when
//! one is silent, when one is taken out while it writes, and when somebody is not who the list says. One question is asked everywhere:
//! did the server that must not have it see the write?

use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use azlin_mesh::Id;
use azlin_proto::keys::Seed;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::Notify;

use super::net::id_of;
use super::*;

/// What a server does with a piece that reaches it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Does {
    Stores,
    /// Takes it and says nothing before it is told to.
    Waits,
}

/// The pieces that came to a server, and who sent each.
struct Disk {
    net: Net,
    does: Does,
    got: Mutex<Vec<(Option<u64>, Bytes)>>,
    /// Lets the answers go that wait.
    go: Notify,
    came: Notify,
}

impl RpcHandler for Disk {
    fn handle(
        &self,
        peer: Peer,
        _: String,
        path: String,
        _: http::HeaderMap,
        body: Bytes,
    ) -> Pin<Box<dyn Future<Output = (StatusCode, Bytes)> + Send + '_>> {
        Box::pin(async move {
            let node = match peer {
                Peer::Server(id) => self.net.nodes().node_of(&id),
                Peer::Plain => None,
            };
            let place = Locator {
                disk: path,
                volume: 1,
                offset: 0,
                len: u32::try_from(body.len()).unwrap(),
                blake3: *blake3::hash(&body).as_bytes(),
            };
            self.got.lock().unwrap().push((node, body));
            self.came.notify_one();
            match self.does {
                Does::Stores => {}
                Does::Waits => self.go.notified().await,
            }
            (StatusCode::OK, Bytes::from(rpc::encode(&place)))
        })
    }
}

pub(super) struct Server {
    node: u64,
    pub(super) id: Id,
    addr: String,
    pub(super) net: Net,
    client: Client,
    disk: Arc<Disk>,
}

impl Server {
    /// Server `node` with the keys of `seed`, on a port of its own; it knows nobody yet.
    async fn start(node: u64, seed: &Seed, does: Does) -> Server {
        let listener = bind("127.0.0.1:0".parse().unwrap()).await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let net = Net::new(seed).unwrap();
        net.begin(ControlPlane::Answered);
        let disk = Arc::new(Disk {
            net: net.clone(),
            does,
            got: Mutex::default(),
            go: Notify::new(),
            came: Notify::new(),
        });
        let handler: Arc<dyn RpcHandler> = disk.clone();
        tokio::spawn(serve(listener, Some(net.clone()), handler));
        let control = Control::new(
            i64::try_from(node).unwrap(),
            None,
            None,
            seed.box_key(),
            Duration::from_secs(10),
            86_400,
        );
        Server {
            node,
            id: id_of(seed),
            addr,
            client: Client::new(Arc::new(control), Some(net.clone())),
            net,
            disk,
        }
    }

    fn knows(&self, servers: &[&Server]) {
        let listed = servers.iter().map(|s| (s.node, s.id)).collect();
        let at = |s: &&Server| (s.addr.parse::<SocketAddr>().unwrap().ip(), s.id);
        let at = servers.iter().map(at).collect();
        self.net.nodes().set(listed, at);
        let mut addrs = self.client.addr_override.write().unwrap();
        *addrs = servers.iter().map(|s| (s.node, s.addr.clone())).collect();
    }

    pub(super) async fn write(&self, to: u64, data: &'static [u8]) -> Wrote<Locator> {
        self.client
            .put_piece(to, [1; 16], Bytes::from_static(data), false)
            .await
    }

    pub(super) fn got(&self) -> Vec<(Option<u64>, Bytes)> {
        self.disk.got.lock().unwrap().clone()
    }
}

/// Servers 1, 2 and 3 that know each other; `third` is what the third one does with a piece.
pub(super) async fn three(third: Does) -> [Server; 3] {
    let seeds = [Seed::generate(), Seed::generate(), Seed::generate()];
    let one = Server::start(1, &seeds[0], Does::Stores).await;
    let two = Server::start(2, &seeds[1], Does::Stores).await;
    let three = Server::start(3, &seeds[2], third).await;
    for server in [&one, &two, &three] {
        server.knows(&[&one, &two, &three]);
    }
    [one, two, three]
}

pub(super) fn stored(wrote: &Wrote<Locator>) -> bool {
    matches!(wrote, Wrote::Stored(_))
}

#[tokio::test]
async fn a_write_reaches_the_others_and_each_knows_who_sent_it() {
    let [one, two, three] = three(Does::Stores).await;
    let (a, b) = tokio::join!(one.write(2, b"piece a"), one.write(3, b"piece b"));
    assert!(stored(&a) && stored(&b), "{a:?} {b:?}");
    assert_eq!(two.got(), vec![(Some(1), Bytes::from_static(b"piece a"))]);
    assert_eq!(three.got(), vec![(Some(1), Bytes::from_static(b"piece b"))]);
    // the other way is a link of its own, and two at once are both answered
    let (c, d) = tokio::join!(two.write(1, b"back"), three.write(1, b"too"));
    assert!(stored(&c) && stored(&d), "{c:?} {d:?}");
    let from: BTreeSet<Option<u64>> = one.got().iter().map(|(node, _)| *node).collect();
    assert_eq!(from, BTreeSet::from([Some(2), Some(3)]));
    assert_eq!(one.client.standing(2), PeerLink::Answers);
    assert_eq!(CONN.life, Some(CONNECTION_LIFE), "and no link is for ever");
    assert!(RPC_BODY.total.unwrap().get() < CONNECTION_LIFE.ends.as_secs());
}

/// Server 3 takes the piece and never answers: nobody can say whether it is stored, the write to server 2 is not held up by it, and
/// after some more silence the standing says so.
#[tokio::test]
async fn a_write_to_a_silent_server_is_not_known_and_does_not_hold_up_the_other() {
    let [one, two, three] = three(Does::Waits).await;
    let started = std::time::Instant::now();
    let to_two = async {
        let wrote = one.write(2, b"piece").await;
        (wrote, started.elapsed())
    };
    let ((a, took), b) = tokio::join!(to_two, one.write(3, b"piece"));
    assert!(stored(&a), "{a:?}");
    assert!(took < Duration::from_secs(3), "after {took:?}");
    assert!(
        matches!(b, Wrote::NotKnown(NotKnown::NoAnswer(_))),
        "it was sent and may be there: {b:?}"
    );
    assert_eq!(three.got().len(), 1, "as it is");
    assert_eq!(two.got().len(), 1);
    for _ in 0..2 {
        let wait = Duration::from_millis(200);
        let asked = one
            .client
            .post::<_, ()>(3, "/rpc/meta/get", &1u8, wait)
            .await;
        assert!(matches!(asked, Err(ClusterError::Timeout(_))), "{asked:?}");
    }
    assert_eq!(one.client.standing(3), PeerLink::NeverAnswered);
    assert_eq!(one.client.standing(2), PeerLink::Answers);
}

/// A server that is not there at all: nothing was sent, and the write is surely not stored.
#[tokio::test]
async fn a_write_to_a_port_that_nobody_answers_was_never_sent() {
    let [one, _two, _three] = three(Does::Stores).await;
    let closed = bind("127.0.0.1:0".parse().unwrap()).await.unwrap();
    let nobody = closed.local_addr().unwrap().to_string();
    drop(closed);
    // one that takes the connection and says no word of the handshake
    let mute = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mute_addr = mute.local_addr().unwrap().to_string();
    for addr in [nobody, mute_addr] {
        one.client
            .addr_override
            .write()
            .unwrap()
            .insert(3, addr.clone());
        let wrote = one.write(3, b"piece").await;
        assert!(
            matches!(wrote, Wrote::NotStored(NotStored::NotSent(_))),
            "{addr}: {wrote:?}"
        );
    }
}

/// Server 1 is taken out of server 2's list while its link is open: from that moment on nothing that it sends is carried out. The link
/// ends, and no new one opens. When it is put back it is served again.
#[tokio::test]
async fn a_server_that_is_taken_out_while_it_writes_is_refused_on_its_open_link() {
    let [one, two, three] = three(Does::Stores).await;
    assert!(stored(&one.write(2, b"before").await));
    two.knows(&[&two, &three]);
    let wrote = one.write(2, b"after").await;
    assert!(!stored(&wrote), "{wrote:?}");
    assert_eq!(two.got().len(), 1, "server 2 did nothing with it");
    assert!(
        stored(&one.write(3, b"after").await),
        "server 3 still has it"
    );
    let wrote = one.write(2, b"on a new link").await;
    assert!(
        matches!(wrote, Wrote::NotStored(NotStored::NotSent(_))),
        "the old link is closed and no new one opens: {wrote:?}"
    );
    two.knows(&[&one, &two, &three]);
    assert!(stored(&one.write(2, b"put back").await));
    assert_eq!(two.got().len(), 2);
}

/// What a body is made of that a test sends in parts.
type Part = Result<http_body::Frame<Bytes>, std::convert::Infallible>;
type Parts = futures::channel::mpsc::UnboundedSender<Part>;
type InParts = hyper::client::conn::http2::SendRequest<
    http_body_util::StreamBody<futures::channel::mpsc::UnboundedReceiver<Part>>,
>;

/// A link from `one` to `two` on which a body goes out when the test says so.
async fn by_hand(one: &Server, two: &Server) -> InParts {
    let socket = TcpStream::connect(&two.addr).await.unwrap();
    let by = std::time::Instant::now() + Duration::from_secs(10);
    let open = link::call(one.net.me(), socket, net::NETWORK, &two.id, by)
        .await
        .unwrap();
    let (sender, connection) =
        hyper::client::conn::http2::Builder::new(crate::util::panics::GuardedExecutor)
            .handshake(hyper_util::rt::TokioIo::new(open.into_stream()))
            .await
            .unwrap();
    tokio::spawn(connection);
    sender
}

/// Starts a write whose body the caller sends; the answer comes from the task.
fn write_in_parts(
    mut sender: InParts,
) -> (
    Parts,
    tokio::task::JoinHandle<hyper::Result<Response<Incoming>>>,
) {
    let (parts, body) = futures::channel::mpsc::unbounded();
    let request = Request::builder()
        .method(Method::PUT)
        .uri("http://n2/rpc/piece")
        .body(http_body_util::StreamBody::new(body))
        .unwrap();
    let answer = tokio::spawn(async move { sender.send_request(request).await });
    (parts, answer)
}

/// Whether a request of a server that is taken out was refused: with an answer, or with the end of its link.
fn assert_refused(ended: hyper::Result<Response<Incoming>>) {
    match ended {
        Err(_) => {}
        Ok(answer) => assert_eq!(answer.status(), StatusCode::FORBIDDEN),
    }
}

/// The other end closes the link; one that has nothing to do looks every few seconds.
async fn assert_closed(sender: &InParts) {
    let closed = async {
        while !sender.is_closed() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    let ended = tokio::time::timeout(Duration::from_secs(20), closed).await;
    assert!(ended.is_ok(), "the link stays open");
}

fn part(bytes: &'static [u8]) -> Part {
    Ok(http_body::Frame::data(Bytes::from_static(bytes)))
}

/// A body that is half here when its sender is taken out: the rest of it changes nothing any more.
#[tokio::test]
async fn half_a_write_of_a_server_that_is_taken_out_meanwhile_is_not_carried_out() {
    let [one, two, three] = three(Does::Stores).await;
    let sender = by_hand(&one, &two).await;
    // a member's write in two halves is stored
    let (parts, answer) = write_in_parts(sender.clone());
    parts.unbounded_send(part(b"ha")).unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    parts.unbounded_send(part(b"lf")).unwrap();
    drop(parts);
    assert_eq!(answer.await.unwrap().unwrap().status(), StatusCode::OK);
    assert_eq!(two.got(), vec![(Some(1), Bytes::from_static(b"half"))]);
    // the same, taken out between the halves
    let (parts, answer) = write_in_parts(sender.clone());
    parts.unbounded_send(part(b"ha")).unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    two.knows(&[&two, &three]);
    parts.unbounded_send(part(b"lf")).unwrap();
    drop(parts);
    assert_refused(answer.await.unwrap());
    assert_eq!(two.got().len(), 1, "server 2 never saw the second one");
    assert_closed(&sender).await;
}

/// One that is out already hears so from the head of its request: nobody waits for its body, which may be as large as the largest.
#[tokio::test]
async fn a_server_that_was_taken_out_is_refused_before_it_has_sent_its_body() {
    let [one, two, three] = three(Does::Stores).await;
    let sender = by_hand(&one, &two).await;
    two.knows(&[&two, &three]);
    let (parts, answer) = write_in_parts(sender);
    let answer = tokio::time::timeout(Duration::from_secs(5), answer).await;
    assert_refused(answer.expect("it waited for the body").unwrap());
    drop(parts);
    assert!(two.got().is_empty());
}

/// The answer of a server that is taken out of the writer's list before it answers is no proof any more; one that was taken out before
/// the write gets nothing.
#[tokio::test]
async fn the_answer_of_a_server_that_is_taken_out_meanwhile_does_not_count() {
    let [one, two, three] = three(Does::Waits).await;
    let taken_out = async {
        three.disk.came.notified().await;
        one.knows(&[&one, &two]);
        // its address is still known: what stops the write below is the list
        let mut addrs = one.client.addr_override.write().unwrap();
        addrs.insert(3, three.addr.clone());
        drop(addrs);
        three.disk.go.notify_one();
    };
    let (wrote, ()) = tokio::join!(one.write(3, b"piece"), taken_out);
    assert!(
        matches!(wrote, Wrote::NotKnown(NotKnown::BrokeOff(_))),
        "{wrote:?}"
    );
    let wrote = one.write(3, b"another").await;
    assert!(
        matches!(wrote, Wrote::NotStored(NotStored::NotSent(_))),
        "{wrote:?}"
    );
    assert_eq!(three.got().len(), 1, "the second one never came");
    assert!(stored(&one.write(2, b"piece").await));
}

/// An answer counts for the node that was asked: when the list gives the id of server 3 to node 4 while it answers, node 3 has said nothing.
/// It is a server of the cluster all the time, so its link stays.
#[tokio::test]
async fn the_answer_of_an_id_that_names_another_node_meanwhile_does_not_count() {
    let [one, two, three] = three(Does::Waits).await;
    let renamed = async {
        three.disk.came.notified().await;
        let nodes = vec![(1, one.id), (2, two.id), (4, three.id)];
        one.net.nodes().set(nodes, Default::default());
        three.disk.go.notify_one();
    };
    let (wrote, ()) = tokio::join!(one.write(3, b"piece"), renamed);
    assert!(
        matches!(wrote, Wrote::NotKnown(NotKnown::BrokeOff(_))),
        "{wrote:?}"
    );
}

/// Before a server has read its list it lets nobody in and calls nobody. The others are not taken out by it: with the list they are served
/// at once.
#[tokio::test]
async fn a_server_without_a_list_lets_nobody_in_and_calls_nobody() {
    let seeds = [Seed::generate(), Seed::generate()];
    let one = Server::start(1, &seeds[0], Does::Stores).await;
    let two = Server::start(2, &seeds[1], Does::Stores).await;
    one.knows(&[&one, &two]);
    two.client
        .addr_override
        .write()
        .unwrap()
        .insert(1, one.addr.clone());
    for wrote in [one.write(2, b"in").await, two.write(1, b"out").await] {
        assert!(
            matches!(wrote, Wrote::NotStored(NotStored::NotSent(_))),
            "{wrote:?}"
        );
    }
    assert!(one.got().is_empty() && two.got().is_empty());
    assert_eq!(two.client.standing(1), PeerLink::NotKnown);
    two.knows(&[&one, &two]);
    assert!(stored(&one.write(2, b"in").await));
    assert!(stored(&two.write(1, b"out").await));
}

/// Another member at the address of server 2 does not get what is for server 2, although it is trusted itself.
#[tokio::test]
async fn a_server_with_the_wrong_keys_at_the_address_gets_nothing() {
    let [one, two, three] = three(Does::Stores).await;
    one.client
        .addr_override
        .write()
        .unwrap()
        .insert(2, three.addr.clone());
    let wrote = one.write(2, b"for server 2").await;
    assert!(
        matches!(wrote, Wrote::NotStored(NotStored::NotSent(_))),
        "{wrote:?}"
    );
    assert!(three.got().is_empty() && two.got().is_empty());
}

/// A stranger who knows the addresses and the ids gets nothing in, with the right protocol or without it.
#[tokio::test]
async fn a_stranger_gets_nothing_in() {
    let [one, two, three] = three(Does::Stores).await;
    let stranger = Server::start(4, &Seed::generate(), Does::Stores).await;
    stranger.knows(&[&one, &two, &three, &stranger]);
    let wrote = stranger.write(2, b"let me in").await;
    assert!(
        matches!(wrote, Wrote::NotStored(NotStored::NotSent(_))),
        "{wrote:?}"
    );
    // one that says it is server 1 has the number, not the keys
    let liar = Server::start(1, &Seed::generate(), Does::Stores).await;
    liar.knows(&[&liar, &two, &three]);
    assert!(!stored(&liar.write(2, b"I am server 1").await));
    // plain HTTP, and HTTP/2 without a link
    let mut plain = TcpStream::connect(&two.addr).await.unwrap();
    plain
        .write_all(b"GET /rpc/ping HTTP/1.1\r\nhost: n2\r\n\r\n")
        .await
        .unwrap();
    let mut said = Vec::new();
    let end = tokio::time::timeout(Duration::from_secs(30), plain.read_to_end(&mut said)).await;
    assert!(end.is_ok(), "the port keeps a connection without a link");
    assert!(!said.starts_with(b"HTTP/"), "{said:?}");
    let control = Control::new(
        1,
        None,
        None,
        Seed::generate().box_key(),
        Duration::from_secs(10),
        86_400,
    );
    let bare = Client::new(Arc::new(control), None);
    bare.addr_override
        .write()
        .unwrap()
        .insert(2, two.addr.clone());
    let wrote = bare
        .put_piece(2, [1; 16], Bytes::from_static(b"no link"), false)
        .await;
    assert!(!stored(&wrote), "{wrote:?}");
    assert!(two.got().is_empty(), "{:?}", two.got());
}

/// A client with keys never speaks to a port that proves nothing, whatever is written at that address.
#[tokio::test]
async fn a_server_never_writes_to_a_port_without_proofs() {
    struct Plain(AtomicBool);
    impl RpcHandler for Plain {
        fn handle(
            &self,
            _: Peer,
            _: String,
            _: String,
            _: http::HeaderMap,
            _: Bytes,
        ) -> Pin<Box<dyn Future<Output = (StatusCode, Bytes)> + Send + '_>> {
            self.0.store(true, Ordering::Relaxed);
            Box::pin(async { (StatusCode::OK, Bytes::new()) })
        }
    }
    let [one, _two, _three] = three(Does::Stores).await;
    let listener = bind("127.0.0.1:0".parse().unwrap()).await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let plain = Arc::new(Plain(AtomicBool::new(false)));
    let handler: Arc<dyn RpcHandler> = plain.clone();
    tokio::spawn(serve(listener, None, handler));
    one.client.addr_override.write().unwrap().insert(2, addr);
    let wrote = one.write(2, b"piece").await;
    assert!(
        matches!(wrote, Wrote::NotStored(NotStored::NotSent(_))),
        "{wrote:?}"
    );
    assert!(!plain.0.load(Ordering::Relaxed));
}

/// A peer that was taken out and asks nothing does not keep its place among the connections.
#[tokio::test]
async fn a_server_taken_out_that_asks_nothing_loses_its_connection_too() {
    let [one, two, three] = three(Does::Stores).await;
    let sender = by_hand(&one, &two).await;
    two.knows(&[&two, &three]);
    assert_closed(&sender).await;
}
