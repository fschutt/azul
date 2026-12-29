//! What a server believes from outside.

use super::*;

const FULL: &str = r#"{
  "v": 1,
  "join_code": "azlin-join-v1:abc",
  "net": [{ "iface": "eth0", "addr": "203.0.113.7/24", "gw": "203.0.113.1" }],
  "dns": ["9.9.9.9", "2620:fe::fe"],
  "port_map": true
}"#;

fn node(text: &str) -> NodeJson {
    match read(text.as_bytes()) {
        Ok(Given::Here(node)) => node,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_file_goes_to_the_disk_and_comes_back() {
    let full = node(FULL);
    assert_eq!(full.net[0].iface.as_str(), "eth0");
    assert_eq!(
        (full.net[0].addr.ip(), full.net[0].addr.network()),
        ("203.0.113.7".parse().unwrap(), 24)
    );
    assert_eq!(full.port_map, PortMap::On);
    let file = full.to_file().unwrap();
    assert_eq!(file.len(), MOST);
    assert_eq!(read(&file), Ok(Given::Here(full)));

    let short = node(r#"{"v":1,"join_code":"c"}"#);
    assert_eq!((short.net.len(), short.dns.len()), (0, 0));
    assert_eq!(short.port_map, PortMap::Off);
    // what was not said is not written either
    assert!(short
        .to_file()
        .unwrap()
        .starts_with(br#"{"v":1,"join_code":"c"} "#));
}

#[test]
fn spaces_are_no_settings_yet() {
    assert_eq!(read(&[b' '; MOST]), Ok(Given::NotYet));
    assert_eq!(read(b""), Ok(Given::NotYet));
    assert_eq!(read(&[0; 16]), Err(Refused::NotThis));
}

#[test]
fn what_is_too_much_is_refused() {
    assert_eq!(read(&[b' '; MOST + 1]), Err(Refused::TooLong));
    let mut node = node(FULL);
    node.join_code = "x".repeat(MOST).into();
    assert_eq!(node.to_file(), Err(Refused::TooLong));
}

#[test]
fn a_field_that_is_not_as_it_should_be_is_refused() {
    let with = |old: &str, new: &str| {
        assert!(FULL.contains(old), "{old}");
        read(FULL.replacen(old, new, 1).as_bytes())
    };
    for (old, new) in [
        ("\"v\": 1", "\"v\": 2"),
        ("\"v\": 1", "\"v\": 1, \"run\": \"x\""),
        ("\"gw\"", "\"route\""),
        ("eth0", "eth0; reboot"),
        ("eth0", "../../etc"),
        ("eth0", ".."),
        ("eth0", ""),
        ("eth0", "a-name-that-is-too-long"),
        ("/24", ""),
        ("/24", "/33"),
        ("/24", "/-1"),
        ("203.0.113.7/", "server.example/"),
        ("9.9.9.9", "dns.example"),
        ("true", "\"yes\""),
    ] {
        assert_eq!(with(old, new), Err(Refused::NotThis), "{old} -> {new}");
    }
}

/// An order with this file in it is shown when a test fails, and a refusal goes into the log of a server.
#[test]
fn the_join_code_is_in_no_text() {
    let node = node(FULL);
    assert!(!format!("{node:?}").contains("azlin-join-v1:abc"));
    let wrong = FULL.replace("\"join_code\": \"", "\"join_code\": [\"");
    let refused = read(wrong.as_bytes());
    assert_eq!(refused, Err(Refused::NotThis));
    assert!(!format!("{refused:?}").contains("abc"));
}
