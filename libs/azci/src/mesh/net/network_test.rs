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
    let _ = members::found(&home, &owner, &identity, "pc", network).unwrap();
    Held::new(home, keep1)
}

/// Adds machines of these names. The number of the list then.
fn grown(home: &Home, names: &[&str]) -> u64 {
    let (owner, (network, view)) = (keys::load_owner(home).unwrap().unwrap(), members::load(home).unwrap().unwrap());
    names.iter().fold(view.serial, |_, name| network.add(&owner, &members::Member::of(&Identity::generate().unwrap(), name, Role::Member)).unwrap().1.serial)
}

/// A store whose relay is no address, so this machine opens no connection.
fn store_without_a_way(name: &str) -> Held<Store> {
    let keep = scratch(name);
    let store = Store { root: keep.to_path_buf() };
    std::fs::create_dir_all(&store.root).unwrap();
    std::fs::write(settings::file(&store), "[mesh]\nrelay = \"https://[\"\n").unwrap();
    Held::new(store, keep)
}

#[test]
fn the_summary_names_the_network_its_short_id_and_its_machines() {
    let home = home_in("network-summary", "home");
    let have = summary(&home).unwrap().unwrap();
    assert_eq!((have.name.as_str(), have.machines, have.owner_here), ("home", 1, true));
    assert_eq!(have.id.len(), members::SHORT_ID);
    assert_eq!(have.line(), format!("home (id {}), 1 machine", have.id));
    grown(&home, &["mac"]);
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
    let id = Identity::generate().unwrap().dial().to_string();
    let At::Known(direct) = parse_at(&format!("{id}@192.168.1.5:7477")).unwrap() else { panic!("an id is named") };
    assert_eq!(direct.addr.to_string(), "192.168.1.5:7477");
    assert_eq!(direct.id.to_string(), id);
    for bad in ["", "192.168.1", "nowhere:7477", &format!("{id}@nowhere:7477"), "xyz@192.168.1.5:7477", &format!("@{id}")] {
        assert!(parse_at(bad).is_err(), "{bad}");
    }
    // an address alone is asked who answers there
    assert_eq!(parse_at("192.168.1.5:7000"), Ok(At::Asked("192.168.1.5:7000".parse().unwrap())));
    assert_eq!(parse_at("192.168.1.5"), Ok(At::Asked("192.168.1.5:7477".parse().unwrap())));
    assert_eq!(address_of(&format!("{id}@192.168.1.5")).unwrap().to_string(), "192.168.1.5:7477");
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
    let have = current(&home).unwrap().unwrap();
    let (lines, told) = leave_here(None, &home, &have).unwrap();
    assert_eq!(told, Told::NobodyToTell);
    assert!(lines[0].contains("ends with its last machine"), "{lines:?}");
    assert!(members::load(&home).unwrap().is_none());
    assert!(![home.network_file(), home.members_file(), home.member_keys_file(), home.owner_key_file(), home.key_file()].iter().any(|file| file.exists()));
    let kept = home.dir.join(format!("owner-home-{}.key", have.id()));
    assert!(kept.is_file(), "{}", kept.display());
    assert!(Owner::parse(&std::fs::read_to_string(kept).unwrap()).is_ok(), "the key kept is a key");
    // the machine can create another network
    let again = keys::create_owner(&home).unwrap();
    let _ = members::found(&home, &again, &keys::load_or_create(&home).unwrap(), "pc", "office").unwrap();
    assert_eq!(summary(&home).unwrap().unwrap().name, "office");
}

#[test]
fn the_machine_with_the_owner_key_may_leave_while_others_stay() {
    let home = home_in("network-leave-key", "home");
    grown(&home, &["mac"]);
    let have = current(&home).unwrap().unwrap();
    let (lines, told) = leave_here(None, &home, &have).unwrap();
    assert_eq!(told, Told::NobodyToTell);
    assert!(lines[0].contains("the other machines keep their list"), "{lines:?}");
    assert!(members::load(&home).unwrap().is_none());
}

/// Such a machine can do nothing else: every other word needs the list. It cannot know who holds the owner key, and it says that nobody was told.
#[test]
fn a_machine_whose_list_is_gone_or_damaged_still_leaves_and_says_that_nobody_was_told() {
    for (name, damage) in [("gone", None), ("damaged", Some("not a list"))] {
        let home = home_in(&format!("network-leave-{name}"), "home");
        std::fs::remove_file(home.owner_key_file()).unwrap();
        let id = summary(&home).unwrap().unwrap().id;
        match damage {
            None => std::fs::remove_file(home.members_file()).unwrap(),
            Some(text) => std::fs::write(home.members_file(), text).unwrap(),
        }
        assert!(summary(&home).is_err(), "{name}");
        let have = current(&home).unwrap().unwrap();
        assert!(matches!(have, Current::NoList { .. }) && (have.name(), have.id()) == ("home", id.as_str()), "{name}");
        let (lines, told) = leave_here(None, &home, &have).unwrap();
        assert!(matches!(&told, Told::NotTold { end: End::NotDone, .. }), "{name}: {told:?}");
        assert!(lines[0].contains("nobody was told") && lines[0].contains("azci network remove"), "{name}: {lines:?}");
        assert!(current(&home).unwrap().is_none(), "{name}: it is in no network now");
        assert!(![home.network_file(), home.members_file(), home.key_file()].iter().any(|file| file.exists()), "{name}");
    }
}

