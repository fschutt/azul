use std::net::Ipv4Addr;

use super::*;
use azlin_proto::units::ByteSize;

fn places() -> Arc<Places> {
    Places::new(&Limits {
        connections: 100,
        strangers: 20,
        strangers_of_one_address: 3,
        strangers_on_trust: 10,
        strangers_on_trust_of_one_address: 2,
        ..Limits::for_memory(ByteSize::gib(1))
    })
}

fn four(last: u8) -> IpAddr {
    Ipv4Addr::new(192, 0, 2, last).into()
}

fn come(places: &Arc<Places>, from: IpAddr, address: Address) -> Place {
    match places.enter(from, address) {
        Entry::Come(place) => place,
        other => panic!("{other:?}"),
    }
}

/// Somebody writes the address of another one on his packets and leaves them there. The other one is
/// asked to show that the address is his, and gets in. RED when one count holds for both.
#[test]
fn nobody_takes_the_places_of_another_ones_address() {
    let places = places();
    let _forged = [(); 2].map(|()| come(&places, four(1), Address::Written));
    let more = places.enter(four(1), Address::Written);
    assert!(matches!(more, Entry::ShowAddress), "{more:?}");
    let own = [(); 3].map(|()| come(&places, four(1), Address::Shown));
    let more = places.enter(four(1), Address::Shown);
    assert!(matches!(more, Entry::Full(Full::ThisAddress)), "{more:?}");
    drop(own);
    come(&places, four(1), Address::Shown);
}

#[test]
fn forged_addresses_leave_room_for_those_who_show_theirs() {
    let places = places();
    let _forged: Vec<Place> = (0..10)
        .map(|n| come(&places, four(n), Address::Written))
        .collect();
    let more = places.enter(four(99), Address::Written);
    assert!(matches!(more, Entry::ShowAddress), "{more:?}");
    let _shown: Vec<Place> = (100..110)
        .map(|n| come(&places, four(n), Address::Shown))
        .collect();
    let more = places.enter(four(110), Address::Shown);
    assert!(matches!(more, Entry::Full(Full::Strangers)), "{more:?}");
}

#[test]
fn who_has_said_who_he_is_makes_room_for_the_next_stranger() {
    let places = places();
    let mut known: Vec<Place> = (0..100)
        .map(|_| {
            let mut place = come(&places, four(1), Address::Shown);
            place.known();
            place
        })
        .collect();
    assert_eq!(places.count(), (100, 0));
    let more = places.enter(four(2), Address::Shown);
    assert!(matches!(more, Entry::Full(Full::Connections)), "{more:?}");
    known.pop();
    let stranger = come(&places, four(2), Address::Shown);
    assert_eq!(places.count(), (100, 1));
    drop((stranger, known));
    assert_eq!(places.count(), (0, 0));
    assert!(places.taken().by_address.is_empty(), "the table is empty");
}

#[test]
fn an_address_counts_for_whoever_has_it() {
    let same = |one: &str, two: &str| {
        ComesFrom::of(one.parse().unwrap()) == ComesFrom::of(two.parse().unwrap())
    };
    assert!(same("192.0.2.1", "::ffff:192.0.2.1"));
    assert!(same("2001:db8:1:2::1", "2001:db8:1:2:ffff::9"));
    assert!(!same("2001:db8:1:2::1", "2001:db8:1:3::1"));
    assert!(!same("192.0.2.1", "192.0.2.2"));
}
