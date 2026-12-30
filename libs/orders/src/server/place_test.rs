use std::os::unix::fs::symlink;

use azul_testroom::Room;

use super::*;
use crate::server::kernel;

fn place(name: &str) -> (Room, Place) {
    let room = Room::new(name);
    DirBuilder::new().mode(0o755).create(room.join("etc")).unwrap();
    let place = Place::below(room.path(), kernel::user());
    (room, place)
}

fn content(text: &str, mode: u32) -> Content {
    Content { bytes: Zeroizing::new(text.as_bytes().to_vec()), mode }
}

fn text(read: Read<Content>) -> Read<String> {
    read.map(|content| String::from_utf8(content.bytes.to_vec()).unwrap())
}

static FILE: &str = "/etc/a.conf";

/// The power went after the folder was made and before it got its mode. A service that has to read a file in it would never get in.
#[test]
fn a_folder_that_was_left_closed_is_opened_the_next_time() {
    let (_room, place) = place("place-folder");
    let (folder, mode) = (Path::new("/etc/azlin"), |place: &Place| fs::metadata(place.at(Path::new("/etc/azlin"))).unwrap().mode() & 0o7777);
    place.make_folder(folder, 0o700).unwrap();
    place.make_folder(folder, 0o755).unwrap();
    assert_eq!(mode(&place), 0o755);
    // and one that is to be closed does not stay open
    place.make_folder(folder, 0o700).unwrap();
    assert_eq!(mode(&place), 0o700);
    // one that others can write in is refused as before
    fs::set_permissions(place.at(folder), Permissions::from_mode(0o777)).unwrap();
    assert_eq!(place.make_folder(folder, 0o755), Err(Why::Refused));
    assert_eq!(mode(&place), 0o777);
}

#[test]
fn a_folder_of_the_owner_keeps_its_mode() {
    let (_room, place) = place("place-folder-of-the-owner");
    let folder = Path::new("/etc/opt");
    let mode = || fs::metadata(place.at(folder)).unwrap().mode() & 0o7777;
    assert_eq!((place.find_or_make_folder(folder, 0o755), mode()), (Ok(0o755), 0o755));
    fs::set_permissions(place.at(folder), Permissions::from_mode(0o750)).unwrap();
    assert_eq!((place.find_or_make_folder(folder, 0o755), mode()), (Ok(0o750), 0o750));
    // one that others can write in is refused all the same
    fs::set_permissions(place.at(folder), Permissions::from_mode(0o777)).unwrap();
    assert_eq!((place.find_or_make_folder(folder, 0o755), mode()), (Err(Why::Refused), 0o777));
}

#[test]
fn a_file_is_replaced_whole_with_its_mode() {
    let (room, place) = place("place-put");
    let file = Path::new(FILE);
    assert_eq!(text(place.read(file, 10)), Read::NotThere);
    // an earlier run was cut off
    fs::write(room.join("etc/.a.conf.azlin-new"), "half").unwrap();
    for (words, mode) in [("one", 0o644), ("two", 0o600)] {
        place.put(file, &content(words, mode)).unwrap();
        let Read::Known(found) = place.read(file, 10) else { panic!() };
        assert_eq!((&found.bytes[..], found.mode), (words.as_bytes(), mode));
    }
    assert_eq!(fs::read_dir(room.join("etc")).unwrap().count(), 1, "nothing is left beside it");
    assert_eq!(text(place.read(file, 2)), Read::NotKnown(Why::TooLong { most: 2 }));
    place.remove(file).unwrap();
    place.remove(file).unwrap();
    assert_eq!(text(place.read(file, 10)), Read::NotThere);
}

#[test]
fn a_link_leads_nowhere() {
    let (room, place) = place("place-link");
    fs::write(room.join("etc/secret"), "secret").unwrap();
    symlink(room.join("etc/secret"), room.join("etc/a.conf")).unwrap();
    assert_eq!(text(place.read(Path::new(FILE), 10)), Read::NotKnown(Why::Refused));
    assert!(place.lock_file(Path::new(FILE)).is_err());
    // the link is replaced, and what it leads to stays
    place.put(Path::new(FILE), &content("new", 0o600)).unwrap();
    assert_eq!(fs::read_to_string(room.join("etc/secret")).unwrap(), "secret");

    symlink(room.join("etc"), room.join("link")).unwrap();
    let through = Path::new("/link/a.conf");
    assert_eq!(text(place.read(through, 10)), Read::NotKnown(Why::Refused));
    assert_eq!(place.put(through, &content("x", 0o600)), Err(Why::Refused));
    assert_eq!(place.remove(through), Err(Why::Refused));
}

