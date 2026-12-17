//! The flags that are added to the compile of a named crate: the spec, what is refused, the limits, and a call that
//! gets them.

use super::*;
use crate::scratch::Scratch;
use crate::rustc_cache::run_real_added;
use std::fs;
use std::path::Path;
use std::process::Command;

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

#[test]
fn the_flags_of_a_crate_are_read_from_the_spec() {
    let spec = "azul_layout=-Ccodegen-units=16,-Zshare-generics;azul=-Copt-level=2";
    let layout = for_crate(spec, "azul_layout");
    assert_eq!(layout.flags, vec!["-Ccodegen-units=16", "-Zshare-generics"]);
    assert!(layout.bootstrap);
    assert!(layout.notes.is_empty());
    let azul = for_crate(spec, "azul");
    assert_eq!(azul.flags, vec!["-Copt-level=2"]);
    assert!(!azul.bootstrap);
    assert_eq!(for_crate(spec, "serde"), Added::default());
    assert_eq!(for_crate("", "azul"), Added::default());
    assert_eq!(for_crate(spec, ""), Added::default());
}

#[test]
fn white_space_around_the_parts_does_not_matter() {
    let added = for_crate(" azul = -Ccodegen-units=4 , -Cdebuginfo=1 ;; ", "azul");
    assert_eq!(added.flags, vec!["-Ccodegen-units=4", "-Cdebuginfo=1"]);
}

#[test]
fn a_crate_name_is_read_from_the_call() {
    assert_eq!(crate_of(&words("--crate-name azul_layout --edition=2021 lib.rs")).as_deref(), Some("azul_layout"));
    assert_eq!(crate_of(&words("-vV")), None);
    assert_eq!(crate_of(&words("--crate-name")), None);
}

#[test]
fn a_flag_that_is_not_valid_is_told_and_left_out() {
    let added = for_crate("a=-Ccodegen-units=16,nonsense,--out-dir=/x,-o/x,-L/y,--emit=asm,--cfg=x,-", "a");
    assert_eq!(added.flags, vec!["-Ccodegen-units=16"]);
    assert_eq!(added.notes.len(), 7, "{:?}", added.notes);
    assert!(added.notes.iter().any(|n| n.contains("no flag")));
    assert!(added.notes.iter().any(|n| n.contains("cargo owns")));
}

#[test]
fn a_part_that_is_no_crate_with_flags_is_told() {
    let added = for_crate("justaname;bad name=-Cx=1;ok=-Cx=1", "ok");
    assert_eq!(added.flags, vec!["-Cx=1"]);
    assert_eq!(added.notes.len(), 2, "{:?}", added.notes);
}

#[test]
fn the_limits_cap_and_tell_and_never_fail() {
    let many: Vec<String> = (0..60).map(|i| format!("-Cllvm-args=a{i}")).collect();
    let added = for_crate(&format!("a={}", many.join(",")), "a");
    assert_eq!(added.flags.len(), MOST_FLAGS);
    assert!(added.notes.iter().any(|n| n.contains("more than")));
    let long = format!("a=-C{}", "x".repeat(MOST_FLAG_BYTES + 1));
    let added = for_crate(&long, "a");
    assert!(added.flags.is_empty());
    assert!(added.notes.iter().any(|n| n.contains("at most")));
    let huge = format!("b=-Cx=1;{}a=-Cy=2", "c=-Cz=3;".repeat(2000));
    let added = for_crate(&huge, "a");
    assert!(added.flags.is_empty(), "the end of a long spec is not read");
    assert!(added.notes.iter().any(|n| n.contains("only the first")));
    // a cut inside a multi-byte character does not panic
    let wide = format!("a=-Cx=1;{}", "\u{20ac}".repeat(3000));
    let _ = for_crate(&wide, "a");
}

#[test]
fn the_key_of_a_cache_tells_the_flags() {
    let a = for_crate("a=-Ccodegen-units=16", "a");
    let b = for_crate("a=-Ccodegen-units=4", "a");
    assert_ne!(a.key_text(), b.key_text());
    assert_eq!(for_crate("", "a").key_text(), "");
}

#[test]
fn a_star_is_every_crate_and_lto_can_be_dropped() {
    let added = for_crate("*=!lto", "serde");
    assert!(added.drop_lto && added.flags.is_empty() && added.notes.is_empty());
    assert!(!added.bootstrap);
    assert_eq!(added.key_text(), "dropped lto\n");
    let both = for_crate("*=!lto;serde=-Ccodegen-units=4", "serde");
    assert!(both.drop_lto);
    assert_eq!(both.flags, vec!["-Ccodegen-units=4"]);
    assert!(!for_crate("serde=!lto", "other").drop_lto);
    assert!(!for_crate("", "serde").drop_lto);
    // an unknown removal is refused like any word that is no flag
    let unknown = for_crate("*=!debuginfo", "serde");
    assert!(!unknown.drop_lto && unknown.notes.len() == 1, "{:?}", unknown.notes);
}

