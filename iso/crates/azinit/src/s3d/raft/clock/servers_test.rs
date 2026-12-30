//! The list of time servers in the map of a cluster.

use azlin_proto::placement::{fixture, time_servers};
use azlin_timeguard::roughtime::servers::MAX_SERVERS;
use azlin_timeguard::sources::SourceId;

use super::*;

/// Three keys that are points on the curve: the public keys of three seeds.
fn keys() -> [TimeKey; 3] {
    [1u8, 2, 3].map(|seed| {
        let key = ed25519_dalek::SigningKey::from_bytes(&[seed; 32]);
        TimeKey::from_bytes(key.verifying_key().to_bytes())
    })
}

/// A list with these operators and hosts.
fn these(rows: &[(&str, &str)]) -> Vec<TimeServer> {
    let one = |((operator, host), key): (&(&str, &str), TimeKey)| TimeServer {
        operator: (*operator).to_owned(),
        host: (*host).to_owned(),
        key,
    };
    rows.iter().zip(keys()).map(one).collect()
}

fn three() -> Vec<TimeServer> {
    these(&[
        ("one", "a.example.com"),
        ("two", "b.example.com"),
        ("three", "c.example.com"),
    ])
}

/// Why nobody of this list is asked.
fn refused(servers: Vec<TimeServer>) -> String {
    match listed(Some(&TimeServers::These(servers)), BuildKind::Release) {
        Listed::Nobody(NoServers(why)) => why,
        other => panic!("{other:?}"),
    }
}

/// RED when a developer's build takes the clock of the machine although the map names servers.
#[test]
fn a_cluster_asks_the_servers_of_its_map() {
    let named = TimeServers::These(these(&[
        ("One", "time.one.example"),
        ("two", "203.0.113.7"),
        ("three", "2001:db8::7"),
    ]));
    for kind in [BuildKind::Dev, BuildKind::Release] {
        let Listed::Servers(servers) = listed(Some(&named), kind) else {
            panic!("{:?}", listed(Some(&named), kind));
        };
        assert_eq!(servers.list().operators(), 3);
        let place = |number| {
            let place = servers.place(SourceId::new(number))?;
            Some((place.operator.clone(), place.address()))
        };
        let at = |operator: &str, address: &str| Some((operator.to_owned(), address.to_owned()));
        assert_eq!(place(0), at("one", "time.one.example:5319"));
        assert_eq!(place(1), at("two", "203.0.113.7:5319"));
        assert_eq!(place(2), at("three", "[2001:db8::7]:5319"));
        assert_eq!(place(3), None);
    }
}

/// Somebody lists two servers of one company with its name written in two ways. RED when that company gets two of three voices.
#[test]
fn an_operator_has_one_voice_however_its_name_is_written() {
    let why = refused(these(&[
        ("Example", "a.example.com"),
        ("example ", "b.example.com"),
        ("two", "time.two.example"),
    ]));
    assert_eq!(why, "2 operators of time servers are too few");
}

/// RED when a list with a fault is taken for the one of the program, or for one with fewer servers: the status names what is wrong.
#[test]
fn a_list_with_a_fault_is_refused_as_a_whole() {
    let changed = |change: fn(&mut Vec<TimeServer>)| {
        let mut servers = three();
        change(&mut servers);
        servers
    };
    for (what, bad) in [
        (
            "two servers with one key",
            changed(|all| all[1].key = all[0].key),
        ),
        (
            "a key that anybody can sign for",
            changed(|all| {
                let mut one = [0; 32];
                one[0] = 1;
                all[0].key = TimeKey::from_bytes(one);
            }),
        ),
        ("no operator", changed(|all| all[0].operator = " ".into())),
        ("nobody", Vec::new()),
    ] {
        assert!(!refused(bad).is_empty(), "{what}");
    }
    let good = TimeServers::These(three());
    assert!(matches!(
        listed(Some(&good), BuildKind::Release),
        Listed::Servers(_)
    ));
}

/// The operator signs a map, and every server can work with the list in it. RED when the map lets a list pass that the program then
/// refuses: all servers of the cluster would stand without a time at once.
#[test]
fn a_list_that_a_map_may_have_is_good_for_the_program() {
    assert_eq!(time_servers::MAX_SERVERS, MAX_SERVERS);
    assert_eq!(time_servers::MIN_OPERATORS, MIN_OPERATORS);
    let named = TimeServers::These(fixture::time_servers());
    assert_eq!(named.check(), Ok(()));
    let Listed::Servers(servers) = listed(Some(&named), BuildKind::Release) else {
        panic!("{:?}", listed(Some(&named), BuildKind::Release));
    };
    assert_eq!(servers.list().operators(), 3);
}

/// A new cluster names no time servers of its own, and a server that has just been installed has no map yet. RED when a key in the list of
/// the program has a typing error, when two of its servers belong to one operator, or when a server at a customer trusts the clock of its
/// own machine.
#[test]
fn without_a_list_of_its_own_a_cluster_asks_three_operators() {
    for named in [None, Some(&TimeServers::OfTheProgram)] {
        let Listed::Servers(servers) = listed(named, BuildKind::Release) else {
            panic!("{:?}", listed(named, BuildKind::Release));
        };
        assert_eq!(servers.list().operators(), 3);
        assert_eq!(listed(named, BuildKind::Dev), Listed::OwnMachine);
    }
}
