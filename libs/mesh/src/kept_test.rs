use std::{convert::Infallible, fs};

use azul_crypto::rng::OsRng;

use super::*;
use crate::{
    help::{id, keys, list, server, signed, Folder, KIND, NOW},
    list::{Removed, Server, TakenOut, MOST_BEFORE},
};

#[cfg(unix)]
fn rights(path: &Path, mode: u32) {
    fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap();
}

fn reply(answer: (&str, Vec<u8>)) -> Result<Reply, Failed> {
    Ok(Reply { first: answer.0.as_bytes().to_vec(), body: answer.1, end: Vec::new() })
}

fn put(servers: &[Server]) -> impl FnOnce(&mut List) -> Result<(), Infallible> + '_ {
    |list| {
        servers.iter().for_each(|server| list.put(server.clone()));
        Ok(())
    }
}

fn take_out(name: &'static str) -> impl FnOnce(&mut List) -> Result<(), Infallible> {
    move |list| {
        assert!(matches!(list.take_out(name), TakenOut::Server(_)));
        Ok(())
    }
}

/// A change that changes nothing.
fn nothing(_: &mut List) -> Result<(), Infallible> {
    Ok(())
}

/// A file of the CI in the place of the one of the proxy: the owner is the same, and it is trouble, not a list and not "no list".
#[test]
fn the_file_of_another_kind_of_network_is_no_list() {
    let folder = Folder::new("kind");
    let (public, secret) = keys();
    let path = folder.path().join("servers");
    let of = |kind| Kept::new(&path, kind, "main", public.clone());
    let founded = of(NetworkKind::Ci).found(&secret, NOW, &mut OsRng, put(&[server("a", id(1))])).unwrap();
    assert_eq!(founded.known.list().kind, NetworkKind::Ci);
    let proxy = of(NetworkKind::Proxy);
    assert!(matches!(proxy.read(), Err(Trouble::Refused(Refused::OtherKind(NetworkKind::Ci)))));
    assert_eq!((proxy.member("main", &id(1)), of(NetworkKind::Ci).member("main", &id(1))), (Member::NotKnown, Member::Yes));
    let before = std::fs::read(&path).unwrap();
    let is_refused = |changed| matches!(changed, Err(NotChanged::Trouble(Trouble::Refused(Refused::OtherKind(NetworkKind::Ci)))));
    assert!(is_refused(proxy.change(&secret, NOW, &mut OsRng, nothing)) && is_refused(proxy.found(&secret, NOW, &mut OsRng, nothing)), "the owner signs no proxy list over the one of the CI");
    assert_eq!(proxy.offer(&founded.known.text()).unwrap_err(), Refused::OtherKind(NetworkKind::Ci));
    // A good list of the proxy does not take the place of the file of the CI either.
    let good = Kept::new(&folder.path().join("good"), NetworkKind::Proxy, "main", public.clone()).found(&secret, NOW, &mut OsRng, put(&[server("p", id(9))])).unwrap();
    assert!(matches!(proxy.offer(&good.known.text()).unwrap().stored, Stored::Not(why) if matches!(*why, Trouble::Refused(Refused::OtherKind(NetworkKind::Ci)))));
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn no_change_is_lost_when_many_change_the_list_at_once() {
    let folder = Folder::new("many");
    let (public, secret) = keys();
    let path = folder.path().join("servers");
    drop(Kept::new(&path, KIND, "main", public.clone()).found(&secret, NOW, &mut OsRng, nothing).unwrap());
    std::thread::scope(|threads| {
        for thread in 0..4u8 {
            let (path, public, secret) = (&path, public.clone(), &secret);
            threads.spawn(move || {
                // As another program would: nothing is shared but the file.
                let kept = Kept::new(path, KIND, "main", public);
                for turn in 0..5u8 {
                    let number = thread * 5 + turn;
                    drop(kept.change(secret, NOW, &mut OsRng, put(&[server(&format!("s{number:02}"), id(number))])).unwrap());
                }
            });
        }
    });
    let last = Kept::new(&path, KIND, "main", public).read().unwrap().unwrap();
    assert_eq!((last.list().serial, last.list().servers.len(), last.list().before.len()), (21, 20, MOST_BEFORE));
}

#[test]
fn a_file_that_is_longer_than_any_list_is_refused_by_its_length() {
    let folder = Folder::new("long");
    let path = folder.path().join("servers");
    fs::write(&path, "x".repeat(MOST_KNOWN_BYTES + 1)).unwrap();
    assert!(matches!(Kept::new(&path, KIND, "main", keys().0).read(), Err(Trouble::Refused(Refused::Malformed(Wrong::TooLong)))));
}

#[test]
fn an_offered_list_is_kept_only_when_it_is_newer() {
    let folder = Folder::new("offer");
    let (public, secret) = keys();
    let kept = Kept::new(&folder.path().join("servers"), KIND, "main", public);
    assert_eq!(kept.read().unwrap(), None);
    let one = Known::alone(signed(list(1, &[server("a", id(1))]), &secret));
    let two = Known::alone(signed(List { before: vec![one.list().digest()], ..list(2, &[]) }, &secret));
    for news in [News::Newer, News::Same] {
        let offered = kept.offer(&two.text()).unwrap();
        assert_eq!(offered.taken, Taken { held: two.clone(), news, theirs: two.stand() });
        assert!(matches!(offered.stored, Stored::Safe));
    }
    assert_eq!(kept.offer(&one.text()).unwrap_err(), Refused::Older { serial: 1, held: 2 });
    let other = signed(list(2, &[server("a", id(1))]), &secret);
    assert_eq!(kept.offer(other.text()).unwrap().taken.news, News::Conflict { serial: 2 });
    assert_eq!(kept.read().unwrap(), Some(two));
}

/// A service holds a list, and a command of the same machine takes a server out.
#[test]
fn a_running_service_sees_the_change_of_a_command_at_the_next_question() {
    let folder = Folder::new("command");
    let (public, secret) = keys();
    let path = folder.path().join("servers");
    let (service, command) = (Arc::new(Kept::new(&path, KIND, "main", public.clone())), Kept::new(&path, KIND, "main", public));
    assert!(matches!(service.held(), Held::NoFile));
    drop(command.found(&secret, NOW, &mut OsRng, put(&[server("a", id(1))])).unwrap());
    let first = service.held();
    assert_eq!(first.member(&id(1)), Member::Yes);
    assert!(Arc::ptr_eq(first.known().unwrap(), service.held().known().unwrap()), "an unchanged file is not read again");
    let second = command.change(&secret, NOW, &mut OsRng, take_out("a")).unwrap().known;
    assert_eq!((service.member("main", &id(1)), service.members().member("main", &id(1)), service.member("other", &id(1))), (Member::No, Member::No, Member::No));
    assert_eq!(service.offer(&second.text()).unwrap().taken.held, *second);
    fs::remove_file(&path).unwrap();
    assert!(matches!(service.held(), Held::NoFile));
    assert_eq!(service.held().member(&id(1)), Member::No);
}

#[test]
fn a_damaged_file_is_trouble_and_never_no_list() {
    let folder = Folder::new("damaged");
    let (public, secret) = keys();
    let good = Known::alone(signed(list(3, &[server("a", id(1))]), &secret));
    let newer = Known::alone(signed(List { before: vec![good.list().digest()], ..list(4, &[]) }, &secret));
    let text = good.text();
    for (number, content) in [String::new(), text[..text.len() / 2].to_string(), text.replace("serial 3", "serial 9"), "x".repeat(MOST_KNOWN_BYTES * 2)].into_iter().enumerate() {
        let path = folder.path().join(format!("servers{number}"));
        let kept = Kept::new(&path, KIND, "main", public.clone());
        drop(kept.offer(&text).unwrap());
        fs::write(&path, &content).unwrap();
        assert!(kept.read().is_err());
        assert!(matches!(kept.held(), Held::Before(known, trouble) if *known == good && matches!(*trouble, Trouble::Refused(_))), "the running service goes on with what it knew");
        // One that starts now knows nobody, and does not say that it has none.
        let fresh = Kept::new(&path, KIND, "main", public.clone());
        assert!(matches!(fresh.held(), Held::NotRead(_)));
        assert_eq!(fresh.held().member(&id(1)), Member::NotKnown);
        assert_eq!(fresh.answer(&id(1), &kept.question()).unwrap().0, "unread");
        // No server writes over a file that cannot be read; a newer list holds all the same.
        assert!(matches!(kept.offer_from_server(&newer.text()).unwrap().stored, Stored::Not(why) if matches!(*why, Trouble::Refused(_))));
        assert!(matches!(kept.held(), Held::NotStored(known, _) if *known == newer));
        assert_eq!(kept.held().member(&id(1)), Member::No);
        assert!(matches!(kept.change(&secret, NOW, &mut OsRng, nothing), Err(NotChanged::Trouble(Trouble::Refused(_)))));
        assert_eq!(fs::read_to_string(&path).unwrap(), content);
        // The person who looks after it puts the last good file back, which is older by now.
        fs::write(&path, &text).unwrap();
        assert_eq!(kept.held().member(&id(1)), Member::No);
        drop(kept.question());
        assert!(matches!(kept.held(), Held::List(known) if *known == newer));
        assert_eq!(kept.read().unwrap(), Some(newer.clone()));
    }
}

/// The disk is full, or the rights are wrong, when the list comes that takes a server out.
#[cfg(unix)]
#[test]
fn a_removal_counts_at_once_also_when_it_cannot_be_stored() {
    let folder = Folder::new("full");
    let (public, secret) = keys();
    let path = folder.path().join("servers");
    let (kept, others) = (Kept::new(&path, KIND, "main", public.clone()), folder.path().join("others"));
    fs::create_dir(&others).unwrap();
    rights(&others, 0o700);
    let owner = Kept::new(&others.join("servers"), KIND, "main", public.clone());
    let one = owner.found(&secret, NOW, &mut OsRng, put(&[server("a", id(1)), server("b", id(2))])).unwrap().known;
    drop(kept.offer(&one.text()).unwrap());
    let two = owner.change(&secret, NOW, &mut OsRng, take_out("a")).unwrap().known;
    rights(folder.path(), 0o500);
    if File::create(folder.path().join("probe")).is_ok() {
        rights(folder.path(), 0o700);
        return; // root writes everywhere
    }
    assert!(matches!(kept.offer(&two.text()).unwrap().stored, Stored::Not(why) if matches!(*why, Trouble::Io(..))));
    let is_unstored = |kept: &Kept| matches!(kept.held(), Held::NotStored(known, why) if *known == *two && matches!(*why, Trouble::Io(..)));
    assert!(is_unstored(&kept) && kept.held().member(&id(1)) == Member::No);
    assert_eq!(kept.read().unwrap().as_ref(), Some(&*one), "the file is the old one");
    drop(kept.question());
    assert!(is_unstored(&kept), "it was tried again, and still does not work");
    // The first list of a server that never had one.
    let first = Kept::new(&folder.path().join("first"), KIND, "main", public);
    assert!(matches!(first.offer(&two.text()).unwrap().stored, Stored::Not(_)));
    assert!(is_unstored(&first));
    rights(folder.path(), 0o700);
    for kept in [&kept, &first] {
        drop(kept.question());
        assert!(matches!(kept.held(), Held::List(known) if *known == *two));
        assert_eq!(kept.read().unwrap().as_ref(), Some(&*two));
    }
}

#[test]
fn a_backup_of_the_file_brings_nobody_back() {
    let folder = Folder::new("backup");
    let (public, secret) = keys();
    let path = folder.path().join("servers");
    let kept = Kept::new(&path, KIND, "main", public);
    drop(kept.found(&secret, NOW, &mut OsRng, put(&[server("a", id(1)), server("b", id(2))])).unwrap());
    let backup = fs::read(&path).unwrap();
    let two = kept.change(&secret, NOW, &mut OsRng, take_out("a")).unwrap().known;
    fs::write(&path, &backup).unwrap();
    assert!(matches!(kept.held(), Held::NotStored(known, why) if *known == *two && matches!(*why, Trouble::OldFile(_))));
    assert_eq!(kept.held().member(&id(1)), Member::No);
    // The owner makes his next change from the newest, and not from the file.
    let three = kept.change(&secret, NOW, &mut OsRng, nothing).unwrap().known;
    assert_eq!((three.list().serial, three.list().servers.len(), three.list().removed.len()), (3, 1, 1));
    fs::write(&path, &backup).unwrap();
    drop(kept.question());
    assert!(matches!(kept.held(), Held::List(known) if known.list().serial == 3));
    assert_eq!(kept.read().unwrap().unwrap(), *three, "it is written again");
    // The same server with the same keys never comes back; with new ones it does.
    let refused = kept.change(&secret, NOW, &mut OsRng, put(&[server("a", id(1))]));
    assert!(matches!(refused, Err(NotChanged::Trouble(Trouble::Refused(Refused::Malformed(Wrong::WasRemoved(name))))) if name == "a"));
    drop(kept.change(&secret, NOW, &mut OsRng, put(&[server("a", id(3))])).unwrap());
    assert_eq!([1, 2, 3].map(|number| kept.held().member(&id(number))), [Member::No, Member::Yes, Member::Yes]);
}

/// An old network of the same owner and name has higher numbers.
#[test]
fn a_network_that_is_founded_again_knows_nothing_of_the_one_before() {
    let folder = Folder::new("again");
    let (public, secret) = keys();
    let path = folder.path().join("servers");
    let [service, asleep, owner] = [(); 3].map(|()| Kept::new(&path, KIND, "main", public.clone()));
    drop(owner.found(&secret, NOW, &mut OsRng, put(&[server("thief", id(6)), server("b", id(2))])).unwrap());
    let old = owner.change(&secret, NOW, &mut OsRng, put(&[server("a", id(1))])).unwrap().known;
    assert_eq!([&service, &asleep].map(|kept| kept.held().member(&id(6))), [Member::Yes, Member::Yes]);
    fs::remove_file(&path).unwrap();
    assert!(matches!(service.held(), Held::NoFile));
    let new = owner.found(&secret, NOW, &mut OsRng, put(&[server("b", id(2))])).unwrap().known;
    assert_ne!(new.list().origin, old.list().origin);
    assert!(matches!(service.held(), Held::List(known) if *known == *new), "a service that runs goes with it");
    assert_eq!(service.offer(&old.text()).unwrap_err(), Refused::OtherOrigin);
    assert_eq!([service.held().member(&id(6)), service.held().member(&id(2))], [Member::No, Member::Yes]);
    // One that did not look while the file was gone lets nobody in, takes no list and writes none, whoever gives it.
    assert!(matches!(asleep.held(), Held::FoundedAgain));
    assert_eq!([6, 2].map(|number| asleep.held().member(&id(number))), [Member::NotKnown, Member::NotKnown]);
    for list in [&old, &new] {
        assert_eq!(asleep.offer(&list.text()).unwrap_err(), Refused::OtherOrigin);
        assert!(matches!(asleep.take(&id(2), reply(("list", list.text().into_bytes()))), Err(why) if matches!(*why, NotCompared::Refused(Refused::OtherOrigin))));
    }
    assert_eq!(asleep.answer(&id(2), &asleep.question()).unwrap().0, "unread");
    assert_eq!(owner.read().unwrap().as_ref(), Some(&*new));
    // A person acts: the file is taken away and the new list given, and then it goes with it.
    fs::remove_file(&path).unwrap();
    drop(asleep.question());
    assert!(!path.exists() && matches!(asleep.held(), Held::NoFile));
    assert_eq!(asleep.offer(&new.text()).unwrap().taken.held, *new);
    assert!(matches!(asleep.held(), Held::List(known) if *known == *new));
    // The other way round it is the same: the old file under a service that has the new list. When the right one is back, all is well.
    assert!(matches!(service.held(), Held::List(_)));
    fs::write(&path, old.text()).unwrap();
    assert!(matches!(service.held(), Held::FoundedAgain));
    fs::write(&path, new.text()).unwrap();
    assert!(matches!(service.held(), Held::List(known) if *known == *new));
}

/// The owner takes the file away while the service cannot store what it knows, and an answer is still on its way.
#[cfg(unix)]
#[test]
fn a_file_that_was_taken_away_does_not_come_back_by_itself() {
    let folder = Folder::new("left");
    let (public, secret) = keys();
    let path = folder.path().join("servers");
    let kept = Kept::new(&path, KIND, "main", public);
    let one = kept.found(&secret, NOW, &mut OsRng, put(&[server("a", id(1)), server("b", id(2))])).unwrap().known;
    rights(folder.path(), 0o755);
    drop(kept.question());
    assert!(matches!(kept.held(), Held::NotStored(..)));
    fs::remove_file(&path).unwrap();
    rights(folder.path(), 0o700);
    assert!(matches!(kept.held(), Held::NoFile));
    assert_eq!(kept.held().member(&id(1)), Member::No);
    drop(kept.question());
    let came = kept.take(&id(1), reply(("list", one.text().into_bytes())));
    assert!(matches!(came, Err(why) if matches!(*why, NotCompared::Refused(Refused::NoNetwork))));
    drop(kept.answer(&id(1), &Kept::give(&one)));
    assert!(!path.exists() && matches!(kept.held(), Held::NoFile));
    // The owner himself brings it back.
    drop(kept.offer(&one.text()).unwrap());
    let before = kept.held();
    assert!(matches!(&before, Held::List(known) if **known == *one));
    // It is taken away while a thread that has seen the list waits to write it: before and after another one has seen that it is gone.
    fs::remove_file(&path).unwrap();
    for _ in 0..2 {
        assert!(matches!(kept.store(&one, &before, By::Owner), Err(Trouble::Refused(Refused::NoNetwork))));
        assert!(!path.exists() && matches!(kept.held(), Held::NoFile));
    }
}

#[test]
fn a_server_that_leaves_is_out_at_once_and_only_its_owner_brings_it_back() {
    let folder = Folder::new("leave");
    let (public, secret) = keys();
    let path = folder.path().join("servers");
    let kept = Kept::new(&path, KIND, "main", public.clone());
    let one = kept.found(&secret, NOW, &mut OsRng, put(&[server("a", id(1)), server("b", id(2))])).unwrap().known;
    let service = Kept::new(&path, KIND, "main", public);
    assert_eq!(service.held().member(&id(1)), Member::Yes);
    // A command of the same computer does it, while the service runs.
    assert_eq!(kept.leave().unwrap(), Left::Now);
    for kept in [&kept, &service] {
        assert!(matches!(kept.held(), Held::NoFile) && kept.held().member(&id(1)) == Member::No);
        assert_eq!(kept.offer_from_server(&one.text()).unwrap_err(), Refused::NoNetwork);
    }
    assert!(!path.exists());
    assert_eq!(kept.leave().unwrap(), Left::Before);
    drop(service.offer(&one.text()).unwrap());
    assert!(matches!(kept.held(), Held::List(known) if *known == *one));
}

/// A list that could not be stored holds without a file, so there is none to take away: who leaves then is out all the same.
#[cfg(unix)]
#[test]
fn a_server_that_leaves_before_its_list_is_stored_is_out_as_well() {
    let folder = Folder::new("leave-early");
    let (public, secret) = keys();
    let kept = Kept::new(&folder.path().join("servers"), KIND, "main", public);
    let one = Known::alone(signed(list(1, &[server("a", id(1))]), &secret));
    rights(folder.path(), 0o500);
    if File::create(folder.path().join("probe")).is_ok() {
        rights(folder.path(), 0o700);
        return; // root writes everywhere
    }
    drop(kept.offer(&one.text()).unwrap());
    rights(folder.path(), 0o700);
    assert!(matches!(kept.held(), Held::NotStored(..)) && kept.held().member(&id(1)) == Member::Yes);
    assert_eq!(kept.leave().unwrap(), Left::Before);
    assert!(matches!(kept.held(), Held::NoFile) && kept.held().member(&id(1)) == Member::No);
    drop(kept.question());
    assert!(matches!(kept.held(), Held::NoFile), "and no turn stores it afterwards");
}

/// The service holds a list that it could not store. A command of the same machine leaves the network, and there is no file that it could take away.
#[cfg(unix)]
#[test]
fn a_command_that_leaves_ends_a_list_that_only_the_service_holds() {
    let folder = Folder::new("leave-unstored");
    let (public, secret) = keys();
    let path = folder.path().join("servers");
    let service = Kept::new(&path, KIND, "main", public.clone());
    let one = Known::alone(signed(list(1, &[server("a", id(1))]), &secret));
    for round in 0..2 {
        rights(folder.path(), 0o755);
        drop(service.offer(&one.text()).unwrap());
        assert!(matches!(service.held(), Held::NotStored(..)) && service.held().member(&id(1)) == Member::Yes, "round {round}");

        // act: another program leaves, and the service puts its next question
        let command = Kept::new(&path, KIND, "main", public.clone());
        assert_eq!(command.leave().unwrap(), Left::Before);
        rights(folder.path(), 0o700);
        drop(service.question());
        assert!(!path.exists(), "round {round}: the service brought the list back");
        assert!(matches!(service.held(), Held::NoFile) && service.member("main", &id(1)) == Member::No);
        assert_eq!(service.offer_from_server(&one.text()).unwrap_err(), Refused::NoNetwork);
    }
    // the owner brings it back, and the old mark says nothing about that
    drop(service.offer(&one.text()).unwrap());
    assert!(matches!(service.held(), Held::List(known) if *known == one));
    let fresh = Kept::new(&path, KIND, "main", public);
    assert_eq!(fresh.held().member(&id(1)), Member::Yes);
}

/// A command of the owner signs number 3 while the service knows of another number 3 that it could not store.
#[cfg(unix)]
#[test]
fn a_file_with_another_list_of_the_same_number_is_said_and_not_written_over() {
    let folder = Folder::new("beside");
    let (public, secret) = keys();
    let path = folder.path().join("servers");
    let (service, command) = (Kept::new(&path, KIND, "main", public.clone()), Kept::new(&path, KIND, "main", public));
    let one = command.found(&secret, NOW, &mut OsRng, put(&[server("a", id(1)), server("b", id(2)), server("c", id(3))])).unwrap().known;
    assert_eq!(service.held().member(&id(1)), Member::Yes);
    let mut wanted = one.list().clone();
    drop(wanted.take_out("a"));
    let other = signed(List::follow(Some(&one), wanted, NOW).unwrap(), &secret);
    rights(folder.path(), 0o500);
    if File::create(folder.path().join("probe")).is_ok() {
        rights(folder.path(), 0o700);
        return; // root writes everywhere
    }
    drop(service.offer(other.text()).unwrap());
    rights(folder.path(), 0o700);
    let two = command.change(&secret, NOW, &mut OsRng, take_out("b")).unwrap().known;
    assert!(matches!(service.held(), Held::NotStored(..)));
    assert_eq!([1, 2, 3].map(|number| service.held().member(&id(number))), [Member::No, Member::No, Member::Yes], "both removals count");
    drop(service.question());
    assert!(matches!(service.held(), Held::NotStored(_, why) if matches!(*why, Trouble::OldFile(_) | Trouble::OtherFile(_))));
    let file = command.read().unwrap().unwrap();
    assert_eq!(file.newest(), two.newest(), "the change of the command is still there");
    assert_eq!([1, 2, 3].map(|number| file.list().server(&id(number)).is_some()), [false, false, true], "and whoever was taken out by the other one is out in the file");
    // So a program that starts now knows both removals, though nobody can be asked.
    let fresh = Kept::new(&path, KIND, "main", service.owner.clone());
    assert_eq!([1, 2, 3].map(|number| fresh.held().member(&id(number))), [Member::No, Member::No, Member::Yes]);
    let three = service.change(&secret, NOW, &mut OsRng, nothing).unwrap().known;
    assert_eq!((three.list().serial, three.list().servers.len(), three.list().removed.len()), (3, 1, 2));
    assert_eq!(command.read().unwrap().as_ref(), Some(&*three));
}

#[cfg(unix)]
#[test]
fn a_folder_that_others_can_open_or_write_to_is_said_and_not_used() {
    let folder = Folder::new("folder");
    let (public, secret) = keys();
    let kept = Kept::new(&folder.path().join("servers"), KIND, "main", public);
    let one = kept.found(&secret, NOW, &mut OsRng, put(&[server("a", id(1))])).unwrap().known;
    for mode in [0o770, 0o777, 0o704, 0o720] {
        rights(folder.path(), mode);
        assert!(matches!(kept.change(&secret, NOW, &mut OsRng, nothing), Err(NotChanged::Trouble(Trouble::OpenFolder(_)))), "{mode:o}");
        assert!(matches!(kept.held(), Held::NotStored(known, why) if *known == *one && matches!(*why, Trouble::OpenFolder(_))), "{mode:o}");
    }
    rights(folder.path(), 0o750);
    drop(kept.question());
    assert!(matches!(kept.held(), Held::List(_)));
    rights(folder.path(), 0o755);
    drop(kept.question());
    assert!(matches!(kept.held(), Held::NotStored(..)), "it is seen at the next turn, not only when a new list comes");
}

/// A disk that fails for a moment: the new list is read as soon as it can be, although the file is the same one.
#[cfg(unix)]
#[test]
fn a_file_that_could_not_be_read_for_a_moment_is_read_again() {
    let folder = Folder::new("moment");
    let (public, secret) = keys();
    let path = folder.path().join("servers");
    let (service, command) = (Kept::new(&path, KIND, "main", public.clone()), Kept::new(&path, KIND, "main", public));
    let first = Known::alone(signed(list(3, &[server("a", id(1))]), &secret));
    drop(command.offer(&first.text()).unwrap());
    assert_eq!(service.held().member(&id(1)), Member::Yes);
    drop(command.offer(signed(list(4, &[]), &secret).text()).unwrap());
    rights(&path, 0o000);
    if File::open(&path).is_ok() {
        return; // root reads every file
    }
    assert!(matches!(service.held(), Held::Before(list, trouble) if *list == first && matches!(*trouble, Trouble::Io(..))));
    rights(&path, 0o600);
    assert_eq!(service.held().member(&id(1)), Member::No);
}

#[test]
fn a_change_that_is_stopped_or_not_by_the_owner_leaves_the_list() {
    let folder = Folder::new("stopped");
    let (public, secret) = keys();
    let kept = Kept::new(&folder.path().join("servers"), KIND, "main", public);
    assert!(matches!(kept.change(&secret, NOW, &mut OsRng, nothing), Err(NotChanged::NoList)), "a network does not begin by mistake");
    let first = kept.found(&secret, NOW, &mut OsRng, |list| {
        // None of these is the change's to say.
        (list.kind, list.serial, list.issued, list.network, list.before) = (NetworkKind::Ci, 77, 1, "other".to_string(), vec![[1; 48]]);
        Ok::<(), Infallible>(())
    });
    let first = first.unwrap().known;
    assert!(matches!(kept.found(&secret, NOW, &mut OsRng, nothing), Err(NotChanged::IsThere)));
    assert_eq!((first.list().kind, first.list().serial, first.list().issued, first.list().network.as_str(), first.list().before.len()), (KIND, 1, NOW, "main", 0));
    assert!(matches!(kept.change(&secret, NOW, &mut OsRng, |_| Err("no")), Err(NotChanged::Stopped("no"))));
    assert!(matches!(kept.change(&keys().1, NOW, &mut OsRng, nothing), Err(NotChanged::NotTheOwner)));
    assert_eq!(kept.read().unwrap().as_ref(), Some(&*first));
}

#[test]
fn a_server_asks_for_a_newer_list_and_gives_its_own_to_one_that_is_behind() {
    let folder = Folder::new("ask");
    let (public, secret) = keys();
    let [one, two] = ["one", "two"].map(|name| (Kept::new(&folder.path().join(name), KIND, "main", public.clone()), id(if name == "one" { 1 } else { 2 })));
    let both = [server("one", one.1), server("two", two.1), server("three", id(3))];
    let ask = |asks: &(Kept, Id), has: &(Kept, Id)| {
        let first = asks.0.take(&has.1, reply(has.0.answer(&asks.1, &asks.0.question()).unwrap()))?;
        if let Next::Ask(more) = &first.next {
            let second = asks.0.take(&has.1, reply(has.0.answer(&asks.1, more).unwrap()))?;
            assert!(second.next == Next::Nothing || matches!(second.news, News::Conflict { .. }));
        }
        Ok::<News, Arc<NotCompared>>(first.news)
    };
    let row = |of: &(Kept, Id), other: &(Kept, Id)| of.0.rows(&of.1).into_iter().find(|row| row.id == other.1).unwrap().theirs;
    assert_eq!(ask(&one, &two).unwrap(), News::Same, "neither has one");
    drop(two.0.found(&secret, NOW, &mut OsRng, put(&both)).unwrap());
    assert_eq!(two.0.agreement(&two.1), Agreement::NotConfirmed);
    assert!(matches!(row(&two, &one), Theirs::NotAsked), "who had no list was no member then");
    assert_eq!(ask(&one, &two).unwrap(), News::Newer);
    assert_eq!(ask(&one, &two).unwrap(), News::Same);
    assert!(matches!((row(&one, &two), row(&two, &one)), (Theirs::Same, Theirs::Same)));
    // The third one was not asked: that is no agreement.
    assert_eq!([&one, &two].map(|server| server.0.agreement(&server.1)), [Agreement::Differ, Agreement::Differ]);
    // Both sign number 2, and each hears of it from the other.
    drop(one.0.change(&secret, NOW, &mut OsRng, put(&[server("a", id(4))])).unwrap());
    drop(two.0.change(&secret, NOW, &mut OsRng, put(&[server("b", id(5))])).unwrap());
    assert_eq!(ask(&one, &two).unwrap(), News::Conflict { serial: 2 });
    assert!(matches!((row(&one, &two), row(&two, &one)), (Theirs::Other { serial: 2 }, Theirs::Other { serial: 2 })));
    drop(two.0.change(&secret, NOW, &mut OsRng, take_out("three")).unwrap());
    assert!(matches!(row(&two, &one), Theirs::Older { serial: 2 }), "it still lets the third one in");
    assert_eq!(ask(&two, &one).unwrap(), News::Same, "two gives its own list");
    assert!(matches!(one.0.made(), Made::LostChange { serial: 3 }));
    assert_eq!(one.0.read().unwrap(), two.0.read().unwrap());
    assert_eq!([&one, &two].map(|server| server.0.agreement(&server.1)), [Agreement::Differ, Agreement::Differ], "b was not asked");
    drop(two.0.change(&secret, NOW, &mut OsRng, take_out("b")).unwrap());
    // One hears that two has a newer list, and has not got it yet.
    let question = two.0.question();
    assert_eq!(one.0.answer(&two.1, &question).unwrap().0, "older");
    assert!(matches!(row(&one, &two), Theirs::Newer { serial: 4 }));
    assert_eq!(ask(&one, &two).unwrap(), News::Newer);
    assert_eq!((one.0.agreement(&one.1), two.0.agreement(&two.1), one.0.made()), (Agreement::Agree, Agreement::Agree, Made::FromTheLast));
    // A server that cannot be asked is not the same any more.
    drop(one.0.take(&two.1, Err(Failed::Busy)));
    assert!(matches!(row(&one, &two), Theirs::NotKnown(why) if matches!(*why, NotCompared::Failed(Failed::Busy))));
    assert_eq!(one.0.agreement(&one.1), Agreement::Differ);
    drop(two.0.change(&secret, NOW, &mut OsRng, take_out("one")).unwrap());
    assert_eq!(two.0.agreement(&two.1), Agreement::Alone);
}

#[test]
fn an_answer_that_nobody_knows_is_never_taken_for_the_same() {
    let folder = Folder::new("odd");
    let (public, secret) = keys();
    let kept = Kept::new(&folder.path().join("servers"), KIND, "main", public);
    drop(kept.found(&secret, NOW, &mut OsRng, put(&[server("me", id(1)), server("other", id(2))])).unwrap());
    assert!(kept.answer(&id(2), b"health").is_none());
    assert!(kept.answer(&id(2), b"mesh-lists x").is_none());
    assert_eq!(kept.answer(&id(2), b"mesh-list zz").unwrap().0, "odd");
    let says = |first: &str, body: &[u8]| Arc::try_unwrap(kept.take(&id(2), reply((first, body.to_vec()))).unwrap_err());
    assert!(says("unread", b"").is_err(), "the row keeps the reason");
    let is_known = || kept.rows(&id(1)).iter().any(|row| !matches!(row.theirs, Theirs::NotKnown(_)));
    for (first, body) in [("unread", b"".as_slice()), ("later", b""), ("same", b""), ("same", b"00"), ("list", b""), ("list", &[0xff])] {
        drop(says(first, body));
        assert!(!is_known(), "{first} {body:?}");
    }
    assert_eq!(kept.agreement(&id(1)), Agreement::NotConfirmed);
    drop(kept.take(&id(2), reply(("none", Vec::new()))));
    assert!(matches!(kept.rows(&id(1))[0].theirs, Theirs::HasNone));
}

#[test]
fn what_the_first_answer_brought_is_said_also_when_the_second_question_fails() {
    let failed = || Err(Arc::new(NotCompared::Ended));
    let came = |news| Ok(Compared { news, next: Next::Nothing });
    let lost = News::LostChange;
    assert!(matches!(news_of_both(lost, failed()), Ok(News::LostChange)));
    assert!(matches!(news_of_both(lost, came(News::Same)), Ok(News::LostChange)));
    assert!(matches!(news_of_both(News::Same, came(News::Removal)), Ok(News::Removal)));
    assert!(matches!(news_of_both(News::Same, failed()), Err(why) if matches!(*why, NotCompared::Ended)));
}

#[cfg(unix)]
#[test]
fn the_list_is_readable_for_its_program_alone_and_no_link_is_followed() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let folder = Folder::new("rights");
    let (public, secret) = keys();
    let (path, foreign) = (folder.path().join("servers"), folder.path().join("foreign"));
    fs::write(&foreign, "keep me").unwrap();
    // Somebody who may write to the folder waits for a command of root.
    symlink(&foreign, folder.path().join("servers.part")).unwrap();
    drop(Kept::new(&path, KIND, "main", public).found(&secret, NOW, &mut OsRng, nothing).unwrap());
    assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(fs::read_to_string(&foreign).unwrap(), "keep me");
    let names: Vec<_> = fs::read_dir(folder.path()).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    assert_eq!(names.len(), 2, "nothing else is left: {names:?}");
}

