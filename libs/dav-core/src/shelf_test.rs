use azul_storage::testing::TempDir;

use super::{id_of, uuid_of, Item, Saved, Shelf, ShelfError, State};
use crate::{client::Kind, url::Url};

fn book() -> Url {
    Url::parse("https://dav.example.org/book/").unwrap()
}

fn shelf() -> (TempDir, Shelf) {
    let dir = TempDir::new("dav-shelf");
    let shelf = Shelf::new(dir.path(), "c", Kind::Contacts);
    (dir, shelf)
}

#[test]
fn an_address_is_one_entry_however_it_is_spelled() {
    let a = book().join("/book/a%2Db.vcf").unwrap();
    let b = book().join("a-b.vcf").unwrap();
    assert_eq!(id_of(&a), id_of(&b));
    assert_ne!(id_of(&a), id_of(&book().join("a_b.vcf").unwrap()));
    assert!(azul_storage::ids::is_uuid(&id_of(&a)));
    assert_ne!(uuid_of(&["a", "bc"]), uuid_of(&["ab", "c"]));
}

#[test]
fn a_change_waits_until_it_is_what_the_server_has_again() {
    let (_dir, shelf) = shelf();
    let url = book().entry("a.vcf");
    let id = id_of(&url);
    shelf.update(&id, |_| Ok(Some(Item::from_server(&url, "\"1\"", "one")))).unwrap();
    let item = shelf.change(&id, |_| Ok("two".into())).unwrap();
    assert_eq!((item.text(), item.waits(), item.base.as_deref()), (Some("two"), true, Some("one")));
    let item = shelf.change(&id, |t| { assert_eq!(t, "two"); Ok("one".into()) }).unwrap();
    assert!(!item.waits(), "undone is nothing to send");
    assert!(matches!(shelf.change(&id, |_| Err("no".into())), Err(ShelfError::Edit(_))));
    assert_eq!(shelf.read(&id).unwrap().unwrap().text(), Some("one"));
}

#[test]
fn a_deletion_waits_and_can_be_taken_back() {
    let (_dir, shelf) = shelf();
    let new = shelf.add(&book(), "new").unwrap();
    shelf.delete(&new).unwrap();
    assert_eq!(shelf.read(&new).unwrap(), None, "the server never heard of it");
    let url = book().entry("a.vcf");
    let id = id_of(&url);
    shelf.update(&id, |_| Ok(Some(Item::from_server(&url, "\"1\"", "one")))).unwrap();
    shelf.delete(&id).unwrap();
    assert_eq!(shelf.read(&id).unwrap().unwrap().text(), None);
    assert_eq!(shelf.waiting().unwrap(), (1, 0));
    assert!(matches!(shelf.change(&id, |_| Ok("x".into())), Err(ShelfError::Missing)));
    assert!(shelf.undelete(&id).unwrap());
    assert_eq!(shelf.read(&id).unwrap().unwrap().text(), Some("one"));
    assert_eq!(shelf.waiting().unwrap(), (0, 0));
}

#[test]
fn files_nobody_can_read_are_named_and_left_alone() {
    let (_dir, shelf) = shelf();
    let id = shelf.add(&book(), "one").unwrap();
    let items = shelf.dir().join("items");
    let (cut, newer) = (uuid_of(&["cut"]), uuid_of(&["newer"]));
    std::fs::write(items.join(format!("{cut}.json")), "{\"href\":").unwrap();
    std::fs::write(items.join(format!("{newer}.json")), "{\"version\":99,\"href\":\"https://a.example/x\"}").unwrap();
    std::fs::write(items.join("notes.txt"), "x").unwrap();
    let loaded = shelf.load().unwrap();
    assert_eq!(loaded.items.keys().collect::<Vec<_>>(), vec![&id]);
    assert_eq!(loaded.broken.len(), 2);
    assert!(shelf.change(&newer, |_| Ok("x".into())).is_err());
    assert!(shelf.read("../../etc/passwd").is_err());
}

#[test]
fn a_state_that_cannot_be_read_is_that_of_a_first_sync() {
    let (_dir, shelf) = shelf();
    assert_eq!(shelf.state(), State::default());
    let state = State { token: Some("t1".into()), ..State::default() };
    shelf.save_state(&state).unwrap();
    assert_eq!(shelf.state().token.as_deref(), Some("t1"));
    std::fs::write(shelf.dir().join("state.json"), "{").unwrap();
    assert_eq!(shelf.state(), State::default());
}

#[cfg(unix)]
#[test]
fn the_files_are_for_this_user_only() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, shelf) = shelf();
    let id = shelf.add(&book(), "one").unwrap();
    let mode = |p: std::path::PathBuf| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(shelf.dir().join("items").join(format!("{id}.json"))), 0o600);
    assert_eq!(mode(shelf.dir().join("items")), 0o700);
}

#[test]
fn two_threads_change_one_entry_one_after_the_other() {
    let (_dir, shelf) = shelf();
    let id = shelf.add(&book(), "").unwrap();
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                for _ in 0..10 {
                    shelf.change(&id, |t| Ok(format!("{t}x"))).unwrap();
                }
            });
        }
    });
    assert_eq!(shelf.read(&id).unwrap().unwrap().text().unwrap().len(), 40);
}

#[test]
fn an_edit_of_an_older_version_does_not_undo_what_came_meanwhile() {
    let (_dir, shelf) = shelf();
    let card = |lines: &str| format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:1\r\n{lines}\r\nEND:VCARD\r\n");
    let title = |t: &str| t.to_string();
    let url = book().entry("a.vcf");
    let id = id_of(&url);
    let comes = |text: &str| shelf.update(&id, |_| Ok(Some(Item::from_server(&url, "\"1\"", text)))).unwrap();
    let seen = card("FN:Ann\r\nTEL:1");
    comes(&card("FN:Anna\r\nTEL:1"));
    let saved = shelf.save(&book(), &id, &seen, &card("FN:Ann\r\nTEL:2"), &title).unwrap();
    assert_eq!(saved, Saved::Done);
    let now = shelf.read(&id).unwrap().unwrap().text().unwrap().to_string();
    assert!(now.contains("FN:Anna") && now.contains("TEL:2") && !now.contains("TEL:1"), "{now}");
    // the same field: both stay
    comes(&card("FN:Anna"));
    let Saved::Beside(copy) = shelf.save(&book(), &id, &card("FN:Ann"), &card("FN:Annette"), &title).unwrap() else { panic!() };
    assert!(shelf.read(&copy).unwrap().unwrap().text().unwrap().contains("FN:Annette"));
    assert!(shelf.read(&id).unwrap().unwrap().text().unwrap().contains("FN:Anna\r\n"));
    // deleted meanwhile: made again
    shelf.update(&id, |_| Ok(None)).unwrap();
    let Saved::Again(new) = shelf.save(&book(), &id, &seen, &card("FN:Ann\r\nTEL:3"), &title).unwrap() else { panic!() };
    assert!(shelf.read(&new).unwrap().unwrap().base.is_none());
    // a deletion of what was changed meanwhile does not happen
    comes(&card("FN:New"));
    assert!(!shelf.delete_seen(&id, &seen).unwrap());
    assert!(shelf.read(&id).unwrap().unwrap().text().is_some());
    assert!(shelf.delete_seen(&id, &card("FN:New")).unwrap());
    assert!(shelf.read(&id).unwrap().unwrap().text().is_none());
}
