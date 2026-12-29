//! The list of the people and the chain of a space, damaged, cut, or written on by somebody who may write into the folder: nobody who stays loses the
//! space, and nobody who is out gets back in.

use super::*;
use crate::{
    chain::{chain_test, ChainOp},
    keys::SecretKeys,
    people::{people_test, PeopleOp, Rank, ENTRIES_MAX, OPEN_INVITES_MAX, OWNERS_ENTRIES},
    util::{hex, now},
};

/// The owner and Anna, each at a computer, and Ben, who is an administrator and manages the space of the owner.
struct Office {
    dir: TempDir,
    owners_pc: Computer,
    annas_pc: Computer,
    owner: Service,
    anna: Service,
    ben: Service,
}

fn office() -> Office {
    let dir = folder();
    let owners_pc = Computer::new(dir.path(), "owner");
    let owner = owners_pc.connect().unwrap();
    let annas_pc = Computer::new(dir.path(), "anna");
    let anna = annas_pc.join(&owner.invite_member("anna").unwrap()).unwrap();
    let ben = Computer::new(dir.path(), "ben").join(&owner.invite_member("ben").unwrap()).unwrap();
    owner.set_rank("ben", Rank::Administrator).unwrap();
    let space = owner.space("books", true).unwrap();
    space.drive().unwrap().put("a.txt", b"one").unwrap();
    space.grant("anna", Role::Editor).unwrap();
    space.grant("ben", Role::Manager).unwrap();
    for service in [&anna, &ben] {
        service.space("books", false).unwrap().drive().unwrap();
    }
    Office { dir, owners_pc, annas_pc, owner, anna, ben }
}

impl Office {
    fn drive(&self) -> ServiceFolder {
        ServiceFolder::new(self.dir.path())
    }

    fn people(&self) -> crate::people::People {
        self.owner.inner.people_now().unwrap().clone()
    }

    /// The files of one of the two logs, by their numbers.
    fn files(&self, folder: &str) -> Vec<std::path::PathBuf> {
        let mut out: Vec<_> = std::fs::read_dir(self.dir.path().join(folder)).unwrap().map(|entry| entry.unwrap().path()).filter(|path| path.is_file()).collect();
        out.sort();
        out
    }

    fn chain_folder(&self) -> String {
        format!("s/{}/c", hex(self.owner.space("books", false).unwrap().id.as_bytes()))
    }

    /// Everybody who stays reads the files and writes one, and Ben is out.
    fn goes_on_without_ben(&self, case: &str) {
        for (pc, name) in [(&self.owners_pc, "from the owner"), (&self.annas_pc, "from anna")] {
            let space = pc.connect().unwrap().space("books", false).unwrap();
            assert_eq!(space.members().unwrap().len(), 2, "{case}, {name}");
            space.drive().unwrap().put(name, b"x").unwrap();
            assert_eq!(space.drive().unwrap().get("a.txt").unwrap(), b"one", "{case}, {name}");
        }
        assert!(self.ben.space("books", false).is_err(), "{case}");
        let phone = Computer::new(self.dir.path(), "new phone").join(&self.owner.invite_device().unwrap()).unwrap();
        let there = names(phone.space("books", false).unwrap().drive().unwrap().as_ref());
        assert_eq!(there, ["a.txt", "from anna", "from the owner"], "{case}");
        assert!(phone.members().unwrap().iter().all(|member| member.name != "ben"), "{case}");
    }
}

/// Ben is out. He can still write into the folder: he takes away the entries that put him out, the last ones or one from the middle, or puts others, or
/// rubbish, in their place.
#[test]
fn a_list_that_was_cut_or_damaged_lets_nobody_back_in_and_shuts_nobody_out() {
    for which in ["people", "chain"] {
        for how in ["the last one gone", "the last two gone", "one from the middle gone", "rubbish at the end", "rubbish in the middle", "the first one gone"] {
            let case = format!("{which}: {how}");
            let office = office();
            assert!(office.owner.remove_member("ben", false).unwrap().is_empty());
            office.annas_pc.connect().unwrap().space("books", false).unwrap().drive().unwrap();
            let folder = if which == "people" { String::from("people") } else { office.chain_folder() };
            let files = office.files(&folder);
            let last = files.len() - 1;
            match how {
                "the last one gone" => std::fs::remove_file(&files[last]).unwrap(),
                "the last two gone" => files[last - 1..].iter().for_each(|file| std::fs::remove_file(file).unwrap()),
                "one from the middle gone" => std::fs::remove_file(&files[last - 1]).unwrap(),
                "the first one gone" => std::fs::remove_file(&files[0]).unwrap(),
                "rubbish at the end" => std::fs::write(&files[last], b"rubbish").unwrap(),
                _ => std::fs::write(&files[last - 1], b"rubbish").unwrap(),
            }
            office.goes_on_without_ben(&case);
        }
    }
}

