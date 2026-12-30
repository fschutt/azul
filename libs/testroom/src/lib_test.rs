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

fn said(words: &[&str]) -> (Option<i32>, String, String) {
    let out = std::process::Command::new(child()).args(words).stdin(std::process::Stdio::null()).output().unwrap();
    (out.status.code(), String::from_utf8(out.stdout).unwrap(), String::from_utf8(out.stderr).unwrap())
}

#[test]
fn a_child_does_what_its_words_say_one_after_the_other() {
    assert_eq!(said(&[]), (Some(0), String::new(), String::new()));
    assert_eq!(said(&["out", "one", "err", "two", "out", "three", "code", "7", "out", "four"]), (Some(7), "one\nthree\n".to_string(), "two\n".to_string()));
    assert_eq!(said(&["out", "a {b} {env:NO_SUCH_NAME}{", "--", "words", "for", "the", "command", "line"]).1, "a {b} {\n");
    assert_eq!(said(&["fill", "200000"]).1.len(), 200_000);
    assert_eq!((said(&["same", "a", "a"]).0, said(&["same", "a", "b"]).0), (Some(0), Some(1)));
    assert_eq!(said(&["no-such-word"]).0, Some(101), "a word that it does not know is a fault of the test");
}

#[test]
fn the_time_of_a_thread_goes_on_while_it_computes_and_belongs_to_it_alone() {
    let began = std::time::Instant::now();
    let before = thread_time();
    let mut number = 1_u64;
    while thread_time() - before < std::time::Duration::from_millis(50) {
        number = std::hint::black_box(number.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1));
        assert!(began.elapsed() < std::time::Duration::from_secs(120), "the time stands still");
    }
    let of_a_new_one = thread::spawn(thread_time).join().unwrap();
    assert!(of_a_new_one < thread_time(), "{of_a_new_one:?}");
}

#[test]
fn a_child_reads_and_writes_files() {
    let room = Room::new("child-files");
    let (file, other) = (room.join("a file"), room.join("other"));
    let (at, other_at) = (file.to_str().unwrap(), other.to_str().unwrap());
    assert_eq!(said(&["write", at, "one", "append", at, "two", "until", at, "cat", at]).1, "one\ntwo\n");
    assert!(said(&["cat", other_at]).0 == Some(1), "a file that is not there");
    let looked = |path: &str| said(&["look", path, at, "cat", at]).1;
    assert_eq!((looked(at), looked(other_at)), ("there\n".to_string(), "not there\n".to_string()));
    let mut keeps = std::process::Command::new(child()).args(["keep", other_at]).stdin(std::process::Stdio::piped()).spawn().unwrap();
    io::Write::write_all(&mut keeps.stdin.take().unwrap(), b"its input").unwrap();
    assert!(keeps.wait().unwrap().success());
    assert_eq!(fs::read(&other).unwrap(), b"its input");
}

#[test]
fn a_stand_in_does_its_own_words_and_notes_the_ones_that_it_is_given() {
    let room = Room::new("child-stand-in");
    let noted = room.join("noted");
    // written and started at once, while other threads start children
    thread::scope(|s| {
        for number in 0..4 {
            let (room, noted) = (&room, noted.with_extension(number.to_string()));
            s.spawn(move || {
                for _ in 0..10 {
                    let program = stand_in(room, &format!("git-{number}"), &["args", noted.to_str().unwrap(), "out", "{args}", "code", "3"]);
                    let out = std::process::Command::new(program).args(["out", "two words"]).output().unwrap();
                    assert_eq!((out.status.code(), out.stdout), (Some(3), b"out two words\n".to_vec()));
                    assert_eq!(fs::read_to_string(&noted).unwrap(), "out\ntwo words\n");
                }
            });
        }
    });
    let quiet = std::process::Command::new(stand_in(&room, "quiet", &[])).args(["code", "3"]).output().unwrap();
    assert_eq!((quiet.status.code(), quiet.stdout), (Some(0), Vec::new()), "a stand-in without words does nothing, whatever it is given");
    let list = stand_in(&room, "tests", &["asked", "--list", "out", "alpha: test"]);
    let of = |word: &str| std::process::Command::new(&list).arg(word).output().unwrap().stdout;
    assert_eq!((of("--list"), of("--other")), (b"alpha: test\n".to_vec(), Vec::new()));
}

#[test]
fn the_stand_in_for_rustc_makes_a_library_and_a_program_that_lists_its_tests() {
    let room = Room::new("child-rustc");
    let rustc = stand_in_for_rustc(&room);
    fs::write(room.join("a.rs"), "alpha beta\n").unwrap();
    let (source, out) = (room.join("a.rs").display().to_string(), room.display().to_string());
    let compiled = |kind: &[&str]| {
        let words = ["--crate-name", "a", &source, "--emit=dep-info,link", "-C", "extra-filename=-1", "--out-dir", &out];
        std::process::Command::new(&rustc).args(words).args(kind).output().unwrap()
    };
    assert!(compiled(&["--crate-type", "lib"]).status.success());
    assert_eq!(fs::read_to_string(room.join("liba-1.rlib")).unwrap(), "rlib a alpha beta \n");
    assert!(compiled(&["--test"]).status.success());
    let tests = room.join(format!("a-1{}", std::env::consts::EXE_SUFFIX));
    let listed = std::process::Command::new(tests).arg("--list").output().unwrap();
    assert_eq!(String::from_utf8_lossy(&listed.stdout), "alpha: test\nbeta: test\n\n2 tests, 0 benchmarks\n");
    assert_eq!(fs::read_to_string(room.join("count")).unwrap().lines().count(), 2);
    fs::write(room.join("a.rs"), "FAIL").unwrap();
    let failed = compiled(&["--test"]);
    assert_eq!((failed.status.code(), failed.stderr), (Some(1), b"error: it fails\n".to_vec()));
}

#[cfg(unix)]
#[test]
fn a_process_runs_until_it_has_ended_and_a_signal_ends_it() {
    use std::{io::Read, os::unix::process::ExitStatusExt, process::Stdio, time::Duration};
    let mut waits = std::process::Command::new(child()).args(["leave", "120000", "out", "{child}", "reap"]).stdout(Stdio::piped()).spawn().unwrap();
    let mut said = String::new();
    // the number ends with a line, and the output stays open for as long as both live
    let mut out = waits.stdout.take().unwrap();
    while !said.ends_with('\n') {
        let mut one = [0];
        assert_eq!(out.read(&mut one).unwrap(), 1);
        said.push(char::from(one[0]));
    }
    let left: u32 = said.trim().parse().unwrap();
    assert!(runs(waits.id()) && runs(left));
    assert!(signal(left, 9));
    assert!(waits.wait().unwrap().success(), "it waited for the end of its child");
    assert!(!runs(left) && !runs(waits.id()) && !signal(waits.id(), 0));
    // one that has ended, and nobody has asked for its end
    let mut ended = std::process::Command::new(child()).args(["signal", "9"]).spawn().unwrap();
    let began = std::time::Instant::now();
    while runs(ended.id()) {
        assert!(began.elapsed() < Duration::from_secs(60), "it goes on");
        thread::sleep(Duration::from_millis(5));
    }
    assert!(signal(ended.id(), 0), "it is still in the list of the system");
    assert_eq!(ended.wait().unwrap().signal(), Some(9));
}

#[cfg(unix)]
#[test]
fn a_named_pipe_is_one() {
    use std::os::unix::fs::FileTypeExt;
    let room = Room::new("pipe");
    named_pipe(&room.join("p"));
    assert!(fs::metadata(room.join("p")).unwrap().file_type().is_fifo());
}
