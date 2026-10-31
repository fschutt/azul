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
    let tmp = d.path().join("release-floor.json.new");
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

/// A link planted at the file's name or at its staging name is replaced, never written through.
#[test]
fn a_replace_never_writes_through_a_planted_link() {
    let d = tempfile::tempdir().unwrap();
    let victim = d.path().join("victim");
    std::fs::write(&victim, "intact").unwrap();
    let p = d.path().join("control-cache.json");
    std::os::unix::fs::symlink(&victim, &p).unwrap();
    std::os::unix::fs::symlink(&victim, d.path().join("control-cache.json.new")).unwrap();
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

/// K3-7: several targets change all or nothing. A target whose new file cannot be made leaves
/// every target as it was and no staged file behind.
#[test]
fn k3_7_replace_all_changes_nothing_when_one_target_cannot_be_staged() {
    let d = tempfile::tempdir().unwrap();
    let a = DurableFile::secret(d.path().join("esp0-node.toml"));
    let b = DurableFile::secret(d.path().join("esp1-node.toml"));
    std::fs::write(a.path(), b"old a").unwrap();
    std::fs::write(b.path(), b"old b").unwrap();
    // b's staging name is a non-empty directory: its new file cannot be made
    let blocker = d.path().join("esp1-node.toml.new");
    std::fs::create_dir(&blocker).unwrap();
    std::fs::write(blocker.join("x"), b"x").unwrap();
    let r = replace_all(&[(&a, b"new a".as_slice()), (&b, b"new b".as_slice())]);
    let e = r.expect_err("b cannot be staged");
    assert_eq!(e.renamed, 0);
    assert_eq!(std::fs::read(a.path()).unwrap(), b"old a");
    assert_eq!(std::fs::read(b.path()).unwrap(), b"old b");
    assert!(!d.path().join("esp0-node.toml.new").exists());
    std::fs::remove_dir_all(&blocker).unwrap();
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
    // b is a non-empty directory: its new file is made, but cannot be renamed over it
    let b_path = d.path().join("b");
    std::fs::create_dir(&b_path).unwrap();
    std::fs::write(b_path.join("x"), b"x").unwrap();
    let b = DurableFile::new(&b_path);
    std::fs::write(a.path(), b"old").unwrap();
    let e = replace_all(&[(&a, b"new".as_slice()), (&b, b"new".as_slice())])
        .expect_err("b's rename fails");
    assert_eq!(e.renamed, 1);
    assert_eq!(std::fs::read(a.path()).unwrap(), b"new");
    assert!(!d.path().join("b.new").exists(), "a staged file stayed");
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

/// Non-state sinks that write a file without [`DurableFile`]: each one counted, each with its
/// reason. A new raw write anywhere else fails the gate below.
const NOT_STATE: [(&str, &str, usize, &str); 3] = [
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
];

/// What writes, renames or creates a file around [`DurableFile`].
const RAW: [&str; 7] = [
    "write_atomic",
    "fs::write(",
    "fs::rename(",
    "File::create(",
    "safe_fs::create_new(",
    "fn rename_synced",
    "fn sync_dir",
];

/// The code of `src` without its test modules (a `#[cfg(test)]` or `#[cfg(all(test, ..))]` module
/// with a body runs to the end of the file in this crate) and without comment lines.
fn code_of(src: &str) -> Vec<(usize, String)> {
    let lines: Vec<&str> = src.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let t = lines[i].trim();
        if t.starts_with("#[cfg(") && t.contains("test") {
            let next = lines[i + 1..]
                .iter()
                .map(|l| l.trim())
                .find(|l| !l.starts_with("#["));
            if next.is_some_and(|l| l.starts_with("mod ") && l.ends_with('{')) {
                break;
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

/// The RF3 gate (ARCH27 Acceptance): no file of node state is written, renamed or created in
/// azinit except through [`DurableFile`] and [`rename_synced`] here. Test files, test modules and
/// the counted non-state sinks ([`NOT_STATE`]) aside, the bypass count is 0.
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
            for pat in RAW {
                if !line.contains(pat) {
                    continue;
                }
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

/// The gate finds what it looks for: a raw write in a module's code counts, the same in its test
/// module does not.
#[test]
fn the_gate_sees_a_raw_write_and_skips_test_modules() {
    let src = "fn save() {\n    std::fs::write(p, b)?;\n}\n#[cfg(test)]\nmod tests {\n    fn t() { std::fs::write(p, b).unwrap(); }\n}\n";
    let code = code_of(src);
    let hits: Vec<usize> = code
        .iter()
        .filter(|(_, l)| l.contains("fs::write("))
        .map(|(n, _)| *n)
        .collect();
    assert_eq!(hits, vec![2]);
}

/// A request directory's reader (init's disk and SMART request loops) leaves a request that is
/// still being written alone: the name DurableFile stages under is the one `is_staging` knows, and
/// a request name is not one.
#[test]
fn a_staged_request_is_known_as_staging_and_a_request_is_not() {
    let staged = safe_fs::temp_beside(Path::new("/run/azlin/disks/rescan")).unwrap();
    let name = staged.file_name().unwrap().to_string_lossy().to_string();
    assert!(is_staging(&name), "{name}");
    for request in ["rescan", "format-sdb", "health-azlin-data3", "selftest-long-azlin-data0"] {
        assert!(!is_staging(request), "{request}");
    }
}
