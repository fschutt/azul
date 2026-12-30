//! What a door says that somebody has taken over, and what is left when one of the two programs ends. The honest door and the store together are
//! in `door_test.rs`.

use std::sync::atomic::{AtomicUsize, Ordering};

use azlin_chain::TimeQuestion;
use azlin_content::pack::{pack_id, pack_name};
use azlin_proto::contract4::native::Status;
use azlin_regbase::SpaceId;
use azlin_registry::testkit::map_mark;
use azlin_wire::bad::Bad;
use azlin_wire::values::ObjectLength;
use azlin_wire::verbs::{ObjectClass, PackPut, Ping};
use tokio::io::AsyncReadExt as _;
use tokio::sync::mpsc;

use super::super::between::ComesFrom;
use super::super::door::far::{Far, FarKeys};
use super::super::test_client::{written, SOON};
use super::*;

/// Is somebody there?
fn a_ping() -> Ping {
    Ping {
        nonce: TimeQuestion::from_bytes([4; TimeQuestion::LEN]),
    }
}

/// Says how each body ended, and counts the guests that are there.
struct Store {
    bodies: mpsc::UnboundedSender<(usize, Result<(), Broke>)>,
    guests: Arc<AtomicUsize>,
    gate: Arc<Semaphore>,
    running: Arc<AtomicUsize>,
}

struct Here(Arc<AtomicUsize>);

impl Drop for Here {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Behind for Store {
    type Guest = Here;

    fn enter(&self, _: Link) -> Here {
        self.guests.fetch_add(1, Ordering::SeqCst);
        Here(Arc::clone(&self.guests))
    }

    async fn answer(
        &self,
        _: &Here,
        _: Question,
        body: &mut impl Body,
        out: &mut impl Out,
    ) -> After {
        self.running.fetch_add(1, Ordering::SeqCst);
        let mut bytes = 0;
        let end = loop {
            match body.next(100).await {
                Ok(Some(piece)) => bytes += piece.len(),
                Ok(None) => break Ok(()),
                Err(why) => break Err(why),
            }
        };
        let _ = self.bodies.send((bytes, end));
        let _turn = self.gate.acquire().await.unwrap();
        let start = Start {
            status: Status::Ok,
            bytes: Bytes::from_static(b"yes"),
        };
        let _ = out.begin(start).await;
        let _ = out.end();
        self.running.fetch_sub(1, Ordering::SeqCst);
        After::Same
    }
}

struct Bed {
    door: Line,
    /// The same end, for bytes that a line does not send.
    end: OwnedFd,
    served: Served,
    bodies: mpsc::UnboundedReceiver<(usize, Result<(), Broke>)>,
    guests: Arc<AtomicUsize>,
    gate: Arc<Semaphore>,
    running: Arc<AtomicUsize>,
}

const MOST: Most = Most {
    connections: 3,
    questions: 4,
    questions_of_one: 2,
};

impl Bed {
    fn new() -> Bed {
        let (door, line) = Line::pair().unwrap();
        let (tell, bodies) = mpsc::unbounded_channel();
        let (guests, running) = (Arc::default(), Arc::default());
        let gate = Arc::new(Semaphore::new(1000));
        let store = Store {
            bodies: tell,
            guests: Arc::clone(&guests),
            gate: Arc::clone(&gate),
            running: Arc::clone(&running),
        };
        Bed {
            end: door.try_clone().unwrap(),
            door: Line::of(door).unwrap(),
            served: serve(line, store, MOST).unwrap(),
            bodies,
            guests,
            gate,
            running,
        }
    }

    /// A new connection, as the door opens one.
    async fn connects(&self) -> Line {
        let (ours, theirs) = Line::pair().unwrap();
        self.door.send(&[7; LINK], &theirs).await.unwrap();
        Line::of(ours).unwrap()
    }

