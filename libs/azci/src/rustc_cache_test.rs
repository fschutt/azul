//! The compile cache: reading a rustc command line, the placeholders, the dep-info file, secrets, the
//! event log, and the whole path (miss, hit, source changed, compared again, a result that differs,
//! a compile that fails, a secret in the messages) with a rustc that is a shell script.

use super::*;
use crate::scratch::Scratch;
use crate::{
    cache::{serve, Transport},
    cache_trust,
};

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

const LIB: &str = "--crate-name a --crate-type lib --emit=dep-info,metadata,link --out-dir /w/target/debug/deps \
                   -C extra-filename=-abc123 --edition=2021 /w/src/lib.rs";

#[test]
fn only_a_compiler_started_by_cargo_is_the_wrapper_also_with_the_cache_off() {
    assert!(is_wrapper_call(&words("/home/u/.rustup/toolchains/stable/bin/rustc --crate-name a")));
    assert!(is_wrapper_call(&words("rustc -vV")));
    assert!(is_wrapper_call(&words("clippy-driver --crate-name a")));
    assert!(is_wrapper_call(&words("C:\\tools\\bin\\rustc.exe -vV")));
    // the commands of AzCI itself are never taken for a compiler
    assert!(!is_wrapper_call(&words("check .github/workflows/rust.yml")));
    assert!(!is_wrapper_call(&words("cache stats")));
    assert!(!is_wrapper_call(&[]));
}

/// `option_env!("KIND")` gives `None` or `Some("unset")`, and the description of a package can have many lines.
#[test]
fn a_variable_is_one_line_of_the_key_whatever_its_value() {
    assert_ne!(key_line("env-dep", "KIND", None), key_line("env-dep", "KIND", Some("unset")));
    let line = key_line("env", "CARGO_PKG_DESCRIPTION", Some("a\nenv CARGO_PKG_NAME=b"));
    assert_eq!(line, "env CARGO_PKG_DESCRIPTION=\"a\\nenv CARGO_PKG_NAME=b\"\n");
    assert_ne!(line, format!("{}{}", key_line("env", "CARGO_PKG_DESCRIPTION", Some("a")), key_line("env", "CARGO_PKG_NAME", Some("b"))));
}

#[test]
fn a_command_line_of_a_library_is_read() {
    let call = parse(&words(LIB)).unwrap();
    assert_eq!(call.crate_name, "a");
    assert_eq!(call.input, "/w/src/lib.rs");
    assert_eq!(call.out_dir, "/w/target/debug/deps");
    assert_eq!(call.extra, "-abc123");
    assert_eq!(call.emits, vec!["dep-info", "metadata", "link"]);
    assert_eq!(call.outputs(), vec!["a-abc123.d", "liba-abc123.rmeta", "liba-abc123.rlib"]);
}

#[test]
fn a_check_of_a_crate_with_several_library_types_is_taken_but_a_build_of_it_is_not() {
    let check = "--crate-name a --crate-type cdylib --crate-type rlib --crate-type staticlib --emit=dep-info,metadata \
                 --out-dir /w/target/debug/deps -C extra-filename=-abc123 /w/src/lib.rs";
    let call = parse(&words(check)).unwrap();
    assert_eq!(call.outputs(), vec!["a-abc123.d", "liba-abc123.rmeta"]);
    let build = check.replace("--emit=dep-info,metadata", "--emit=dep-info,metadata,link");
    assert!(parse(&words(&build)).unwrap_err().contains("crate type"));
    let proc_macro = "--crate-name a --crate-type proc-macro --emit=dep-info,metadata --out-dir /o /w/lib.rs";
    assert!(parse(&words(proc_macro)).unwrap_err().contains("crate type proc-macro"));
    let bin = "--crate-name a --crate-type lib --crate-type bin --emit=dep-info,metadata --out-dir /o /w/lib.rs";
    assert!(parse(&words(bin)).unwrap_err().contains("crate type"));
}

#[test]
fn a_check_of_a_program_or_of_tests_is_taken_and_what_is_linked_is_not() {
    for kind in ["--crate-type bin", "--test", "--test --crate-type bin"] {
        let check = format!("--crate-name a {kind} --emit=dep-info,metadata --out-dir /o -C extra-filename=-abc123 /w/main.rs");
        let call = parse(&words(&check)).unwrap();
        assert!(!call.test);
        assert_eq!(call.outputs(), ["a-abc123.d", "liba-abc123.rmeta"], "{kind}");
        let build = check.replace("dep-info,metadata", "dep-info,link");
        let why = parse(&words(&build)).unwrap_err();
        assert!(why == "a test program" || why == "crate type bin", "{kind}: {why}");
    }
}

#[test]
fn what_the_cache_cannot_take_passes_through_with_a_reason() {
    let cases = [
        ("--crate-name a --crate-type bin --emit=dep-info,link --out-dir /o /w/main.rs", "crate type bin"),
        ("--crate-name a --crate-type proc-macro --emit=dep-info,link --out-dir /o /w/lib.rs", "crate type proc-macro"),
        ("--crate-name a --crate-type lib --crate-type cdylib --emit=link --out-dir /o /w/lib.rs", "crate type"),
        ("--crate-name a --crate-type lib --emit=link --out-dir /o -C incremental=/tmp/inc /w/lib.rs", "incremental"),
        ("--crate-name a --crate-type lib --emit=link --out-dir /o -C target-cpu=native /w/lib.rs", "cpu"),
        ("--crate-name a --crate-type lib --emit=link --out-dir /o -l static=z /w/lib.rs", "static native"),
        ("--crate-name a --crate-type lib --emit=link -o /o/x.rlib /w/lib.rs", "-o"),
        ("--crate-name a --crate-type lib --emit=asm --out-dir /o /w/lib.rs", "outputs asm"),
        ("--crate-name a --crate-type lib --emit=link --out-dir /o @/tmp/args.txt", "argument file"),
        ("--crate-name a --crate-type lib --emit=link --out-dir /o /w/a.rs /w/b.rs", "no single source"),
        ("--crate-name a --crate-type lib --emit=link /w/lib.rs", "no --out-dir"),
        ("--crate-type lib --emit=link --out-dir /o /w/lib.rs", "no crate name"),
        ("--version", "not a compile"),
        ("--print cfg", "not a compile"),
    ];
    for (line, reason) in cases {
        let why = parse(&words(line)).unwrap_err();
        assert!(why.contains(reason), "{line:?}: {why:?} does not say {reason:?}");
    }
    // a flag that wants a value and has none is an error, not a crash
    assert!(items_of(&words("--crate-name")).is_err());
    assert!(items_of(&words("-C")).is_err());
}

#[test]
fn flags_keep_their_values_and_the_words_they_took() {
    let args = words("-Copt-level=3 -C debuginfo=2 --cfg feature=\"x\" -L dependency=/d --extern a=/p/liba.rlib -Dwarnings src/lib.rs");
    let items = items_of(&args).unwrap();
    let shown: Vec<(String, Option<String>)> = items.iter().map(|i| (i.flag.clone(), i.value.clone())).collect();
    assert_eq!(shown[0], ("-C".to_string(), Some("opt-level=3".to_string())));
    assert_eq!(shown[1], ("-C".to_string(), Some("debuginfo=2".to_string())));
    assert_eq!(shown[3], ("-L".to_string(), Some("dependency=/d".to_string())));
    assert_eq!(shown[4], ("--extern".to_string(), Some("a=/p/liba.rlib".to_string())));
    assert_eq!(shown[5], ("-D".to_string(), Some("warnings".to_string())));
    assert_eq!(shown[6], (String::new(), Some("src/lib.rs".to_string())));
    // the ranges cover the arguments exactly once
    let mut next = 0;
    for item in &items {
        assert_eq!(item.from, next);
        next = item.to;
    }
    assert_eq!(next, args.len());
}

#[test]
fn the_dep_info_file_gives_inputs_and_the_variables_read() {
    let text = "/w/target/debug/deps/liba-abc.rlib: /w/src/lib.rs /w/src/my\\ file.rs /w/src/m.rs\n\
                \n\
                /w/src/lib.rs:\n\
                /w/src/my\\ file.rs:\n\
                # env-dep:CARGO_PKG_NAME=a\n\
                # env-dep:GREETING=hello\\nworld\n\
                # env-dep:NOT_SET\n";
    let info = parse_dep_info(text);
    assert_eq!(info.files, vec!["/w/src/lib.rs", "/w/src/my file.rs", "/w/src/m.rs"]);
    assert_eq!(
        info.env,
        vec![
            ("CARGO_PKG_NAME".to_string(), Some("a".to_string())),
            ("GREETING".to_string(), Some("hello\nworld".to_string())),
            ("NOT_SET".to_string(), None),
        ]
    );
    // a path with a colon in it (a drive) is not cut
    let drive = parse_dep_info("C:\\w\\a.rlib: C:\\w\\src\\lib.rs\n");
    assert_eq!(drive.files, vec!["C:\\w\\src\\lib.rs"]);
}

