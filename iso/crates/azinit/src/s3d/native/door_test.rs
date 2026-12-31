//! The door with real sockets, and in place of the store something that counts what comes to it.
//!
//! Each test runs twice ([`Way`]): once with the store in the program of the door, and once with the lines and the wires
//! between them that two programs have. A client must not notice which of the two it is.

use std::net::{Ipv4Addr, UdpSocket};
use std::sync::atomic::{AtomicUsize, Ordering};

use azlin_chain::TimeQuestion;
use azlin_content::pack::{pack_id, pack_name};
use azlin_proto::contract4::native::{
    ResponsePrefix, Verb, REQUEST_HEADER_MAX_BYTES, REQUEST_PREFIX_BYTES,
};
use azlin_proto::units::{ByteSize, Secs};
use azlin_regbase::{ClientVersion, Features, SpaceId};
use azlin_registry::testkit::map_mark;
use azlin_wire::bad::Bad;
use azlin_wire::claimed::Claimed;
use azlin_wire::ids::UploadId;
use azlin_wire::limits::OBJECT_MOST;
use azlin_wire::question::{Ask, Question};
use azlin_wire::refuse::{Refusal, UnsupportedVerb};
use azlin_wire::values::{Amount, List, ObjectLength, ReadBytes, ReadLength};
use azlin_wire::verbs::*;
use bytes::Bytes;
use tokio::sync::{mpsc, Notify, Semaphore};

// by name: `azlin_wire::verbs` has a `Link` and an `After` of its own
use super::super::between::{After, Body, Broke, Gone, Link};
use super::super::test_client::{answer, written, Client, Got, LABEL, SOON};
use super::*;
use crate::s3d::cluster::tls::hybrid_provider;

const SPACE: SpaceId = SpaceId::from_bytes([5; 16]);

/// Is somebody there?
fn a_ping() -> Ping {
    Ping {
        nonce: TimeQuestion::from_bytes([4; TimeQuestion::LEN]),
    }
}

fn hello() -> Hello {
    Hello {
        client: ClientVersion::new(1, 0, 0),
        platform: Platform::Linux,
        features: Features::empty(),
        map: HasMap::Never,
        caller: Caller::Stranger,
    }
}

/// A question that says its body is `body`.
fn put(body: &[u8]) -> PackPut {
    let hash = pack_name(body);
    PackPut {
        space: SPACE,
        pack: pack_id(&hash),
        length: ObjectLength::new(body.len() as u64).unwrap(),
        hash,
        map: map_mark(1),
        class: ObjectClass::Pack,
    }
}

fn get(much: HowMuch) -> ObjectGet {
    ObjectGet {
        space: SPACE,
        object: Wanted::Pack {
            id: pack_id(&pack_name(b"an object")),
        },
        from: ReadBytes::new(0).unwrap(),
        much,
    }
}

/// A device that listens. What it wants to hear goes into the body, piece by piece.
fn listens() -> Watch {
    Watch {
        cursor: List::new(Vec::new()).unwrap(),
        first: Amount::of(0),
    }
}

/// The question that waits behind the door until the test lets it go on.
fn waits() -> PackCancel {
    PackCancel {
        upload: UploadId::from_bytes([1; 16]),
    }
}

/// What arrived behind the door.
#[derive(Debug, PartialEq, Eq)]
enum Seen {
    Asked(Verb),
    /// How a body ended, and after how many bytes.
    Body(usize, Result<(), Broke>),
    /// How an answer ended that had no end of its own.
    Taken(Result<(), Gone>),
}

/// Stands where the verbs of the node stand. What it does is chosen by the verb of the question.
struct Behindhand {
    seen: mpsc::UnboundedSender<Seen>,
    /// `pack_cancel` waits here.
    gate: Arc<Semaphore>,
    running: Arc<AtomicUsize>,
    most: Arc<AtomicUsize>,
}

/// The first bytes of an answer whose header is an empty map: the door does not look into it.
fn start(status: Status) -> Start {
    let prefix = ResponsePrefix {
        status,
        header_len: 1,
    };
    Start {
        status,
        bytes: Bytes::from([&prefix.to_bytes()[..], &[0xa0]].concat()),
    }
}

