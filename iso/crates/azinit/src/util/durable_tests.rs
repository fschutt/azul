use super::*;

/// K3-11: a replace syncs the new file before its rename and the directory after it. Before RF3
/// `safe_fs::write_atomic` (about 47 callers: the control cache, the pins, the release floor,
/// node.toml's copies) never synced the directory, so a power cut could bring the old file back
/// after the node had acted on the new one.
#[test]
fn k3_11_a_replace_syncs_the_file_then_renames_then_syncs_the_directory() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("release-floor.json");
    std::fs::write(&p, b"old").unwrap();
    let f = DurableFile::new(&p);
    let ops = record(|| f.replace(b"new").unwrap());
    // the staging file's name is its own (pid and sequence): read it from the first step
    let tmp = ops
        .first()
        .and_then(|op| op.strip_prefix("create "))
        .map(PathBuf::from)
        .expect("a staging file was made");
    let name = tmp.file_name().unwrap().to_string_lossy().to_string();
    assert!(is_staging_of(&name, "release-floor.json"), "{name}");
    assert_eq!(
        ops,
        vec![
            format!("create {}", tmp.display()),
            format!("sync {}", tmp.display()),
            format!("rename {} -> {}", tmp.display(), p.display()),
            format!("sync dir {}", d.path().display()),
        ],
        "the order that survives a power cut"
    );
    assert_eq!(std::fs::read(&p).unwrap(), b"new");
    assert!(!tmp.exists(), "the staged file stayed");
}

/// Two replaces of one file at once (two tasks, two processes) each stage in a file of their
/// own. With one fixed `<name>.new` the second unlinked the first's file while it was written, and
/// the first renamed the second's half-written file into place and answered Ok; the second's
/// rename then failed. Every replace answers Ok here, and the file is one whole body.
#[test]
fn concurrent_replaces_of_one_file_never_tear_it() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("control-cache.json");
    let bodies: Vec<Vec<u8>> = (0u8..8).map(|i| vec![b'a' + i; 256 * 1024]).collect();
    DurableFile::new(&p).replace(&bodies[0]).unwrap();
    // a reader the whole time: every read is one whole body (a torn inode renamed into place by
    // the other writer's rename shows here, even when its own writer finishes it later)
    let done = Arc::new(AtomicBool::new(false));
    let reader = {
        let (p, done, bodies) = (p.clone(), done.clone(), bodies.clone());
        std::thread::spawn(move || {
            let mut reads = 0u64;
            let mut torn = Vec::new();
            while !done.load(Ordering::Relaxed) {
                let got = std::fs::read(&p).unwrap();
                if !bodies.iter().any(|b| *b == got) {
                    torn.push(got.len());
                }
                reads += 1;
            }
            (reads, torn)
        })
    };
    let threads: Vec<_> = bodies
        .iter()
        .cloned()
        .map(|body| {
            let p = p.clone();
            std::thread::spawn(move || {
                (0..20)
                    .map(|_| {
                        DurableFile::new(&p)
                            .replace(&body)
                            .map_err(|e| e.to_string())
                    })
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    for t in threads {
        for r in t.join().unwrap() {
            assert_eq!(r, Ok(()), "a replace failed under a concurrent one");
        }
    }
    done.store(true, Ordering::Relaxed);
    let (reads, torn) = reader.join().unwrap();
    assert!(reads > 0, "the reader never read: the check saw nothing");
    assert!(torn.is_empty(), "torn reads (their lengths): {torn:?}");
    let now = std::fs::read(&p).unwrap();
    assert!(
        bodies.iter().any(|b| *b == now),
        "the file is torn: {} bytes, not one whole body",
        now.len()
    );
    let left: Vec<String> = std::fs::read_dir(d.path())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| is_staging(n))
        .collect();
    assert!(left.is_empty(), "staging files stayed: {left:?}");
}

/// A copy is put in place as bytes are: staged, synced, renamed, the directory synced (the
/// snapshot kept at an install, a log segment moved to the disk, an index back from its copy).
#[test]
fn a_copy_is_replaced_whole_and_synced() {
    let d = tempfile::tempdir().unwrap();
    let from = d.path().join("incoming.db");
    std::fs::write(&from, b"snapshot bytes").unwrap();
    let to = d.path().join("snap-9.db");
    std::fs::write(&to, b"old").unwrap();
    let f = DurableFile::new(&to);
    let ops = record(|| f.replace_with_copy_of(&from).unwrap());
    assert_eq!(std::fs::read(&to).unwrap(), b"snapshot bytes");
    assert_eq!(ops.len(), 4, "{ops:?}");
    assert!(ops[1].starts_with("sync ") && ops[3] == format!("sync dir {}", d.path().display()));
    // a source that is not there changes nothing and leaves nothing
    assert!(f.replace_with_copy_of(&d.path().join("gone")).is_err());
    assert_eq!(std::fs::read(&to).unwrap(), b"snapshot bytes");
    let staged = std::fs::read_dir(d.path())
        .unwrap()
        .flatten()
        .any(|e| is_staging(&e.file_name().to_string_lossy()));
    assert!(!staged, "a staging file stayed");
}

/// The secret mode holds from the first byte: node.toml with the seed, the TLS key.
#[test]
fn a_secret_is_never_readable_by_others() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("tls").join("node-key.pem");
    DurableFile::secret(&p)
        .replace_creating_dirs(b"-----BEGIN PRIVATE KEY-----")
        .unwrap();
    let mode = std::fs::metadata(&p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}

/// A link planted at the file's name is replaced, never written through.
#[test]
fn a_replace_never_writes_through_a_planted_link() {
    let d = tempfile::tempdir().unwrap();
    let victim = d.path().join("victim");
    std::fs::write(&victim, "intact").unwrap();
    let p = d.path().join("control-cache.json");
    std::os::unix::fs::symlink(&victim, &p).unwrap();
    DurableFile::new(&p).replace(b"{}").unwrap();
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "intact");
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "{}");
    assert!(!std::fs::symlink_metadata(&p)
        .unwrap()
        .file_type()
        .is_symlink());
}