/// The computers go on while it happens: nobody starts a program again.
#[test]
fn a_program_that_runs_puts_back_what_is_cut_under_it() {
    let office = office();
    let space = office.owner.space("books", false).unwrap();
    office.owner.remove_member("ben", false).unwrap();
    let people = office.files("people");
    std::fs::remove_file(people.last().unwrap()).unwrap();
    office.owner.invite_member("carla").unwrap();
    let chain = office.files(&office.chain_folder());
    std::fs::remove_file(chain.last().unwrap()).unwrap();
    space.grant("anna", Role::Manager).unwrap();
    assert_eq!(office.files("people").len(), people.len() + 1);
    assert_eq!(office.files(&office.chain_folder()).len(), chain.len() + 1);
    office.goes_on_without_ben("while it runs");
}

/// A computer that has read nothing yet meets a damaged list: it says so, each time, until one that has read it puts it right. And a computer that has
/// read only a part of it writes nothing into the gap.
#[test]
fn who_has_not_read_the_list_is_told_that_it_is_damaged() {
    for which in ["people", "chain"] {
        for how in ["gone", "rubbish"] {
            let case = format!("{which}: {how}");
            let office = office();
            let books = office.owner.space("books", false).unwrap();
            let phone_pc = Computer::new(office.dir.path(), "phone");
            let code = office.owner.invite_device().unwrap();
            let folder = if which == "people" { String::from("people") } else { office.chain_folder() };
            let count = office.files(&folder).len();
            // What Anna's computer has read by now ends here.
            let annas = office.annas_pc.connect().unwrap();
            let hers = annas.space("books", false).unwrap();
            hers.role().unwrap();
            // Ben writes in both of these roles, so the space keeps its key. (With a new key the index would lie under one that Anna's computer
            // cannot know yet.)
            for role in [Role::Editor, Role::Manager] {
                office.owner.invite_member(&format!("{role:?}")).unwrap();
                books.grant("ben", role).unwrap();
            }
            let file = office.files(&folder)[count].clone();
            let real = std::fs::read(&file).unwrap();
            match how {
                "gone" => std::fs::remove_file(&file).unwrap(),
                _ => std::fs::write(&file, b"rubbish").unwrap(),
            }
            for _ in 0..2 {
                let looked = phone_pc.join(&code).and_then(|phone| phone.space("books", false).map(|_| ()));
                assert!(matches!(looked, Err(DriveError::Corrupt { .. } | DriveError::Conflict { .. })), "{case}: {looked:?}");
                if which == "chain" {
                    assert!(matches!(phone_pc.connect().unwrap().space("books", false), Err(DriveError::Corrupt { .. })), "{case}");
                }
            }
            let refused = if which == "people" { annas.invite_device().map(|_| ()) } else { hers.log("new").unwrap().append("x").map(|_| ()) };
            assert!(matches!(refused, Err(DriveError::Corrupt { .. })), "{case}: {refused:?}");
            assert_eq!(hers.drive().unwrap().get("a.txt").unwrap(), b"one", "{case}");
            office.owners_pc.connect().unwrap().space("books", false).unwrap();
            assert_eq!(std::fs::read(&file).unwrap(), real, "{case}");
            hers.log("new").unwrap().append("x").unwrap();
            let phone = if which == "people" { phone_pc.join(&code) } else { phone_pc.connect() }.unwrap();
            assert_eq!(phone.space("books", false).unwrap().drive().unwrap().get("a.txt").unwrap(), b"one", "{case}");
        }
    }
}