#[test]
fn paths_of_this_machine_become_words_and_come_back() {
    let mapper = Mapper::new(&[
        ("root", "/home/u/work"),
        ("build", "/home/u/work/target/debug"),
        ("cargo", "/home/u/.cargo"),
        ("sysroot", "/"),
        ("empty", ""),
    ]);
    let text = "error in /home/u/work/target/debug/deps/a.d and /home/u/work/src/lib.rs and /home/u/.cargo/registry/x.rs";
    let stored = mapper.store(text);
    assert!(!stored.contains("/home/u"), "{stored}");
    // the longer prefix wins: the build folder is not 'root' plus a path
    assert!(stored.contains("\u{1}build\u{1}/deps/a.d"), "{stored}");
    assert!(stored.contains("\u{1}root\u{1}/src/lib.rs"), "{stored}");
    assert_eq!(mapper.load(&stored), text);
    // another machine with other places gets its own paths
    let other = Mapper::new(&[("root", "/ci/w"), ("build", "/ci/w/target/debug"), ("cargo", "/ci/.cargo")]);
    assert!(other.load(&stored).starts_with("error in /ci/w/target/debug/deps/a.d"));
    // the root of the disk is no place
    assert_eq!(Mapper::new(&[("sysroot", "/")]).store("/usr/lib"), "/usr/lib");
}

#[test]
fn a_secret_is_found_by_its_name_or_by_being_named() {
    let env = vec![
        ("HOME".to_string(), "/home/u".to_string()),
        ("GITHUB_TOKEN".to_string(), "ghs_abcdefgh123".to_string()),
        ("my_password".to_string(), "hunter2hunter2".to_string()),
        ("SHORT_SECRET".to_string(), "abc".to_string()),
        ("DEPLOY_KEY".to_string(), "key-material-1234".to_string()),
        ("AZCI_SECRET_VARS".to_string(), "DEPLOY_KEY, OTHER".to_string()),
    ];
    let mut found = secret_values(&env);
    found.sort();
    assert_eq!(found, vec!["ghs_abcdefgh123", "hunter2hunter2", "key-material-1234"]);
    assert!(secret_name("AWS_SECRET_ACCESS_KEY"));
    assert!(!secret_name("CARGO_PKG_NAME"));
    assert!(contains_bytes(b"xx ghs_abcdefgh123 yy", b"ghs_abcdefgh123"));
    assert!(!contains_bytes(b"xx", b""));
}

#[test]
fn the_event_log_is_summed_up() {
    let log = "1\thit\ta\t12\tfrom local saved_ms=988\n\
               2\thit\tb\t10\tfrom node b saved_ms=-3\n\
               3\tmiss\tc\t2000\tkept 10 bytes\n\
               4\tskip\td\t1\tcrate type bin\n\
               5\tskip\te\t1\tcrate type proc-macro\n\
               6\tskip\tf\t1\tcrate type bin\n\
               7\tverify-ok\ta\t900\trun 1 of this entry\n\
               8\tverify-bad\tg\t900\tdiffers: libg.rlib\n\
               9\tbad\tg\t5\tnot deterministic: compiled\n\
               10\terror\th\t5\tthe peer is down\n\
               a line that is not one\n";
    let t = tally(log);
    assert_eq!((t.hits, t.misses, t.skips, t.errors), (2, 1, 3, 1));
    assert_eq!((t.verified_ok, t.verified_bad, t.bad_keys), (1, 1, 1));
    assert_eq!(t.saved_ms, 985);
    assert_eq!(t.compile_ms, 2000);
    assert_eq!(t.skip_reasons.get("crate type bin"), Some(&2));
}

// ---- the whole path, with a rustc that is a shell script ----

const FAKE_RUSTC: &str = r#"#!/bin/sh
COUNT='@COUNT@'
if [ "$1" = "-vV" ]; then
  printf 'rustc 1.80.0 (fake 2024-01-01)\nbinary: rustc\nrelease: 1.80.0\nhost: x86_64-fake-linux\n'
  exit 0
fi
if [ "$1" = "--print" ]; then
  echo '@SYSROOT@'
  exit 0
fi
name=''; out=''; extra=''; emit=''; depfile=''; src=''; prev=''; ctype=''
for a in "$@"; do
  case "$prev" in
    --crate-name) name="$a";;
    --crate-type) ctype="$a";;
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
  printf 'x.d: %s %s\n# env-dep:FAKE_VAR=hello\n' "$src" "$(cat "$(dirname "$COUNT")/extra-inputs" 2>/dev/null)" > "$depfile"
  if [ -f "$(dirname "$COUNT")/envdep" ]; then printf '# env-dep:OUT_DIR=%s\n' "$(cat "$(dirname "$COUNT")/envdep")" >> "$depfile"; fi
  exit 0
fi
if [ -z "$emit" ]; then exit 0; fi
if grep -q FAIL "$src"; then echo 'error: it fails' >&2; exit 1; fi
echo x >> "$COUNT"
printf '%s\n' "$*" >> "$(dirname "$COUNT")/calls"
extraword=''
if [ -f "$(dirname "$COUNT")/nondeterministic" ]; then extraword="$(wc -l < "$COUNT")"; fi
body="$name $(cat "$src") $extraword"
if [ -f "$(dirname "$COUNT")/leak" ]; then body="$body $(cat "$(dirname "$COUNT")/leak")"; fi
printf 'rlib %s\n' "$body" > "$out/lib$name$extra.rlib"
printf 'rmeta %s\n' "$body" > "$out/lib$name$extra.rmeta"
if [ "$ctype" = proc-macro ]; then printf 'dylib %s %s\n' "$body" "$out" > "$out/lib$name$extra.dylib"; fi
printf '%s/lib%s%s.rlib: %s\n' "$out" "$name" "$extra" "$src" > "$out/$name$extra.d"
echo "warning: fake compile of $name in $out" >&2
cat "$src" >&2
exit 0
"#;

struct Bench {
    folder: PathBuf,
    _held: Scratch,
    script: String,
    out_dir: PathBuf,
    source: PathBuf,
    config: Config,
    chain: ChainStore,
}

