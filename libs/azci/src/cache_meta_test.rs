//! The rows of the compile cache: days, the file of a day, the numbers read from rows (median, p90, saved time), the expected
//! compile time of a Cargo.lock, the summary line, and what may leave a machine.

use super::*;
use crate::scratch::Scratch;

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-meta-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder)
}

const DAY_2026_12_16: u64 = 1_797_422_400;

fn meta(cpu: &str, registry: bool) -> Meta {
    Meta {
        profile: "opt-level=0,debug-assertions=on,lto=-,panic=-".to_string(),
        target_cpu: String::new(),
        edition: "2021".to_string(),
        in_files: 4,
        in_bytes: 4096,
        cores: 8,
        memory: "8-16 GiB".to_string(),
        cpu: cpu.to_string(),
        registry,
    }
}

fn compile(name: &str, version: &str, ms: u64, cpu: &str, at_s: u64) -> Row {
    Row {
        event: Event::Compile,
        at_s,
        crate_name: name.to_string(),
        version: version.to_string(),
        key: format!("33-{name}{version}{ms}{cpu}{at_s}"),
        kept: true,
        compile_ms: ms,
        hit_ms: 0,
        from: "local".to_string(),
        out_bytes: 1000,
        stderr_bytes: 10,
        rustc: "rustc 1.100.1 (abc 2026-12-01)".to_string(),
        target: "x86_64-unknown-linux-gnu".to_string(),
        azci: "0.1.0".to_string(),
        meta: meta(cpu, true),
    }
}

fn hit(name: &str, version: &str, compile_ms: u64, hit_ms: u64, from: &str, at_s: u64) -> Row {
    Row { event: Event::Hit, compile_ms, hit_ms, from: from.to_string(), ..compile(name, version, compile_ms, "x86-64-v3", at_s) }
}

#[test]
fn a_day_is_written_as_utc_and_the_leap_days_are_right() {
    assert_eq!(day_of(0), "1970-01-01");
    assert_eq!(day_of(951_825_600), "2000-02-29");
    assert_eq!(day_of(1_709_208_000), "2024-02-29");
    assert_eq!(day_of(DAY_2026_12_16), "2026-12-16");
    assert_eq!(day_of(1_798_718_400), "2026-12-31");
    assert_eq!(day_of(4_107_585_600), "2100-03-01");
    assert_eq!(day_of(DAY_2026_12_16 + 12 * 3600), "2026-12-17");
}

#[test]
fn a_row_is_json_that_reads_back_and_holds_no_place_or_name_of_a_machine() {
    let row = compile("serde", "1.0.200", 4100, "x86-64-v3", DAY_2026_12_16);
    let text = row.to_json();
    assert_eq!(Row::parse(&text), Some(row.clone()));
    assert!(text.len() < MOST_ROW_BYTES);
    for word in ["/home", "/Users", "\\\\", "host", "user"] {
        assert!(!text.contains(word), "{word} in {text}");
    }
    // a row too long for one atomic write is cut to its key
    let mut long = row;
    long.rustc = "x".repeat(10_000);
    long.target = "y".repeat(10_000);
    assert!(long.to_json().len() < MOST_ROW_BYTES);
    // a line that is no row is left out, not an error
    assert_eq!(Row::parse("not json"), None);
    assert_eq!(Row::parse("{\"event\":\"other\"}"), None);
}

