//! [`super::Platform`]: decided once, and the only place that asks the probes.

use azlin_proto::pins::gate::{Allow, Gate, Needle, Root};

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

/// The platform probes, each with the lines it must find and the lines it must not (the shared
/// gate of `azlin_proto::pins::gate`).
fn probes() -> Vec<Needle> {
    vec![
        Needle::line(
            "under_init()",
            |l| {
                // a free call: no method (`.under_init()`), no longer name (`probe_under_init()`),
                // no declaration
                l.match_indices("under_init()")
                    .filter(|(at, _)| {
                        let before = &l[..*at];
                        !before.ends_with(|c: char| c == '.' || c == '_' || c.is_alphanumeric())
                            && !before.ends_with("fn ")
                    })
                    .count()
            },
            &[
                "    if under_init() {}",
                "    if super::upgrade::under_init() {}",
            ],
            &[
                "    if Platform::current().under_init() {}",
                "    pub fn under_init() -> bool { false }",
                "    fn probe_under_init() -> bool { false }",
            ],
        ),
        Needle::line(
            "virtual disks",
            |l| l.matches("virtual_disks()").count() + l.matches("set_virtual_disks(").count(),
            &[
                "    let v = virtual_disks();",
                "    set_virtual_disks(true);",
            ],
            &["    let v = Platform::current().disks_are_hardware();"],
        ),
        Needle::text(
            "parent_id()",
            &["    if std::os::unix::process::parent_id() != 1 {}"],
            &["    let me = std::process::id();"],
        ),
        Needle::text(
            "process::id() == 1",
            &["    if std::process::id() == 1 {}"],
            &["    if super::platform::this_process_is_init() {}"],
        ),
        Needle::text(
            "CONFIG_DIR).is_dir()",
            &["    let i = std::path::Path::new(super::admin::CONFIG_DIR).is_dir();"],
            &["    let p = std::path::Path::new(super::admin::CONFIG_DIR).join(\"x\");"],
        ),
        Needle::text(
            "present::dir(std::path::Path::new(",
            &["    let i = crate::util::present::dir(std::path::Path::new(super::admin::CONFIG_DIR));"],
            &["    let p = std::path::Path::new(super::admin::CONFIG_DIR).join(\"x\");"],
        ),
    ]
}

/// platform.rs, the one module that holds the probes.
const PLATFORM_RS: &str = "iso/crates/azinit/src/s3d/platform.rs";

/// The grep gate of the platform half of K10 (ARCH27 RF7): no code asks the probes itself (whether
/// s3d runs under init, whether its disks are virtual); it asks [`Platform`], which asks once
/// (platform.rs, each probe there once). It reads every file azinit compiles (test items and comments left out by the
/// lexer, a file it cannot read fails it). Bypass count 0.
#[test]
fn k10_platform_grep_gate_no_site_probes_the_platform_itself() {
    Gate {
        name: "K10: sites probe the platform themselves; ask s3d::platform::Platform",
        roots: &[Root {
            dir: "iso/crates/azinit/src",
            min_files: 100,
        }],
        needles: probes(),
        allows: &[
            Allow::exactly(
                PLATFORM_RS,
                "under_init()",
                1,
                "Decided asks its probe once",
            ),
            Allow::exactly(PLATFORM_RS, "parent_id()", 1, "probe_under_init"),
            Allow::exactly(
                PLATFORM_RS,
                "present::dir(std::path::Path::new(",
                1,
                "probe_under_init (a typed look: a stat that fails is no 'no init here')",
            ),
            Allow::exactly(PLATFORM_RS, "process::id() == 1", 1, "this_process_is_init"),
        ],
    }
    .run();
}

/// The gate's needles find their own planted probes and none of their clean lines.
#[test]
fn k10_the_platform_gate_finds_each_probe_and_nothing_else() {
    azlin_proto::pins::gate::self_test(&probes());
}

/// ARCH30-3: the probe's last question. init's folder is the last thing that decides, once for the life of the
/// process, whether a node under PID 1 is judged by the image's rules (SMART, the enterprise list, the burn-in) or
/// as a plain process's directories. It was `is_dir()`: false for a stat that fails, so a node whose folder could
/// not be looked at ran as a plain process for good. Now: there is under init, not there is a process, a stat that
/// FAILS is under init (the stricter platform). (RED: the old call read the link below as "no init".)
#[test]
fn x_arch30_3_a_config_dir_that_cannot_be_looked_at_is_under_init_and_not_a_plain_process() {
    let d = tempfile::tempdir().unwrap();
    let here = |p: &std::path::Path| super::config_dir_is_there(crate::util::present::dir(p));
    assert!(here(d.path()), "a folder is init's");
    assert!(!here(&d.path().join("none")), "NotFound: no init here");
    let file = d.path().join("a-file");
    std::fs::write(&file, b"x").unwrap();
    assert!(!here(&file), "no folder: no init here");
    // a link that points at itself: the stat fails (ELOOP), for root too
    let looped = d.path().join("looped");
    std::os::unix::fs::symlink("looped", &looped).unwrap();
    assert!(std::fs::metadata(&looped).is_err(), "setup: the stat fails");
    assert!(here(&looped), "a stat that fails is no 'no init here'");
    // below a regular file (ENOTDIR) and a planted EIO say the same
    assert!(here(&file.join("below")), "ENOTDIR is a stat that fails");
    let planted = crate::util::present::fault::plant(d.path());
    assert!(here(d.path()), "a planted EIO");
    assert_eq!(planted.fired(), 1);
}
