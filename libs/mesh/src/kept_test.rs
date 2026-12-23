use std::fs;

use azul_crypto::rng::OsRng;

use super::*;
use crate::help::{id, keys, list, server, signed, Folder, NOW};

#[test]
fn no_change_is_lost_when_many_change_the_list_at_once() {
    let folder = Folder::new("many");
    let (public, secret) = keys();
    let kept = Kept::new(&folder.path().join("servers"), "main", public);
    std::thread::scope(|threads| {
        for thread in 0..4u8 {
            let (kept, secret) = (&kept, &secret);
            threads.spawn(move || {
                for turn in 0..5u8 {
                    let number = thread * 5 + turn;
                    kept.change(secret, NOW, &mut OsRng, |list| {
                        list.put(server(&format!("s{number:02}"), id(number)));
                        Ok(())
                    })
                    .unwrap();
                }
            });
        }
    });
    let last = kept.read(NOW).unwrap().unwrap();
    assert_eq!((last.list().serial, last.list().servers.len()), (20, 20));
}

#[test]
fn an_offered_list_is_kept_only_when_it_is_newer() {
    let folder = Folder::new("offer");
    let (public, secret) = keys();
    let kept = Kept::new(&folder.path().join("servers"), "main", public);
    assert_eq!(kept.read(NOW).unwrap(), None);
    let one = signed(list(1, &[server("a", id(1))]), &secret);
    let two = signed(list(2, &[]), &secret);
    assert_eq!(kept.offer(two.text(), NOW).unwrap(), Taken::New(two.clone()));
    assert_eq!(kept.offer(two.text(), NOW).unwrap(), Taken::Same);
    assert!(matches!(kept.offer(one.text(), NOW), Err(Trouble::Refused(Refused::Older { serial: 1, held: 2 }))));
    let other = signed(list(2, &[server("a", id(1))]), &secret);
    assert!(matches!(kept.offer(other.text(), NOW), Err(Trouble::Refused(Refused::Conflict { serial: 2 }))));
    assert_eq!(kept.read(NOW).unwrap(), Some(two));
}

#[test]
fn a_damaged_file_is_trouble_and_never_no_list() {
    let folder = Folder::new("damaged");
    let (public, secret) = keys();
    let path = folder.path().join("servers");
    let kept = Kept::new(&path, "main", public);
    let text = signed(list(3, &[server("a", id(1))]), &secret).text().to_string();
    for content in [String::new(), text[..text.len() / 2].to_string(), text.replace("serial 3", "serial 1"), "x".repeat(MOST_BYTES * 2)] {
        fs::write(&path, &content).unwrap();
        assert!(kept.read(NOW).is_err());
        assert!(kept.offer(&text, NOW).is_err(), "nothing is written over a list that cannot be read");
        assert!(kept.change(&secret, NOW, &mut OsRng, |_| Ok(())).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), content);
    }
}

#[test]
fn a_change_that_is_stopped_or_not_by_the_owner_leaves_the_list() {
    let folder = Folder::new("stopped");
    let (public, secret) = keys();
    let kept = Kept::new(&folder.path().join("servers"), "main", public);
    let first = kept.change(&secret, NOW, &mut OsRng, |list| {
        // None of these three is the change's to say.
        (list.serial, list.issued, list.network) = (77, 1, "other".to_string());
        Ok(())
    });
    let first = first.unwrap();
    assert_eq!((first.list().serial, first.list().issued, first.list().network.as_str()), (1, NOW, "main"));
    assert!(matches!(kept.change(&secret, NOW, &mut OsRng, |_| Err("no".to_string())), Err(Trouble::Stopped(why)) if why == "no"));
    assert!(matches!(kept.change(&keys().1, NOW, &mut OsRng, |_| Ok(())), Err(Trouble::Stopped(_))));
    assert_eq!(kept.read(NOW).unwrap(), Some(first));
}

#[cfg(unix)]
#[test]
fn the_list_is_readable_for_its_program_alone_and_leaves_no_part() {
    use std::os::unix::fs::PermissionsExt;
    let folder = Folder::new("rights");
    let (public, secret) = keys();
    let path = folder.path().join("servers");
    Kept::new(&path, "main", public).change(&secret, NOW, &mut OsRng, |_| Ok(())).unwrap();
    assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(!folder.path().join("servers.part").exists());
}
