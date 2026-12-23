//! Owners, administrators and plain members: who lets whom in and out, and that nobody gives himself more.

use azlin_seams::MemberId;

use super::*;
use crate::people::{people_test::append_at, PeopleOp};

fn lab(dir: &TempDir) -> (Service, Service, Service) {
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let anna = Computer::new(dir.path(), "anna-pc").join(&owner.invite_member("anna").unwrap()).unwrap();
    let ben = Computer::new(dir.path(), "ben-pc").join(&owner.invite_member("ben").unwrap()).unwrap();
    (owner, anna, ben)
}

fn rank_of(service: &Service, name: &str) -> Rank {
    service.members().unwrap().into_iter().find(|member| member.name == name).unwrap().rank
}

fn id_of(service: &Service, name: &str) -> String {
    service.members().unwrap().into_iter().find(|member| member.name == name).unwrap().id
}

#[test]
fn an_administrator_lets_members_in_and_out_and_touches_no_owner() {
    let dir = folder();
    let (owner, anna, ben) = lab(&dir);
    denied(anna.invite_member("carla"));
    denied(anna.set_rank("anna", Rank::Owner));
    owner.set_rank("anna", Rank::Administrator).unwrap();
    assert_eq!((rank_of(&anna, "owner"), rank_of(&anna, "anna"), rank_of(&anna, "ben")), (Rank::Owner, Rank::Administrator, Rank::Member));

    let carla = Computer::new(dir.path(), "carla-pc").join(&anna.invite_member("carla").unwrap()).unwrap();
    assert_eq!(rank_of(&owner, "carla"), Rank::Member);
    denied(anna.remove_member("owner", false));
    denied(anna.set_rank("ben", Rank::Administrator));
    denied(anna.set_rank("owner", Rank::Member));
    denied(anna.set_recovery_code(&Service::new_recovery_code().unwrap(), None));
    denied(anna.lockdown());
    denied(anna.space("hers", true).map(|_| ()));

    // Another administrator is not under her either.
    owner.set_rank("ben", Rank::Administrator).unwrap();
    denied(anna.remove_member("ben", false));
    denied(ben.remove_device(&anna.members().unwrap().into_iter().find(|m| m.name == "anna").unwrap().devices[0], true));
    owner.set_rank("ben", Rank::Member).unwrap();
    anna.remove_member("ben", false).unwrap();
    denied(ben.members());
    anna.remove_member("carla", false).unwrap();
    denied(carla.members());
}

/// The spaces of an owner live on when the rank is taken from him, and when he goes.
#[test]
fn an_owner_who_is_none_any_more_leaves_his_spaces_whole() {
    let dir = folder();
    let (owner, anna, ben) = lab(&dir);
    let books = owner.space("books", true).unwrap();
    books.grant("anna", Role::Manager).unwrap();
    books.grant("ben", Role::Editor).unwrap();
    books.log("web").unwrap().append("one").unwrap();
    owner.set_rank("anna", Rank::Owner).unwrap();
    assert!(anna.set_rank("owner", Rank::Member).unwrap().is_empty());
    let his = ben.space("books", false).unwrap();
    his.log("web").unwrap().append("two").unwrap();
    assert_eq!(anna.space("books", false).unwrap().log("web").unwrap().read(1, 10).unwrap().len(), 2);
    denied(owner.set_rank("owner", Rank::Owner));
    anna.remove_member("owner", false).unwrap();
    let again = Computer::new(dir.path(), "carla-pc").join(&anna.invite_member("carla").unwrap()).unwrap();
    anna.space("books", false).unwrap().grant("carla", Role::Viewer).unwrap();
    assert_eq!(again.space("books", false).unwrap().log("web").unwrap().read(1, 10).unwrap().len(), 2);
}

/// Before the entry of the loss reaches a chain, whoever lost the rank could still sign there as of before: the removal writes one.
#[test]
fn a_lost_rank_is_noted_in_every_space() {
    let dir = folder();
    let (owner, anna, _ben) = lab(&dir);
    owner.space("books", true).unwrap();
    owner.set_rank("anna", Rank::Owner).unwrap();
    owner.set_rank("anna", Rank::Administrator).unwrap();
    let space = owner.space("books", false).unwrap();
    assert!(!space.with_chain(|chain, people| Ok(chain.seen_due(people))).unwrap());
    denied(anna.space("hers", true).map(|_| ()));
}