impl Behind for Behindhand {
    type Guest = Link;

    fn enter(&self, link: Link) -> Link {
        link
    }

    async fn answer(
        &self,
        guest: &Link,
        question: Question,
        body: &mut impl Body,
        out: &mut impl Out,
    ) -> After {
        let running = self.running.fetch_add(1, Ordering::SeqCst) + 1;
        self.most.fetch_max(running, Ordering::SeqCst);
        self.seen.send(Seen::Asked(question.verb())).unwrap();
        let after = match question {
            Question::Hello(_) => {
                let _ = out.begin(start(Status::Ok)).await;
                let _ = out.piece(Bytes::copy_from_slice(&guest.exporter)).await;
                let _ = out.end();
                After::Known
            }
            Question::SessionRefresh(_) => {
                let _ = out.begin(start(Status::Revoked)).await;
                let _ = out.end();
                After::End(Status::Revoked)
            }
            // counts its body
            Question::PackPut(_) => {
                let mut bytes = 0;
                let end = loop {
                    match body.next(64 << 10).await {
                        Ok(Some(piece)) => bytes += piece.len(),
                        Ok(None) => break Ok(()),
                        Err(broke) => break Err(broke),
                    }
                };
                self.seen.send(Seen::Body(bytes, end)).unwrap();
                let _ = out.begin(start(Status::Ok)).await;
                let _ = out.piece(Bytes::from(bytes.to_be_bytes().to_vec())).await;
                let _ = out.end();
                After::Same
            }
            // sends each piece of the body back, and says how the body ended
            Question::Watch(_) => {
                let mut bytes = 0;
                let mut taken = out.begin(start(Status::Ok)).await;
                let end = loop {
                    match body.next(64 << 10).await {
                        Ok(Some(piece)) => {
                            bytes += piece.len();
                            if taken.is_ok() {
                                taken = out.piece(piece).await;
                            }
                        }
                        Ok(None) => break Ok(()),
                        Err(broke) => break Err(broke),
                    }
                };
                if taken.is_ok() {
                    taken = out.end();
                }
                self.seen.send(Seen::Body(bytes, end)).unwrap();
                self.seen.send(Seen::Taken(taken)).unwrap();
                After::Same
            }
            // waits until the client has left
            Question::LockGet(_) => {
                out.left().await;
                self.seen.send(Seen::Taken(Err(Gone::Left))).unwrap();
                After::Same
            }
            // reads nothing of its body
            Question::ObjectDelete(_) => {
                let _ = out.begin(start(Status::Forbidden)).await;
                let _ = out.end();
                After::Same
            }
            Question::ObjectGet(ask) => {
                let pieces = match ask.much {
                    // more than any client takes without reading
                    HowMuch::ToTheEnd => 1024,
                    HowMuch::Bytes { count } => count.get().div_ceil(64 << 10),
                };
                let mut taken = out.begin(start(Status::Ok)).await;
                for _ in 0..pieces {
                    if taken.is_ok() {
                        taken = out.piece(Bytes::from(vec![7; 64 << 10])).await;
                    }
                }
                if taken.is_ok() {
                    taken = out.end();
                }
                self.seen.send(Seen::Taken(taken)).unwrap();
                After::Same
            }
            // breaks off in the middle
            Question::HeadGet(_) => {
                let _ = out.begin(start(Status::Ok)).await;
                let _ = out.piece(Bytes::from_static(b"half")).await;
                After::Same
            }
            Question::PackCancel(_) => {
                let _turn = self.gate.acquire().await.unwrap();
                let _ = out.begin(start(Status::Ok)).await;
                let _ = out.end();
                After::Same
            }
            _ => {
                let _ = out.begin(start(Status::Ok)).await;
                let _ = out.end();
                After::Same
            }
        };
        self.running.fetch_sub(1, Ordering::SeqCst);
        after
    }
}

/// Proves nothing: it sends the exporter back, when the test lets it.
struct Echo(Arc<Notify>);

impl Prove for Echo {
    async fn prove(&self, exporter: ExporterValue) -> Result<Vec<u8>, NotProved> {
        self.0.notified().await;
        self.0.notify_one();
        Ok(exporter.to_vec())
    }
}

