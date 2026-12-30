use std::{
    os::{fd::AsRawFd, unix::process::CommandExt},
    process::{Command, Stdio},
    sync::Arc,
    thread,
    time::Duration,
};

use super::*;
use crate::{
    cap::{Caps, Place},
    child,
    engine::Line,
    limits::Limits,
    logs::Logs,
    testkit::Scratch,
};

/// An app that does what the words say (`azul_testroom::child`).
fn app(words: &[&str]) -> Line {
    let program = azul_testroom::child().display().to_string();
    Line { argv: std::iter::once(program).chain(words.iter().map(ToString::to_string)).collect(), env: Vec::new(), cwd: None, panic_tag: None, walls: None }
}

fn logs() -> Arc<Logs> {
    Logs::open(None, &Limits::default())
}

fn wait_until(what: &str, mut check: impl FnMut() -> bool) {
    for _ in 0..250 {
        if check() {
            return;
        }
        thread::sleep(Duration::from_millis(20));
    }
    panic!("not within five seconds: {what}");
}

/// Whether a process runs (one that ended and that nobody waited for does not).
fn runs(pid: u32) -> bool {
    if cfg!(target_os = "linux") { started_at(pid).is_some() } else { sys::alive(pid) }
}

/// A runner for the test below: it starts an app and waits. Runs only when the test program was started as it.
#[test]
fn runner_that_is_killed_entry() {
    let Ok(dir) = std::env::var("AZRUN_KILLED_RUNNER_DIR") else { return };
    let app = child::spawn(&app(&["wait", "300000"]), &logs(), &[], 4096, Place::NoCaps, &Caps::default()).unwrap();
    fs::write(Path::new(&dir).join("app.part"), app.pid().to_string()).unwrap();
    fs::rename(Path::new(&dir).join("app.part"), Path::new(&dir).join("app")).unwrap();
    thread::sleep(Duration::from_secs(300));
}

/// 2026-12-21: a test program that was killed left its app running, which held a lock of the build host for hours.
#[test]
#[cfg(target_os = "linux")]
fn an_app_ends_when_its_runner_is_killed() {
    let scratch = Scratch::new("killed");
    let line = Line {
        argv: vec![std::env::current_exe().unwrap().display().to_string(), "runner_that_is_killed_entry".to_string(), "--nocapture".to_string(), "--test-threads".to_string(), "1".to_string()],
        env: vec![("AZRUN_KILLED_RUNNER_DIR".to_string(), scratch.path().display().to_string()), ("PATH".to_string(), "/usr/bin:/bin".to_string())],
        cwd: None,
        panic_tag: None,
        walls: None,
    };
    let mut runner = child::spawn(&line, &logs(), &[], 4096, Place::NoCaps, &Caps::default()).unwrap();
    let file = scratch.path().join("app");
    wait_until("the app was started", || file.exists());
    let app: u32 = fs::read_to_string(&file).unwrap().parse().unwrap();
    assert!(runs(app));
    // The group of the runner is not the one of its app: only the runner gets the signal.
    runner.kill();
    let _ = runner.end(Duration::from_secs(1));
    wait_until("the app ended with its runner", || !runs(app));
}

#[test]
#[cfg(target_os = "linux")]
fn the_next_runner_ends_what_an_earlier_one_left_and_nothing_else() {
    let scratch = Scratch::new("sweep");
    let run_dir = scratch.path().join("apps/blog.test/v1");
    // Started without this crate's care, as something that an app started itself would be.
    let start = |words: &[&str]| Command::new(azul_testroom::child()).args(words).process_group(0).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let mut left = start(&["leave", "300000", "wait", "300000"]);
    let mut other = start(&["wait", "300000"]);
    std::mem::forget(Note::write(&run_dir, left.id()).unwrap());
    // The number of a process that got it later: the moment differs.
    fs::write(run_dir.join(NOTES).join(other.id().to_string()), "1").unwrap();
    fs::write(run_dir.join(NOTES).join("not a number"), "1").unwrap();

    let held = claim(scratch.path()).unwrap();
    assert!(claim(scratch.path()).unwrap_err().contains("another azrun"), "one runner for a home");
    assert_eq!(sweep(scratch.path()), 1);
    wait_until("the group that was left ended", || left.try_wait().unwrap().is_some() && !sys::group_alive(left.id()));
    let innocent = runs(other.id());
    sys::signal_group(other.id(), true);
    let _ = other.wait();
    assert!(innocent, "a process with the number of an old one stays");
    assert_eq!(sweep(scratch.path()), 0, "the notes are gone");
    drop(held);
    // A program that another test starts at this moment has the lock for as long as it is a copy of this one, before it runs its own code.
    wait_until("the home is free again", || claim(scratch.path()).is_ok());
}

#[test]
fn an_app_gets_no_file_that_its_runner_was_started_with() {
    let scratch = Scratch::new("files");
    let path = scratch.path().join("lock");
    // Open for programs that are started, as a shell opens it (`exec 9> lock`).
    let file = File::create(&path).unwrap();
    sys::keep_open(file.as_raw_fd());
    let out = scratch.path().join("out");
    let (number, answer) = (format!("/dev/fd/{}", file.as_raw_fd()), out.display().to_string());
    let look = ["look", &number, &answer];
    let plain = Command::new(azul_testroom::child()).args(look).status().unwrap();
    assert!(plain.success());
    assert_eq!(fs::read_to_string(&out).unwrap(), "there\n", "a program that is started without care has it");
    child::spawn(&app(&look), &logs(), &[], 4096, Place::NoCaps, &Caps::default()).unwrap().wait_for(Duration::from_secs(10), Duration::from_secs(1)).unwrap();
    assert_eq!(fs::read_to_string(&out).unwrap(), "not there\n");
}

/// Up to 0.3.2 the notes lay in the folder of the site. One that stays there says for ever that the folder is full.
#[test]
fn the_notes_of_an_earlier_release_leave_the_folders_of_the_sites() {
    let scratch = Scratch::new("oldnotes");
    let (mine, other) = (scratch.path().join("mounts/blog.test/uploads"), scratch.path().join("mounts/other.test/uploads"));
    for folder in [&mine, &other] {
        fs::create_dir_all(folder).unwrap();
        fs::write(folder.join("a.png"), "picture").unwrap();
    }
    fs::write(mine.join(".azrun-full"), "").unwrap();
    // The app has put a link in place of the other note: the link goes, and the file of the other site stays.
    std::os::unix::fs::symlink(other.join("a.png"), mine.join(".azrun-folder")).unwrap();
    assert_eq!(sweep(scratch.path()), 0);
    let names = |folder: &Path| fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect::<Vec<_>>();
    assert_eq!((names(&mine), names(&other)), (vec!["a.png".to_string()], vec!["a.png".to_string()]));
}
