use super::*;

#[test]
fn a_limit_is_a_number_with_a_unit() {
    for (text, mb) in [("8G", 8192), ("8gb", 8192), (" 512M ", 512), ("700", 700), ("0", 0), ("2 GiB", 2048)] {
        assert_eq!(parse(text), Some(mb), "{text}");
    }
    for text in ["", "G", "8T", "-1G", "1.5G", "99999999999999999999G", "18014398509481984G"] {
        assert_eq!(parse(text), None, "{text}");
    }
}

#[test]
fn the_default_is_4_gb_or_a_quarter_of_the_machine() {
    assert_eq!(default_mb(65_536), 4096);
    assert_eq!(default_mb(8192), 2048);
    assert_eq!(default_mb(512), 256);
    assert_eq!(default_mb(0), 4096);
}

#[test]
fn a_job_asks_for_its_own_limit_and_not_for_the_whole_machine() {
    let limit = |job: Option<&str>, machine| limit_mb(job.map(|text| parse(text).unwrap()), machine, 16_384).unwrap();
    assert_eq!(limit(None, None), Some(4096));
    assert_eq!(limit(Some("8G"), None), Some(8192));
    assert_eq!(limit(Some("1G"), None), Some(1024));
    // three quarters of the machine, also when it says "none"
    assert_eq!(limit(Some("64G"), None), Some(12_288));
    assert_eq!(limit(Some("0"), None), Some(12_288));
    // the owner of the machine decides otherwise
    assert_eq!(limit(None, Some("6G")), Some(6144));
    assert_eq!(limit(Some("64G"), Some("15G")), Some(15_360));
    assert_eq!(limit(None, Some("0")), None);
    assert_eq!(limit(Some("0"), Some("0")), None);
    assert_eq!(limit(Some("2G"), Some("0")), Some(2048));
    assert!(limit_mb(None, Some("lots"), 16_384).unwrap_err().contains("AZCI_JOB_MEMORY=lots"));
}

#[test]
fn a_job_names_its_memory_in_a_variable_and_a_word_that_is_no_number_stops_it() {
    let of = |texts: &[&str]| texts.iter().map(|text| ("AZCI_MEMORY".to_string(), text.to_string())).chain([("CI".to_string(), "true".to_string())]).collect::<Vec<_>>();
    assert_eq!((asked_in(&of(&[])), asked_in(&of(&["1G", "8G"]))), (Ok(None), Ok(Some(8192))));
    let mut variables = of(&["8G"]);
    assert_eq!((taken(&mut variables), variables.len()), (Ok(Some(8192)), 1));
    for bad in ["lots", "8G\nuse=https://example.org/x.webc"] {
        let why = asked_in(&of(&[bad])).unwrap_err();
        assert!(why.starts_with("AZCI_MEMORY=") && !why.contains('\n'), "{why}");
    }
}

#[test]
fn a_module_that_is_mapped_from_a_file_is_not_counted() {
    let status = "Name:\twasmer\nVmRSS:\t  900000 kB\nRssAnon:\t  200000 kB\nRssFile:\t  650000 kB\nRssShmem:\t   50000 kB\nVmSwap:\t    1000 kB\n";
    assert_eq!(held(status), Held { own_kb: 201_000, mapped_kb: 50_000 });
    assert_eq!(held("Name:\tkthread\n"), Held::default());
}

#[test]
fn a_file_in_memory_counts_once_whether_it_is_mapped_or_only_open() {
    let processes = Held { own_kb: 1000, mapped_kb: 50 };
    assert_eq!([0, 50, 70].map(|open| together_kb(processes, open)), [1050, 1050, 1070]);
}

/// Tells the test program that it is the process that holds a file in memory.
#[cfg(target_os = "linux")]
static HOLDS: &str = "AZCI_TEST_HOLDS_A_FILE_IN_MEMORY";

/// Writes 96 MB into a file in memory, maps nothing, and waits until its input ends.
#[cfg(target_os = "linux")]
#[test]
fn the_process_that_holds_a_file_in_memory() {
    use std::{io::Write, os::fd::FromRawFd};
    if std::env::var_os(HOLDS).is_none() {
        return;
    }
    // SAFETY: the name is a C string, and the new file belongs to nobody else.
    let mut file = unsafe { std::fs::File::from_raw_fd(libc::memfd_create(c"held".as_ptr(), libc::MFD_CLOEXEC)) };
    let piece = vec![1u8; 1 << 20];
    (0..96).for_each(|_| file.write_all(&piece).unwrap());
    // the same file under a second number
    let _second = file.try_clone().unwrap();
    println!("READY");
    std::io::stdin().read_line(&mut String::new()).unwrap();
}

/// A job could fill the machine that way: the limit looked at the mapped memory of its processes only.
#[cfg(target_os = "linux")]
#[test]
fn a_file_in_memory_that_nobody_has_mapped_counts_for_the_job() {
    use std::io::BufRead;
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["job_memory::tests::the_process_that_holds_a_file_in_memory", "--exact", "--nocapture", "--test-threads", "1"])
        .env(HOLDS, "x")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let ready = std::io::BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok).any(|line| line.contains("READY"));
    let used = used_mb(child.id());
    // its input ends with this
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success() && ready);
    // the program itself takes a few MB; a second count of the file would make 192
    assert!((96..180).contains(&used), "{used} MB");
}

#[test]
fn the_line_says_what_counts_and_how_to_get_more() {
    let line = sentence(4096);
    assert!(line.contains("more than 4 GB") && line.contains("outside /work") && line.contains("AZCI_MEMORY=8G"), "{line}");
    assert!(sentence(1500).contains("1500 MB"));
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn the_memory_of_a_process_and_of_its_children_is_seen() {
    let held = vec![1u8; 80 << 20];
    assert!(used_mb(std::process::id()) >= 80);
    assert_eq!(held.iter().map(|b| u64::from(*b)).sum::<u64>(), 80 << 20);
}