#[test]
fn rows_go_to_the_file_of_their_day_in_the_folder_of_their_namespace_and_old_files_go() {
    let dir = folder("log");
    let log = MetaLog::open(&dir, "pool");
    assert!(log.append(&compile("a", "1.0.0", 100, "x86-64-v3", DAY_2026_12_16)).unwrap());
    assert!(log.append(&hit("a", "1.0.0", 100, 40, "local", DAY_2026_12_16 + 5)).unwrap());
    assert!(log.append(&compile("b", "2.0.0", 200, "x86-64-v3", DAY_2026_12_16 + 86_400)).unwrap());
    let file = dir.join(format!("v{}", crate::cache::FORMAT)).join("meta").join("pool").join("2026-12-16.jsonl");
    assert_eq!(fs::read_to_string(&file).unwrap().lines().count(), 2);
    assert_eq!(log.read(DAY_2026_12_16 + 86_400).len(), 3);
    // a namespace of its own, and a name that would leave the folder is another folder
    let other = MetaLog::open(&dir, "team");
    assert_eq!(other.read(DAY_2026_12_16).len(), 0);
    let escaped = MetaLog::open(&dir, "../../etc");
    escaped.append(&compile("c", "1.0.0", 1, "x", DAY_2026_12_16)).unwrap();
    assert!(dir.join(format!("v{}", crate::cache::FORMAT)).join("meta").join("other").is_dir());
    // after the days that are kept, the file is not read and `prune` deletes it
    let late = DAY_2026_12_16 + (KEEP_DAYS + 2) * 86_400;
    assert_eq!(log.read(late).len(), 0);
    assert_eq!(log.prune(late), 2);
    assert!(!file.exists());
}

#[test]
fn the_median_and_the_p90_are_by_nearest_rank_and_by_class() {
    let ten: Vec<u64> = (1..=10).collect();
    assert_eq!((rank(&ten, 50), rank(&ten, 90)), (Some(5), Some(9)));
    assert_eq!((rank(&[7], 50), rank(&[7], 90)), (Some(7), Some(7)));
    assert_eq!(rank(&[], 50), None);
    let rows: Vec<Row> = [
        ("x86-64-v3", 1000),
        ("x86-64-v3", 3000),
        ("x86-64-v3", 2000),
        ("armv8-neon", 5000),
    ]
    .iter()
    .enumerate()
    .map(|(i, (cpu, ms))| compile("serde", "1.0.200", *ms, cpu, DAY_2026_12_16 + i as u64))
    .collect();
    let stats = aggregate(&rows, &[]);
    let serde = &stats[&("serde".to_string(), "1.0.200".to_string())];
    assert_eq!(serde.samples(), 4);
    assert_eq!(serde.median(Some("x86-64-v3")), Some(2000));
    assert_eq!(serde.p90(Some("x86-64-v3")), Some(3000));
    assert_eq!(serde.median(Some("armv8-neon")), Some(5000));
    assert_eq!(serde.median(Some("riscv")), None);
}

#[test]
fn a_compile_that_ran_because_the_fetch_was_slower_is_counted_and_named_in_the_summary() {
    let slow = Row { from: "slow".to_string(), ..compile("serde", "1.0.200", 4000, "x86-64-v3", DAY_2026_12_16) };
    let rows = vec![slow, compile("syn", "2.0.0", 900, "x86-64-v3", DAY_2026_12_16 + 1)];
    let summary = summarize(&rows, 0);
    assert_eq!((summary.compiled, summary.slow_fetches), (2, 1));
    let line = summary_line(&summary).unwrap();
    assert!(line.contains("2 crates compiled, 1 skipped, slower to fetch than to compile, 0.0 s saved"), "{line}");
    let none = summarize(&rows[1..], 0);
    assert!(!summary_line(&none).unwrap().contains("skipped"));
}

#[test]
fn hits_count_and_the_saved_time_is_the_compile_time_of_the_entry_minus_the_time_of_the_hit() {
    let rows = vec![
        compile("serde", "1.0.200", 4000, "x86-64-v3", DAY_2026_12_16),
        hit("serde", "1.0.200", 4000, 50, "local", DAY_2026_12_16 + 1),
        hit("serde", "1.0.200", 4000, 4100, "pool", DAY_2026_12_16 + 2),
    ];
    let stats = aggregate(&rows, &[]);
    let serde = &stats[&("serde".to_string(), "1.0.200".to_string())];
    assert_eq!(serde.hits, 2);
    // a hit that took longer than the compile saved a negative time: it is counted as it was measured
    assert_eq!(serde.saved_ms, 3950 - 100);
    let line = summary_line(&summarize(&rows, 0)).unwrap();
    assert!(line.contains("2 hits (of them 1 from cache.azlin.io, 0 from nodes of this network), 1 crates compiled, 3.9 s saved"), "{line}");
    // only the rows since the build began
    let none = summarize(&rows, DAY_2026_12_16 + 100);
    assert_eq!(summary_line(&none), None);
}

