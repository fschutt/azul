use super::*;

#[test]
fn the_memory_is_read_from_the_words_of_the_system() {
    let text = "MemTotal:       16352256 kB\nMemFree:  1 kB\nMemAvailable:    2097152 kB\n";
    assert_eq!((field(text, "MemTotal"), field(text, "MemAvailable"), field(text, "Mem")), (Some(15_969), Some(2048), None));
    assert_eq!(held("anon 1073741824\nfile 900000000\nkernel 0\nshmem 0\nanon_thp 5000000000\n"), 1024, "the files of the system do not count");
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
    let mut child = std::process::Command::new("sleep").arg("30").spawn().unwrap();
    ends_first(child.id());
    let mark = fs::read_to_string(format!("/proc/{}/oom_score_adj", child.id())).unwrap();
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(mark.trim(), "1000");
    assert!(free_mib().unwrap() <= total_mib().unwrap());
}