impl Bench {
    fn new(name: &str) -> Bench {
        let held = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-rc-{name}-{}", std::process::id())));
        fs::create_dir_all(held.join("src")).unwrap();
        let folder = fs::canonicalize(&held).unwrap();
        let out_dir = folder.join("target/debug/deps");
        fs::create_dir_all(&out_dir).unwrap();
        let count = folder.join("count");
        fs::write(&count, "").unwrap();
        let script_path = folder.join("fake-rustc.sh");
        // a toolchain of files: the digest of it is part of every key
        let sysroot = folder.join("sysroot");
        fs::create_dir_all(sysroot.join("bin")).unwrap();
        fs::create_dir_all(sysroot.join("lib/rustlib/x86_64-fake-linux/lib")).unwrap();
        fs::write(sysroot.join("bin/rustc"), "the compiler").unwrap();
        fs::write(sysroot.join("lib/librustc_driver-fake.so"), "the compiler as a library").unwrap();
        fs::write(sysroot.join("lib/rustlib/x86_64-fake-linux/lib/libstd-fake.rlib"), "the standard library").unwrap();
        let fake = FAKE_RUSTC.replace("@COUNT@", &count.display().to_string()).replace("@SYSROOT@", &sysroot.display().to_string());
        fs::write(&script_path, fake).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        // a program that was just written can be busy for a moment when another test forks
        for _ in 0..100 {
            if Command::new(&script_path).arg("--print").arg("x").output().is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let source = folder.join("src/lib.rs");
        fs::write(&source, "pub fn a() {}\n").unwrap();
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
                ("MY_TOKEN".to_string(), "supersecretvalue123".to_string()),
            ],
        };
        let chain = ChainStore::new(LocalStore::open(&dir, 1 << 30).unwrap(), Vec::new(), false);
        Bench { script: script_path.display().to_string(), folder, _held: held, out_dir, source, config, chain }
    }

    fn args(&self) -> Vec<String> {
        self.args_in(&self.out_dir)
    }

    fn args_in(&self, out_dir: &Path) -> Vec<String> {
        let mut args = vec![self.script.clone()];
        args.extend(words(&format!(
            "--crate-name a --crate-type lib --emit=dep-info,metadata,link --out-dir {} -C extra-filename=-abc123 --edition=2021 {}",
            out_dir.display(),
            self.source.display()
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

    fn outputs(&self) -> Vec<PathBuf> {
        ["a-abc123.d", "liba-abc123.rmeta", "liba-abc123.rlib"].iter().map(|n| self.out_dir.join(n)).collect()
    }

    fn forget_outputs(&self) {
        for file in self.outputs() {
            let _ = fs::remove_file(file);
        }
    }

    fn source_is(&self, text: &str) {
        fs::write(&self.source, text).unwrap();
    }
}

#[test]
fn a_compile_is_kept_and_the_second_one_is_read_from_the_cache() {
    let b = Bench::new("hit");
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 1);
    assert_eq!(b.events(), vec!["miss"]);
    let first: Vec<Vec<u8>> = b.outputs().iter().map(|f| fs::read(f).unwrap()).collect();
    b.forget_outputs();
    assert_eq!(b.run(), 0);
    // no compile: the files are written from the entry
    assert_eq!(b.compiles(), 1);
    assert_eq!(b.events(), vec!["miss", "hit"]);
    let second: Vec<Vec<u8>> = b.outputs().iter().map(|f| fs::read(f).unwrap()).collect();
    assert_eq!(first, second);
    // the dep-info file names the folder of this build, not a placeholder
    let dep = String::from_utf8(second[0].clone()).unwrap();
    assert!(dep.contains(&b.out_dir.display().to_string()), "{dep}");
    assert!(!dep.contains('\u{1}'), "{dep:?}");
}

#[test]
fn messages_too_long_for_an_entry_are_a_file_of_it_and_are_said_again() {
    let mut b = Bench::new("messages");
    // the compiler of the tests prints its source
    let line = "// a warning of generated code\n";
    b.source_is(&line.repeat(3 * MOST_STDERR_IN_ENTRY / line.len()));
    assert_eq!(b.run(), 0);
    assert_eq!(b.events(), ["miss"]);
    let key = b.chain.local.keys().remove(0);
    let entry = b.chain.local.entry(&key).unwrap().unwrap();
    assert!(entry.stderr.is_empty() && entry.to_json().len() < 64 << 10);
    let file = entry.outputs.iter().find(|output| output.name == MESSAGES).unwrap();
    let data = b.chain.local.blob(&file.blob).unwrap().unwrap();
    let said = messages_of(&cache::Found { blobs: entry.outputs.iter().map(|o| b.chain.local.blob(&o.blob).unwrap().unwrap()).collect(), entry: entry.clone(), from: String::new(), class: "local" }).into_owned();
    assert_eq!(said.as_bytes(), data);
    assert!(said.starts_with("warning: fake compile of a in ") && said.matches(line).count() == 3 * MOST_STDERR_IN_ENTRY / line.len(), "{}", &said[..200]);
    assert!(!said.contains(&b.out_dir.display().to_string()), "the folder of this build is in it");
    b.forget_outputs();
    assert_eq!(b.run(), 0);
    assert_eq!((b.compiles(), b.events()), (1, vec!["miss".to_string(), "hit".to_string()]));
    assert!(b.outputs().iter().all(|file| file.is_file()) && !b.out_dir.join(MESSAGES).exists());
    // compiled again to be compared: other messages are no other result, another file is
    let mut other = entry.clone();
    other.outputs.iter_mut().find(|output| output.name == MESSAGES).unwrap().blob = "x".to_string();
    assert!(differing(&entry, &other).is_empty());
    other.outputs.retain(|output| !output.name.ends_with(".rlib"));
    assert_eq!(differing(&entry, &other), ["liba-abc123.rlib"]);
    assert_eq!(differing(&other, &entry), ["liba-abc123.rlib"]);
    b.config.verify_every = 1;
    assert_eq!(b.run(), 0);
    assert_eq!(b.events().last().map(String::as_str), Some("verify-ok"));
}

#[test]
fn the_crate_that_is_built_is_compiled_directly_and_a_dependency_is_kept() {
    let b = Bench::new("primary");
    let mut primary = b.config.clone();
    primary.env.push(("CARGO_PRIMARY_PACKAGE".to_string(), "1".to_string()));
    assert!(is_primary(&|name| primary.env.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())));
    assert!(!is_primary(&|_| None) && !is_primary(&|_| Some("0".to_string())));
    // the crate cargo was asked to build: rustc runs as it is, and no key, entry, row or line of the log is made
    for round in 1..=2 {
        assert_eq!(run_with(&primary, &b.chain, &b.args()), 0);
        assert_eq!(b.compiles(), round);
        assert!(b.outputs().iter().all(|f| f.exists()));
        assert_eq!(b.chain.local.keys().len(), 0);
        assert!(b.events().is_empty(), "{:?}", b.events());
        assert!(b.config.meta_log().read(crate::clock::now_s()).is_empty());
    }
    // the same crate as a dependency: compiled and kept (a workspace crate stays in the local cache, and the store sends none)
    assert_eq!(b.run(), 0);
    assert_eq!((b.compiles(), b.events()), (3, vec!["miss".to_string()]));
    let keys = b.chain.local.keys();
    assert_eq!(keys.len(), 1);
    assert!(!b.chain.local.entry(&keys[0]).unwrap().unwrap().meta.registry);
    b.forget_outputs();
    assert_eq!(b.run(), 0);
    assert_eq!((b.compiles(), b.events()), (3, vec!["miss".to_string(), "hit".to_string()]));
    // a primary compile next to the entry leaves it as it is
    assert_eq!(run_with(&primary, &b.chain, &b.args()), 0);
    assert_eq!((b.compiles(), b.chain.local.keys().len()), (4, 1));
}

#[test]
fn the_entry_says_who_made_it_and_holds_no_path_of_this_machine() {
    let b = Bench::new("producer");
    assert_eq!(b.run(), 0);
    let keys = b.chain.local.keys();
    assert_eq!(keys.len(), 1);
    let entry = b.chain.local.entry(&keys[0]).unwrap().unwrap();
    assert_eq!(entry.crate_name, "a");
    assert_eq!(entry.scope, "team");
    // an entry may leave the machine: it names no node, no host and no user
    assert_eq!(entry.producer.node, "");
    assert_eq!(entry.meta.edition, "2021");
    assert_eq!(entry.meta.profile, "opt-level=-,debug-assertions=-,lto=-,panic=-");
    assert!(entry.meta.in_files >= 1 && entry.meta.in_bytes > 0);
    assert!(entry.meta.cores >= 1 && !entry.meta.memory.is_empty() && !entry.meta.cpu.is_empty());
    // the source of the test is in a folder of the test, not in the registry of crates.io
    assert!(!entry.meta.registry);
    assert_eq!(entry.producer.rustc, "rustc 1.80.0 (fake 2024-01-01)");
    assert_eq!(entry.producer.os, std::env::consts::OS);
    assert!(!entry.stderr.contains(&b.out_dir.display().to_string()), "{}", entry.stderr);
    assert!(entry.stderr.contains("\u{1}build\u{1}"), "{:?}", entry.stderr);
    for output in &entry.outputs {
        let data = b.chain.local.blob(&output.blob).unwrap().unwrap();
        let text = String::from_utf8_lossy(&data).to_string();
        assert!(!text.contains(&b.out_dir.display().to_string()), "{} holds a path of this machine: {text}", output.name);
    }
}

#[test]
fn a_miss_and_a_hit_each_add_a_row_and_a_compile_too_quick_to_keep_is_a_sample() {
    let b = Bench::new("rows");
    assert_eq!(b.run(), 0);
    b.forget_outputs();
    assert_eq!(b.run(), 0);
    let rows = b.config.meta_log().read(crate::clock::now_s());
    assert_eq!(rows.len(), 2, "{rows:?}");
    let (compile, hit) = (&rows[0], &rows[1]);
    assert_eq!((compile.event, compile.kept, compile.crate_name.as_str()), (cache_meta::Event::Compile, true, "a"));
    assert_eq!((hit.event, hit.from.as_str(), hit.key == compile.key), (cache_meta::Event::Hit, "local", true));
    // the hit says what the entry took to compile and what the hit took; the difference is the time it saved
    assert_eq!(hit.compile_ms, compile.compile_ms);
    assert!(compile.out_bytes > 0 && compile.meta.in_files >= 1);
    let text = fs::read_to_string(b.config.meta_log().read_file_for_test(crate::clock::now_s())).unwrap();
    for place in [b.folder.display().to_string()] {
        assert!(!text.contains(&place), "{place} in {text}");
    }
    // a compile under the least time is not kept, and is measured all the same
    let quick = Bench::new("rows-quick");
    let mut config = quick.config.clone();
    config.min_compile_ms = u64::MAX;
    assert_eq!(run_with(&config, &quick.chain, &quick.args()), 0);
    assert_eq!(quick.chain.local.keys().len(), 0);
    let rows = config.meta_log().read(crate::clock::now_s());
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].event, rows[0].kept), (cache_meta::Event::Compile, false));
}

