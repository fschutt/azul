//! The door with real sockets, and in place of the store something that counts what comes to it.

use std::net::{Ipv4Addr, UdpSocket};
use std::sync::atomic::{AtomicUsize, Ordering};

use azlin_proto::contract4::native::{
    RequestFrame, Verb, FLAG_IDEMPOTENT, REQUEST_HEADER_MAX_BYTES,
};
use azlin_proto::units::{ByteSize, Secs};
use tokio::sync::{mpsc, Notify, Semaphore};

use super::super::between::{Asked, Body, Gone};
use super::super::test_client::{answer, Client, Got, LABEL, SOON};
use super::*;
use crate::s3d::cluster::tls::hybrid_provider;

/// What arrived behind the door.
#[derive(Debug, PartialEq, Eq)]
enum Seen {
    Asked(Verb, Vec<u8>),
    /// How a body ended, and after how many bytes.
    Body(usize, Result<(), Gone>),
    /// How an answer ended that had no end of its own.
    Taken(Result<(), Gone>),
}

/// Stands where the verbs of the node stand. What it does is chosen by the verb of the question.
struct Behindhand {
    seen: mpsc::UnboundedSender<Seen>,
    /// `locate` waits here.
    gate: Arc<Semaphore>,
    running: Arc<AtomicUsize>,
    most: Arc<AtomicUsize>,
}

impl Behind for Behindhand {
    type Guest = Link;

    fn enter(&self, link: Link) -> Link {
        link
    }