/// Ben becomes a viewer, so the space gets a new key and the old one goes from the drive. Anna's program has only asked for her role by then, and an entry
/// before the new key is damaged. She is told of the damage, and not that nobody has given her computer a key.
#[test]
fn who_finds_no_key_because_of_a_damaged_list_is_told_of_the_damage() {
    for which in ["people", "chain"] {
        for how in ["gone", "rubbish"] {
            let case = format!("{which}: {how}");
            let office = office();
            let folder = if which == "people" { String::from("people") } else { office.chain_folder() };
            let count = office.files(&folder).len();
            let annas = office.annas_pc.connect().unwrap();
            let hers = annas.space("books", false).unwrap();
            hers.role().unwrap();
            for name in ["carla", "dora"] {
                office.owner.invite_member(name).unwrap();
            }
            office.owner.space("books", false).unwrap().grant("ben", Role::Viewer).unwrap();
            let file = office.files(&folder)[count].clone();
            match how {
                "gone" => std::fs::remove_file(&file).unwrap(),
                _ => std::fs::write(&file, b"rubbish").unwrap(),
            }
            let answers = [hers.drive().map(|_| ()), hers.log("new").and_then(|log| log.append("x")).map(|_| ())];
            for refused in answers {
                assert!(matches!(refused, Err(DriveError::Corrupt { .. })), "{case}: {refused:?}");
            }
            // The owner's computer has read the list, and puts it right.
            office.owners_pc.connect().unwrap().space("books", false).unwrap();
            assert_eq!(hers.drive().unwrap().get("a.txt").unwrap(), b"one", "{case}");
        }
    }
}

/// Rubbish at the next number, from anybody who can write into the folder: before, it stopped the account for good.
#[test]
fn rubbish_behind_the_list_stops_nobody() {
    let office = office();
    let drive = office.drive();
    let chain = office.chain_folder();
    for round in 0..3 {
        for folder in ["people", chain.as_str()] {
            let next = office.files(folder).len();
            let rubbish = if round == 1 { vec![b' '; 100 << 10] } else { b"rubbish".to_vec() };
            drive.put(&format!("{folder}/{next:012}.json"), &rubbish).unwrap();
        }
        office.anna.members().unwrap();
        let name = format!("guest {round}");
        office.owner.invite_member(&name).unwrap();
        office.owner.space("books", false).unwrap().grant("anna", if round == 1 { Role::Editor } else { Role::Viewer }).unwrap();
    }
    office.owner.space("books", false).unwrap().grant("anna", Role::Editor).unwrap();
    office.owner.remove_member("ben", false).unwrap();
    assert_eq!(office.anna.members().unwrap().len(), 5);
    let space = office.annas_pc.connect().unwrap().space("books", false).unwrap();
    space.drive().unwrap().put("b.txt", b"two").unwrap();
    // The bytes that were passed over cannot be exchanged later for an entry that holds.
    let people = office.people();
    let again = Computer::new(office.dir.path(), "tablet").join(&office.owner.invite_device().unwrap()).unwrap();
    assert_eq!(again.inner.people().unwrap().head_as_of(people.next), people.head_as_of(people.next));
    assert_eq!(names(again.space("books", false).unwrap().drive().unwrap().as_ref()), ["a.txt", "b.txt"]);
}

/// Ben keeps an entry that he could sign before he was out, and puts it in the place of the one that put him out. Whoever has read the removal knows
/// that he is out, and puts it back. When Ben was an owner, too, his entry can say that the other one is out: then nobody can tell who was first. The
/// computers go on with what they have read, add nothing, and say so, until somebody deletes the file.
#[test]
fn an_entry_in_the_place_of_a_removal_is_not_taken_by_whoever_has_read_it() {
    for owners in [false, true] {
        an_entry_in_the_place_of_a_removal(owners);
    }
}

fn an_entry_in_the_place_of_a_removal(owners: bool) {
    let office = office();
    if owners {
        office.owner.set_rank("ben", Rank::Owner).unwrap();
    }
    let people = office.people();
    let invite = crate::keys::SecretKeys::generate().unwrap().public;
    let own = hex(office.ben.inner.me.member.as_bytes());
    let drive = office.drive();
    let what = if owners {
        PeopleOp::RemoveMember { member: hex(office.owner.inner.me.member.as_bytes()) }
    } else {
        PeopleOp::Invite { invite, member: own, name: None, until: now() + 60, with_keys: false }
    };
    people_test::append_at(&drive, &people, &office.ben.inner.me.keys, now(), what);
    let at = format!("people/{:012}.json", people.next);
    let his = drive.get(&at).unwrap();
    drive.delete(&at).unwrap();
    office.owner.remove_member("ben", true).unwrap();
    office.annas_pc.connect().unwrap().space("books", false).unwrap().drive().unwrap();
    let real = drive.get(&at).unwrap();
    // The removal was followed by nothing yet, for these two.
    drive.put(&at, &his).unwrap();
    for pc in [&office.owners_pc, &office.annas_pc].into_iter().filter(|_| owners) {
        let service = pc.connect().unwrap();
        assert_eq!(service.members().unwrap().len(), 2);
        let space = service.space("books", false).unwrap();
        assert_eq!(space.members().unwrap().len(), 2);
        assert_eq!(space.drive().unwrap().get("a.txt").unwrap(), b"one");
        assert!(matches!(service.invite_device(), Err(DriveError::Corrupt { .. })));
    }
    if owners {
        drive.delete(&at).unwrap();
    }
    office.owners_pc.connect().unwrap();
    assert_eq!(drive.get(&at).unwrap(), real);
    office.goes_on_without_ben("put back");
}

