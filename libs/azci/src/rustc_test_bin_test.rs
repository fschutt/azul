//! The test binary of a primary package: the command line, the key, the pending entries that wait for a green run, who starts the
//! binary, and the scope of the local store, with a rustc and a linker that are shell scripts.

use super::*;
use crate::scratch::Scratch;

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

const FAKE_RUSTC: &str = r#"#!/bin/sh
COUNT='@COUNT@'
D=$(dirname "$COUNT")
if [ "$1" = "-vV" ]; then
  printf 'rustc 1.80.0 (fake 2024-01-01)\nbinary: rustc\nrelease: 1.80.0\nhost: x86_64-fake-linux\n'
  exit 0
fi
if [ "$1" = "--print" ]; then
  echo '@SYSROOT@'
  exit 0
fi
name=''; out=''; extra=''; emit=''; depfile=''; src=''; prev=''
for a in "$@"; do
  case "$prev" in
    --crate-name) name="$a";;
    --out-dir) out="$a";;
    -C) case "$a" in extra-filename=*) extra="${a#extra-filename=}";; esac;;
  esac
  case "$a" in
    --emit=dep-info=*) depfile="${a#--emit=dep-info=}";;
    --emit=*) emit="${a#--emit=}";;
    *.rs) src="$a";;
  esac
  prev="$a"
done
if [ -n "$depfile" ]; then
  printf 'x.d: %s\n' "$src" > "$depfile"
  if [ -f "$D/bin-exe" ]; then printf '# env-dep:CARGO_BIN_EXE_tool=/x/tool\n' >> "$depfile"; fi
  exit 0
fi
if [ -z "$emit" ]; then exit 0; fi
echo x >> "$COUNT"
extraword=''
if [ -f "$D/nondeterministic" ]; then extraword="$(wc -l < "$COUNT")"; fi
exe="$out/$name$extra"
{
  printf '#!/bin/sh\n'
  printf 'echo x >> "%s/started"\n' "$D"
  printf 'if [ "$1" = "--list" ]; then\n'
  if [ -f "$D/nolist" ]; then
    printf '  echo hello\n'
  else
    n=0
    for t in $(cat "$src"); do
      printf '  echo "%s: test"\n' "$t"
      n=$((n + 1))
    done
    printf '  echo; echo "%s tests, 0 benchmarks"\n' "$n"
  fi
  printf '  exit 0\nfi\n'
  printf '# built from %s %s\n' "$(cat "$src")" "$extraword"
} > "$exe"
chmod 755 "$exe"
printf '%s: %s\n' "$exe" "$src" > "$out/$name$extra.d"
echo "warning: fake test compile of $name" >&2
exit 0
"#;

const FAKE_CC: &str = "#!/bin/sh\necho \"fake-cc $(cat '@VERSION@')\"\n";

struct Bench {
    folder: PathBuf,
    _held: Scratch,
    script: String,
    cc: String,
    out_dir: PathBuf,
    source: PathBuf,
    config: Config,
    chain: ChainStore,
}

