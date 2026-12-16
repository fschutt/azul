use serde_json::json;

use super::*;

const X86: &str = "x86_64-unknown-linux-gnu";
const ARM: &str = "aarch64-unknown-linux-gnu";
const MAC: &str = "aarch64-apple-darwin";

fn flags(words: &str) -> Vec<String> {
    words.split_whitespace().map(str::to_string).collect()
}

/// The features of x86-64-v2, as Linux names them, and what v3 and v4 add.
const V2: &str = "sse2 pni ssse3 sse4_1 sse4_2 popcnt cx16 lahf_lm";
const V3_MORE: &str = "avx avx2 bmi1 bmi2 f16c fma abm movbe xsave";
const V4_MORE: &str = "avx512f avx512bw avx512cd avx512dq avx512vl";
const V82: &str = "asimd crc32 atomics asimdrdm";

fn v3() -> String {
    format!("{V2} {V3_MORE}")
}
fn v4() -> String {
    format!("{} {V4_MORE}", v3())
}
/// The flags without the one that is named.
fn without(words: &str, missing: &str) -> String {
    words.split_whitespace().filter(|f| *f != missing).collect::<Vec<_>>().join(" ")
}

fn baselines(target: &'static str, words: &str) -> Vec<&'static str> {
    Machine::new(target, &flags(words)).unwrap().baselines
}

#[test]
fn an_x86_machine_runs_every_level_that_it_has_all_the_features_of_the_best_first() {
    assert_eq!(baselines(X86, &v4()), ["x86-64-v4", "x86-64-v3", "x86-64-v2"]);
    assert_eq!(baselines(X86, &format!("{} aes sha_ni", v3())), ["x86-64-v3", "x86-64-v2"]);
    assert_eq!(baselines(X86, V2), ["x86-64-v2"]);
    // each feature that v4 adds, missing in turn: v3 and v2 remain
    for missing in V4_MORE.split_whitespace() {
        assert_eq!(baselines(X86, &without(&v4(), missing)), ["x86-64-v3", "x86-64-v2"], "without {missing}");
    }
    // each feature that v3 adds, missing in turn: v2 remains
    for missing in V3_MORE.split_whitespace() {
        assert_eq!(baselines(X86, &without(&v3(), missing)), ["x86-64-v2"], "without {missing}");
    }
    // each feature of v2, missing in turn: no baseline, the floor is v2
    for missing in V2.split_whitespace() {
        assert!(baselines(X86, &without(&v4(), missing)).is_empty(), "without {missing}");
    }
    assert!(baselines(X86, "").is_empty());
}

#[test]
fn every_level_needs_the_features_of_the_level_below_and_each_feature_has_names_for_all_systems() {
    let x86: Vec<&Baseline> = BASELINES.iter().filter(|b| b.arch == "x86_64").collect();
    assert_eq!(x86.iter().map(|b| b.name).collect::<Vec<_>>(), ["x86-64-v4", "x86-64-v3", "x86-64-v2"], "the best first");
    for pair in x86.windows(2) {
        assert!(pair[1].needs.iter().all(|need| pair[0].needs.contains(need)), "{} needs what {} needs", pair[0].name, pair[1].name);
        assert!(pair[0].needs.len() > pair[1].needs.len());
    }
    for baseline in &x86 {
        for need in baseline.needs {
            assert!(FEATURES.iter().any(|f| f.linux == *need), "{} needs {need}, which FEATURES does not list", baseline.name);
        }
    }
    let (mut linux, mut mac, mut windows) = (Vec::new(), Vec::new(), Vec::new());
    for feature in &FEATURES {
        linux.push(feature.linux);
        mac.push(feature.mac);
        if feature.windows != 0 {
            windows.push(feature.windows);
        }
    }
    let unique = |mut list: Vec<String>| {
        let all = list.len();
        list.sort();
        list.dedup();
        list.len() == all
    };
    assert!(unique(linux.iter().map(|s| s.to_string()).collect()), "a Linux name is there twice");
    assert!(unique(mac.iter().map(|s| s.to_string()).collect()), "a Mac name is there twice");
    assert!(unique(windows.iter().map(|n| n.to_string()).collect()), "a Windows number is there twice");
    // every feature of x86-64-v2 has a call on Windows except what Windows has no call for: the levels are told apart by the others
    for level in ["x86-64-v2", "x86-64-v3", "x86-64-v4"] {
        let baseline = BASELINES.iter().find(|b| b.name == level).unwrap();
        let probed = baseline.needs.iter().filter(|need| FEATURES.iter().any(|f| f.linux == **need && f.windows != 0)).count();
        assert!(probed > 0, "{level} has no feature that Windows can ask");
    }
}

/// The /proc/cpuinfo and sysctl files that the install tests read (`libs/azci-tools/install/baseline-test.sh`): the flags of the owner's
/// Linux box (an AMD FX-8320), and of processor models. The scripts and this table must agree on each of them.
const CPUINFO: [(&str, &str, &[&str]); 8] = [
    ("fx-8320", include_str!("../../azci-tools/install/cpuinfo/fx-8320.txt"), &["x86-64-v2"]),
    ("westmere", include_str!("../../azci-tools/install/cpuinfo/westmere.txt"), &["x86-64-v2"]),
    ("sandy-bridge", include_str!("../../azci-tools/install/cpuinfo/sandy-bridge.txt"), &["x86-64-v2"]),
    ("haswell", include_str!("../../azci-tools/install/cpuinfo/haswell.txt"), &["x86-64-v3", "x86-64-v2"]),
    ("haswell-no-movbe", include_str!("../../azci-tools/install/cpuinfo/haswell-no-movbe.txt"), &["x86-64-v2"]),
    ("skylake-avx512", include_str!("../../azci-tools/install/cpuinfo/skylake-avx512.txt"), &["x86-64-v4", "x86-64-v3", "x86-64-v2"]),
    ("core2", include_str!("../../azci-tools/install/cpuinfo/core2.txt"), &[]),
    ("arm64", include_str!("../../azci-tools/install/cpuinfo/arm64.txt"), &[]),
];

#[test]
fn the_cpuinfo_files_of_the_install_tests_give_the_levels_that_the_scripts_expect() {
    for (name, text, want) in CPUINFO {
        let target = if name == "arm64" { ARM } else { X86 };
        let machine = Machine::new(target, &flags_of_cpuinfo(text)).unwrap();
        let want: Vec<&str> = if name == "arm64" { vec!["armv8-neon"] } else { want.to_vec() };
        assert_eq!(machine.baselines, want, "{name}");
    }
    // the same two processors, as an Intel Mac says their features
    let haswell = flags_of_sysctl(include_str!("../../azci-tools/install/cpuinfo/mac-haswell-sysctl.txt"));
    assert_eq!(Machine::new("x86_64-apple-darwin", &haswell).unwrap().baselines, ["x86-64-v3", "x86-64-v2"]);
    let core2 = flags_of_sysctl(include_str!("../../azci-tools/install/cpuinfo/mac-core2-sysctl.txt"));
    assert!(Machine::new("x86_64-apple-darwin", &core2).unwrap().baselines.is_empty());
}

#[test]
fn only_apple_silicon_needs_no_flags() {
    assert_eq!(Machine::new("aarch64-apple-darwin", &[]).unwrap().baselines, ["armv8-neon"]);
    assert!(Machine::new("x86_64-apple-darwin", &[]).unwrap().baselines.is_empty(), "an Intel Mac that does not tell runs no level");
}

#[test]
fn the_flags_of_cpuinfo_are_those_of_the_first_processor_that_has_them() {
    assert_eq!(flags_of_cpuinfo("processor\t: 0\nflags\t\t: a b  c\nflags : x\n"), ["a", "b", "c"]);
    assert_eq!(flags_of_cpuinfo("Features\t: fp asimd\n"), ["fp", "asimd"]);
    assert!(flags_of_cpuinfo("model name : x\n").is_empty());
    assert!(flags_of_cpuinfo("").is_empty());
    assert_eq!(flags_of_sysctl("SSE2 AVX1.0 unknown LZCNT"), ["sse2", "avx", "abm"]);
}

#[cfg(feature = "mesh")]
#[test]
fn a_release_is_asked_for_by_the_kinds_the_machine_runs_the_best_first() {
    let musl = "x86_64-unknown-linux-musl";
    assert_eq!(release_kinds(musl, &["x86-64-v3", "x86-64-v2"]), [format!("{musl}-x86-64-v3"), format!("{musl}-x86-64-v2"), musl.to_string()]);
    assert_eq!(release_kinds(musl, &["x86-64-v2"]), [format!("{musl}-x86-64-v2"), musl.to_string()]);
    // a machine that does not tell asks for the lowest level, and the run of the file decides
    assert_eq!(release_kinds(musl, &[]), [format!("{musl}-x86-64-v2"), musl.to_string()]);
    // arm64 has the one file
    assert_eq!(release_kinds("aarch64-unknown-linux-musl", &["armv8-neon"]), ["aarch64-unknown-linux-musl"]);
    assert_eq!(release_kinds("aarch64-apple-darwin", &["armv8-neon"]), ["aarch64-apple-darwin"]);
    // the kind tells its target and level again
    assert_eq!(split_kind("x86_64-unknown-linux-musl-x86-64-v2"), (musl, Some("x86-64-v2")));
    assert_eq!(split_kind("x86_64-unknown-linux-musl-x86-64-v4"), (musl, Some("x86-64-v4")));
    assert_eq!(split_kind(musl), (musl, None));
    assert_eq!(split_kind("aarch64-apple-darwin"), ("aarch64-apple-darwin", None));
    assert_eq!(split_kind("x86_64-unknown-linux-musl-x86-64-v1"), ("x86_64-unknown-linux-musl-x86-64-v1", None), "v1 is no level");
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
    assert_eq!(baselines(X86, WESTMERE), ["x86-64-v2"]);
    assert_eq!(baselines(X86, SANDY_BRIDGE), ["x86-64-v2"]);
    assert_eq!(baselines(X86, HASWELL), ["x86-64-v3", "x86-64-v2"]);
    // the store of these tests has artifacts at v3 only: the two that the engine refused take none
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
    let x86 = Machine::new(X86, &flags(&v3())).unwrap();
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
    let x86 = Machine::new(X86, &flags(&v3())).unwrap();
    let twice = vec![artifact(X86, "x86-64-v3", "sha384:zz"), artifact(X86, "x86-64-v3", "sha384:aa")];
    assert_eq!(digest_for(&x86, &twice).as_deref(), Some("sha384:aa"));
}

#[test]
fn a_machine_takes_the_row_of_its_best_level_and_a_lower_one_when_the_store_has_none_higher() {
    let rows = vec![artifact(X86, "x86-64-v2", "sha384:r2"), artifact(X86, "x86-64-v3", "sha384:r3")];
    let (m4, m3, m2) = (
        Machine::new(X86, &flags(&v4())).unwrap(),
        Machine::new(X86, &flags(&v3())).unwrap(),
        Machine::new(X86, &flags(V2)).unwrap(),
    );
    assert_eq!(digest_for(&m4, &rows).as_deref(), Some("sha384:r3"), "no v4 row: the v3 row");
    assert_eq!(digest_for(&m3, &rows).as_deref(), Some("sha384:r3"));
    assert_eq!(digest_for(&m2, &rows).as_deref(), Some("sha384:r2"));
    let only_v2 = vec![artifact(X86, "x86-64-v2", "sha384:r2")];
    assert_eq!(digest_for(&m4, &only_v2).as_deref(), Some("sha384:r2"));
    let with_v4 = vec![artifact(X86, "x86-64-v4", "sha384:r4"), artifact(X86, "x86-64-v3", "sha384:r3")];
    assert_eq!(digest_for(&m4, &with_v4).as_deref(), Some("sha384:r4"));
    assert_eq!(digest_for(&m3, &with_v4).as_deref(), Some("sha384:r3"));
    assert_eq!(digest_for(&m2, &with_v4), None);
}

#[test]
fn the_newest_compiler_of_a_family_is_taken_and_an_exact_one_only_as_named() {
    let on = |compiler: &str, digest: &str| {
        let mut row = artifact(X86, "x86-64-v3", digest);
        row.insert("compiler".to_string(), json!(compiler));
        row
    };
    let x86 = Machine::new(X86, &flags(&v3())).unwrap();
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
    let x86 = Machine::new(X86, &flags(&v3())).unwrap();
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
    // an x86_64 machine below the floor (x86-64-v2) runs no baseline, an arm one always runs one
    assert!(!here.baselines.is_empty() || here.target.starts_with("x86_64"));
    assert!(here.target.ends_with("-linux-gnu") || here.target.ends_with("-apple-darwin"));
}