/// A file that a disk has damaged. The number of the list in it is gone, so another server could bring one from before: only the owner replaces it.
#[test]
fn a_damaged_file_gives_way_to_a_list_of_the_owner_and_to_none_of_a_server() {
    let folder = Folder::new("gives_way");
    let (public, secret) = keys();
    let path = folder.path().join("servers");
    let of = || Kept::new(&path, KIND, "main", public.clone());
    let good = signed(list(3, &[server("a", id(1))]), &secret);
    let by_another = signed(list(9, &[]), &keys().1);
    for damaged in ["torn", &good.text()[..good.text().len() - 9], by_another.text()] {
        fs::write(&path, damaged).unwrap();
        let kept = of();
        assert!(matches!(kept.held(), Held::NotRead(_)), "{damaged}");
        let by_server = kept.offer_from_server(good.text());
        assert!(matches!(by_server.unwrap().stored, Stored::Not(_)));
        assert_eq!(fs::read_to_string(&path).unwrap(), damaged);
        assert!(matches!(of().offer(by_another.text()), Err(Refused::NotSigned)));
        let aside = folder.path().join("servers.damaged");
        assert!(matches!(of().offer(good.text()).unwrap().stored, Stored::InPlaceOfDamaged(at) if at == aside), "the owner hears that the file was damaged");
        assert_eq!((fs::read_to_string(&path).unwrap().as_str(), fs::read_to_string(folder.path().join("servers.damaged")).unwrap().as_str()), (good.text(), damaged));
        assert_eq!(kept.held().member(&id(1)), Member::Yes, "the running program goes on with the new file");
        assert_eq!(kept.leave().unwrap(), Left::Now);
        assert!(!aside.exists(), "the names of the network do not stay on a server that left it");
    }
}