/// Ben showed the owner's new computer an entry of his own first, and the others the real one. That computer finds out, and takes what the others have.
#[test]
fn a_computer_that_was_shown_another_list_takes_the_right_one() {
    let office = office();
    let phone_pc = Computer::new(office.dir.path(), "phone");
    phone_pc.join(&office.owner.invite_device().unwrap()).unwrap();
    let drive = office.drive();
    let people = office.people();
    let own = hex(office.ben.inner.me.member.as_bytes());
    let what = PeopleOp::Invite { invite: crate::keys::SecretKeys::generate().unwrap().public, member: own, name: None, until: now() + 60, with_keys: false };
    people_test::append_at(&drive, &people, &office.ben.inner.me.keys, now(), what);
    assert_eq!(phone_pc.connect().unwrap().members().unwrap().len(), 3);
    drive.delete(&format!("people/{:012}.json", people.next)).unwrap();
    office.owner.remove_member("ben", true).unwrap();
    let phone = phone_pc.connect().unwrap();
    assert_eq!(phone.members().unwrap().len(), 2);
    phone.invite_member("carla").unwrap();
    office.goes_on_without_ben("another list first");
}

/// The same, and what Ben showed to Anna's computer first is that he put the owner out, whose rank he had, too. Nobody can tell who was first. Her
/// computer goes on with what it has read and adds nothing, until it joins again.
#[test]
fn a_computer_that_cannot_tell_which_list_is_right_joins_again() {
    let office = office();
    office.owner.set_rank("ben", Rank::Owner).unwrap();
    let drive = office.drive();
    let people = office.people();
    let what = PeopleOp::RemoveMember { member: hex(office.owner.inner.me.member.as_bytes()) };
    people_test::append_at(&drive, &people, &office.ben.inner.me.keys, now(), what);
    office.annas_pc.connect().unwrap();
    drive.delete(&format!("people/{:012}.json", people.next)).unwrap();
    office.owner.remove_member("ben", true).unwrap();
    let annas = office.annas_pc.connect().unwrap();
    assert!(annas.members().unwrap().iter().any(|member| member.name == "ben"));
    assert!(matches!(annas.invite_device(), Err(DriveError::Corrupt { .. })));
    let code = office.owner.invite_member("anna again").unwrap();
    assert_eq!(office.annas_pc.join(&code).unwrap().members().unwrap().len(), 3);
    office.owner.space("books", false).unwrap().grant("anna again", Role::Editor).unwrap();
    office.owner.remove_member("anna", true).unwrap();
    office.goes_on_without_ben("she joined again");
}

/// An entry of a chain that names more of the people log than there is: it could hold one day. The chain goes on without it, and it never does.
#[test]
fn an_entry_that_names_a_state_to_come_never_holds() {
    let office = office();
    let drive = office.drive();
    let space = office.owner.space("books", false).unwrap();
    let chain = || space.with_chain(|chain, _| Ok(chain.clone())).unwrap();
    let ben = hex(office.ben.inner.me.member.as_bytes());
    let people = office.people().next;
    // He gives himself the role again as of later. He is known, and he did sign it: so perhaps the list of people was cut, and nobody adds anything to
    // the space before that is clear. Everybody reads on.
    let grant = ChainOp::Grant { member: ben, role: "manager".into() };
    chain_test::forge(&drive, &chain(), &office.ben.inner.me.keys, people + 3, grant.clone());
    assert_eq!(space.members().unwrap().len(), 3);
    assert_eq!(office.anna.space("books", false).unwrap().drive().unwrap().get("a.txt").unwrap(), b"one");
    assert!(matches!(space.revoke("ben"), Err(DriveError::Corrupt { .. })));
    office.owner.remove_member("ben", false).unwrap();
    // And somebody whom nobody knows does it.
    let stranger = crate::keys::SecretKeys::generate().unwrap();
    for _ in 0..2 {
        chain_test::forge(&drive, &chain(), &stranger, office.people().next + 3, grant.clone());
        space.grant("anna", Role::Manager).unwrap();
        space.grant("anna", Role::Editor).unwrap();
    }
    for name in ["x", "y", "z", "u", "v"] {
        office.owner.invite_member(name).unwrap();
    }
    for service in [&office.owner, &office.anna] {
        assert_eq!(service.space("books", false).unwrap().members().unwrap().len(), 2);
    }
    assert!(office.ben.space("books", false).is_err());
}