/// Where the store of the test is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// In the program of the door, as in the local test cluster.
    Here,
    /// Behind the lines that init makes between two programs, as on a server.
    #[cfg(target_os = "linux")]
    Apart,
}

impl Way {
    /// What the store hears when the door ends an answer because the client was too slow. The wire between two programs has one word for a
    /// client to whom nothing more goes.
    fn too_slow(self) -> Gone {
        match self {
            Way::Here => Gone::TooSlow,
            #[cfg(target_os = "linux")]
            Way::Apart => Gone::Left,
        }
    }
}

/// The other half of a door whose store is apart.
#[derive(Debug)]
enum Behindwards {
    Here,
    #[cfg(target_os = "linux")]
    Apart {
        served: super::super::served::Served,
        _proves: super::super::served::Proves,
    },
}

impl Behindwards {
    async fn close(self) {
        match self {
            Behindwards::Here => {}
            #[cfg(target_os = "linux")]
            Behindwards::Apart { served, .. } => served.close(SOON).await,
        }
    }
}

struct Bed {
    door: Door,
    other: Behindwards,
    seen: mpsc::UnboundedReceiver<Seen>,
    prove: Arc<Notify>,
    gate: Arc<Semaphore>,
    most: Arc<AtomicUsize>,
}

fn limits() -> Limits {
    Limits::for_memory(ByteSize::gib(1))
}

/// Whoever moves nothing for two seconds is too slow.
fn impatient() -> Limits {
    Limits {
        pace: azlin_proto::budget::Budget {
            idle: Secs::new(2),
            ..limits().pace
        },
        ..limits()
    }
}

fn socket() -> UdpSocket {
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    socket.set_nonblocking(true).unwrap();
    socket
}

impl Bed {
    /// A door that proves itself at once.
    fn new(way: Way, limits: Limits) -> Bed {
        let bed = Bed::silent(way, limits);
        bed.prove.notify_one();
        bed
    }

    /// A door that waits with its proof until the test says so.
    fn silent(way: Way, limits: Limits) -> Bed {
        let (tell, seen) = mpsc::unbounded_channel();
        let prove = Arc::new(Notify::new());
        let gate = Arc::new(Semaphore::new(0));
        let most = Arc::new(AtomicUsize::new(0));
        let behind = Behindhand {
            seen: tell,
            gate: Arc::clone(&gate),
            running: Arc::default(),
            most: Arc::clone(&most),
        };
        let settings = Settings {
            sockets: vec![socket()],
            limits,
        };
        let tls = Tls {
            provider: Arc::new(hybrid_provider()),
            exporter: LABEL,
        };
        let echo = Echo(Arc::clone(&prove));
        let (door, other) = match way {
            Way::Here => (
                open(settings, tls, echo, behind).unwrap(),
                Behindwards::Here,
            ),
            #[cfg(target_os = "linux")]
            Way::Apart => {
                use super::super::served::{prove_for, serve, Most};
                use super::far::{Far, FarKeys};
                use crate::util::line::Line;
                let (asks, answers) = Line::pair().unwrap();
                let (wants_proofs, makes_them) = Line::pair().unwrap();
                let other = Behindwards::Apart {
                    served: serve(answers, behind, Most::of(&limits)).unwrap(),
                    _proves: prove_for(makes_them, echo).unwrap(),
                };
                let keys = FarKeys::new(Line::of(wants_proofs).unwrap()).unwrap();
                let far = Far::new(Line::of(asks).unwrap()).unwrap();
                (open(settings, tls, keys, far).unwrap(), other)
            }
        };
        Bed {
            door,
            other,
            seen,
            prove,
            gate,
            most,
        }
    }

    async fn client(&self) -> Client {
        let client = Client::connect(self.door.address()).await.unwrap();
        assert_eq!(client.proof().await, client.exporter(LABEL));
        client
    }

    async fn sees(&mut self) -> Seen {
        timeout(SOON, self.seen.recv()).await.unwrap().unwrap()
    }
}

fn ok(body: &[u8]) -> Got {
    Got {
        status: Status::Ok,
        header: vec![0xa0],
        body: body.to_vec(),
    }
}

