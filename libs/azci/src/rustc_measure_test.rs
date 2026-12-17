//! The measurement of rustc calls: what a command line says, the peak from `time`, and a call run behind a
//! stand-in for `time` and a stand-in for rustc.

use super::*;
use crate::scratch::Scratch;
use crate::rustc_cache::run_real_with;

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

const LIB: &str = "--crate-name serde --edition=2018 /r/serde/src/lib.rs --crate-type lib --emit=dep-info,metadata,link \
                   -C opt-level=3 -C debuginfo=0 -C lto=fat -C codegen-units=16 -C metadata=abc -C extra-filename=-0a1b2c \
                   --out-dir /w/target/release/deps --target x86_64-unknown-linux-gnu \
                   --extern serde_derive=/w/target/release/deps/libserde_derive-9f9f.so \
                   --extern syn=/w/target/release/deps/libsyn-1234.rlib --extern syn=/w/target/release/deps/libsyn-1234.rmeta";

#[test]
fn a_command_line_gives_the_crate_the_profile_and_the_files_it_reads() {
    let d = describe(&words(LIB)).unwrap();
    assert_eq!(d.crate_name, "serde");
    assert_eq!(d.kind, "lib");
    assert_eq!(d.profile, "release");
    assert_eq!(d.target, "x86_64-unknown-linux-gnu");
    assert_eq!((d.opt_level.as_str(), d.debuginfo.as_str(), d.lto.as_str(), d.codegen_units.as_str()), ("3", "0", "fat", "16"));
    assert_eq!(d.emit, "dep-info,metadata,link");
    assert_eq!(d.extra, "-0a1b2c");
    assert_eq!(d.externs, vec!["libserde_derive-9f9f", "libsyn-1234"]);
}

#[test]
fn the_kind_says_build_script_test_and_the_crate_types() {
    let script = "--crate-name build_script_build --crate-type bin --emit=dep-info,link --out-dir /w/target/debug/build/ring-77 -C opt-level=0";
    let d = describe(&words(script)).unwrap();
    assert_eq!((d.kind.as_str(), d.profile.as_str()), ("build-script", "debug"));
    let test = "--crate-name a --test --emit=dep-info,link --out-dir /w/target/x86_64-pc-windows-msvc/e2e-dll/deps";
    let d = describe(&words(test)).unwrap();
    assert_eq!((d.kind.as_str(), d.profile.as_str()), ("test", "e2e-dll"));
    let both = "--crate-name a --crate-type cdylib --crate-type rlib --out-dir /w/target/prod-release/deps -C lto";
    let d = describe(&words(both)).unwrap();
    assert_eq!((d.kind.as_str(), d.profile.as_str(), d.lto.as_str()), ("cdylib,rlib", "prod-release", "yes"));
    let proc_macro = "--crate-name d --crate-type proc-macro --out-dir target/debug/deps";
    assert_eq!(describe(&words(proc_macro)).unwrap().kind, "proc-macro");
}

#[test]
fn a_call_that_compiles_no_crate_is_not_described() {
    assert_eq!(describe(&words("-vV")), None);
    assert_eq!(describe(&words("--print sysroot")), None);
    assert_eq!(describe(&words("- --crate-name ___ --print=file-names --crate-type bin")), None);
    assert_eq!(describe(&words("--crate-name")), None);
    assert_eq!(describe(&words("@args.txt")), None);
}

#[test]
fn the_profile_is_the_folder_before_deps_or_build() {
    assert_eq!(profile_of("/w/target/debug/deps"), "debug");
    assert_eq!(profile_of("target/aarch64-apple-darwin/prod-release/deps"), "prod-release");
    assert_eq!(profile_of("C:\\w\\target\\release\\build\\x-1"), "release");
    assert_eq!(profile_of("/w/out"), "");
    assert_eq!(profile_of(""), "");
}

#[test]
fn the_peak_is_read_from_what_time_wrote() {
    assert_eq!(parse_peak_kb("123456\n", false), Some(123456));
    assert_eq!(parse_peak_kb("Command exited with non-zero status 1\n98765\n", false), Some(98765));
    assert_eq!(parse_peak_kb("", false), None);
    assert_eq!(parse_peak_kb("not a number\n", false), None);
    let mac = "        1.20 real         0.90 user         0.20 sys\n  209715200  maximum resident set size\n      12345  page reclaims\n";
    assert_eq!(parse_peak_kb(mac, true), Some(204800));
    assert_eq!(parse_peak_kb("nothing here", true), None);
}

