//! What a server believes from outside.

use super::*;

const FULL: &str = r#"{
  "v": 1,
  "join_code": "azlin-join-v1:abc",
  "net": [
    { "card": "96:00:03:A1:b2:c3", "dhcp": true, "fixed": [{ "addr": "2001:db8:7::1/64", "gw": "fe80::1" }] },
    { "card": "86:00:00:0d:11:22", "fixed": [{ "addr": "203.0.113.7/24", "gw": "203.0.113.1" }, { "addr": "10.0.0.3/16" }] }
  ],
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
    let [cloud, second] = &full.net[..] else {
        panic!("{:?}", full.net)
    };
    assert_eq!(cloud.card.to_string(), "96:00:03:a1:b2:c3");
    assert_eq!(
        (cloud.dhcp, cloud.fixed[0].gw),
        (Dhcp::On, Some("fe80::1".parse().unwrap()))
    );
    let [first, private] = &second.fixed[..] else {
        panic!("{second:?}")
    };
    assert_eq!(
        (second.dhcp, first.addr.ip(), first.addr.network()),
        (Dhcp::Off, "203.0.113.7".parse().unwrap(), 24)
    );
    // a network between the servers of one owner has no router
    assert_eq!(private.gw, None);
    assert_eq!(full.port_map, PortMap::On);
    let file = full.to_file().unwrap();
    assert_eq!(file.len(), MOST);
    assert_eq!(read(&file), Ok(Given::Here(full)));

    let short = node(r#"{"v":1,"join_code":"azlin-join-v1:c"}"#);
    assert_eq!((short.net.len(), short.dns.len()), (0, 0));
    assert_eq!(short.port_map, PortMap::Off);
    // what was not said is not written either
    assert!(short
        .to_file()
        .unwrap()
        .starts_with(br#"{"v":1,"join_code":"azlin-join-v1:c"} "#));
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
    let long = format!("{}{}", JoinCode::BEGINS, "x".repeat(MOST));
    node.join_code = JoinCode::try_from(long).unwrap();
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
        ("azlin-join-v1:abc", ""),
        ("azlin-join-v1:abc", "abc"),
        ("azlin-join-v1:abc", "azlin-join-v1:"),
        ("azlin-join-v1:abc", "azlin-join-v1:a b"),
        ("azlin-join-v1:abc", "azlin-join-v1:abc\\n"),
        ("azlin-join-v1:abc", "azlin-join-v2:abc"),
        ("\"gw\"", "\"route\""),
        ("96:00:03:A1:b2:c3", "eth0"),
        ("96:00:03:A1:b2:c3", ""),
        ("96:00:03:A1:b2:c3", "96:00:03:a1:b2"),
        ("96:00:03:A1:b2:c3", "96:00:03:a1:b2:c3:d4"),
        ("96:00:03:A1:b2:c3", "96:00:03:a1:b2:+3"),
        ("96:00:03:A1:b2:c3", "../../etc"),
        ("96:00:03:A1:b2:c3", "00:00:00:00:00:00"),
        // one that is for a group of cards
        ("96:00:03:A1:b2:c3", "97:00:03:a1:b2:c3"),
        // the same card twice, also in other letters
        ("86:00:00:0d:11:22", "96:00:03:a1:B2:c3"),
        // a card without any address
        (
            "\"dhcp\": true, \"fixed\": [{ \"addr\": \"2001:db8:7::1/64\", \"gw\": \"fe80::1\" }]",
            "\"dhcp\": false",
        ),
        ("fe80::1", "203.0.113.1"),
        ("\"10.0.0.3/16\"", "\"10.0.0.3/16\", \"gw\": \"10.0.0.1\""),
        ("\"dhcp\": true", "\"dhcp\": \"yes\""),
        ("/24", ""),
        ("/24", "/33"),
        ("/24", "/-1"),
        ("203.0.113.7/", "server.example/"),
        ("9.9.9.9", "dns.example"),
        ("\"port_map\": true", "\"port_map\": \"yes\""),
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

/// The script that makes the disk image cannot take the name and the length from here.
#[test]
fn the_image_brings_the_file_with_this_name_and_length() {
    let script = include_str!("../../../image/mkdisk.sh");
    let lines = [
        format!("head -c {MOST} /dev/zero | tr '\\0' ' ' >\"$NODE_JSON\""),
        format!("mcopy -i \"$ESP\" \"$NODE_JSON\" ::/{FILE}"),
    ];
    for line in lines {
        assert_eq!(
            script.lines().filter(|found| *found == line).count(),
            1,
            "{line}"
        );
    }
}