/// The file that names the network is gone, by a clean-up for example, and the others are there. The machine runs no job then, and every word says why and what
/// helps.
#[test]
fn a_machine_that_lost_the_name_of_its_network_says_so_and_leaves() {
    for keeps_owner_key in [false, true] {
        let home = home_in(if keeps_owner_key { "network-unnamed-owner" } else { "network-unnamed" }, "home");
        assert!(status_line_in(&home).unwrap().starts_with("network: home (id "));
        if !keeps_owner_key {
            std::fs::remove_file(home.owner_key_file()).unwrap();
        }
        std::fs::remove_file(home.network_file()).unwrap();
        assert!(current(&home).unwrap().is_none());
        assert_eq!(Unnamed::of(&home), Ok(Unnamed::Rest));
        let line = status_line_in(&home).unwrap();
        assert!(["network.json", "no job runs here", "azci join", "azci leave"].iter().all(|part| line.contains(part)), "{line}");

        let id = keys::load_owner(&home).unwrap().map(|owner| members::network_id(&owner.verify)[..members::SHORT_ID].to_string());
        let (lines, told) = leave_rest(&home, "it is gone".to_string()).unwrap();
        assert!(!home.owner_key_file().exists(), "with it this machine would count as the owner of the next network");
        if let Some(id) = id {
            assert_eq!(told, Told::NobodyToTell);
            let kept = home.dir.join(format!("owner-{id}.key"));
            assert!(kept.is_file() && lines[0].contains(&kept.display().to_string()), "{lines:?}");
        } else {
            assert!(matches!(told, Told::NotTold { end: End::NotDone, .. }), "{told:?}");
            assert!(lines[0].contains("azci network remove"), "{lines:?}");
        }
        assert_eq!(Unnamed::of(&home), Ok(Unnamed::Nothing));
        assert!(!home.key_file().exists(), "the network may have its keys as taken out");
        assert_eq!(status_line_in(&home), None);
    }
}

/// Such a machine runs no job until a person says `azci leave`, and that word has to work.
#[test]
fn a_network_whose_files_are_damaged_is_left_with_one_word() {
    let home = home_in("network-damaged", "home");
    std::fs::write(home.network_file(), "{\"v\":2,\"na").unwrap();
    std::fs::write(home.owner_key_file(), "half a key").unwrap();
    for said in [status_line_in(&home).unwrap(), current(&home).map(|_| ()).unwrap_err(), summary(&home).map(|_| ()).unwrap_err()] {
        assert!(said.contains("azci leave") && said.contains("network.json"), "{said}");
    }
    let Leaving { lines, told, network } = leave_any(None, &home).unwrap().unwrap();
    assert_eq!((told, network), (Told::NobodyToTell, None));
    assert!(lines[0].contains("is kept in"), "{lines:?}");
    assert!(![home.network_file(), home.key_file(), home.owner_key_file(), home.members_file()].iter().any(|file| file.exists()));
    let kept: Vec<String> = std::fs::read_dir(&home.dir).unwrap().map(|file| file.unwrap().file_name().into_string().unwrap()).filter(|name| name.starts_with(keys::UNREAD_OWNER)).collect();
    let [kept] = kept.as_slice() else { panic!("one owner key was here: {kept:?}") };
    assert_eq!(std::fs::read_to_string(home.dir.join(kept)).unwrap(), "half a key");
    assert!(lines[0].contains("could not be read"), "{lines:?}");
    assert!(leave_any(None, &home).unwrap().is_none(), "it is in no network now");
    // a leave that broke off before its last step is done again
    std::fs::rename(home.dir.join(kept), home.owner_key_file()).unwrap();
    assert_eq!(leave_any(None, &home).unwrap().unwrap().told, Told::NobodyToTell);
    assert!(!home.owner_key_file().exists());
    // and it makes one again
    let owner = keys::create_owner(&home).unwrap();
    let _ = members::found(&home, &owner, &keys::load_or_create(&home).unwrap(), "pc", "home").unwrap();
    assert_eq!(summary(&home).unwrap().unwrap().name, "home");
}

