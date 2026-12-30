//! Who gets past the door, over a connection on this computer.

use std::{net::TcpListener, thread};

use azlin_proto::iso_start::{a_node, link_seed};

use super::*;

/// How long a side waits here for the other one.
const SOON: Duration = Duration::from_secs(20);

/// The computer whose keys start with this seed, on the link to `server`.
fn computer(seed: Seed, server: Id) -> (Me, Id) {
    let keys = seed.mesh_keys();
    let id = Id::of(&keys.verify_keys());
    let members = Members::new(NetworkKind::Storage, move |network, id| {
        if network == NETWORK && *id == server {
            Member::Yes
        } else {
            Member::No
        }
    });
    let provider = Arc::new(crate::s3d::cluster::tls::hybrid_provider());
    (Me::new(keys, provider, members).unwrap(), id)
}

/// What happened behind the door: how it ended, and all that reached the order.
struct Behind {
    ended: Result<(), Unserved>,
    order: Vec<u8>,
}

/// Lets `call` talk to a door that has these settings. The order answers `answer` when it has read everything.
fn at_the_door<T>(
    settings: Settings,
    answer: &'static [u8],
    call: impl FnOnce(TcpStream) -> T,
) -> (T, Behind) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let to = listener.local_addr().unwrap();
    let (line, mut theirs) = UnixStream::pair().unwrap();
    let door = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        serve(stream, &line, &settings)
    });
    let order = thread::spawn(move || {
        let mut read = Vec::new();
        theirs.read_to_end(&mut read).unwrap();
        if !read.is_empty() {
            theirs.write_all(answer).unwrap();
        }
        read
    });
    let said = call(TcpStream::connect(to).unwrap());
    let ended = door.join().unwrap();
    let order = order.join().unwrap();
    (said, Behind { ended, order })
}

/// Sends an order as AzCtl does, and reads its answer.
fn send(me: &Me, server: &Id, stream: TcpStream, word: &[u8]) -> Result<Vec<u8>, Fault> {
    let until = Instant::now() + SOON;
    let mut link = link::call(me, stream, NETWORK, server, until)?;
    link.send(Kind::Ask, word, until)?;
    link.send(Kind::Data, b"a signed order", until)?;
    link.send(Kind::Data, b" and its file", until)?;
    link.send(Kind::End, b"", until)?;
    assert_eq!(link.receive(until)?.0, Kind::Reply);
    let mut answer = Vec::new();
    loop {
        match link.receive(until)? {
            (Kind::Data, piece) => answer.extend(piece),
            (Kind::End, _) => return Ok(answer),
            (other, _) => panic!("{other:?}"),
        }
    }
}

/// The ISO of a server, and the owner whose key is in it.
fn iso() -> (Settings, Id, Seed) {
    let seed = link_seed(&a_node('a').join_code);
    let server = Id::of(&seed.mesh_keys().verify_keys());
    let owners = Seed([7; 32]);
    let (_, owner) = computer(owners.clone(), server);
    (Settings { seed, owner }, server, owners)
}

#[test]
fn the_owner_gets_an_order_through_and_its_answer_back() {
    let (settings, server, owners) = iso();
    let (me, _) = computer(owners, server);
    let (answer, behind) = at_the_door(settings, b"done", |stream| {
        send(&me, &server, stream, b"order")
    });
    assert_eq!(answer.unwrap(), b"done");
    assert_eq!(behind.order, b"order\na signed order and its file");
    assert!(behind.ended.is_ok());
}

/// Whoever has the ISO has the join code, and with it the key of the server. The key of the owner is not in there, and without it nothing at all reaches
/// the program with the rights: init starts it only at the first byte.
#[test]
fn a_stranger_reaches_no_order() {
    for seed in [iso().0.seed, Seed([9; 32])] {
        let (settings, server, _) = iso();
        let (stranger, _) = computer(seed, server);
        let (answer, behind) = at_the_door(settings, b"done", |stream| {
            send(&stranger, &server, stream, b"order")
        });
        assert!(answer.is_err());
        assert_eq!(behind.order, b"");
        assert!(behind.ended.is_err());
    }

    // somebody who opens the connection and talks another language
    let (settings, _, _) = iso();
    let ((), behind) = at_the_door(settings, b"done", |mut stream| {
        stream.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
    });
    assert_eq!(behind.order, b"");
    assert!(behind.ended.is_err());
}

/// The owner's computer says nothing to a server that does not have the key from the ISO: it can be another one that got the address.
#[test]
fn the_owner_does_not_talk_to_another_server() {
    let (_, server, owners) = iso();
    let (me, owner) = computer(owners, server);
    let other = Settings {
        seed: link_seed(&a_node('b').join_code),
        owner,
    };
    let (answer, behind) = at_the_door(other, b"done", |stream| {
        send(&me, &server, stream, b"order")
    });
    assert!(answer.is_err());
    assert_eq!(behind.order, b"");
}

/// The first word is one of two. With any other one the order does not begin.
#[test]
fn the_door_knows_two_words() {
    for (word, goes) in [
        (&b"claim"[..], true),
        (b"shell", false),
        (b"order\nclaim", false),
        (b"", false),
    ] {
        let (settings, server, owners) = iso();
        let (me, _) = computer(owners, server);
        let (answer, behind) =
            at_the_door(settings, b"done", |stream| send(&me, &server, stream, word));
        assert_eq!(answer.is_ok(), goes, "{word:?}");
        assert_eq!(behind.order.is_empty(), !goes, "{word:?}");
    }
}

/// An order whose process ended without a word has no answer that somebody could take for a good one.
#[test]
fn an_order_without_an_answer_is_an_error() {
    let (settings, server, owners) = iso();
    let (me, _) = computer(owners, server);
    let (answer, behind) =
        at_the_door(settings, b"", |stream| send(&me, &server, stream, b"order"));
    assert!(answer.is_err());
    assert!(behind.ended.is_err());
}

#[test]
fn the_settings_of_the_door_are_two_lines() {
    let (settings, _, _) = iso();
    let text = settings.text();
    let read = Settings::read(&text).unwrap();
    assert_eq!(read.owner, settings.owner);
    assert_eq!(read.text(), text);
    for other in ["", "\n", &text[..text.len() / 2], &format!("{}x\n", *text)] {
        assert!(Settings::read(other).is_none(), "{} letters", other.len());
    }
}