/// A removal syncs the directory too, so a removed marker does not come back after a power cut.
#[test]
fn a_remove_syncs_the_directory_and_a_missing_file_is_fine() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("EVACUATING");
    let f = DurableFile::new(&p);
    f.replace(b"").unwrap();
    let ops = record(|| f.remove().unwrap());
    assert_eq!(
        ops,
        vec![
            format!("remove {}", p.display()),
            format!("sync dir {}", d.path().display()),
        ]
    );
    assert!(!p.exists());
    f.remove().unwrap();
}

/// Whether `dir` holds a staging file (a replace left one behind).
fn staging_left(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .any(|e| is_staging(&e.file_name().to_string_lossy()))
}

/// K3-7: several targets change all or nothing. A target whose new file cannot be made (a full
/// ESP, one that does not take the write: the fault) leaves every target as it was and no staged
/// file behind.
#[test]
fn k3_7_replace_all_changes_nothing_when_one_target_cannot_be_staged() {
    let d = tempfile::tempdir().unwrap();
    let a = DurableFile::secret(d.path().join("esp0-node.toml"));
    let b = DurableFile::secret(d.path().join("esp1-node.toml"));
    std::fs::write(a.path(), b"old a").unwrap();
    std::fs::write(b.path(), b"old b").unwrap();
    fail_next_stage(b.path());
    let r = replace_all(&[(&a, b"new a".as_slice()), (&b, b"new b".as_slice())]);
    assert!(!stage_fault_waits(b.path()), "the fault never fired");
    let e = r.expect_err("b cannot be staged");
    assert_eq!(e.renamed, 0);
    assert_eq!(std::fs::read(a.path()).unwrap(), b"old a");
    assert_eq!(std::fs::read(b.path()).unwrap(), b"old b");
    assert!(!staging_left(d.path()), "a's staged file stayed");
    replace_all(&[(&a, b"new a".as_slice()), (&b, b"new b".as_slice())]).unwrap();
    assert_eq!(std::fs::read(a.path()).unwrap(), b"new a");
    assert_eq!(std::fs::read(b.path()).unwrap(), b"new b");
}

