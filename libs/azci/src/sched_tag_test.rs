//! The phases of the commands a Rust build spawns, the key of a command and the EMA of the runnable threads.

use super::*;

fn argv(line: &str) -> Vec<String> {
    line.split_whitespace().map(str::to_string).collect()
}

#[test]
fn cargo_fetch_waits_and_cargo_build_is_parallel() {
    assert_eq!(tag(&argv("cargo fetch --locked")), Some(Phase::IoWait));
    assert_eq!(tag(&argv("/home/u/.cargo/bin/cargo +stable build -p x")), Some(Phase::ParallelCpu));
    assert_eq!(tag(&argv("cargo --locked test")), Some(Phase::ParallelCpu));
    assert_eq!(tag(&argv("cargo fmt")), None);
}

#[test]
fn a_rustc_that_builds_a_library_is_parallel() {
    let lib = argv("rustc --crate-name serde --edition=2021 src/lib.rs --crate-type lib --emit=dep-info,metadata,link -C opt-level=3");
    assert_eq!(tag(&lib), Some(Phase::ParallelCpu));
}

#[test]
fn a_rustc_that_links_or_uses_lto_is_a_link() {
    let bin = argv("rustc --crate-name azci src/main.rs --crate-type bin --emit=dep-info,link -C opt-level=3");
    assert_eq!(tag(&bin), Some(Phase::LinkMemHeavy));
    let lto = argv("rustc --crate-name x src/lib.rs --crate-type lib -C lto=fat");
    assert_eq!(tag(&lto), Some(Phase::LinkMemHeavy));
    let bare = argv("rustc --crate-name x src/lib.rs --crate-type rlib -C lto");
    assert_eq!(tag(&bare), Some(Phase::LinkMemHeavy));
    let off = argv("rustc --crate-name x src/lib.rs --crate-type lib -Clto=off");
    assert_eq!(tag(&off), Some(Phase::ParallelCpu));
}

#[test]
fn a_check_of_a_binary_does_not_link() {
    let check = argv("rustc --crate-name azci src/main.rs --crate-type bin --emit=dep-info,metadata");
    assert_eq!(tag(&check), Some(Phase::ParallelCpu));
}

#[test]
fn build_scripts_proc_macros_and_one_codegen_unit_are_serial() {
    assert_eq!(tag(&argv("rustc --crate-name build_script_build build.rs --crate-type bin --emit=dep-info,metadata")), Some(Phase::SerialCpu));
    assert_eq!(tag(&argv("rustc --crate-name serde_derive --crate-type proc-macro")), Some(Phase::SerialCpu));
    assert_eq!(tag(&argv("rustc --crate-name x --crate-type lib -C codegen-units=1")), Some(Phase::SerialCpu));
    assert_eq!(tag(&argv("/w/target/debug/build/ring-0123abcd/build-script-build")), Some(Phase::SerialCpu));
}

#[test]
fn a_test_binary_of_cargo_is_parallel() {
    assert_eq!(tag(&argv("/w/target/debug/deps/azlin_azci-0123456789abcdef --test-threads 8")), Some(Phase::ParallelCpu));
    // a hash of another length is not cargo's
    assert_eq!(tag(&argv("/w/target/debug/deps/tool-0123")), None);
}

#[test]
fn linkers_and_compilers_of_c() {
    assert_eq!(tag(&argv("wasm-ld -o out.wasm a.o b.o")), Some(Phase::LinkMemHeavy));
    assert_eq!(tag(&argv("/usr/bin/cc -c a.c -o a.o")), Some(Phase::SerialCpu));
    assert_eq!(tag(&argv("cc a.o b.o -o prog")), Some(Phase::LinkMemHeavy));
    assert_eq!(tag(&argv("git clone https://example.org/r")), Some(Phase::IoWait));
}

#[test]
fn a_shell_or_an_unknown_program_has_no_tag() {
    assert_eq!(tag(&argv("bash -c true")), None);
    assert_eq!(tag(&argv("myprogram")), None);
    assert_eq!(tag(&[]), None);
}

#[test]
fn the_key_leaves_out_paths_and_values() {
    let a = argv("rustc --crate-name x /home/a/src/lib.rs --out-dir=/home/a/target -C opt-level=3");
    let b = argv("/usr/bin/rustc --crate-name x /work/b/src/lib.rs --out-dir=/work/b/target -C opt-level=3");
    assert_eq!(command_key(&a), command_key(&b));
    let other = argv("rustc --crate-name y /home/a/src/lib.rs");
    assert_ne!(command_key(&a), command_key(&other));
    // the key is the same in every build: FNV-1a of known bytes
    assert_eq!(command_key(&argv("cargo")), command_key(&argv("/bin/cargo")));
}

#[test]
fn the_ema_starts_at_the_first_sample_and_follows_the_time() {
    let mut ema = RunnableEma::new(300);
    assert_eq!(ema.value(), None);
    assert_eq!(ema.update(0, 8), 8.0);
    // a sample at the same time moves nothing
    assert_eq!(ema.update(0, 0), 8.0);
    // after one time constant about 63 percent of the way
    let after = ema.update(300, 0);
    assert!((after - 8.0 * (-1.0f32).exp()).abs() < 0.01, "{after}");
    // a long gap takes the new value nearly whole
    assert!(ema.update(10_000, 2) - 2.0 < 0.01);
}

#[test]
fn the_phase_now_prefers_the_tag_and_falls_back_to_the_ema() {
    assert_eq!(phase_now(Some(Phase::LinkMemHeavy), Some(0.9)), Phase::LinkMemHeavy);
    assert_eq!(phase_now(Some(Phase::ParallelCpu), Some(0.7)), Phase::SerialCpu);
    assert_eq!(phase_now(Some(Phase::ParallelCpu), Some(6.0)), Phase::ParallelCpu);
    assert_eq!(phase_now(None, Some(0.2)), Phase::IoWait);
    assert_eq!(phase_now(None, Some(1.0)), Phase::SerialCpu);
    assert_eq!(phase_now(None, Some(3.0)), Phase::ParallelCpu);
    assert_eq!(phase_now(None, None), Phase::SerialCpu);
}