/// Her program writes a name that nobody can read, or one that is there already.
#[test]
fn a_name_that_nobody_reads_or_that_two_have_stops_nothing() {
    let dir = folder();
    let (owner, anna, _ben) = lab(&dir);
    owner.set_rank("anna", Rank::Administrator).unwrap();
    let invite = |member: &str, name: &str| PeopleOp::Invite { invite: crate::keys::SecretKeys::generate().unwrap().public, member: member.to_string(), name: Some(name.to_string()), until: crate::util::now() + 60, with_keys: false };
    let write = |op: PeopleOp| {
        let people = owner.inner.people_now().unwrap().clone();
        append_at(&ServiceFolder::new(dir.path()), &people, &anna.inner.me.keys, crate::util::now(), op);
    };
    let (unread, twin) = ("00".repeat(16), format!("{}01", "00".repeat(15)));
    write(invite(&unread, "no name"));
    let member = MemberId::from_bytes(crate::keys::id16("", &twin).unwrap());
    let ben = crate::util::b64(&crate::util::seal("a member's name", &anna.inner.me.names, member.as_bytes(), b"ben").unwrap());
    write(invite(&twin, &ben));
    let names: Vec<String> = owner.members().unwrap().into_iter().map(|member| member.name).collect();
    assert_eq!(names.iter().filter(|name| *name == "ben").count(), 2);
    assert!(names.contains(&unread));
    assert!(matches!(owner.set_rank("ben", Rank::Administrator), Err(DriveError::Conflict { .. })), "which one?");
    let real = owner.members().unwrap().into_iter().find(|member| member.name == "ben" && !member.devices.is_empty()).unwrap();
    owner.set_rank(&real.id, Rank::Administrator).unwrap();
    for id in [&unread, &twin] {
        owner.remove_member(id, true).unwrap();
    }
    owner.set_rank("ben", Rank::Member).unwrap();
    assert_eq!(owner.members().unwrap().len(), 3);
}

/// Somebody who never came must not be the only owner.
#[test]
fn nobody_gets_a_rank_before_joining() {
    let dir = folder();
    let (owner, _anna, _ben) = lab(&dir);
    let code = owner.invite_member("carla").unwrap();
    for rank in [Rank::Owner, Rank::Administrator] {
        assert!(denied(owner.set_rank("carla", rank)).contains("has not joined"));
    }
    Computer::new(dir.path(), "carla-pc").join(&code).unwrap();
    owner.set_rank("carla", Rank::Owner).unwrap();
}

/// The code of an owner who goes opens nothing that comes after him, and the others make a new one without it.
#[test]
fn a_recovery_code_ends_with_the_owner_who_set_it() {
    for goes in [true, false] {
        let dir = folder();
        let (owner, anna, _ben) = lab(&dir);
        owner.set_rank("anna", Rank::Owner).unwrap();
        let books = owner.space("books", true).unwrap();
        let hers = Service::new_recovery_code().unwrap();
        anna.set_recovery_code(&hers, None).unwrap();
        assert!(owner.info().unwrap().recovery);
        let before = books.stamp().unwrap().epoch;
        if goes {
            owner.remove_member("anna", true).unwrap();
        } else {
            owner.set_rank("anna", Rank::Member).unwrap();
        }
        assert!(!owner.info().unwrap().recovery);
        assert!(books.stamp().unwrap().epoch > before, "a new key, which her code does not open");
        owner.set_recovery_code(&Service::new_recovery_code().unwrap(), None).unwrap();
        // the code of the one who stays is not touched
        let carla = Computer::new(dir.path(), "carla-pc").join(&owner.invite_member("carla").unwrap()).unwrap();
        owner.set_rank("carla", Rank::Owner).unwrap();
        owner.set_rank("carla", Rank::Member).unwrap();
        assert!(carla.info().unwrap().recovery);
    }
}

/// An administrator who is in no space removes a member who manages one: she hears that the space waits.
#[test]
fn a_removal_names_the_spaces_that_wait() {
    let dir = folder();
    let (owner, anna, _ben) = lab(&dir);
    let books = owner.space("books", true).unwrap();
    books.grant("ben", Role::Manager).unwrap();
    owner.set_rank("anna", Rank::Administrator).unwrap();
    assert_eq!(anna.remove_member("ben", true).unwrap(), ["books"]);
    // a manager opens it
    books.log("web").unwrap();
    assert!(books.stamp().unwrap().epoch > 1);
    assert!(anna.remove_member("ben", true).unwrap().is_empty());
}

