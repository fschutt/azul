use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Barrier,
    },
};

use azul_storage::testing::TempDir;

use super::*;

/// A pid no system hands out (the highest pid of Linux is about 4.2 million).
const NO_SUCH_PID: u32 = 4_000_000_000;
const SHORT: Duration = Duration::from_millis(150);

fn lock_path(dir: &TempDir) -> PathBuf {
    dir.path().join(LOCK_FILE)
}

fn gone_holder() -> Holder {
    Holder { pid: NO_SUCH_PID, program: "a program that ended".to_string() }
}

#[test]
fn a_lock_is_made_names_this_process_and_is_let_go_when_it_is_dropped() {
    let dir = TempDir::new("azproxy-lock");
    assert!(!held(dir.path()), "a folder with no lock file is free");
    let lock = acquire(dir.path(), "azproxy test 1", WAIT).unwrap();
    let holder = Holder::parse(&fs::read_to_string(lock_path(&dir)).unwrap()).unwrap();
    assert_eq!((holder.pid, holder.program.as_str()), (std::process::id(), "azproxy test 1"));
    assert!(held(dir.path()));
    drop(lock);
    assert!(!held(dir.path()));
    assert_eq!(fs::read_to_string(lock_path(&dir)).unwrap(), "", "the name of the holder goes with the lock");
    drop(acquire(dir.path(), "azproxy test 2", WAIT).unwrap());
    assert!(!held(dir.path()));
}

#[test]
fn the_folder_is_made_when_it_is_not_there() {
    let dir = TempDir::new("azproxy-lock");
    let inner = dir.path().join("not/yet");
    drop(acquire(&inner, "azproxy test", WAIT).unwrap());
    assert!(inner.is_dir() && !held(&inner));
}

#[test]
fn a_second_program_waits_and_then_stops_with_one_line_that_names_the_first() {
    let dir = TempDir::new("azproxy-lock");
    let first = acquire(dir.path(), "AzWorkspace 0.1.0", WAIT).unwrap();
    let began = Instant::now();
    let failure = acquire(dir.path(), "azproxy 0.1.0", SHORT).unwrap_err();
    assert!(began.elapsed() >= SHORT, "it waited");
    assert_eq!((failure.exit, failure.code.as_str()), (exit::TRY_LATER, "home-in-use"));
    assert_eq!(failure.message, format!("the folder is in use by AzWorkspace 0.1.0 (process {}); try again", std::process::id()));
    drop(first);
    drop(acquire(dir.path(), "azproxy 0.1.0", SHORT).unwrap());
}

#[test]
fn a_lock_file_that_no_program_holds_is_taken_at_once_whatever_it_says() {
    for text in [gone_holder().to_text(), Holder { pid: std::process::id(), program: "an earlier process".to_string() }.to_text(), "azproxy-lock 1\npid 4711\nstart 83647212\nprogram azproxy 0.1.0\n".to_string(), String::new(), "garbage\n".to_string()] {
        let dir = TempDir::new("azproxy-lock");
        fs::write(lock_path(&dir), &text).unwrap();
        let began = Instant::now();
        let lock = acquire(dir.path(), "azproxy test", WAIT).unwrap();
        assert!(began.elapsed() < Duration::from_secs(2), "no waiting for a lock nobody holds: {text:?}");
        let holder = Holder::parse(&fs::read_to_string(lock_path(&dir)).unwrap()).unwrap();
        assert_eq!(holder.pid, std::process::id());
        drop(lock);
    }
}