/// The file holds several signed lists, the newest first. One damaged byte in the last one makes the whole file unreadable, and the newest stands in it whole: a
/// list of the owner that is older than that one brings nobody back.
#[test]
fn an_older_list_of_the_owner_takes_nothing_from_a_file_that_is_damaged_in_one_place() {
    let folder = Folder::new("one_place");
    let (public, secret) = keys();
    let path = folder.path().join("servers");
    let of = || Kept::new(&path, KIND, "main", public.clone());
    let (a, gone) = (server("a", id(1)), server("gone", id(2)));
    let old = signed(list(5, &[a.clone(), gone.clone()]), &secret);
    // Two changes at once: each of the two lists takes out a server that the other does not name.
    let fork = signed(List { removed: vec![Removed { id: id(3), serial: 8 }], ..list(8, &[a.clone(), gone]) }, &secret);
    let newest = signed(List { removed: vec![Removed { id: id(2), serial: 9 }], ..list(9, &[a]) }, &secret);
    drop(of().offer(fork.text()).unwrap());
    drop(of().offer(newest.text()).unwrap());
    let whole = fs::read_to_string(&path).unwrap();
    assert_eq!(whole, format!("{}{}", newest.text(), fork.text()));
    let spoil = |at: usize| {
        let mut bytes = whole.clone().into_bytes();
        bytes[at] ^= 0x80;
        fs::write(&path, bytes).unwrap();
        assert!(matches!(of().held(), Held::NotRead(_)));
    };
    // In the head of the last list, in its signature, and the line break between the two lists.
    for at in [newest.text().len() + 40, whole.len() - 40, newest.text().len() - 1] {
        spoil(at);
        let offered = of().offer(old.text()).unwrap();
        assert!(matches!(offered.stored, Stored::InPlaceOfDamaged(_)));
        assert_eq!(offered.taken.held.newest(), &newest);
        assert_eq!((of().held().member(&id(1)), of().held().member(&id(2))), (Member::Yes, Member::No));
    }
    // The newest is the damaged one: what the other one takes out stays out.
    spoil(40);
    assert_eq!(of().offer(old.text()).unwrap().taken.held.newest(), &fork);
    assert_eq!(fs::read_to_string(&path).unwrap(), fork.text());
}