fn executable(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

const RUN: &str = "run1";

impl Bench {
    fn new(name: &str) -> Bench {
        let held = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-tb-{name}-{}", std::process::id())));
        fs::create_dir_all(held.join("src")).unwrap();
        let folder = fs::canonicalize(&held).unwrap();
        let out_dir = folder.join("target/debug/deps");
        fs::create_dir_all(&out_dir).unwrap();
        let count = folder.join("count");
        fs::write(&count, "").unwrap();
        let sysroot = folder.join("sysroot");
        fs::create_dir_all(sysroot.join("bin")).unwrap();
        fs::create_dir_all(sysroot.join("lib/rustlib/x86_64-fake-linux/lib")).unwrap();
        fs::write(sysroot.join("bin/rustc"), "the compiler").unwrap();
        fs::write(sysroot.join("lib/librustc_driver-fake.so"), "the compiler as a library").unwrap();
        fs::write(sysroot.join("lib/rustlib/x86_64-fake-linux/lib/libstd-fake.rlib"), "the standard library").unwrap();
        let script_path = folder.join("fake-rustc.sh");
        let fake = FAKE_RUSTC.replace("@COUNT@", &count.display().to_string()).replace("@SYSROOT@", &sysroot.display().to_string());
        executable(&script_path, &fake);
        fs::write(folder.join("cc-version"), "1.0").unwrap();
        let cc_path = folder.join("fake-cc.sh");
        executable(&cc_path, &FAKE_CC.replace("@VERSION@", &folder.join("cc-version").display().to_string()));
        // a program that was just written can be busy for a moment when another test forks
        for _ in 0..100 {
            if Command::new(&script_path).arg("--print").arg("x").output().is_ok() && Command::new(&cc_path).output().is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let source = folder.join("src/lib.rs");
        fs::write(&source, "alpha beta\n").unwrap();
        let dir = folder.join("cache");
        let config = Config {
            dir: dir.clone(),
            limit_bytes: 1 << 30,
            verify_every: 0,
            min_compile_ms: 0,
            scope: "team".to_string(),
            log: dir.join("events.log"),
            peers: Vec::new(),
            strict: false,
            env: vec![
                ("CARGO_PKG_NAME".to_string(), "a".to_string()),
                ("HOME".to_string(), "/nonexistent-home".to_string()),
                ("CARGO_PRIMARY_PACKAGE".to_string(), "1".to_string()),
                (PENDING_VARIABLE.to_string(), RUN.to_string()),
            ],
        };
        let chain = ChainStore::new(LocalStore::open(&dir, 1 << 30).unwrap(), Vec::new(), false);
        Bench { script: script_path.display().to_string(), cc: cc_path.display().to_string(), folder, _held: held, out_dir, source, config, chain }
    }

    fn args(&self) -> Vec<String> {
        let mut args = vec![self.script.clone()];
        args.extend(words(&format!(
            "--crate-name a --edition=2021 {} --emit=dep-info,link -C embed-bitcode=no --test -C metadata=abc -C extra-filename=-abc123 \
             -C linker={} --out-dir {}",
            self.source.display(),
            self.cc,
            self.out_dir.display()
        )));
        args
    }

    fn run(&self) -> u8 {
        run_with(&self.config, &self.chain, &self.args())
    }

    fn compiles(&self) -> usize {
        fs::read_to_string(self.folder.join("count")).unwrap().lines().count()
    }

    fn events(&self) -> Vec<String> {
        fs::read_to_string(&self.config.log)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.split('\t').nth(1).map(str::to_string))
            .collect()
    }

    fn log(&self) -> String {
        fs::read_to_string(&self.config.log).unwrap_or_default()
    }

    fn exe(&self) -> PathBuf {
        self.out_dir.join("a-abc123")
    }

    fn dep(&self) -> PathBuf {
        self.out_dir.join("a-abc123.d")
    }

    fn forget_outputs(&self) {
        let _ = fs::remove_file(self.exe());
        let _ = fs::remove_file(self.dep());
    }

    fn stored(&self) -> usize {
        self.chain.local.keys().len()
    }

    fn pending_entries(&self, run: &str) -> usize {
        fs::read_dir(pending_dir(&self.config, run)).map_or(0, |r| r.flatten().filter(|i| i.path().extension().is_some_and(|e| e == "entry")).count())
    }

    fn key(&self) -> String {
        prepare_kind(&self.config, &self.args(), Kind::Test).unwrap().key
    }
}

#[test]
fn a_test_compile_of_a_primary_package_is_taken_and_a_compile_with_o_or_incremental_is_left_out() {
    let line = "--crate-name a --edition=2021 /w/src/lib.rs --emit=dep-info,link --test -C extra-filename=-abc123 --out-dir /w/target/debug/deps";
    let call = parse_kind(&words(line), Kind::Test).unwrap();
    assert!(call.test);
    assert_eq!(call.outputs(), vec!["a-abc123.d".to_string(), format!("a-abc123{}", std::env::consts::EXE_SUFFIX)]);
    assert_eq!(call.executable(), format!("a-abc123{}", std::env::consts::EXE_SUFFIX));
    let cases = [
        (format!("{line} -o /o/a"), "-o"),
        (format!("{line} -C incremental=/tmp/inc"), "incremental"),
        (format!("{line} --crate-type lib"), "crate type lib"),
        (line.replace("--test", "--cfg x"), "not a compile of a test binary"),
        (line.replace("dep-info,link", "dep-info,metadata"), "outputs dep-info,metadata"),
        (line.replace("dep-info,link", "link"), "outputs link"),
        (line.replace("/w/src/lib.rs", "/w/a.rs /w/b.rs"), "no single source"),
        (format!("{line} -C target-cpu=native"), "cpu"),
    ];
    for (text, reason) in cases {
        let why = parse_kind(&words(&text), Kind::Test).unwrap_err();
        assert!(why.contains(reason), "{text:?}: {why:?} does not say {reason:?}");
    }
    // the same line is no library compile, and a library line is no test compile
    assert_eq!(parse(&words(line)).unwrap_err(), "a test program");
    assert!(is_test_compile(&words(line)));
    assert!(!is_test_compile(&words("--crate-name a --crate-type lib --emit=link /w/lib.rs")));
    assert!(is_test_compile(&words("--crate-name a --test /w/lib.rs")));
    assert!(!is_test_compile(&words("--crate-name a --test --emit=dep-info,metadata /w/lib.rs")));
}

#[test]
fn the_key_of_a_test_binary_has_its_own_header_and_never_equals_a_library_key() {
    assert_eq!(HEADER, "azci-rustc-cache 3 test-binary");
    assert!(HEADER.starts_with("azci-rustc-cache 3 "));
    let b = Bench::new("header");
    let mut library = vec![b.script.clone()];
    library.extend(words(&format!(
        "--crate-name a --edition=2021 {} --crate-type lib --emit=dep-info,metadata,link -C extra-filename=-abc123 --out-dir {}",
        b.source.display(),
        b.out_dir.display()
    )));
    let lib_key = prepare_kind(&b.config, &library, Kind::Library).unwrap().key;
    assert_ne!(lib_key, b.key());
    // the scope of the key is the scope of the binaries, not the scope of the run
    assert_eq!(scope_of(&b.config), "exe-team");
}

#[test]
fn a_changed_source_file_changes_the_key() {
    let b = Bench::new("source");
    let first = b.key();
    assert_eq!(b.key(), first);
    fs::write(&b.source, "alpha beta gamma\n").unwrap();
    assert_ne!(b.key(), first);
}

#[test]
fn the_same_files_on_another_machine_have_the_same_key_whatever_the_cache_folder_and_the_home_folder() {
    let one = Bench::new("machine-one");
    let mut two = Bench::new("machine-two");
    // the same source in the same place is needed for the same key
    two.source = one.source.clone();
    two.out_dir = one.out_dir.clone();
    two.script = one.script.clone();
    two.cc = one.cc.clone();
    two.config.env.retain(|(k, _)| k != "HOME");
    two.config.env.push(("HOME".to_string(), "/home/someone-else".to_string()));
    assert_ne!(one.config.dir, two.config.dir);
    assert_eq!(one.key(), two.key());
}

#[test]
fn a_changed_dependency_rlib_changes_the_key() {
    let b = Bench::new("extern");
    let rlib = b.out_dir.join("libdep-1.rlib");
    fs::write(&rlib, "the first dependency").unwrap();
    let mut args = b.args();
    args.extend(words(&format!("--extern dep={}", rlib.display())));
    let first = prepare_kind(&b.config, &args, Kind::Test).unwrap().key;
    fs::write(&rlib, "the second dependency").unwrap();
    assert_ne!(prepare_kind(&b.config, &args, Kind::Test).unwrap().key, first);
}

#[test]
fn another_linker_line_or_another_library_file_changes_the_key() {
    let b = Bench::new("link");
    let first = b.key();
    fs::write(b.folder.join("cc-version"), "2.0").unwrap();
    let second = b.key();
    assert_ne!(second, first);
    // a static library is read by the link: its digest is in the key
    let libs = b.folder.join("native");
    fs::create_dir_all(&libs).unwrap();
    fs::write(libs.join("libz.a"), "version one").unwrap();
    let mut args = b.args();
    args.extend(words(&format!("-L native={} -l static=z", libs.display())));
    let with_lib = prepare_kind(&b.config, &args, Kind::Test).unwrap().key;
    assert_ne!(with_lib, second);
    fs::write(libs.join("libz.a"), "version two").unwrap();
    assert_ne!(prepare_kind(&b.config, &args, Kind::Test).unwrap().key, with_lib);
    // a static library that no folder holds is a compile without an entry, a system library is named only
    let mut missing = b.args();
    missing.extend(words("-l static=nowhere"));
    assert!(prepare_kind(&b.config, &missing, Kind::Test).err().unwrap().contains("static library nowhere"));
    let mut system = b.args();
    system.extend(words("-l dylib=m -l framework=Security"));
    assert!(prepare_kind(&b.config, &system, Kind::Test).is_ok());
    let (kind, name) = library_of("static:+bundle=z:renamed");
    assert_eq!((kind.as_str(), name.as_str()), ("static", "z"));
    assert_eq!(library_of("m"), ("dylib".to_string(), "m".to_string()));
}

#[test]
fn a_miss_is_pending_and_the_store_holds_nothing_until_promote() {
    let b = Bench::new("pending");
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 1);
    assert_eq!(b.events(), vec!["miss"]);
    assert!(b.log().contains("pending"), "{}", b.log());
    assert_eq!(b.pending_entries(RUN), 1);
    assert_eq!(b.stored(), 0);
    // the next run compiles again: the entry is not published yet
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 2);
}