#[test]
fn the_cache_is_on_unless_it_is_turned_off_and_a_measurement_alone_leaves_it_off() {
    let with = |pairs: &[(&str, &str)]| {
        let owned: Vec<(String, String)> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        move |name: &str| owned.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
    };
    assert!(cache_enabled(&with(&[])));
    assert!(cache_enabled(&with(&[("AZCI_RUSTC_CACHE", "1")])));
    assert!(cache_enabled(&with(&[("AZCI_RUSTC_CACHE", "")])));
    assert!(!cache_enabled(&with(&[("AZCI_RUSTC_CACHE", "off")])));
    assert!(!cache_enabled(&with(&[("AZCI_RUSTC_CACHE", "0")])));
    // the measurement alone: the compiler runs as it is
    assert!(!cache_enabled(&with(&[("AZCI_RUSTC_MEASURE", "/m/file")])));
    assert!(cache_enabled(&with(&[("AZCI_RUSTC_MEASURE", "/m/file"), ("AZCI_RUSTC_CACHE", "1")])));
}

#[test]
fn another_source_is_another_key() {
    let b = Bench::new("source");
    assert_eq!(b.run(), 0);
    b.source_is("pub fn changed() {}\n");
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 2);
    assert_eq!(b.events(), vec!["miss", "miss"]);
    assert_eq!(b.chain.local.keys().len(), 2);
    // the first source again: found, not compiled
    b.source_is("pub fn a() {}\n");
    b.forget_outputs();
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 2);
    assert_eq!(b.events(), vec!["miss", "miss", "hit"]);
}

#[test]
fn two_toolchains_that_say_the_same_version_but_hold_other_code_do_not_share_an_entry() {
    let b = Bench::new("toolchain");
    let std = b.folder.join("sysroot/lib/rustlib/x86_64-fake-linux/lib/libstd-fake.rlib");
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 1);
    b.forget_outputs();
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 1, "the same toolchain: a hit");
    // the same `rustc -vV` line, another standard library: a miss, a compile and a second entry
    fs::write(&std, "a standard library built with other flags").unwrap();
    b.forget_outputs();
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 2, "another toolchain: compiled");
    assert_eq!(b.chain.local.keys().len(), 2);
    // the first one back: the entry of the first is read again, though the file has a new time
    fs::write(&std, "the standard library").unwrap();
    b.forget_outputs();
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 2, "the first toolchain again: a hit");
    // each entry says which toolchain made it, and the two are not the same
    let mut seen: Vec<String> = b.chain.local.keys().iter().map(|k| b.chain.local.entry(k).unwrap().unwrap().toolchain).collect();
    assert!(seen.iter().all(|t| cache::valid_id(t)), "{seen:?}");
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), 2);
}

#[test]
fn a_toolchain_that_cannot_be_read_is_no_toolchain_and_the_compile_is_passed_on_with_the_reason() {
    let b = Bench::new("no-toolchain");
    fs::remove_file(b.folder.join("sysroot/bin/rustc")).unwrap();
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 1);
    assert!(b.chain.local.keys().is_empty());
    let log = fs::read_to_string(&b.config.log).unwrap();
    assert!(log.contains("the toolchain: ") && log.contains("holds no bin/rustc"), "{log}");
}

#[test]
fn another_scope_does_not_read_the_entry() {
    let mut b = Bench::new("scope");
    assert_eq!(b.run(), 0);
    b.config.scope = "run-77".to_string();
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 2);
    assert_eq!(b.events(), vec!["miss", "miss"]);
    // the scope is part of the key: the run's own entry did not replace the team's
    assert_eq!(b.chain.local.keys().len(), 2);
    b.config.scope = "team".to_string();
    b.forget_outputs();
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 2);
}

#[test]
fn a_hit_chosen_by_the_sample_is_compiled_again_and_compared() {
    let mut b = Bench::new("verify");
    assert_eq!(b.run(), 0);
    b.config.verify_every = 1;
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 2);
    assert_eq!(b.events(), vec!["miss", "verify-ok"]);
    let keys = b.chain.local.keys();
    assert_eq!(b.chain.local.entry(&keys[0]).unwrap().unwrap().verified, 1);
    // never: the entry is replayed
    b.config.verify_every = 0;
    b.forget_outputs();
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 2);
}

#[test]
fn an_entry_with_an_extra_file_is_a_miss_and_the_extra_file_stays_out_of_the_out_folder() {
    let b = Bench::new("extra-file");
    assert_eq!(b.run(), 0);
    let keys = b.chain.local.keys();
    let mut entry = b.chain.local.entry(&keys[0]).unwrap().unwrap();
    let data = b"a library that a later rustc would load".to_vec();
    b.chain.local.put_blob(&cache::blob_id(&data), &data).unwrap();
    entry.outputs.push(cache::Output { name: "libx.so".to_string(), blob: cache::blob_id(&data), size: data.len() as u64 });
    b.chain.local.put_entry(&keys[0], &entry).unwrap();
    b.forget_outputs();
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 2, "the compile ran");
    assert!(!b.out_dir.join("libx.so").exists(), "the extra file reached the out folder");
    assert_eq!(b.events()[..2], ["miss", "error"]);
    let log = fs::read_to_string(&b.config.log).unwrap();
    assert!(log.contains("the entry holds a-abc123.d, liba-abc123.rlib, liba-abc123.rmeta, libx.so where this compile writes a-abc123.d, liba-abc123.rlib, liba-abc123.rmeta: it is compiled instead"), "{log}");
    for file in b.outputs() {
        assert!(file.exists(), "{}", file.display());
    }
}

#[test]
fn an_entry_that_lacks_a_file_of_this_compile_is_a_miss() {
    let b = Bench::new("missing-file");
    assert_eq!(b.run(), 0);
    let keys = b.chain.local.keys();
    let mut entry = b.chain.local.entry(&keys[0]).unwrap().unwrap();
    entry.outputs.retain(|o| !o.name.ends_with(".rmeta"));
    b.chain.local.put_entry(&keys[0], &entry).unwrap();
    b.forget_outputs();
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 2, "the compile ran");
    assert_eq!(b.events()[..2], ["miss", "error"]);
    for file in b.outputs() {
        assert!(file.exists(), "{}", file.display());
    }
}

#[test]
fn a_result_that_differs_marks_the_entry_bad_and_is_never_used_again() {
    let mut b = Bench::new("bad");
    fs::write(b.folder.join("nondeterministic"), "").unwrap();
    assert_eq!(b.run(), 0);
    b.config.verify_every = 1;
    assert_eq!(b.run(), 0);
    assert_eq!(b.events(), vec!["miss", "verify-bad"]);
    let keys = b.chain.local.keys();
    assert!(b.chain.local.entry(&keys[0]).unwrap().unwrap().bad);
    assert_eq!(b.chain.local.usage().bad, 1);
    // from now on this key is compiled, with a note in the log
    b.config.verify_every = 0;
    let before = b.compiles();
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), before + 1);
    assert_eq!(b.events(), vec!["miss", "verify-bad", "bad"]);
}

#[test]
fn a_compile_that_fails_is_not_kept_and_its_code_is_passed_on() {
    let b = Bench::new("fail");
    b.source_is("this will FAIL\n");
    assert_eq!(b.run(), 1);
    assert_eq!(b.compiles(), 0);
    assert_eq!(b.chain.local.keys().len(), 0);
    assert!(!b.events().contains(&"miss".to_string()));
}

#[test]
fn a_value_of_a_secret_variable_in_a_result_keeps_the_entry_out_of_the_cache() {
    let b = Bench::new("secret");
    b.source_is("const T: &str = \"supersecretvalue123\";\n");
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 1);
    assert_eq!(b.chain.local.keys().len(), 0);
    assert_eq!(b.events(), vec!["skip"]);
    let log = fs::read_to_string(&b.config.log).unwrap();
    assert!(!log.contains("supersecretvalue123"), "the log holds the value: {log}");
    assert!(log.contains("secret variable"), "{log}");
}