    async fn answer(
        &self,
        guest: &Link,
        asked: Asked,
        body: &mut impl Body,
        out: &mut impl Out,
    ) -> After {
        let running = self.running.fetch_add(1, Ordering::SeqCst) + 1;
        self.most.fetch_max(running, Ordering::SeqCst);
        let verb = asked.prefix.verb;
        self.seen
            .send(Seen::Asked(verb, asked.header.to_vec()))
            .unwrap();
        let ok = || Bytes::from_static(&[0xa0]);
        let after = match verb {
            Verb::Hello => {
                let _ = out.begin(Status::Ok, ok()).await;
                let _ = out.piece(Bytes::copy_from_slice(&guest.exporter)).await;
                let _ = out.end();
                After::Known
            }
            Verb::Refresh => {
                let _ = out.begin(Status::Revoked, ok()).await;
                let _ = out.end();
                After::End(Status::Revoked)
            }
            // counts its body
            Verb::PackPut => {
                let mut bytes = 0;
                let end = loop {
                    match body.next(64 << 10).await {
                        Ok(Some(piece)) => bytes += piece.len(),
                        Ok(None) => break Ok(()),
                        Err(gone) => break Err(gone),
                    }
                };
                self.seen.send(Seen::Body(bytes, end)).unwrap();
                let _ = out.begin(Status::Ok, ok()).await;
                let _ = out.piece(Bytes::from(bytes.to_be_bytes().to_vec())).await;
                let _ = out.end();
                After::Same
            }
            // more than any client takes without reading
            Verb::ObjectGet => {
                let mut taken = out.begin(Status::Ok, ok()).await;
                for _ in 0..1024 {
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
            Verb::HeadGet => {
                let _ = out.begin(Status::Ok, ok()).await;
                let _ = out.piece(Bytes::from_static(b"half")).await;
                After::Same
            }
            Verb::Locate => {
                let _turn = self.gate.acquire().await.unwrap();
                let _ = out.begin(Status::Ok, ok()).await;
                let _ = out.end();
                After::Same
            }
            _ => {
                let _ = out.begin(Status::Ok, asked.header).await;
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
    async fn prove(&self, exporter: [u8; EXPORTER_BYTES]) -> Result<Vec<u8>, NotProved> {
        self.0.notified().await;
        self.0.notify_one();
        Ok(exporter.to_vec())
    }
}

struct Bed {
    door: Door,
    seen: mpsc::UnboundedReceiver<Seen>,
    prove: Arc<Notify>,
    gate: Arc<Semaphore>,
    most: Arc<AtomicUsize>,
}

fn limits() -> Limits {
    Limits::for_memory(ByteSize::gib(1))
}

fn socket() -> UdpSocket {
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    socket.set_nonblocking(true).unwrap();
    socket
}

impl Bed {
    /// A door that proves itself at once.
    fn new(limits: Limits) -> Bed {
        let bed = Bed::silent(limits);
        bed.prove.notify_one();
        bed
    }

    /// A door that waits with its proof until the test says so.
    fn silent(limits: Limits) -> Bed {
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
        let door = open(settings, tls, Echo(Arc::clone(&prove)), behind).unwrap();
        Bed {
            door,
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
#[tokio::test]
async fn the_node_proves_itself_first() {
    let mut bed = Bed::silent(limits());
    let client = Client::connect(bed.door.address()).await.unwrap();
    let question = RequestFrame::join(Verb::Ping, 0, &[0xa0], b"").unwrap();
    let (mut send, receive) = client.begin(&question).await;
    send.finish().unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        bed.seen.try_recv().is_err(),
        "a question was read before the proof"
    );
    bed.prove.notify_one();
    assert_eq!(client.proof().await, client.exporter(LABEL));
    assert_eq!(bed.sees().await, Seen::Asked(Verb::Ping, vec![0xa0]));
    assert_eq!(answer(receive).await, Some(ok(b"")));
}

/// Both ends have the same value of their connection, and another connection has another one: so a proof
/// that somebody in the middle passes on is good for nothing.
#[tokio::test]
async fn each_connection_has_a_value_of_its_own() {
    let bed = Bed::new(limits());
    let (one, two) = (bed.client().await, bed.client().await);
    let of_one = one.ask(Verb::Hello, &[0xa0], b"").await;
    assert_eq!(of_one.body, one.exporter(LABEL));
    assert_ne!(one.exporter(LABEL), two.exporter(LABEL));
}

/// A client that offers only classical key exchanges gets no connection, and a door is not opened with
/// one: neither falls back to it in silence.
#[tokio::test]
async fn a_key_exchange_that_is_not_hybrid_gets_nowhere() {
    use rustls::crypto::aws_lc_rs::{default_provider, kx_group};
    let classical = || CryptoProvider {
        kx_groups: vec![kx_group::X25519, kx_group::SECP256R1],
        ..default_provider()
    };
    let bed = Bed::new(limits());
    let refused = Client::connect_with(bed.door.address(), classical()).await;
    assert!(refused.is_err(), "a connection without a hybrid exchange");
    let mut mixed = hybrid_provider();
    mixed.kx_groups.push(kx_group::X25519);
    for provider in [classical(), mixed] {
        let refused = tls_config(Arc::new(provider));
        assert!(matches!(refused, Err(NoDoor::NotHybrid)));
    }
}

#[tokio::test]
async fn bytes_that_are_no_question_get_an_answer_and_reach_nobody() {
    let mut bed = Bed::new(limits());
    let client = bed.client().await;
    let too_long = u32::try_from(REQUEST_HEADER_MAX_BYTES + 1)
        .unwrap()
        .to_be_bytes();
    let ping = Verb::Ping.number().to_be_bytes();
    let of = |verb: [u8; 2], flags: [u8; 2], length: [u8; 4]| {
        [&verb[..], &flags[..], &length[..]].concat()
    };
    for (bytes, status) in [
        (vec![], Status::BadRequest),
        (vec![0, 2, 0], Status::BadRequest),
        (of([6, 1], [0, 0], [0; 4]), Status::UnsupportedVerb),
        (of(ping, [0x80, 0], [0; 4]), Status::BadRequest),
        // 0-RTT is for shards only
        (of(ping, [0, 2], [0; 4]), Status::BadRequest),
        // none of its header is there, and the node does not wait for it
        (of(ping, [0, 0], too_long), Status::BadRequest),
        // a header that ends before its end
        (of(ping, [0, 0], [0, 0, 0, 9]), Status::BadRequest),
    ] {
        let got = client.ask_bytes(&bytes).await;
        assert_eq!(got.status, status, "{bytes:?}");
        assert_eq!(got.header, [0xa0], "a header is a map");
    }
    assert!(bed.seen.try_recv().is_err());
    // and the connection goes on
    let flags = RequestFrame::join(Verb::Ping, FLAG_IDEMPOTENT, b"header", b"").unwrap();
    assert_eq!(client.ask_bytes(&flags).await.header, b"header");
}

/// A body that breaks off is not a body that ended: a head of which only half arrived must never count.
/// RED when the door says `None` for a stream that was reset.
#[tokio::test]
async fn a_body_that_breaks_off_is_not_whole() {
    let mut bed = Bed::new(limits());
    let client = bed.client().await;
    let question = RequestFrame::join(Verb::PackPut, 0, &[0xa0], b"the first half").unwrap();
    let whole = client.ask_bytes(&question).await;
    assert_eq!(whole, ok(&14usize.to_be_bytes()));
    bed.sees().await;
    assert_eq!(bed.sees().await, Seen::Body(14, Ok(())));

    let (mut send, receive) = client.begin(&question).await;
    assert!(matches!(bed.sees().await, Seen::Asked(..)));
    send.reset(VarInt::from_u32(0)).unwrap();
    let Seen::Body(_, end) = bed.sees().await else {
        panic!("the end of the body")
    };
    assert_eq!(end, Err(Gone::Left));
    drop(receive);

    // the same when the whole connection goes
    let (_send, _receive) = client.begin(&question).await;
    assert!(matches!(bed.sees().await, Seen::Asked(..)));
    client.connection.close(VarInt::from_u32(0), b"");
    let Seen::Body(_, end) = bed.sees().await else {
        panic!("the end of the body")
    };
    assert_eq!(end, Err(Gone::Left));
}

/// An answer that the node cannot bring to its end is cut, so that nobody takes half an object for a whole
/// one. RED when a stream that is dropped ends in the ordinary way, as the library does it.
#[tokio::test]
async fn half_an_answer_does_not_look_whole() {
    let bed = Bed::new(limits());
    let client = bed.client().await;
    let question = RequestFrame::join(Verb::HeadGet, 0, &[0xa0], b"").unwrap();
    let (mut send, receive) = client.begin(&question).await;
    send.finish().unwrap();
    assert_eq!(timeout(SOON, answer(receive)).await.unwrap(), None);
}

/// A device that is refused hears why, and then the connection is over with the number of the same status.
#[tokio::test]
async fn who_is_refused_hears_it_before_the_end() {
    let bed = Bed::new(limits());
    let client = bed.client().await;
    let got = client.ask(Verb::Refresh, &[0xa0], b"").await;
    assert_eq!(got.status, Status::Revoked);
    assert_eq!(
        client.closed_with().await,
        u64::from(Status::Revoked.number())
    );
}

/// Whoever never says who he is loses his connection, also when he asks other things meanwhile; whoever
/// says it stays.
#[tokio::test]
async fn a_stranger_does_not_stay() {
    let bed = Bed::new(Limits {
        stranger: Duration::from_millis(1500),
        ..limits()
    });
    let (stranger, known) = (bed.client().await, bed.client().await);
    assert_eq!(bed.door.connections(), (2, 2));
    known.ask(Verb::Hello, &[0xa0], b"").await;
    stranger.ask(Verb::Ping, &[0xa0], b"").await;
    assert_eq!(
        stranger.closed_with().await,
        u64::from(Status::Forbidden.number())
    );
    assert_eq!(known.ask(Verb::Ping, &[0xa0], b"").await, ok(b""));
    assert_eq!(bed.door.connections(), (1, 0));
}

/// Two places, three clients: the third one is refused, and gets in when another one has left.
#[tokio::test]
async fn a_full_node_refuses_and_goes_on() {
    let bed = Bed::new(Limits {
        connections: 2,
        ..limits()
    });
    let (one, two) = (bed.client().await, bed.client().await);
    assert!(Client::connect(bed.door.address()).await.is_err());
    assert_eq!(two.ask(Verb::Ping, &[0xa0], b"").await, ok(b""));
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
#[tokio::test]
async fn a_client_shows_its_address_when_many_are_there() {
    let bed = Bed::new(Limits {
        strangers_on_trust: 0,
        strangers_on_trust_of_one_address: 0,
        ..limits()
    });
    let client = bed.client().await;
    assert_eq!(client.ask(Verb::Ping, &[0xa0], b"").await, ok(b""));
}

/// A client takes its question back and asks the next one, again and again, while the node still works on
/// the first. It gets no more work done at the same time than any other. RED when the door sets no limit
/// for the streams of a connection.
#[tokio::test]
async fn questions_that_were_taken_back_still_count() {
    let bed = Bed::new(Limits {
        streams_of_a_stranger: 3,
        streams: 3,
        ..limits()
    });
    let client = bed.client().await;
    let question = RequestFrame::join(Verb::Locate, 0, &[0xa0], b"").unwrap();
    for _ in 0..20 {
        let opened = timeout(Duration::from_millis(100), client.begin(&question)).await;
        if let Ok((mut send, mut receive)) = opened {
            tokio::time::sleep(Duration::from_millis(20)).await;
            let _ = send.reset(VarInt::from_u32(0));
            let _ = receive.stop(VarInt::from_u32(0));
        }
    }
    assert_eq!(bed.most.load(Ordering::SeqCst), 3);
    bed.gate.add_permits(100);
    assert_eq!(client.ask(Verb::Ping, &[0xa0], b"").await, ok(b""));
}

/// A client asks for much and reads nothing. Others get their answers meanwhile, and after a time of
/// silence the node lets him go and has its memory back.
#[tokio::test]
async fn a_slow_reader_does_not_hold_the_node() {
    let limits = Limits {
        pace: azlin_proto::budget::Budget {
            idle: Secs::new(2),
            ..limits().pace
        },
        ..limits()
    };
    let mut bed = Bed::new(limits);
    let slow = bed.client().await;
    let question = RequestFrame::join(Verb::ObjectGet, 0, &[0xa0], b"").unwrap();
    let mut unread = Vec::new();
    for _ in 0..3 {
        unread.push(slow.begin(&question).await);
    }
    for _ in 0..3 {
        assert!(matches!(bed.sees().await, Seen::Asked(..)));
    }
    let other = bed.client().await;
    assert_eq!(other.ask(Verb::Ping, &[0xa0], b"").await, ok(b""));
    // it was answered before the node had enough of the slow one
    assert!(matches!(bed.sees().await, Seen::Asked(Verb::Ping, _)));
    for _ in 0..3 {
        assert_eq!(bed.sees().await, Seen::Taken(Err(Gone::TooSlow)));
    }
}

/// Large bodies and answers go through while the window grows and shrinks.
#[tokio::test]
async fn large_things_arrive_whole() {
    let mut bed = Bed::new(limits());
    let client = bed.client().await;
    let body = vec![3; 20 << 20];
    let put = client.ask(Verb::PackPut, &[0xa0], &body).await;
    assert_eq!(put, ok(&body.len().to_be_bytes()));
    bed.sees().await;
    assert_eq!(bed.sees().await, Seen::Body(body.len(), Ok(())));
    let got = client.ask(Verb::ObjectGet, &[0xa0], b"").await;
    assert_eq!(got.body.len(), 64 << 20);
    assert!(got.body.iter().all(|byte| *byte == 7));
}

/// A node that is stopped brings the answers it has begun to their end, and the clients hear that they
/// have to go to another one.
#[tokio::test]
async fn a_door_that_closes_ends_what_it_began() {
    let mut bed = Bed::new(limits());
    let client = bed.client().await;
    let question = RequestFrame::join(Verb::Locate, 0, &[0xa0], b"").unwrap();
    let (mut send, receive) = client.begin(&question).await;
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
    let late = timeout(Duration::from_secs(2), Client::connect(address)).await;
    assert!(!matches!(late, Ok(Ok(_))), "a connection after the end");
}