#[test]
fn promote_after_a_green_run_publishes_and_the_next_run_hits_with_the_executable_mode() {
    let b = Bench::new("promote");
    assert_eq!(b.run(), 0);
    let first = fs::read(b.exe()).unwrap();
    promote(&b.config, RUN);
    assert_eq!(b.stored(), 1);
    assert!(!pending_dir(&b.config, RUN).exists());
    assert!(b.events().contains(&"promote".to_string()), "{:?}", b.events());
    b.forget_outputs();
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 1);
    assert_eq!(b.events().last().map(String::as_str), Some("hit"));
    assert_eq!(fs::read(b.exe()).unwrap(), first);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(b.exe()).unwrap().permissions().mode() & 0o777, 0o755);
    }
    let listed = Command::new(b.exe()).arg("--list").output().unwrap();
    assert!(String::from_utf8_lossy(&listed.stdout).contains("alpha: test"));
}

#[test]
fn a_red_run_drops_the_pending_entries() {
    let b = Bench::new("red");
    assert_eq!(b.run(), 0);
    assert_eq!(b.pending_entries(RUN), 1);
    drop_pending(&b.config, RUN, "tests red");
    assert!(!pending_dir(&b.config, RUN).exists());
    assert_eq!(b.stored(), 0);
    assert!(b.log().contains("dropped"), "{}", b.log());
    assert!(b.log().contains("tests red"));
    // what counts as a run of the tests
    assert!(tests_ran(true, "cargo test -p a"));
    assert!(tests_ran(true, "cargo nextest run"));
    assert!(!tests_ran(false, "cargo test -p a"));
    assert!(!tests_ran(true, "cargo test --no-run"));
    assert!(!tests_ran(true, "cargo build"));
    assert!(runs_tests("cd x && cargo test") && !runs_tests("cargo build"));
}

