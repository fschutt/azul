use std::{
    net::{TcpListener, TcpStream},
    thread,
};

use azul_crypto::rng::OsRng;

use super::*;

fn key() -> BridgeKey {
    BridgeKey::generate(Suite::DEFAULT, &mut OsRng).unwrap()
}

fn id(key: &BridgeKey) -> String {
    fingerprint(&key.announced_public().unwrap())
}

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(10)
}

/// The two ends of a link between `caller` and `answerer`; the caller wants the fingerprint `wanted`, the answerer takes `taken`.
fn ends(caller: &BridgeKey, answerer: &BridgeKey, networks: (&str, &str), wanted: &str, taken: &str) -> (io::Result<Channel>, io::Result<Channel>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (secret, network, taken) = (BridgeKey::from_text(&answerer.to_text()).unwrap(), networks.1.to_string(), taken.to_string());
    let side = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.write_all(accepted().as_bytes()).unwrap();
        answer(stream, Vec::new(), &network, &secret, &mut |id| id == taken, &mut OsRng, soon())
    });
    let called = call(TcpStream::connect(address).unwrap(), b"", networks.0, caller, wanted, &mut OsRng, soon());
    (called, side.join().unwrap())
}

/// An open link between two servers.
pub(crate) fn pair() -> (Channel, Channel) {
    let (one, two) = (key(), key());
    let (called, answered) = ends(&one, &two, ("main", "main"), &id(&two), &id(&one));
    (called.unwrap(), answered.unwrap())
}

#[test]
fn two_servers_of_a_network_prove_their_keys_and_talk_both_ways() {
    let (one, two) = (key(), key());
    let (called, answered) = ends(&one, &two, ("main", "main"), &id(&two), &id(&one));
    let (mut called, mut answered) = (called.unwrap(), answered.unwrap());
    assert_eq!((called.peer.as_str(), answered.peer.as_str()), (id(&two).as_str(), id(&one).as_str()));
    for round in 0..3u8 {
        called.send(Kind::Ask, &[round; 1000]).unwrap();
        assert_eq!(answered.receive(soon()).unwrap(), (Kind::Ask, vec![round; 1000]));
        answered.send(Kind::Data, &vec![round; PIECE]).unwrap();
        answered.send(Kind::End, b"").unwrap();
        assert_eq!(called.receive(soon()).unwrap(), (Kind::Data, vec![round; PIECE]));
        assert_eq!(called.receive(soon()).unwrap(), (Kind::End, Vec::new()));
    }
    assert!(called.send(Kind::Data, &vec![0u8; MAX_RECORD]).is_err(), "a record over the cap is not sent");
}

#[test]
fn a_caller_that_is_no_member_is_refused_before_a_key_is_used() {
    let (one, two, other) = (key(), key(), key());
    let (called, answered) = ends(&one, &two, ("main", "main"), &id(&two), &id(&other));
    assert_eq!(answered.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    assert!(called.is_err());
}

#[test]
fn an_answerer_with_another_key_than_the_list_names_is_refused() {
    let (one, two, other) = (key(), key(), key());
    let (called, _) = ends(&one, &two, ("main", "main"), &id(&other), &id(&one));
    assert!(called.unwrap_err().to_string().contains("another key"));
}

#[test]
fn a_link_of_one_network_is_none_of_another() {
    let (one, two) = (key(), key());
    let (called, answered) = ends(&one, &two, ("main", "apps"), &id(&two), &id(&one));
    assert!(called.is_err() && answered.is_err());
}

#[test]
fn a_caller_that_shows_the_public_key_of_a_member_and_does_not_hold_it_gets_nothing() {
    let (member, answerer) = (key(), key());
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (secret, taken) = (BridgeKey::from_text(&answerer.to_text()).unwrap(), id(&member));
    let side = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        answer(stream, Vec::new(), "main", &secret, &mut |id| id == taken, &mut OsRng, soon()).and_then(|mut channel| channel.receive(soon()))
    });
    let mut stream = TcpStream::connect(address).unwrap();
    let mut first = member.announced_public().unwrap();
    first.extend_from_slice(&key().announced_public().unwrap());
    stream.write_all(&first).unwrap();
    let mut second = vec![0u8; sizes().1];
    stream.read_exact(&mut second).unwrap();
    // It can wrap a secret to the answerer, but it cannot know secret A: no record of it opens.
    let third = Suite::DEFAULT.wrap_key(&second[..Suite::DEFAULT.slot_public_bytes()], &bound("main", "c", &[&first, &second]), &[7u8; 32], &mut OsRng).unwrap();
    stream.write_all(&third).unwrap();
    stream.write_all(&[0, 0, 0, 40]).unwrap();
    stream.write_all(&[1u8; 40]).unwrap();
    assert!(side.join().unwrap().unwrap_err().to_string().contains("does not open"));
}

