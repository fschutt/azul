use super::*;
use crate::{mesh::net::scratch, scratch::Held};

/// The folder of a machine that founded the network `home`, with its owner key.
fn founded(name: &str) -> (Held<Home>, Owner, Network, Identity) {
    let keep = scratch(name);
    let home = Home::at(keep.to_path_buf());
    let identity = keys::load_or_create(&home).unwrap();
    let owner = keys::create_owner(&home).unwrap();
    let (network, _) = found(&home, &owner, &identity, "lead", "home").unwrap();
    (Held::new(home, keep), owner, network, identity)
}

/// A new machine called `name`.
fn machine(name: &str) -> Member {
    Member::of(&Identity::generate().unwrap(), name, Role::Member)
}

fn names(view: &View) -> Vec<&str> {
    view.members.iter().map(|member| member.name.as_str()).collect()
}

/// Signs a list with something in it that no function of this module writes.
fn signed_by_hand(network: &Network, owner: &Owner, change: impl FnOnce(&mut List)) -> String {
    let changed = network.kept.change(&owner.signing, now_s(), &mut OsRng, |list| {
        change(list);
        Ok::<_, String>(())
    });
    let _ = changed.unwrap();
    network.text().unwrap()
}

#[test]
fn a_new_network_has_its_founder_alone_and_is_founded_once() {
    let (home, owner, network, identity) = founded("members-found");
    let view = network.now().unwrap();
    assert_eq!((view.name.as_str(), view.serial, view.settings, names(&view)), ("home", 1, 0, vec!["lead"]));
    assert_eq!(view.founder(), Some(&Member::of(&identity, "lead", Role::Founder)));
    assert_eq!((view.in_file.clone(), view.kept_out.len()), (InFile::Yes, 0));
    assert_eq!(view.id(), network_id(&owner.verify));
    assert_eq!(network.kept.held().known().unwrap().list().kind, NetworkKind::Ci, "no proxy and no storage server takes this list");
    assert!(view.id().starts_with(&view.short_id()) && view.short_id().len() == SHORT_ID);
    assert_eq!(own(&home, &view).unwrap().map(|member| member.id), Some(identity.id()));
    assert!(found(&home, &owner, &identity, "lead", "home").unwrap_err().contains("earlier network"));
    // another program reads the same
    assert_eq!(load(&home).unwrap().unwrap().1.members, view.members);
}

#[test]
fn a_machine_without_the_file_is_in_no_network_and_a_file_that_cannot_be_read_is_an_error() {
    let keep = scratch("members-none");
    let home = Home::at(keep.to_path_buf());
    assert!(load(&home).unwrap().is_none());
    home.ensure().unwrap();
    for (text, word) in [("{", "network.json"), ("{\"v\":1,\"name\":\"home\"}", "version"), ("{\"v\":2,\"name\":\"no such!\"}", "no name"), ("{\"v\":2,\"name\":\"home\"}", "no owner")] {
        std::fs::write(home.network_file(), text).unwrap();
        let why = load(&home).err().unwrap();
        assert!(why.contains(word), "{text}: {why}");
    }
    // the network is there and its list is gone: that is never "no network"
    let (home, _, network, _) = founded("members-list-gone");
    std::fs::remove_file(home.members_file()).unwrap();
    assert!(network.now().unwrap_err().contains("is gone"));
    assert!(load(&home).err().unwrap().contains("is gone"));
}

#[test]
fn a_member_gets_a_name_of_its_own_and_nobody_joins_as_the_founder() {
    let (_home, owner, network, identity) = founded("members-add");
    let (first, _) = network.add(&owner, &machine("mac")).unwrap();
    let (second, view) = network.add(&owner, &machine("mac")).unwrap();
    assert_eq!((first.name.as_str(), second.name.as_str(), view.serial), ("mac", "mac-2", 3));
    assert_eq!(names(&view), ["lead", "mac", "mac-2"]);
    let (sly, _) = network.add(&owner, &Member { role: Role::Founder, ..machine("sly") }).unwrap();
    assert_eq!(sly.role, Role::Member, "a machine that joins is a member, whatever it says");
    assert!(network.add(&owner, &Member::of(&identity, "lead", Role::Member)).unwrap_err().contains("owner key"));
    let other = keys::Owner::generate().unwrap();
    assert!(network.add(&other, &machine("x")).is_err(), "only the owner of this network signs");
    assert_eq!(network.now().unwrap().members.len(), 4);
}

