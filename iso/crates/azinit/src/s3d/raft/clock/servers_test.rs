//! The list of time servers in the settings.

use azlin_timeguard::sources::SourceId;

use super::*;

/// Three keys that are points on the curve: the public keys of three seeds.
fn keys() -> [String; 3] {
    [1u8, 2, 3].map(|seed| {
        let key = ed25519_dalek::SigningKey::from_bytes(&[seed; 32]);
        base64::engine::general_purpose::STANDARD.encode(key.verifying_key().as_bytes())
    })
}

/// A list with these operators and addresses.
fn setting(rows: &[(&str, &str)]) -> String {
    let rows: Vec<serde_json::Value> = rows
        .iter()
        .zip(keys())
        .map(|((operator, address), key)| {
            serde_json::json!({ "operator": operator, "address": address, "key": key })
        })
        .collect();
    serde_json::Value::from(rows).to_string()
}

/// Why a list was refused.
fn refused(setting: &str) -> String {
    match listed(Some(setting), BuildKind::Release) {
        Listed::Nobody(NoServers::NotReadable(why)) => why,
        other => panic!("{setting}: {other:?}"),
    }
}

#[test]
fn three_operators_are_a_list() {
    let text = setting(&[
        ("One", "time.one.example:5319"),
        ("two", "203.0.113.7:5319"),
        ("three", "[2001:db8::7]:5319"),
    ]);
    let Listed::Servers(servers) = listed(Some(&text), BuildKind::Release) else {
        panic!("{:?}", listed(Some(&text), BuildKind::Release));
    };
    assert_eq!(servers.list().operators(), 3);
    let place = |number| servers.place(SourceId::new(number)).cloned();
    let at = |operator: &str, host: &str, port| {
        Some(Place {
            operator: operator.into(),
            host: host.into(),
            port,
        })
    };
    assert_eq!(place(0), at("one", "time.one.example", 5319));
    assert_eq!(place(1), at("two", "203.0.113.7", 5319));
    assert_eq!(place(2), at("three", "2001:db8::7", 5319));
    assert_eq!(place(3), None);
}

/// Somebody lists two servers of one company with its name written in two ways. RED when that company gets two of three voices.
#[test]
fn an_operator_has_one_voice_however_its_name_is_written() {
    let why = refused(&setting(&[
        ("Example", "a.example.com:5319"),
        ("example ", "b.example.com:5319"),
        ("two", "time.two.example:5319"),
    ]));
    assert_eq!(why, "2 operators of time servers are too few");
}

/// RED when a list that does not read is taken for none, or for one with fewer servers: the status names what is wrong with it.
#[test]
fn a_list_with_a_fault_is_refused_as_a_whole() {
    for (address, says) in [
        ("time.one.example", "no address with a port"),
        ("time.one.example:0", "no address with a port"),
        ("time.one.example:time", "no address with a port"),
        ("2001:db8::7:5319", "no address with a port"),
        ("[2001:db8::7:5319", "no address with a port"),
        (":5319", "no address with a port"),
    ] {
        let why = refused(&setting(&[
            ("one", address),
            ("two", "time.two.example:5319"),
            ("three", "time.three.example:5319"),
        ]));
        assert!(why.contains(says), "{address}: {why}");
    }
    let good = setting(&[
        ("one", "a.example.com:5319"),
        ("two", "b.example.com:5319"),
        ("three", "c.example.com:5319"),
    ]);
    let [first, second, _] = keys();
    for (what, bad) in [
        ("two servers with one key", good.replace(&second, &first)),
        ("a short key", good.replace(&first, "AAAA")),
        ("a key that is no Base64", good.replace(&first, "?")),
        (
            "a key that anybody can sign for",
            good.replace(&first, "AQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="),
        ),
        ("no operator", good.replace("\"one\"", "\" \"")),
        ("a field nobody knows", good.replace("address", "adress")),
        ("no JSON", "time.example.com".into()),
    ] {
        assert_ne!(bad, good, "{what}");
        assert!(!refused(&bad).is_empty(), "{what}");
    }
}

/// A cluster whose settings say nothing about time servers asks those of the program. RED when a key of that list has a typing error, when
/// two of them belong to one operator, or when a server at a customer trusts the clock of its own machine.
#[test]
fn without_a_setting_a_release_asks_three_operators() {
    let Listed::Servers(servers) = listed(None, BuildKind::Release) else {
        panic!("{:?}", listed(None, BuildKind::Release));
    };
    assert_eq!(servers.list().operators(), 3);
    assert_eq!(listed(None, BuildKind::Dev), Listed::OwnMachine);
}

/// An operator who writes a list with a fault, or an empty one, does not get another list in its place. RED when a developer's build takes
/// the clock of the machine then.
#[test]
fn a_setting_without_servers_is_nobody() {
    for kind in [BuildKind::Dev, BuildKind::Release] {
        for none in ["", "  "] {
            assert_eq!(
                listed(Some(none), kind),
                Listed::Nobody(NoServers::NotNamed)
            );
        }
        assert!(matches!(
            listed(Some("[{}]"), kind),
            Listed::Nobody(NoServers::NotReadable(_))
        ));
    }
    assert_eq!(refused("[]"), "0 operators of time servers are too few");
}

/// RED when a list with another port is taken: the firewall lets no question out to it, and the operator reads "no answer came".
#[test]
fn time_servers_are_asked_at_the_port_of_roughtime_only() {
    let why = refused(&setting(&[
        ("one", "a.example.com:5319"),
        ("two", "b.example.com:2002"),
        ("three", "c.example.com:5319"),
    ]));
    assert_eq!(
        why,
        "b.example.com is at port 2002, and time servers are asked at port 5319 only"
    );
}