#[test]
fn what_the_cache_cannot_take_is_compiled_and_logged() {
    let b = Bench::new("skip");
    let mut args = vec![b.script.clone()];
    args.extend(words(&format!(
        "--crate-name tool --crate-type bin --emit=dep-info,link --out-dir {} -C extra-filename=-1 {}",
        b.out_dir.display(),
        b.source.display()
    )));
    assert_eq!(run_with(&b.config, &b.chain, &args), 0);
    assert_eq!(b.compiles(), 1);
    assert_eq!(b.chain.local.keys().len(), 0);
    assert_eq!(b.events(), vec!["skip"]);
    let log = fs::read_to_string(&b.config.log).unwrap();
    assert!(log.contains("crate type bin"), "{log}");
}

#[test]
fn a_peer_that_has_the_entry_saves_the_compile() {
    let b = Bench::new("peer");
    // a second machine: its own store, reached through the request handler
    let there = b.folder.join("there");
    let theirs = LocalStore::open(&there, 1 << 30).unwrap();
    assert_eq!(b.run(), 0);
    let keys = b.chain.local.keys();
    let entry = b.chain.local.entry(&keys[0]).unwrap().unwrap();
    for output in &entry.outputs {
        theirs.put_blob(&output.blob, &b.chain.local.blob(&output.blob).unwrap().unwrap()).unwrap();
    }
    theirs.put_entry(&keys[0], &entry).unwrap();
    // a build on a machine with an empty cache of its own
    let mut other = Bench::new("peer-other");
    other.config.log = other.folder.join("cache/events.log");
    // the same source in the same place is needed for the same key: reuse the first bench's files
    other.source = b.source.clone();
    other.out_dir = b.out_dir.clone();
    other.script = b.script.clone();
    struct Near(LocalStore);
    impl Transport for Near {
        fn name(&self) -> String {
            "node near".to_string()
        }
        fn call(&self, op: &str, args: &[String], input: &[u8]) -> Result<Vec<u8>, String> {
            serve(&self.0, op, args, input)
        }
    }
    other.chain = ChainStore::new(
        LocalStore::open(&other.folder.join("cache"), 1 << 30).unwrap(),
        vec![Box::new(RemoteStore::new(Box::new(Near(LocalStore::open(&there, 1 << 30).unwrap()))))],
        false,
    );
    b.forget_outputs();
    let count = b.compiles();
    assert_eq!(other.run(), 0);
    assert_eq!(b.compiles(), count, "the peer had the entry, nothing was compiled");
    assert_eq!(other.events(), vec!["hit"]);
    let log = fs::read_to_string(&other.config.log).unwrap();
    assert!(log.contains("from node near"));
    // the hit says where its time went, and the number the tally reads stays last
    for part in ["lookups=1", "prepare_ms=", "lookup_ms=", "peer_blobs_ms=", "replay_ms="] {
        assert!(log.contains(part), "{part} is in {log}");
    }
    assert_eq!(tally(&log).hits, 1);
    assert!(log.trim_end().rsplit(' ').next().unwrap().starts_with("saved_ms="));
    assert_eq!(other.chain.local.keys().len(), 1);
}

/// A store of the internet that has every entry of a key and every file, for the reader of a pool.
struct Both {
    entries: Vec<cache::Entry>,
    files: Vec<(String, Vec<u8>)>,
}

impl cache::CacheStore for Both {
    fn label(&self) -> String {
        "cache.test".to_string()
    }

    fn trusted(&self) -> bool {
        false
    }

    fn entry(&self, _key: &str) -> Result<Option<cache::Entry>, String> {
        Ok(self.entries.first().cloned())
    }

    fn entries(&self, _key: &str) -> Result<Vec<cache::Entry>, String> {
        Ok(self.entries.clone())
    }

    fn blob(&self, id: &str) -> Result<Option<Vec<u8>>, String> {
        Ok(self.files.iter().find(|(name, _)| name == id).map(|(_, data)| data.clone()))
    }

    fn put_blob(&self, _id: &str, _data: &[u8]) -> Result<(), String> {
        Err("read only".to_string())
    }

    fn put_entry(&self, _key: &str, _entry: &cache::Entry) -> Result<(), String> {
        Err("read only".to_string())
    }
}

/// A machine of its own that compiles the files of `first`: its own cache folder and, when `key_file` is given, its own node key.
fn machine_of(
    first: &Bench,
    name: &str,
    key_file: Option<&Path>,
    quorum: usize,
    pool: Option<cache_trust::Pool>,
    peers: Vec<Box<dyn cache::CacheStore>>,
) -> Bench {
    let mut other = Bench::new(name);
    other.config.log = other.folder.join("cache/events.log");
    // the entries of the pool are of the scope of the pool
    other.config.scope = cache::POOL_SCOPE.to_string();
    // the same source in the same place is needed for the same key
    other.source = first.source.clone();
    other.out_dir = first.out_dir.clone();
    other.script = first.script.clone();
    let local = LocalStore::open(&other.folder.join("cache"), 1 << 30).unwrap();
    other.chain = ChainStore::new(local, peers, false)
        .with_trust(cache_trust::Trust::new(quorum, key_file.map(Path::to_path_buf), pool.map_or(Err("none".to_string()), Ok)));
    other
}

#[test]
fn a_proc_macro_that_reads_an_untracked_variable_gives_two_machines_two_results_and_the_pool_uses_neither() {
    // the macro reads something cargo does not track (the name of the host, the time): the key is the same on both machines, the files
    // are not. The fake compiler puts the content of the file `leak` into its output: that is the variable.
    let first = Bench::new("untracked");
    let (key_a, key_b) = (first.folder.join("node-a.key"), first.folder.join("node-b.key"));
    let (signing_a, signing_b) = (cache_trust::create_node_key(&key_a).unwrap(), cache_trust::create_node_key(&key_b).unwrap());
    let a = machine_of(&first, "untracked-a", Some(&key_a), 1, None, Vec::new());
    let b = machine_of(&first, "untracked-b", Some(&key_b), 1, None, Vec::new());
    let leak = first.folder.join("leak");
    fs::write(&leak, "host alpha").unwrap();
    assert_eq!(a.run(), 0);
    fs::write(&leak, "host beta").unwrap();
    a.forget_outputs();
    assert_eq!(b.run(), 0);
    assert_eq!(b.events(), vec!["miss"], "the machine has no entry of its own");
    let (keys_a, keys_b) = (a.chain.local.keys(), b.chain.local.keys());
    assert_eq!((keys_a.len(), keys_b.len()), (1, 1));
    assert_eq!(keys_a, keys_b, "one key: the variable is no part of it");
    let key = keys_a[0].clone();
    let (entry_a, entry_b) = (a.chain.local.entry(&key).unwrap().unwrap(), b.chain.local.entry(&key).unwrap().unwrap());
    assert_eq!(entry_a.signer.as_ref().unwrap().key_id, signing_a.key_id());
    assert_eq!(entry_b.signer.as_ref().unwrap().key_id, signing_b.key_id());
    let files = |entry: &cache::Entry, from: &Bench| -> Vec<(String, Vec<u8>)> {
        entry.outputs.iter().map(|o| (o.blob.clone(), from.chain.local.blob(&o.blob).unwrap().unwrap())).collect()
    };
    let (files_a, files_b) = (files(&entry_a, &a), files(&entry_b, &b));
    assert_ne!(files_a, files_b, "the two results differ");

    // a third machine reads the pool, two signers asked for: they do not agree, so neither entry is used and the machine compiles
    let pool = cache_trust::Pool::new(1, 100, &[signing_a.verify_keys(), signing_b.verify_keys()]);
    let mut all = files_a.clone();
    all.extend(files_b);
    let both = Both { entries: vec![entry_a, entry_b], files: all };
    let c = machine_of(&first, "untracked-c", None, 2, Some(pool), vec![Box::new(both)]);
    fs::write(&leak, "host gamma").unwrap();
    first.forget_outputs();
    let before = first.compiles();
    assert_eq!(c.run(), 0);
    assert_eq!(first.compiles(), before + 1, "the machine compiled: no entry of the pool was used");
    let made = fs::read_to_string(&first.outputs()[2]).unwrap();
    assert!(made.contains("host gamma") && !made.contains("alpha") && !made.contains("beta"), "{made}");
    assert_eq!(c.chain.local.usage().bad, 1, "the key is bad here: nobody takes either entry");
    let log = fs::read_to_string(&c.config.log).unwrap();
    assert!(log.contains("\tbad\ta\t") && log.contains("not deterministic: compiled"), "{log}");
    // and the next compile of the key does not take an entry either
    first.forget_outputs();
    assert_eq!(c.run(), 0);
    assert_eq!(first.compiles(), before + 2);
}