/// Entries that do not follow, signed by somebody who is still in. Whoever has read the list knows that nothing was exchanged before the first of them,
/// but not before the second. The one who signs them is taken out, and that ends it.
#[test]
fn whoever_signs_entries_that_do_not_follow_is_taken_out() {
    let office = office();
    let drive = office.drive();
    let loose = |service: &Service| {
        let people = office.people();
        people_test::write(&drive, &people, &service.inner.me.keys, 1, now(), &"ab".repeat(48), &PeopleOp::Withdraw { invite: "cd".repeat(16) });
    };
    loose(&office.anna);
    office.owner.invite_member("carla").unwrap();
    loose(&office.anna);
    loose(&office.anna);
    let refused = office.owner.invite_member("dora");
    assert!(matches!(refused, Err(DriveError::Corrupt { .. })), "{refused:?}");
    assert_eq!(office.ben.members().unwrap().len(), 4, "everybody goes on reading");
    assert_eq!(office.ben.space("books", false).unwrap().drive().unwrap().get("a.txt").unwrap(), b"one");
    office.owner.remove_member("anna", true).unwrap();
    office.owner.invite_member("dora").unwrap();
    assert_eq!(office.ben.members().unwrap().len(), 4);
    let phone = Computer::new(office.dir.path(), "phone").join(&office.owner.invite_device().unwrap()).unwrap();
    assert_eq!(phone.members().unwrap().len(), 4);
}

/// The same in the chain of a space, by one of its managers.
#[test]
fn whoever_signs_entries_of_a_chain_that_do_not_follow_is_taken_out() {
    let office = office();
    let drive = office.drive();
    let space = office.owner.space("books", false).unwrap();
    for _ in 0..2 {
        let (chain, people) = space.with_chain(|chain, people| Ok((chain.clone(), people.next))).unwrap();
        chain_test::write(&drive, &chain, &office.ben.inner.me.keys, people, now(), &"ab".repeat(48), &ChainOp::Seen);
    }
    assert!(matches!(space.grant("anna", Role::Viewer), Err(DriveError::Corrupt { .. })));
    assert_eq!(space.drive().unwrap().get("a.txt").unwrap(), b"one");
    office.owner.remove_member("ben", true).unwrap();
    space.grant("anna", Role::Manager).unwrap();
    office.goes_on_without_ben("a chain");
}

/// A plain member fills the list. It takes nobody the last entries: with them an owner takes him out.
#[test]
fn one_member_does_not_fill_the_list() {
    let office = office();
    let codes = || office.anna.invite_device();
    // So many open codes at most, and so many entries.
    let open: Vec<_> = (0..OPEN_INVITES_MAX).map(|_| codes().unwrap()).collect();
    assert!(denied(codes()).contains("join codes"));
    drop(open);
    let mut entries = 0;
    let refused = loop {
        let invitations = office.anna.invitations().unwrap();
        let mine = invitations.iter().find(|i| i.by == "anna");
        let done = match mine {
            Some(code) => office.anna.inner.append(&PeopleOp::Withdraw { invite: code.id.clone() }, None).map(|_| ()),
            None => codes().map(|_| ()),
        };
        match done {
            Ok(()) => entries += 1,
            Err(e) => break e,
        }
        assert!(entries < ENTRIES_MAX, "nothing stops her");
    };
    assert!(refused.to_string().contains("the most there can be"), "{refused}");
    // Her program asks nobody and goes on: what it writes is refused, and does not count either.
    let before = office.people();
    let own = hex(office.anna.inner.me.member.as_bytes());
    for _ in 0..3 {
        let what = PeopleOp::Invite { invite: crate::keys::SecretKeys::generate().unwrap().public, member: own.clone(), name: None, until: now() + 60, with_keys: false };
        people_test::append_at(&office.drive(), &office.people(), &office.anna.inner.me.keys, now(), what);
    }
    assert_eq!(office.people().invites.len(), before.invites.len());
    office.owner.remove_member("anna", true).unwrap();
    assert_eq!(office.owner.members().unwrap().len(), 2);
}

