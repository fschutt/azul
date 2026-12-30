//! How long the processor worked for a test, for the texts that are made to take long. A clock on the wall also counts the time in which
//! the other tests of a busy server had the processor.

/// What the processor did for this thread so far, in seconds. `None` where the system does not say it in a file (only Linux does).
fn so_far() -> Option<u64> {
    let stat = std::fs::read_to_string("/proc/thread-self/stat").ok()?;
    // the name of the program stands in brackets and can have spaces; user time and system time are the 12th and 13th number behind it
    let numbers: Vec<&str> = stat.rsplit(')').next()?.split_whitespace().collect();
    let ticks: u64 = numbers.get(11)?.parse::<u64>().ok()? + numbers.get(12)?.parse::<u64>().ok()?;
    // (Linux counts a hundred of them in a second for programs, whatever the processor)
    Some(ticks / 100)
}

/// Does `work` and refuses it when the processor needed `most` seconds or longer for it.
pub fn takes_less_than(most: u64, work: impl FnOnce()) {
    let before = so_far();
    work();
    if let (Some(before), Some(after)) = (before, so_far()) {
        assert!(after - before < most, "{} s of the processor without optimisation", after - before);
    }
}

#[test]
#[cfg(target_os = "linux")]
fn the_time_of_the_processor_is_counted() {
    let before = so_far().expect("Linux says it");
    let mut sum = 0_u64;
    while so_far().expect("Linux says it") == before {
        sum = std::hint::black_box((0..100_000).fold(sum, |sum: u64, n| sum.wrapping_add(n)));
    }
}