#[test]
fn a_record_with_one_bit_changed_or_cut_short_does_not_open() {
    for change in 0..3 {
        let (one, two) = (key(), key());
        let (called, answered) = ends(&one, &two, ("main", "main"), &id(&two), &id(&one));
        let (mut called, mut answered) = (called.unwrap(), answered.unwrap());
        let nonce = called.out.nonce().unwrap();
        let mut sealed = Suite::DEFAULT.seal(&called.out.key, &nonce, &[], b"\x01hello").unwrap();
        match change {
            0 => sealed[0] ^= 1,
            1 => *sealed.last_mut().unwrap() ^= 0x80,
            _ => drop(sealed.pop()),
        }
        called.stream.write_all(&u32::try_from(sealed.len()).unwrap().to_be_bytes()).unwrap();
        called.stream.write_all(&sealed).unwrap();
        assert!(answered.receive(soon()).unwrap_err().to_string().contains("does not open"), "change {change}");
    }
}

#[test]
fn a_caller_sends_nothing_to_a_server_that_cannot_open_its_secret() {
    // The impostor knows the public key of the member it stands for, and not the secret: it can send message 2 and no record.
    let (caller, member) = (key(), key());
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let public = member.announced_public().unwrap();
    let side = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.write_all(accepted().as_bytes()).unwrap();
        let mut first = vec![0u8; sizes().0];
        stream.read_exact(&mut first).unwrap();
        let (theirs, once) = first.split_at(Suite::DEFAULT.slot_public_bytes());
        let mut second = public;
        let to_theirs = Suite::DEFAULT.wrap_key(theirs, &bound("main", "a", &[&first, &second]), &[1; 32], &mut OsRng).unwrap();
        let to_once = Suite::DEFAULT.wrap_key(once, &bound("main", "b", &[&first, &second, &to_theirs]), &[2; 32], &mut OsRng).unwrap();
        second.extend_from_slice(&to_theirs);
        second.extend_from_slice(&to_once);
        stream.write_all(&second).unwrap();
        stream.set_read_timeout(Some(Duration::from_millis(400))).unwrap();
        let mut got = Vec::new();
        let _ = stream.read_to_end(&mut got);
        got.len()
    });
    let called = call(TcpStream::connect(address).unwrap(), b"", "main", &caller, &id(&member), &mut OsRng, soon());
    assert!(called.is_err());
    assert_eq!(side.join().unwrap(), Suite::DEFAULT.wrap_bytes(), "message 3 and nothing after it");
}

#[test]
fn a_repeated_record_does_not_open() {
    let (one, two) = (key(), key());
    let (called, answered) = ends(&one, &two, ("main", "main"), &id(&two), &id(&one));
    let (mut called, mut answered) = (called.unwrap(), answered.unwrap());
    let nonce = called.out.nonce().unwrap();
    let sealed = Suite::DEFAULT.seal(&called.out.key, &nonce, &[], b"\x01hello").unwrap();
    let mut whole = u32::try_from(sealed.len()).unwrap().to_be_bytes().to_vec();
    whole.extend_from_slice(&sealed);
    called.stream.write_all(&whole).unwrap();
    called.stream.write_all(&whole).unwrap();
    assert_eq!(answered.receive(soon()).unwrap(), (Kind::Ask, b"hello".to_vec()));
    assert!(answered.receive(soon()).is_err());
}

#[test]
fn a_silent_server_and_a_wrong_length_end_in_an_error_and_a_closed_link_is_stale() {
    let (one, two) = (key(), key());
    let (called, answered) = ends(&one, &two, ("main", "main"), &id(&two), &id(&one));
    let (mut called, mut answered) = (called.unwrap(), answered.unwrap());
    assert_eq!(called.receive(Instant::now() + Duration::from_millis(50)).unwrap_err().kind(), io::ErrorKind::TimedOut);
    assert!(!called.is_stale());
    called.stream.write_all(&u32::MAX.to_be_bytes()).unwrap();
    assert!(answered.receive(soon()).unwrap_err().to_string().contains("length"));
    drop(answered);
    thread::sleep(Duration::from_millis(100));
    assert!(called.is_stale());
}
