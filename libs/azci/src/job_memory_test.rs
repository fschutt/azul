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
    let limit = |job, machine| limit_mb(job, machine, 16_384).unwrap();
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
    // a word that is no limit stops the job instead of running it without one
    assert!(limit_mb(Some("lots"), None, 16_384).unwrap_err().contains("AZCI_MEMORY=lots"));
    assert!(limit_mb(None, Some("lots"), 16_384).unwrap_err().contains("AZCI_JOB_MEMORY=lots"));
}

#[test]
fn a_module_that_is_mapped_from_a_file_is_not_counted() {
    let status = "Name:\twasmer\nVmRSS:\t  900000 kB\nRssAnon:\t  200000 kB\nRssFile:\t  650000 kB\nRssShmem:\t   50000 kB\nVmSwap:\t    1000 kB\n";
    assert_eq!(held_kb(status), 251_000);
    assert_eq!(held_kb("Name:\tkthread\n"), 0);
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
