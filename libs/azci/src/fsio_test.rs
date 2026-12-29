use super::*;
use crate::scratch::Scratch;

fn folder(name: &str) -> Scratch {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-fsio-{name}-{}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    Scratch::new(path)
}

#[test]
fn processes_that_take_turns_on_a_lock_count_every_change_once() {
    let dir = folder("turns");
    let file = dir.join("count");
    write_whole(&file, "0").unwrap();
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..100 {
                    locked(&file, || {
                        let now: u32 = fs::read_to_string(&file).unwrap().parse().unwrap();
                        write_whole(&file, &(now + 1).to_string())
                    })
                    .unwrap();
                }
            });
        }
    });
    assert_eq!(fs::read_to_string(&file).unwrap(), "400");
    let names: Vec<String> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert!(names.iter().all(|n| !n.ends_with(".part")), "{names:?}");
    assert!(names.contains(&"count.lock".to_string()), "{names:?}");
}

#[test]
fn the_lock_is_free_after_the_work_also_after_a_failed_one_and_the_answer_is_returned() {
    let dir = folder("answer");
    let file = dir.join("value");
    assert_eq!(locked(&file, || Ok::<u32, String>(7)), Ok(7));
    assert_eq!(locked(&file, || Err::<u32, String>("the work failed".to_string())), Err("the work failed".to_string()));
    // the lock is free again after the work, also after a failed one
    assert_eq!(locked(&file, || Ok::<u32, String>(8)), Ok(8));
}

