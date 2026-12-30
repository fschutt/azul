use std::pin::Pin;

use super::super::{bind, serve, Peer, RpcHandler};
use super::*;

/// Answers every request with its body.
struct Echo;

impl RpcHandler for Echo {
    fn handle(
        &self,
        _: Peer,
        _: String,
        _: String,
        _: http::HeaderMap,
        body: Bytes,
    ) -> Pin<Box<dyn std::future::Future<Output = (StatusCode, Bytes)> + Send + '_>> {
        Box::pin(async move { (StatusCode::OK, body) })
    }
}

async fn echo() -> String {
    let listener = bind("127.0.0.1:0".parse().unwrap()).await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    tokio::spawn(serve(listener, None, Arc::new(Echo)));
    addr
}

fn request(body: &'static [u8]) -> Request<Full<Bytes>> {
    Request::builder()
        .method("POST")
        .uri("http://n2/echo")
        .body(Full::new(Bytes::from_static(body)))
        .unwrap()
}

/// More than any answer here has.
const ENOUGH: ByteSize = ByteSize::kib(64);

async fn ask(conns: &Conns, addr: &str) -> Result<(StatusCode, Bytes), ClusterError> {
    let by = Instant::now() + Duration::from_secs(10);
    conns.ask(2, addr, request(b"hello"), by, ENOUGH).await
}

/// Whoever asks says how long the answer may be. RED when a server that somebody took over can answer a small question
/// with a hundred megabytes, and each server that asks it keeps them in its memory.
#[tokio::test]
async fn an_answer_that_is_longer_than_agreed_is_not_read() {
    let addr = echo().await;
    let conns = Conns::new(None);
    let by = Instant::now() + Duration::from_secs(10);
    let ask = |most| conns.ask(2, &addr, request(b"hello"), by, ByteSize::new(most));
    assert_eq!(ask(5).await.unwrap().1, "hello");
    let long = ask(4).await;
    assert!(
        matches!(long, Err(ClusterError::Unreachable(_))),
        "{long:?}"
    );
}

fn line(sender: Opening, opened: Instant) -> Line {
    Line {
        addr: "10.0.0.2:7000".into(),
        id: None,
        opened,
        used: opened,
        sender,
    }
}

/// Which connections take the next request: one on its way or open to the same server, until shortly before the other end takes no more.
#[tokio::test]
async fn a_connection_is_used_while_it_leads_to_the_same_server_and_is_not_old() {
    let on_its_way = futures::future::pending().boxed().shared();
    let failed = futures::future::ready(Err(NoLine::NotListed(2)));
    let now = Instant::now();
    let good = line(on_its_way, now);
    let fit = |addr: &str, at: Instant| good.fit(addr, None, at);
    assert_eq!(fit("10.0.0.2:7000", now), Fit::Good);
    assert_eq!(fit("10.42.0.2:7000", now), Fit::Elsewhere);
    let other = super::super::net::id_of(&azlin_proto::keys::Seed::generate());
    assert_eq!(
        good.fit("10.0.0.2:7000", Some(other), now),
        Fit::Elsewhere,
        "the same address, another server"
    );
    assert!(TAKES < LIFE, "it ends before the other side stops taking");
    let second = Duration::from_secs(1);
    assert_eq!(fit("10.0.0.2:7000", now + TAKES - second), Fit::Good);
    assert_eq!(fit("10.0.0.2:7000", now + TAKES), Fit::Old);
    let failed = line(failed.boxed().shared(), now);
    assert_eq!(failed.fit("10.0.0.2:7000", None, now), Fit::Failed);
}

/// Many requests share one connection, and one that nobody has used for a while is closed when another server is asked.
#[tokio::test]
async fn requests_share_one_connection_and_an_idle_one_goes() {
    let addr = echo().await;
    let conns = Conns::new(None);
    let answers = tokio::join!(ask(&conns, &addr), ask(&conns, &addr), ask(&conns, &addr));
    for answer in [answers.0, answers.1, answers.2] {
        assert_eq!(answer.unwrap().1, "hello");
    }
    let opened = conns.lines().get(&2).unwrap().opened;
    ask(&conns, &addr).await.unwrap();
    assert_eq!(conns.lines().get(&2).unwrap().opened, opened);
    assert_eq!(conns.standing(2), PeerLink::Answers);
    conns.lines().get_mut(&2).unwrap().used = Instant::now() - IDLE;
    let other = conns.line(3, &addr).unwrap();
    assert!(other.sender.await.is_ok());
    let left: Vec<u64> = conns.lines().keys().copied().collect();
    assert_eq!(left, vec![3]);
}

