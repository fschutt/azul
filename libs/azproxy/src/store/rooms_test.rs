//! A server goes from network to network, and what it knew of one is not found in the next.

use std::{
    cell::Cell,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
};

use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;

static HOST: &str = "shop.example.org";

fn server(what: &str) -> (TempDir, Base) {
    let dir = TempDir::new(what);
    let base = Base::new(dir.path().join("state"));
    base.begin(&mut OsRng).unwrap();
    fs::write(base.root().join("bridge.key"), "the key").unwrap();
    (dir, base)
}

fn fill(text: &'static str) -> impl Fn(&Store) -> Result<(), Failure> {
    move |room| perm::write_file(&room.root().join("list.txt"), text.as_bytes(), 0o600, false)
}

fn list_of(room: &Store) -> Option<String> {
    fs::read_to_string(room.root().join("list.txt")).ok()
}

#[test]
fn a_name_is_written_in_one_way_and_nothing_else_is_a_name() {
    let id = "0123456789abcdef0123456789abcdef";
    for name in [format!("{id}.1"), format!("local-{id}.18446744073709551615")] {
        assert_eq!(RoomName::parse(&name).unwrap().to_string(), name);
    }
    assert!(matches!(RoomName::parse(&format!("{id}.7")).unwrap().whose(), Whose::Network(_)));
    assert!(matches!(RoomName::parse(&format!("local-{id}.7")).unwrap().whose(), Whose::NoNetwork(_)));
    for bad in [
        String::new(),
        id.to_string(),
        format!("{id}."),
        format!("{id}.0"),
        format!("{id}.01"),
        format!("{id}.+1"),
        format!("{id}.1/"),
        format!("{id}.1.2"),
        format!("{id}.18446744073709551616"),
        format!("{}.1", id.to_uppercase()),
        format!("{}.1", &id[1..]),
        format!("Local-{id}.1"),
        format!("local-local-{id}.1"),
        format!("../{id}.1"),
        "main.1".to_string(),
    ] {
        assert_eq!(RoomName::parse(&bad), None, "{bad}");
    }
}

#[test]
fn a_new_server_begins_in_a_folder_of_no_network_and_keeps_it() {
    let dir = TempDir::new("azproxy-rooms");
    let base = Base::new(dir.path().join("state"));
    assert_eq!(base.now().unwrap_err().code, "now-unread", "nothing is made by a question");
    assert!(!base.root().exists());
    let room = base.begin(&mut OsRng).unwrap();
    assert_eq!((room.network(), room.name().number()), (None, 1));
    fs::write(room.bridge_key_file(), "the key").unwrap();
    assert_eq!(base.begin(&mut OsRng).unwrap().name(), room.name(), "a second beginning is none");
    assert_eq!(base.open().unwrap().name(), room.name());
    assert!(base.old().unwrap().is_empty());
}

#[test]
fn what_belongs_to_the_server_lies_above_and_what_belongs_to_a_network_lies_in_its_folder() {
    let (_dir, base) = server("azproxy-rooms");
    let room = base.enter(Whose::Network([7; 16]), PATIENCE, &fill("seven")).unwrap();
    let site = room.ensure_site(HOST).unwrap();
    for of_the_server in [room.bridge_key_file(), site.bridge_key_file(), site.link_key_file(), site.connections_file(), site.memory_file()] {
        assert_eq!(of_the_server.parent(), Some(base.root()));
    }
    for of_the_network in [room.sites_dir(), site.acme_dir(), site.place_file(), site.floor_file()] {
        assert!(of_the_network.starts_with(room.root()), "{}", of_the_network.display());
    }
    assert_eq!(site.site_name().as_deref(), Some(HOST));
    assert_eq!((site.proxy().root(), site.proxy().site_name()), (room.root(), None));
    assert_eq!(site.base_root(), base.root());
}

