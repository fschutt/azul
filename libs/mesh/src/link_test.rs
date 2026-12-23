use std::{net::TcpListener, thread};

use super::*;
use crate::help::{id, keys};

fn me() -> Me {
    Me::new(keys().1, Arc::new(azlin_tls::strict_provider())).unwrap()
}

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
fn meet(caller: &Me, wanted: &Id, answerer: &Me, admits: &(dyn Fn(&str, &Id) -> bool + Sync)) -> (io::Result<Link>, io::Result<Link>) {
    let (one, two) = wire();
    thread::scope(|threads| {
        let answered = threads.spawn(|| answer(answerer, two, Vec::new(), &mut |network, id| admits(network, id), soon()));
        (call(caller, one, "main", wanted, soon()), answered.join().unwrap())
    })
}

fn linked() -> (Link, Link) {
    let (a, b) = (me(), me());
    let (one, two) = meet(&a, b.id(), &b, &|_, _| true);
    (one.unwrap(), two.unwrap())
}

fn kind<T: std::fmt::Debug>(result: io::Result<T>) -> io::ErrorKind {
    result.unwrap_err().kind()
}

#[test]
fn two_servers_talk_and_each_knows_the_other() {
    let (a, b) = (me(), me());
    let (one, two) = meet(&a, b.id(), &b, &|network, id| network == "main" && id == a.id());
    let (mut one, mut two) = (one.unwrap(), two.unwrap());
    assert_eq!((one.peer(), two.peer()), (b.id(), a.id()));
    assert_eq!((one.network(), two.network()), ("main", "main"));
    assert!(!one.is_stale());
    let large = vec![9u8; MOST_RECORD];
    thread::scope(|threads| {
        threads.spawn(|| {
            for _ in 0..3 {
                assert_eq!(two.question(&|_, _| true, soon()).unwrap(), b"how are you");
                two.send(Kind::Reply, b"well", soon()).unwrap();
                two.send(Kind::Data, &large, soon()).unwrap();
                two.send(Kind::End, b"", soon()).unwrap();
            }
        });
        for _ in 0..3 {
            one.send(Kind::Ask, b"how are you", soon()).unwrap();
            assert_eq!(one.receive(soon()).unwrap(), (Kind::Reply, b"well".to_vec()));
            assert_eq!(one.receive(soon()).unwrap(), (Kind::Data, large.clone()));
            assert_eq!(one.receive(soon()).unwrap(), (Kind::End, Vec::new()));
            assert!(!one.is_stale());
        }
    });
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
        assert!(answer(&b, two, held, &mut |_, _| true, soon()).is_ok());
        assert!(called.join().unwrap().is_ok());
    });
}

#[test]
fn a_stranger_is_refused_before_his_signature_costs_anything() {
    let (a, b) = (me(), me());
    let (one, two) = meet(&a, b.id(), &b, &|_, _| false);
    assert_eq!(kind(two), io::ErrorKind::PermissionDenied);
    assert!(one.is_err());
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
        assert_eq!(open.claim().unwrap().id, *a.id());
        let proof = proof::make(&other.keys, Part::Answerer, "main", a.id(), &open.exporter().unwrap(), now(), &mut OsRng).unwrap();
        open.send(PROOF, &proof).unwrap();
        assert_eq!(kind(called.join().unwrap()), io::ErrorKind::PermissionDenied);
    });
    // An honest one does not even answer: the proof is for somebody else.
    let (one, two) = meet(&a, &id(9), &other, &|_, _| true);
    assert_eq!(kind(two), io::ErrorKind::PermissionDenied);
    assert!(one.is_err());
    assert_eq!(kind(call(&a, wire().0, "main", a.id(), soon())), io::ErrorKind::PermissionDenied);
}