#[test]
fn a_run_with_no_run_or_without_a_run_id_keeps_nothing() {
    let mut b = Bench::new("norun");
    b.config.env.retain(|(k, _)| k != PENDING_VARIABLE);
    assert_eq!(b.run(), 0);
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 2);
    assert_eq!(b.stored(), 0);
    assert!(!b.config.dir.join("pending").exists());
    assert!(b.log().contains(PENDING_VARIABLE), "{}", b.log());
    // a run id that is no folder name is no run id
    b.config.env.push((PENDING_VARIABLE.to_string(), "../x".to_string()));
    assert_eq!(b.run(), 0);
    assert!(!b.config.dir.join("pending").exists());
    // cargo test --no-run drops what was pending
    let c = Bench::new("norun-step");
    assert_eq!(c.run(), 0);
    settle_in(&c.config, RUN, true, "cargo test --no-run");
    assert!(!pending_dir(&c.config, RUN).exists());
    assert_eq!(c.stored(), 0);
    assert!(c.log().contains("no tests ran"));
}

/// `settle` with the configuration of the bench.
fn settle_in(config: &Config, run: &str, passed: bool, script: &str) {
    if tests_ran(passed, script) {
        promote(config, run);
    } else {
        drop_pending(config, run, if passed { "no tests ran" } else { "tests red" });
    }
}

