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
