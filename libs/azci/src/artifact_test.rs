use serde_json::json;

use super::*;

const X86: &str = "x86_64-unknown-linux-gnu";
const ARM: &str = "aarch64-unknown-linux-gnu";
const MAC: &str = "aarch64-apple-darwin";

fn flags(words: &str) -> Vec<String> {
    words.split_whitespace().map(str::to_string).collect()
}

const V2: &str = "cx16 lahf_lm popcnt sse4_1 sse4_2 ssse3";
/// The twelve features of x86-64-v3, as Linux names them.
const V3: &str = "sse2 pni ssse3 sse4_1 sse4_2 popcnt avx avx2 bmi1 bmi2 fma abm";
const V82: &str = "asimd crc32 atomics asimdrdm";

fn baselines(target: &'static str, words: &str) -> Vec<&'static str> {
    Machine::new(target, &flags(words)).unwrap().baselines
}

#[test]
fn an_x86_machine_runs_x86_64_v3_only_with_all_twelve_features() {
    assert_eq!(baselines(X86, &format!("{V2} {V3} aes xsave")), ["x86-64-v3"]);
    assert_eq!(baselines(X86, V3), ["x86-64-v3"]);
    // each of the twelve missing in turn: no baseline
    for missing in V3.split_whitespace() {
        let rest: Vec<&str> = V3.split_whitespace().filter(|f| *f != missing).collect();
        assert!(baselines(X86, &rest.join(" ")).is_empty(), "without {missing}");
    }
    // the older baselines of x86 are no baseline of the artifacts
    assert!(baselines(X86, V2).is_empty());
    assert!(baselines(X86, "").is_empty());
}

/// The flags that Linux shows for the models of qemu that run 49296382484 (experiments/artifact-refuse.sh) gave to the engine. They are the flags of the model,
/// not read from a machine. The engine refused an x86-64-v3 artifact on the first two and ran it on the third.
const WESTMERE: &str = "fpu de pse tsc msr pae mce cx8 apic sep mtrr pge mca cmov pat pse36 clflush mmx fxsr sse sse2 ht syscall nx lm cpuid pni pclmulqdq \
    ssse3 cx16 sse4_1 sse4_2 popcnt aes lahf_lm";
const SANDY_BRIDGE: &str = "fpu de pse tsc msr pae mce cx8 apic sep mtrr pge mca cmov pat pse36 clflush mmx fxsr sse sse2 ht syscall nx lm cpuid pni pclmulqdq \
    ssse3 cx16 sse4_1 sse4_2 popcnt aes xsave avx lahf_lm";
const HASWELL: &str = "fpu de pse tsc msr pae mce cx8 apic sep mtrr pge mca cmov pat pse36 clflush mmx fxsr sse sse2 ht syscall nx lm cpuid pni pclmulqdq \
    ssse3 fma cx16 sse4_1 sse4_2 movbe popcnt aes xsave avx f16c rdrand lahf_lm abm fsgsbase bmi1 avx2 bmi2";

#[test]
fn the_cpus_whose_engine_refused_an_x86_64_v3_artifact_take_none_and_the_one_that_ran_it_takes_it() {
    assert!(baselines(X86, WESTMERE).is_empty());
    assert!(baselines(X86, SANDY_BRIDGE).is_empty());
    assert_eq!(baselines(X86, HASWELL), ["x86-64-v3"]);
    let rows = store();
    for (name, words) in [("Westmere", WESTMERE), ("SandyBridge", SANDY_BRIDGE)] {
        let machine = Machine::new(X86, &flags(words)).unwrap();
        assert_eq!(digest_for(&machine, &rows), None, "{name}");
    }
    let haswell = Machine::new(X86, &flags(HASWELL)).unwrap();
    assert_eq!(digest_for(&haswell, &rows).as_deref(), Some("sha384:x3"));
}

#[test]
fn an_arm_machine_runs_armv8_neon_whatever_its_flags_say() {
    assert_eq!(baselines(ARM, &format!("{V82} fp fphp")), ["armv8-neon"]);
    assert_eq!(baselines(ARM, "asimd crc32"), ["armv8-neon"]);
    assert_eq!(baselines(ARM, ""), ["armv8-neon"]);
    // Apple silicon says nothing in /proc/cpuinfo
    assert_eq!(baselines(MAC, ""), ["armv8-neon"]);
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
        "compiler": "llvm-23.1.8", "settings": "o3", "target": target, "cpu": cpu, "digest": digest,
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
        compiler: Compiler::Exactly("llvm-23.1.8"),
        settings: "o3",
    }
}