#[test]
fn the_lto_flags_of_a_call_are_dropped_and_the_others_stay() {
    let call = words("--crate-name a -C opt-level=3 -C lto=thin -C codegen-units=1 -Clto -Clto=fat --codegen lto -C embed-bitcode=no lib.rs");
    assert_eq!(without_lto(&call), words("--crate-name a -C opt-level=3 -C codegen-units=1 -C embed-bitcode=no lib.rs"));
    // words that only start like it stay
    let near = words("-C linker-plugin-lto -Clto-foo -C ltox --cfg lto");
    assert_eq!(without_lto(&near), near);
    assert_eq!(without_lto(&[]), Vec::<String>::new());
    assert_eq!(without_lto(&words("-C")), words("-C"));
}

#[test]
fn a_call_is_changed_only_when_its_crate_says_so() {
    let call = words("rustc --crate-name a -C lto=thin lib.rs");
    let said = for_crate("*=!lto", "a");
    assert_eq!(dropped_lto_of(&call, &said), Some(words("rustc --crate-name a lib.rs")));
    assert_eq!(dropped_lto_of(&call, &for_crate("b=!lto", "a")), None);
    assert_eq!(dropped_lto_of(&[], &said), None);
}

const LIB: &str = "--crate-name azul_layout --edition=2021 /r/lib.rs --crate-type lib --emit=dep-info,metadata,link \
                   -C opt-level=3 -C codegen-units=1 -C extra-filename=-0a1b2c --out-dir /w/target/prod-release/deps";

/// A compiler that writes its arguments and the bootstrap switch to a file next to it, and a message.
const FAKE_RUSTC: &str = r#"#!/bin/sh
here="$(dirname "$0")"
echo "$@" > "$here/seen.txt"
echo "bootstrap=$RUSTC_BOOTSTRAP" >> "$here/seen.txt"
echo "warning: a warning" >&2
echo "time: 1.0; rss: 10MB -> 20MB (+10MB)	parse_crate" >&2
exit 0
"#;

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-flags-{name}-{}", std::process::id()));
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
    for _ in 0..100 {
        if Command::new(path).arg("-vV").output().is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[cfg(unix)]
#[test]
fn a_call_gets_the_flags_after_its_own_and_the_bootstrap_switch_for_a_z_flag() {
    let dir = folder("call");
    script(&dir.join("rustc.sh"), FAKE_RUSTC);
    let mut args = vec![dir.join("rustc.sh").display().to_string()];
    args.extend(words(LIB));
    let added = for_crate("azul_layout=-Ccodegen-units=16,-Zshare-generics", "azul_layout");
    let (code, _) = run_real_added(&args, &[], false, None, &added).unwrap();
    assert_eq!(code, 0);
    let seen = fs::read_to_string(dir.join("seen.txt")).unwrap();
    assert!(seen.contains("-C codegen-units=1 -C extra-filename=-0a1b2c --out-dir /w/target/prod-release/deps -Ccodegen-units=16 -Zshare-generics"), "{seen}");
    assert!(seen.contains("bootstrap=1"), "{seen}");
}

#[cfg(unix)]
#[test]
fn a_call_without_flags_runs_as_it_was_and_without_the_switch() {
    let dir = folder("none");
    script(&dir.join("rustc.sh"), FAKE_RUSTC);
    let mut args = vec![dir.join("rustc.sh").display().to_string()];
    args.extend(words(LIB));
    let added = for_crate("azul=-Ccodegen-units=16", "azul_layout");
    let (code, _) = run_real_added(&args, &[], false, None, &added).unwrap();
    assert_eq!(code, 0);
    let seen = fs::read_to_string(dir.join("seen.txt")).unwrap();
    assert!(seen.trim_end().ends_with("bootstrap="), "{seen}");
    assert!(!seen.contains("share-generics"), "{seen}");
}

#[cfg(unix)]
#[test]
fn the_time_lines_of_a_call_with_flags_are_also_written_to_the_folder() {
    let dir = folder("stderr");
    script(&dir.join("rustc.sh"), FAKE_RUSTC);
    let mut args = vec![dir.join("rustc.sh").display().to_string()];
    args.extend(words(LIB));
    let mut added = for_crate("azul_layout=-Ztime-passes", "azul_layout");
    added.stderr_dir = Some(dir.join("out"));
    let (code, kept) = run_real_added(&args, &[], false, None, &added).unwrap();
    assert_eq!(code, 0);
    assert!(String::from_utf8_lossy(&kept).contains("parse_crate"));
    let files: Vec<_> = fs::read_dir(dir.join("out")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
    assert_eq!(files.len(), 1, "{files:?}");
    assert!(files[0].starts_with("azul_layout.") && files[0].ends_with(".stderr"), "{files:?}");
    let text = fs::read_to_string(dir.join("out").join(&files[0])).unwrap();
    assert!(text.contains("rss: 10MB -> 20MB"), "{text}");
    assert!(!text.contains("a warning"), "only the time lines are written: {text}");
}