#[test]
fn a_socket_has_a_short_path_and_an_old_copy_of_a_site_has_another_one() {
    let (_dir, base) = server("azproxy-rooms");
    let old = base.enter(Whose::Network([7; 16]), PATIENCE, &fill("seven")).unwrap();
    let new = base.enter(Whose::Network([7; 16]), PATIENCE, &fill("seven again")).unwrap();
    for (of_old, of_new) in [
        (old.relay_socket(HOST), new.relay_socket(HOST)),
        (old.reach_socket(HOST), new.reach_socket(HOST)),
        (old.mail_socket(HOST), new.mail_socket(HOST)),
        (old.hosts_socket(HOST), new.hosts_socket(HOST)),
    ] {
        assert_ne!(of_old, of_new);
        assert_eq!(of_new.parent(), Some(base.root().join("relay").as_path()), "the name of the network does not make the path longer");
        assert_eq!(of_new.file_name().unwrap().len(), "0123456789abcdef.sock".len());
    }
}

/// From A to B and back to A: each time the folder is empty, and what was there before is still on the disk.
#[test]
fn a_folder_is_never_entered_twice() {
    let (_dir, base) = server("azproxy-rooms");
    let (a, b) = (Whose::Network([0xa; 16]), Whose::Network([0xb; 16]));
    let first = base.enter(a, PATIENCE, &fill("a")).unwrap();
    first.ensure_site(HOST).unwrap();
    base.enter(b, PATIENCE, &fill("b")).unwrap();
    let again = base.enter(a, PATIENCE, &fill("a, later")).unwrap();
    assert_ne!(first.name(), again.name());
    assert_eq!(again.network(), first.network());
    assert!(again.site_names().is_empty(), "no site of the first time is found");
    assert_eq!(list_of(&again).as_deref(), Some("a, later"));
    let old = base.old().unwrap();
    assert_eq!(old.iter().map(|room| room.name().number()).collect::<Vec<_>>(), [3, 2, 1], "the last one first");
    assert_eq!(old[1].site_names(), [HOST]);
    assert_eq!(list_of(&first).as_deref(), Some("a"));
}

/// Two networks of the same name have two ids. The second one is founded while the server is still in the first one.
#[test]
fn a_network_that_was_founded_again_gets_nothing_of_the_one_before() {
    let (_dir, base) = server("azproxy-rooms");
    let before = base.enter(Whose::Network([1; 16]), PATIENCE, &fill("main")).unwrap();
    before.ensure_site(HOST).unwrap();
    for (file, text) in [("secrets/shop.example.org/session", "old secret"), ("pauses/shop.example.org", "paused"), ("acme/account-main.key", "old account"), ("files/shop.example.org/photo.jpg", "a photo")] {
        perm::write_file(&before.root().join(file), text.as_bytes(), 0o600, false).unwrap();
    }
    let now = base.enter(Whose::Network([2; 16]), PATIENCE, &fill("main")).unwrap();
    let mut names: Vec<String> = fs::read_dir(now.root()).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    assert_eq!(names, ["list.txt"]);
    assert!(before.root().join("files/shop.example.org/photo.jpg").is_file(), "nothing is deleted either");
}

/// The program is killed after each step. The server is in the folder from before or in the new one, the next move works, and a folder that was never in use
/// is not shown to visitors as an old one.
#[test]
fn a_move_that_was_cut_off_leaves_the_server_in_one_whole_folder() {
    for cut in [Step::Made, Step::Filled, Step::Synced, Step::Marked, Step::Linked, Step::Entered] {
        let (_dir, base) = server("azproxy-rooms-cut");
        let shop = base.enter(Whose::Network([1; 16]), PATIENCE, &fill("shop")).unwrap();
        let steps = Cell::new(0);
        let killed = base.enter_by_steps(Whose::Network([2; 16]), PATIENCE, &fill("blog"), &|step| {
            steps.set(steps.get() + 1);
            if step == cut { Err(Failure::new(exit::FAILED, "killed", "killed")) } else { Ok(()) }
        });
        assert_eq!(killed.unwrap_err().code, "killed");
        let now = base.open().unwrap();
        let old: Vec<u64> = base.old().unwrap().iter().map(|room| room.name().number()).collect();
        if cut == Step::Entered {
            assert_eq!((now.network(), list_of(&now).as_deref()), (Some([2; 16]), Some("blog")));
            assert_eq!(old, [2, 1]);
        } else {
            assert_eq!(now.name(), shop.name(), "{cut:?}");
            assert_eq!(list_of(&now).as_deref(), Some("shop"));
            assert_eq!(old, [1], "{cut:?}: neither the folder of now nor the one that was not entered");
        }
        let next = base.enter(Whose::Network([2; 16]), PATIENCE, &fill("blog, once more")).unwrap();
        assert_eq!(next.name().number(), 4, "{cut:?}: a number is given once");
        let old: Vec<u64> = base.old().unwrap().iter().map(|room| room.name().number()).collect();
        assert_eq!(old, if cut == Step::Entered { vec![3, 2, 1] } else { vec![2, 1] }, "{cut:?}");
    }
}