#[test]
fn source_date_epoch_is_part_of_the_key_when_it_is_set_and_the_clock_and_the_time_zone_are_not() {
    // measured on the build box (a crate set of 23 rlibs and 2 proc macros built twice, five minutes apart, with another SOURCE_DATE_EPOCH, TZ
    // and host name): no file of a registry crate differs. rustc does not read the variable; a crate that does is another key.
    let mut b = Bench::new("source-date-epoch");
    let key = |b: &Bench| prepare(&b.config, &b.args()).unwrap().key;
    let unset = key(&b);
    for (name, value) in [("TZ", "Asia/Tokyo"), ("HOSTNAME", "build-box-2"), ("LANG", "de_DE.UTF-8")] {
        b.config.env.push((name.to_string(), value.to_string()));
    }
    assert_eq!(key(&b), unset, "the time zone, the host name and the language are no part of the key");
    b.config.env.push(("SOURCE_DATE_EPOCH".to_string(), "1700000000".to_string()));
    let set = key(&b);
    assert_ne!(set, unset);
    assert_eq!(key(&b), set, "the same value, the same key");
    b.config.env.last_mut().unwrap().1 = "1700000001".to_string();
    assert_ne!(key(&b), set, "another value, another key");
}

#[test]
fn a_build_script_that_reads_the_clock_or_the_host_name_changes_the_key_of_the_crate_that_reads_its_output() {
    // the build script of a crate wrote a file into its OUT_DIR (a build time, a host name) and the crate includes it: the file is an
    // input of the compile, so a build script that wrote another text is another key. The same text is the same key.
    let b = Bench::new("build-script");
    let out = b.folder.join("target/debug/build/a/h1/out");
    fs::create_dir_all(&out).unwrap();
    fs::write(b.folder.join("envdep"), out.display().to_string()).unwrap();
    // the dep-info the fake compiler writes lists the source; a file the build script made is listed the way rustc lists an included file
    fs::write(b.folder.join("extra-inputs"), out.join("built.rs").display().to_string()).unwrap();
    let key_with = |text: &str| {
        fs::write(out.join("built.rs"), text).unwrap();
        fs::write(&b.source, format!("pub fn a() {{}}\ninclude!(\"{}\");\n", out.join("built.rs").display())).unwrap();
        prepare(&b.config, &b.args()).unwrap().key
    };
    let first = key_with("pub const BUILT: &str = \"SOURCE_DATE_EPOCH=1700000000\";\n");
    assert_eq!(first, key_with("pub const BUILT: &str = \"SOURCE_DATE_EPOCH=1700000000\";\n"), "the same output, the same key");
    assert_ne!(first, key_with("pub const BUILT: &str = \"SOURCE_DATE_EPOCH=1700000001\";\n"), "another clock");
    assert_ne!(first, key_with("pub const BUILT: &str = \"host=build-box-2\";\n"), "another host name");
}

#[test]
fn the_folder_of_the_build_is_found_in_both_layouts_of_cargo() {
    assert_eq!(build_folder("/w/target/debug/deps"), "/w/target/debug");
    assert_eq!(build_folder("/w/target/prod-release/build/serde/776c9d2d71caffa2/out"), "/w/target/prod-release");
    assert_eq!(build_folder("/w/target/x86_64-unknown-linux-gnu/debug/deps"), "/w/target/x86_64-unknown-linux-gnu/debug");
    // a folder called build above the target is not the layout
    assert_eq!(build_folder("/home/build/proj/target/debug/deps"), "/home/build/proj/target/debug");
    assert_eq!(build_folder("/w/target/debug/build/build/ab12/out"), "/w/target/debug");
    assert_eq!(build_folder("/odd"), "/odd");
}

#[test]
fn a_crate_that_reads_the_folder_of_its_build_script_hits_in_another_target_folder() {
    let b = Bench::new("outdir");
    fs::write(b.folder.join("envdep"), b.folder.join("target/debug/build/a/h1/out").display().to_string()).unwrap();
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 1);
    // the same source, another target folder: the folder of the build script is another one too
    let other = b.folder.join("target-b/debug/deps");
    fs::create_dir_all(&other).unwrap();
    fs::write(b.folder.join("envdep"), b.folder.join("target-b/debug/build/a/h1/out").display().to_string()).unwrap();
    assert_eq!(run_with(&b.config, &b.chain, &b.args_in(&other)), 0);
    assert_eq!(b.compiles(), 1, "no second compile");
    assert_eq!(b.events(), vec!["miss", "hit"]);
    assert_eq!(b.chain.local.keys().len(), 1);
    for name in ["a-abc123.d", "liba-abc123.rmeta", "liba-abc123.rlib"] {
        assert!(other.join(name).is_file(), "{name}");
    }
    let dep = fs::read_to_string(other.join("a-abc123.d")).unwrap();
    assert!(dep.contains(&other.display().to_string()) && !dep.contains("target/debug"), "{dep}");
}

#[test]
fn a_crate_whose_files_hold_the_path_is_kept_for_that_path_only() {
    let b = Bench::new("leak");
    let first = b.folder.join("target/debug/build/a/h1/out").display().to_string();
    fs::write(b.folder.join("envdep"), &first).unwrap();
    // the compiler left the folder of this build in the library
    fs::write(b.folder.join("leak"), b.out_dir.display().to_string()).unwrap();
    assert_eq!(b.run(), 0);
    assert_eq!(b.events(), vec!["miss"]);
    assert_eq!(b.chain.local.keys().len(), 1);
    let other = b.folder.join("target-b/debug/deps");
    fs::create_dir_all(&other).unwrap();
    fs::write(b.folder.join("envdep"), b.folder.join("target-b/debug/build/a/h1/out").display().to_string()).unwrap();
    fs::write(b.folder.join("leak"), other.display().to_string()).unwrap();
    assert_eq!(run_with(&b.config, &b.chain, &b.args_in(&other)), 0);
    assert_eq!(b.compiles(), 2, "another place compiles");
    assert_eq!(b.chain.local.keys().len(), 2);
    // the first place finds its own entry
    fs::write(b.folder.join("envdep"), &first).unwrap();
    b.forget_outputs();
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 2);
    assert_eq!(b.events().last().map(String::as_str), Some("hit"));
}

#[test]
fn files_that_hold_a_path_are_kept_for_that_path_only() {
    let b = Bench::new("leak-none");
    fs::write(b.folder.join("leak"), b.out_dir.display().to_string()).unwrap();
    assert_eq!(b.run(), 0);
    assert_eq!(b.events(), vec!["miss"]);
    let kept = b.chain.local.keys();
    assert_eq!(kept.len(), 1);
    let p = prepare(&b.config, &b.args()).unwrap();
    assert_eq!(kept[0], p.all_key, "a place of the build is kept under the key with every place");
    // the same place finds it, another one does not
    b.forget_outputs();
    assert_eq!(b.run(), 0);
    assert_eq!(b.events().last().map(String::as_str), Some("hit"));
    let other = b.folder.join("target-b/debug/deps");
    fs::create_dir_all(&other).unwrap();
    fs::write(b.folder.join("leak"), other.display().to_string()).unwrap();
    assert_eq!(run_with(&b.config, &b.chain, &b.args_in(&other)), 0);
    assert_eq!(b.compiles(), 2);
    assert_eq!(b.chain.local.keys().len(), 2);
}

#[test]
fn files_that_hold_only_the_cargo_home_are_kept_for_every_checkout_of_that_cargo_home() {
    let mut b = Bench::new("leak-cargo");
    fs::write(b.folder.join("leak"), "/nonexistent-home/.cargo/registry/src/index/x-1.0/src/lib.rs").unwrap();
    assert_eq!(b.run(), 0);
    let p = prepare(&b.config, &b.args()).unwrap();
    assert_eq!(b.chain.local.keys(), vec![p.cargo_key.clone()]);
    assert!(b.events().last().is_some_and(|e| e == "miss"));
    // the same cargo home hits, whatever else changes: here the target folder
    let other = b.folder.join("target-b/debug/deps");
    fs::create_dir_all(&other).unwrap();
    assert_eq!(run_with(&b.config, &b.chain, &b.args_in(&other)), 0);
    assert_eq!(b.compiles(), 1);
    assert_eq!(b.events().last().map(String::as_str), Some("hit"));
    // another cargo home compiles and keeps its own
    b.config.env.retain(|(k, _)| k != "HOME");
    b.config.env.push(("HOME".to_string(), "/other-home".to_string()));
    fs::write(b.folder.join("leak"), "/other-home/.cargo/registry/src/index/x-1.0/src/lib.rs").unwrap();
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 2);
    assert_eq!(b.chain.local.keys().len(), 2);
}

