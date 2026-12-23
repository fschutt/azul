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
    let (owner, me, other) = (Owner::generate().unwrap(), Identity::generate().unwrap(), Identity::generate().unwrap());
    assert!(targets(&home, &me.id()).unwrap_err().contains("in no network"));
    let (network, _) = members::found(&home, &owner, &me, "pc", "home").unwrap();
    assert_eq!(target_named(&home, &me.id(), None).unwrap_err(), NoTarget::Alone);
    let _ = network.add(&owner, &Member::of(&other, "mac", Role::Member)).unwrap();
    let only = target_named(&home, &me.id(), None).unwrap();
    assert_eq!((only.name.as_str(), only.role, only.member, only.dial), ("mac", Role::Member, other.id(), Some(other.dial())));
    assert_eq!(target_named(&home, &me.id(), Some("mac")).unwrap().id, other.id_text());
    assert_eq!(target_named(&home, &me.id(), Some(&other.id_text())).unwrap().name, "mac");
    assert!(target_named(&home, &me.id(), Some("pc")).is_err(), "this machine is not a target of itself");
    assert_eq!(target_named(&home, &me.id(), Some("nobody")).unwrap_err(), NoTarget::NotInList("nobody".to_string()));
    let _ = network.add(&owner, &Member::of(&Identity::generate().unwrap(), "box", Role::Member)).unwrap();
    assert_eq!(target_named(&home, &me.id(), None).unwrap_err(), NoTarget::Several(vec!["box".to_string(), "mac".to_string()]));
    // a list that cannot be read is no word about the machine
    std::fs::write(home.members_file(), "not a list").unwrap();
    assert!(matches!(target_named(&home, &me.id(), Some("mac")), Err(NoTarget::NotRead(_))));
    // and neither is one whose network has lost its name
    std::fs::remove_file(home.network_file()).unwrap();
    assert!(matches!(target_named(&home, &me.id(), Some("mac")), Err(NoTarget::NotRead(why)) if why.contains("azci leave")));
    assert!(my_view(&home).unwrap_err().contains("azci leave"), "not \"in no network\"");
    std::fs::remove_file(home.members_file()).unwrap();
    assert_eq!(target_named(&home, &me.id(), Some("mac")).unwrap_err(), NoTarget::NoNetwork);
}

fn three_machines(home: &Home) -> (Identity, Identity, Identity, View) {
    let (owner, me, mac, pc) = (Owner::generate().unwrap(), Identity::generate().unwrap(), Identity::generate().unwrap(), Identity::generate().unwrap());
    let (network, _) = members::found(home, &owner, &me, "box", "home").unwrap();
    let _ = network.add(&owner, &Member::of(&mac, "mac", Role::Member)).unwrap();
    let (_, view) = network.add(&owner, &Member::of(&pc, "pc", Role::Member)).unwrap();
    (me, mac, pc, view)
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
    let (me, mac, pc, view) = three_machines(&home);
    let (seen, named): (SocketAddr, SocketAddr) = ("198.51.100.7:7477".parse().unwrap(), "203.0.113.2:7477".parse().unwrap());
    note_seen(&home, &mac.id_text(), seen).unwrap();
    let given = json!({
        mac.id_text(): [named.to_string(), seen.to_string(), "not an address", "0.0.0.0:7477", "203.0.113.3:0"],
        pc.id_text(): ["203.0.113.4:7477"],
        me.id_text(): ["203.0.113.5:7477"],
        "ffff": ["203.0.113.6:7477"],
    });
    take_hints(&home, &view, &me.id(), &given);
    assert_eq!(hints_of(&home, &mac.id_text()), [seen, named]);
    assert_eq!(hints_of(&home, &pc.id_text()), ["203.0.113.4:7477".parse::<SocketAddr>().unwrap()]);
    assert!(hints_of(&home, &me.id_text()).is_empty(), "this machine is left out: it dials the others");
    assert!(hints_of(&home, "ffff").is_empty(), "a machine outside the list is left out");
    take_hints(&home, &view, &me.id(), &json!("not an object"));
    take_hints(&home, &view, &me.id(), &Value::Null);
    assert_eq!(hints_of(&home, &mac.id_text()), [seen, named]);
}

/// A member could name the address of anybody as the one of another machine, and take the places of that machine at the listener from there.
#[test]
fn only_an_address_from_which_a_machine_proved_itself_counts_as_its_own() {
    let keep = scratch("client-seen-at");
    let home = Home::at(keep.to_path_buf());
    let (me, mac, pc, view) = three_machines(&home);
    let at = |text: &str| text.parse::<SocketAddr>().unwrap();
    note_seen(&home, &mac.id_text(), at("198.51.100.7:7477")).unwrap();
    remember(&home, &pc.id_text(), &[at("198.51.100.8:7477")]).unwrap();
    take_hints(&home, &view, &me.id(), &json!({mac.id_text(): ["203.0.113.2:7477"]}));
    assert_eq!(seen_at(&home, "198.51.100.7".parse().unwrap()), [mac.id()]);
    assert_eq!(seen_at(&home, "::ffff:198.51.100.7".parse().unwrap()), [mac.id()]);
    for told in ["203.0.113.2", "198.51.100.8"] {
        assert!(seen_at(&home, told.parse().unwrap()).is_empty(), "{told}");
    }
    // both machines are behind one router
    note_seen(&home, &pc.id_text(), at("198.51.100.7:7478")).unwrap();
    assert_eq!(seen_at(&home, "198.51.100.7".parse().unwrap()).len(), 2);
}

#[test]
fn a_member_that_names_many_addresses_fills_no_more_than_the_cap() {
    let keep13 = scratch("client-take-cap");
    let home = Home::at(keep13.to_path_buf());
    let (me, mac, _pc, view) = three_machines(&home);
    let many: Vec<String> = (1..=30).map(|n| format!("203.0.113.{n}:7477")).collect();
    take_hints(&home, &view, &me.id(), &json!({ mac.id_text(): many }));
    assert_eq!(hints_of(&home, &mac.id_text()).len(), MAX_HINT_ADDRS);
    let seen: SocketAddr = "198.51.100.7:7477".parse().unwrap();
    note_seen(&home, &mac.id_text(), seen).unwrap();
    assert_eq!(hints_of(&home, &mac.id_text()).first(), Some(&seen), "what this machine saw goes in front, over the cap");
    assert_eq!(hints_of(&home, &mac.id_text()).len(), MAX_HINT_ADDRS);
}

#[test]
fn the_addresses_for_a_message_are_those_of_the_other_members() {
    let keep14 = scratch("client-json");
    let home = Home::at(keep14.to_path_buf());
    let (me, mac, pc, view) = three_machines(&home);
    let (a, b): (SocketAddr, SocketAddr) = ("198.51.100.7:7477".parse().unwrap(), "203.0.113.4:7477".parse().unwrap());
    note_seen(&home, &mac.id_text(), a).unwrap();
    note_seen(&home, &me.id_text(), b).unwrap();
    let said = hints_json(&home, &view, &me.id());
    assert_eq!(said, json!({ mac.id_text(): [a.to_string()] }), "the machine itself and a member of unknown address are left out");
    note_seen(&home, &pc.id_text(), b).unwrap();
    assert_eq!(hints_json(&home, &view, &pc.id()).as_object().unwrap().len(), 2, "for the pc: the other two");
}
