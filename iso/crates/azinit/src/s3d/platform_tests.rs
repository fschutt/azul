//! [`super::Platform`]: decided once, and the only place that asks the probes.

use std::path::{Path, PathBuf};

use super::Platform;

#[test]
fn k10_platform_a_process_a_vm_and_hardware_are_told_apart_by_init_and_virtual_disks() {
    assert_eq!(Platform::of(false, false), Platform::Process);
    assert_eq!(Platform::of(false, true), Platform::Process);
    assert_eq!(Platform::of(true, true), Platform::Vm);
    assert_eq!(Platform::of(true, false), Platform::Hardware);
    assert!(Platform::Hardware.disks_are_hardware() && Platform::Hardware.under_init());
    assert!(
        Platform::Vm.is_vm() && Platform::Vm.under_init() && !Platform::Vm.disks_are_hardware()
    );
    assert!(Platform::Process.is_process() && !Platform::Process.under_init());
    // the health readings follow it: only real hardware reads init's
    for p in [Platform::Process, Platform::Vm] {
        assert!(
            super::super::health::HealthFiles::choose(p).process_mode(),
            "{p:?}"
        );
    }
    assert!(!super::super::health::HealthFiles::choose(Platform::Hardware).process_mode());
}

/// The platform is decided once per process: a later start, or a probe that would now answer
/// otherwise, changes nothing.
#[test]
fn k10_platform_is_decided_once_for_the_whole_run() {
    let first = Platform::current();
    assert_eq!(Platform::init(true), first);
    assert_eq!(Platform::init(false), first);
    assert_eq!(Platform::current(), first);
    // tests run as plain processes
    assert_eq!(first, Platform::Process);
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if p.is_dir() {
            sources(&p, out);
        } else if name.ends_with(".rs") && !name.ends_with("_tests.rs") {
            out.push(p);
        }
    }
}

/// The grep gate of the platform half of K10 (ARCH27 RF7): no code asks the probes itself (whether
/// s3d runs under init, whether its disks are virtual); it asks [`Platform`]. Bypass count 0.
#[test]
fn k10_platform_grep_gate_no_site_probes_the_platform_itself() {
    let mut files = Vec::new();
    sources(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    assert!(
        files.iter().any(|f| f.ends_with("s3d/upgrade.rs")),
        "the gate reads azinit's sources"
    );
    let mut found = Vec::new();
    for f in files {
        if f.ends_with("s3d/platform.rs") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&f) else {
            continue;
        };
        for (i, line) in text.lines().enumerate() {
            if line.starts_with("mod tests {") {
                break;
            }
            let code = line.trim_start();
            if code.starts_with("//") || code.contains("fn under_init()") {
                continue;
            }
            let probe = code
                .match_indices("under_init()")
                .any(|(at, _)| !code[..at].ends_with('.'));
            let virtual_disks =
                code.contains("virtual_disks()") || code.contains("set_virtual_disks(");
            if probe || virtual_disks {
                found.push(format!("{}:{}: {code}", f.display(), i + 1));
            }
        }
    }
    assert!(
        found.is_empty(),
        "{} sites probe the platform themselves; ask s3d::platform::Platform:\n{}",
        found.len(),
        found.join("\n")
    );
}