/// Its own key file is damaged, and the one with the name is not: joining says what is wrong, and leaving works.
#[test]
fn a_machine_whose_own_keys_cannot_be_read_says_so_and_leaves() {
    let home = home_in("network-damaged-key", "home");
    std::fs::write(home.key_file(), "half a key").unwrap();
    let why = before_joining(&home).map(|_| ()).unwrap_err();
    assert_eq!(why, current(&home).map(|_| ()).unwrap_err(), "the error of the key, not advice about the network");
    let Leaving { told, network, .. } = leave_any(None, &home).unwrap().unwrap();
    assert_eq!((told, network.map(|(name, _)| name)), (Told::NobodyToTell, Some("home".to_string())));
    assert!(![home.network_file(), home.key_file(), home.owner_key_file(), home.members_file()].iter().any(|file| file.exists()));
}

/// The owner key and the list are here, so a damaged file with the name costs nobody the network.
#[test]
fn the_machine_with_the_owner_key_makes_a_damaged_file_with_the_name_again() {
    let home = home_in("network-damaged-owner", "home");
    let id = summary(&home).unwrap().unwrap().id;
    grown(&home, &["mac"]);
    let damage = || std::fs::write(home.network_file(), "{\"v\":2,\"na").unwrap();
    damage();
    let why = current(&home).map(|_| ()).unwrap_err();
    assert!(why.contains("azci join with the name"), "{why}");
    let join = |network: &str| joining(&home, before_joining(&home).unwrap().as_ref(), network, None);
    assert!(join("office").unwrap_err().contains("network home"), "it says the name that fits");
    assert_eq!(join("home"), Ok(Joining::Already));
    let have = summary(&home).unwrap().unwrap();
    assert_eq!((have.id.as_str(), have.machines, have.owner_here, have.in_list()), (id.as_str(), 2, true, true));

    // without the list or without the key nobody makes it again here
    damage();
    let list = home.dir.join("list-aside");
    std::fs::rename(home.members_file(), &list).unwrap();
    assert!(before_joining(&home).map(|_| ()).unwrap_err().contains("azci leave"));
    std::fs::rename(&list, home.members_file()).unwrap();
    std::fs::remove_file(home.owner_key_file()).unwrap();
    assert!(before_joining(&home).map(|_| ()).unwrap_err().contains("azci leave"));
}

/// The machine with the owner key does not ask itself to let it in: its key fits the list, or it joins nothing with that key in its place.
#[test]
fn the_machine_with_the_owner_key_names_its_network_again() {
    let home = home_in("network-named-again", "home");
    let id = summary(&home).unwrap().unwrap().id;
    grown(&home, &["mac"]);
    std::fs::remove_file(home.network_file()).unwrap();
    let refused = |network: &str, typed: Option<&str>| {
        let why = joining(&home, None, network, typed).unwrap_err();
        assert!(!home.network_file().exists(), "{network} {typed:?}: {why}");
        assert!(why.contains("azci leave") && !why.contains("move the file away"), "{network} {typed:?}: that key is the one of the list: {why}");
        why
    };
    assert!(refused("office", None).contains("network home"), "it says the name that fits");
    let _ = refused("home", Some("a1b2c3d4e5f6"));
    let _ = refused("home", Some(&id[..3]));
    // a list of the same name that another owner signed
    let (list, foreign) = (std::fs::read(home.members_file()).unwrap(), home_in("network-named-foreign", "home"));
    std::fs::copy(foreign.members_file(), home.members_file()).unwrap();
    let _ = refused("home", None);
    std::fs::write(home.members_file(), &list).unwrap();
    // the keys of this machine are other ones than those in the list: it would be written down as in the network, and nobody could let it in
    // (moved aside, because a key file that others can read is refused)
    let aside = home.dir.join("key-aside");
    std::fs::rename(home.key_file(), &aside).unwrap();
    assert!(refused("home", None).contains("other keys"));
    std::fs::rename(&aside, home.key_file()).unwrap();

    assert_eq!(joining(&home, None, "home", Some(&id)), Ok(Joining::Already));
    let have = summary(&home).unwrap().unwrap();
    assert_eq!((have.name.as_str(), have.id.as_str(), have.machines, have.owner_here, have.in_list()), ("home", id.as_str(), 2, true, true));

    // the list is gone as well, and only the key is left
    for gone in [home.network_file(), home.members_file()] {
        std::fs::remove_file(gone).unwrap();
    }
    assert!(joining(&home, None, "home", None).unwrap_err().contains("move the file away"));
    std::fs::write(home.rights_state_file(), "{}").unwrap();
    let why = joining(&home, None, "home", None).unwrap_err();
    assert!(why.contains("azci leave") && !why.contains("joins it again"), "without its list the machine cannot join its own network: {why}");
}