/// Somebody in the middle who ends the TLS on both sides and passes both proofs on.
#[test]
fn a_proof_that_is_passed_on_opens_nothing() {
    let (a, b, middle) = (me(), me(), me());
    let ((from_a, to_middle), (from_middle, to_b)) = (wire(), wire());
    thread::scope(|threads| {
        let called = threads.spawn(|| call(&a, from_a, "main", b.id(), soon()));
        let answered = threads.spawn(|| answer(&b, to_b, Vec::new(), &mut |_, id| id == a.id(), soon()));
        let near = ServerConnection::new(Arc::clone(&middle.answers)).unwrap();
        let mut near = Unproven::open(near.into(), to_middle, Vec::new(), soon()).unwrap();
        let far = ClientConnection::new(Arc::clone(&middle.calls), ServerName::try_from("b").unwrap()).unwrap();
        let mut far = Unproven::open(far.into(), from_middle, Vec::new(), soon()).unwrap();
        let (_, proof) = near.receive(proof::most_bytes()).unwrap();
        assert_eq!(Claim::read(&proof).unwrap().id, *a.id());
        far.send(PROOF, &proof).unwrap();
        assert_eq!(kind(answered.join().unwrap()), io::ErrorKind::PermissionDenied);
        // B says nothing now; the middle tries a proof of B that was made for another connection.
        let theirs = proof::make(&b.keys, Part::Answerer, "main", a.id(), &far.exporter().unwrap(), now(), &mut OsRng).unwrap();
        near.send(PROOF, &theirs).unwrap();
        assert_eq!(kind(called.join().unwrap()), io::ErrorKind::PermissionDenied);
    });
}

#[test]
fn a_server_that_was_taken_out_gets_no_answer_on_the_link_it_has_open() {
    let (mut one, mut two) = linked();
    one.send(Kind::Ask, b"first", soon()).unwrap();
    assert_eq!(two.question(&|_, _| true, soon()).unwrap(), b"first");
    one.send(Kind::Ask, b"second", soon()).unwrap();
    assert_eq!(kind(two.question(&|_, _| false, soon())), io::ErrorKind::PermissionDenied);
}

#[test]
fn an_old_link_takes_no_question() {
    let (mut one, mut two) = linked();
    assert!(!one.is_due());
    one.grow_old(LIFE - Duration::from_secs(61));
    assert!(!one.is_due());
    one.grow_old(Duration::from_secs(1));
    assert!(one.is_due());
    two.grow_old(LIFE);
    one.send(Kind::Ask, b"late", soon()).unwrap();
    assert_eq!(kind(two.question(&|_, _| true, soon())), io::ErrorKind::TimedOut);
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
            let ended = answer(&b, two, Vec::new(), &mut |_, _| true, start + Duration::from_millis(300));
            assert_eq!(kind(ended), io::ErrorKind::TimedOut);
            assert!(start.elapsed() < Duration::from_millis(1500), "{:?}", start.elapsed());
        });
    }
    let (mut one, _two) = linked();
    assert_eq!(kind(one.receive(Instant::now() + Duration::from_millis(50))), io::ErrorKind::TimedOut);
}

#[test]
fn a_record_that_is_too_long_or_of_no_kind_is_refused() {
    let (mut one, mut two) = linked();
    assert_eq!(kind(one.send(Kind::Data, &vec![0; MOST_RECORD + 1], soon())), io::ErrorKind::InvalidData);
    one.open.wire.deadline = soon();
    rustls::Stream::new(&mut one.open.tls, &mut one.open.wire).write_all(&[3, 0xff, 0xff, 0xff, 0xff]).unwrap();
    assert_eq!(kind(two.receive(soon())), io::ErrorKind::InvalidData);

    let (mut one, mut two) = linked();
    one.open.wire.deadline = soon();
    one.open.send(PROOF, b"once more").unwrap();
    assert_eq!(kind(two.receive(soon())), io::ErrorKind::InvalidData);
}

/// A caller without hybrid key exchange, and one that speaks another protocol: neither gets as far as a proof.
#[test]
fn tls_without_hybrid_keys_or_for_something_else_is_no_link() {
    let b = me();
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
                    let _ = open.receive(1);
                }
            });
            // `UnexpectedEof` would say that the handshake was good and the caller went away.
            answer(&b, two, Vec::new(), &mut |_, _| panic!("a proof was read"), Instant::now() + Duration::from_secs(5)).map(|_| ())
        })
    };
    assert_eq!(kind(opens(config(rustls_rustcrypto::provider(), PROTOCOL))), io::ErrorKind::InvalidData);
    assert_eq!(kind(opens(config(azlin_tls::strict_provider(), b"h2"))), io::ErrorKind::InvalidData);
    assert_eq!(kind(opens(config(azlin_tls::strict_provider(), b""))), io::ErrorKind::InvalidData);
    assert!(Me::new(keys().1, Arc::new(rustls_rustcrypto::provider())).is_err());
}