/// The other end closed the connection: the next request opens a new one and is answered, it does not come back as a failure.
#[tokio::test]
async fn a_request_after_the_other_end_closed_goes_on_a_new_connection() {
    let addr = echo().await;
    let conns = Conns::new(None);
    ask(&conns, &addr).await.unwrap();
    // a connection whose other end is gone, in place of the good one
    let gone = {
        let listener = bind("127.0.0.1:0".parse().unwrap()).await.unwrap();
        let at = listener.local_addr().unwrap();
        let (near, far) = tokio::join!(TcpStream::connect(at), listener.accept());
        let sender = speak(near.unwrap(), "gone").await.unwrap();
        drop(far);
        sender
    };
    while !gone.is_closed() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let before = {
        let mut lines = conns.lines();
        let line = lines.get_mut(&2).unwrap();
        line.sender = futures::future::ready(Ok(gone)).boxed().shared();
        line.opened
    };
    assert_eq!(ask(&conns, &addr).await.unwrap().1, "hello");
    assert_ne!(conns.lines().get(&2).unwrap().opened, before);
}

/// A request with less time than a connection needs ends as "not sent", and the connection opens all the same.
#[tokio::test]
async fn a_request_out_of_time_does_not_end_the_connection_that_is_opening() {
    let addr = echo().await;
    let conns = Conns::new(None);
    // The time ended a second ago. A timer rounds up to the next millisecond, so with `now` the connection and the request can still get through in time.
    let ended = Instant::now() - Duration::from_secs(1);
    let late = conns.ask(2, &addr, request(b"hello"), ended, ENOUGH).await;
    assert!(matches!(late, Err(ClusterError::Unsent(_))), "{late:?}");
    let opened = conns.lines().get(&2).unwrap().opened;
    assert_eq!(ask(&conns, &addr).await.unwrap().1, "hello");
    assert_eq!(
        conns.lines().get(&2).unwrap().opened,
        opened,
        "the one that was on its way"
    );
    assert_eq!(conns.standing(2), PeerLink::Answers);
}

/// The standing follows the requests: three without an answer in a row, and three answers to come back.
#[test]
fn a_server_is_silent_after_three_requests_without_an_answer() {
    let standings = Standings {
        of: Mutex::default(),
        since: Instant::now(),
    };
    let missed = || Err(Failed::NoAnswer(Fault::Late));
    assert_eq!(standings.of(2), PeerLink::NotAsked);
    // one that never answered: its connection is of no use after the third miss
    for silent in [false, false, true] {
        assert_eq!(is_silent(&standings.note(4, missed())), silent);
        assert_eq!(standings.of(4), PeerLink::NeverAnswered);
    }
    assert!(!is_silent(&standings.note(2, Ok(()))));
    assert_eq!(standings.of(2), PeerLink::Answers);
    for (silent, link) in [
        (false, PeerLink::Doubtful),
        (false, PeerLink::Doubtful),
        (true, PeerLink::Silent),
    ] {
        assert_eq!(is_silent(&standings.note(2, missed())), silent);
        assert_eq!(standings.of(2), link);
    }
    for link in [PeerLink::Returning, PeerLink::Returning, PeerLink::Answers] {
        assert!(!is_silent(&standings.note(2, Ok(()))));
        assert_eq!(standings.of(2), link);
    }
    assert_eq!(
        standings.of(3),
        PeerLink::NotAsked,
        "and says nothing of another"
    );
    standings.forget(2);
    assert_eq!(standings.of(2), PeerLink::NotAsked);
}

/// Which servers are called: one that the list names with an id of its own. Why another one is not has a name for each case, and a list
/// that was not read yet takes nobody out.
#[test]
fn a_server_that_the_list_does_not_name_clearly_is_not_called() {
    use super::super::net::id_of;
    use azlin_proto::keys::Seed;
    let seeds = [Seed::generate(), Seed::generate(), Seed::generate()];
    let ids = [&seeds[0], &seeds[1], &seeds[2]].map(id_of);
    let net = Net::new(&seeds[0]).unwrap();
    let conns = Conns::new(Some(net.clone()));
    let why = |node: u64| conns.line(node, "10.0.0.2:7000").err();
    // drop: only that it is noted counts here
    let _ = conns.standings.note(2, Ok(()));
    assert!(matches!(why(2), Some(NoLine::ListNotRead(2))));
    assert_eq!(conns.standing(2), PeerLink::NotKnown);
    let list = |nodes: &[(u64, Id)]| net.nodes().set(nodes.to_vec(), Default::default());
    list(&[(1, ids[0]), (2, ids[1]), (3, ids[2]), (4, ids[2])]);
    assert_eq!(conns.standing(2), PeerLink::Answers, "it was not forgotten");
    assert!(matches!(why(1), Some(NoLine::Itself(1))));
    assert!(matches!(why(3), Some(NoLine::Unclear(3))));
    assert!(matches!(why(9), Some(NoLine::NotListed(9))));
    assert_eq!(conns.standing(3), PeerLink::NotListed);
    list(&[(1, ids[0])]);
    assert!(matches!(why(2), Some(NoLine::NotListed(2))));
    list(&[(1, ids[0]), (2, ids[1])]);
    assert_eq!(
        conns.standing(2),
        PeerLink::NotAsked,
        "taken out and put back: it starts anew"
    );
}
