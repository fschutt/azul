use std::{
    net::TcpListener,
    sync::atomic::{AtomicBool, Ordering},
    thread,
};

use azul_crypto::sig::SigningKeys;
use rustls::{crypto::CryptoProvider, ClientConfig, HandshakeKind};

use super::*;
use crate::{
    help::{id, keys, me, me_of, me_with, member_if, place, KIND},
    me::{AnyKey, Member, Members, NoMe},
    proof::{Claim, NoProof, Part},
    NetworkKind, SUITE,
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
fn meet(caller: &Me, wanted: &Id, answerer: &Me) -> (Result<Link, Fault>, Result<Link, Fault>) {
    let (one, two) = wire();
    thread::scope(|threads| {
        let answered = threads.spawn(|| answer(answerer, place(), two, Vec::new()));
        (call(caller, one, "main", wanted, soon()), answered.join().unwrap())
    })
}

fn linked() -> (Link, Link) {
    let (a, b) = (me(), me());
    let (one, two) = meet(&a, b.id(), &b);
    (one.unwrap(), two.unwrap())
}

fn fault<T: std::fmt::Debug>(result: Result<T, Fault>) -> Fault {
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
            assert_eq!(answer, Reply { first: b"well".to_vec(), body: large.clone(), end: b"bye".to_vec() });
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
        assert!(answer(&b, place(), two, held).is_ok());
        assert!(called.join().unwrap().is_ok());
    });
}

/// A proof with a wrong signature: a stranger is refused before it is checked, a member after.
#[test]
fn a_stranger_is_refused_before_his_signature_is_looked_at() {
    for is_in in [Member::No, Member::NotKnown, Member::Yes] {
        let (a, b) = (me(), me_with(move |_, _| is_in));
        let (one, two) = wire();
        thread::scope(|threads| {
            let answered = threads.spawn(|| answer(&b, place(), two, Vec::new()));
            let tls = ClientConnection::new(Arc::clone(&a.calls), ServerName::try_from("b").unwrap()).unwrap();
            let mut open = Unproven::open(tls.into(), one, Vec::new(), soon()).unwrap();
            let mut proof = a.call("main", b.id(), &open.exporter().unwrap()).unwrap();
            *proof.last_mut().unwrap() ^= 1;
            open.send(PROOF, &proof).unwrap();
            match fault(answered.join().unwrap()) {
                Fault::NoProof(NoProof::NotSigned) => assert_eq!(is_in, Member::Yes),
                Fault::NotMember => assert_eq!(is_in, Member::No),
                Fault::MemberNotKnown => assert_eq!(is_in, Member::NotKnown),
                other => panic!("{other}"),
            }
        });
    }
    // Nobody is called that is no member either.
    let (a, b) = (me_with(|_, _| Member::No), me());
    assert!(matches!(call(&a, wire().0, "main", b.id(), soon()), Err(Fault::NotMember)));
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
        assert!(matches!(called.join().unwrap(), Err(Fault::OtherServer)));
    });
    // An honest one does not even answer: the proof is for somebody else.
    let (one, two) = meet(&a, &id(9), &other);
    assert!(matches!(two, Err(Fault::NoProof(NoProof::NotSigned))));
    assert!(matches!(one, Err(Fault::TurnedAway)), "{one:?}");
    assert!(matches!(call(&a, wire().0, "main", a.id(), soon()), Err(Fault::NotMember)));
}

/// The two networks have the same name, the servers have the same keys in both, and every server is a member for the other: only the kind keeps them apart.
#[test]
fn a_server_of_one_kind_of_network_gets_no_link_to_one_of_another_kind() {
    let [a, b] = [(); 2].map(|()| keys().1);
    let of = |kind, keys: &SigningKeys| me_of(kind, SigningKeys::from_bytes(SUITE, &keys.to_bytes()).unwrap(), |_, _| Member::Yes);
    for one in NetworkKind::ALL {
        for other in NetworkKind::ALL {
            let (caller, answerer) = (of(one, &a), of(other, &b));
            let (called, answered) = meet(&caller, answerer.id(), &answerer);
            if one == other {
                assert!(called.is_ok() && answered.is_ok(), "{one}");
            } else {
                assert!(matches!(answered, Err(Fault::NoProof(NoProof::OtherKind(kind))) if kind == one), "{one} calls {other}");
                assert!(matches!(called, Err(Fault::TurnedAway)), "{one} calls {other}");
            }
        }
    }
}

