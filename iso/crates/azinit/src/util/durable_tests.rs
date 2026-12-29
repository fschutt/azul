use super::*;
use azlin_proto::pins::gate::{self, Allow, Gate, Needle, Root};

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
                if !bodies.contains(&got) {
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
        bodies.contains(&now),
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

/// X-DELTA-NODE-INIT-2: the copy of a snapshot into place is minutes of work on a big meta.db, and
/// what waits for it (the start's budget) judges by progress: the copy calls `mark` after each
/// piece. A file of 70 MiB (sparse, with a head to compare) is two pieces, the second short; the
/// copy is whole; an empty file is no piece at all.
#[test]
fn x_delta_node_init_2_a_copy_marks_each_piece_it_copies() {
    use std::io::Read;
    let d = tempfile::tempdir().unwrap();
    let from = d.path().join("snap.db");
    std::fs::write(&from, b"head").unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&from)
        .unwrap()
        .set_len(70 << 20)
        .unwrap();
    let to = d.path().join("meta.db");
    let mut marks = 0u32;
    DurableFile::new(&to)
        .replace_with_copy_of_marking(&from, &mut || marks += 1)
        .unwrap();
    assert_eq!(marks, 2, "64 MiB, then the other 6 MiB");
    assert_eq!(std::fs::metadata(&to).unwrap().len(), 70 << 20);
    let mut head = [0u8; 4];
    std::fs::File::open(&to)
        .unwrap()
        .read_exact(&mut head)
        .unwrap();
    assert_eq!(&head, b"head");
    // nothing to copy: no piece, an empty file in place
    let empty = d.path().join("empty.db");
    std::fs::write(&empty, b"").unwrap();
    let mut none = 0u32;
    DurableFile::new(d.path().join("copy-of-empty.db"))
        .replace_with_copy_of_marking(&empty, &mut || none += 1)
        .unwrap();
    assert_eq!(none, 0);
    assert_eq!(
        std::fs::metadata(d.path().join("copy-of-empty.db"))
            .unwrap()
            .len(),
        0
    );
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

/// REVIEW28 B7-12: a rename that took effect and whose directory sync then failed (an ESP whose
/// FAT does not flush) left the file holding the NEW bytes, but `replace_all` counted it as not
/// replaced (`renamed: i`), so the caller's undo skipped it: node.toml kept the new admin hash on
/// one ESP and the old on the others, and the next boot refused AzCtl. The count includes it now,
/// and `rename_synced_reporting` says which of the two had happened.
#[test]
fn b7_12_a_rename_whose_directory_sync_failed_is_counted_as_replaced() {
    let da = tempfile::tempdir().unwrap();
    let db = tempfile::tempdir().unwrap();
    let a = DurableFile::new(da.path().join("node.toml"));
    let b = DurableFile::new(db.path().join("node.toml"));
    std::fs::write(a.path(), b"old").unwrap();
    std::fs::write(b.path(), b"old").unwrap();
    fail_next_dir_sync(da.path());
    let e = replace_all(&[(&a, b"new".as_slice()), (&b, b"new".as_slice())])
        .expect_err("the first directory does not sync");
    assert!(!dir_sync_fault_waits(da.path()), "the fault never fired");
    assert_eq!(
        std::fs::read(a.path()).unwrap(),
        b"new",
        "the rename happened"
    );
    assert_eq!(
        std::fs::read(b.path()).unwrap(),
        b"old",
        "the second was not touched"
    );
    assert_eq!(e.renamed, 1, "{e}: the first file holds the new bytes");
    assert!(!staging_left(da.path()) && !staging_left(db.path()));
    // the reporting form says it for one rename
    let from = da.path().join("x.new");
    std::fs::write(&from, b"x").unwrap();
    let to = da.path().join("x");
    fail_next_dir_sync(da.path());
    let f = rename_synced_reporting(&from, &to).expect_err("the directory does not sync");
    assert!(f.renamed && to.exists() && !from.exists());
    // a rename that failed says it did not happen
    let from = da.path().join("y.new");
    std::fs::write(&from, b"y").unwrap();
    let to = da.path().join("y");
    fail_next_rename(&to);
    let f = rename_synced_reporting(&from, &to).expect_err("the rename fails");
    assert!(!f.renamed && from.exists() && !to.exists());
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

/// Where the RF3 gate reads: every file azinit's build compiles, outside its tests.
const RF3_ROOTS: &[Root] = &[Root {
    dir: "iso/crates/azinit/src",
    min_files: 100,
}];

/// A line that opens a file to write (`OpenOptions` with write, append or create).
const OPEN: &str = "open for writing";

/// Where a raw write may stand: [`DurableFile`] and `rename_synced` themselves, and what writes a
/// file without them and is no file of state - each one counted, each with its reason. A new raw
/// write anywhere else fails the gate below, and so does one more (or one fewer) here.
const RF3_ALLOWS: &[Allow] = &[
    Allow::file(
        "iso/crates/azinit/src/util/durable.rs",
        "DurableFile, rename_synced and sync_dir themselves",
    ),
    Allow::exactly(
        "iso/crates/azinit/src/init/sys.rs",
        "fs::write(",
        2,
        "/proc/sys and /sys knobs: kernel settings, not files",
    ),
    Allow::exactly(
        "iso/crates/azinit/src/s3d/offsite_seal.rs",
        "File::create(",
        2,
        "scratch: a snapshot sealed for upload or opened from the copy, streamed and synced, \
         checked by its BLAKE3 before use",
    ),
    Allow::exactly(
        "iso/crates/azinit/src/s3d/offsite.rs",
        "File::create(",
        1,
        "scratch: a snapshot downloaded from the copy, streamed and synced, checked by its \
         BLAKE3 before it is installed",
    ),
    Allow::exactly(
        "iso/crates/azinit/src/init/panic.rs",
        OPEN,
        1,
        "/dev/kmsg, a device",
    ),
    Allow::exactly(
        "iso/crates/azinit/src/init/log.rs",
        OPEN,
        1,
        "/dev/kmsg, a device",
    ),
    Allow::exactly(
        "iso/crates/azinit/src/init/consoles.rs",
        OPEN,
        1,
        "the device of a console under /dev, opened without creating a file",
    ),
    Allow::exactly(
        "iso/crates/azinit/src/init/watchdog.rs",
        OPEN,
        1,
        "/dev/watchdog, a device",
    ),
    Allow::exactly(
        "iso/crates/azinit/src/s3d/burnin.rs",
        OPEN,
        1,
        "a burn-in's pattern file, written and read back to test the disk",
    ),
    Allow::exactly(
        "iso/crates/azinit/src/s3d/meta/sm.rs",
        OPEN,
        2,
        "the snapshot Raft streams in, synced and quick-checked before its install renames it",
    ),
    Allow::exactly(
        "iso/crates/azinit/src/s3d/store/faults.rs",
        OPEN,
        1,
        "the chaos fault layer cutting a file back to what was synced",
    ),
    Allow::exactly(
        "iso/crates/azinit/src/s3d/store/volume.rs",
        OPEN,
        1,
        "the block store's volumes: data, appended and synced by their writer",
    ),
    Allow::exactly(
        "iso/crates/azinit/src/s3d/store/shard/recover.rs",
        OPEN,
        1,
        "a shard volume opened again to sync it",
    ),
    Allow::exactly(
        "iso/crates/azinit/src/s3d/store/shard/volume.rs",
        OPEN,
        4,
        "the shard volumes: data, appended and synced by the writer's batches",
    ),
    Allow::exactly(
        "iso/crates/azinit/src/util/safe_fs.rs",
        OPEN,
        1,
        "create_new_file_mode, the new file DurableFile stages in",
    ),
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

/// What writes, copies, renames, creates or opens a file to write around [`DurableFile`] (std
/// and tokio), each with the lines it must find and the lines it must not (ARCH27 RF12's gate
/// rules: a planted and a clean case per needle).
pub(crate) fn rf3_needles() -> Vec<Needle> {
    vec![
        Needle::text(
            "write_atomic",
            &["    safe_fs::write_atomic(p, b)?;"],
            &["    DurableFile::new(p).replace(b)?;"],
        ),
        Needle::text(
            "fs::write(",
            &[
                "    std::fs::write(p, b)?;",
                "    tokio::fs::write(p, b).await?;",
            ],
            &["    w.write(b)?;"],
        ),
        Needle::text(
            "fs::rename(",
            &[
                "    std::fs::rename(a, b)?;",
                "    tokio::fs::rename(a, b).await?;",
            ],
            &["    rename_synced(a, b)?;"],
        ),
        Needle::text(
            "fs::copy(",
            &[
                "    std::fs::copy(a, b)?;",
                "    tokio::fs::copy(a, b).await?;",
            ],
            &["    std::io::copy(&mut r, &mut w)?;"],
        ),
        Needle::text(
            "File::create(",
            &[
                "    let f = std::fs::File::create(p)?;",
                "    let f = tokio::fs::File::create(p).await?;",
            ],
            &["    let f = std::fs::File::open(p)?;"],
        ),
        Needle::text(
            "File::create_new(",
            &["    let f = std::fs::File::create_new(p)?;"],
            &["    let f = std::fs::File::open(p)?;"],
        ),
        Needle::text(
            "safe_fs::create_new(",
            &["    safe_fs::create_new(p, b)?;"],
            &["    safe_fs::create_new_file_mode(p, 0o600)?;"],
        ),
        Needle::text(
            "fn rename_synced",
            &["fn rename_synced(a: &Path, b: &Path) {}"],
            &["    rename_synced(a, b)?;"],
        ),
        Needle::text(
            "fn sync_dir",
            &["fn sync_dir(d: &Path) {}"],
            &["    sync_dir(d)?;"],
        ),
        Needle::line(
            OPEN,
            |l| usize::from(opens_to_write(l)),
            &[
                "    OpenOptions::new().write(true).open(p)?;",
                "    OpenOptions::new().append(true).open(p)?;",
                "    OpenOptions::new().create(true).open(p)?;",
                "    OpenOptions::new().create_new(true).open(p)?;",
            ],
            &["    OpenOptions::new().read(true).open(p)?;"],
        ),
    ]
}

/// The RF3 gate (ARCH27 Acceptance): no file of node state is written, copied, renamed, created
/// or opened to write in azinit except through [`DurableFile`] and [`rename_synced`] here. It reads
/// every file azinit compiles (test files, test items and comments left out by the lexer: the
/// shared gate of `azlin_proto::pins::gate`); the counted non-state sinks aside ([`RF3_ALLOWS`]),
/// the bypass count is 0.
#[test]
fn no_state_file_is_written_outside_durable_file() {
    Gate {
        name: "RF3: state written around DurableFile (use util::durable::DurableFile or rename_synced)",
        roots: RF3_ROOTS,
        needles: rf3_needles(),
        allows: RF3_ALLOWS,
    }
    .run();
}

/// The modules that own a file of the state home (the registry's rows name their constants), and
/// the removes in them that are no registry file's, each with its reason.
const REGISTRY_OWNERS: [&str; 14] = [
    "s3d/mod.rs",
    "s3d/control.rs",
    "s3d/map.rs",
    "s3d/release_floor.rs",
    "s3d/pg/mod.rs",
    "s3d/repair.rs",
    "s3d/status.rs",
    "util/dns.rs",
    "s3d/tls_node.rs",
    "s3d/offsite.rs",
    "s3d/gc.rs",
    "s3d/leader_jobs.rs",
    "s3d/state.rs",
    // the hand-over memory (`Handovers`: handovers.json; its two other removes: X-DELTA-TESTFIX-11)
    "s3d/upgrade.rs",
];
const NOT_REGISTRY_REMOVES: [(&str, usize, &str); 3] = [
    (
        "s3d/offsite.rs",
        4,
        "scratch: a sealed snapshot uploaded, a snapshot downloaded for a restore, and a \
         restore's NewestIndex SQLite file (before it is made and when it drops)",
    ),
    (
        "s3d/state.rs",
        1,
        "the staging files a crash left in the home, removed at the start",
    ),
    (
        "s3d/upgrade.rs",
        2,
        "the files of the hand-over folder (/run/azlin/next, a tmpfs nothing of which outlives a boot): \
         the downgrade permission a hand-over leaves out, and init's refusal taken away once read \
         (X-DELTA-TESTFIX-11)",
    ),
];

/// DURABLE27 round 2: a registry file removed with `fs::remove_file` came back after a power cut
/// (no directory sync): the unsent events sent again, the pins of before. In the modules that own
/// the home's files every remove goes through `DurableFile::remove`, but the counted scratch ones;
/// and every registry row's module is in the list.
#[test]
fn no_registry_file_is_removed_without_a_directory_sync() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let registry = std::fs::read_to_string(root.join("s3d/state.rs")).unwrap();
    // the files as the RF3 gate reads them: test items and comments left out
    let files = gate::files(RF3_ROOTS);
    for row in registry.lines().filter(|l| l.contains("=> super::")) {
        let after = row.split("=> super::").nth(1).unwrap();
        let module: String = after
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        let owner = if !after[module.len()..].starts_with("::") {
            "s3d/mod.rs".to_string()
        } else if module == "pg" {
            "s3d/pg/mod.rs".to_string()
        } else {
            format!("s3d/{module}.rs")
        };
        assert!(
            REGISTRY_OWNERS.contains(&owner.as_str()),
            "{owner} owns a registry file and is not checked: {row}"
        );
    }
    let mut raw = Vec::new();
    for owner in REGISTRY_OWNERS {
        let code = files
            .iter()
            .find(|c| c.rel == format!("iso/crates/azinit/src/{owner}"))
            .unwrap_or_else(|| panic!("{owner}: not among the files the gate reads"));
        let n = raw_removes(&code.text);
        let allowed = NOT_REGISTRY_REMOVES
            .iter()
            .find(|(f, _, _)| *f == owner)
            .map_or(0, |(_, c, _)| *c);
        if n != allowed {
            raw.push(format!("{owner}: {n} raw removes, {allowed} counted"));
        }
    }
    assert!(
        raw.is_empty(),
        "removes around DurableFile::remove: {raw:#?}"
    );
}

/// The raw removes (`std::fs::` or `tokio::fs::remove_file(`) in a file's code ([`gate::code`]:
/// test items and comments blanked).
fn raw_removes(code: &str) -> usize {
    code.lines()
        .filter(|l| l.contains("fs::remove_file("))
        .count()
}

/// TESTREVIEW27 durable_tests.rs:380: the remove count had no planted case. A raw remove in code
/// counts, std and tokio alike; one in a test module or a comment does not.
#[test]
fn the_remove_count_sees_a_raw_remove_and_skips_test_modules() {
    let src = "fn a() { std::fs::remove_file(p)?; }\n#[cfg(test)]\nmod t {\n    fn b() { std::fs::remove_file(p); }\n}\n// fs::remove_file(p)\nfn c() { tokio::fs::remove_file(p).await?; }\n";
    assert_eq!(raw_removes(&gate::code(src)), 2);
}

/// The registry's constants as state.rs's rows name them (`=> super::control::STICKY_FILE,
/// Move;` is `STICKY_FILE`).
fn registry_consts() -> Vec<String> {
    include_str!("../s3d/state.rs")
        .lines()
        .filter(|l| {
            l.trim_start()
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_uppercase())
        })
        .filter_map(|l| l.split_once(" => "))
        .filter_map(|(_, r)| r.split(',').next())
        .filter_map(|path| path.trim().rsplit("::").next())
        // a registry row ends in a constant (`STICKY_FILE`); a match arm that starts with an
        // uppercase letter (`Carry::Move => {`) yields `{`, which every line with a brace would name
        .filter(|c| {
            !c.is_empty()
                && c.chars()
                    .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
        })
        .map(str::to_string)
        .collect()
}

/// Whether `line` names the constant `c` as a whole word (`FILE` is not `MARKER_FILE`'s end).
fn names(line: &str, c: &str) -> bool {
    let word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    line.match_indices(c).any(|(at, _)| {
        !line[..at].chars().next_back().is_some_and(word)
            && !line[at + c.len()..].chars().next().is_some_and(word)
    })
}

/// A line that removes a registry file by its name: `remove_file(` with `StateFile::` or one of
/// the registry's constants on it.
fn registry_remove_needle() -> Needle {
    let consts = registry_consts();
    Needle::line(
        "a registry file removed raw",
        move |l| {
            usize::from(
                l.contains("remove_file(")
                    && (l.contains("StateFile::") || consts.iter().any(|c| names(l, c))),
            )
        },
        &[
            "    std::fs::remove_file(home.file(StateFile::EventsUnsent))?;",
            "    let _ = tokio::fs::remove_file(dir.join(UNSENT_FILE)).await;",
            "    std::fs::remove_file(dir.join(release_floor::FILE))?;",
        ],
        &[
            "    std::fs::remove_file(scratch)?;",
            "    std::fs::remove_file(dir.join(MARKER_FILE))?;",
            "    DurableFile::remove(&home.file(StateFile::EventsUnsent))?;",
        ],
    )
}

/// TESTREVIEW27 durable_tests.rs:380 (lane update: a remove of a registry file from another
/// module was not scanned): the owners' removes are counted above; in every file azinit compiles,
/// no line removes a registry file by its name around `DurableFile::remove` (no directory sync:
/// it comes back after a power cut).
#[test]
fn no_module_removes_a_registry_file_by_name() {
    let consts = registry_consts();
    assert!(consts.len() >= 19, "the registry's constants: {consts:?}");
    for c in ["STICKY_FILE", "UNSENT_FILE", "CONTROL_CACHE_FILE", "FILE"] {
        assert!(consts.iter().any(|k| k == c), "{c}: {consts:?}");
    }
    gate::self_test(&[registry_remove_needle()]);
    Gate {
        name: "RF3: a registry file removed around DurableFile::remove",
        roots: RF3_ROOTS,
        needles: vec![registry_remove_needle()],
        allows: &[],
    }
    .run();
}

/// The gate finds what it looks for: every needle finds its planted lines (std and tokio) in
/// code, and neither in a test module nor in a comment, and none of its clean lines.
#[test]
fn the_gate_sees_a_raw_write_and_skips_test_modules() {
    let needles = rf3_needles();
    assert_eq!(needles.len(), 10, "every API the gate forbids is a needle");
    gate::self_test(&needles);
    // a raw write after a test module in the middle of a file is read
    let src = "fn before() {}\n#[cfg(test)]\nmod tests {\n    fn t() { std::fs::rename(a, b); let _ = \"{\"; }\n}\nfn after() {\n    std::fs::rename(a, b)?;\n}\n";
    let rename = &needles[2];
    assert_eq!(rename.find(&gate::code(src)), vec![7]);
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

/// DURABLE27 round 2: with a staging name per replace, what a crash left between a write and its
/// rename is never overwritten; it piled up beside the ESP's node.toml and in the shard and
/// snapshot directories. A start removes an earlier run's (this run's own stay, and with `only`
/// another file's too); a name of another kind is no staging file.
#[test]
fn round2_the_staging_files_a_crash_left_are_removed_and_this_run_s_stay() {
    let d = tempfile::tempdir().unwrap();
    let left = d.path().join("node.toml.0123456789abcdef.3.new");
    std::fs::write(&left, b"half").unwrap();
    let other = d.path().join("compact.json.0123456789abcdef.1.new");
    std::fs::write(&other, b"half").unwrap();
    let mine = staging_path(&d.path().join("scrub.json")).unwrap();
    std::fs::write(&mine, b"being written").unwrap();
    let plain = d.path().join("notes.new");
    std::fs::write(&plain, b"not ours").unwrap();
    let gone = remove_crash_leftovers(d.path(), Some("node.toml"));
    assert_eq!(gone, vec![left.clone()]);
    assert!(other.exists(), "only node.toml's were asked for");
    let gone = remove_crash_leftovers(d.path(), None);
    assert_eq!(gone, vec![other]);
    assert!(mine.exists(), "this run's staging file went");
    assert!(plain.exists(), "a file that is no staging file went");
    assert!(!left.exists());
}