/// Only a failing rename can leave some targets replaced, and the error says how many, so the
/// caller can put the old bytes back (s3d::admin does).
#[test]
fn k3_7_a_failed_rename_says_how_many_targets_were_replaced() {
    let d = tempfile::tempdir().unwrap();
    let a = DurableFile::new(d.path().join("a"));
    let b = DurableFile::new(d.path().join("b"));
    std::fs::write(a.path(), b"old").unwrap();
    std::fs::write(b.path(), b"old").unwrap();
    // b's new file is made, but its rename fails
    fail_next_rename(b.path());
    let e = replace_all(&[(&a, b"new".as_slice()), (&b, b"new".as_slice())])
        .expect_err("b's rename fails");
    assert!(!rename_fault_waits(b.path()), "the fault never fired");
    assert_eq!(e.renamed, 1);
    assert_eq!(std::fs::read(a.path()).unwrap(), b"new");
    assert_eq!(std::fs::read(b.path()).unwrap(), b"old");
    assert!(!staging_left(d.path()), "a staged file stayed");
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct Fact {
    settled_epoch: Option<u64>,
    since: std::collections::BTreeMap<u32, i64>,
}

/// RF3 `Durable<T>`: what was set before a restart is there after it, written once per change.
#[test]
fn rf3_a_durable_fact_is_the_same_after_a_restart() {
    let d = tempfile::tempdir().unwrap();
    let file = || Some(DurableFile::new(d.path().join("fact.json")));
    let (fact, problem) = Durable::<Fact>::load(file(), 1 << 20);
    assert_eq!(problem, None, "a missing file is no problem");
    assert_eq!(fact.get(), Fact::default());
    let ((), saved) = fact.update(|f| {
        f.settled_epoch = Some(7);
        f.since.insert(3, 1_700_000_000);
    });
    saved.unwrap();
    // an update that changes nothing writes nothing
    let ops = record(|| {
        let ((), saved) = fact.update(|f| f.settled_epoch = Some(7));
        saved.unwrap();
    });
    assert!(ops.is_empty(), "{ops:?}");
    let before = fact.get();
    drop(fact);
    // the restart
    let (again, problem) = Durable::<Fact>::load(file(), 1 << 20);
    assert_eq!(problem, None);
    assert_eq!(again.get(), before);
    assert_eq!(again.get().settled_epoch, Some(7));
}

/// A damaged file loads as the default and says so: the caller tells the operator.
#[test]
fn a_damaged_durable_file_is_the_default_and_a_problem() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("fact.json");
    std::fs::write(&p, b"{torn").unwrap();
    let (fact, problem) = Durable::<Fact>::load(Some(DurableFile::new(&p)), 1 << 20);
    assert_eq!(fact.get(), Fact::default());
    assert!(problem.is_some_and(|w| w.contains("fact.json")));
}

/// What writes a file without [`DurableFile`] and is no file of state: each one counted, each
/// with its reason. A new raw write anywhere else fails the gate below, and so does one more here.
const NOT_STATE: [(&str, &str, usize, &str); 14] = [
    (
        "init/sys.rs",
        "fs::write(",
        2,
        "/proc/sys and /sys knobs: kernel settings, not files",
    ),
    (
        "s3d/offsite_seal.rs",
        "File::create(",
        2,
        "scratch: a snapshot sealed for upload or opened from the copy, streamed and synced, \
         checked by its BLAKE3 before use",
    ),
    (
        "s3d/offsite.rs",
        "File::create(",
        1,
        "scratch: a snapshot downloaded from the copy, streamed and synced, checked by its \
         BLAKE3 before it is installed",
    ),
    ("init/panic.rs", OPEN, 1, "/dev/kmsg, a device"),
    ("init/log.rs", OPEN, 2, "the console and /dev/kmsg, devices"),
    ("init/watchdog.rs", OPEN, 1, "/dev/watchdog, a device"),
    (
        "init/ring.rs",
        OPEN,
        2,
        "the boot log's segment, appended and synced by the ring (a log, not a replace)",
    ),
    (
        "s3d/burnin.rs",
        OPEN,
        1,
        "a burn-in's pattern file, written and read back to test the disk",
    ),
    (
        "s3d/meta/sm.rs",
        OPEN,
        2,
        "the snapshot Raft streams in, synced and quick-checked before its install renames it",
    ),
    (
        "s3d/store/faults.rs",
        OPEN,
        1,
        "the chaos fault layer cutting a file back to what was synced",
    ),
    (
        "s3d/store/volume.rs",
        OPEN,
        1,
        "the block store's volumes: data, appended and synced by their writer",
    ),
    (
        "s3d/store/shard/recover.rs",
        OPEN,
        1,
        "a shard volume opened again to sync it",
    ),
    (
        "s3d/store/shard/volume.rs",
        OPEN,
        4,
        "the shard volumes: data, appended and synced by the writer's batches",
    ),
    (
        "util/safe_fs.rs",
        OPEN,
        1,
        "create_new_file_mode, the new file DurableFile stages in",
    ),
];