/// A changed program of an administrator asks nobody. Whoever reads the log refuses what it wrote.
#[test]
fn an_administrator_gives_herself_nothing_past_her_program() {
    for what in ["owner", "device of the owner", "remove the owner", "space"] {
        let dir = folder();
        let (owner, anna, _ben) = lab(&dir);
        owner.set_rank("anna", Rank::Administrator).unwrap();
        let (hers, his) = (id_of(&owner, "anna"), id_of(&owner, "owner"));
        let op = match what {
            "owner" => PeopleOp::Rank { member: hers, rank: Rank::Owner },
            // Whoever joins as the owner is one.
            "device of the owner" => PeopleOp::Invite { invite: anna.inner.me.keys.public.clone(), member: his, name: None, until: crate::util::now() + 60, with_keys: false },
            "remove the owner" => PeopleOp::RemoveMember { member: his },
            _ => PeopleOp::Space { space: "ab".repeat(16), tag: "cd".repeat(32), name: String::new(), first: "ef".repeat(32) },
        };
        let people = anna.inner.people().unwrap().clone();
        append_at(&ServiceFolder::new(dir.path()), &people, &anna.inner.me.keys, crate::util::now(), op);
        // Everybody passes over it, and goes on.
        let again = owner.members().unwrap();
        assert_eq!((again.len(), rank_of(&owner, "anna"), rank_of(&owner, "owner")), (3, Rank::Administrator, Rank::Owner), "{what}");
        assert!(owner.inner.people().unwrap().spaces.is_empty() && owner.invitations().unwrap().is_empty(), "{what}");
        owner.set_rank("anna", Rank::Member).unwrap();
        assert_eq!(rank_of(&anna, "anna"), Rank::Member, "{what}");
    }
}

/// Whoever joins as somebody else is that one in everything that is signed: not even an owner lets a device in for another.
#[test]
fn an_owner_makes_no_device_for_another_one() {
    let dir = folder();
    let (owner, anna, _ben) = lab(&dir);
    owner.set_rank("anna", Rank::Owner).unwrap();
    let his = id_of(&owner, "owner");
    let people = anna.inner.people().unwrap().clone();
    let op = PeopleOp::Invite { invite: crate::keys::SecretKeys::generate().unwrap().public, member: his, name: None, until: crate::util::now() + 60, with_keys: false };
    append_at(&ServiceFolder::new(dir.path()), &people, &anna.inner.me.keys, crate::util::now(), op);
    assert!(owner.invitations().unwrap().is_empty(), "the entry does not hold");
    owner.set_rank("anna", Rank::Member).unwrap();
}

#[test]
fn a_lower_rank_ends_the_codes_that_were_made_for_others() {
    let dir = folder();
    let (owner, anna, _ben) = lab(&dir);
    owner.set_rank("anna", Rank::Owner).unwrap();
    assert!(owner.members().unwrap().into_iter().all(|member| member.owner == (member.rank == Rank::Owner)));
    let (for_carla, for_herself) = (anna.invite_member("carla").unwrap(), anna.invite_device().unwrap());
    // An owner takes the title from the other one, who made the account; the last one keeps it.
    anna.set_rank("owner", Rank::Member).unwrap();
    denied(anna.set_rank("anna", Rank::Administrator));
    denied(owner.set_rank("anna", Rank::Member));
    anna.set_rank("owner", Rank::Owner).unwrap();
    owner.set_rank("anna", Rank::Member).unwrap();
    denied(Computer::new(dir.path(), "carla-pc").join(&for_carla).map(|_| ()));
    Computer::new(dir.path(), "anna-phone").join(&for_herself).unwrap();
    assert_eq!(rank_of(&owner, "anna"), Rank::Member);
    assert!(owner.set_rank("nobody", Rank::Member).is_err());
}

/// The rank is taken from her while her program stands still: what she signs after that does not hold.
#[test]
fn an_administrator_who_is_none_any_more_lets_nobody_in() {
    let dir = folder();
    let (owner, anna, ben) = lab(&dir);
    owner.set_rank("anna", Rank::Administrator).unwrap();
    owner.set_rank("anna", Rank::Member).unwrap();
    denied(anna.invite_member("dora"));
    denied(anna.remove_member("ben", true));
    assert_eq!(ben.members().unwrap().len(), 3);
}

/// Whoever may read something reads it on, and writes it on, also on a new computer: `names` are the members with a role in "books".
fn all_go_on(dir: &TempDir, services: &[(&Service, Role)], case: &str) {
    for (service, role) in services {
        let space = service.space("books", false).unwrap_or_else(|e| panic!("{case}: {e}"));
        assert_eq!(space.drive().unwrap().get("a.txt").unwrap(), b"one", "{case}");
        let phone = Computer::new(dir.path(), "new phone").join(&service.invite_device().unwrap()).unwrap();
        let there = phone.space("books", false).unwrap();
        assert_eq!(there.drive().unwrap().get("a.txt").unwrap(), b"one", "{case}");
        assert!(there.log("web").unwrap().read(1, 10).unwrap().iter().any(|line| line.text == "first"), "{case}");
        if *role != Role::Viewer {
            there.drive().unwrap().put("b.txt", b"two").unwrap();
            there.log("web").unwrap().append("more").unwrap();
        }
    }
}

