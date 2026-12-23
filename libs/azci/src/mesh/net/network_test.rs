use super::*;
use crate::scratch::Held;
use crate::mesh::net::{
    keys::{Identity, Owner},
    scratch,
};

/// A home with a network of this name: this machine holds the owner key.
fn home_in(folder: &str, network: &str) -> Held<Home> {
    let keep1 = scratch(folder);
    let home = Home::at(keep1.to_path_buf());
    let identity = keys::load_or_create(&home).unwrap();
    let owner = keys::create_owner(&home).unwrap();
    devices::found_named(&home, &owner, &identity, "pc", network).unwrap();
    Held::new(home, keep1)
}

#[test]
fn the_summary_names_the_network_its_short_id_and_its_machines() {
    let home = home_in("network-summary", "home");
    let have = summary(&home).unwrap().unwrap();
    assert_eq!((have.name.as_str(), have.machines, have.owner_here), ("home", 1, true));
    assert_eq!(have.id.len(), devices::SHORT_ID);
    assert_eq!(have.line(), format!("home (id {}), 1 machine", have.id));
    let mut list = client::my_list(&home).unwrap().list;
    list.add(devices::Device::of(&Identity::generate().unwrap(), "mac", devices::ROLE_MEMBER)).unwrap();
    devices::commit(&home, &keys::load_owner(&home).unwrap().unwrap(), &list).unwrap();
    assert_eq!(summary(&home).unwrap().unwrap().line(), format!("home (id {}), 2 machines", have.id));
}

#[test]
fn a_machine_in_no_network_has_no_summary() {
    let keep2 = scratch("network-none");
    let home = Home::at(keep2.to_path_buf());
    assert!(summary(&home).unwrap().is_none());
}

#[test]
fn the_selection_takes_the_own_network_in_any_case_and_the_hosted_one_with_its_line() {
    let own = Some(("office".to_string(), "a1b2c3".to_string()));
    for asked in ["office", "Office", "OFFICE"] {
        assert_eq!(check_selected_in(asked, own.clone()), Ok(()), "{asked}");
    }
    let other = check_selected_in("home", own.clone()).unwrap_err();
    assert_eq!(other, "This machine is in office; -n takes office or ci.azlin.io");
    for hosted in ["ci.azlin.io", "CI.AZLIN.IO", "x.azlin.io"] {
        assert_eq!(check_selected_in(hosted, own.clone()), Err(names::HOSTED_LINE.to_string()), "{hosted}");
        assert_eq!(check_selected_in(hosted, None), Err(names::HOSTED_LINE.to_string()), "{hosted}");
    }
    assert!(check_selected_in("home", None).unwrap_err().contains("in no network"));
}

#[test]
fn an_address_is_an_id_and_an_ip_and_a_port() {
    let id = Identity::generate().unwrap().id_hex();
    let direct = parse_at(&format!("{id}@192.168.1.5:7477")).unwrap();
    assert_eq!(direct.addr.to_string(), "192.168.1.5:7477");
    assert_eq!(direct.id.to_string(), id);
    for bad in ["", "192.168.1.5:7477", &format!("{id}@192.168.1.5"), &format!("{id}@nowhere:7477"), "xyz@192.168.1.5:7477", &format!("@{id}")] {
        assert!(parse_at(bad).is_err(), "{bad}");
    }
    assert!(parse_at("192.168.1.5:7477").unwrap_err().contains("ID@IP:PORT"));
}

#[test]
fn the_block_names_the_network_and_the_move_and_the_short_id_answers_without_a_terminal() {
    let about = Announced { name: "home".to_string(), id: "a1b2c3".to_string(), members: 2, machine: "pc".to_string(), device: "9c8a62b5".repeat(8) };
    assert_eq!(about.joining_line(), "Joining home (id a1b2c3) through device 9c8a62b5...");
    // the typed id is the answer, with or without a network of this machine
    assert_eq!(confirmation(Some("a1b2c3"), None, true)(&about), Ok(()));
    assert_eq!(confirmation(Some("a1b2c3"), Some(("office".to_string(), "d4e5f6".to_string())), true)(&about), Ok(()));
    // a test run has no terminal on its input: no id, no join
    if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        let why = confirmation(None, None, true)(&about).unwrap_err();
        assert!(why.contains("--id a1b2c3"), "{why}");
        let why = confirmation(Some("ffffff"), None, true)(&about).unwrap_err();
        assert!(why.contains("--id a1b2c3"), "{why}");
    }
}