/// A client that does not wait for the proof and asks at once: its question is not even read before the
/// node has proved itself. RED when the door reads questions first.
async fn the_node_proves_itself_first(way: Way) {
    let mut bed = Bed::silent(way, limits());
    let client = Client::connect(bed.door.address()).await.unwrap();
    let (mut send, receive) = client.begin(&written(a_ping(), b"")).await;
    send.finish().unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        bed.seen.try_recv().is_err(),
        "a question was read before the proof"
    );
    bed.prove.notify_one();
    assert_eq!(client.proof().await, client.exporter(LABEL));
    assert_eq!(bed.sees().await, Seen::Asked(Verb::Ping));
    assert_eq!(answer(receive).await, Some(ok(b"")));
}

/// Both ends have the same value of their connection, and another connection has another one: so a proof
/// that somebody in the middle passes on is good for nothing.
async fn each_connection_has_a_value_of_its_own(way: Way) {
    let bed = Bed::new(way, limits());
    let (one, two) = (bed.client().await, bed.client().await);
    let of_one = one.ask(hello(), b"").await;
    assert_eq!(of_one.body, one.exporter(LABEL));
    assert_ne!(one.exporter(LABEL), two.exporter(LABEL));
}

/// A client that offers only classical key exchanges gets no connection, and a door is not opened with
/// one: neither falls back to it in silence.
async fn a_key_exchange_that_is_not_hybrid_gets_nowhere(way: Way) {
    use rustls::crypto::aws_lc_rs::{default_provider, kx_group};
    let classical = || CryptoProvider {
        kx_groups: vec![kx_group::X25519, kx_group::SECP256R1],
        ..default_provider()
    };
    let bed = Bed::new(way, limits());
    let refused = Client::connect_with(bed.door.address(), classical()).await;
    assert!(refused.is_err(), "a connection without a hybrid exchange");
    let mut mixed = hybrid_provider();
    mixed.kx_groups.push(kx_group::X25519);
    for provider in [classical(), mixed] {
        let refused = tls_config(Arc::new(provider));
        assert!(matches!(refused, Err(NoDoor::NotHybrid)));
    }
}

async fn bytes_that_are_no_question_get_an_answer_and_reach_nobody(way: Way) {
    let mut bed = Bed::new(way, limits());
    let client = bed.client().await;
    let ping = written(a_ping(), b"");
    let changed = |from: usize, new: &[u8]| {
        let mut bytes = ping.clone();
        bytes[from..from + new.len()].copy_from_slice(new);
        bytes
    };
    let head = written(
        HeadGet {
            space: SPACE,
            newest: Newest::Never,
        },
        b"",
    );
    let too_long = u32::try_from(REQUEST_HEADER_MAX_BYTES + 1).unwrap();
    for (bytes, why) in [
        (vec![], Bad::CutOff.into()),
        (vec![0, 2, 0], Bad::CutOff.into()),
        // a number that is no verb
        (changed(0, &[0xff, 0xff]), Refusal::from(UnsupportedVerb {})),
        // a bit that nobody defined, and data before the handshake was over
        (changed(2, &[0x80, ping[3]]), Bad::Flags.into()),
        (changed(2, &[0, ping[3] | 2]), Bad::Flags.into()),
        // none of its header is there, and the node does not wait for it
        (
            changed(4, &too_long.to_be_bytes()),
            Bad::TooLong {
                bytes: u64::from(too_long),
                most: REQUEST_HEADER_MAX_BYTES,
            }
            .into(),
        ),
        (head[..head.len() - 1].to_vec(), Bad::CutOff.into()),
        // `ping` has no body
        ([&ping[..], b"more"].concat(), Bad::Body.into()),
    ] {
        let got = client.ask_bytes(&bytes).await;
        let refusal: Refusal = why;
        assert_eq!(
            Refusal::decode(got.status, &got.header).map(Claimed::to_check),
            Ok(refusal),
            "{bytes:?}"
        );
    }
    // the length of its header stands in the first bytes, and nothing comes after the header
    let says = u32::from_be_bytes(ping[4..8].try_into().unwrap());
    assert_eq!(ping.len(), REQUEST_PREFIX_BYTES + says as usize);
    assert!(bed.seen.try_recv().is_err());
    // and the connection goes on
    assert_eq!(client.ask(a_ping(), b"").await, ok(b""));
}

