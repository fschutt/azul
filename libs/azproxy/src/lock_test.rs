use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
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
    Holder { pid: NO_SUCH_PID, start: "1".to_string(), program: "a program that ended".to_string() }
}

#[test]
fn a_lock_is_made_names_this_process_and_is_put_back_when_it_is_dropped() {
    let dir = TempDir::new("azproxy-lock");
    let lock = acquire(dir.path(), "azproxy test 1", WAIT).unwrap();
    let holder = Holder::parse(&fs::read_to_string(lock_path(&dir)).unwrap()).unwrap();
    assert_eq!((holder.pid, holder.program.as_str()), (std::process::id(), "azproxy test 1"));
    drop(lock);
    assert!(!lock_path(&dir).exists());
    drop(acquire(dir.path(), "azproxy test 2", WAIT).unwrap());
    assert!(!lock_path(&dir).exists());
}

#[test]
fn the_folder_is_made_when_it_is_not_there() {
    let dir = TempDir::new("azproxy-lock");
    let inner = dir.path().join("not/yet");
    drop(acquire(&inner, "azproxy test", WAIT).unwrap());
    assert!(inner.is_dir() && !inner.join(LOCK_FILE).exists());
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
fn a_lock_whose_process_is_gone_is_taken_over() {
    let dir = TempDir::new("azproxy-lock");
    fs::write(lock_path(&dir), gone_holder().to_text()).unwrap();
    let began = Instant::now();
    let lock = acquire(dir.path(), "azproxy test", WAIT).unwrap();
    assert!(began.elapsed() < Duration::from_secs(2), "no waiting for a lock nobody holds");
    let holder = Holder::parse(&fs::read_to_string(lock_path(&dir)).unwrap()).unwrap();
    assert_eq!(holder.pid, std::process::id());
    drop(lock);
}

#[test]
fn a_lock_whose_pid_belongs_to_another_process_now_is_taken_over_when_the_system_can_tell() {
    let dir = TempDir::new("azproxy-lock");
    let pid = std::process::id();
    let Process::Running(start) = process(pid) else { panic!("this process is not running") };
    if start == UNKNOWN {
        return;
    }
    let reused = Holder { pid, start: format!("{start}-not"), program: "an earlier process".to_string() };
    fs::write(lock_path(&dir), reused.to_text()).unwrap();
    drop(acquire(dir.path(), "azproxy test", SHORT).unwrap());
}

#[test]
fn a_lock_that_names_nobody_is_waited_on_while_young_and_taken_over_when_old() {
    let dir = TempDir::new("azproxy-lock");
    fs::write(lock_path(&dir), b"").unwrap();
    let failure = acquire(dir.path(), "azproxy test", SHORT).unwrap_err();
    assert_eq!(failure.message, "the folder is in use by another program; try again");
    let file = fs::OpenOptions::new().write(true).open(lock_path(&dir)).unwrap();
    file.set_modified(SystemTime::now() - Duration::from_secs(120)).unwrap();
    drop(file);
    drop(acquire(dir.path(), "azproxy test", SHORT).unwrap());
    fs::write(lock_path(&dir), "garbage\n").unwrap();
    assert!(acquire(dir.path(), "azproxy test", SHORT).is_err());
}

#[test]
fn a_lock_that_another_program_took_over_is_not_removed_by_the_one_that_lost_it() {
    let dir = TempDir::new("azproxy-lock");
    let lost = acquire(dir.path(), "azproxy test", WAIT).unwrap();
    let other = Holder { pid: std::process::id(), start: "other".to_string(), program: "AzWorkspace".to_string() };
    fs::write(lock_path(&dir), other.to_text()).unwrap();
    drop(lost);
    assert_eq!(fs::read_to_string(lock_path(&dir)).unwrap(), other.to_text());
}

#[test]
fn a_holder_reads_back_and_a_file_that_is_not_a_lock_names_nobody() {
    let holder = Holder { pid: 4711, start: "Mon Dec 14 22:19:00 2026".to_string(), program: "azproxy 0.1.0".to_string() };
    assert_eq!(Holder::parse(&holder.to_text()), Some(holder));
    for bad in ["", "azproxy-lock 2\npid 1\nstart 1\nprogram p\n", "azproxy-lock 1\npid x\nstart 1\nprogram p\n", "azproxy-lock 1\npid 1\nstart 1\n", "azproxy-lock 1\npid 1\nstart 1\nprogram p\nextra 1\n", "azproxy-lock 1\nstart 1\npid 1\nprogram p\n"] {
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
    assert!(!dir.path().join(LOCK_FILE).exists());
}
