use std::{
    net::TcpListener,
    sync::atomic::{AtomicBool, Ordering},
    thread,
};

use rustls::{crypto::CryptoProvider, ClientConfig, HandshakeKind};

use super::*;
use crate::{
    help::{id, keys, me, me_with},
    me::AnyKey,
    proof::{Claim, Part},
};

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(20)
}

/// Two ends of one connection.
fn wire() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let caller = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    (caller, listener.accept().unwrap().0)
}

/// `caller` calls `wanted`, and `answerer` is there.
fn meet(caller: &Me, wanted: &Id, answerer: &Me) -> (io::Result<Link>, io::Result<Link>) {
    let (one, two) = wire();
    thread::scope(|threads| {
        let answered = threads.spawn(|| answer(answerer, two, Vec::new(), soon()));
        (call(caller, one, "main", wanted, soon()), answered.join().unwrap())
    })
}

fn linked() -> (Link, Link) {
    let (a, b) = (me(), me());
    let (one, two) = meet(&a, b.id(), &b);
    (one.unwrap(), two.unwrap())
}

fn error<T: std::fmt::Debug>(result: io::Result<T>) -> io::Error {
    result.unwrap_err()
}

#[test]
fn two_servers_talk_and_each_knows_the_other() {
    let (a, b) = (me(), me());
    let (one, two) = meet(&a, b.id(), &b);
    let (mut one, mut two) = (one.unwrap(), two.unwrap());
    assert_eq!((one.peer(), two.peer()), (b.id(), a.id()));
    assert_eq!((one.network(), two.network()), ("main", "main"));
    assert!(!one.is_stale());
    let large = vec![9u8; MOST_RECORD];
    thread::scope(|threads| {
        threads.spawn(|| {
            for _ in 0..3 {
                assert_eq!(two.question(soon()).unwrap(), b"how are you");
                two.send(Kind::Reply, b"well", soon()).unwrap();
                two.send(Kind::Data, &large, soon()).unwrap();
                two.send(Kind::End, b"bye", soon()).unwrap();
            }
        });
        for _ in 0..3 {
            let answer = one.ask(b"how are you", MOST_RECORD, soon()).unwrap();
            assert_eq!(answer, Answer { first: b"well".to_vec(), body: large.clone(), end: b"bye".to_vec() });
            assert!(!one.is_stale());
        }
    });
}

#[test]
fn every_link_has_a_handshake_of_its_own() {
    let (a, b) = (me(), me());
    for _ in 0..2 {
        let (one, two) = meet(&a, b.id(), &b);
        assert_eq!([one, two].map(|link| link.unwrap().open.tls.handshake_kind()), [Some(HandshakeKind::Full); 2]);
    }
}

#[test]
fn what_was_read_before_the_link_began_counts() {
    let (a, b) = (me(), me());
    let (one, mut two) = wire();
    thread::scope(|threads| {
        let called = threads.spawn(|| call(&a, one, "main", b.id(), soon()));
        let mut held = vec![0u8; 100];
        two.read_exact(&mut held).unwrap();
        assert_eq!(held[0], 0x16, "by this byte a listener knows a link");
        assert!(answer(&b, two, held, soon()).is_ok());
        assert!(called.join().unwrap().is_ok());
    });
}

/// A proof with a wrong signature: a stranger is refused before it is checked, a member after.
#[test]
fn a_stranger_is_refused_before_his_signature_is_looked_at() {
    for is_member in [false, true] {
        let (a, b) = (me(), me_with(Arc::new(move |_, _| is_member)));
        let (one, two) = wire();
        thread::scope(|threads| {
            let answered = threads.spawn(|| answer(&b, two, Vec::new(), soon()));
            let tls = ClientConnection::new(Arc::clone(&a.calls), ServerName::try_from("b").unwrap()).unwrap();
            let mut open = Unproven::open(tls.into(), one, Vec::new(), soon()).unwrap();
            let mut proof = a.call("main", b.id(), &open.exporter().unwrap()).unwrap();
            *proof.last_mut().unwrap() ^= 1;
            open.send(PROOF, &proof).unwrap();
            let refusal = error(answered.join().unwrap());
            assert_eq!(refusal.kind(), io::ErrorKind::PermissionDenied);
            let word = if is_member { "does not hold" } else { "no other server" };
            assert!(refusal.to_string().contains(word), "{refusal}");
        });
    }
    // Nobody is called that is no member either.
    let (a, b) = (me_with(Arc::new(|_, _| false)), me());
    assert_eq!(error(call(&a, wire().0, "main", b.id(), soon())).kind(), io::ErrorKind::PermissionDenied);
}