#[test]
fn the_flags_that_fix_the_places_name_the_longest_place_last() {
    let b = Bench::new("remap");
    let mut p = prepare(&b.config, &b.args()).unwrap();
    p.root = "/home/u/w".to_string();
    p.cargo_home = "/home/u/.cargo".to_string();
    p.build = "/home/u/w/target/prod-release".to_string();
    p.target = Some("/home/u/w/target".to_string());
    let flags = remap_flags(&p);
    assert_eq!(
        flags,
        [
            "--remap-path-prefix",
            "/home/u/w=/work",
            "--remap-path-prefix",
            "/home/u/.cargo=/cargo",
            "--remap-path-prefix",
            "/home/u/w/target=/work/target",
            "--remap-path-prefix",
            "/home/u/w/target/prod-release=/work/target/prod-release"
        ]
    );
    // a guest that sees the checkout at /work has its fixed names already: they are no place of this machine
    p.root = "/work".to_string();
    p.cargo_home = "/tmp/.cargo".to_string();
    p.build = "/work/target/debug".to_string();
    p.target = None;
    assert!(!holds_a_place(&p, &[b"/work/src/lib.rs /work/target/debug/x".to_vec()]));
    assert!(holds_a_place(&p, &[b"in /tmp/.cargo/registry".to_vec()]));
}

#[test]
fn the_place_a_result_holds_is_named_with_the_file_and_the_bytes_around_it() {
    let b = Bench::new("placeheld");
    let mut p = prepare(&b.config, &b.args()).unwrap();
    p.root = "/home/u/w".to_string();
    p.cargo_home = "/home/u/.cargo".to_string();
    p.build = "/home/u/w/target/debug".to_string();
    p.target = None;
    let names = vec!["a.rmeta".to_string(), "b.rlib".to_string()];
    let said = place_held(&p, &[b"nothing".to_vec(), b"see /home/u/.cargo/registry/f.rs\x00 here".to_vec()], &names).unwrap();
    assert!(said.starts_with("/home/u/.cargo in b.rlib at byte 4: see /home/u/.cargo/registry/f.rs."), "{said}");
    assert!(place_held(&p, &[b"/work/x and /cargo/y".to_vec()], &names).is_none());
}

/// The compile of a proc macro `m` in `b`: the library `libm-m1.dylib` next to its source, which holds the build folder.
fn macro_args(b: &Bench, out_dir: &Path) -> Vec<String> {
    let mut args = vec![b.script.clone()];
    args.extend(words(&format!(
        "--crate-name m --crate-type proc-macro --emit=dep-info,link --out-dir {} -C extra-filename=-m1 --edition=2021 {}",
        out_dir.display(),
        b.source.display()
    )));
    args
}

#[test]
fn a_proc_macro_is_read_for_its_key_and_is_still_no_library_for_the_cache() {
    let args = words("--crate-name m --crate-type proc-macro --emit=dep-info,link --out-dir /o -C extra-filename=-m1 /w/lib.rs");
    assert!(parse(&args).unwrap_err().contains("crate type proc-macro"));
    assert_eq!(parse_for(&args, true).unwrap().crate_name, "m");
    assert!(is_macro_compile(&[vec!["rustc".to_string()], args.clone()].concat()));
    assert!(!is_macro_compile(&words(&format!("rustc {LIB}"))));
    assert!(!is_macro_compile(&words("rustc -vV")));
    // a crate that lists more than the macro is no macro build
    assert!(parse_for(&words("--crate-name m --crate-type proc-macro --crate-type lib --emit=link --out-dir /o /w/lib.rs"), true).is_err());
}

#[test]
fn the_key_of_a_macro_lies_next_to_its_library_and_only_next_to_a_library() {
    assert_eq!(macro_key_file(Path::new("/o/libm-m1.dylib")), Some(PathBuf::from("/o/libm-m1.azci-key")));
    assert_eq!(macro_key_file(Path::new("/o/libm-m1.so")), Some(PathBuf::from("/o/libm-m1.azci-key")));
    assert_eq!(macro_key_file(Path::new("/o/m-m1.dll")), Some(PathBuf::from("/o/m-m1.azci-key")));
    assert_eq!(macro_key_file(Path::new("/o/libm-m1.rlib")), None);
    assert_eq!(macro_key_file(Path::new("/o/noextension")), None);
    assert_eq!(macro_key(Path::new("/o/does-not-exist.dylib")), None);
}

#[test]
fn a_proc_macro_is_compiled_here_with_the_names_for_the_places_and_its_key_is_kept_next_to_it() {
    let b = Bench::new("macro");
    assert_eq!(run_with(&b.config, &b.chain, &macro_args(&b, &b.out_dir)), 0);
    assert_eq!(b.compiles(), 1);
    // no entry is kept, and the skip is logged with its reason
    assert_eq!(b.chain.local.keys().len(), 0);
    assert!(fs::read_to_string(&b.config.log).unwrap().contains("crate type proc-macro"));
    // the compile got the flags that give the places their fixed names
    let calls = fs::read_to_string(b.folder.join("calls")).unwrap();
    assert!(calls.contains("--remap-path-prefix") && calls.contains("=/work"), "{calls}");
    // the key is a valid id and lies next to the library
    let key = macro_key(&b.out_dir.join("libm-m1.dylib")).expect("a key next to the library");
    assert!(cache::valid_id(&key), "{key}");
    // the same macro built in another target folder has the same key, and a library with other bytes
    let other_out = b.folder.join("other/target/debug/deps");
    fs::create_dir_all(&other_out).unwrap();
    assert_eq!(run_with(&b.config, &b.chain, &macro_args(&b, &other_out)), 0);
    let other = macro_key(&other_out.join("libm-m1.dylib")).unwrap();
    assert_eq!(key, other, "the key is what the macro was made from, not the folder it was built in");
    let bytes = |dir: &Path| fs::read(dir.join("libm-m1.dylib")).unwrap();
    assert_ne!(bytes(&b.out_dir), bytes(&other_out), "the two libraries differ in the bytes that hold the build folder");
}

#[test]
fn a_crate_that_uses_a_macro_is_keyed_by_the_key_of_the_macro_and_not_by_the_bytes_of_its_library() {
    let b = Bench::new("macro-user");
    assert_eq!(run_with(&b.config, &b.chain, &macro_args(&b, &b.out_dir)), 0);
    let library = b.out_dir.join("libm-m1.dylib");
    let mut args = b.args();
    args.push("--extern".to_string());
    args.push(format!("m={}", library.display()));
    assert_eq!(run_with(&b.config, &b.chain, &args), 0);
    assert_eq!(b.compiles(), 2, "the macro and the crate");
    // the library is built again in another folder: other bytes, the same key next to it
    b.forget_outputs();
    fs::write(&library, "a library with the other folder in it\n").unwrap();
    assert_eq!(run_with(&b.config, &b.chain, &args), 0);
    assert_eq!(b.compiles(), 2, "a hit: the bytes of the macro library are not in the key");
    assert!(b.events().iter().any(|e| e == "hit"), "{:?}", b.events());
    // the macro made from other inputs has another key, and the crate is compiled again
    let key_file = macro_key_file(&library).unwrap();
    fs::write(&key_file, format!("{}\n", cache::id_of(HashRole::Id, &[b"another macro"]))).unwrap();
    b.forget_outputs();
    assert_eq!(run_with(&b.config, &b.chain, &args), 0);
    assert_eq!(b.compiles(), 3);
    // a library without a key next to it is named by its bytes, as before
    fs::remove_file(&key_file).unwrap();
    b.forget_outputs();
    assert_eq!(run_with(&b.config, &b.chain, &args), 0);
    assert_eq!(b.compiles(), 4);
    fs::write(&library, "yet another library\n").unwrap();
    b.forget_outputs();
    assert_eq!(run_with(&b.config, &b.chain, &args), 0);
    assert_eq!(b.compiles(), 5);
}