/// The last entries are for owners: nobody else adds one, nobody joins but with the code of an owner, and no program ends old codes by itself.
#[test]
fn the_last_entries_are_for_what_an_owner_does() {
    let office = office();
    let early = office.ben.invite_member("early").unwrap();
    let mut people = office.people();
    let (drive, keys) = (office.drive(), &office.owner.inner.me.keys);
    let filler = |n: u64| {
        let member = hex(&crate::util::random::<16>().unwrap());
        if n % 2 == 0 {
            PeopleOp::Rank { member: hex(office.anna.inner.me.member.as_bytes()), rank: if n % 4 == 0 { Rank::Administrator } else { Rank::Member } }
        } else {
            PeopleOp::Space { space: member.clone(), tag: format!("{member}{member}"), name: String::new(), first: member.repeat(3) }
        }
    };
    let mut n = 0;
    while !people.is_nearly_full() {
        people.append(&drive, &filler(n), keys, None).unwrap();
        n += 1;
    }
    assert!(denied(office.ben.invite_member("late")).contains("nearly full"));
    assert!(denied(Computer::new(office.dir.path(), "early").join(&early).map(|_| ())).contains("nearly full"));
    let code = office.owner.invite_member("carla").unwrap();
    Computer::new(office.dir.path(), "carla").join(&code).unwrap();
    office.owner.inner.append(&PeopleOp::RemoveMember { member: hex(office.ben.inner.me.member.as_bytes()) }, None).unwrap();
    assert!(office.ben.members().is_err());
    assert!(people.next < ENTRIES_MAX && ENTRIES_MAX - people.next <= OWNERS_ENTRIES);
}

/// Anna's device keeps its keys if somebody without the right to do so tries to remove her. Example: Carl is a plain member and writes the entry "remove Anna"
/// into the folder. The other cases are a damaged last entry, a deleted last entry, an entry of another account, an unknown key, a removed administrator,
/// and an administrator who replaces the entry of his own removal.
#[test]
fn a_list_that_does_not_hold_makes_nobody_forget_a_key() {
    for how in ["rubbish at the end", "the last one gone", "the first of another account", "a foreign key", "a plain member", "somebody who is out", "another history"] {
        let office = office();
        let carl = Computer::new(office.dir.path(), "carl").join(&office.owner.invite_member("carl").unwrap()).unwrap();
        let of_before = office.people();
        office.owner.remove_member("ben", true).unwrap();
        // Anna's computer has read the whole list, including the removal of Ben.
        assert_eq!(office.anna.members().unwrap().len(), 3, "{how}");
        let drive = office.drive();
        let files = office.files("people");
        let takes_anna_out = || PeopleOp::RemoveMember { member: hex(office.anna.inner.me.member.as_bytes()) };
        match how {
            "rubbish at the end" => std::fs::write(files.last().unwrap(), b"rubbish").unwrap(),
            "the last one gone" => std::fs::remove_file(files.last().unwrap()).unwrap(),
            "the first of another account" => {
                let elsewhere = folder();
                Computer::new(elsewhere.path(), "x").connect().unwrap();
                std::fs::copy(elsewhere.path().join("people").join(files[0].file_name().unwrap()), &files[0]).unwrap();
            }
            "a foreign key" => people_test::append_at(&drive, &office.people(), &SecretKeys::generate().unwrap(), now(), takes_anna_out()),
            "a plain member" => people_test::append_at(&drive, &office.people(), &carl.inner.me.keys, now(), takes_anna_out()),
            "somebody who is out" => people_test::append_at(&drive, &office.people(), &office.ben.inner.me.keys, now(), takes_anna_out()),
            _ => {
                // Ben was an administrator until his removal. He deletes that entry and writes "remove Anna" in its place.
                for file in &files[usize::try_from(of_before.next).unwrap()..] {
                    std::fs::remove_file(file).unwrap();
                }
                people_test::append_at(&drive, &of_before, &office.ben.inner.me.keys, now(), takes_anna_out());
            }
        }
        // Check the running program and one that is started now.
        let started = office.annas_pc.connect();
        for anna in std::iter::once(&office.anna).chain(&started) {
            assert!(anna.forget_device().is_err(), "{how}");
        }
        let entry = crate::service::entry_of(&office.annas_pc.service);
        assert!(office.annas_pc.keyring.get(&entry).unwrap().is_some(), "{how}: the keys are there");
    }
}
