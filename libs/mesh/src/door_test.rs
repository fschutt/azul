use std::{fs, net::Ipv6Addr};

use azul_crypto::rng::OsRng;

use super::*;
use crate::help::{door, door as help_door, id, keys, server, Folder, KIND, NOW};

#[test]
fn strangers_find_a_limit_for_each_address_and_in_all_and_servers_still_get_in() {
    let folder = Folder::new("door");
    let (public, secret) = keys();
    let kept = Arc::new(Kept::new(&folder.path().join("servers"), KIND, "main", public));
    let change = kept.found(&secret, NOW, &mut OsRng, |list| {
        for (name, number, last) in [("a", 1, [10, 11]), ("b", 2, [12, 12]), ("c", 3, [13, 13]), ("d", 4, [14, 14])] {
            let addresses = last.map(|last| SocketAddr::from(([203, 0, 113, last], 443))).to_vec();
            list.put(crate::list::Server { addresses, ..server(name, id(number)) });
        }
        Ok::<(), std::convert::Infallible>(())
    });
    drop(change.unwrap());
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
    places.extend((0..MOST_NOT_KNOWN).map(|_| door.enter(Caller::NotKnown).unwrap()));
    assert!(matches!(door.enter(Caller::NotKnown), Err(Full::Strangers)), "over relays there are other places, and an end as well");
    // The server a from its two addresses.
    places.extend((0..MOST_FROM_SERVER).map(|number| door.enter(at(if number % 2 == 0 { "203.0.113.10" } else { "203.0.113.11" })).unwrap()));
    assert!(matches!(door.enter(at("203.0.113.11")), Err(Full::ThisAddress)), "it counts as one server");
    assert_eq!(door.count(), MOST_STRANGERS + MOST_NOT_KNOWN + MOST_FROM_SERVER);
    // All others take every place, and the server that comes last gets in all the same, once.
    places.extend((0..MOST - MOST_STRANGERS - MOST_NOT_KNOWN - MOST_FROM_SERVER).map(|_| door.enter(at("203.0.113.13")).unwrap()));
    assert_eq!(door.count(), MOST);
    assert!(matches!(door.enter(at("203.0.113.13")), Err(Full::All)));
    places.push(door.enter(at("203.0.113.14")).unwrap());
    assert!(matches!(door.enter(at("203.0.113.14")), Err(Full::All)));
    // Taken out of the list, it is a stranger.
    fs::remove_file(folder.path().join("servers")).unwrap();
    assert!(matches!(door.enter(at("203.0.113.10")), Err(Full::Strangers)));
    drop(places);
    assert_eq!(door.count(), 0);
}

/// A machine behind a router, whose address is in no list, while strangers hold every place that strangers can have.
#[test]
fn a_server_that_proved_itself_once_is_no_stranger_there() {
    let folder = Folder::new("proved");
    let (public, secret) = keys();
    let kept = Arc::new(Kept::new(&folder.path().join("servers"), KIND, "main", public));
    let put = kept.found(&secret, NOW, &mut OsRng, |list| {
        list.put(server("a", id(1)));
        Ok::<(), std::convert::Infallible>(())
    });
    drop(put.unwrap());
    let door = door(&kept);
    let at = |last: u8| Caller::At(IpAddr::from([198, 51, 100, last]));
    door.enter(at(1)).unwrap().proved("main", &id(1));
    // It proves itself again and again, and is remembered from the last time on.
    let first = lock(&door.0.proved).values().next().unwrap().2;
    door.enter(at(1)).unwrap().proved("main", &id(1));
    assert!(lock(&door.0.proved).values().next().unwrap().2 > first);
    door.enter(at(2)).unwrap().proved("main", &id(9));
    let _strangers: Vec<Place> = (0..MOST_STRANGERS as u8).map(|number| door.enter(at(100 + number)).unwrap()).collect();
    assert!(door.enter(at(1)).is_ok());
    assert!(matches!(door.enter(at(2)), Err(Full::Strangers)), "whoever is no member is not remembered as one");
    // Somebody behind the same router takes all its places, and it still gets in from the address in the list.
    let _others: Vec<Place> = (0..MOST_FROM_SERVER).map(|_| door.enter(at(1)).unwrap()).collect();
    assert!(matches!(door.enter(at(1)), Err(Full::ThisAddress)));
    let _listed = door.enter(Caller::At("203.0.113.10".parse().unwrap())).unwrap();
    assert!(matches!(door.enter(Caller::At("203.0.113.10".parse().unwrap())), Err(Full::ThisAddress)));
    // It moves about, and only its last places count.
    drop(door);
    let door = help_door(&kept);
    for last in 1..=5 {
        door.enter(at(last)).unwrap().proved("main", &id(1));
    }
    assert_eq!(lock(&door.0.proved).len(), MOST_REMEMBERED);
    let change = kept.change(&secret, NOW, &mut OsRng, |list| {
        drop(list.take_out("a"));
        Ok::<(), std::convert::Infallible>(())
    });
    drop(change.unwrap());
    assert!(matches!(door.from(at(5)), (Source::Stranger(_), Some(_))), "taken out, it is a stranger there");
}
