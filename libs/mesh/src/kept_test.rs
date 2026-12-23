use std::{convert::Infallible, fs};

use azul_crypto::rng::OsRng;

use super::*;
use crate::{
    help::{id, keys, list, server, signed, Folder, NOW},
    list::TakenOut,
};

/// A change that changes nothing.
fn nothing(_: &mut List) -> Result<(), Infallible> {
    Ok(())
}

#[test]
fn no_change_is_lost_when_many_change_the_list_at_once() {
    let folder = Folder::new("many");
    let (public, secret) = keys();
    let path = folder.path().join("servers");
    std::thread::scope(|threads| {
        for thread in 0..4u8 {
            let (path, public, secret) = (&path, public.clone(), &secret);
            threads.spawn(move || {
                // As another program would: nothing is shared but the file.
                let kept = Kept::new(path, "main", public);
                for turn in 0..5u8 {
                    let number = thread * 5 + turn;
                    kept.change(secret, NOW, &mut OsRng, |list| {
                        list.put(server(&format!("s{number:02}"), id(number)));
                        Ok::<(), Infallible>(())
                    })
                    .unwrap();
                }
            });
        }
    });
    let last = Kept::new(&path, "main", public).read().unwrap().unwrap();
    assert_eq!((last.list().serial, last.list().servers.len(), last.list().before.len()), (20, 20, MOST_BEFORE));
}

#[test]
fn an_offered_list_is_kept_only_when_it_is_newer() {
    let folder = Folder::new("offer");
    let (public, secret) = keys();
    let kept = Kept::new(&folder.path().join("servers"), "main", public);
    assert_eq!(kept.read().unwrap(), None);
    let one = signed(list(1, &[server("a", id(1))]), &secret);
    let two = signed(List { before: vec![one.list().digest()], ..list(2, &[]) }, &secret);
    assert_eq!(kept.offer(two.text()).unwrap(), Taken { held: two.clone(), news: News::Newer });
    assert_eq!(kept.offer(two.text()).unwrap(), Taken { held: two.clone(), news: News::Same });
    assert!(matches!(kept.offer(one.text()), Err(Trouble::Refused(Refused::Older { serial: 1, held: 2 }))));
    let other = signed(list(2, &[server("a", id(1))]), &secret);
    assert!(matches!(kept.offer(other.text()), Err(Trouble::Refused(Refused::Conflict { serial: 2 }))));
    assert_eq!(kept.read().unwrap(), Some(two));
}

/// A service holds a list, and a command of the same machine takes a server out.
#[test]
fn a_running_service_sees_the_change_of_a_command_at_the_next_question() {
    let folder = Folder::new("command");
    let (public, secret) = keys();
    let path = folder.path().join("servers");
    let (service, command) = (Kept::new(&path, "main", public.clone()), Kept::new(&path, "main", public));
    assert!(matches!(service.held(), Held::NoFile));
    let change = |change: &dyn Fn(&mut List)| {
        command
            .change(&secret, NOW, &mut OsRng, |list| {
                change(list);
                Ok::<(), Infallible>(())
            })
            .unwrap()
    };
    change(&|list| list.put(server("a", id(1))));
    let first = service.held();
    assert_eq!(first.member(&id(1)), Member::Yes);
    assert!(Arc::ptr_eq(first.list().unwrap(), service.held().list().unwrap()), "an unchanged file is not read again");
    let second = change(&|list| assert_eq!(list.take_out("a"), TakenOut::Server(server("a", id(1)))));
    assert_eq!(service.held().member(&id(1)), Member::No);
    assert_eq!(service.offer(second.text()).unwrap().held, second);
    fs::remove_file(&path).unwrap();
    assert!(matches!(service.held(), Held::NoFile));
    assert_eq!(service.held().member(&id(1)), Member::No);
}

#[test]
fn a_damaged_file_is_trouble_and_never_no_list() {
    let folder = Folder::new("damaged");
    let (public, secret) = keys();
    let path = folder.path().join("servers");
    let kept = Kept::new(&path, "main", public);
    let good = signed(list(3, &[server("a", id(1))]), &secret);
    let text = good.text().to_string();
    kept.offer(&text).unwrap();
    assert_eq!(kept.held().signed(), Some(&good));
    for content in [String::new(), text[..text.len() / 2].to_string(), text.replace("serial 3", "serial 1"), "x".repeat(MOST_BYTES * 2)] {
        fs::write(&path, &content).unwrap();
        assert!(kept.read().is_err());
        assert!(matches!(kept.held(), Held::Before(list, trouble) if *list == good && matches!(*trouble, Trouble::Refused(_))), "the running service goes on with what it knew");
        assert_eq!(kept.answer(&kept.question()).unwrap().0, "unread");
        // One that starts now knows nobody, and does not say that it has none.
        let fresh = Kept::new(&path, "main", kept.owner.clone());
        assert!(matches!(fresh.held(), Held::NotRead(_)));
        assert_eq!(fresh.held().member(&id(1)), Member::NotKnown);
        assert_eq!(fresh.answer(&fresh.question()).unwrap().0, "unread");
        let newer = signed(list(4, &[]), &secret);
        assert!(kept.offer(newer.text()).is_err(), "nothing is written over a list that cannot be read");
        assert!(matches!(kept.change(&secret, NOW, &mut OsRng, nothing), Err(NotChanged::Trouble(Trouble::Refused(_)))));
        assert_eq!(fs::read_to_string(&path).unwrap(), content);
    }
    fs::write(&path, &text).unwrap();
    assert!(matches!(kept.held(), Held::List(list) if *list == good));
}