#[test]
fn a_read_of_cargo_bin_exe_leaves_the_compile_out_and_one_line_per_run_names_it() {
    let b = Bench::new("binexe");
    fs::write(b.folder.join("bin-exe"), "").unwrap();
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 1);
    assert!(b.log().contains("the compile reads CARGO_BIN_EXE_tool"), "{}", b.log());
    assert!(pending_dir(&b.config, RUN).join("bin-exe-noted").exists());
    assert_eq!(b.pending_entries(RUN), 0);
    // the line is printed once for the run
    assert!(!say_once(&b.config, RUN, "a", "the compile reads CARGO_BIN_EXE_tool"));
    assert!(say_once(&b.config, "run2", "a", "the compile reads CARGO_BIN_EXE_tool"));
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 2);
}

/// Deletes every file of the cache folder whose bytes are `bytes`; the number of files.
fn delete_files_holding(folder: &Path, bytes: &[u8]) -> usize {
    let mut count = 0;
    for item in fs::read_dir(folder).unwrap().flatten() {
        let path = item.path();
        if path.is_dir() {
            count += delete_files_holding(&path, bytes);
        } else if fs::read(&path).is_ok_and(|data| data == bytes) {
            fs::remove_file(&path).unwrap();
            count += 1;
        }
    }
    count
}

#[test]
fn an_entry_with_a_missing_blob_compiles_again() {
    let b = Bench::new("blob");
    assert_eq!(b.run(), 0);
    let exe = fs::read(b.exe()).unwrap();
    promote(&b.config, RUN);
    assert_eq!(delete_files_holding(&b.config.dir, &exe), 1);
    b.forget_outputs();
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 2);
    assert!(b.exe().is_file());
}

#[test]
fn a_pool_scope_entry_is_not_read_or_written_for_an_executable() {
    let mut b = Bench::new("pool");
    b.config.scope = cache::POOL_SCOPE.to_string();
    assert_eq!(b.run(), 0);
    promote(&b.config, RUN);
    let keys = b.chain.local.keys();
    assert_eq!(keys.len(), 1);
    let entry = b.chain.local.entry(&keys[0]).unwrap().unwrap();
    assert_eq!(entry.scope, "exe-pool");
    // the sync of the pool asks for the scope of the run: it moves no executable
    let other = LocalStore::open(&b.folder.join("other"), 1 << 30).unwrap();
    assert_eq!(cache::pull_missing(&b.chain.local, &keys, &other, &Trust::default(), cache::POOL_SCOPE).unwrap(), cache::Copied::default());
    assert!(other.keys().is_empty());
    // a lookup in the scope of the pool does not see it, a lookup in the scope of the binaries does
    assert!(b.chain.local.find(&keys[0], cache::POOL_SCOPE).unwrap().is_none());
    assert!(b.chain.local.find(&keys[0], "exe-pool").unwrap().is_some());
}

#[test]
fn a_hit_replays_the_dep_info_with_the_paths_of_this_checkout() {
    let b = Bench::new("depinfo");
    assert_eq!(b.run(), 0);
    promote(&b.config, RUN);
    b.forget_outputs();
    assert_eq!(b.run(), 0);
    let dep = fs::read_to_string(b.dep()).unwrap();
    assert!(dep.contains(&b.out_dir.display().to_string()), "{dep}");
    assert!(!dep.contains('\u{1}'), "{dep:?}");
}

#[test]
fn a_sampled_hit_that_differs_from_the_recompile_is_marked_bad() {
    let mut b = Bench::new("sampled");
    fs::write(b.folder.join("nondeterministic"), "").unwrap();
    assert_eq!(b.run(), 0);
    promote(&b.config, RUN);
    b.config.verify_every = 1;
    assert_eq!(b.run(), 0);
    assert!(b.events().contains(&"verify-bad".to_string()), "{:?}", b.events());
    assert_eq!(b.run(), 0);
    assert!(b.events().contains(&"bad".to_string()), "{:?}", b.events());
    // the same compile twice gives the same binary: the sample is counted
    let c = Bench::new("sampled-ok");
    let mut config = c.config.clone();
    assert_eq!(c.run(), 0);
    promote(&config, RUN);
    config.verify_every = 1;
    assert_eq!(run_with(&config, &c.chain, &c.args()), 0);
    assert!(c.events().contains(&"verify-ok".to_string()), "{:?}", c.events());
}

