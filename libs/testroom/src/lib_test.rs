use std::{collections::BTreeSet, net::TcpStream, thread};

use super::*;

#[test]
fn rooms_of_one_name_are_apart_empty_and_gone_after_a_green_test() {
    let rooms: Vec<Room> = thread::scope(|s| {
        let made: Vec<_> = (0..8).map(|_| s.spawn(|| (0..20).map(|_| Room::new("same")).collect::<Vec<_>>())).collect();
        made.into_iter().flat_map(|t| t.join().unwrap()).collect()
    });
    let paths: BTreeSet<PathBuf> = rooms.iter().map(|r| r.path().to_path_buf()).collect();
    assert_eq!(paths.len(), 160);
    for room in &rooms {
        assert_eq!(fs::read_dir(room).unwrap().count(), 0);
        fs::write(room.join("a"), "a").unwrap();
    }
    drop(rooms);
    assert!(paths.iter().all(|p| !p.exists()));
}

#[test]
fn a_folder_that_an_earlier_process_left_is_not_taken() {
    let home = Room::new("home");
    let first = Room::under(&home, "left");
    let name = first.file_name().unwrap().to_str().unwrap().to_string();
    let (stem, number) = name.rsplit_once('-').unwrap();
    // The next hundred names are there already, with a file in each.
    let next: u32 = number.parse().unwrap();
    for n in next + 1..next + 100 {
        fs::create_dir(home.join(format!("{stem}-{n}"))).unwrap();
        fs::write(home.join(format!("{stem}-{n}")).join("old"), "old").unwrap();
    }
    let second = Room::under(&home, "left");
    assert_eq!(fs::read_dir(&second).unwrap().count(), 0, "{}", second.display());
}

#[test]
fn the_folder_of_a_failed_test_stays() {
    let home = Room::new("failed");
    let parent = home.path().to_path_buf();
    let path = thread::spawn(move || {
        let room = Room::under(&parent, "red");
        fs::write(parent.join("name"), room.path().to_str().unwrap()).unwrap();
        panic!("a test that fails");
    })
    .join();
    assert!(path.is_err());
    assert!(PathBuf::from(fs::read_to_string(home.join("name")).unwrap()).is_dir());
}

#[cfg(unix)]
#[test]
fn a_room_is_for_this_user_only() {
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(fs::metadata(Room::new("mode").path()).unwrap().permissions().mode() & 0o777, 0o700);
}

#[test]
fn a_name_that_is_a_path_makes_no_folder() {
    for name in ["", "../x", "a/b", "a b"] {
        assert!(thread::spawn(move || Room::new(name)).join().is_err(), "{name:?}");
    }
}

#[test]
fn nobody_answers_at_the_closed_address() {
    let _servers: Vec<TcpListener> = (0..32).map(|_| TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap()).collect();
    assert_eq!(TcpStream::connect(closed_address()).unwrap_err().kind(), io::ErrorKind::ConnectionRefused);
}

#[test]
fn a_port_that_somebody_took_is_asked_for_again() {
    let mut asked = 0;
    let listener = on_free_port(|port| {
        asked += 1;
        if asked < 3 {
            return Err(io::Error::from(io::ErrorKind::AddrInUse));
        }
        TcpListener::bind((Ipv4Addr::LOCALHOST, port))
    });
    assert_eq!(asked, 3);
    assert_ne!(listener.local_addr().unwrap().port(), 0);
    let red = thread::spawn(|| on_free_port(|_| Err::<(), _>("no such program"))).join().unwrap_err();
    assert!(red.downcast_ref::<String>().unwrap().contains("no such program"));
}