/// A disk that fails for a moment: the new list is read as soon as it can be, although the file is the same one.
#[cfg(unix)]
#[test]
fn a_file_that_could_not_be_read_for_a_moment_is_read_again() {
    use std::os::unix::fs::PermissionsExt;
    let folder = Folder::new("moment");
    let (public, secret) = keys();
    let path = folder.path().join("servers");
    let (service, command) = (Kept::new(&path, "main", public.clone()), Kept::new(&path, "main", public));
    let first = signed(list(3, &[server("a", id(1))]), &secret);
    command.offer(first.text()).unwrap();
    assert_eq!(service.held().member(&id(1)), Member::Yes);
    command.offer(signed(list(4, &[]), &secret).text()).unwrap();
    let rights = |mode| fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
    rights(0o000);
    if File::open(&path).is_ok() {
        return; // root reads every file
    }
    assert!(matches!(service.held(), Held::Before(list, trouble) if *list == first && matches!(*trouble, Trouble::Io(..))));
    rights(0o600);
    assert_eq!(service.held().member(&id(1)), Member::No);
}

#[test]
fn a_change_that_is_stopped_or_not_by_the_owner_leaves_the_list() {
    let folder = Folder::new("stopped");
    let (public, secret) = keys();
    let kept = Kept::new(&folder.path().join("servers"), "main", public);
    let first = kept.change(&secret, NOW, &mut OsRng, |list| {
        // None of these is the change's to say.
        (list.serial, list.issued, list.network, list.before) = (77, 1, "other".to_string(), vec![[1; 48]]);
        Ok::<(), Infallible>(())
    });
    let first = first.unwrap();
    assert_eq!((first.list().serial, first.list().issued, first.list().network.as_str(), first.list().before.len()), (1, NOW, "main", 0));
    assert!(matches!(kept.change(&secret, NOW, &mut OsRng, |_| Err("no")), Err(NotChanged::Stopped("no"))));
    assert!(matches!(kept.change(&keys().1, NOW, &mut OsRng, nothing), Err(NotChanged::NotTheOwner)));
    assert_eq!(kept.read().unwrap(), Some(first));
}

#[test]
fn a_server_asks_for_a_newer_list_and_gets_it() {
    let folder = Folder::new("ask");
    let (public, secret) = keys();
    let (one, two) = (Kept::new(&folder.path().join("one"), "main", public.clone()), Kept::new(&folder.path().join("two"), "main", public));
    let ask = |asks: &Kept, has: &Kept| {
        let (first, body) = has.answer(&asks.question()).unwrap();
        asks.take(&Reply { first: first.as_bytes().to_vec(), body, end: Vec::new() })
    };
    assert_eq!(ask(&one, &two).unwrap(), News::Same, "neither has one");
    two.change(&secret, NOW, &mut OsRng, nothing).unwrap();
    assert_eq!(ask(&two, &one).unwrap(), News::Same);
    assert_eq!(ask(&one, &two).unwrap(), News::Newer);
    assert_eq!(ask(&one, &two).unwrap(), News::Same);
    // Both sign number 2, and each hears of it from the other.
    one.change(&secret, NOW, &mut OsRng, |list| Ok::<(), Infallible>(list.put(server("a", id(1))))).unwrap();
    two.change(&secret, NOW, &mut OsRng, |list| Ok::<(), Infallible>(list.put(server("b", id(2))))).unwrap();
    assert!(matches!(ask(&one, &two), Err(NotCompared::Trouble(Trouble::Refused(Refused::Conflict { serial: 2 })))));
    two.change(&secret, NOW, &mut OsRng, nothing).unwrap();
    assert_eq!(ask(&one, &two).unwrap(), News::LostChange);
    assert_eq!(one.held().signed(), two.held().signed());
    assert!(one.answer(b"health").is_none());
    assert_eq!(one.answer(b"mesh-list zz").unwrap().0, "odd");
    let says = |first: &str, body: &[u8]| one.take(&Reply { first: first.as_bytes().to_vec(), body: body.to_vec(), end: Vec::new() });
    assert!(matches!(says("unread", b""), Err(NotCompared::TheirsNotRead)));
    assert!(matches!(says("later", b""), Err(NotCompared::Odd)), "an unknown word is not taken for \"the same\"");
    assert!(matches!(says("list", &[0xff]), Err(NotCompared::Trouble(Trouble::Refused(Refused::Malformed(Wrong::NotText))))));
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
    Kept::new(&path, "main", public).change(&secret, NOW, &mut OsRng, nothing).unwrap();
    assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(fs::read_to_string(&foreign).unwrap(), "keep me");
    let names: Vec<_> = fs::read_dir(folder.path()).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    assert_eq!(names.len(), 2, "nothing else is left: {names:?}");
}
