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
