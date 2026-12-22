use super::*;
use crate::{engine::Engine, fake::FakeEngine};

fn limits() -> Limits {
    Limits::default()
}

fn message(head: &str) -> Vec<u8> {
    format!("{head}\r\n\r\nhi").replace('\n', "\r\n").replace("\r\r", "\r").into_bytes()
}

fn of(head: &str) -> Option<Header> {
    of_message(&Entity::parse(&message(head), &limits()).unwrap(), &limits())
}

#[test]
fn a_field_is_read_with_its_attributes() {
    let header = parse(" addr=Ada@Example.org ; prefer-encrypt=mutual; _note=x; keydata=aGVs\r\n bG8=", &limits()).unwrap();
    assert_eq!(header, Header { address: "ada@example.org".into(), prefers_encryption: true, key: b"hello".to_vec() });
    assert!(!parse("addr=a@b.c; prefer-encrypt=nopreference; keydata=aGk=", &limits()).unwrap().prefers_encryption);
}

#[test]
fn a_field_level_1_calls_invalid_is_refused() {
    for bad in [
        "",
        "addr=a@b.c",
        "keydata=aGk=",
        "addr=a@b.c; keydata=",
        "addr=a@b.c; keydata=**",
        "addr=nobody; keydata=aGk=",
        "addr=a@b.c; addr=a@b.c; keydata=aGk=",
        "addr=a@b.c; type=1; keydata=aGk=",
        "addr=a@b.c; keydata",
    ] {
        assert!(parse(bad, &limits()).is_err(), "{bad}");
    }
    let long = format!("addr=a@b.c; keydata={}", "A".repeat(70_000));
    assert!(matches!(parse(&long, &limits()), Err(Error::TooLarge { .. })));
}

#[test]
fn only_the_senders_own_and_only_field_counts() {
    let field = "Autocrypt: addr=ada@example.org; keydata=aGk=";
    let other = "Autocrypt: addr=eve@example.org; keydata=aGk=";
    assert!(of(&format!("From: Ada <ada@example.org>\n{field}")).is_some());
    assert!(of(&format!("From: Ada <ada@example.org>\n{other}\nAutocrypt: broken\n{field}")).is_some(), "the invalid ones do not count");
    for (what, head) in [
        ("two valid ones", format!("From: ada@example.org\n{field}\n{field}")),
        ("another address", format!("From: ada@example.org\n{other}")),
        ("two senders", format!("From: ada@example.org, eve@example.org\n{field}")),
        ("two From fields", format!("From: ada@example.org\nFrom: eve@example.org\n{field}")),
        ("a report", format!("From: ada@example.org\nContent-Type: multipart/report; boundary=x\n{field}")),
        ("no field", String::from("From: ada@example.org")),
    ] {
        assert_eq!(of(&head), None, "{what}");
    }
}

#[test]
fn gossip_counts_for_a_recipient_of_the_message_once() {
    let line = |a: &str| format!("Autocrypt-Gossip: addr={a}; keydata=aGk=\n");
    let raw = message(&format!(
        "{}{}{}{}{}Content-Type: text/plain",
        line("ben@x.org"),
        line("cleo@x.org"),
        line("cleo@x.org"),
        line("eve@x.org"),
        line("ada@x.org")
    ));
    let to = ["Ben@x.org".to_string(), "cleo@x.org".into(), "ada@x.org".into()];
    let got = gossip(&Entity::parse(&raw, &limits()).unwrap(), &to, "ada@x.org", &limits());
    assert_eq!(got.iter().map(|h| h.address.as_str()).collect::<Vec<_>>(), ["ben@x.org"]);
}

#[test]
fn what_is_written_is_read_again() {
    let cert = FakeEngine.only_address(&FakeEngine::key(1, "Ada <ada@example.org>").cert, "ada@example.org", &limits()).unwrap();
    let value = field("Ada@example.org", &cert, true, &limits()).unwrap();
    assert!(value.split("\r\n").all(|line| line.len() <= 78), "{value}");
    let got = of(&format!("From: ada@example.org\nAutocrypt: {value}")).unwrap();
    assert!(got.prefers_encryption);
    assert_eq!(got.key, cert.data);
    let line = gossip_line("ada@example.org", &cert, &limits()).unwrap();
    assert!(line.starts_with("Autocrypt-Gossip: addr=ada@example.org; keydata=") && !line.contains('\n'));
    assert_eq!(parse(&line[18..], &limits()).unwrap().key, cert.data);
}

#[test]
fn the_newest_message_wins_and_a_date_in_the_future_is_now() {
    let header = |prefers| Header { address: "a@b.c".into(), prefers_encryption: prefers, key: vec![1] };
    let mut peer = Peer::default();
    assert!(peer.saw(100, 1000, Some(&header(true))));
    assert!(!peer.saw(99, 1000, Some(&header(false))), "an older message changes nothing");
    assert!(peer.prefers_encryption);
    assert!(!peer.saw(200, 1000, None));
    assert_eq!((peer.stamp, peer.last_seen), (100, 200));
    // A forged date in the year 2100 would lock out every later key.
    assert!(peer.saw(4_102_444_800, 1000, Some(&header(false))));
    assert_eq!(peer.stamp, 1000);
    assert!(peer.saw(1001, 1002, Some(&header(true))));
    assert!(!peer.is_stale());
    peer.saw(1001 + 36 * 24 * 3600, 1001 + 40 * 24 * 3600, None);
    assert!(peer.is_stale());
}