/// The step has ended and `azci job` publishes what it left, as the person and outside of the box. The binary is a file that the job made.
#[test]
fn promote_does_not_start_the_binary_of_a_job() {
    let b = Bench::new("started");
    let starts = || fs::read_to_string(b.folder.join("started")).unwrap_or_default().lines().count();
    assert_eq!(b.run(), 0);
    assert_eq!(starts(), 1, "the compile asks the binary for its tests");
    promote(&b.config, RUN);
    assert_eq!(starts(), 1, "a program of the job ran outside of the box");
    assert_eq!(b.stored(), 1);
}

#[test]
fn a_half_written_pending_binary_is_never_published() {
    let b = Bench::new("half");
    assert_eq!(b.run(), 0);
    let blob = fs::read_dir(pending_dir(&b.config, RUN)).unwrap().flatten().map(|i| i.path()).find(|p| p.extension().is_some_and(|e| e == "1")).unwrap();
    let data = fs::read(&blob).unwrap();
    fs::write(&blob, &data[..data.len() / 2]).unwrap();
    promote(&b.config, RUN);
    assert_eq!(b.stored(), 0);
    assert!(b.log().contains("is not the file its entry names"), "{}", b.log());
    // an entry file without its files is no entry
    assert_eq!(b.run(), 0);
    for item in fs::read_dir(pending_dir(&b.config, RUN)).unwrap().flatten() {
        if item.path().extension().is_some_and(|e| e == "0" || e == "1") {
            fs::remove_file(item.path()).unwrap();
        }
    }
    promote(&b.config, RUN);
    assert_eq!(b.stored(), 0);
}

#[test]
fn a_binary_without_list_is_compiled_and_not_kept() {
    let b = Bench::new("nolist");
    fs::write(b.folder.join("nolist"), "").unwrap();
    assert_eq!(b.run(), 0);
    assert_eq!(b.pending_entries(RUN), 0);
    assert!(b.log().contains("no --list"), "{}", b.log());
    assert_eq!(b.stored(), 0);
}

#[test]
fn the_list_of_a_binary_is_read_for_its_count_and_its_digest() {
    let text = "alpha: test\nbeta: test\nspeed: benchmark\n\n2 tests, 1 benchmarks\n";
    let (count, digest) = parse_list(text.as_bytes()).unwrap();
    assert_eq!(count, 3);
    assert_eq!(digest, cache::blob_id(text.as_bytes()));
    assert_eq!(parse_list(b"1 test, 0 benchmarks\n").map(|l| l.0), None, "the summary says one test and the list has none");
    assert_eq!(parse_list(b"one: test\n\n1 test, 0 benchmarks\n").map(|l| l.0), Some(1));
    assert_eq!(parse_list(b"\n0 tests, 0 benchmarks\n").map(|l| l.0), Some(0));
    assert!(parse_list(b"hello\n").is_none());
    assert!(parse_list(b"a: test\n\n2 tests, 0 benchmarks\n").is_none());
    assert!(parse_list(&[0xff, 0xfe]).is_none());
}

#[test]
fn pending_folders_older_than_a_day_are_removed_by_the_next_pending_write() {
    let b = Bench::new("sweep");
    let old = pending_dir(&b.config, "old-run");
    fs::create_dir_all(&old).unwrap();
    let long_ago = SystemTime::now() - std::time::Duration::from_secs(3 * 24 * 3600);
    fs::File::open(&old).unwrap().set_modified(long_ago).unwrap();
    assert_eq!(b.run(), 0);
    assert!(!old.exists());
    assert_eq!(b.pending_entries(RUN), 1);
}

#[test]
fn the_help_says_local_scope_only_and_that_the_tests_run_every_time() {
    let command = crate::cache_help::find("env").unwrap();
    assert!(command.sentence.contains("Executables are cached in the local scope only."), "{}", command.sentence);
    assert!(command.sentence.contains("A hit replaces the compile and the link; the tests run every time."), "{}", command.sentence);
}