#[test]
fn a_whole_write_names_the_file_when_the_folder_is_missing() {
    let why = write_whole(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/azci-fsio-missing-folder/x/y"), "text").unwrap_err();
    assert!(why.contains("azci-fsio-missing-folder"), "{why}");
}

#[test]
fn the_error_of_a_file_call_names_the_path() {
    let missing = Path::new("/this/folder/is/missing/at/all/file.txt");
    let error = fs::read_to_string(missing).unwrap_err();
    let text = io_error(missing, &error);
    assert!(text.starts_with("/this/folder/is/missing/at/all/file.txt: ") && text.contains("os error"), "{text}");
}

#[test]
fn a_lock_on_a_file_has_one_holder_and_is_free_when_the_holder_drops_it() {
    let dir = folder("lock-file");
    let path = dir.join("one.lock");
    let first = lock_file(&path).unwrap();
    assert!(first.is_some(), "the first call holds the lock");
    assert!(lock_file(&path).unwrap().is_none(), "a second call finds the lock held");
    drop(first);
    assert!(lock_file(&path).unwrap().is_some(), "the lock is free at once when the holder drops it");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

/// Somebody else puts a link to a file that is not there yet at the name of a lock, for example to `cancelled` in the folder of a run.
#[cfg(unix)]
#[test]
fn a_link_or_a_pipe_at_the_name_of_a_lock_is_refused_and_makes_no_file_elsewhere() {
    let dir = folder("lock-link");
    let (link, target, kept) = (dir.join("alive"), dir.join("cancelled"), dir.join("kept"));
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let why = lock_file(&link).unwrap_err();
    assert!(why.contains("alive") && why.contains("where the lock belongs"), "{why}");
    assert!(!target.exists());
    // a link to a file that is there is none either
    fs::write(&kept, "text").unwrap();
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&kept, &link).unwrap();
    assert!(lock_file(&link).is_err() && fs::read_to_string(&kept).unwrap() == "text");
    // nobody reads from the pipe: opening it to write would wait
    let pipe = dir.join("pipe");
    let name = std::ffi::CString::new(pipe.to_str().unwrap()).unwrap();
    // SAFETY: the name is a C string that lives longer than the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    assert!(lock_file(&pipe).unwrap_err().contains("where the lock belongs"));
}

/// A program that another thread starts has a copy of every open file from the fork until its exec. On Windows no program gets one, and a copy
/// shows only that the lock is let go by name.
#[test]
fn a_lock_that_is_dropped_is_free_while_a_program_that_starts_has_a_copy_of_its_file() {
    let dir = folder("lock-copy");
    let path = dir.join("copy.lock");
    let held = lock_file(&path).unwrap().unwrap();
    let copy = held.0.try_clone().unwrap();
    assert!(lock_file(&path).unwrap().is_none());
    drop(held);
    assert!(lock_file(&path).unwrap().is_some(), "nobody holds the lock");
    drop(copy);
}

#[cfg(unix)]
#[test]
fn the_lock_of_a_killed_holder_stays_with_a_child_that_it_was_starting_until_the_child_runs_its_program() {
    let dir = folder("lock-child");
    let path = dir.join("child.lock");
    let kept = crate::scratch::Kept::lock(&path);
    assert!(lock_file(&path).unwrap().is_none(), "the child that was started with the open file keeps the lock");
    let freed = kept.release_after(Duration::from_millis(50));
    assert!(lock_file_for(&path, Duration::from_secs(10)).unwrap().is_some(), "the lock is free when the child runs its program");
    assert!(freed.join().unwrap());
}

#[test]
fn a_lock_that_stays_held_is_given_up_after_the_wait() {
    let dir = folder("lock-wait");
    let path = dir.join("held.lock");
    let held = lock_file(&path).unwrap();
    assert!(held.is_some());
    let began = Instant::now();
    assert!(lock_file_for(&path, Duration::from_millis(100)).unwrap().is_none());
    assert!(began.elapsed() >= Duration::from_millis(100));
}

#[test]
fn a_file_that_was_left_behind_with_text_in_it_is_a_free_lock_and_keeps_its_text() {
    let dir = folder("lock-left");
    let path = dir.join("left.lock");
    fs::write(&path, "left by a process that ended").unwrap();
    let held = lock_file(&path).unwrap();
    assert!(held.is_some());
    assert_eq!(fs::read_to_string(&path).unwrap(), "left by a process that ended");
}

#[test]
fn a_lock_in_a_missing_folder_names_the_path() {
    let text = lock_file(Path::new("/this/folder/is/missing/at/all/one.lock")).unwrap_err();
    assert!(text.starts_with("/this/folder/is/missing/at/all/one.lock: ") && text.contains("os error"), "{text}");
}

#[test]
fn a_private_file_is_whole_and_closed_to_others() {
    let dir = folder("private");
    let file = dir.join("deep").join("secret");
    write_private(&file, b"one").unwrap();
    write_private(&file, b"two").unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"two");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        // azci refuses a folder of its own that other accounts can write in, and a window has the umask of the user, often 002
        assert_eq!(fs::metadata(file.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
    }
}

#[test]
fn threads_that_write_one_private_file_at_once_all_succeed_and_leave_one_whole_file() {
    let dir = folder("private-race");
    let file = dir.join("member-keys.json");
    let writers: Vec<_> = (0..8u8)
        .map(|n| {
            let file = file.clone();
            std::thread::spawn(move || (0..60).try_for_each(|_| write_private(&file, &[b'a' + n; 4096])))
        })
        .collect();
    for writer in writers {
        writer.join().unwrap().unwrap();
    }
    let kept = fs::read(&file).unwrap();
    assert_eq!(kept.len(), 4096);
    assert!(kept.iter().all(|byte| *byte == kept[0]), "the file is one write");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "the folder holds the file only");
}

#[cfg(unix)]
#[test]
fn a_link_planted_at_the_name_of_the_part_is_replaced_and_the_file_of_the_link_stays() {
    use std::os::unix::fs::PermissionsExt;
    let dir = folder("planted");
    let victim = dir.join("victim.txt");
    fs::write(&victim, "the file of the owner").unwrap();
    let file = dir.join("entry.json");
    std::os::unix::fs::symlink(&victim, part_of(&file)).unwrap();
    write_whole(&file, b"data").unwrap();
    assert_eq!(fs::read_to_string(&victim).unwrap(), "the file of the owner");
    assert_eq!(fs::read(&file).unwrap(), b"data");
    assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    // a second write replaces the first, and only the final file is left
    write_whole(&file, b"more data").unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"more data");
    let mut names: Vec<String> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, ["entry.json", "victim.txt"]);
}

