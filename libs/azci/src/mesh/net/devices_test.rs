use super::*;
use crate::mesh::net::{
    keys::{Identity, Owner},
    scratch,
};
use serde_json::json;

fn member(name: &str) -> Device {
    Device::of(&Identity::generate().unwrap(), name, ROLE_MEMBER)
}

#[test]
fn a_new_mesh_is_the_founder_alone_and_loads_again() {
    let keep1 = scratch("devices-found");
    let home = Home::at(keep1.to_path_buf());
    let (owner, founder) = (Owner::generate().unwrap(), Identity::generate().unwrap());
    let signed = found(&home, &owner, &founder, "pc").unwrap();
    assert_eq!(signed.list.epoch, 1);
    assert_eq!(signed.list.devices.len(), 1);
    assert_eq!(signed.list.devices[0].role, ROLE_FOUNDER);
    assert_eq!(load(&home).unwrap().unwrap().list, signed.list);
}

#[test]
fn adding_raises_the_epoch_and_keeps_names_distinct() {
    let keep2 = scratch("devices-add");
    let home = Home::at(keep2.to_path_buf());
    let (owner, founder) = (Owner::generate().unwrap(), Identity::generate().unwrap());
    let mut list = found(&home, &owner, &founder, "pc").unwrap().list;
    list.add(member("mac")).unwrap();
    list.add(member("mac")).unwrap();
    assert_eq!(list.epoch, 3);
    let names: Vec<&str> = list.devices.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["pc", "mac", "mac-2"]);
    assert!(list.devices.iter().skip(1).all(|d| d.role == ROLE_MEMBER), "whatever a device says, it joins as a member");
    let gone = list.remove("mac-2").unwrap();
    assert_eq!(gone.name, "mac-2");
    assert_eq!(list.epoch, 4);
    assert!(list.remove("pc").is_err(), "the founder is not revoked");
    assert!(list.remove("nobody").is_err());
}

#[test]
fn the_list_has_a_cap() {
    let owner = Owner::generate().unwrap();
    let founder = Identity::generate().unwrap();
    let mut list = List::new(&owner, &founder, "pc");
    let one = member("m");
    for number in 0..MAX_DEVICES - 1 {
        let mut device = one.clone();
        device.id = format!("{number:064x}");
        list.add(device).unwrap();
    }
    let mut over = one.clone();
    over.id = format!("{:064x}", 999);
    assert!(list.add(over).unwrap_err().contains("the most"));
}

#[test]
fn a_member_takes_a_list_only_from_the_owner_and_only_with_a_higher_epoch() {
    let keep3 = scratch("devices-founder");
    let keep4 = scratch("devices-member");
    let (founder_home, member_home) = (Home::at(keep3.to_path_buf()), Home::at(keep4.to_path_buf()));
    let (owner, founder) = (Owner::generate().unwrap(), Identity::generate().unwrap());
    let first = found(&founder_home, &owner, &founder, "pc").unwrap();
    let mut list = first.list.clone();
    list.add(member("mac")).unwrap();
    let second = commit(&founder_home, &owner, &list).unwrap();
    assert!(commit(&founder_home, &owner, &list).is_err(), "the founder does not sign the same epoch twice");

    // a machine that joins takes the first list once, then only a higher epoch
    assert_eq!(accept(&member_home, &first.envelope).unwrap().list.epoch, 1);
    assert!(accept(&member_home, &first.envelope).is_err(), "equal epoch");
    assert_eq!(accept(&member_home, &second.envelope).unwrap().list.epoch, 2);
    assert!(accept(&member_home, &first.envelope).is_err(), "lower epoch");
    let (offered, kept) = offer(&member_home, &first.envelope).unwrap();
    assert_eq!((offered.epoch, kept), (1, false), "an old list is no error to offer, and is not kept");
    assert_eq!(load(&member_home).unwrap().unwrap().list.epoch, 2);

    // another owner, a higher epoch
    let (stranger, other) = (Owner::generate().unwrap(), Identity::generate().unwrap());
    let mut forged = List::new(&stranger, &other, "evil");
    forged.epoch = 50;
    let envelope = forged.sign(&stranger).unwrap();
    assert!(accept(&member_home, &envelope).unwrap_err().contains("another owner"));

    // the right owner's list with a changed body
    let mut tampered = second.envelope.clone();
    let body = tampered["body"].as_str().unwrap().to_string();
    let flipped = if body.starts_with('7') { format!("6{}", &body[1..]) } else { format!("7{}", &body[1..]) };
    tampered["body"] = json!(flipped);
    assert!(accept(&member_home, &tampered).is_err());
}

#[test]
fn names_are_made_safe() {
    assert_eq!(clean_name("My Mac (2)"), "My-Mac--2");
    assert_eq!(clean_name("../../etc"), "etc");
    assert_eq!(clean_name("..."), "machine");
    assert_eq!((clean_name("here"), clean_name("-local-")), ("here-machine".to_string(), "local-machine".to_string()), "azci's words for the machine it runs on");
    assert_eq!(clean_name(&"a".repeat(200)).len(), 48);
}

