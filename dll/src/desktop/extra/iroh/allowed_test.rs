//! Who is taken off the list of allowed peers is out, also when the connection was there before.

use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use azul_css::AzString;

use super::*;

const WAIT: Duration = Duration::from_secs(20);

fn bound() -> Engine {
    let config = IrohConfig::create(AzString::from_const_str("azul/iroh-allowed-test/1"))
        .with_relay_mode(IrohRelayMode::Disabled)
        .with_local_discovery(false);
    Engine::bind(&config).expect("a relay-less endpoint binds")
}

/// The next event of `kind`; an `Error` event on the way fails the test.
fn next_of(engine: &Engine, kind: IrohEventKind) -> IrohEvent {
    let deadline = Instant::now() + WAIT;
    loop {
        match engine.recv() {
            Some(event) if event.kind == kind => return event,
            Some(event) => assert_ne!(event.kind, IrohEventKind::Error, "{}", event.text.as_str()),
            None => {
                assert!(Instant::now() < deadline, "no {kind:?} event within {WAIT:?}");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

/// The owner of a shared folder removes a person whose computer is connected: the connection ends, what the person had sent is not told
/// any more, and the next try is refused. The one who stays in the list stays connected.
#[test]
fn a_person_who_is_removed_while_connected_is_out_at_once() {
    let host = bound();
    let ticket = next_of(&host, IrohEventKind::Ready).text;
    let (stays, removed) = (bound(), bound());
    let both = vec![stays.endpoint_id(), removed.endpoint_id()];
    host.set_allowed_peers(Some(both)).expect("the ids parse");
    for person in [&stays, &removed] {
        person.connect(ticket.as_str()).expect("the ticket parses");
    }
    let mut numbers = BTreeMap::new();
    for _ in 0..2 {
        let connected = next_of(&host, IrohEventKind::PeerConnected);
        numbers.insert(connected.text.as_str().to_string(), connected.peer);
    }
    let of_stays = numbers[&stays.endpoint_id()];
    let of_removed = numbers[&removed.endpoint_id()];
    let to_host = next_of(&removed, IrohEventKind::PeerConnected).peer;
    next_of(&stays, IrohEventKind::PeerConnected);

    host.set_allowed_peers(Some(vec![stays.endpoint_id()])).expect("the ids parse");
    assert_eq!(host.peer_endpoint_id(of_removed), None, "the removed person is no peer from this moment on");
    assert!(!host.send_message(of_removed, b"a new file"), "nothing more goes to them");
    removed.send_message(to_host, b"one more change");
    let gone = next_of(&removed, IrohEventKind::PeerDisconnected);
    assert!(gone.text.as_str().contains("not an allowed peer"), "{}", gone.text.as_str());

    removed.connect(ticket.as_str()).expect("the ticket parses");
    let deadline = Instant::now() + WAIT;
    loop {
        let Some(event) = host.recv() else {
            assert!(Instant::now() < deadline, "the removed person was not refused");
            std::thread::sleep(Duration::from_millis(5));
            continue;
        };
        assert_ne!(event.kind, IrohEventKind::Message, "a removed person still reaches the app");
        assert_ne!(event.kind, IrohEventKind::PeerConnected, "a removed person came back");
        if event.kind == IrohEventKind::Error {
            assert!(event.text.as_str().contains(&removed.endpoint_id()), "{}", event.text.as_str());
            break;
        }
    }
    assert_eq!(host.peer_endpoint_id(of_stays), Some(stays.endpoint_id()));
    assert!(host.send_message(of_stays, b"hello"));
    assert_eq!(next_of(&stays, IrohEventKind::Message).data.as_ref(), b"hello");
}

/// A connection that this side made ends too when the person at the other end is taken off the list, and stays for somebody who never was in one.
#[test]
fn a_dialled_peer_goes_when_it_is_removed_and_stays_when_it_never_was_listed() {
    let (listed, unlisted) = (bound(), bound());
    let host = bound();
    host.set_allowed_peers(Some(vec![listed.endpoint_id()])).expect("the ids parse");
    for other in [&listed, &unlisted] {
        host.connect(next_of(other, IrohEventKind::Ready).text.as_str()).expect("the ticket parses");
        next_of(other, IrohEventKind::PeerConnected);
        next_of(&host, IrohEventKind::PeerConnected);
    }
    host.set_allowed_peers(Some(Vec::new())).expect("no ids");
    next_of(&listed, IrohEventKind::PeerDisconnected);
    assert_eq!(host.peer_count(), 1);
    assert!(host.send_frame(None, 1, b"still here"));
    assert_eq!(next_of(&unlisted, IrohEventKind::Frame).data.as_ref(), b"still here");
}