#[test]
fn programs_that_find_a_file_left_by_a_program_that_ended_are_never_holders_together() {
    let dir = Arc::new(TempDir::new("azproxy-lock"));
    fs::write(lock_path(&dir), gone_holder().to_text()).unwrap();
    let inside = Arc::new(AtomicUsize::new(0));
    let turns = Arc::new(AtomicUsize::new(0));
    let start = Arc::new(Barrier::new(8));
    let threads: Vec<_> = (0..8)
        .map(|number| {
            let (dir, inside, turns, start) = (Arc::clone(&dir), Arc::clone(&inside), Arc::clone(&turns), Arc::clone(&start));
            std::thread::spawn(move || {
                start.wait();
                for _ in 0..5 {
                    let lock = acquire(dir.path(), &format!("writer {number}"), WAIT).unwrap();
                    assert_eq!(inside.fetch_add(1, Ordering::SeqCst), 0, "two holders at once");
                    std::thread::yield_now();
                    inside.fetch_sub(1, Ordering::SeqCst);
                    turns.fetch_add(1, Ordering::SeqCst);
                    drop(lock);
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    assert_eq!(turns.load(Ordering::SeqCst), 40);
    assert!(!held(dir.path()));
}

#[test]
fn a_holder_reads_back_and_a_file_that_is_not_a_lock_names_nobody() {
    let holder = Holder { pid: 4711, program: "azproxy 0.1.0".to_string() };
    assert_eq!(Holder::parse(&holder.to_text()), Some(holder));
    for bad in ["", "azproxy-lock 1\npid 1\nstart 1\nprogram p\n", "azproxy-lock 2\npid x\nprogram p\n", "azproxy-lock 2\npid 1\n", "azproxy-lock 2\npid 1\nprogram p\nextra 1\n", "azproxy-lock 2\nprogram p\npid 1\n"] {
        assert_eq!(Holder::parse(bad), None, "{bad:?}");
    }
}

#[test]
fn this_process_is_running_and_a_pid_that_nothing_has_is_gone() {
    assert!(matches!(process(std::process::id()), Process::Running(_)));
    assert_eq!(process(NO_SUCH_PID), Process::Gone);
}

#[test]
fn a_program_name_is_one_short_line() {
    assert_eq!(clean("AzWorkspace\n0.1.0"), "AzWorkspace0.1.0");
    assert_eq!(clean(""), "a program");
    assert_eq!(clean(&"x".repeat(200)).len(), 80);
}

#[test]
fn writers_take_turns() {
    let dir = Arc::new(TempDir::new("azproxy-lock"));
    let inside = Arc::new(AtomicUsize::new(0));
    let turns = Arc::new(AtomicUsize::new(0));
    let threads: Vec<_> = (0..4)
        .map(|number| {
            let (dir, inside, turns) = (Arc::clone(&dir), Arc::clone(&inside), Arc::clone(&turns));
            std::thread::spawn(move || {
                for _ in 0..3 {
                    let lock = acquire(dir.path(), &format!("writer {number}"), WAIT).unwrap();
                    assert_eq!(inside.fetch_add(1, Ordering::SeqCst), 0, "two writers at once");
                    std::thread::sleep(Duration::from_millis(5));
                    inside.fetch_sub(1, Ordering::SeqCst);
                    turns.fetch_add(1, Ordering::SeqCst);
                    drop(lock);
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    assert_eq!(turns.load(Ordering::SeqCst), 12);
    assert!(!held(dir.path()));
}

fn old_text(pid: u32, start: &str) -> String {
    format!("{OLD_LOCK_HEADER}\npid {pid}\nstart {start}\nprogram azproxy 0.1.0\n")
}

#[test]
fn a_lock_file_of_the_older_format_whose_process_has_ended_is_replaced_by_one_of_format_2() {
    for (text, said) in [(old_text(NO_SUCH_PID, "83647212"), "has ended"), (format!("{OLD_LOCK_HEADER}\npid x\n"), "damaged"), (format!("{OLD_LOCK_HEADER}\n"), "damaged")] {
        let Older::Stale(why) = older(&text) else { panic!("{text:?} is a file of the older format that nobody holds") };
        assert!(why.contains(said), "{why}");
        let dir = TempDir::new("azproxy-lock");
        fs::write(lock_path(&dir), &text).unwrap();
        let lock = acquire(dir.path(), "azproxy 0.2.0", SHORT).unwrap();
        let now = fs::read_to_string(lock_path(&dir)).unwrap();
        assert!(now.starts_with(&format!("{LOCK_HEADER}\n")), "{now:?}");
        assert_eq!(Holder::parse(&now).unwrap().pid, std::process::id());
        drop(lock);
        assert!(!held(dir.path()));
    }
    assert!(matches!(older(""), Older::No) && matches!(older(&gone_holder().to_text()), Older::No), "a file of format 2 or none is no file of the older format");
}

#[cfg(unix)]
#[test]
fn a_lock_file_of_the_older_format_whose_process_lives_stops_the_program_with_a_line_that_names_it_and_stays_as_it_is() {
    let mut child = std::process::Command::new("sleep").arg("30").spawn().unwrap();
    let Process::Running(token) = process(child.id()) else { panic!("the child is running") };
    let dir = TempDir::new("azproxy-lock");
    let text = old_text(child.id(), &token);
    fs::write(lock_path(&dir), &text).unwrap();
    assert!(matches!(older(&text), Older::Alive(_)));
    let failure = acquire(dir.path(), "azproxy 0.2.0", SHORT).unwrap_err();
    assert_eq!((failure.exit, failure.code.as_str()), (exit::TRY_LATER, "home-in-use"));
    assert_eq!(failure.message, format!("the folder is in use by azproxy 0.1.0 (process {}), an older azproxy that locks by file; try again when it has ended", child.id()));
    assert_eq!(fs::read_to_string(lock_path(&dir)).unwrap(), text, "the file of the older program is left as it is");
    assert!(!held(dir.path()), "and no lock of this program is left");
    // The number of the process now belongs to another start: nobody holds the folder.
    let reused = old_text(child.id(), "another-start");
    assert!(matches!(older(&reused), Older::Stale(why) if why.contains("another process")));
    child.kill().unwrap();
    child.wait().unwrap();
    drop(acquire(dir.path(), "azproxy 0.2.0", SHORT).unwrap());
    assert_eq!(fs::read_to_string(lock_path(&dir)).unwrap(), "", "the name of the holder goes with the lock");
}

#[cfg(unix)]
#[test]
fn a_link_in_the_place_of_the_lock_file_is_refused_and_the_file_it_names_is_not_touched() {
    let dir = TempDir::new("azproxy-lock");
    let elsewhere = TempDir::new("azproxy-lock-target");
    let target = elsewhere.path().join("someone-elses-file");
    std::fs::write(&target, "mine, not a lock").unwrap();
    std::os::unix::fs::symlink(&target, lock_path(&dir)).unwrap();
    let error = acquire(dir.path(), "azproxy test", WAIT).map(|_| ()).unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (exit::REFUSED, "lock-link"), "{}", error.message);
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "mine, not a lock", "the file that the link names keeps its text");
    let missing = elsewhere.path().join("not-there");
    std::fs::remove_file(lock_path(&dir)).unwrap();
    std::os::unix::fs::symlink(&missing, lock_path(&dir)).unwrap();
    assert!(acquire(dir.path(), "azproxy test", WAIT).is_err());
    assert!(!missing.exists(), "a link to a file that is not there does not make that file");
}

#[test]
fn the_lock_file_a_program_made_is_a_plain_file_that_passes_the_check() {
    let dir = TempDir::new("azproxy-lock");
    let lock = acquire(dir.path(), "azproxy test", WAIT).unwrap();
    let file = std::fs::OpenOptions::new().read(true).write(true).open(lock_path(&dir)).unwrap();
    assert!(check_not_a_link(&lock_path(&dir), &file).is_ok());
    let other = TempDir::new("azproxy-lock-other");
    std::fs::write(other.path().join("x"), "").unwrap();
    let wrong = std::fs::File::open(other.path().join("x")).unwrap();
    #[cfg(unix)]
    assert_eq!(check_not_a_link(&lock_path(&dir), &wrong).unwrap_err().code, "lock-link", "a file that is not the one the path names is found");
    drop((lock, wrong));
}