#[test]
fn the_last_machine_that_leaves_ends_the_network_and_keeps_its_owner_key_under_the_name() {
    let home = home_in("network-leave-last", "home");
    let have = summary(&home).unwrap().unwrap();
    let lines = leave_here(None, &home, &have).unwrap();
    assert!(lines[0].contains("ends with its last machine"), "{lines:?}");
    assert!(devices::load(&home).unwrap().is_none());
    assert!(!home.network_file().exists() && !home.owner_key_file().exists());
    let kept = home.dir.join(format!("owner-home-{}.key", have.id));
    assert!(kept.is_file(), "{}", kept.display());
    assert!(Owner::parse(&std::fs::read_to_string(kept).unwrap()).is_ok(), "the key kept is a key");
    // the machine can create another network
    let again = keys::create_owner(&home).unwrap();
    devices::found_named(&home, &again, &keys::load_or_create(&home).unwrap(), "pc", "office").unwrap();
    assert_eq!(summary(&home).unwrap().unwrap().name, "office");
}

#[test]
fn the_machine_with_the_owner_key_may_leave_while_others_stay() {
    let home = home_in("network-leave-key", "home");
    let mut list = client::my_list(&home).unwrap().list;
    list.add(devices::Device::of(&Identity::generate().unwrap(), "mac", devices::ROLE_MEMBER)).unwrap();
    devices::commit(&home, &keys::load_owner(&home).unwrap().unwrap(), &list).unwrap();
    let have = summary(&home).unwrap().unwrap();
    let lines = leave_here(None, &home, &have).unwrap();
    assert!(lines[0].contains("the other machines keep their list"), "{lines:?}");
    assert!(devices::load(&home).unwrap().is_none());
}

#[test]
fn only_the_id_of_the_network_joins_it() {
    assert!(answered_with_the_id("a1b2c3\n", "a1b2c3"));
    assert!(answered_with_the_id(" A1B2C3 ", "a1b2c3"));
    for answer in ["y", "yes\n", "", "a1b2c4"] {
        assert!(!answered_with_the_id(answer, "a1b2c3"), "{answer}");
    }
}

#[test]
fn a_member_that_was_removed_is_removed_also_when_the_others_cannot_be_reached() {
    let home = home_in("network-remove", "home");
    let mut list = client::my_list(&home).unwrap().list;
    for name in ["mac", "box"] {
        list.add(devices::Device::of(&Identity::generate().unwrap(), name, devices::ROLE_MEMBER)).unwrap();
    }
    let before = devices::commit(&home, &keys::load_owner(&home).unwrap().unwrap(), &list).unwrap().list.epoch;
    let keep = scratch("network-remove-store");
    let store = Store { root: keep.to_path_buf() };
    std::fs::create_dir_all(&store.root).unwrap();
    std::fs::write(settings::file(&store), "[mesh]\nrelay = \"https://[\"\n").unwrap();
    let removed = remove_member(&store, &home, "mac").unwrap();
    assert_eq!((removed.name.as_str(), removed.epoch), ("mac", before + 1));
    assert_eq!(removed.handed_to.len(), 1);
    let (name, outcome) = &removed.handed_to[0];
    assert_eq!(name, "box");
    assert!(outcome.as_ref().unwrap_err().contains("relay"), "{outcome:?}");
    assert!(client::my_list(&home).unwrap().list.devices.iter().all(|d| d.name != "mac"));
}

#[test]
fn a_member_becomes_an_agent_also_when_the_others_cannot_be_reached() {
    let home = home_in("network-role", "home");
    let mut list = client::my_list(&home).unwrap().list;
    list.add(devices::Device::of(&Identity::generate().unwrap(), "helper", devices::ROLE_MEMBER)).unwrap();
    let before = devices::commit(&home, &keys::load_owner(&home).unwrap().unwrap(), &list).unwrap().list.epoch;
    let keep = scratch("network-role-store");
    let store = Store { root: keep.to_path_buf() };
    std::fs::create_dir_all(&store.root).unwrap();
    std::fs::write(settings::file(&store), "[mesh]\nrelay = \"https://[\"\n").unwrap();
    let role = || client::my_list(&home).unwrap().list.devices.iter().find(|d| d.name == "helper").unwrap().role.clone();

    let (name, epoch, handed_to) = change_role(&store, &home, "helper", devices::ROLE_AGENT).unwrap();
    assert_eq!((name.as_str(), epoch, role().as_str()), ("helper", before + 1, devices::ROLE_AGENT));
    assert!(handed_to[0].1.is_err(), "{handed_to:?}");
    assert_eq!(change_role(&store, &home, "helper", devices::ROLE_AGENT).unwrap(), ("helper".to_string(), before + 1, Vec::new()), "it is one already");
    assert!(change_role(&store, &home, "pc", devices::ROLE_AGENT).unwrap_err().contains("owner key"));
    assert!(change_role(&store, &home, "helper", devices::ROLE_FOUNDER).unwrap_err().contains("not a role"));
    assert!(change_role(&store, &home, "nobody", devices::ROLE_AGENT).unwrap_err().contains("no member"));

    std::fs::remove_file(home.owner_key_file()).unwrap();
    assert!(change_role(&store, &home, "helper", devices::ROLE_MEMBER).unwrap_err().contains("owner key"));
    assert_eq!(role(), devices::ROLE_AGENT);
}