/// A body that breaks off is not a body that ended, and neither is one of another length than its header
/// says: a pack of which only half arrived must never count. RED when the door says `None` for a stream
/// that was reset, or does not count.
async fn a_body_that_breaks_off_is_not_whole(way: Way) {
    let mut bed = Bed::new(way, limits());
    let client = bed.client().await;
    let body = b"the whole body";
    assert_eq!(
        client.ask(put(body), body).await,
        ok(&14usize.to_be_bytes())
    );
    bed.sees().await;
    assert_eq!(bed.sees().await, Seen::Body(14, Ok(())));

    for (sent, came, why) in [
        (&b"the whole bod"[..], 13, Bad::CutOff),
        (b"", 0, Bad::CutOff),
        (
            b"the whole body.",
            0,
            Bad::TooLong {
                bytes: 15,
                most: 14,
            },
        ),
    ] {
        client.ask(put(body), sent).await;
        bed.sees().await;
        assert_eq!(bed.sees().await, Seen::Body(came, Err(Broke::Wrong(why))));
    }

    let question = written(put(body), b"the first half");
    let (mut send, receive) = client.begin(&question[..question.len() - 1]).await;
    assert!(matches!(bed.sees().await, Seen::Asked(..)));
    send.reset(VarInt::from_u32(0)).unwrap();
    let Seen::Body(_, end) = bed.sees().await else {
        panic!("the end of the body")
    };
    assert_eq!(end, Err(Broke::Gone(Gone::Left)));
    drop(receive);

    // the same when the whole connection goes
    let (_send, _receive) = client.begin(&question[..question.len() - 1]).await;
    assert!(matches!(bed.sees().await, Seen::Asked(..)));
    client.connection.close(VarInt::from_u32(0), b"");
    let Seen::Body(_, end) = bed.sees().await else {
        panic!("the end of the body")
    };
    assert_eq!(end, Err(Broke::Gone(Gone::Left)));
}

/// Whoever is refused in the middle of his body hears with the number of the same status that he can stop.
async fn a_body_that_nobody_wants_is_stopped(way: Way) {
    let bed = Bed::new(way, limits());
    let client = bed.client().await;
    let question = written(ObjectDelete { space: SPACE }, b"the first of many names");
    let (send, receive) = client.begin(&question).await;
    let stopped = timeout(SOON, send.stopped()).await.unwrap();
    assert_eq!(
        stopped.unwrap(),
        Some(VarInt::from_u32(u32::from(Status::Forbidden.number())))
    );
    let got = timeout(SOON, answer(receive)).await.unwrap().unwrap();
    assert_eq!(got.status, Status::Forbidden);
}

/// An answer that the node cannot bring to its end is cut, so that nobody takes half an object for a whole
/// one. RED when a stream that is dropped ends in the ordinary way, as the library does it.
async fn half_an_answer_does_not_look_whole(way: Way) {
    let bed = Bed::new(way, limits());
    let client = bed.client().await;
    let head = HeadGet {
        space: SPACE,
        newest: Newest::Never,
    };
    let (mut send, receive) = client.begin(&written(head, b"")).await;
    send.finish().unwrap();
    assert_eq!(timeout(SOON, answer(receive)).await.unwrap(), None);
}

/// A device that is refused hears why, and then the connection is over with the number of the same status.
async fn who_is_refused_hears_it_before_the_end(way: Way) {
    let bed = Bed::new(way, limits());
    let client = bed.client().await;
    let got = client.ask(SessionRefresh {}, b"a request").await;
    assert_eq!(got.status, Status::Revoked);
    assert_eq!(
        client.closed_with().await,
        u64::from(Status::Revoked.number())
    );
}

/// Whoever never says who he is loses his connection, also when he asks other things meanwhile; whoever
/// says it stays.
async fn a_stranger_does_not_stay(way: Way) {
    let bed = Bed::new(
        way,
        Limits {
            stranger: Duration::from_millis(1500),
            ..limits()
        },
    );
    let (stranger, known) = (bed.client().await, bed.client().await);
    assert_eq!(bed.door.connections(), (2, 2));
    known.ask(hello(), b"").await;
    stranger.ask(a_ping(), b"").await;
    assert_eq!(stranger.closed_with().await, 0);
    assert_eq!(known.ask(a_ping(), b"").await, ok(b""));
    assert_eq!(bed.door.connections(), (1, 0));
}