#[test]
fn an_entry_is_a_sample_unless_its_compile_has_a_row() {
    let make = |key: &str, ms: u64, cpu: &str| Entry {
        key: key.to_string(),
        crate_name: "tokio".to_string(),
        version: "1.40.0".to_string(),
        target: "x86_64-unknown-linux-gnu".to_string(),
        toolchain: String::new(),
        meta: meta(cpu, true),
        signer: None,
        scope: "pool".to_string(),
        producer: crate::cache::Producer {
            azci: "0.1.0".to_string(),
            rustc: "rustc".to_string(),
            os: "linux".to_string(),
            arch: "x86_64".to_string(),
            node: String::new(),
            at_s: 1,
        },
        outputs: Vec::new(),
        stderr: String::new(),
        compile_ms: ms,
        verified: 0,
        bad: false,
        ecosystem: crate::cache::RUST.to_string(),
        action: String::new(),
        lane: String::new(),
    };
    let mine = compile("tokio", "1.40.0", 9000, "x86-64-v3", DAY_2026_12_16);
    // one entry is the compile the row tells of, one came from the pool
    let entries = vec![make(&mine.key, 9000, "x86-64-v3"), make("33-from-the-pool", 12_000, "x86-64-v2")];
    let stats = aggregate(&[mine], &entries);
    let tokio = &stats[&("tokio".to_string(), "1.40.0".to_string())];
    assert_eq!(tokio.samples(), 2);
    assert_eq!(tokio.median(Some("x86-64-v2")), Some(12_000));
}

#[test]
fn the_expected_compile_time_of_a_lock_is_measured_or_says_no_sample_yet() {
    let lock = "version = 3\n\n[[package]]\nname = \"serde\"\nversion = \"1.0.200\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n\n\
                [[package]]\nname = \"tokio\"\nversion = \"1.40.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n\n\
                [[package]]\nname = \"mine\"\nversion = \"0.1.0\"\n";
    let packages = lock_packages(lock).unwrap();
    assert_eq!(packages.len(), 3);
    assert!(lock_packages("not = [toml").is_err());
    // no compile measured yet
    let empty = expected_compile(&packages, &BTreeMap::new(), "x86-64-v3");
    assert_eq!((empty.packages, empty.measured, empty.unknown), (3, 0, 3));
    assert_eq!(expected_text(&empty, "x86-64-v3"), "expected compile time of 3 crates: no sample yet");
    let rows = vec![
        compile("serde", "1.0.200", 4000, "x86-64-v3", DAY_2026_12_16),
        compile("serde", "1.0.200", 6000, "x86-64-v3", DAY_2026_12_16 + 1),
        compile("tokio", "1.40.0", 9000, "armv8-neon", DAY_2026_12_16 + 2),
        // another version of the crate does not stand in for this one
        compile("tokio", "1.39.0", 1, "x86-64-v3", DAY_2026_12_16 + 3),
    ];
    let found = expected_compile(&packages, &aggregate(&rows, &[]), "x86-64-v3");
    // serde: the median of its class; tokio: no sample in this class, so the nearest class is used; `mine`: none
    assert_eq!((found.measured, found.samples, found.unknown, found.total_ms), (2, 3, 1, 4000 + 9000));
    let text = expected_text(&found, "x86-64-v3");
    assert!(text.contains("13.0 s (measured, 3 samples for 2 crates on x86-64-v3 or the nearest class); 1 crates have no sample yet"), "{text}");
    assert!(text.contains("slowest: tokio 1.40.0 9.0 s (1 samples), serde 1.0.200 4.0 s (2 samples)"), "{text}");
    let json = found.to_json("x86-64-v3");
    assert_eq!(json["source"], "measured");
    assert_eq!(json["total_ms"], 13_000);
}

#[test]
fn a_small_compile_that_was_not_kept_is_still_a_sample() {
    let mut small = compile("itoa", "1.0.0", 7, "x86-64-v3", DAY_2026_12_16);
    small.kept = false;
    let found = expected_compile(&[("itoa".to_string(), "1.0.0".to_string())], &aggregate(&[small], &[]), "x86-64-v3");
    assert_eq!((found.measured, found.total_ms), (1, 7));
}

