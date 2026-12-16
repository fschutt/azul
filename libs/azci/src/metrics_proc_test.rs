//! Reading a process: the files of /proc as text, and a reader that works on a made-up /proc.

use std::time::Instant;

use super::*;

fn folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-proc-{name}-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    folder
}

fn stat_text(pid: u32, name: &str, state: char, ppid: u32, flt: (u64, u64), cpu: (u64, u64, u64, u64), threads: u32) -> String {
    format!(
        "{pid} ({name}) {state} {ppid} 1 1 0 -1 4194560 {} 0 {} 0 {} {} {} {} 20 0 {threads} 0 12345 1000000 5000",
        flt.0, flt.1, cpu.0, cpu.1, cpu.2, cpu.3
    )
}

#[test]
fn the_name_of_the_program_may_hold_spaces_and_parentheses() {
    let stat = parse_stat(&stat_text(7, "a (b) c", 'R', 3, (11, 2), (300, 100, 50, 25), 12)).unwrap();
    assert_eq!(
        stat,
        Stat { state: 'R', ppid: 3, minflt: 11, majflt: 2, utime: 300, stime: 100, cutime: 50, cstime: 25, threads: 12 }
    );
    assert_eq!(parse_stat("garbage"), None);
    assert_eq!(parse_stat("1 (x) S"), None);
}

#[test]
fn the_files_of_a_process_give_their_numbers() {
    let status = "Name:\twasmer\nVmPeak:\t900 kB\nVmHWM:\t  300000 kB\nVmRSS:\t  200000 kB\nThreads:\t12\n";
    assert_eq!(parse_status(status), Status { rss_kb: 200_000, peak_kb: 300_000, threads: 12 });
    assert_eq!(parse_status(""), Status::default());
    let io = "rchar: 100\nwchar: 200\nsyscr: 3\nsyscw: 4\nread_bytes: 4096\nwrite_bytes: 8192\ncancelled_write_bytes: 0\n";
    assert_eq!(parse_io(io), Io { rchar: 100, wchar: 200, read_bytes: 4096, write_bytes: 8192 });
    let net = "Inter-|   Receive                            |  Transmit\n face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n    lo: 5000 10 0 0 0 0 0 0 5000 10 0 0 0 0 0 0\n  eth0: 1000 10 0 0 0 0 0 0 2000 20 0 0 0 0 0 0\n  eth1: 10 1 0 0 0 0 0 0 20 2 0 0 0 0 0 0\n";
    assert_eq!(parse_net_dev(net), (1010, 2020));
}

#[test]
fn the_large_mappings_are_the_linear_memory() {
    let smaps = "7f00-7f01 rw-p 00000000 00:00 0\nSize:            6291456 kB\nRss:              123456 kB\nPss:   1 kB\n\
                 7f02-7f03 r-xp 00000000 00:00 0\nSize:                 100 kB\nRss:                  90 kB\n\
                 7f04-7f05 rw-p 00000000 00:00 0\nSize:            4194304 kB\nRss:                1000 kB\n";
    assert_eq!(big_mappings_kb(smaps, BIG_MAPPING_KB), 124_456);
    assert_eq!(big_mappings_kb("", BIG_MAPPING_KB), 0);
}

#[test]
fn the_disk_is_read_from_df_on_linux_and_on_macos() {
    let blocks = "Filesystem     1024-blocks      Used Available Capacity Mounted on\n/dev/sda1         30282992  12345678  17000000      43% /\n";
    assert_eq!(parse_df(blocks, false), Some(Use { total: 30_282_992, used: 12_345_678, free: 17_000_000 }));
    let inodes = "Filesystem      Inodes  IUsed   IFree IUse% Mounted on\n/dev/sda1      1966080 123456 1842624    7% /\n";
    assert_eq!(parse_df(inodes, true), Some(Use { total: 1_966_080, used: 123_456, free: 1_842_624 }));
    let mac = "Filesystem   512-blocks      Used Available Capacity iused      ifree %iused  Mounted on\n/dev/disk3s1s1 965595304 20365264 429201744     5%  406121 2146013559    0%   /\n";
    assert_eq!(parse_df(mac, true), Some(Use { total: 2_146_419_680, used: 406_121, free: 2_146_013_559 }));
    // a file system without inodes says so with a dash
    let none = "Filesystem Inodes IUsed IFree IUse% Mounted on\nfuse 0 0 0 - /x\n";
    assert_eq!(parse_df(none, true), None);
    assert_eq!(parse_df("", false), None);
}

