//! Which lists of time servers a map can have.

use super::*;
use crate::fixture::{even, grid, time_servers, TIME_KEYS};
use crate::map::{MapError, Rule};

/// The list of the fixtures after `change`.
fn after(change: impl Fn(&mut Vec<TimeServer>)) -> Result<(), ListFault> {
    let mut servers = time_servers();
    change(&mut servers);
    TimeServers::These(servers).check()
}

/// RED when a list counts whose servers belong to fewer than three operators, whatever the number of its servers.
#[test]
fn three_operators_are_the_least() {
    assert_eq!(after(|_| ()), Ok(()));
    assert_eq!(after(Vec::clear), Err(ListFault::TooFewOperators(0)));
    let two = after(|servers| {
        servers.pop();
    });
    assert_eq!(two, Err(ListFault::TooFewOperators(2)));
    let three_of_two = after(|servers| servers[2].operator = "one".into());
    assert_eq!(three_of_two, Err(ListFault::TooFewOperators(2)));
}

/// RED when one server has two voices: under its key a second time, or because its operator is written in two ways.
#[test]
fn nobody_has_two_voices() {
    let same_key = after(|servers| servers[2].key = servers[0].key);
    let (first, third) = ("time.one.example", "2001:db8::7");
    assert_eq!(
        same_key,
        Err(ListFault::SameKey(first.into(), third.into()))
    );
    let long = "x".repeat(65);
    for name in ["One", "ÉTÉ", "one ", " one", "", "o\nne", long.as_str()] {
        let refused = after(|servers| servers[1].operator = name.into());
        assert_eq!(refused, Err(ListFault::Operator(name.into())));
    }
    for name in ["sidn labs", "été", &long[1..]] {
        assert_eq!(after(|servers| servers[1].operator = name.into()), Ok(()));
    }
}

/// RED when a host counts that a server cannot ask: one with a port (the question would go out at another one and never arrive), a web
/// address, half an address. And one that is longer than the text in which a server keeps the host with its port: every server would refuse
/// the whole list.
#[test]
fn a_host_is_a_name_or_an_address_without_a_port() {
    let of_59 = format!("{}.example.com", "a".repeat(47));
    assert_eq!(format!("{of_59}:5319").len(), 64);
    let mapped = "::ffff:255.255.255.255";
    for host in [
        "time.example.com",
        "192.0.2.7",
        "::1",
        mapped,
        "a-1.b",
        &of_59,
    ] {
        assert_eq!(
            after(|servers| servers[1].host = host.into()),
            Ok(()),
            "{host}"
        );
    }
    let of_60 = format!("a{of_59}");
    for host in [
        "",
        "time.example.com:5319",
        "192.0.2.7:5319",
        "[2001:db8::7]",
        "[2001:db8::7]:5319",
        "https://time.example.com",
        "Time.example.com",
        "time.example.com.",
        "time..example.com",
        "-time.example.com",
        "time-.example.com",
        "time example.com",
        "192.0.2",
        "localhost",
        "0.0.0.0",
        "::",
        "224.0.0.1",
        of_60.as_str(),
    ] {
        let refused = after(|servers| servers[1].host = host.into());
        assert_eq!(refused, Err(ListFault::Host(host.into())));
    }
}

/// RED when a key counts under which anybody can sign (a point of small order), or one that is no key at all: the server would refuse
/// every answer, and nobody would hear why.
#[test]
fn a_key_has_to_be_one_that_signs() {
    let with = |bytes| after(|servers| servers[0].key = TimeKey::from_bytes(bytes));
    let host = || "time.one.example".to_string();
    let mut identity = [0; 32];
    identity[0] = 1;
    assert_eq!(with(identity), Err(ListFault::WeakKey(host())));
    let mut no_point = [0; 32];
    no_point[0] = 2;
    assert_eq!(with(no_point), Err(ListFault::NoKey(host())));
}

#[test]
fn a_list_has_an_end() {
    let of = |count: usize| {
        let one = time_servers().remove(0);
        TimeServers::These(vec![one; count]).check()
    };
    assert_eq!(of(33), Err(ListFault::TooMany(33)));
    // at 32 the next rule is asked
    assert!(matches!(of(32), Err(ListFault::SameKey(..))));
}

/// One key has one text, and nothing but 32 bytes is a key.
#[test]
fn a_key_is_written_in_one_way() {
    let text = TIME_KEYS[0];
    let key = TimeKey::parse(text).expect("a key");
    // the first public key of RFC 8032, section 7.1
    assert_eq!(key.as_bytes()[..4], [0xd7, 0x5a, 0x98, 0x01]);
    assert_eq!(key.to_string(), text);
    let without_its_end = text.trim_end_matches('=');
    let with_a_space = format!("{text} ");
    // the last character before `=` has two bits that belong to no byte
    let other_bits = text.replace("URo=", "URp=");
    assert_ne!(other_bits, text, "setup");
    for other in ["", without_its_end, &with_a_space, &other_bits, &text[4..]] {
        assert_eq!(TimeKey::parse(other), Err(NotATimeKey), "{other:?}");
    }
}

/// RED when a new cluster has another list than that of the release, or when a map counts whose list breaks a rule.
#[test]
fn a_map_with_a_bad_list_is_refused() {
    let mut map = grid(1, 1, 1, Rule::ONE_SERVER, even);
    assert_eq!(map.time_servers, TimeServers::OfTheProgram);
    let mut servers = time_servers();
    map.time_servers = TimeServers::These(servers.clone());
    assert_eq!(map.validate(), Ok(()));
    servers.pop();
    map.time_servers = TimeServers::These(servers);
    assert!(matches!(map.validate(), Err(MapError::Invalid(_))));
}