/// An owner passes the rank on, gives it up, has it taken, or goes, in each case with spaces of his own, with and without a recovery code of his.
#[test]
fn an_owner_gives_the_rank_up_and_nobody_loses_what_he_may_read() {
    for with_code in [false, true] {
        for how in ["gives it up", "has it taken", "goes", "is taken out"] {
            let case = format!("{how}, a code: {with_code}");
            let dir = folder();
            let (owner, anna, ben) = lab(&dir);
            if with_code {
                owner.set_recovery_code(&Service::new_recovery_code().unwrap(), None).unwrap();
            }
            let books = owner.space("books", true).unwrap();
            books.drive().unwrap().put("a.txt", b"one").unwrap();
            books.grant("anna", Role::Editor).unwrap();
            books.grant("ben", Role::Viewer).unwrap();
            books.log("web").unwrap().append("first").unwrap();
            for service in [&anna, &ben] {
                service.space("books", false).unwrap().drive().unwrap();
            }
            owner.set_rank("anna", Rank::Owner).unwrap();
            let mut left = vec![(&anna, Role::Editor), (&ben, Role::Viewer)];
            match how {
                "gives it up" => assert!(owner.set_rank("owner", Rank::Member).unwrap().is_empty()),
                "has it taken" => assert_eq!(anna.set_rank("owner", Rank::Administrator).unwrap().len(), usize::from(with_code), "{case}"),
                "goes" => drop(owner.remove_member("owner", false)),
                _ => drop(anna.remove_member("owner", false).unwrap()),
            }
            if how == "gives it up" || how == "has it taken" {
                left.push((&owner, Role::Manager));
                left.rotate_right(1);
                denied(owner.set_rank("owner", Rank::Owner));
                denied(owner.space("his", true).map(|_| ()));
            } else {
                assert!(owner.members().is_err(), "{case}");
                // The new owner finds the space without a manager, and becomes one by opening it.
                let hers = anna.space("books", false).unwrap();
                hers.drive().unwrap();
                assert_eq!(hers.role().unwrap(), Role::Manager, "{case}");
            }
            all_go_on(&dir, &left, &case);
            assert!(!anna.info().unwrap().recovery, "{case}");
            anna.set_recovery_code(&Service::new_recovery_code().unwrap(), None).unwrap();
            all_go_on(&dir, &left, &case);
        }
    }
}

/// The devices of a space are lost, and only the recovery code opens it. It ends with the rank of the one who set it: that is refused first.
#[test]
fn the_rank_of_an_owner_stays_while_only_his_code_opens_a_space() {
    let dir = folder();
    let (owner, anna, ben) = lab(&dir);
    owner.set_rank("ben", Rank::Owner).unwrap();
    let code = Service::new_recovery_code().unwrap();
    owner.set_recovery_code(&code, None).unwrap();
    let books = ben.space("books", true).unwrap();
    books.drive().unwrap().put("a.txt", b"one").unwrap();
    books.grant("anna", Role::Manager).unwrap();
    books.revoke("ben").unwrap();
    // Anna has never opened it: when Ben went, his device sealed the key to hers. That file is lost.
    for object in azul_storage::ops::list_all(books.bucket.as_ref(), "k/").unwrap() {
        if !object.key.ends_with("recovery.box") {
            books.bucket.delete(&object.key).unwrap();
        }
    }
    assert!(denied(owner.set_rank("owner", Rank::Member)).contains("books"));
    assert!(denied(ben.set_rank("owner", Rank::Administrator)).contains("books"));
    assert!(denied(ben.remove_member("owner", false)).contains("books"));
    assert_eq!(rank_of(&anna, "owner"), Rank::Owner, "nothing was done");
    assert!(owner.lockdown_cancel(&code).unwrap().is_empty());
    owner.set_rank("owner", Rank::Member).unwrap();
    assert_eq!(anna.space("books", false).unwrap().drive().unwrap().get("a.txt").unwrap(), b"one");
}