/// The one that is there is a member, and it answers a proof that was not meant for it.
#[test]
fn another_server_at_the_address_is_refused_before_a_question() {
    let (a, other) = (me(), me());
    let (one, two) = wire();
    thread::scope(|threads| {
        let called = threads.spawn(|| call(&a, one, "main", &id(9), soon()));
        let tls = ServerConnection::new(Arc::clone(&other.answers)).unwrap();
        let mut open = Unproven::open(tls.into(), two, Vec::new(), soon()).unwrap();
        assert_eq!(Claim::read(&open.proof().unwrap()).unwrap().id, *a.id());
        let proof = other.prove(Part::Answerer, "main", a.id(), &open.exporter().unwrap()).unwrap();
        open.send(PROOF, &proof).unwrap();
        assert_eq!(error(called.join().unwrap()).kind(), io::ErrorKind::PermissionDenied);
    });
    // An honest one does not even answer: the proof is for somebody else.
    let (one, two) = meet(&a, &id(9), &other);
    assert_eq!(error(two).kind(), io::ErrorKind::PermissionDenied);
    assert!(one.is_err());
    assert_eq!(error(call(&a, wire().0, "main", a.id(), soon())).kind(), io::ErrorKind::PermissionDenied);
}

/// Somebody in the middle who ends the TLS on both sides and passes both proofs on.
#[test]
fn a_proof_that_is_passed_on_opens_nothing() {
    let (a, b, middle) = (me(), me(), me());
    let ((from_a, to_middle), (from_middle, to_b)) = (wire(), wire());
    thread::scope(|threads| {
        let called = threads.spawn(|| call(&a, from_a, "main", b.id(), soon()));
        let answered = threads.spawn(|| answer(&b, to_b, Vec::new(), soon()));
        let near = ServerConnection::new(Arc::clone(&middle.answers)).unwrap();
        let mut near = Unproven::open(near.into(), to_middle, Vec::new(), soon()).unwrap();
        let far = ClientConnection::new(Arc::clone(&middle.calls), ServerName::try_from("b").unwrap()).unwrap();
        let mut far = Unproven::open(far.into(), from_middle, Vec::new(), soon()).unwrap();
        let proof = near.proof().unwrap();
        assert_eq!(Claim::read(&proof).unwrap().id, *a.id());
        far.send(PROOF, &proof).unwrap();
        assert_eq!(error(answered.join().unwrap()).kind(), io::ErrorKind::PermissionDenied);
        // B says nothing now; the middle tries a proof of B that was made for the other connection.
        let theirs = b.prove(Part::Answerer, "main", a.id(), &far.exporter().unwrap()).unwrap();
        near.send(PROOF, &theirs).unwrap();
        assert_eq!(error(called.join().unwrap()).kind(), io::ErrorKind::PermissionDenied);
    });
}