    async fn body(&mut self) -> (usize, Result<(), Broke>) {
        timeout(SOON, self.bodies.recv()).await.unwrap().unwrap()
    }
}

/// Asks `question` with `frames` behind it, and gives back everything that the store says.
async fn asks(line: &Line, question: &[u8], frames: &[(Asks, &[u8])]) -> Vec<u8> {
    let mut wire = line.open().unwrap();
    let mut all = vec![(Asks::Question, question)];
    all.extend(frames);
    for (kind, bytes) in all {
        // the store may have said its last word already
        let _ = words::write(&mut wire, kind, bytes).await;
    }
    let mut said = Vec::new();
    // it lets the wire go also with frames that it did not want, and that is an error here
    let _ = timeout(SOON, wire.read_to_end(&mut said)).await.unwrap();
    said
}

/// `Taken`, `Begin` with the status `ok`, and `Whole`.
fn yes() -> Vec<u8> {
    let taken = [1, 0, 0, 0, 0];
    let begin = [2, 0, 0, 0, 5, 0, 0, b'y', b'e', b's'];
    let whole = [4, 0, 0, 0, 3, 0, 0, 0];
    [&taken[..], &begin, &whole].concat()
}

fn put(length: u64) -> Vec<u8> {
    let hash = pack_name(b"an object");
    let question = PackPut {
        space: SpaceId::from_bytes([5; 16]),
        pack: pack_id(&hash),
        length: ObjectLength::new(length).unwrap(),
        hash,
        map: map_mark(1),
        class: ObjectClass::Pack,
    };
    written(question, b"")
}

#[tokio::test]
async fn a_question_is_read_once_more_and_answered() {
    let bed = Bed::new();
    let client = bed.connects().await;
    let ping = written(a_ping(), b"");
    assert_eq!(asks(&client, &ping, &[]).await, yes());
    // bytes that the honest door never passes on
    let more = [&ping[..], b"more"].concat();
    let wrong_flags = [&ping[..2], &[0x80], &ping[3..]].concat();
    for wrong in [&b""[..], &ping[..4], &more, &wrong_flags, &[0xff; 9]] {
        assert_eq!(asks(&client, wrong, &[]).await, b"", "{wrong:?}");
    }
    // and the others are served as before
    assert_eq!(asks(&client, &ping, &[]).await, yes());
}

/// A door that was taken over says "that was all of it" in the middle of an object, or sends more than was promised. RED when the store
/// believes the door.
#[tokio::test]
async fn the_store_measures_a_body_itself() {
    let mut bed = Bed::new();
    let client = bed.connects().await;
    let question = put(10);
    let piece = |bytes: &'static [u8]| (Asks::Piece, bytes);
    let end = (Asks::End, &b""[..]);
    asks(
        &client,
        &question,
        &[piece(b"half "), piece(b"a pack"), end],
    )
    .await;
    let too_long = Bad::TooLong {
        bytes: 11,
        most: 10,
    };
    assert_eq!(bed.body().await, (5, Err(Broke::Wrong(too_long))));
    asks(&client, &question, &[piece(b"half"), end]).await;
    assert_eq!(bed.body().await, (4, Err(Broke::Wrong(Bad::CutOff))));
    asks(
        &client,
        &question,
        &[piece(b"half"), piece(b" a ta"), piece(b"g"), end],
    )
    .await;
    assert_eq!(bed.body().await, (10, Ok(())));
    // the door lets go in the middle
    let mut wire = client.open().unwrap();
    words::write(&mut wire, Asks::Question, &question)
        .await
        .unwrap();
    words::write(&mut wire, Asks::Piece, b"half").await.unwrap();
    drop(wire);
    assert_eq!(bed.body().await, (4, Err(Broke::Gone(Gone::Left))));
    // a word that no door has at this place
    asks(&client, &question, &[(Asks::Question, &b""[..])]).await;
    assert_eq!(bed.body().await, (0, Err(Broke::Gone(Gone::Left))));
}

/// Whatever lies on the line that is no connection is passed over, and the next connection is served.
#[tokio::test]
async fn nonsense_on_the_line_stops_nobody() {
    let bed = Bed::new();
    let udp = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let (_seq, line) = Line::pair().unwrap();
    // a handle that is no line, and a message of another length
    bed.door.send(&[7; LINK], &udp).await.unwrap();
    bed.door.send(&[7; LINK - 1], &line).await.unwrap();
    let client = bed.connects().await;
    assert_eq!(asks(&client, &written(a_ping(), b""), &[]).await, yes());
    assert_eq!(bed.guests.load(Ordering::SeqCst), 1);
}

/// A door that was taken over opens as much as it can. The store works on so many questions as an honest door would ask, and holds as many
/// connections.
/// A message of no bytes looks as if the other end had let go. RED when the store believes it and hears no door any more.
#[tokio::test]
async fn an_empty_message_does_not_end_the_line() {
    let bed = Bed::new();
    rustix::net::send(&bed.end, &[], rustix::net::SendFlags::DONTWAIT).unwrap();
    let client = bed.connects().await;
    assert_eq!(asks(&client, &written(a_ping(), b""), &[]).await, yes());
}

#[tokio::test]
async fn a_door_gets_no_more_than_its_share() {
    let bed = Bed::new();
    // the gate is closed
    bed.gate.forget_permits(1000);
    let mut clients = Vec::new();
    let mut wires = Vec::new();
    for _ in 0..5 {
        let client = bed.connects().await;
        for _ in 0..5 {
            let mut wire = client.open().unwrap();
            let question = written(a_ping(), b"");
            words::write(&mut wire, Asks::Question, &question)
                .await
                .unwrap();
            wires.push(wire);
        }
        clients.push(client);
    }
    sleep(Duration::from_millis(300)).await;
    assert_eq!(bed.guests.load(Ordering::SeqCst), MOST.connections);
    assert_eq!(bed.running.load(Ordering::SeqCst), MOST.questions);
    bed.gate.add_permits(1000);
    for mut wire in wires.drain(..15) {
        let mut said = Vec::new();
        timeout(SOON, wire.read_to_end(&mut said))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(said, yes());
    }
    // those that wait come in when others leave
    drop(clients.drain(..3));
    for mut wire in wires {
        let mut said = Vec::new();
        timeout(SOON, wire.read_to_end(&mut said))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(said, yes());
    }
}

/// With the door all its clients are gone, and what the store remembers of them too.
#[tokio::test]
async fn nobody_is_left_when_the_door_ends() {
    let bed = Bed::new();
    let clients = [bed.connects().await, bed.connects().await];
    for client in &clients {
        asks(client, &written(a_ping(), b""), &[]).await;
    }
    assert_eq!(bed.guests.load(Ordering::SeqCst), 2);
    drop(clients);
    let gone = async {
        while bed.guests.load(Ordering::SeqCst) > 0 {
            sleep(Duration::from_millis(10)).await;
        }
    };
    timeout(SOON, gone).await.unwrap();
    timeout(SOON, bed.served.close(SOON)).await.unwrap();
}

/// Stands where a client stands: it has no body and takes every answer.
#[derive(Default)]
struct Client {
    began: Option<Start>,
    whole: bool,
}

impl Body for Client {
    async fn next(&mut self, _: usize) -> Result<Option<Bytes>, Broke> {
        Ok(None)
    }
}

impl Out for Client {
    async fn begin(&mut self, start: Start) -> Result<(), Gone> {
        self.began = Some(start);
        Ok(())
    }