#[test]
fn a_network_has_a_name_in_the_signed_list_and_an_id_of_its_owner() {
    let keep5 = scratch("devices-name");
    let home = Home::at(keep5.to_path_buf());
    let (owner, founder) = (Owner::generate().unwrap(), Identity::generate().unwrap());
    let signed = found_named(&home, &owner, &founder, "pc", "home").unwrap();
    assert_eq!(signed.list.name, "home");
    let again = load(&home).unwrap().unwrap();
    assert_eq!(again.list.name, "home");
    assert_eq!(again.list.short_id().len(), SHORT_ID);
    assert!(again.list.id().starts_with(&again.list.short_id()) && again.list.id().len() >= 32);
    assert_eq!(again.list.id(), network_id(&again.list.owner_keys));
    let info: Value = serde_json::from_slice(&std::fs::read(home.network_file()).unwrap()).unwrap();
    assert_eq!(info["name"], "home");
    assert_eq!(info["id"], again.list.short_id().as_str());
    let other = List::new(&Owner::generate().unwrap(), &founder, "pc");
    assert_ne!(other.id(), again.list.id(), "another owner is another network");
    let mut list = again.list.clone();
    list.add(member("mac")).unwrap();
    assert_eq!(commit(&home, &owner, &list).unwrap().list.name, "home", "the name goes on in every later list");
}

#[test]
fn a_list_without_a_name_is_the_network_mesh_and_a_name_that_is_no_name_is_refused() {
    let (owner, founder) = (Owner::generate().unwrap(), Identity::generate().unwrap());
    let list = List::new(&owner, &founder, "pc");
    let signed_with = |name: Option<Value>| {
        let mut value: Value = serde_json::from_slice(&list.body()).unwrap();
        value.as_object_mut().unwrap().remove("name");
        if let Some(name) = name {
            value["name"] = name;
        }
        let body = serde_json::to_vec(&value).unwrap();
        let signature = owner.sign(DOMAIN_LIST, &body).unwrap();
        json!({"v": 1, "body": hex(&body), "sig": hex(&signature)})
    };
    assert_eq!(List::open(&signed_with(None), None).unwrap().name, "mesh");
    assert_eq!(List::open(&signed_with(Some(json!("office"))), None).unwrap().name, "office");
    for bad in [json!("ci.azlin.io"), json!("a/b"), json!(5), json!("A"), json!("x".repeat(40))] {
        let why = List::open(&signed_with(Some(bad.clone())), None).unwrap_err();
        assert!(why.contains("network"), "{bad}: {why}");
    }
}

#[test]
fn the_verify_keys_of_the_network_are_those_of_the_members_of_the_current_list() {
    let keep6 = scratch("devices-verify-keys");
    let home = Home::at(keep6.to_path_buf());
    assert_eq!(member_verify_keys(&home).unwrap(), Vec::new(), "a machine outside every mesh has an empty list of keys");
    let (owner, pc_identity, other) = (Owner::generate().unwrap(), Identity::generate().unwrap(), Identity::generate().unwrap());
    let mut list = found(&home, &owner, &pc_identity, "pc").unwrap().list;
    assert_eq!(member_verify_keys(&home).unwrap(), vec![pc_identity.verify.clone()]);
    list.add(Device::of(&other, "mac", ROLE_MEMBER)).unwrap();
    commit(&home, &owner, &list).unwrap();
    assert_eq!(member_verify_keys(&home).unwrap(), vec![pc_identity.verify.clone(), other.verify.clone()]);
    list.remove("mac").unwrap();
    commit(&home, &owner, &list).unwrap();
    assert_eq!(member_verify_keys(&home).unwrap(), vec![pc_identity.verify.clone()], "the key of a removed member leaves the list");
}

#[test]
fn the_short_id_is_twelve_digits_of_the_network_id_and_is_the_same_in_the_file_of_the_folder() {
    assert_eq!(SHORT_ID, 12, "48 bits of the id: a look-alike owner key takes long to grind");
    let keep7 = scratch("devices-short-id");
    let home = Home::at(keep7.to_path_buf());
    let (owner, first) = (Owner::generate().unwrap(), Identity::generate().unwrap());
    let signed = found_named(&home, &owner, &first, "pc", "home").unwrap();
    let (short, long) = (signed.list.short_id(), signed.list.id());
    assert_eq!(short.len(), 12);
    assert_eq!(long.len(), 96, "the id is the 48 bytes of a hash, written in hex");
    assert!(long.starts_with(&short));
    let info: Value = serde_json::from_slice(&std::fs::read(home.network_file()).unwrap()).unwrap();
    assert_eq!(info["id"], short.as_str());
}