#[test]
fn a_machine_counts_as_in_its_network_only_with_the_keys_that_the_list_names() {
    let home = home_in("network-other-keys", "home");
    let join = |network: &str| joining(&home, current(&home).unwrap().as_ref(), network, None);
    assert_eq!((join("home"), join("office")), (Ok(Joining::Already), Ok(Joining::Moves)));
    std::fs::remove_file(home.key_file()).unwrap();
    assert!(join("home").unwrap_err().contains("azci leave"), "it holds the owner key, and nobody else lets it in");
    std::fs::remove_file(home.owner_key_file()).unwrap();
    assert_eq!(join("home"), Ok(Joining::Moves), "the machine with the owner key lets it in with new keys");
    let none = scratch("network-other-none");
    assert_eq!(joining(&Home::at(none.to_path_buf()), None, "home", None), Ok(Joining::Asks));
}

#[test]
fn a_machine_that_joins_says_that_a_network_without_a_name_may_still_list_it() {
    let (home, other) = (home_in("network-left-unnamed", "home"), home_in("network-left-other", "office"));
    let view = |home: &Home| members::load(home).unwrap().unwrap().1;
    let (own, office) = (view(&home), view(&other));
    assert_eq!(left_unnamed(&Home::at(scratch("network-left-none").to_path_buf()), &office), Ok(None));
    std::fs::remove_file(home.network_file()).unwrap();
    assert_eq!(left_unnamed(&home, &own), Ok(None), "it joins the one that it was in");
    assert!(left_unnamed(&home, &office).unwrap().unwrap().contains("azci network remove"));
    std::fs::remove_file(home.members_file()).unwrap();
    std::fs::write(home.rights_state_file(), "{}").unwrap();
    assert!(left_unnamed(&home, &own).unwrap().is_some(), "without a list nobody knows which one it was");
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
    let before = grown(&home, &["mac", "box"]);
    let store = store_without_a_way("network-remove-store");
    let removed = remove_member(&store, &home, "mac").unwrap();
    assert_eq!((removed.name.as_str(), removed.epoch), ("mac", before + 1));
    assert_eq!(removed.handed_to.not_yet_at(), ["box"]);
    assert_eq!((removed.end(), code(removed.end())), (End::NotDone, 1), "the box still believes that mac is a member");
    assert!(removed.error().unwrap().contains("box"));
    let said = removed.handed_to.json();
    assert_eq!((said["end"].as_str(), said["servers"].as_array().map(Vec::len)), (Some("not-done"), Some(1)), "{said}");
    let Handed::Asked(answers) = &removed.handed_to else { panic!("{removed:?}") };
    assert!(answers.rows()[0].1.trouble().unwrap().contains("relay"), "{answers:?}");
    assert!(client::my_view(&home).unwrap().named("mac").is_none());
    // the last one goes, and nobody is left who does not know
    let last = remove_member(&store, &home, "box").unwrap();
    assert_eq!((&last.handed_to, last.end()), (&Handed::Nobody, End::Done));
}

#[test]
fn a_member_becomes_an_agent_also_when_the_others_cannot_be_reached() {
    let home = home_in("network-role", "home");
    let before = grown(&home, &["helper"]);
    let store = store_without_a_way("network-role-store");
    let role = || client::my_view(&home).unwrap().named("helper").unwrap().role;

    let first = change_role(&store, &home, "helper", Role::Agent).unwrap();
    assert_eq!((first.name.as_str(), first.epoch, role()), ("helper", before + 1, Role::Agent));
    assert_eq!(first.handed_to.not_yet_at(), ["helper"]);
    let again = change_role(&store, &home, "helper", Role::Agent).unwrap();
    assert_eq!((again.epoch, again.handed_to.not_yet_at()), (before + 1, vec!["helper".to_string()]), "it is one already, and it still does not have the list that says so");
    assert!(change_role(&store, &home, "pc", Role::Agent).unwrap_err().contains("owner key"));
    assert!(change_role(&store, &home, "helper", Role::Founder).unwrap_err().contains("not a role"));
    assert!(change_role(&store, &home, "nobody", Role::Agent).unwrap_err().contains("no member"));

    std::fs::remove_file(home.owner_key_file()).unwrap();
    assert!(change_role(&store, &home, "helper", Role::Member).unwrap_err().contains("owner key"));
    assert_eq!(role(), Role::Agent);
}

#[test]
fn a_command_whose_listener_was_not_installed_did_not_do_all_of_its_work() {
    let failed: Installed = Err("no manager of services is here".to_string());
    assert_eq!(code_of(&failed), 1);
    assert_eq!(not_installed("no manager of services is here"), "the listener service was not installed: no manager of services is here");
}