const FAKE_TIME: &str = r#"#!/bin/sh
# [-f %M | -l] -o FILE command args; a call without -o (the probe of `script`) does nothing
while [ $# -gt 0 ] && [ "$1" != "-o" ]; do shift; done
[ $# -ge 2 ] || exit 0
out="$2"
shift 2
"$@"
code=$?
case "$(uname)" in
  Darwin) echo "  126418944  maximum resident set size" > "$out";;
  *) echo 123456 > "$out";;
esac
exit $code
"#;

const FAKE_RUSTC: &str = r#"#!/bin/sh
echo "warning: from the fake compiler" >&2
exit 3
"#;

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-measure-{name}-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder)
}

fn script(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    // a program that was just written can be busy for a moment when another test forks
    for _ in 0..100 {
        if Command::new(path).arg("-vV").output().is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[cfg(unix)]
#[test]
fn a_call_behind_time_leaves_one_line_with_the_peak_the_exit_and_the_time() {
    let dir = folder("run");
    script(&dir.join("time.sh"), FAKE_TIME);
    script(&dir.join("rustc.sh"), FAKE_RUSTC);
    let file = dir.join("records.jsonl");
    let rustc = dir.join("rustc.sh").display().to_string();
    let mut args = vec![rustc.clone()];
    args.extend(words(LIB));
    let env = vec![
        ("CARGO_PKG_NAME".to_string(), "serde".to_string()),
        ("CARGO_PKG_VERSION".to_string(), "1.0.200".to_string()),
        ("CARGO_PRIMARY_PACKAGE".to_string(), "1".to_string()),
        ("GITHUB_JOB".to_string(), "build_lib".to_string()),
        ("AZCI_MEASURE_LABEL".to_string(), "dll".to_string()),
        ("SECRET_TOKEN".to_string(), "must-not-be-copied".to_string()),
    ];
    let plan = Plan::new(&args[1..], &file, Some(dir.join("time.sh")), env).unwrap();
    let (code, _) = run_real_with(&args, &[], false, Some(plan)).unwrap();
    assert_eq!(code, 3);
    let text = fs::read_to_string(&file).unwrap();
    assert_eq!(text.lines().count(), 1);
    let line: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    assert_eq!(line["crate"], "serde");
    assert_eq!(line["profile"], "release");
    assert_eq!(line["maxrss_kb"], 123456);
    assert_eq!(line["exit"], 3);
    assert_eq!(line["package"], "serde");
    assert_eq!(line["primary"], true);
    assert_eq!(line["job"], "build_lib");
    assert_eq!(line["label"], "dll");
    assert_eq!(line["peak"], "time");
    assert!(line["wall_ms"].as_u64().is_some() && line["start_ms"].as_u64().unwrap() > 1_000_000_000_000);
    assert_eq!(line["externs"], json!(["libserde_derive-9f9f", "libsyn-1234"]));
    assert!(!text.contains("must-not-be-copied"), "{text}");
    // the file `time` wrote is gone
    assert!(!file.with_extension(format!("time{}", std::process::id())).exists());
}

#[cfg(unix)]
#[test]
fn without_a_time_program_the_line_has_no_peak_and_says_so() {
    let dir = folder("notime");
    script(&dir.join("rustc.sh"), FAKE_RUSTC);
    let file = dir.join("records.jsonl");
    let mut args = vec![dir.join("rustc.sh").display().to_string()];
    args.extend(words(LIB));
    let plan = Plan::new(&args[1..], &file, None, Vec::new()).unwrap();
    let (code, kept) = run_real_with(&args, &[], true, Some(plan)).unwrap();
    assert_eq!(code, 3);
    assert!(String::from_utf8_lossy(&kept).contains("from the fake compiler"));
    let line: Value = serde_json::from_str(fs::read_to_string(&file).unwrap().lines().next().unwrap()).unwrap();
    assert_eq!(line["maxrss_kb"], Value::Null);
    assert!(line["peak"].as_str().unwrap().starts_with("none"));
    assert_eq!(line["exit"], 3);
}

#[cfg(unix)]
#[test]
fn a_call_that_is_not_measured_runs_as_it_was_and_writes_nothing() {
    let dir = folder("off");
    script(&dir.join("rustc.sh"), FAKE_RUSTC);
    let args = vec![dir.join("rustc.sh").display().to_string(), "-vV".to_string()];
    assert!(Plan::new(&args[1..], &dir.join("records.jsonl"), None, Vec::new()).is_none());
    let (code, _) = run_real_with(&args, &[], false, None).unwrap();
    assert_eq!(code, 3);
    assert!(!dir.join("records.jsonl").exists());
}