/// The answerer lets the caller in and is of another kind: the caller sees it and asks nothing.
#[test]
fn a_caller_takes_no_answer_from_a_server_of_another_kind_of_network() {
    let a = me();
    let other = me_of(NetworkKind::Ci, keys().1, |_, _| Member::Yes);
    let (one, two) = wire();
    thread::scope(|threads| {
        let called = threads.spawn(|| call(&a, one, "main", other.id(), soon()));
        let tls = ServerConnection::new(Arc::clone(&other.answers)).unwrap();
        let mut open = Unproven::open(tls.into(), two, Vec::new(), soon()).unwrap();
        assert_eq!(Claim::read(&open.proof().unwrap()).unwrap().kind, KIND);
        let proof = other.prove(Part::Answerer, "main", a.id(), &open.exporter().unwrap()).unwrap();
        open.send(PROOF, &proof).unwrap();
        assert!(matches!(called.join().unwrap(), Err(Fault::NoProof(NoProof::OtherKind(NetworkKind::Ci)))));
    });
}

/// Somebody in the middle who ends the TLS on both sides and passes both proofs on.
#[test]
fn a_proof_that_is_passed_on_opens_nothing() {
    let (a, b, middle) = (me(), me(), me());
    let ((from_a, to_middle), (from_middle, to_b)) = (wire(), wire());
    thread::scope(|threads| {
        let called = threads.spawn(|| call(&a, from_a, "main", b.id(), soon()));
        let answered = threads.spawn(|| answer(&b, place(), to_b, Vec::new()));
        let near = ServerConnection::new(Arc::clone(&middle.answers)).unwrap();
        let mut near = Unproven::open(near.into(), to_middle, Vec::new(), soon()).unwrap();
        let far = ClientConnection::new(Arc::clone(&middle.calls), ServerName::try_from("b").unwrap()).unwrap();
        let mut far = Unproven::open(far.into(), from_middle, Vec::new(), soon()).unwrap();
        let proof = near.proof().unwrap();
        assert_eq!(Claim::read(&proof).unwrap().id, *a.id());
        far.send(PROOF, &proof).unwrap();
        assert!(matches!(answered.join().unwrap(), Err(Fault::NoProof(NoProof::NotSigned))));
        // B says nothing now; the middle tries a proof of B that was made for the other connection.
        let theirs = b.prove(Part::Answerer, "main", a.id(), &far.exporter().unwrap()).unwrap();
        near.send(PROOF, &theirs).unwrap();
        assert!(matches!(called.join().unwrap(), Err(Fault::NoProof(NoProof::NotSigned))));
    });
}

/// It gets no answer any more, no rest of an answer, and is told nothing.
#[test]
fn a_server_that_was_taken_out_is_silent_and_deaf_on_the_link_it_has_open() {
    static IN: AtomicBool = AtomicBool::new(true);
    let (a, b) = (me(), me_with(|_, _| member_if(IN.load(Ordering::SeqCst))));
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
    assert!(matches!(two.send(Kind::Data, b"an answer", soon()), Err(Fault::NotMember)));

    let (mut one, mut two) = open();
    one.send(Kind::Ask, b"second", soon()).unwrap();
    IN.store(false, Ordering::SeqCst);
    assert!(matches!(two.question(soon()), Err(Fault::NotMember)));

    // And the other way round: B calls, and A was taken out of B's list.
    IN.store(true, Ordering::SeqCst);
    let (from_b, to_a) = meet(&b, a.id(), &a);
    let (mut from_b, mut to_a) = (from_b.unwrap(), to_a.unwrap());
    IN.store(false, Ordering::SeqCst);
    assert!(matches!(from_b.send(Kind::Ask, b"a secret", soon()), Err(Fault::NotMember)));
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
    assert!(matches!(two.question(soon()), Err(Fault::TooOld)));
    one.grow_old(LIFE);
    assert!(matches!(one.send(Kind::Ask, b"late", soon()), Err(Fault::TooOld)));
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
    assert!(matches!(one.ask(b"first", 10, Instant::now() + Duration::from_millis(100)), Err(Fault::Late)));
    assert!(one.is_stale(), "at once, not only when the answer comes");
    two.question(soon()).unwrap();
    two.reply(b"the first answer", b"", b"", soon()).unwrap();
    // The second question does not even go out: the answer to it would be the one to the first.
    assert!(matches!(one.send(Kind::Ask, b"second", soon()), Err(Fault::Broken)));
    assert!(matches!(two.question(Instant::now() + Duration::from_millis(100)), Err(Fault::Late)));
    assert!(matches!(one.ask(b"second", 10, soon()), Err(Fault::Broken)));
}

