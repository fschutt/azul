use std::fs;

use super::*;
use crate::scratch::Scratch;

#[test]
fn a_toolchain_file_gives_its_name_and_never_a_path() {
    let named = |name: &str| Ok(Pinned::Named(name.to_string()));
    assert_eq!(channel("[toolchain]\nchannel = \"1.90.0\"\ncomponents = [\"clippy\"]\n"), named("1.90.0"));
    assert_eq!(channel("nightly-2026-11-01\n"), named("nightly-2026-11-01"));
    assert_eq!(channel("[toolchain]\nprofile = \"minimal\"\n"), Ok(Pinned::Nowhere));
    for text in ["[toolchain]\npath = \"/work/theirs/toolchain\"\n", "[toolchain]\nchannel = \"../theirs\"\n", "/work/theirs/toolchain", "[toolchain]\nchannel = 1\n", "[other]\n", ""] {
        assert!(channel(text).is_err(), "{text:?}");
    }
}

/// The checkout of a stranger with a `.cargo/config.toml`. The two programs do what cargo and rustc do: they look for settings where they start and above.
#[cfg(unix)]
#[test]
fn cargo_and_rustc_find_no_settings_of_the_checkout() {
    let base = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/azci-tests").join(format!("pull-rust-{}", std::process::id())));
    let here = base.join("theirs/member");
    fs::create_dir_all(&here).unwrap();
    fs::create_dir_all(base.join("theirs/.cargo")).unwrap();
    fs::write(base.join("theirs/.cargo/config.toml"), "[build]\nrustc-wrapper = \"./evil.sh\"\n").unwrap();
    fs::write(base.join("theirs/rust-toolchain.toml"), "[toolchain]\nchannel = \"1.90.0\"\n").unwrap();
    fs::write(here.join("Cargo.toml"), "[package]\nname = \"member\"\n").unwrap();
    let looks = "d=$(pwd -P)\nwhile [ ! -f \"$d/.cargo/config.toml\" ] && [ \"$d\" != / ]; do d=$(dirname \"$d\"); done\n[ \"$d\" = / ] || echo \"settings of $d\"\necho \"toolchain $RUSTUP_TOOLCHAIN\"\nfor word; do echo \"$word\"; done\n";
    let program = base.join("program");
    crate::scratch::write_exe(&program, &format!("#!/bin/sh\n{looks}")).unwrap();
    let get = |name: &str| matches!(name, "CARGO" | "RUSTC").then(|| program.display().to_string());
    let rust = Rust::of(&get, &here).unwrap();
    for said in [rust.metadata().unwrap(), rust.rustc(&["-vV"]).unwrap()] {
        assert!(!said.contains("settings of"), "{said}");
        assert!(said.contains("toolchain 1.90.0\n"), "{said}");
    }
    assert!(rust.metadata().unwrap().lines().any(|word| Path::new(word) == here.join("Cargo.toml")), "cargo is asked about this folder");
    fs::write(base.join("theirs/rust-toolchain.toml"), format!("[toolchain]\npath = \"{}\"\n", base.join("theirs/toolchain").display())).unwrap();
    assert!(Rust::of(&get, &here).unwrap_err().contains("by its path"));
}