#[test]
fn a_list_that_cannot_be_written_moves_nobody() {
    let (_dir, base) = server("azproxy-rooms");
    let shop = base.enter(Whose::Network([1; 16]), PATIENCE, &fill("shop")).unwrap();
    let full = |_: &Store| Err(Failure::new(exit::IO, "io", "the disk is full"));
    assert_eq!(base.enter(Whose::Network([2; 16]), PATIENCE, &full).unwrap_err().exit, exit::IO);
    assert_eq!(base.open().unwrap().name(), shop.name());
}

/// A beginning that was cut off is done again, and one that would hide something is not.
#[test]
fn a_beginning_is_done_again_only_when_there_is_nothing_to_lose() {
    let dir = TempDir::new("azproxy-rooms");
    let base = Base::new(dir.path());
    let whose = no_network(&mut OsRng).unwrap();
    let cut = |step| if step == Step::Synced { Err(Failure::new(exit::FAILED, "killed", "killed")) } else { Ok(()) };
    base.enter_by_steps(whose, PATIENCE, &|_| Ok(()), &cut).unwrap_err();
    let room = base.begin(&mut OsRng).unwrap();
    assert_eq!(room.name().number(), 2);
    room.ensure_site(HOST).unwrap();
    fs::remove_file(base.root().join(NOW)).unwrap();
    assert_eq!(base.begin(&mut OsRng).unwrap_err().code, "now-unread");
}

/// Whatever the link is, it is an error that is said. No new folder is made, and the server is not taken for one without a network.
#[test]
fn a_link_that_names_no_folder_of_a_network_changes_nothing() {
    let outside = TempDir::new("azproxy-rooms-outside");
    let id = "ab".repeat(16);
    fs::create_dir(outside.path().join(format!("{id}.9"))).unwrap();
    let targets: Vec<PathBuf> = vec![
        format!("networks/{id}.9").into(),
        format!("networks/../networks/{id}.2").into(),
        format!("networks//{id}.2").into(),
        format!("./networks/{id}.2").into(),
        format!("networks/{id}.2/").into(),
        format!("networks/{id}.link").into(),
        "networks".into(),
        "".into(),
        "/etc".into(),
        outside.path().join(format!("{id}.9")),
    ];
    for target in targets.iter().filter(|target| !target.as_os_str().is_empty()) {
        let (_dir, base) = server("azproxy-rooms");
        base.enter(Whose::Network([0xab; 16]), PATIENCE, &fill("shop")).unwrap();
        let before = base.names().unwrap();
        fs::remove_file(base.root().join(NOW)).unwrap();
        symlink(target, base.root().join(NOW)).unwrap();
        assert_unread(&base, &target.display().to_string());
        assert_eq!(base.names().unwrap(), before);
    }
    // The link has the right form, and what it names is a link to somewhere else.
    let (_dir, base) = server("azproxy-rooms");
    symlink(outside.path().join(format!("{id}.9")), base.root().join(NETWORKS).join(format!("{id}.9"))).unwrap();
    fs::remove_file(base.root().join(NOW)).unwrap();
    symlink(format!("networks/{id}.9"), base.root().join(NOW)).unwrap();
    assert_unread(&base, "a folder that is a link");
    // No link, and a file in its place.
    fs::remove_file(base.root().join(NOW)).unwrap();
    assert_unread(&base, "missing");
    fs::write(base.root().join(NOW), format!("networks/{id}.9")).unwrap();
    assert_unread(&base, "a file");
}