    async fn piece(&mut self, _: Bytes) -> Result<(), Gone> {
        Ok(())
    }

    async fn left(&mut self) {
        std::future::pending().await
    }

    fn end(&mut self) -> Result<(), Gone> {
        self.whole = true;
        Ok(())
    }
}

/// The store ends while its clients are connected. Each of them is sent to another server at its next question: this one no longer knows who he
/// is. Whoever connects after that is served as soon as the store is there again.
#[tokio::test]
async fn a_client_is_sent_away_when_the_store_has_ended() {
    let (asks_end, answers) = Line::pair().unwrap();
    // init has both ends, for the store that comes after this one
    let kept = answers.try_clone().unwrap();
    let store = || Store {
        bodies: mpsc::unbounded_channel().0,
        guests: Arc::default(),
        gate: Arc::new(Semaphore::new(1000)),
        running: Arc::default(),
    };
    let first = serve(answers, store(), MOST).unwrap();
    let far = Far::new(Line::of(asks_end).unwrap()).unwrap();
    let link = Link {
        exporter: [3; 64],
        from: ComesFrom::from_bytes([4; 16]),
    };
    let guest = far.enter(link);
    let ask = |guest| {
        let far = &far;
        async move {
            let (mut body, mut out) = (Client::default(), Client::default());
            let question = Question::Ping(a_ping());
            let after = far.answer(guest, question, &mut body, &mut out);
            (timeout(SOON, after).await.unwrap(), out.whole)
        }
    };
    assert_eq!(ask(&guest).await, (After::Same, true));
    first.close(SOON).await;
    let sent_away = After::End(Status::Overloaded);
    assert_eq!(ask(&guest).await, (sent_away, false));
    let _second = serve(kept, store(), MOST).unwrap();
    let new = far.enter(link);
    assert_eq!(ask(&new).await, (After::Same, true));
    // whoever was there before has to come anew
    assert_eq!(ask(&guest).await, (sent_away, false));
}

struct Keys;

impl Prove for Keys {
    async fn prove(&self, exporter: ExporterValue) -> Result<Vec<u8>, NotProved> {
        match exporter[0] {
            0 => Ok(exporter.to_vec()),
            1 => Err(NotProved::Busy),
            _ => Err(NotProved::Failed("\u{e4}".repeat(1000))),
        }
    }
}

/// What the holder of the keys says arrives as it was said, and a text that is too long is cut between two characters.
#[tokio::test]
async fn a_proof_comes_back_or_the_reason_why_there_is_none() {
    let (wants, makes) = Line::pair().unwrap();
    let proves = prove_for(makes, Keys).unwrap();
    let keys = FarKeys::new(Line::of(wants).unwrap()).unwrap();
    let ask = |first: u8| {
        let mut exporter = [9; 64];
        exporter[0] = first;
        timeout(SOON, keys.prove(exporter))
    };
    let mut proof = vec![9; 64];
    proof[0] = 0;
    assert_eq!(ask(0).await.unwrap(), Ok(proof));
    assert_eq!(ask(1).await.unwrap(), Err(NotProved::Busy));
    let why = "\u{e4}".repeat(512);
    assert_eq!(ask(2).await.unwrap(), Err(NotProved::Failed(why)));
    drop(proves);
    let gone = async {
        while !matches!(ask(0).await.unwrap(), Err(NotProved::Failed(_))) {
            sleep(Duration::from_millis(10)).await;
        }
    };
    timeout(SOON, gone).await.unwrap();
}

/// The store counts the wrong passwords of a visitor by his network, and only the door has seen that. RED when it does not come over the line,
/// or in the place of the other value.
#[test]
fn the_store_hears_from_where_a_connection_comes() {
    let from = ComesFrom::of("192.0.2.7".parse().unwrap());
    let link = Link {
        exporter: [3; 64],
        from,
    };
    let read = Link::from_bytes(&link.to_bytes());
    assert_eq!((read.exporter, read.from), ([3; 64], from));
}

#[test]
fn a_door_may_ask_as_much_as_its_own_limits_let_in() {
    let of = |gib| Most::of(&Limits::for_memory(azlin_proto::units::ByteSize::gib(gib)));
    let small = of(1);
    assert_eq!(small.connections, 4096);
    assert_eq!(small.questions, 4 * 4096);
    assert_eq!(small.questions_of_one, 256);
    assert_eq!(of(1024).questions, QUESTIONS);
}