#[test]
fn a_silent_or_slow_other_side_ends_at_the_deadline() {
    let b = me();
    for slow in [false, true] {
        let (mut one, two) = wire();
        let (ended_too, ends) = std::sync::mpsc::channel::<()>();
        thread::scope(|threads| {
            threads.spawn(move || {
                // The head of a TLS record that never comes whole, one byte at a time, for two minutes at most.
                for byte in [0x16, 0x03, 0x01, 0x40, 0x00].into_iter().chain([0; 12_000]) {
                    if slow && one.write_all(&[byte]).is_err() {
                        return;
                    }
                    if ends.recv_timeout(Duration::from_millis(10)) != Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                        return;
                    }
                }
            });
            let start = Instant::now();
            let ended = answer(&b, place().until(start + Duration::from_millis(300)), two, Vec::new());
            assert!(matches!(ended, Err(Fault::Late)), "{ended:?}");
            assert!(start.elapsed() < Duration::from_secs(60), "{:?}", start.elapsed());
            drop(ended_too);
        });
    }
    let (mut one, _two) = linked();
    assert!(matches!(one.receive(Instant::now() + Duration::from_millis(50)), Err(Fault::Late)));
    // One that takes nothing.
    let (mut one, _two) = linked();
    let (piece, end) = (vec![0u8; MOST_RECORD], Instant::now() + Duration::from_secs(1));
    let mut sent = Ok(());
    while sent.is_ok() {
        assert!(Instant::now() < end + Duration::from_secs(5), "it takes more than any buffer has");
        sent = one.send(Kind::Data, &piece, end);
    }
    assert!(matches!(sent, Err(Fault::Late)), "{sent:?}");
}

#[test]
fn a_record_that_is_too_long_or_of_no_kind_is_refused() {
    let (mut one, _two) = linked();
    assert!(matches!(one.send(Kind::Data, &vec![0; MOST_RECORD + 1], soon()), Err(Fault::Odd(Odd::LongRecord))));
    let sent_by_hand = |bytes: &[u8]| {
        let (mut one, mut two) = linked();
        one.open.wire.deadline = soon();
        one.open.inside(|tls| Ok(tls.write_all(bytes).and_then(|()| tls.flush())?)).unwrap();
        fault(two.receive(soon()))
    };
    assert!(matches!(sent_by_hand(&[3, 0xff, 0xff, 0xff, 0xff]), Fault::Odd(Odd::LongRecord)));
    assert!(matches!(sent_by_hand(&[PROOF, 0, 0, 0, 1, 7]), Fault::Odd(Odd::Kind)), "a proof once more");
    assert!(matches!(sent_by_hand(&[9, 0, 0, 0, 0]), Fault::Odd(Odd::Kind)));
}

/// A caller without hybrid key exchange, and one that speaks another protocol: neither gets as far as a proof.
#[test]
fn tls_without_hybrid_keys_or_for_something_else_is_no_link() {
    let b = me_with(|_, _| panic!("a proof was read"));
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
            // `Fault::Closed` would say that the handshake was good and the caller went away.
            fault(answer(&b, place().until(Instant::now() + Duration::from_secs(5)), two, Vec::new()))
        })
    };
    assert!(matches!(opens(config(rustls_rustcrypto::provider(), PROTOCOL)), Fault::Tls(_)));
    assert!(matches!(opens(config(azlin_tls::strict_provider(), b"h2")), Fault::OtherVersion));
    assert!(matches!(opens(config(azlin_tls::strict_provider(), b"")), Fault::OtherVersion));
    assert!(Me::new(keys().1, Arc::new(rustls_rustcrypto::provider()), Members::new(KIND, |_, _| Member::Yes)).is_err_and(|why| why == NoMe::NotHybrid));
}