/// By her own program, and by one that asks nobody.
#[test]
fn the_last_owner_stays_whatever_a_program_does() {
    let dir = folder();
    let (owner, _anna, ben) = lab(&dir);
    owner.set_rank("ben", Rank::Administrator).unwrap();
    owner.space("books", true).unwrap();
    let id = id_of(&owner, "owner");
    let device = owner.info().unwrap().device;
    denied(owner.set_rank("owner", Rank::Administrator));
    denied(owner.remove_member("owner", true));
    denied(owner.remove_device(&device, true));
    for op in [PeopleOp::Rank { member: id.clone(), rank: Rank::Member }, PeopleOp::RemoveMember { member: id.clone() }, PeopleOp::RemoveDevice { device }] {
        for by in [&owner, &ben] {
            let people = owner.inner.people_now().unwrap().clone();
            append_at(&ServiceFolder::new(dir.path()), &people, &by.inner.me.keys, crate::util::now(), op.clone());
            assert_eq!(rank_of(&ben, "owner"), Rank::Owner, "{op:?}");
        }
    }
    owner.space("more", true).unwrap();
}

/// Nobody gives a role that is above his own, or one in a space where he has none, by a program that asks nobody.
#[test]
fn nobody_gives_a_role_above_his_own() {
    let dir = folder();
    let (owner, anna, ben) = lab(&dir);
    let carla = Computer::new(dir.path(), "carla-pc").join(&owner.invite_member("carla").unwrap()).unwrap();
    owner.set_rank("carla", Rank::Owner).unwrap();
    owner.set_rank("ben", Rank::Administrator).unwrap();
    let space = owner.space("books", true).unwrap();
    space.grant("anna", Role::Editor).unwrap();
    space.grant("ben", Role::Viewer).unwrap();
    let before = space.members().unwrap();
    let drive = ServiceFolder::new(dir.path());
    for by in [&anna, &ben, &carla] {
        for whom in ["anna", "ben", "carla"] {
            for role in ["manager", "editor", "viewer", "uploader"] {
                let what = crate::chain::ChainOp::Grant { member: id_of(&owner, whom), role: role.into() };
                let (chain, people) = space.with_chain(|chain, people| Ok((chain.clone(), people.next))).unwrap();
                crate::chain::chain_test::forge(&drive, &chain, &by.inner.me.keys, people, what);
                assert_eq!(space.members().unwrap(), before, "{whom} gets {role} by {by:?}");
            }
        }
        // And no rank, but by an owner.
        let people = owner.inner.people_now().unwrap().clone();
        let op = PeopleOp::Rank { member: id_of(&owner, "anna"), rank: Rank::Administrator };
        append_at(&drive, &people, &by.inner.me.keys, crate::util::now(), op);
        let is_owner = by.inner.is_owner().unwrap();
        assert_eq!(rank_of(&owner, "anna"), if is_owner { Rank::Administrator } else { Rank::Member });
    }
}

/// An id that is nobody's any more is not a name that somebody can take.
#[test]
fn an_id_is_never_taken_for_a_name() {
    let dir = folder();
    let (owner, anna, _ben) = lab(&dir);
    owner.set_rank("anna", Rank::Administrator).unwrap();
    let gone = id_of(&owner, "ben");
    anna.remove_member("ben", true).unwrap();
    assert!(matches!(anna.invite_member(&gone), Err(DriveError::InvalidConfig(_))));
    // Her program does it all the same.
    let id = MemberId::from_bytes([9; 16]);
    let name = crate::util::b64(&crate::util::seal("a member's name", &anna.inner.me.names, id.as_bytes(), gone.as_bytes()).unwrap());
    let op = PeopleOp::Invite { invite: crate::keys::SecretKeys::generate().unwrap().public, member: crate::util::hex(id.as_bytes()), name: Some(name), until: crate::util::now() + 60, with_keys: false };
    let people = owner.inner.people_now().unwrap().clone();
    append_at(&ServiceFolder::new(dir.path()), &people, &anna.inner.me.keys, crate::util::now(), op);
    assert!(owner.members().unwrap().iter().any(|member| member.name == gone));
    let space = owner.space("books", true).unwrap();
    for id in [gone.clone(), gone.to_uppercase()] {
        assert!(matches!(space.grant(&id, Role::Manager), Err(DriveError::NotFound { .. })));
        assert!(matches!(owner.set_rank(&id, Rank::Administrator), Err(DriveError::NotFound { .. })));
    }
    assert_eq!(space.members().unwrap().len(), 1);
}

/// Without a recovery code nobody could cancel it.
#[test]
fn nobody_locks_an_account_down_that_has_no_code() {
    let dir = folder();
    let (owner, _anna, _ben) = lab(&dir);
    denied(owner.lockdown());
    let people = owner.inner.people_now().unwrap().clone();
    append_at(&ServiceFolder::new(dir.path()), &people, &owner.inner.me.keys, crate::util::now(), PeopleOp::Lockdown);
    assert!(!owner.info().unwrap().locked_down);
}