/// It gets no answer any more, no rest of an answer, and is told nothing.
#[test]
fn a_server_that_was_taken_out_is_silent_and_deaf_on_the_link_it_has_open() {
    static IN: AtomicBool = AtomicBool::new(true);
    let (a, b) = (me(), me_with(Arc::new(|_, _| IN.load(Ordering::SeqCst))));
    let open = || {
        IN.store(true, Ordering::SeqCst);
        let (one, two) = meet(&a, b.id(), &b);
        (one.unwrap(), two.unwrap())
    };
    let (mut one, mut two) = open();
    one.send(Kind::Ask, b"first", soon()).unwrap();
    assert_eq!(two.question(soon()).unwrap(), b"first");
    two.send(Kind::Reply, b"half of", soon()).unwrap();
    IN.store(false, Ordering::SeqCst);
    assert_eq!(error(two.send(Kind::Data, b"an answer", soon())).kind(), io::ErrorKind::PermissionDenied);

    let (mut one, mut two) = open();
    one.send(Kind::Ask, b"second", soon()).unwrap();
    IN.store(false, Ordering::SeqCst);
    assert_eq!(error(two.question(soon())).kind(), io::ErrorKind::PermissionDenied);

    // And the other way round: B calls, and A was taken out of B's list.
    IN.store(true, Ordering::SeqCst);
    let (from_b, to_a) = meet(&b, a.id(), &a);
    let (mut from_b, mut to_a) = (from_b.unwrap(), to_a.unwrap());
    IN.store(false, Ordering::SeqCst);
    assert_eq!(error(from_b.send(Kind::Ask, b"a secret", soon())).kind(), io::ErrorKind::PermissionDenied);
    assert!(to_a.question(Instant::now() + Duration::from_millis(200)).is_err());
}

#[test]
fn an_old_link_takes_no_question_and_ends_the_one_that_runs() {
    let (mut one, mut two) = linked();
    assert!(!one.is_due());
    one.grow_old(LIFE - Duration::from_secs(61));
    assert!(!one.is_due());
    one.grow_old(Duration::from_secs(1));
    assert!(one.is_due());
    one.send(Kind::Ask, b"in time", soon()).unwrap();
    two.question(soon()).unwrap();
    two.grow_old(LIFE);
    two.reply(b"ok", b"", b"", soon()).unwrap();
    assert_eq!(one.receive(soon()).unwrap().0, Kind::Reply);
    one.send(Kind::Ask, b"late", soon()).unwrap();
    assert_eq!(error(two.question(soon())).kind(), io::ErrorKind::TimedOut);
    one.grow_old(LIFE);
    assert_eq!(error(one.send(Kind::Ask, b"late", soon())).kind(), io::ErrorKind::TimedOut);
}

#[test]
fn a_link_that_the_other_side_left_or_spoke_on_is_stale() {
    let until_stale = |link: &mut Link| {
        let end = soon();
        while !link.is_stale() {
            assert!(Instant::now() < end, "the link stayed good");
            thread::sleep(Duration::from_millis(5));
        }
    };
    let (mut one, two) = linked();
    drop(two);
    until_stale(&mut one);
    let (mut one, mut two) = linked();
    two.send(Kind::Data, b"nobody asked", soon()).unwrap();
    until_stale(&mut one);
}

/// The answer comes when nobody waits for it any more: it must not become the answer to the next question.
#[test]
fn a_link_with_a_late_answer_is_not_used_again() {
    let (mut one, mut two) = linked();
    assert_eq!(error(one.ask(b"first", 10, Instant::now() + Duration::from_millis(100))).kind(), io::ErrorKind::TimedOut);
    assert!(one.is_stale(), "at once, not only when the answer comes");
    two.question(soon()).unwrap();
    two.reply(b"the first answer", b"", b"", soon()).unwrap();
    assert_eq!(error(one.ask(b"second", 10, soon())).kind(), io::ErrorKind::NotConnected);
}