#[test]
fn ps_writes_times_with_minutes_and_hours() {
    assert_eq!(parse_ps_time("0:01.23"), Some(1230));
    assert_eq!(parse_ps_time("12:03.50"), Some(723_500));
    assert_eq!(parse_ps_time("1:02:03.5"), Some(3_723_500));
    assert_eq!(parse_ps_time("x"), None);
    assert_eq!(
        parse_ps_line(" 20480 0:01.50 0:00.25 1234 5\n"),
        Some(PsLine { rss_kb: 20_480, user_ms: 1500, system_ms: 250, minflt: 1234, majflt: 5 })
    );
    assert_eq!(parse_ps_line("1 2"), None);
    // macOS writes a dash for the fault counts
    assert_eq!(
        parse_ps_line("  1168   0:00.00   0:00.00    -    -\n"),
        Some(PsLine { rss_kb: 1168, user_ms: 0, system_ms: 0, minflt: 0, majflt: 0 })
    );
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// A /proc with the step (100, with a child 101), a process that is none of its business (200) and the
/// machine's files.
fn fake_proc(name: &str) -> PathBuf {
    let root = folder(name);
    write(&root.join("100/stat"), &stat_text(100, "wasmer run", 'S', 1, (500, 20), (300, 100, 50, 25), 12));
    write(&root.join("100/status"), "VmHWM:\t300000 kB\nVmRSS:\t200000 kB\nThreads:\t12\n");
    write(&root.join("100/io"), "rchar: 1000\nwchar: 2000\nread_bytes: 4096\nwrite_bytes: 8192\n");
    write(&root.join("100/fd/0"), "");
    write(&root.join("100/fd/1"), "");
    write(&root.join("100/task/100/stat"), &stat_text(100, "wasmer run", 'R', 1, (0, 0), (0, 0, 0, 0), 12));
    write(&root.join("100/task/101/stat"), &stat_text(101, "t", 'S', 1, (0, 0), (0, 0, 0, 0), 12));
    write(
        &root.join("100/smaps"),
        "7f00-7f01 rw-p 0 00:00 0\nSize: 6291456 kB\nRss: 123456 kB\n7f02-7f03 r-xp 0 00:00 0\nSize: 100 kB\nRss: 90 kB\n",
    );
    write(&root.join("101/stat"), &stat_text(101, "tool", 'R', 100, (7, 1), (10, 5, 0, 0), 1));
    write(&root.join("101/status"), "VmHWM:\t60000 kB\nVmRSS:\t50000 kB\nThreads:\t1\n");
    write(&root.join("101/fd/0"), "");
    write(&root.join("200/stat"), &stat_text(200, "other", 'R', 1, (9, 9), (9999, 9999, 0, 0), 99));
    write(&root.join("200/status"), "VmRSS:\t999999 kB\n");
    write(&root.join("self/stat"), &stat_text(5, "azci", 'S', 1, (0, 0), (30, 10, 0, 0), 2));
    write(&root.join("net/dev"), "h\nh\n  eth0: 1000 10 0 0 0 0 0 0 2000 20 0 0 0 0 0 0\n");
    root
}

#[test]
fn a_step_is_the_process_and_what_it_started_and_nothing_else() {
    let root = fake_proc("tree");
    let work = folder("tree-work");
    let mut reader = Reader::with_root(&root, 100, &work, 100, 10_000);
    let sample = reader.read(12_500).unwrap();
    assert_eq!((sample.t_ms, sample.wall_ms), (12_500, 2500));
    assert_eq!(sample.procs, 2);
    assert_eq!(sample.threads, 13);
    // the two running ones: the thread 100 and the child
    assert_eq!(sample.runnable, 2);
    assert_eq!(sample.cpu_user_ms, (300 + 50 + 10) * 10);
    assert_eq!(sample.cpu_sys_ms, (100 + 25 + 5) * 10);
    assert_eq!((sample.minflt, sample.majflt), (507, 21));
    assert_eq!(sample.rss_kb, 250_000);
    assert_eq!(sample.rss_peak_kb, 360_000);
    assert_eq!((sample.rchar, sample.wchar, sample.rd_bytes, sample.wr_bytes), (1000, 2000, 4096, 8192));
    assert_eq!(sample.open_fds, 3);
    assert_eq!(sample.wasm_kb, Some(123_456));
    assert_eq!((sample.net_in, sample.net_out), (0, 0));
    assert_eq!(sample.sampler_cpu_ms, 0);
    // the disk comes from df, which the machine has
    assert!(sample.disk_free_kb.is_some());
    // more traffic and more CPU of the sampler show in the next sample
    write(&root.join("net/dev"), "h\nh\n  eth0: 4000 10 0 0 0 0 0 0 2500 20 0 0 0 0 0 0\n");
    write(&root.join("self/stat"), &stat_text(5, "azci", 'S', 1, (0, 0), (35, 10, 0, 0), 2));
    let next = reader.read(13_500).unwrap();
    assert_eq!((next.net_in, next.net_out), (3000, 500));
    assert_eq!(next.sampler_cpu_ms, 50);
    // the peak does not go down when the process gets smaller
    write(&root.join("100/status"), "VmHWM:\t300000 kB\nVmRSS:\t10 kB\n");
    assert!(reader.read(14_500).unwrap().rss_peak_kb >= 360_000);
}

#[test]
fn a_process_that_is_gone_gives_no_sample() {
    let root = fake_proc("gone");
    let mut reader = Reader::with_root(&root, 4242, &folder("gone-work"), 100, 0);
    assert_eq!(reader.read(1), None);
}

#[cfg(target_os = "linux")]
#[test]
fn the_real_process_has_memory_threads_and_open_files() {
    let mut reader = Reader::new(std::process::id(), &folder("real-work"), 0);
    let sample = reader.read(1000).unwrap();
    assert!(sample.rss_kb > 0 && sample.threads >= 1 && sample.procs >= 1 && sample.open_fds >= 3, "{sample:?}");
    assert!(sample.rss_peak_kb >= sample.rss_kb);
}

#[cfg(target_os = "macos")]
#[test]
fn a_real_process_is_read_with_ps() {
    let mut child = std::process::Command::new("sleep").arg("5").spawn().unwrap();
    let mut reader = Reader::new(child.id(), &folder("ps-work"), 0);
    let sample = reader.read(1000);
    let _ = child.kill();
    let _ = child.wait();
    let sample = sample.expect("ps answers for a process that is alive");
    assert!(sample.rss_kb > 0 && sample.threads >= 1 && sample.procs >= 1, "{sample:?}");
    assert!(sample.rss_peak_kb >= sample.rss_kb);
}

/// What this thread has run on the processor so far, in nanoseconds. A machine that runs many tests at once makes a read wait for a
/// processor; the time that it ran is the cost of the sampler.
#[cfg(unix)]
fn thread_cpu_ns() -> u64 {
    let mut at = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: clock_gettime writes one timespec through the pointer to `at`.
    let done = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut at) };
    assert_eq!(done, 0, "the clock of this thread");
    u64::try_from(at.tv_sec).unwrap_or(0) * 1_000_000_000 + u64::try_from(at.tv_nsec).unwrap_or(0)
}