#[test]
fn the_least_compile_time_is_read_from_the_environment_and_capped() {
    assert_eq!(min_compile_ms(None), MIN_COMPILE_MS);
    assert_eq!(min_compile_ms(Some("")), MIN_COMPILE_MS);
    assert_eq!(min_compile_ms(Some(" 250 ")), 250);
    assert_eq!(min_compile_ms(Some("0")), 0);
    assert_eq!(min_compile_ms(Some("60000")), MOST_MIN_COMPILE_MS);
    assert_eq!(min_compile_ms(Some("60001")), MOST_MIN_COMPILE_MS);
    assert_eq!(min_compile_ms(Some("99999999999999999999999")), MIN_COMPILE_MS);
    assert_eq!(min_compile_ms(Some("-5")), MIN_COMPILE_MS);
    assert_eq!(min_compile_ms(Some("fast")), MIN_COMPILE_MS);
}

#[test]
fn a_compile_that_is_quicker_than_a_hit_is_not_kept_and_the_log_says_why() {
    let mut b = Bench::new("cheap");
    b.config.min_compile_ms = 60_000;
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 1);
    assert_eq!(b.chain.local.keys().len(), 0, "no entry is kept");
    let log = fs::read_to_string(&b.config.log).unwrap();
    assert!(log.contains("\tskip\ta\t") && log.contains("not kept") && log.contains("60000 ms"), "{log}");
    // the next build compiles again: there is no entry to read
    b.forget_outputs();
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 2);
    // with 0 every compile is kept, and the second one is read from the cache
    b.config.min_compile_ms = 0;
    b.forget_outputs();
    assert_eq!(b.run(), 0);
    assert_eq!(b.chain.local.keys().len(), 1);
    b.forget_outputs();
    assert_eq!(b.run(), 0);
    assert_eq!(b.compiles(), 3, "the third run is a hit");
}

/// A store of the internet that leaves the entry of every key out, because its files take longer to fetch than they took to compile.
struct Slow {
    notes: std::cell::RefCell<Vec<String>>,
}

impl cache::CacheStore for Slow {
    fn label(&self) -> String {
        "cache.test".to_string()
    }

    fn trusted(&self) -> bool {
        false
    }

    fn entry(&self, key: &str) -> Result<Option<cache::Entry>, String> {
        // only the first of the keys of a compile has an entry of its own
        if self.notes.borrow().is_empty() {
            self.notes.borrow_mut().push(format!("serde 1.0.0: 553.0 MB stored, about 69.1 s to fetch at 8.0 MB/s, the compile took 4.0 s (key {key})"));
        }
        Ok(None)
    }

    fn blob(&self, _id: &str) -> Result<Option<Vec<u8>>, String> {
        Ok(None)
    }

    fn put_blob(&self, _id: &str, _data: &[u8]) -> Result<(), String> {
        Err("read only".to_string())
    }

    fn put_entry(&self, _key: &str, _entry: &cache::Entry) -> Result<(), String> {
        Err("read only".to_string())
    }

    fn take_notes(&self) -> Vec<String> {
        std::mem::take(&mut *self.notes.borrow_mut())
    }
}

#[test]
fn an_entry_left_out_for_being_slower_to_fetch_than_to_compile_is_logged_counted_and_named_in_the_summary() {
    let first = Bench::new("slow-fetch");
    let a = machine_of(&first, "slow-fetch-a", None, 1, None, vec![Box::new(Slow { notes: std::cell::RefCell::new(Vec::new()) })]);
    assert_eq!(a.run(), 0);
    let events = a.events();
    assert!(events.contains(&"slow".to_string()) && events.contains(&"miss".to_string()), "{events:?}");
    let log = fs::read_to_string(&a.config.log).unwrap();
    let line = log.lines().find(|l| l.contains("\tslow\t")).unwrap();
    eprintln!("log line: {line}");
    assert!(line.contains("the compile took 4.0 s") && !line.contains('\n'));
    let tally = tally(&log);
    assert_eq!((tally.slow_fetches, tally.misses, tally.hits), (1, 1, 0));
    // the row of the compile says why it ran, and the summary line counts it
    let rows = a.config.meta_log().read(crate::clock::now_s());
    let summary = cache_meta::summarize(&rows, 0);
    assert_eq!((summary.compiled, summary.slow_fetches), (1, 1), "{rows:?}");
    let text = cache_meta::summary_line(&summary).unwrap();
    eprintln!("{text}");
    assert!(text.contains("1 crates compiled, 1 skipped, slower to fetch than to compile"), "{text}");
}

#[cfg(unix)]
#[test]
fn a_call_with_an_argument_outside_utf8_runs_the_compiler_with_the_argument_as_it_came() {
    use std::os::unix::ffi::OsStringExt;
    let odd = std::ffi::OsString::from_vec(vec![0x66, 0xFF]);
    // `sh -c 'test "$1" = "$2"' name A B` ends with 0 when both words are the same bytes
    let same = [std::ffi::OsString::from("sh"), "-c".into(), "test \"$1\" = \"$2\"".into(), "name".into(), odd.clone(), odd.clone()];
    assert_eq!(uncached(&same), 0);
    let other = [std::ffi::OsString::from("sh"), "-c".into(), "test \"$1\" = \"$2\"".into(), "name".into(), odd, "f".into()];
    assert_eq!(uncached(&other), 1);
    let exit_seven = [std::ffi::OsString::from("sh"), "-c".into(), "exit 7".into()];
    assert_eq!(uncached(&exit_seven), 7, "the exit code of the compiler is the answer");
    assert_eq!(uncached(&[]), 1);
    assert_eq!(uncached(&[std::ffi::OsString::from("/nonexistent-folder/rustc")]), 1);
}

#[test]
fn a_primary_package_is_looked_up_and_kept_only_where_a_job_asks_for_it() {
    let mut bench = Bench::new("primary-kept");
    bench.config.env.push(("CARGO_PRIMARY_PACKAGE".to_string(), "1".to_string()));
    let before = bench.compiles();
    assert_eq!((bench.run(), bench.run()), (0, 0));
    assert_eq!(bench.compiles() - before, 2, "a person who builds the package compiles it each time");
    bench.config.env.push((PRIMARY_VARIABLE.to_string(), "1".to_string()));
    let before = bench.compiles();
    assert_eq!((bench.run(), bench.run()), (0, 0));
    let more = bench.compiles() - before;
    // the first call lists the inputs and compiles, the second lists the inputs and takes the files of the first
    let events = bench.events();
    assert!(events.iter().any(|line| line.contains("miss")) && events.last().unwrap().contains("hit"), "{events:?} ({more} calls)");
    // a changed source is another crate: it is compiled
    fs::write(&bench.source, "pub fn b() {}\n").unwrap();
    assert_eq!(bench.run(), 0);
    assert!(bench.events().last().unwrap().contains("miss"));
}

#[test]
fn a_job_says_what_its_cache_did_and_why_a_unit_is_never_kept() {
    assert_eq!(said(""), None);
    let line = |event: &str, note: &str| format!("1\t{event}\tx\t5\t{note}\n");
    let log = [
        line("hit", "from local saved_ms=40"),
        line("hit", "from local saved_ms=10"),
        line("miss", "kept 5 bytes"),
        line("skip", "not a compile"),
        line("skip", "crate type bin"),
        line("skip", "crate type bin"),
        line("skip", "the compile took 40 ms, under the 100 ms a hit costs: not kept"),
        line("verify-ok", "run 2 of this entry"),
        line("error", "the entry holds a"),
    ]
    .concat();
    assert_eq!(
        said(&log).unwrap(),
        "rustc: 7 units, 2 from the cache, 1 compiled and kept, 3 compiled and not kept (2 crate type bin, 1 too quick for an entry), 1 from the cache compiled again to compare, 0 differed, 1 entries could not be used"
    );
}

#[test]
fn a_library_that_is_never_kept_gets_the_fixed_names_and_a_program_keeps_its_own() {
    let bench = Bench::new("neutral");
    let of = |words_of: &str| neutral(&bench.config, &words(&format!("rustc --crate-name a {words_of} --out-dir /w/target/debug/deps /w/src/lib.rs")));
    let flags = of("--crate-type lib -l static=x");
    let root = cwd_text().unwrap();
    assert!(flags.contains(&format!("{root}=/work")) && flags.contains(&"/w/target/debug=/work/target/debug".to_string()), "{flags:?}");
    assert_eq!(flags.len() % 2, 0);
    // file!() of a program and of a test names the file on this machine
    assert!(of("--crate-type bin").is_empty() && of("--test").is_empty() && of("--crate-type proc-macro").is_empty() && of("--crate-type rlib --crate-type cdylib").is_empty());
}
