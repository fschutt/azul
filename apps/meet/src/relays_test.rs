//! An address with a relay that its owner runs: with "Without IP addresses" chosen that relay hears nothing before the person said yes.
//! The relays here are sockets of this computer that take a connection and answer nothing: whoever connects has shown an IP address.

use std::net::TcpListener;

use super::*;
use crate::reachable::reachable_test::{CARL, DORA};

/// A relay, and its address.
pub(crate) fn relay() -> (TcpListener, String) {
    let relay = TcpListener::bind("127.0.0.1:0").expect("a port of this computer");
    relay.set_nonblocking(true).expect("a socket that does not wait");
    let url = format!("http://{}", relay.local_addr().expect("its port"));
    (relay, url)
}

/// Whether somebody connected to `relay` since the last look.
pub(crate) fn was_reached(relay: &TcpListener) -> bool {
    std::iter::from_fn(|| relay.accept().ok()).count() > 0
}

/// Waits until somebody connects to `relay`, a minute at most.
pub(crate) fn until_reached(relay: &TcpListener) {
    let reached = (0..3_000).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(20));
        was_reached(relay)
    });
    assert!(reached, "nobody connected");
}

/// An address that leads to the endpoint `id` through `relays`. Anybody can write one: "endpoint" and, in base32, a zero, the 32 bytes of
/// the id, the number of relays, and for each a zero, the length of its URL and the URL.
pub(crate) fn address(id: &str, relays: &[&str]) -> String {
    let length = |length: usize| u8::try_from(length).ok().filter(|length| *length < 128).expect("one byte");
    let mut bytes = vec![0];
    bytes.extend((0..id.len()).step_by(2).map(|at| u8::from_str_radix(&id[at..at + 2], 16).expect("two hex digits")));
    bytes.push(length(relays.len()));
    for relay in relays {
        bytes.extend([0, length(relay.len())]);
        bytes.extend_from_slice(relay.as_bytes());
    }
    let bits: Vec<u8> = bytes.iter().flat_map(|byte| (0..8).rev().map(move |bit| (*byte >> bit) & 1)).collect();
    let letters = bits.chunks(5).map(|five| {
        let value = five.iter().fold(0u8, |value, bit| (value << 1) | *bit) << (5 - five.len());
        char::from(b"abcdefghijklmnopqrstuvwxyz234567"[usize::from(value)])
    });
    format!("endpoint{}", letters.collect::<String>())
}

/// Ada's window with "Without IP addresses" chosen and the relay `own`.
pub(crate) fn without_ip_addresses(own: &str) -> MeetState {
    let mut s = MeetState::new("Ada", make_kit());
    s.room = Some(RoomSession::new(String::new(), Relay::Custom(own.to_string())));
    s.direct.form = direct::AddressForm::WithoutAddresses;
    assert!(ensure_endpoint(&mut s, false));
    s
}

/// The relay in the way of `address`.
pub(crate) fn asked_about(s: &MeetState, address: &str) -> UnknownRelay {
    match dial(s, address, &Leave::KnownOnly) {
        Dial::Unknown(relay) => relay,
        dialed @ (Dial::Started | Dial::Impossible) => panic!("{dialed:?}: {address}"),
    }
}

#[test]
fn a_relay_that_is_not_known_hears_nothing_before_the_person_said_yes_to_it() {
    let (own, own_url) = relay();
    let (carls, carls_url) = relay();
    let (doras, doras_url) = relay();
    let s = without_ip_addresses(&own_url);
    let (carl, dora) = (address(CARL, &[carls_url.as_str()]), address(DORA, &[doras_url.as_str()]));
    let reader = s.endpoint.as_ref().expect("bound");
    assert_eq!(reader.id_in_ticket(carl.as_str()).as_str(), CARL, "an address that AzMeet reads");

    let relay_of_carl = asked_about(&s, &carl);
    assert_eq!(format!("http://{}", relay_of_carl.host()), carls_url);
    // a yes to Dora's relay is none to Carl's
    let once = Leave::Once(asked_about(&s, &dora));
    assert_eq!(dial(&s, &carl, &once), Dial::Unknown(relay_of_carl.clone()));
    // Dora is dialed last and her relay is reached: nothing for Carl's is still on its way
    assert_eq!(dial(&s, &dora, &once), Dial::Started);
    until_reached(&doras);
    assert!(!was_reached(&carls), "his relay saw the IP address of this computer");
    // the yes was for one dial
    assert_eq!(asked_about(&s, &dora).host(), doras_url.replace("http://", ""));

    assert_eq!(dial(&s, &carl, &Leave::Once(relay_of_carl)), Dial::Started);
    until_reached(&carls);
    drop(own);
}