#[test]
fn a_network_has_a_most() {
    let (_home, owner, network, _) = founded("members-most");
    for number in 1..MAX_DEVICES {
        let _ = network.add(&owner, &machine(&format!("m{number}"))).unwrap();
    }
    let why = network.add(&owner, &machine("one-more")).unwrap_err();
    assert!(why.contains("which is the most"), "{why}");
    assert_eq!(network.now().unwrap().members.len(), MAX_DEVICES);
}

#[test]
fn a_member_goes_by_its_name_or_its_id_and_never_comes_back_with_its_keys() {
    let (_home, owner, network, identity) = founded("members-remove");
    let mac = machine("mac");
    let _ = network.add(&owner, &mac).unwrap();
    let _ = network.add(&owner, &machine("box")).unwrap();
    let left = network.now().unwrap().removals_left;
    let (gone, view) = network.remove(&owner, "mac").unwrap();
    assert_eq!((gone.id, names(&view), view.removals_left), (mac.id, vec!["box", "lead"], left - 1));
    assert_eq!(network.member("home", &mac.id), Membership::No);
    let why = network.add(&owner, &mac).unwrap_err();
    assert!(why.contains("node.key"), "{why}");
    let (again, _) = network.add(&owner, &machine("mac")).unwrap();
    assert_eq!(again.name, "mac", "its name is free again");
    let (gone, _) = network.remove(&owner, &again.id_text()).unwrap();
    assert_eq!(gone.id, again.id);
    assert!(network.remove(&owner, "mac").unwrap_err().contains("no member"));
    for key in ["lead", &identity.id_text()] {
        assert!(network.remove(&owner, key).unwrap_err().contains("stays in the list"));
    }
}

#[test]
fn a_member_becomes_an_agent_and_a_member_again() {
    let (_home, owner, network, _) = founded("members-role");
    let mac = machine("mac");
    let _ = network.add(&owner, &mac).unwrap();
    let (member, view, change) = network.set_role(&owner, "mac", Role::Agent).unwrap();
    assert_eq!((member.role, view.serial, change), (Role::Agent, 3, RoleChange::Changed));
    let (_, view, change) = network.set_role(&owner, &mac.id_text(), Role::Agent).unwrap();
    assert_eq!((view.serial, change), (3, RoleChange::WasSo), "no list is signed for nothing");
    let (again, _) = network.add(&owner, &mac).unwrap();
    assert_eq!(again.role, Role::Agent, "a machine that asks once more keeps its role");
    assert!(network.set_role(&owner, "lead", Role::Agent).unwrap_err().contains("keeps its role"));
    assert!(network.set_role(&owner, "nobody", Role::Agent).unwrap_err().contains("no member"));
    for role in [Role::Founder, Role::NotKnown] {
        assert!(network.set_role(&owner, "mac", role).unwrap_err().contains("not a role"));
    }
}

/// An azci of later may know more roles.
#[test]
fn a_role_that_this_azci_does_not_know_may_do_nothing_and_is_not_written_over() {
    let (_home, owner, network, _) = founded("members-new-role");
    let mac = machine("mac");
    let _ = network.add(&owner, &mac).unwrap();
    let _ = signed_by_hand(&network, &owner, |list| {
        let mut server = list.server(&mac.id).unwrap().clone();
        server.note = server.note.replace("member", "watcher");
        list.put(server);
    });
    let view = network.now().unwrap();
    let have = view.find(&mac.id).unwrap();
    assert_eq!((have.role, have.role.sends_jobs(), have.dial), (Role::NotKnown, false, mac.dial));
    assert!(network.add(&owner, &mac).unwrap_err().contains("azci update"));
}

#[test]
fn the_number_of_the_settings_goes_up_and_stays_through_every_change() {
    let (_home, owner, network, _) = founded("members-settings");
    network.note_settings(&owner, 4).unwrap();
    let first = network.now().unwrap();
    assert_eq!((first.settings, first.serial), (4, 2));
    network.note_settings(&owner, 3).unwrap();
    assert_eq!(network.now().unwrap().serial, 2, "a lower number signs nothing");
    let (_, view) = network.add(&owner, &machine("mac")).unwrap();
    assert_eq!(view.settings, 4);
}

/// Two programs that opened the folder on their own.
#[test]
fn two_programs_that_change_the_list_one_after_the_other_keep_both_changes() {
    let (home, owner, network, _) = founded("members-two");
    let other = Network::open(&home).unwrap().unwrap();
    let _ = other.now().unwrap();
    let _ = network.add(&owner, &machine("mac")).unwrap();
    let (_, view) = other.add(&owner, &machine("box")).unwrap();
    assert_eq!((names(&view), view.serial), (vec!["box", "lead", "mac"], 3));
    assert_eq!(network.now().unwrap().members.len(), 3);
}