#[track_caller]
fn assert_unread(base: &Base, what: &str) {
    for failure in [base.open().unwrap_err(), base.old().unwrap_err(), base.begin(&mut OsRng).unwrap_err(), base.enter(Whose::Network([5; 16]), PATIENCE, &fill("other")).unwrap_err()] {
        assert_eq!((failure.exit, failure.code.as_str()), (exit::CONFIG, "now-unread"), "{what}: {}", failure.message);
    }
}

#[test]
fn whoever_was_in_the_folder_from_before_hears_that_the_server_moved() {
    let (_dir, base) = server("azproxy-rooms");
    let shop = base.enter(Whose::Network([1; 16]), PATIENCE, &fill("shop")).unwrap();
    base.still_in(&shop).unwrap();
    // The same network again is another folder too.
    let again = base.enter(Whose::Network([1; 16]), PATIENCE, &fill("shop")).unwrap();
    assert_eq!(base.still_in(&shop).unwrap_err().code, "moved-meanwhile");
    base.still_in(&again).unwrap();
}

#[test]
fn a_move_waits_for_the_commands_that_are_under_way() {
    let (_dir, base) = server("azproxy-rooms");
    let (room, first) = base.open_to_change().unwrap();
    let (_, second) = base.open_to_change().unwrap();
    let lock = base.lock_file().unwrap();
    assert!(lock.try_lock().is_err(), "a move cannot begin");
    drop(first);
    assert!(lock.try_lock().is_err(), "the other command goes on");
    drop(second);
    lock.try_lock().unwrap();
    drop(lock);
    base.enter(Whose::Network([1; 16]), PATIENCE, &fill("shop")).unwrap();
    assert_ne!(base.open().unwrap().name(), room.name());
}

#[test]
fn a_command_that_hangs_does_not_hold_a_move_up_for_ever() {
    let (_dir, base) = server("azproxy-rooms");
    let (room, hangs) = base.open_to_change().unwrap();
    let failure = base.enter(Whose::Network([1; 16]), Duration::from_millis(120), &fill("shop")).unwrap_err();
    assert_eq!((failure.exit, failure.code.as_str()), (exit::TRY_LATER, "busy"));
    assert_eq!(base.open().unwrap().name(), room.name());
    drop(hangs);
    base.enter(Whose::Network([1; 16]), Duration::ZERO, &fill("shop")).unwrap();
}

/// The places outside of `store.rs` that still put a path of the state together or open a store by a path, with how many there are. The list gets shorter with
/// every step of the change (N304) and is empty at its end.
static LEFT_OVER: &[(&str, usize)] = &[];

/// Who puts a path together can put together the one of another network. So only `store.rs` and what belongs to it know where something lies.
#[test]
#[ignore = "the callers change in the next steps (N304)"]
fn nobody_but_the_store_knows_where_the_state_of_a_network_lies() {
    let signs = ["Store::new(", ".proxy_root()", "join(\"sites\")", "join(\"secrets\")", "join(\"networks\")", "join(\"now\")"];
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let (mut folders, mut found) = (vec![src.clone()], Vec::new());
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let name = path.strip_prefix(&src).unwrap().to_str().unwrap().to_string();
            if !name.ends_with(".rs") || name.ends_with("_test.rs") || name == "store.rs" || name.starts_with("store/") {
                continue;
            }
            let text = fs::read_to_string(&path).unwrap();
            let count = text.lines().filter(|line| !line.trim_start().starts_with("//") && signs.iter().any(|sign| line.contains(sign))).count();
            if count > 0 {
                found.push((name, count));
            }
        }
    }
    found.sort();
    let found: Vec<(&str, usize)> = found.iter().map(|(name, count)| (name.as_str(), *count)).collect();
    assert_eq!(found, LEFT_OVER);
}
