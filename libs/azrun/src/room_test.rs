use super::*;

#[test]
fn the_memory_is_read_from_the_words_of_the_system() {
    let text = "MemTotal:       16352256 kB\nMemFree:  1 kB\nMemAvailable:    2097152 kB\n";
    assert_eq!((field(text, "MemTotal"), field(text, "MemAvailable"), field(text, "Mem")), (Some(15_969), Some(2048), None));
    assert_eq!(held("anon 1073741824\nfile 900000000\nkernel 0\nshmem 0\nanon_thp 5000000000\n"), 1024, "the files of the system do not count");
    assert_eq!(held("anon 1073741824\nkernel_stack 1048576\npagetables 2097152\nslab_unreclaimable 1048576\nslab 9000000000\n"), 1028, "an older kernel names the parts");
    assert_eq!((limit("max\n"), limit("2147483648\n")), (None, Some(2048)));
}

#[test]
fn the_lower_limit_of_a_group_counts() {
    let scratch = crate::testkit::Scratch::new("room");
    let write = |name: &str, text: &str| fs::write(scratch.path().join(name), text).unwrap();
    assert_eq!(limit_of(scratch.path()), None);
    write("memory.max", "2147483648\n");
    write("memory.high", "max\n");
    assert_eq!(limit_of(scratch.path()), Some(2048));
    write("memory.high", "1073741824\n");
    assert_eq!(limit_of(scratch.path()), Some(1024));
}

#[cfg(target_os = "linux")]
#[test]
fn a_process_can_be_marked_as_the_first_to_end() {
    let mut child = std::process::Command::new(azul_testroom::child()).args(["wait", "30000"]).spawn().unwrap();
    let mark = |mark: Mark| {
        ends_first(child.id(), mark).unwrap();
        fs::read_to_string(format!("/proc/{}/oom_score_adj", child.id())).unwrap()
    };
    let marks = (mark(Mark::OfAnApp), mark(Mark::OneOfSeveral));
    let ours = child_ends_first(child.id(), std::process::id(), Mark::OfAnApp);
    // What a host of sandboxes that somebody broke into would name: a process that it has not started, such as the runner.
    let theirs = child_ends_first(std::process::id(), child.id(), Mark::OneOfSeveral).unwrap_err();
    let _ = child.kill();
    let _ = child.wait();
    ours.unwrap();
    assert_eq!(theirs.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!((marks.0.trim(), marks.1.trim()), ("800", "1000"), "one of several ends before the only one of another app");
    assert!(free_mib().unwrap() <= total_mib().unwrap());
}

#[cfg(target_os = "linux")]
#[test]
fn a_process_with_a_name_that_is_no_text_is_seen_like_any_other() {
    use std::os::unix::{ffi::OsStrExt, process::CommandExt};
    let scratch = crate::testkit::Scratch::new("room-name");
    let program = scratch.path().join(std::ffi::OsStr::from_bytes(b"a\xff) S 1"));
    std::os::unix::fs::symlink(azul_testroom::child(), &program).unwrap();
    let mut child = std::process::Command::new(&program).arg0("child").args(["wait", "30000"]).spawn().unwrap();
    let name = || fs::read(format!("/proc/{}/comm", child.id())).unwrap();
    // `spawn` may return a moment before the system has set the name and counted the memory.
    let until = Instant::now() + Duration::from_secs(10);
    while (name() != b"a\xff) S 1\n" || crate::child::rss_kib(child.id()) == Some(0)) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    let name = name();
    let marked = child_ends_first(child.id(), std::process::id(), Mark::OneOfSeveral);
    let (started, memory) = (crate::leftover::started_at(child.id()), crate::child::rss_kib(child.id()));
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(name, b"a\xff) S 1\n", "the system took the name");
    marked.unwrap();
    assert!(started.is_some() && memory.is_some_and(|kib| kib > 0), "{started:?} {memory:?}");
}

#[test]
fn the_parent_of_a_process_is_read_behind_its_name() {
    assert_eq!(parent_of("4711 (sleep) S 4700 4711 4700 0"), Some(4700));
    assert_eq!(parent_of("4711 (a) S 1) S 4700 4711"), Some(4700), "a name that looks like the fields behind it");
    assert_eq!((parent_of("4711 (sleep"), parent_of("")), (None, None));
}

#[test]
fn the_idle_part_of_the_processors_is_the_one_since_the_last_look() {
    assert_eq!(ticks("cpu  10 0 20 60 5 1 2 2 7 7\ncpu0 1 1 1 1 1 1 1 1\n"), Some((65, 100)));
    assert_eq!((ticks("cpu  1 2 3\n"), ticks("")), (None, None));
    let (processors, start) = (Processors::default(), Instant::now());
    let at = |ms: u64| start + Duration::from_millis(ms);
    assert_eq!(processors.look(at(0), || Some((1_000, 5_000))), None, "one look says nothing");
    assert_eq!(processors.look(at(200), || unreachable!()), None, "too early for the next one");
    assert_eq!(processors.look(at(1_200), || Some((1_200, 5_400))), Some(500));
    assert_eq!(processors.look(at(1_400), || unreachable!()), Some(500));
    assert_eq!(processors.look(at(60_000), || Some((9_000, 99_000))), None, "the look of a minute ago says nothing about now");
    assert_eq!(processors.look(at(61_000), || None), None);
}

#[test]
fn a_process_more_than_processors_needs_an_eighth_of_them_and_half_a_one() {
    assert_eq!([is_idle_enough(125, 4), is_idle_enough(124, 4), is_idle_enough(125, 16), is_idle_enough(124, 16)], [true, false, true, false]);
    assert_eq!([is_idle_enough(250, 2), is_idle_enough(200, 2), is_idle_enough(500, 1), is_idle_enough(0, 8)], [true, false, true, false]);
}

/// A process that is called `a) S 1 2` counts no other fields.
#[test]
fn the_processor_time_and_the_memory_of_a_process_are_read_from_what_the_system_says() {
    let fields = "S 4700 4711 4700 0 -1 4194560 100 0 0 0 250 50 7 7 30 15 3 0 900";
    for name in ["azrun", "a) S 1 2"] {
        assert_eq!(spent_in(&format!("4711 ({name}) {fields}")), Some(Duration::from_secs(3)));
    }
    assert_eq!((spent_in("4711 (azrun) S 4700"), spent_in("")), (None, None));
    let status = "Name:\tazrun\nVmRSS:\t  900 kB\nVmData:\t  2048 kB\nThreads:\t3\n";
    assert_eq!(holds_in(status), Some(Holds { data_bytes: 2 << 20, threads: 3 }));
    assert_eq!(holds_in("Threads:\t3\n"), None, "a process that has ended has no memory");
}