/// Two places, three clients: the third one is refused, and gets in when another one has left.
async fn a_full_node_refuses_and_goes_on(way: Way) {
    let bed = Bed::new(
        way,
        Limits {
            connections: 2,
            ..limits()
        },
    );
    let (one, two) = (bed.client().await, bed.client().await);
    assert!(Client::connect(bed.door.address()).await.is_err());
    assert_eq!(two.ask(a_ping(), b"").await, ok(b""));
    one.connection.close(VarInt::from_u32(0), b"");
    let free = async {
        while bed.door.connections().0 > 1 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    timeout(SOON, free).await.unwrap();
    bed.client().await;
}

/// When no place is left on trust, a client shows that it gets what is sent to its address, and comes in.
/// To an honest one that is one round trip more and nothing else.
async fn a_client_shows_its_address_when_many_are_there(way: Way) {
    let bed = Bed::new(
        way,
        Limits {
            strangers_on_trust: 0,
            strangers_on_trust_of_one_address: 0,
            ..limits()
        },
    );
    let client = bed.client().await;
    assert_eq!(client.ask(a_ping(), b"").await, ok(b""));
}

/// A client takes its question back and asks the next one, again and again, while the node still works on
/// the first. It gets no more work done at the same time than any other. RED when the door sets no limit
/// for the streams of a connection.
async fn questions_that_were_taken_back_still_count(way: Way) {
    let bed = Bed::new(
        way,
        Limits {
            streams_of_a_stranger: 3,
            streams: 3,
            ..limits()
        },
    );
    let client = bed.client().await;
    let question = written(waits(), b"");
    for _ in 0..20 {
        let opened = timeout(Duration::from_millis(100), client.begin(&question)).await;
        if let Ok((mut send, mut receive)) = opened {
            // the whole question, so that it comes to the verbs
            let _ = send.finish();
            tokio::time::sleep(Duration::from_millis(20)).await;
            let _ = send.reset(VarInt::from_u32(0));
            let _ = receive.stop(VarInt::from_u32(0));
        }
    }
    assert_eq!(bed.most.load(Ordering::SeqCst), 3);
    bed.gate.add_permits(100);
    assert_eq!(client.ask(a_ping(), b"").await, ok(b""));
}

/// A client asks for much and reads nothing. Others get their answers meanwhile, and after a time of
/// silence the node lets him go and has its memory back.
async fn a_slow_reader_does_not_hold_the_node(way: Way) {
    let mut bed = Bed::new(way, impatient());
    let slow = bed.client().await;
    let question = written(get(HowMuch::ToTheEnd), b"");
    let mut unread = Vec::new();
    for _ in 0..3 {
        let (mut send, receive) = slow.begin(&question).await;
        send.finish().unwrap();
        unread.push((send, receive));
    }
    for _ in 0..3 {
        assert!(matches!(bed.sees().await, Seen::Asked(..)));
    }
    let other = bed.client().await;
    assert_eq!(other.ask(a_ping(), b"").await, ok(b""));
    // it was answered before the node had enough of the slow one
    assert!(matches!(bed.sees().await, Seen::Asked(Verb::Ping)));
    for _ in 0..3 {
        assert_eq!(bed.sees().await, Seen::Taken(Err(way.too_slow())));
    }
}

/// A device listens and is silent for longer than anybody may be silent in the middle of a file, and then
/// it says more. The door takes it, passes on more bytes in all than one document may have, and its end is an
/// ordinary one. RED when the door reads the wishes of a watch as one body: it is ended after the first silence, and
/// its end is a fault.
async fn a_device_that_only_listens_is_not_slow(way: Way) {
    let mut bed = Bed::new(way, impatient());
    let client = bed.client().await;
    let (mut send, receive) = client.begin(&written(listens(), b"")).await;
    assert_eq!(bed.sees().await, Seen::Asked(Verb::Watch));
    // the answer is read while the wishes go out, as a device does it
    let answered = tokio::spawn(answer(receive));
    let longest = usize::try_from(listens().body().most()).unwrap();
    let length = longest.min(4 << 10);
    let document = [
        &u32::try_from(length).unwrap().to_be_bytes()[..],
        &vec![9; length],
    ]
    .concat();
    let many = longest / length + 40;
    for quiet in [3, 3, 0] {
        send.write_all(&document).await.unwrap();
        tokio::time::sleep(Duration::from_secs(quiet)).await;
    }
    for _ in 3..many {
        send.write_all(&document).await.unwrap();
    }
    send.finish().unwrap();
    let whole = document.repeat(many);
    assert_eq!(bed.sees().await, Seen::Body(whole.len(), Ok(())));
    assert_eq!(bed.sees().await, Seen::Taken(Ok(())));
    let got = timeout(SOON, answered).await.unwrap().unwrap().unwrap();
    assert!(got == ok(&whole), "{} bytes", got.body.len());
}

/// Between two documents a device may be silent, and in the middle of one it may not: somebody could hold a stream
/// for good with one byte.
async fn half_a_document_does_not_hold_the_stream(way: Way) {
    let mut bed = Bed::new(way, impatient());
    let client = bed.client().await;
    let (mut send, _receive) = client.begin(&written(listens(), b"")).await;
    assert_eq!(bed.sees().await, Seen::Asked(Verb::Watch));
    send.write_all(&[0, 0, 0, 2, 7]).await.unwrap();
    let end = Err(Broke::Gone(Gone::TooSlow));
    assert_eq!(bed.sees().await, Seen::Body(5, end));
}

/// The end of the row in the middle of a document is no end.
async fn a_row_that_ends_in_a_document_is_not_whole(way: Way) {
    let mut bed = Bed::new(way, limits());
    let client = bed.client().await;
    let (mut send, _receive) = client.begin(&written(listens(), b"")).await;
    assert_eq!(bed.sees().await, Seen::Asked(Verb::Watch));
    send.write_all(&[0, 0, 0, 2, 7]).await.unwrap();
    send.finish().unwrap();
    let end = Err(Broke::Wrong(Bad::CutOff));
    assert_eq!(bed.sees().await, Seen::Body(5, end));
}

/// A device that listens and does not take what it is told is let go after a time, and gets no end that
/// looks like an ordinary one: it asks again with the place that it has.
async fn a_device_that_takes_no_news_is_let_go(way: Way) {
    let mut bed = Bed::new(way, impatient());
    let client = bed.client().await;
    let (mut send, _unread) = client.begin(&written(listens(), b"")).await;
    assert_eq!(bed.sees().await, Seen::Asked(Verb::Watch));
    let said = tokio::spawn(async move {
        // more than any client takes without reading
        let document = [&1020u32.to_be_bytes()[..], &[9; 1020]].concat();
        let many = document.repeat(64);
        for _ in 0..1024 {
            if send.write_all(&many).await.is_err() {
                return;
            }
        }
        let _ = send.finish();
    });
    // with the store in another program the body ends together with the answer
    assert!(matches!(
        bed.sees().await,
        Seen::Body(_, Ok(()) | Err(Broke::Gone(Gone::Left)))
    ));
    assert_eq!(bed.sees().await, Seen::Taken(Err(way.too_slow())));
    timeout(SOON, said).await.unwrap().unwrap();
}

/// A laptop asks for something that takes long, and hangs up. A verb that only waits hears it, and does not go on for nobody.
/// The same when it takes back this one question and stays.
async fn a_verb_hears_that_its_client_has_left(way: Way) {
    let mut bed = Bed::new(way, limits());
    let client = bed.client().await;
    let of = HeldThing::Space;
    let question = written(LockGet { space: SPACE, of }, b"");
    let (mut send, mut receive) = client.begin(&question).await;
    send.finish().unwrap();
    assert_eq!(bed.sees().await, Seen::Asked(Verb::LockGet));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(bed.seen.try_recv().is_err(), "the client is still there");
    receive.stop(VarInt::from_u32(0)).unwrap();
    assert_eq!(bed.sees().await, Seen::Taken(Err(Gone::Left)));

    let (mut send, _receive) = client.begin(&question).await;
    send.finish().unwrap();
    assert_eq!(bed.sees().await, Seen::Asked(Verb::LockGet));
    client.connection.close(VarInt::from_u32(0), b"");
    assert_eq!(bed.sees().await, Seen::Taken(Err(Gone::Left)));
}

/// The longest packs go through whole, three at the same time in each direction, while the window of the
/// connection grows and shrinks. All three together are more than the large window holds.
async fn large_things_arrive_whole(way: Way) {
    let mut bed = Bed::new(way, limits());
    let client = bed.client().await;
    let body = vec![3; OBJECT_MOST as usize];
    let send = || client.ask(put(&body), &body);
    let (one, two, three) = tokio::join!(send(), send(), send());
    for told in [one, two, three] {
        assert_eq!(told, ok(&body.len().to_be_bytes()));
    }
    let mut whole = 0;
    // each was asked, and each body ended
    for _ in 0..6 {
        if bed.sees().await == Seen::Body(body.len(), Ok(())) {
            whole += 1;
        }
    }
    assert_eq!(whole, 3);

    let count = ReadLength::new(OBJECT_MOST.into()).unwrap();
    let fetch = || client.ask(get(HowMuch::Bytes { count }), b"");
    let (one, two, three) = tokio::join!(fetch(), fetch(), fetch());
    for got in [one, two, three] {
        let whole = got == ok(&vec![7; body.len()]);
        assert!(whole, "{:?}, {} bytes", got.status, got.body.len());
    }
}

/// A node that is stopped brings the answers it has begun to their end, and the clients hear that they
/// have to go to another one.
async fn a_door_that_closes_ends_what_it_began(way: Way) {
    let mut bed = Bed::new(way, limits());
    let client = bed.client().await;
    let (mut send, receive) = client.begin(&written(waits(), b"")).await;
    send.finish().unwrap();
    assert!(matches!(bed.sees().await, Seen::Asked(..)));
    let address = bed.door.address();
    let closing = tokio::spawn(bed.door.close(SOON));
    tokio::time::sleep(Duration::from_millis(100)).await;
    bed.gate.add_permits(1);
    assert_eq!(answer(receive).await, Some(ok(b"")));
    assert_eq!(
        client.closed_with().await,
        u64::from(Status::Overloaded.number())
    );
    timeout(SOON, closing).await.unwrap().unwrap();
    timeout(SOON, bed.other.close()).await.unwrap();
    let late = timeout(Duration::from_secs(2), Client::connect(address)).await;
    assert!(!matches!(late, Ok(Ok(_))), "a connection after the end");
}

macro_rules! both_ways {
    ($($name:ident,)+) => {
        mod here {
            use super::Way;

            $(
                #[tokio::test]
                async fn $name() {
                    super::$name(Way::Here).await;
                }
            )+
        }

        #[cfg(target_os = "linux")]
        mod apart {
            use super::Way;

            $(
                #[tokio::test]
                async fn $name() {
                    super::$name(Way::Apart).await;
                }
            )+
        }
    };
}

both_ways! {
    the_node_proves_itself_first,
    each_connection_has_a_value_of_its_own,
    a_key_exchange_that_is_not_hybrid_gets_nowhere,
    bytes_that_are_no_question_get_an_answer_and_reach_nobody,
    a_body_that_breaks_off_is_not_whole,
    a_body_that_nobody_wants_is_stopped,
    half_an_answer_does_not_look_whole,
    who_is_refused_hears_it_before_the_end,
    a_stranger_does_not_stay,
    a_full_node_refuses_and_goes_on,
    a_client_shows_its_address_when_many_are_there,
    questions_that_were_taken_back_still_count,
    a_slow_reader_does_not_hold_the_node,
    large_things_arrive_whole,
    a_door_that_closes_ends_what_it_began,
    a_device_that_only_listens_is_not_slow,
    half_a_document_does_not_hold_the_stream,
    a_row_that_ends_in_a_document_is_not_whole,
    a_device_that_takes_no_news_is_let_go,
    a_verb_hears_that_its_client_has_left,
}
