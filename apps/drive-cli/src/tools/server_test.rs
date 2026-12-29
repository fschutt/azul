use std::{fs, path::Path};

use super::{state_lasts, Server};
use crate::{
    testdir::TestDir,
    tools::{
        platform::{Account, Os, Platform, RootIs},
        proc::ProcSpec,
        status::valid_set,
    },
    tools_harness::{Program, World, NOW},
};

#[test]
fn a_name_fits_a_set_and_differs_for_each_id_and_each_database() {
    let long = "a-computer-with-a-very-long-name.example.internal";
    let what = "postgres-a_database_with_a_name_that_takes_more_room_than_a_set_has";
    let one = Server::new("0123456789abcdef", long);
    let two = Server::new("0123456789abcdee", long);
    assert_ne!(one.mark(), two.mark());
    assert!(azul_storage::verbs::retention::is_mark(&one.mark()), "{}", one.mark());
    let mut seen = std::collections::HashSet::new();
    for server in [&one, &two] {
        for database in [what.to_string(), format!("{what}2"), "postgres-shop".to_string()] {
            let set = server.set_name(&database);
            assert!(valid_set(&set), "{set}");
            assert!(seen.insert(set.clone()), "{set} is there twice");
        }
    }
    for host in ["", "...", "-x", "\u{fc}ber.example", ".hidden"] {
        let set = Server::new("0123456789abcdef", host).set_name("redis-server");
        assert!(valid_set(&set) && !set.starts_with('-'), "{host}: {set}");
    }
}

#[test]
fn a_state_folder_lasts_where_something_keeps_it() {
    let dir = TestDir::new("server-state");
    let state = fs::canonicalize(dir.join("")).unwrap().join("state");
    let at = state.display();
    let root = "570 540 0:52 / / rw - overlay overlay rw";
    let host = "25 1 8:1 / / rw - ext4 /dev/sda1 rw";
    let volume = format!("590 570 8:1 /volumes/v/_data {at} rw - ext4 /dev/sda1 rw");
    let empty = format!("590 570 8:1 /pods/u/volumes/kubernetes.io~empty-dir/state {at} rw - ext4 /dev/sda1 rw");
    let memory = format!("590 570 0:60 / {at} rw - tmpfs tmpfs rw");
    let rows = [
        ("a server", host.to_string(), false, true),
        ("a server with its state in memory", format!("{host}\n{memory}"), false, false),
        ("a container", root.to_string(), false, false),
        ("a container with a volume", format!("{root}\n{volume}"), false, true),
        ("a pod with an emptyDir", format!("{root}\n{empty}"), false, false),
        ("a pod with one in memory", format!("{root}\n{memory}"), false, false),
        ("a container on btrfs", "570 540 0:52 / / rw - btrfs /dev/sda rw".to_string(), true, false),
        ("a computer that says nothing", String::new(), false, true),
    ];
    for (index, (what, mounts, marked, lasts)) in rows.into_iter().enumerate() {
        let root_dir = dir.join(&format!("root{index}"));
        fs::create_dir_all(root_dir.join("proc/self")).unwrap();
        fs::write(root_dir.join("proc/self/mountinfo"), mounts).unwrap();
        if marked {
            fs::write(root_dir.join(".dockerenv"), b"").unwrap();
        }
        let platform = Platform {
            os: Os::Linux,
            root: RootIs::SYSTEM,
            account: Account::Root,
            root_dir,
            exe: Path::new("/usr/local/bin/azdrive").to_path_buf(),
        };
        assert_eq!(state_lasts(&platform, &state), lasts, "{what}");
    }
}

fn world(name: &str) -> World {
    let mut w = World::new(name);
    w.keygen("backups");
    w.program(
        "gen",
        Program {
            stdout: b"a line".to_vec(),
            ..Program::default()
        },
    );
    fs::create_dir_all(w.path("root/etc")).unwrap();
    fs::write(w.path("root/etc/machine-id"), b"one\n").unwrap();
    fs::write(w.path("root/etc/hostname"), b"web1\n").unwrap();
    w
}

fn run(w: &mut World, at: u64) -> String {
    w.clock.set(at);
    let out = w.run(&["backup", "command", "--set", "logs", "--keep-last", "1", "--", "gen"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    out.stderr
}

fn stored(w: &World) -> usize {
    fs::read_dir(w.bucket.join("backups/logs"))
        .unwrap()
        .filter(|e| e.as_ref().unwrap().path().extension().is_some_and(|x| x == "azb"))
        .count()
}

/// A machine that was cloned with its state folder: its keep rules would remove the backups of the one
/// it was made from.
#[test]
fn a_state_folder_on_another_computer_starts_a_new_server() {
    let mut w = world("server-copied");
    run(&mut w, NOW);
    let first = fs::read_to_string(w.path("state/server.json")).unwrap();
    // A job and a shell may see two names in HOSTNAME.
    w.parts.host = "web1.example.com".to_string();
    run(&mut w, NOW + 60);
    assert_eq!(fs::read_to_string(w.path("state/server.json")).unwrap(), first);
    assert_eq!(stored(&w), 1);

    fs::write(w.path("root/etc/machine-id"), b"two\n").unwrap();
    let said = run(&mut w, NOW + 120);
    assert!(said.contains("another computer"), "{said}");
    assert_ne!(fs::read_to_string(w.path("state/server.json")).unwrap(), first);
    assert_eq!(stored(&w), 2, "the backup of the other one stays");
    let quiet = run(&mut w, NOW + 180);
    assert!(!quiet.contains("another computer"), "it says so once: {quiet}");
    assert_eq!(stored(&w), 2);
}

#[test]
fn an_id_that_is_given_is_checked_before_anything_starts() {
    let mut w = world("server-given");
    for bad in ["short", "has a space in it", "x".repeat(65).as_str()] {
        w.set("AZDRIVE_SERVER", bad);
        let out = w.run(&["backup", "command", "--set", "logs", "--", "gen"], b"");
        assert_eq!(out.code, 78, "{bad}: {}", out.stderr);
        assert!(out.stderr.contains("AZDRIVE_SERVER"), "{}", out.stderr);
    }
    assert_eq!(w.starts(), Vec::<ProcSpec>::new());
}

#[test]
fn a_file_that_is_no_id_is_replaced_and_one_that_cannot_be_read_stays() {
    let mut w = world("server-unusable");
    fs::create_dir_all(w.path("state")).unwrap();
    fs::write(w.path("state/server.json"), b"{ half a fi").unwrap();
    run(&mut w, NOW);
    assert!(fs::read_to_string(w.path("state/server.json")).unwrap().contains("\"id\""));

    fs::remove_file(w.path("state/server.json")).unwrap();
    fs::create_dir(w.path("state/server.json")).unwrap();
    let said = run(&mut w, NOW + 60);
    assert!(said.contains("old backups are not removed"), "{said}");
    assert_eq!(stored(&w), 2, "it is stored, and nothing is removed");
    assert!(w.path("state/server.json").is_dir());
}