#[test]
fn only_a_crate_of_crates_io_may_leave_the_machine() {
    let cargo = Path::new("/home/u/.cargo");
    assert!(registry_source(Path::new("/home/u/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/serde-1.0.200/src/lib.rs"), cargo));
    assert!(registry_source(Path::new("/home/u/.cargo/registry/src/github.com-1ecc6299db9ec823/serde-1.0.0/src/lib.rs"), cargo));
    // another registry, a git checkout, a path crate, a workspace member
    assert!(!registry_source(Path::new("/home/u/.cargo/registry/src/index.example.com-0123456789abcdef/x-1.0.0/src/lib.rs"), cargo));
    assert!(!registry_source(Path::new("/home/u/.cargo/git/checkouts/azul-abc/def/src/lib.rs"), cargo));
    assert!(!registry_source(Path::new("/work/mine/src/lib.rs"), cargo));
    assert!(!registry_source(Path::new("/home/other/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/x/src/lib.rs"), cargo));
    // the listing says it of a private crate, and a crate of crates.io has no such note
    let rows = vec![
        Row { meta: meta("x86-64-v3", false), ..compile("mine", "0.1.0", 2000, "x86-64-v3", DAY_2026_12_16) },
        compile("serde", "1.0.200", 1000, "x86-64-v3", DAY_2026_12_16),
    ];
    let lines = crate_lines(&aggregate(&rows, &[]), 10);
    assert!(lines[0].contains("mine 0.1.0") && lines[0].contains("[kept on this machine: private crate]"), "{lines:?}");
    assert!(!lines[1].contains("private"), "{lines:?}");
}

#[test]
fn the_listing_is_slowest_first_with_the_median_and_p90_of_each_class() {
    let rows = vec![
        compile("fast", "1.0.0", 100, "x86-64-v3", DAY_2026_12_16),
        compile("slow", "1.0.0", 9000, "x86-64-v3", DAY_2026_12_16),
        compile("slow", "1.0.0", 11_000, "x86-64-v3", DAY_2026_12_16 + 1),
    ];
    let stats = aggregate(&rows, &[]);
    let lines = crate_lines(&stats, 1);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0], "  slow 1.0.0: 2 samples (x86-64-v3 median 9.0 s p90 11.0 s); 0 hits, 0.0 s saved");
    let json = crates_json(&stats);
    assert_eq!(json[0]["crate"], "slow");
    assert_eq!(json[0]["by_cpu"]["x86-64-v3"]["median_ms"], 9000);
}

#[test]
fn the_flags_of_a_call_become_a_profile_an_explicit_cpu_and_an_edition() {
    let flags: Vec<(String, String)> = [("-C", "opt-level=3"), ("-C", "debug-assertions=off"), ("-C", "panic=abort"), ("-C", "target-cpu=znver3"), ("-C", "metadata=abc"), ("--edition", "2021")]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
    let (profile, cpu, edition) = profile_of(&flags);
    assert_eq!(profile, "opt-level=3,debug-assertions=off,lto=-,panic=abort");
    assert_eq!((cpu.as_str(), edition.as_str()), ("znver3", "2021"));
    assert_eq!(profile_of(&[]).0, "opt-level=-,debug-assertions=-,lto=-,panic=-");
}

#[test]
fn memory_is_a_bucket_and_never_the_exact_size() {
    assert_eq!(memory_class(None), "unknown");
    assert_eq!(memory_class(Some(2 << 30)), "under 4 GiB");
    assert_eq!(memory_class(Some(8 << 30)), "8-16 GiB");
    assert_eq!(memory_class(Some((15 << 30) + 12_345)), "8-16 GiB");
    assert_eq!(memory_class(Some(16 << 30)), "16-32 GiB");
    assert_eq!(memory_class(Some(512 << 30)), "64 GiB and more");
    let (cores, memory, cpu) = machine();
    assert!(cores >= 1 && !memory.is_empty() && !cpu.is_empty());
}