/// A file that the owner has signed and that this version cannot read, or that belongs to somebody else, is not damaged: nobody writes over it.
#[test]
fn a_file_of_another_version_or_of_another_kind_is_not_replaced() {
    let folder = Folder::new("other_version");
    let (public, secret) = keys();
    let path = folder.path().join("servers");
    let good = signed(list(3, &[server("a", id(1))]), &secret);
    let body = good.text()[..good.text().rfind("sig ").unwrap()].replace("azlin-servers 2", "azlin-servers 3");
    let set = azul_crypto::sig::sign(&azul_crypto::policy::Policy::strongest(), &secret, crate::list::DOMAIN, body.as_bytes(), &mut OsRng).unwrap();
    let newer = format!("{body}sig {}\n", crate::hex(&set.to_bytes()));
    let of_the_ci = signed(List { kind: NetworkKind::Ci, ..list(9, &[]) }, &keys().1);
    for (text, why) in [(newer.as_str(), Refused::Malformed(Wrong::Header)), (of_the_ci.text(), Refused::OtherKind(NetworkKind::Ci))] {
        fs::write(&path, text).unwrap();
        let offered = Kept::new(&path, KIND, "main", public.clone()).offer(good.text()).unwrap();
        assert!(matches!(offered.stored, Stored::Not(trouble) if matches!(&*trouble, Trouble::Refused(refused) if *refused == why)), "{why}");
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        assert!(!folder.path().join("servers.damaged").exists());
    }
}