#[test]
fn a_write_that_fails_leaves_the_folder_as_it_was_and_names_the_file() {
    let dir = folder("failed");
    let file = dir.join("taken");
    fs::create_dir(&file).unwrap();
    let why = write_whole(&file, b"data").unwrap_err();
    assert!(why.starts_with(&file.display().to_string()), "{why}");
    let names: Vec<String> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, ["taken"]);
}

#[test]
fn a_file_that_holds_exactly_the_limit_is_read_and_one_byte_more_is_refused() {
    let dir = folder("exact");
    let file = dir.join("c.toml");
    fs::write(&file, vec![b'#'; 1000]).unwrap();
    assert_eq!(read_text_capped(&file, 1000).unwrap().len(), 1000);
    assert!(read_text_capped(&file, 999).unwrap_err().contains("larger than"));
    fs::write(&file, [0xff, 0xfe]).unwrap();
    assert!(read_text_capped(&file, 1000).unwrap_err().contains("not text"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_errors_of_a_text_read_carry_the_name_that_the_caller_gives() {
    let dir = folder("named");
    let why = read_text_capped_as(&dir.join("missing.yml"), "ci/x.yml", 100).unwrap_err();
    assert!(why.starts_with("ci/x.yml: "), "{why}");
    let big = dir.join("big.yml");
    fs::write(&big, vec![b'a'; 3 << 20]).unwrap();
    assert_eq!(read_text_capped_as(&big, "ci/big.yml", 2 << 20).unwrap_err(), "ci/big.yml: larger than 2 MiB");
    assert_eq!(read_text_capped(&big, 2 << 20).unwrap_err(), format!("{}: larger than 2 MiB", big.display()));
    assert!(read_text_capped(&dir, 100).unwrap_err().contains("not a regular file"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_read_of_bytes_stops_one_byte_past_the_limit_and_names_the_file() {
    let dir = folder("bytes");
    let file = dir.join("k");
    fs::write(&file, b"0123456789").unwrap();
    assert_eq!(read_capped(&file, 10).unwrap(), b"0123456789");
    assert_eq!(read_capped(&file, 9).unwrap_err(), format!("{} is larger than 9 bytes", file.display()));
    let missing = dir.join("gone");
    assert!(read_capped(&missing, 9).unwrap_err().starts_with(&missing.display().to_string()));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_field_is_the_text_after_the_equals_sign_of_the_first_line_that_names_the_key() {
    let text = "boot=abc\nbootx=1\nfree= 42 \nboot=second\n";
    assert_eq!(field(text, "boot"), Some("abc"));
    assert_eq!(field(text, "free"), Some(" 42 "));
    assert_eq!(field(text, "oom"), None);
    assert_eq!(field(text, "bo"), None);
    assert_eq!(field("", "boot"), None);
}

#[test]
fn a_log_over_its_limit_moves_to_a_second_file_and_a_new_log_starts() {
    let dir = folder("rotate");
    let log = dir.join("events.log");
    for n in 0..25 {
        append_rotating(&log, &format!("line {n:02}\n"), 100);
    }
    let first = fs::read_to_string(dir.join("events.log.1")).unwrap();
    let second = fs::read_to_string(&log).unwrap();
    assert!(first.starts_with("line 00\n") && second.ends_with("line 24\n"), "{first:?} {second:?}");
    assert_eq!(first.lines().count() + second.lines().count(), 25);
    assert!(second.len() <= 100 + 8 && first.len() > 100, "{} {}", first.len(), second.len());
}

#[test]
fn eight_writers_that_see_the_log_over_the_limit_together_move_the_older_log_once() {
    let dir = folder("rotate-together");
    let log = dir.join("events.log");
    std::thread::scope(|scope| {
        for writer in 0..8 {
            let log = &log;
            scope.spawn(move || {
                for n in 0..20 {
                    append_rotating(log, &format!("w{writer} line {n:02}....\n"), 1500);
                }
            });
        }
    });
    let first = fs::read_to_string(dir.join("events.log.1")).unwrap();
    let second = fs::read_to_string(&log).unwrap();
    assert_eq!(first.lines().count() + second.lines().count(), 160, "every line is in one of the two logs");
}