#[test]
fn a_list_from_another_machine_counts_when_the_owner_signed_it_and_it_is_newer() {
    let (_home, owner, network, _) = founded("members-offer");
    let old = network.text().unwrap();
    let keep = scratch("members-offer-other");
    let home = Home::at(keep.to_path_buf());
    let (other, first) = accept_first(&home, "home", &owner.verify, &old).unwrap();
    assert_eq!(first.serial, 1);
    let mac = machine("mac");
    let _ = network.add(&owner, &mac).unwrap();
    let with_mac = network.text().unwrap();
    let took = other.offer(&with_mac).unwrap();
    assert_eq!((took.news, took.view.serial), (News::Newer, 2));
    assert_eq!(other.offer(&with_mac).unwrap().news, News::Same);
    let took = other.offer(&old).unwrap();
    assert_eq!((took.news, took.view.serial), (News::Same, 2), "an older list changes nothing");

    // the networks of other people, and a list that somebody changed
    let (_foreign, _, foreign, _) = founded("members-offer-foreign");
    assert!(other.offer(&foreign.text().unwrap()).is_err());
    assert!(other.offer(&with_mac.replace("server mac", "server max")).is_err());
    assert!(other.offer("").is_err());
    assert_eq!(other.now().unwrap().serial, 2);

    // a removal reaches the other machine, and the older list does not bring the machine back
    let _ = network.remove(&owner, "mac").unwrap();
    let took = other.offer(&network.text().unwrap()).unwrap();
    assert_eq!((took.view.serial, took.view.find(&mac.id)), (3, None));
    let _ = other.offer(&with_mac).unwrap();
    assert_eq!(other.member("home", &mac.id), Membership::No);
}

#[test]
fn the_first_list_is_of_the_network_that_the_person_confirmed() {
    let (_home, owner, network, _) = founded("members-first");
    let text = network.text().unwrap();
    assert_eq!(read_first("home", &owner.verify, &text).unwrap().in_file, InFile::NotKept);
    assert!(read_first("office", &owner.verify, &text).unwrap_err().contains("not of office"));
    assert!(read_first("home", &keys::Owner::generate().unwrap().verify, &text).is_err());
    let nobody_leads = signed_by_hand(&network, &owner, |list| {
        for server in &mut list.servers {
            server.note = server.note.replace("founder", "member");
        }
    });
    assert!(read_first("home", &owner.verify, &nobody_leads).unwrap_err().contains("exactly one"));

    let keep = scratch("members-first-other");
    let home = Home::at(keep.to_path_buf());
    assert!(accept_first(&home, "home", &owner.verify, &nobody_leads).is_err());
    assert!(load(&home).unwrap().is_none(), "a list that is refused leaves the machine in no network");
    let _ = accept_first(&home, "home", &owner.verify, &text).unwrap();
    assert!(accept_first(&home, "home", &owner.verify, &text).unwrap_err().contains("azci leave"));
}

#[test]
fn the_public_keys_of_a_member_are_kept_when_they_are_its_own() {
    let (home, owner, network, _) = founded("members-keys");
    let (one, two) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let _ = network.add(&owner, &Member::of(&one, "one", Role::Member)).unwrap();
    let (_, view) = network.add(&owner, &Member::of(&two, "two", Role::Member)).unwrap();
    assert!(member_verify_keys(&home).unwrap().is_empty(), "nothing was heard yet");
    let _ = learn(&home, &view, &one.id(), &one.keys_hex()).unwrap();
    assert!(learn(&home, &view, &two.id(), &one.keys_hex()).is_err(), "the keys of another machine");
    let have = member_verify_keys(&home).unwrap();
    assert_eq!(have.iter().map(VerifyKeys::to_bytes).collect::<Vec<_>>(), [one.verify.to_bytes()]);
    let _ = network.remove(&owner, "one").unwrap();
    assert!(member_verify_keys(&home).unwrap().is_empty(), "what a machine signed that is out is not believed any more");
}

#[test]
fn a_name_is_safe_in_a_file_name_and_in_the_list() {
    for (given, cleaned) in [
        ("My Mac (2)", "My-Mac--2"),
        ("../../etc", "etc"),
        ("...", "machine"),
        ("", "machine"),
        ("here", "here-machine"),
        ("-local-", "local-machine"),
        ("b\u{fc}ro", "b-ro"),
        ("fra1.example", "fra1.example"),
    ] {
        assert_eq!(clean_name(given), cleaned, "{given:?}");
    }
    assert_eq!(clean_name(&"a".repeat(200)).len(), MACHINE_NAME_MAX);
}