#[test]
fn the_own_relay_and_the_ones_built_in_need_no_question_and_a_second_one_beside_them_does() {
    let own = "https://relay.example.com";
    let s = without_ip_addresses(own);
    for known in [own, rooms::AZLIN_RELAY, "https://use1-1.relay.n0.iroh.link.", "https://relay.example.com./"] {
        assert_eq!(in_the_way(&s, &address(CARL, &[known])), None, "{known}");
    }
    let bens = "https://relay.example.com.example.net";
    assert_eq!(in_the_way(&s, &address(CARL, &[own, bens])).map(|relay| relay.host()).as_deref(), Some("relay.example.com.example.net"));
    // one question names one relay: an address with several is dialed with no answer
    let several = address(CARL, &[bens, "https://other.example.net"]);
    let one = Leave::Once(asked_about(&s, &address(CARL, &[bens])));
    assert_eq!((dial(&s, &several, &Leave::KnownOnly), dial(&s, &several, &one)), (Dial::Impossible, Dial::Impossible));
    assert!(in_the_way(&s, &several).is_some());
}

/// Whoever is called sees the IP addresses of this computer then, and no relay learns more by it.
#[test]
fn with_direct_addresses_no_relay_is_asked_about() {
    let mut s = without_ip_addresses("https://relay.example.com");
    let elsewhere = address(CARL, &["https://other.example.net"]);
    assert!(in_the_way(&s, &elsewhere).is_some());
    direct_call::choose_form(&mut s, direct::AddressForm::WithAddresses);
    assert_eq!(in_the_way(&s, &elsewhere), None);
}

#[test]
fn a_relay_is_shown_by_the_place_that_says_whose_it_is() {
    let host = |url: &str| UnknownRelay(url.to_string()).host();
    assert_eq!(host("https://relay.example.com/"), "relay.example.com");
    assert_eq!(host("https://relay.example.com:8443/connect.azlin.io/"), "relay.example.com:8443");
    assert_eq!(host("ftp://connect.azlin.io@relay.example.com/"), "relay.example.com");
    let long = host(&format!("https://connect.azlin.io.{}example.com/", "a.".repeat(60)));
    assert!(long.starts_with('…') && long.ends_with(".a.example.com") && long.chars().count() == HOST_CHARS, "{long}");
}

/// A member of the meeting announces an address with a relay of their own. Nobody asks in a meeting: they stay out, the list says why, and
/// the call goes on for the others.
#[test]
fn in_a_meeting_whoever_has_an_unknown_relay_is_shown_as_not_connected_and_the_others_are_dialed() {
    let _words = crate::l10n::in_english();
    let (own, own_url) = relay();
    let (carls, carls_url) = relay();
    let (doras, doras_url) = relay();
    let mut s = without_ip_addresses(&own_url);
    if let Some(room) = s.room.as_mut() {
        // (the lower id dials)
        room.node_id = "0".repeat(64);
    }
    let member = |id: &str, name: &str, relay: &str| PeerRecord {
        node_id: id.to_string(),
        ticket: address(id, &[relay]),
        name: name.to_string(),
        device: None,
        sig: None,
        chat_only: false,
    };
    call_peers(&mut s, vec![member(CARL, "Carl", &carls_url), member(DORA, "Dora", &own_url)], true);
    let rows: Vec<(String, String)> = people(&s).into_iter().skip(1).map(|row| (row.name, row.status)).collect();
    let why = format!("not connected: the relay {} is not known here. Its operator would see your IP address.", carls_url.replace("http://", ""));
    assert_eq!(rows, [("Carl".to_string(), why), ("Dora".to_string(), t("azmeet-status-connecting"))]);
    // (nothing for his relay is still on its way when this later one is reached)
    let later = Leave::Once(asked_about(&s, &address(DORA, &[doras_url.as_str()])));
    assert_eq!(dial(&s, &address(DORA, &[doras_url.as_str()]), &later), Dial::Started);
    until_reached(&doras);
    assert!(!was_reached(&carls), "his relay saw the IP address of this computer");
    drop(own);
}