#[test]
fn a_silent_or_slow_other_side_ends_at_the_deadline() {
    let b = me();
    for slow in [false, true] {
        let (mut one, two) = wire();
        thread::scope(|threads| {
            threads.spawn(move || {
                // The head of a TLS record that never comes whole, one byte at a time.
                for byte in [0x16, 0x03, 0x01, 0x40, 0x00].into_iter().chain([0; 200]) {
                    if slow && one.write_all(&[byte]).is_err() {
                        return;
                    }
                    thread::sleep(Duration::from_millis(10));
                }
            });
            let start = Instant::now();
            let ended = answer(&b, two, Vec::new(), start + Duration::from_millis(300));
            assert_eq!(error(ended).kind(), io::ErrorKind::TimedOut);
            assert!(start.elapsed() < Duration::from_millis(1500), "{:?}", start.elapsed());
        });
    }
    let (mut one, _two) = linked();
    assert_eq!(error(one.receive(Instant::now() + Duration::from_millis(50))).kind(), io::ErrorKind::TimedOut);
    // One that takes nothing.
    let (mut one, _two) = linked();
    let (piece, end) = (vec![0u8; MOST_RECORD], Instant::now() + Duration::from_secs(1));
    let mut sent = Ok(());
    while sent.is_ok() {
        assert!(Instant::now() < end + Duration::from_secs(5), "it takes more than any buffer has");
        sent = one.send(Kind::Data, &piece, end);
    }
    assert_eq!(error(sent).kind(), io::ErrorKind::TimedOut);
}

#[test]
fn a_record_that_is_too_long_or_of_no_kind_is_refused() {
    let (mut one, _two) = linked();
    assert_eq!(error(one.send(Kind::Data, &vec![0; MOST_RECORD + 1], soon())).kind(), io::ErrorKind::InvalidData);
    let sent_by_hand = |bytes: &[u8]| {
        let (mut one, mut two) = linked();
        one.open.wire.deadline = soon();
        one.open.inside(|tls| tls.write_all(bytes).and_then(|()| tls.flush())).unwrap();
        error(two.receive(soon())).kind()
    };
    assert_eq!(sent_by_hand(&[3, 0xff, 0xff, 0xff, 0xff]), io::ErrorKind::InvalidData);
    assert_eq!(sent_by_hand(&[PROOF, 0, 0, 0, 1, 7]), io::ErrorKind::InvalidData, "a proof once more");
    assert_eq!(sent_by_hand(&[9, 0, 0, 0, 0]), io::ErrorKind::InvalidData);
}

/// A caller without hybrid key exchange, and one that speaks another protocol: neither gets as far as a proof.
#[test]
fn tls_without_hybrid_keys_or_for_something_else_is_no_link() {
    let b = me_with(Arc::new(|_, _| panic!("a proof was read")));
    let config = |provider: CryptoProvider, protocol: &[u8]| {
        let provider = Arc::new(provider);
        let mut config = ClientConfig::builder_with_provider(Arc::clone(&provider)).with_protocol_versions(&[&rustls::version::TLS13]).unwrap().dangerous().with_custom_certificate_verifier(Arc::new(AnyKey(provider))).with_no_client_auth();
        config.alpn_protocols = if protocol.is_empty() { Vec::new() } else { vec![protocol.to_vec()] };
        Arc::new(config)
    };
    let opens = |config: Arc<ClientConfig>| {
        let (one, two) = wire();
        thread::scope(|threads| {
            threads.spawn(|| {
                let tls = ClientConnection::new(config, ServerName::try_from("b").unwrap()).unwrap();
                // Open until the other side ends it.
                if let Ok(mut open) = Unproven::open(tls.into(), one, Vec::new(), soon()) {
                    assert!(open.receive(1).is_err());
                }
            });
            // `UnexpectedEof` would say that the handshake was good and the caller went away.
            error(answer(&b, two, Vec::new(), Instant::now() + Duration::from_secs(5))).kind()
        })
    };
    assert_eq!(opens(config(rustls_rustcrypto::provider(), PROTOCOL)), io::ErrorKind::InvalidData);
    assert_eq!(opens(config(azlin_tls::strict_provider(), b"h2")), io::ErrorKind::InvalidData);
    assert_eq!(opens(config(azlin_tls::strict_provider(), b"")), io::ErrorKind::InvalidData);
    assert!(Me::new(keys().1, Arc::new(rustls_rustcrypto::provider()), Arc::new(|_, _| true)).is_err());
}