/// A line that opens a file to write (`OpenOptions` with write, append or create).
const OPEN: &str = "open for writing";

/// What writes, copies, renames or creates a file around [`DurableFile`].
const RAW: [&str; 9] = [
    "write_atomic",
    "fs::write(",
    "fs::rename(",
    "fs::copy(",
    "File::create(",
    "File::create_new(",
    "safe_fs::create_new(",
    "fn rename_synced",
    "fn sync_dir",
];

/// Whether `line` opens a file to write.
fn opens_to_write(line: &str) -> bool {
    [
        ".write(true)",
        ".append(true)",
        ".create(true)",
        ".create_new(true)",
    ]
    .iter()
    .any(|o| line.contains(o))
}

/// The code of `src` without its test modules and without comment lines. A test module is a
/// `#[cfg(test)]` (or `#[cfg(all(test, ..))]`) `mod name {`, wherever it is in the file; it ends at
/// the `}` of its own indentation (rustfmt's layout), and the code after it is scanned again.
pub(crate) fn code_of(src: &str) -> Vec<(usize, String)> {
    let lines: Vec<&str> = src.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let t = lines[i].trim();
        if t.starts_with("#[cfg(") && t.contains("test") {
            let mut j = i + 1;
            while j < lines.len() && lines[j].trim().starts_with("#[") {
                j += 1;
            }
            let m = lines.get(j).copied().unwrap_or("");
            if m.trim().starts_with("mod ") && m.trim().ends_with('{') {
                let indent = m.len() - m.trim_start().len();
                let close = format!("{}}}", " ".repeat(indent));
                let mut k = j + 1;
                while k < lines.len() && lines[k].trim_end() != close {
                    k += 1;
                }
                i = k + 1;
                continue;
            }
        }
        if !t.starts_with("//") {
            out.push((i + 1, lines[i].to_string()));
        }
        i += 1;
    }
    out
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// The RF3 gate (ARCH27 Acceptance): no file of node state is written, copied, renamed, created
/// or opened to write in azinit except through [`DurableFile`] and [`rename_synced`] here. Test
/// files, test modules and the counted non-state sinks ([`NOT_STATE`]) aside, the bypass count is 0.
#[test]
fn no_state_file_is_written_outside_durable_file() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&root, &mut files);
    assert!(files.len() > 50, "the scan found the sources");
    let mut bypasses = Vec::new();
    let mut sinks: std::collections::BTreeMap<(String, &str), usize> = Default::default();
    for p in files {
        let rel = p
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        if rel == "util/durable.rs"
            || rel.starts_with("s3d/review27/")
            || name.ends_with("_tests.rs")
            || name == "tests.rs"
        {
            continue;
        }
        let src = std::fs::read_to_string(&p).unwrap();
        for (n, line) in code_of(&src) {
            let mut hits: Vec<&str> = RAW
                .iter()
                .copied()
                .filter(|pat| line.contains(pat))
                .collect();
            if opens_to_write(&line) {
                hits.push(OPEN);
            }
            for pat in hits {
                let sink = NOT_STATE
                    .iter()
                    .find(|(f, what, _, _)| *f == rel && *what == pat);
                match sink {
                    Some((f, what, _, _)) => *sinks.entry((f.to_string(), what)).or_default() += 1,
                    None => bypasses.push(format!("{rel}:{n}: {}", line.trim())),
                }
            }
        }
    }
    assert!(
        bypasses.is_empty(),
        "state written around DurableFile (use util::durable::DurableFile or rename_synced): {bypasses:#?}"
    );
    for (f, what, count, why) in NOT_STATE {
        assert_eq!(
            sinks.get(&(f.to_string(), what)).copied().unwrap_or(0),
            count,
            "{f}: {what} counted as a non-state sink ({why}); a new one needs its own reason"
        );
    }
}