#[test]
fn a_folder_or_a_file_that_others_can_write_is_not_used() {
    let (room, place) = place("place-open");
    let file = Path::new(FILE);
    place.put(file, &content("one", 0o666)).unwrap();
    assert_eq!(text(place.read(file, 10)), Read::NotKnown(Why::Refused));
    place.put(file, &content("one", 0o600)).unwrap();
    for mode in [0o775, 0o757, 0o1777] {
        fs::set_permissions(room.join("etc"), Permissions::from_mode(mode)).unwrap();
        assert_eq!(text(place.read(file, 10)), Read::NotKnown(Why::Refused), "{mode:o}");
        assert_eq!(place.put(file, &content("two", 0o600)), Err(Why::Refused), "{mode:o}");
    }
    assert_eq!(fs::read_to_string(room.join("etc/a.conf")).unwrap(), "one");
}

#[test]
fn a_folder_of_somebody_else_is_not_used() {
    let (room, _) = place("place-other");
    let other = Place::below(room.path(), kernel::user() + 1);
    assert_eq!(other.folder(Path::new("/etc")), Read::NotKnown(Why::Refused));
}

#[test]
fn a_way_up_and_a_pipe_are_refused() {
    let (room, place) = place("place-odd");
    assert_eq!(place.folder(Path::new("/etc/../etc")), Read::NotKnown(Why::Refused));
    // a socket stands for everything that is no plain file. Nobody waits for it
    let _listener = std::os::unix::net::UnixListener::bind(room.join("etc/s")).unwrap();
    assert!(matches!(place.read(Path::new("/etc/s"), 10), Read::NotKnown(_)));
    assert!(matches!(place.read(Path::new("/etc"), 10), Read::NotKnown(_)), "a folder is no file");
}

#[test]
fn a_file_for_a_service_is_made_whole_and_belongs_to_it() {
    let (_room, place) = place("place-for");
    let path = Path::new("/secret");
    let own = fs::metadata(place.at(Path::new("/"))).unwrap();
    // another account put a link there, to a file that it wants to read
    fs::write(place.at(Path::new("/shadow")), "x").unwrap();
    symlink(place.at(Path::new("/shadow")), place.at(path)).unwrap();
    place.put_for(path, &content("hunter2", 0o600), Account { user: own.uid(), group: own.gid() }).unwrap();
    let about = fs::symlink_metadata(place.at(path)).unwrap();
    assert!(about.is_file() && about.mode() & 0o7777 == 0o600);
    // root reads it again when it belongs to root or to the service, and never one of a third account or one that others can write
    let (root, service) = (own.uid() + 1, own.uid());
    assert_eq!((only_of(&[root, service], &about), only_of(&[root, root + 1], &about)), (Ok(()), Err(Why::Refused)));
    assert_eq!(text(place.read_for(path, 10, Account { user: root, group: own.gid() })), Read::Known("hunter2".to_string()));
    fs::set_permissions(place.at(path), Permissions::from_mode(0o620)).unwrap();
    assert_eq!(text(place.read_for(path, 10, Account { user: service, group: own.gid() })), Read::NotKnown(Why::Refused));
    fs::set_permissions(place.at(path), Permissions::from_mode(0o600)).unwrap();
    assert_eq!((fs::read_to_string(place.at(path)).unwrap().as_str(), fs::read_to_string(place.at(Path::new("/shadow"))).unwrap().as_str()), ("hunter2", "x"));

    // whoever is not root cannot give a file away: the old one stays, and nothing else is left
    if kernel::user() != 0 {
        assert!(place.put_for(path, &content("other", 0o600), Account { user: 0, group: 0 }).is_err());
        assert_eq!(fs::read_to_string(place.at(path)).unwrap(), "hunter2");
        assert_eq!(fs::read_dir(place.at(Path::new("/"))).unwrap().count(), 3, "`etc` and the two files");
    }
}