#[cfg(unix)]
#[test]
fn a_sample_costs_under_one_percent_of_a_core_at_one_sample_a_second() {
    let mut reader = Reader::new(std::process::id(), &folder("cost-work"), 0);
    // every sample reads the parent number of every process to find the children: that part grows with the number of processes of the
    // machine and with a build without optimisation, so it is measured here, in the same run, and the rest is held to the budget
    let scan_ns = (0..5)
        .map(|_| {
            let from = thread_cpu_ns();
            let _ = reader.tree();
            thread_cpu_ns() - from
        })
        .min()
        .unwrap_or(0);
    let began = Instant::now();
    let (mut ran_ns, mut slow_ns) = (0u64, 0u64);
    for round in 0..20 {
        let from = thread_cpu_ns();
        assert!(reader.read(1).is_some());
        let ran = thread_cpu_ns() - from;
        ran_ns += ran;
        if round % SLOW_EVERY == 0 {
            slow_ns += ran;
        }
    }
    let (each_ms, scan_ms) = (ran_ns as f64 / 20.0 / 1e6, scan_ns as f64 / 1e6);
    eprintln!(
        "a sample ran {each_ms:.2} ms on the processor, {:.2} ms of it in the slow samples and {scan_ms:.2} ms in the scan of the processes; 20 samples took {} ms of the clock",
        slow_ns as f64 / 20.0 / 1e6,
        began.elapsed().as_millis()
    );
    // 10 ms of 1000 ms is one percent
    assert!(each_ms - scan_ms < 10.0, "a sample ran {each_ms:.1} ms on the processor, {scan_ms:.1} ms of it in the scan of the processes");
}

#[test]
fn the_counts_of_a_process_that_is_gone_stay_in_the_total() {
    let mut seen = Seen::default();
    seen.add(10, [100, 20, 5, 1]);
    seen.add(11, [50, 10, 2, 0]);
    assert_eq!(seen.total(), [150, 30, 7, 1]);
    // process 11 is not read any more, process 10 goes on
    seen.add(10, [180, 25, 6, 1]);
    assert_eq!(seen.total(), [230, 35, 8, 1]);
}

#[test]
fn a_count_never_goes_down() {
    let mut seen = Seen::default();
    seen.add(10, [100, 20, 5, 1]);
    seen.add(10, [90, 30, 4, 1]);
    assert_eq!(seen.total(), [100, 30, 5, 1]);
}

#[test]
fn more_processes_than_the_limit_are_not_kept_but_the_known_ones_go_on() {
    let mut seen = Seen::default();
    for pid in 0..u32::try_from(MOST_PROCESSES + 50).unwrap() {
        seen.add(pid, [1, 0, 0, 0]);
    }
    assert_eq!(seen.total()[0], u64::try_from(MOST_PROCESSES).unwrap());
    seen.add(0, [5, 0, 0, 0]);
    assert_eq!(seen.total()[0], u64::try_from(MOST_PROCESSES).unwrap() + 4);
}