fn store() -> Vec<Row> {
    vec![
        artifact(X86, "x86-64-v3", "sha384:x3"),
        artifact(X86, "x86-64", "sha384:x1"),
        artifact(ARM, "armv8-neon", "sha384:a2"),
        artifact(MAC, "armv8-neon", "sha384:m2"),
    ]
}

fn digest_for(machine: &Machine, rows: &[Row]) -> Option<String> {
    choose(rows, &want(), machine).map(|row| field(row, "digest").to_string())
}

#[test]
fn a_machine_takes_the_artifact_of_its_own_target_and_never_another() {
    let rows = store();
    let x86 = Machine::new(X86, &flags(V3)).unwrap();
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
    let wrong = vec![artifact(X86, "armv8-neon", "sha384:w")];
    assert_eq!(digest_for(&x86, &wrong), None);
    assert_eq!(digest_for(&arm, &wrong), None);
}

#[test]
fn a_machine_that_is_not_good_enough_takes_none_and_a_row_of_a_baseline_nobody_runs_is_never_taken() {
    let rows = store();
    let v2_only = Machine::new(X86, &flags(V2)).unwrap();
    assert_eq!(digest_for(&v2_only, &rows), None);
    let nothing_known = Machine::new(X86, &[]).unwrap();
    assert_eq!(digest_for(&nothing_known, &rows), None);
    // two rows of one baseline: the same one every time
    let x86 = Machine::new(X86, &flags(V3)).unwrap();
    let twice = vec![artifact(X86, "x86-64-v3", "sha384:zz"), artifact(X86, "x86-64-v3", "sha384:aa")];
    assert_eq!(digest_for(&x86, &twice).as_deref(), Some("sha384:aa"));
}

#[test]
fn the_newest_compiler_of_a_family_is_taken_and_an_exact_one_only_as_named() {
    let on = |compiler: &str, digest: &str| {
        let mut row = artifact(X86, "x86-64-v3", digest);
        row.insert("compiler".to_string(), json!(compiler));
        row
    };
    let x86 = Machine::new(X86, &flags(V3)).unwrap();
    let rows = vec![on("llvm-9.0.1", "sha384:old"), on("llvm-23.1.8", "sha384:b"), on("llvm-23.1.10", "sha384:new"), on("cranelift-0.9", "sha384:c")];
    let newest = Want { compiler: Compiler::Newest("llvm-"), ..want() };
    assert_eq!(choose(&rows, &newest, &x86).map(|r| field(r, "digest")), Some("sha384:new"));
    let exact = Want { compiler: Compiler::Exactly("llvm-23.1.8"), ..want() };
    assert_eq!(choose(&rows, &exact, &x86).map(|r| field(r, "digest")), Some("sha384:b"));
    let none = Want { compiler: Compiler::Newest("gcc-"), ..want() };
    assert!(choose(&rows, &none, &x86).is_none());
    assert_eq!(version_of("llvm-23.1.10"), [23, 1, 10]);
    assert_eq!(version_of("llvm-9.0.1"), [9, 0, 1]);
}

#[test]
fn every_column_of_the_key_must_be_the_one_asked_for() {
    let rows = store();
    let x86 = Machine::new(X86, &flags(V3)).unwrap();
    let other = [
        Want { module: "sha384:cc", ..want() },
        Want { engine: "wasmer-7.7.0", ..want() },
        Want { patch_set: "sha384:dd", ..want() },
        Want { compiler: Compiler::Exactly("cranelift"), ..want() },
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
    // an x86_64 machine without the twelve features runs no baseline, an arm one always runs one
    assert!(!here.baselines.is_empty() || here.target.starts_with("x86_64"));
    assert!(here.target.ends_with("-linux-gnu") || here.target.ends_with("-apple-darwin"));
}