/// The gate finds what it looks for: one planted line per forbidden API (std and tokio), each
/// counted in a module's code, also after a test module in the middle of a file; the same in a test
/// module does not count.
#[test]
fn the_gate_sees_a_raw_write_and_skips_test_modules() {
    let planted = [
        "    safe_fs::write_atomic(p, b)?;",
        "    std::fs::write(p, b)?;",
        "    tokio::fs::write(p, b).await?;",
        "    std::fs::rename(a, b)?;",
        "    tokio::fs::rename(a, b).await?;",
        "    std::fs::copy(a, b)?;",
        "    tokio::fs::copy(a, b).await?;",
        "    let f = std::fs::File::create(p)?;",
        "    let f = tokio::fs::File::create(p).await?;",
        "    let f = std::fs::File::create_new(p)?;",
        "    safe_fs::create_new(p, b)?;",
        "fn rename_synced(a: &Path, b: &Path) {}",
        "fn sync_dir(d: &Path) {}",
        "    OpenOptions::new().write(true).open(p)?;",
        "    OpenOptions::new().append(true).open(p)?;",
        "    OpenOptions::new().create(true).open(p)?;",
        "    OpenOptions::new().create_new(true).open(p)?;",
    ];
    let mut src = String::from("fn before() {\n");
    src.push_str("    let x = \"{\";\n}\n#[cfg(test)]\nmod tests {\n    fn t() {\n");
    for p in &planted {
        src.push_str(&format!("    {p}\n"));
    }
    src.push_str("    }\n}\nfn after() {\n");
    for p in &planted {
        src.push_str(&format!("{p}\n"));
    }
    src.push_str("}\n");
    let found: Vec<String> = code_of(&src)
        .into_iter()
        .filter(|(_, l)| RAW.iter().any(|p| l.contains(p)) || opens_to_write(l))
        .map(|(_, l)| l)
        .collect();
    assert_eq!(
        found,
        planted.iter().map(|p| p.to_string()).collect::<Vec<_>>(),
        "every forbidden line after the test module, none inside it"
    );
}

/// A request directory's reader (init's disk and SMART request loops) leaves a request that is
/// still being written alone: the name DurableFile stages under is the one `is_staging` knows, and
/// a request name is not one.
#[test]
fn a_staged_request_is_known_as_staging_and_a_request_is_not() {
    let staged = staging_path(Path::new("/run/azlin/disks/rescan")).unwrap();
    let name = staged.file_name().unwrap().to_string_lossy().to_string();
    assert!(
        is_staging(&name) && is_staging_of(&name, "rescan"),
        "{name}"
    );
    assert!(!is_staging_of(&name, "resc"), "{name}");
    // each replace stages in a file of its own
    assert_ne!(
        staging_path(Path::new("/run/azlin/disks/rescan")).unwrap(),
        staged
    );
    for request in [
        "rescan",
        "format-sdb",
        "health-azlin-data3",
        "selftest-long-azlin-data0",
    ] {
        assert!(!is_staging(request), "{request}");
    }
}

/// `Durable::update`'s failure path: the write fails, the change stays in memory and the error
/// is returned (the caller tells the operator), and a restart has the value last written.
#[test]
fn a_durable_update_whose_write_fails_returns_the_error_and_a_restart_has_the_old_value() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("fact.json");
    let (fact, _) = Durable::<Fact>::load(Some(DurableFile::new(&path)), 1 << 20);
    let ((), saved) = fact.update(|f| f.settled_epoch = Some(1));
    saved.unwrap();
    fail_next_rename(&path);
    let ((), saved) = fact.update(|f| f.settled_epoch = Some(2));
    assert!(!rename_fault_waits(&path), "the fault never fired");
    assert!(saved.is_err(), "a failed write answered Ok");
    assert_eq!(fact.get().settled_epoch, Some(2), "memory keeps the change");
    drop(fact);
    let (again, problem) = Durable::<Fact>::load(Some(DurableFile::new(&path)), 1 << 20);
    assert_eq!(problem, None);
    assert_eq!(
        again.get().settled_epoch,
        Some(1),
        "the restart has the value last written"
    );
    assert!(
        !staging_left(d.path()),
        "the failed write left its staging file"
    );
}
