use std::{fs, net::Ipv6Addr};

use azul_crypto::rng::OsRng;

use super::*;
use crate::help::{door, id, keys, server, Folder, NOW};

#[test]
fn strangers_find_a_limit_for_each_address_and_in_all_and_servers_still_get_in() {
    let folder = Folder::new("door");
    let (public, secret) = keys();
    let kept = Arc::new(Kept::new(&folder.path().join("servers"), "main", public));
    let change = kept.change(&secret, NOW, &mut OsRng, |list| {
        list.put(server("a", id(1)));
        Ok::<(), std::convert::Infallible>(())
    });
    change.unwrap();
    let door = door(&kept);
    let at = |text: &str| Caller::At(text.parse().unwrap());
    let mut places: Vec<Place> = (0..MOST_FROM_STRANGER).map(|_| door.enter(at("198.51.100.7")).unwrap()).collect();
    assert!(matches!(door.enter(at("198.51.100.7")), Err(Full::ThisAddress)));
    assert!(matches!(door.enter(at("::ffff:198.51.100.7")), Err(Full::ThisAddress)), "the same address, written as one of IPv6");
    drop(places.pop());
    places.push(door.enter(at("198.51.100.7")).unwrap());
    // Whoever has one address of IPv6 has very many.
    let six = |last: u16| Caller::At(IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 0, 1, 0, 0, 0, last)));
    places.extend((1..=4).map(|last| door.enter(six(last)).unwrap()));
    assert!(matches!(door.enter(six(5)), Err(Full::ThisAddress)));
    for last in 0..MOST_STRANGERS - 8 {
        places.push(door.enter(at(&format!("192.0.2.{last}"))).unwrap());
    }
    assert!(matches!(door.enter(at("192.0.2.200")), Err(Full::Strangers)));
    assert!(matches!(door.enter(Caller::NotKnown), Err(Full::Strangers)));
    // The address that the list names.
    places.extend((0..MOST_FROM_SERVER).map(|_| door.enter(at("203.0.113.10")).unwrap()));
    assert!(matches!(door.enter(at("203.0.113.10")), Err(Full::ThisAddress)));
    assert_eq!(door.count(), MOST_STRANGERS + MOST_FROM_SERVER);
    // Taken out of the list, it is a stranger.
    fs::remove_file(folder.path().join("servers")).unwrap();
    assert!(matches!(door.enter(at("203.0.113.10")), Err(Full::Strangers)));
    drop(places);
    assert_eq!(door.count(), 0);
}
