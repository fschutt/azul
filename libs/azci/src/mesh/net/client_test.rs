use super::*;
use crate::mesh::net::{
    keys::{Identity, Owner},
    scratch,
};

#[test]
fn addresses_are_kept_by_id_and_capped() {
    let keep1 = scratch("client-hints");
    let home = Home::at(keep1.to_path_buf());
    assert!(hints_of(&home, "aa").is_empty());
    let addrs: Vec<SocketAddr> = (1..=20).map(|n| format!("192.168.1.{n}:4000").parse().unwrap()).collect();
    remember(&home, "aa", &addrs).unwrap();
    assert_eq!(hints_of(&home, "aa").len(), MAX_HINT_ADDRS);
    remember(&home, "bb", &addrs[..1]).unwrap();
    assert_eq!(hints_of(&home, "bb"), addrs[..1].to_vec());
    assert_eq!(hints_of(&home, "aa").len(), MAX_HINT_ADDRS, "another machine's addresses do not change these");
}

#[test]
fn the_other_members_are_found_by_name_or_alone() {
    let keep2 = scratch("client-targets");
    let home = Home::at(keep2.to_path_buf());
    assert!(targets(&home, "x").unwrap_err().contains("in no network"));
    let (owner, me, other) = (Owner::generate().unwrap(), Identity::generate().unwrap(), Identity::generate().unwrap());
    let mut list = devices::found(&home, &owner, &me, "pc").unwrap().list;
    assert!(target_named(&home, &me.id_hex(), None).unwrap_err().contains("only member"));
    list.add(devices::Device::of(&other, "mac", devices::ROLE_MEMBER)).unwrap();
    devices::commit(&home, &owner, &list).unwrap();
    let only = target_named(&home, &me.id_hex(), None).unwrap();
    assert_eq!((only.name.as_str(), only.role.as_str()), ("mac", "member"));
    assert_eq!(target_named(&home, &me.id_hex(), Some("mac")).unwrap().id, other.id_hex());
    assert_eq!(target_named(&home, &me.id_hex(), Some(&other.id_hex())).unwrap().name, "mac");
    assert!(target_named(&home, &me.id_hex(), Some("pc")).is_err(), "this machine is not a target of itself");
    assert!(target_named(&home, &me.id_hex(), Some("nobody")).is_err());
}

fn three_machines(home: &Home) -> (Identity, Identity, Identity, devices::List) {
    let (owner, me, mac, pc) = (Owner::generate().unwrap(), Identity::generate().unwrap(), Identity::generate().unwrap(), Identity::generate().unwrap());
    let mut list = devices::found(home, &owner, &me, "box").unwrap().list;
    list.add(devices::Device::of(&mac, "mac", devices::ROLE_MEMBER)).unwrap();
    list.add(devices::Device::of(&pc, "pc", devices::ROLE_MEMBER)).unwrap();
    (me, mac, pc, list)
}

#[test]
fn the_address_a_member_connected_from_goes_in_front_and_stays_once() {
    let keep11 = scratch("client-seen");
    let home = Home::at(keep11.to_path_buf());
    let (old, new): (SocketAddr, SocketAddr) = ("10.0.0.5:7477".parse().unwrap(), "203.0.113.9:7477".parse().unwrap());
    note_seen(&home, "aa", old).unwrap();
    note_seen(&home, "aa", new).unwrap();
    note_seen(&home, "aa", new).unwrap();
    note_seen(&home, "aa", old).unwrap();
    assert_eq!(hints_of(&home, "aa"), [old, new]);
    for unusable in ["0.0.0.0:7477", "203.0.113.9:0", "224.0.0.1:7477"] {
        note_seen(&home, "bb", unusable.parse().unwrap()).unwrap();
    }
    assert!(hints_of(&home, "bb").is_empty(), "an address that nothing answers at is left out");
}

#[test]
fn addresses_that_a_member_names_come_behind_the_ones_this_machine_saw() {
    let keep12 = scratch("client-take");
    let home = Home::at(keep12.to_path_buf());
    let (me, mac, pc, list) = three_machines(&home);
    let (seen, named): (SocketAddr, SocketAddr) = ("198.51.100.7:7477".parse().unwrap(), "203.0.113.2:7477".parse().unwrap());
    note_seen(&home, &mac.id_hex(), seen).unwrap();
    let given = json!({
        mac.id_hex(): [named.to_string(), seen.to_string(), "not an address", "0.0.0.0:7477", "203.0.113.3:0"],
        pc.id_hex(): ["203.0.113.4:7477"],
        me.id_hex(): ["203.0.113.5:7477"],
        "ffff": ["203.0.113.6:7477"],
    });
    take_hints(&home, &list, &me.id_hex(), Some(&given));
    assert_eq!(hints_of(&home, &mac.id_hex()), [seen, named]);
    assert_eq!(hints_of(&home, &pc.id_hex()), ["203.0.113.4:7477".parse::<SocketAddr>().unwrap()]);
    assert!(hints_of(&home, &me.id_hex()).is_empty(), "this machine is left out: it dials the others");
    assert!(hints_of(&home, "ffff").is_empty(), "a machine outside the list is left out");
    take_hints(&home, &list, &me.id_hex(), Some(&json!("not an object")));
    take_hints(&home, &list, &me.id_hex(), None);
    assert_eq!(hints_of(&home, &mac.id_hex()), [seen, named]);
}

#[test]
fn a_member_that_names_many_addresses_fills_no_more_than_the_cap() {
    let keep13 = scratch("client-take-cap");
    let home = Home::at(keep13.to_path_buf());
    let (me, mac, _pc, list) = three_machines(&home);
    let many: Vec<String> = (1..=30).map(|n| format!("203.0.113.{n}:7477")).collect();
    take_hints(&home, &list, &me.id_hex(), Some(&json!({ mac.id_hex(): many })));
    assert_eq!(hints_of(&home, &mac.id_hex()).len(), MAX_HINT_ADDRS);
    let seen: SocketAddr = "198.51.100.7:7477".parse().unwrap();
    note_seen(&home, &mac.id_hex(), seen).unwrap();
    assert_eq!(hints_of(&home, &mac.id_hex()).first(), Some(&seen), "what this machine saw goes in front, over the cap");
    assert_eq!(hints_of(&home, &mac.id_hex()).len(), MAX_HINT_ADDRS);
}

#[test]
fn the_addresses_for_a_message_are_those_of_the_other_members() {
    let keep14 = scratch("client-json");
    let home = Home::at(keep14.to_path_buf());
    let (me, mac, pc, list) = three_machines(&home);
    let (a, b): (SocketAddr, SocketAddr) = ("198.51.100.7:7477".parse().unwrap(), "203.0.113.4:7477".parse().unwrap());
    note_seen(&home, &mac.id_hex(), a).unwrap();
    note_seen(&home, &me.id_hex(), b).unwrap();
    let said = hints_json(&home, &list, &me.id_hex());
    assert_eq!(said, json!({ mac.id_hex(): [a.to_string()] }), "the machine itself and a member of unknown address are left out");
    note_seen(&home, &pc.id_hex(), b).unwrap();
    assert_eq!(hints_json(&home, &list, "").as_object().unwrap().len(), 3, "an empty name keeps every member");
}
