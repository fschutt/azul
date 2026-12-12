use serde_json::json;

use super::*;

const X86: &str = "x86_64-unknown-linux-gnu";
const ARM: &str = "aarch64-unknown-linux-gnu";
const MAC: &str = "aarch64-apple-darwin";

fn flags(words: &str) -> Vec<String> {
    words.split_whitespace().map(str::to_string).collect()
}

const V2: &str = "cx16 lahf_lm popcnt sse4_1 sse4_2 ssse3";
const V3: &str = "avx avx2 bmi1 bmi2 f16c fma abm movbe xsave";
const V82: &str = "asimd crc32 atomics asimdrdm";

fn baselines(target: &'static str, words: &str) -> Vec<&'static str> {
    Machine::new(target, &flags(words)).unwrap().baselines
}

#[test]
fn an_x86_machine_runs_the_baselines_its_flags_allow() {
    assert_eq!(baselines(X86, &format!("{V2} {V3} sse2 aes")), ["x86-64-v3", "x86-64-v2", "x86-64"]);
    assert_eq!(baselines(X86, V2), ["x86-64-v2", "x86-64"]);
    // one flag of v3 missing (xsave): no v3
    assert_eq!(baselines(X86, "avx avx2 bmi1 bmi2 f16c fma abm movbe"), ["x86-64"]);
    assert_eq!(baselines(X86, ""), ["x86-64"]);
}

#[test]
fn an_arm_machine_runs_the_baselines_its_flags_allow() {
    assert_eq!(baselines(ARM, &format!("{V82} fp fphp")), ["armv8.2-a", "armv8-a"]);
    assert_eq!(baselines(ARM, "asimd crc32"), ["armv8-a"]);
    assert_eq!(baselines(ARM, ""), ["armv8-a"]);
    // Apple silicon says nothing in /proc/cpuinfo and is newer than armv8.2-a
    assert_eq!(baselines(MAC, ""), ["armv8.2-a", "armv8-a"]);
}

#[test]
fn a_target_of_no_known_architecture_has_no_machine() {
    assert_eq!(Machine::new("riscv64gc-unknown-linux-gnu", &[]), None);
    assert_eq!(Machine::new("", &[]), None);
}

/// A row of the table, as upload.py writes it.
fn artifact(target: &str, cpu: &str, digest: &str) -> Row {
    json!({
        "module": "sha384:aa", "engine": "wasmer-7.6.0", "patch_set": "sha384:bb",
        "compiler": "llvm", "settings": "o3", "target": target, "cpu": cpu, "digest": digest,
        "size": 10, "stored_size": 5, "encoding": "zstd", "chunks": 1
    })
    .as_object()
    .unwrap()
    .clone()
}

fn want() -> Want<'static> {
    Want {
        module: "sha384:aa",
        engine: "wasmer-7.6.0",
        patch_set: "sha384:bb",
        compiler: "llvm",
        settings: "o3",
    }
}

fn store() -> Vec<Row> {
    vec![
        artifact(X86, "x86-64-v3", "sha384:x3"),
        artifact(X86, "x86-64", "sha384:x1"),
        artifact(ARM, "armv8.2-a", "sha384:a2"),
        artifact(MAC, "armv8.2-a", "sha384:m2"),
    ]
}

fn digest_for(machine: &Machine, rows: &[Row]) -> Option<String> {
    choose(rows, &want(), machine).map(|row| field(row, "digest").to_string())
}

#[test]
fn a_machine_takes_the_artifact_of_its_own_target_and_never_another() {
    let rows = store();
    let x86 = Machine::new(X86, &flags(&format!("{V2} {V3}"))).unwrap();
    let arm = Machine::new(ARM, &flags(V82)).unwrap();
    let mac = Machine::new(MAC, &[]).unwrap();
    assert_eq!(digest_for(&x86, &rows).as_deref(), Some("sha384:x3"));
    assert_eq!(digest_for(&arm, &rows).as_deref(), Some("sha384:a2"));
    assert_eq!(digest_for(&mac, &rows).as_deref(), Some("sha384:m2"));
    // a store of one architecture gives the other none
    let only_x86: Vec<Row> = rows.iter().filter(|r| field(r, "target") == X86).cloned().collect();
    let only_arm: Vec<Row> = rows.iter().filter(|r| field(r, "target") == ARM).cloned().collect();
    assert_eq!(digest_for(&arm, &only_x86), None);
    assert_eq!(digest_for(&x86, &only_arm), None);
    // a row that names an arm baseline for an x86 target is nobody's
    let wrong = vec![artifact(X86, "armv8.2-a", "sha384:w")];
    assert_eq!(digest_for(&x86, &wrong), None);
    assert_eq!(digest_for(&arm, &wrong), None);
}

#[test]
fn of_the_baselines_a_machine_runs_the_best_one_present_is_taken() {
    let rows = store();
    let v2_only = Machine::new(X86, &flags(V2)).unwrap();
    assert_eq!(digest_for(&v2_only, &rows).as_deref(), Some("sha384:x1"));
    let nothing_known = Machine::new(X86, &[]).unwrap();
    assert_eq!(digest_for(&nothing_known, &rows).as_deref(), Some("sha384:x1"));
    // with no generic artifact in the store, a machine that is not good enough takes none
    let better_only = vec![artifact(X86, "x86-64-v3", "sha384:x3")];
    assert_eq!(digest_for(&v2_only, &better_only), None);
    // two rows of one baseline: the same one every time
    let twice = vec![artifact(X86, "x86-64", "sha384:zz"), artifact(X86, "x86-64", "sha384:aa")];
    assert_eq!(digest_for(&nothing_known, &twice).as_deref(), Some("sha384:aa"));
}

#[test]
fn every_column_of_the_key_must_be_the_one_asked_for() {
    let rows = store();
    let x86 = Machine::new(X86, &flags(&format!("{V2} {V3}"))).unwrap();
    let other = [
        Want { module: "sha384:cc", ..want() },
        Want { engine: "wasmer-7.7.0", ..want() },
        Want { patch_set: "sha384:dd", ..want() },
        Want { compiler: "cranelift", ..want() },
        Want { settings: "o0", ..want() },
    ];
    for ask in &other {
        assert!(choose(&rows, ask, &x86).is_none(), "{ask:?}");
    }
}

#[test]
fn this_machine_is_known_on_the_systems_that_have_a_pinned_wasmer() {
    // the runner of the tests is Linux on x86_64 or aarch64, or Apple silicon
    let here = Machine::here().expect("a machine with a target");
    assert!(!here.baselines.is_empty());
    assert!(here.target.ends_with("-linux-gnu") || here.target.ends_with("-apple-darwin"));
}
