use super::*;
use std::path::Path;

fn made(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-scratch-{name}-{}", std::process::id()));
    fs::create_dir_all(path.join("inner")).unwrap();
    fs::write(path.join("inner/file"), "text").unwrap();
    path
}

#[test]
fn a_folder_goes_when_the_test_ends_green_and_stays_when_the_test_fails() {
    let green = made("green");
    let scratch = Scratch::new(green.clone());
    assert_eq!(scratch.join("inner"), green.join("inner"));
    assert!(green.join("inner/file").exists());
    drop(scratch);
    assert!(!green.exists());

    let red = made("red");
    let held = red.clone();
    let result = std::panic::catch_unwind(move || {
        let _scratch = Scratch::new(held);
        panic!("the test fails with its folder in use");
    });
    assert!(result.is_err());
    assert!(red.join("inner/file").exists());
    fs::remove_dir_all(&red).unwrap();
}

#[cfg(unix)]
#[test]
fn a_program_written_for_a_test_runs_while_other_threads_start_children() {
    use std::sync::{atomic::{AtomicBool, Ordering}, Arc};
    let folder = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-scratch-exe-{}", std::process::id())));
    fs::create_dir_all(&*folder).unwrap();
    let busy = Arc::new(AtomicBool::new(true));
    let starters: Vec<_> = (0..3)
        .map(|_| {
            let busy = busy.clone();
            std::thread::spawn(move || {
                while busy.load(Ordering::Relaxed) {
                    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
                    command.arg("--list").stdout(std::process::Stdio::null());
                    // SAFETY: the closure runs in the child ahead of the program and calls nanosleep only.
                    unsafe {
                        std::os::unix::process::CommandExt::pre_exec(&mut command, || {
                            std::thread::sleep(std::time::Duration::from_millis(3));
                            Ok(())
                        });
                    }
                    command.status().unwrap();
                }
            })
        })
        .collect();
    let mut stopped = Vec::new();
    for n in 0..300 {
        let path = folder.join(format!("program-{n}.sh"));
        write_exe(&path, &format!("#!/bin/sh\nexit {}\n", n % 3)).unwrap();
        match std::process::Command::new(&path).status() {
            Ok(status) => assert_eq!(status.code(), Some(n % 3)),
            Err(e) => stopped.push(format!("{n}: {e}")),
        }
    }
    busy.store(false, Ordering::Relaxed);
    for starter in starters {
        starter.join().unwrap();
    }
    assert!(stopped.is_empty(), "programs that did not start: {stopped:?}");
}
