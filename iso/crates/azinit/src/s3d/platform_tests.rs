//! [`super::Platform`]: decided once, and the only place that asks the probes.

use std::path::{Path, PathBuf};

use super::{Decided, Platform};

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

/// The platform is decided once (TESTREVIEW27: the probe injected, so a recomputed one would
/// show): after a first answer of hardware, a later probe saying "no init" and a later start
/// with virtual disks change nothing, and the probe is not even asked again.
#[test]
fn k10_platform_is_decided_once_for_the_whole_run() {
    let d = Decided::new();
    let asked = std::cell::Cell::new(0);
    let probe = |answer: bool| {
        let asked = &asked;
        move || {
            asked.set(asked.get() + 1);
            answer
        }
    };
    assert_eq!(d.get_or_decide(probe(true), false), Platform::Hardware);
    assert_eq!(d.get_or_decide(probe(false), true), Platform::Hardware);
    assert_eq!(d.get_or_decide(probe(false), false), Platform::Hardware);
    assert_eq!(asked.get(), 1, "the probe is asked once");
    // the process's own: tests run as plain processes, and it too answers the same each time
    let first = Platform::current();
    assert_eq!(Platform::init(true), first);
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

/// The probe a line of source asks itself, if any: whether s3d runs under init (its own
/// `under_init()`, the parent's pid, init's request directory), whether this process is PID 1,
/// whether the disks are virtual.
fn probes_the_platform(code: &str) -> Option<&'static str> {
    let bare_under_init = code
        .match_indices("under_init()")
        .any(|(at, _)| !code[..at].ends_with('.') && !code[..at].ends_with("fn "));
    if bare_under_init {
        return Some("under_init()");
    }
    [
        "virtual_disks()",
        "set_virtual_disks(",
        "parent_id()",
        "process::id() == 1",
        "CONFIG_DIR).is_dir()",
    ]
    .into_iter()
    .find(|n| code.contains(n))
}

/// The gate's own needles: one planted line each is found, the platform's own answers are not.
#[test]
fn k10_platform_grep_gate_finds_every_needle_it_names() {
    for planted in [
        "if !upgrade::under_init() {",
        "let p = under_init();",
        "if health::virtual_disks() {",
        "health::set_virtual_disks(true);",
        "if std::os::unix::process::parent_id() != 1 {",
        "if std::process::id() == 1 {",
        "std::path::Path::new(super::admin::CONFIG_DIR).is_dir()",
    ] {
        assert!(probes_the_platform(planted).is_some(), "{planted}");
    }
    for fine in [
        "if Platform::current().under_init() {",
        "let under_init = platform.under_init();",
        "virtual_disks: platform.is_vm(),",
        "fn under_init(self) -> bool {",
    ] {
        assert_eq!(probes_the_platform(fine), None, "{fine}");
    }
}

/// The grep gate of the platform half of K10 (ARCH27 RF7): no code asks the probes itself; it
/// asks [`Platform`] (or `this_process_is_init`), whose module alone holds them. Bypass count 0.
#[test]
fn k10_platform_grep_gate_no_site_probes_the_platform_itself() {
    let mut files = Vec::new();
    sources(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    assert!(
        files.iter().any(|f| f.ends_with("util/logging.rs")) && files.len() > 50,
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
            if code.starts_with("//") {
                continue;
            }
            if let Some(n) = probes_the_platform(code) {
                found.push(format!("{}:{}: {n}: {code}", f.display(), i + 1));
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
