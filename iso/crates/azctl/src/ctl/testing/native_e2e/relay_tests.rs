//! The relay between a client and a node, with two sockets of this computer in their places: what it lets
//! pass, what it counts, and that a node that was gone is reached again at the same port.

use super::*;

const SOON: Duration = Duration::from_secs(10);
/// How long a datagram that must not come is waited for.
const NEVER: Duration = Duration::from_millis(200);

/// A socket in the place of a client or a node.
async fn end() -> UdpSocket {
    UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap()
}

/// The next datagram at `socket` and who sent it; none when it does not come.
async fn next(socket: &UdpSocket, limit: Duration) -> Option<(Vec<u8>, SocketAddr)> {
    let mut bytes = vec![0u8; 2048];
    let (n, from) = tokio::time::timeout(limit, socket.recv_from(&mut bytes))
        .await
        .ok()?
        .unwrap();
    bytes.truncate(n);
    Some((bytes, from))
}

#[tokio::test]
async fn each_client_gets_its_own_answers_and_the_bytes_are_counted() {
    let node = end().await;
    let relay = Relay::start(node.local_addr().unwrap()).unwrap();
    let (ada, ben) = (end().await, end().await);
    ada.send_to(b"from ada", relay.address()).await.unwrap();
    let (question, ada_at) = next(&node, SOON).await.unwrap();
    assert_eq!(question, b"from ada");
    ben.send_to(b"ben", relay.address()).await.unwrap();
    let (_, ben_at) = next(&node, SOON).await.unwrap();
    assert_ne!(ada_at, ben_at, "the node cannot tell them apart");
    node.send_to(b"to ben", ben_at).await.unwrap();
    node.send_to(b"to ada!", ada_at).await.unwrap();
    assert_eq!(next(&ada, SOON).await.unwrap().0, b"to ada!");
    assert_eq!(next(&ben, SOON).await.unwrap().0, b"to ben");
    let passed = relay.passed();
    assert_eq!((passed.to_node, passed.to_client), (8 + 3, 6 + 7));
}

#[tokio::test]
async fn after_the_limit_no_question_passes_and_answers_still_do() {
    let node = end().await;
    let relay = Relay::start(node.local_addr().unwrap()).unwrap();
    let client = end().await;
    relay.let_pass(Passes::QuestionsUpTo(250));
    for _ in 0..3 {
        client.send_to(&[7; 100], relay.address()).await.unwrap();
    }
    let cut = |passed: &Passed| passed.questions_dropped > 0;
    let passed = relay.wait_until("the cut", SOON, cut).await.unwrap();
    assert_eq!((passed.to_node, passed.questions_dropped), (200, 1));
    let (_, client_at) = next(&node, SOON).await.unwrap();
    assert!(next(&node, SOON).await.is_some());
    assert!(next(&node, NEVER).await.is_none(), "the third was dropped");
    node.send_to(b"ok", client_at).await.unwrap();
    assert_eq!(next(&client, SOON).await.unwrap().0, b"ok");
    relay.let_pass(Passes::All);
    client.send_to(b"again", relay.address()).await.unwrap();
    assert_eq!(next(&node, SOON).await.unwrap().0, b"again");
}

#[tokio::test]
async fn an_answer_that_is_held_back_never_comes_and_the_question_does() {
    let node = end().await;
    let relay = Relay::start(node.local_addr().unwrap()).unwrap();
    let client = end().await;
    relay.let_pass(Passes::NoAnswers);
    client.send_to(b"commit", relay.address()).await.unwrap();
    let (question, client_at) = next(&node, SOON).await.unwrap();
    assert_eq!(question, b"commit");
    node.send_to(b"done", client_at).await.unwrap();
    let held = |passed: &Passed| passed.answers_dropped > 0;
    relay.wait_until("the answer", SOON, held).await.unwrap();
    relay.let_pass(Passes::All);
    assert!(next(&client, NEVER).await.is_none(), "it was kept and sent");
    assert_eq!(relay.passed().to_client, 0);
}

#[tokio::test]
async fn a_node_that_was_gone_is_reached_again_at_its_port() {
    let node = end().await;
    let at = node.local_addr().unwrap();
    let relay = Relay::start(at).unwrap();
    let client = end().await;
    client.send_to(b"1", relay.address()).await.unwrap();
    assert!(next(&node, SOON).await.is_some());
    drop(node);
    for _ in 0..3 {
        client.send_to(b"2", relay.address()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let node = UdpSocket::bind(at).await.unwrap();
    client.send_to(b"3", relay.address()).await.unwrap();
    let (question, client_at) = next(&node, SOON).await.unwrap();
    assert_eq!(question, b"3");
    node.send_to(b"back", client_at).await.unwrap();
    assert_eq!(next(&client, SOON).await.unwrap().0, b"back");
}

#[tokio::test]
async fn a_front_stays_and_a_new_relay_behind_it_passes_on_only_what_comes_after_it() {
    let (node, client) = (end().await, end().await);
    let at = node.local_addr().unwrap();
    let front = Front::open().unwrap();
    for early in [&b"nobody is there"[..], b"nobody is there again"] {
        client.send_to(early, front.address()).await.unwrap();
        let arrived = async {
            while front.socket.peek_from(&mut [0; 64]).is_err() {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        };
        tokio::time::timeout(SOON, arrived).await.unwrap();
        let relay = Relay::behind(&front, at).unwrap();
        assert_eq!(relay.address(), front.address());
        client.send_to(b"now", relay.address()).await.unwrap();
        let (question, client_at) = next(&node, SOON).await.unwrap();
        assert_eq!(question, b"now");
        assert_eq!(relay.passed().to_node, 3, "the early one was counted");
        node.send_to(b"yes", client_at).await.unwrap();
        assert_eq!(
            next(&client, SOON).await.unwrap(),
            (b"yes".to_vec(), front.address())
        );
    }
}
