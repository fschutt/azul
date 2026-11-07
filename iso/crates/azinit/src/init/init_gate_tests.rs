//! The acceptance gates of ARCH28 RF33 (init as reconcilers: no disk I/O on PID 1's own thread),
//! read through `pins::gate` (comments and test items blanked by the lexer):
//!
//! - [`init_main_thread_touches_no_disk_path`]: the modules whose code runs on init's main thread
//!   name the disk modules (`disks`, `config`, `format`, `upgrade`) only through the disk worker -
//!   as, or inside, the arguments of a call of `ask` or `submit` - or by the few names listed
//!   here with their reason; and the disk APIs of the file system (`std::fs::`, `File::open`,
//!   `rustix::fs::`) stand in those modules only where they are counted, each with its reason.
//! - [`b7_16_no_code_of_init_flushes_every_disk_but_the_shutdown`]: the global `sync(2)` is the
//!   shutdown's alone.

use azlin_proto::pins::gate::{self, Allow, Hit, Needle, Root};
use azlin_proto::pins::source::{self, Tok};

const ROOTS: [Root; 1] = [Root {
    dir: "iso/crates/azinit/src",
    min_files: 100,
}];

/// The modules whose functions run on init's main thread (the main loop and what it calls).
const MAIN_THREAD: &[&str] = &[
    "iso/crates/azinit/src/init/mod.rs",
    "iso/crates/azinit/src/init/jobs.rs",
    "iso/crates/azinit/src/init/netx.rs",
    "iso/crates/azinit/src/init/status.rs",
    "iso/crates/azinit/src/init/supervisor.rs",
    "iso/crates/azinit/src/init/sys.rs",
];

/// The disk modules: what they do with a disk runs on the disk worker.
const DISK_MODULES: &[&str] = &["disks", "config", "format", "upgrade"];

/// The names of the disk modules the main thread may use directly, each with why it touches no
/// disk (or is bounded on the way down).
const MAIN_MAY_USE: &[(&str, &str, &str)] = &[
    (
        "disks",
        "mounted_data_dirs",
        "the kernel's table of mounts (procfs)",
    ),
    (
        "disks",
        "requests_waiting",
        "a look at the request directory (tmpfs)",
    ),
    ("disks", "DATA_ROOT", "a constant"),
    ("disks", "META_LABEL", "a constant"),
    (
        "disks",
        "is_mounted",
        "the kernel's table of mounts (procfs), at shutdown",
    ),
    (
        "disks",
        "unmount_all",
        "the shutdown's unmounts, each bounded (sys::run_bounded) on the way down",
    ),
    (
        "config",
        "metadata",
        "the cloud's metadata service, over the network",
    ),
    (
        "config",
        "changes_pending",
        "a look at the request directory (tmpfs)",
    ),
    ("config", "Source", "a type"),
    (
        "config",
        "ESP_MOUNT",
        "a constant (the shutdown's lazy unmount)",
    ),
    ("format", "Formats", "the handle the worker shares, a list"),
    (
        "upgrade",
        "pending_handoff",
        "a small read of /run/azlin/next/ready (tmpfs, through safe_fs)",
    ),
    (
        "upgrade",
        "record_failure",
        "a write into /run/azlin/next (tmpfs)",
    ),
];

/// The token ranges (indices of the arguments) of every call of `ask(..)` and `submit(..)` in `t`:
/// what stands inside runs on the disk worker.
fn worker_arguments(t: &[(Tok, std::ops::Range<usize>)]) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    for (i, (tok, _)) in t.iter().enumerate() {
        let calls = matches!(tok, Tok::Ident(w) if w == "ask" || w == "submit")
            && t.get(i + 1).is_some_and(|(n, _)| n.is_punct('('));
        if !calls {
            continue;
        }
        let mut depth = 0usize;
        let mut end = t.len();
        for (j, (x, _)) in t.iter().enumerate().skip(i + 1) {
            if x.is_punct('(') {
                depth += 1;
            } else if x.is_punct(')') {
                depth -= 1;
                if depth == 0 {
                    end = j;
                    break;
                }
            }
        }
        out.push(i + 2..end);
    }
    out
}

/// The paths into the disk modules (`disks::mount_data`) in `code` that stand outside the
/// arguments of a call of the disk worker and are not one of [`MAIN_MAY_USE`]: line and path.
fn off_worker_disk_paths(code: &str) -> Vec<(usize, String)> {
    let (t, _) = source::lex_spans(code);
    let on_worker = worker_arguments(&t);
    let mut out = Vec::new();
    for i in 0..t.len() {
        let (
            Some((Tok::Ident(module), at)),
            Some((c1, _)),
            Some((c2, _)),
            Some((Tok::Ident(item), _)),
        ) = (t.get(i), t.get(i + 1), t.get(i + 2), t.get(i + 3))
        else {
            continue;
        };
        if !DISK_MODULES.contains(&module.as_str()) || !c1.is_punct(':') || !c2.is_punct(':') {
            continue;
        }
        // `crate::s3d::upgrade::..` is s3d's module of the same name
        if i >= 3
            && t.get(i - 1).is_some_and(|(x, _)| x.is_punct(':'))
            && t.get(i - 3).is_some_and(|(x, _)| x.is_ident("s3d"))
        {
            continue;
        }
        if on_worker.iter().any(|r| r.contains(&i)) {
            continue;
        }
        if MAIN_MAY_USE
            .iter()
            .any(|(m, f, _)| m == module && f == item)
        {
            continue;
        }
        out.push((
            code[..at.start].matches('\n').count() + 1,
            format!("{module}::{item}"),
        ));
    }
    out
}

/// The disk APIs of the file system, as the gate counts them.
fn disk_api_needles() -> Vec<Needle> {
    vec![
        Needle::text(
            "std::fs::",
            &["let s = std::fs::read_to_string(p)?;"],
            &["let s = safe_fs::read_regular_string(p, 64)?;"],
        ),
        Needle::text(
            "File::open",
            &["let f = File::open(p)?;"],
            &["let f = safe_fs::open_regular(p)?;"],
        ),
        Needle::text(
            "rustix::fs::",
            &["rustix::fs::sync();"],
            &["rustix::mount::mount(a, b, c, d, e)?;"],
        ),
    ]
}

/// The allowances: each use of a disk API in the main thread's modules, with the file system it
/// is on. None of them is a disk: tmpfs (`/run`), procfs, sysfs and devtmpfs.
fn allows() -> Vec<Allow> {
    const TMPFS: &str = "tmpfs, procfs or sysfs: not a disk";
    vec![
        Allow::exactly("iso/crates/azinit/src/init/mod.rs", "std::fs::", 9, "the run directories and node.toml's copy (tmpfs /run), the early mounts' table and targets, the boot id (procfs)"),
        Allow::exactly("iso/crates/azinit/src/init/netx.rs", "std::fs::", 1, "node.toml's copy in /run (tmpfs): its length and time"),
        Allow::exactly("iso/crates/azinit/src/init/supervisor.rs", "std::fs::", 1, "/proc/<pid>/status of a child just started"),
        Allow::exactly("iso/crates/azinit/src/init/sys.rs", "std::fs::", 5, TMPFS),
        Allow::exactly("iso/crates/azinit/src/init/sys.rs", "File::open", 1, "syncfs of a mount point (a job of the disk worker or the shutdown)"),
        Allow::exactly("iso/crates/azinit/src/init/sys.rs", "rustix::fs::", 3, "chown of tmpfs paths, the shutdown's global flush (sync_all), syncfs of one mount"),
    ]
}

/// The hits of the disk-API needles in the main thread's modules.
fn disk_api_hits() -> Vec<Hit> {
    let files: Vec<_> = gate::files(&ROOTS)
        .into_iter()
        .filter(|f| MAIN_THREAD.contains(&f.rel.as_str()))
        .collect();
    assert_eq!(
        files.len(),
        MAIN_THREAD.len(),
        "the gate reads every module"
    );
    gate::hits(&files, &disk_api_needles())
}

/// RF33 `init_main_thread_touches_no_disk_path`: nothing of the main thread's code names a function
/// of the disk modules outside a call of the worker but the listed ones, and the disk APIs of the
/// file system stand in its modules only where they are counted. Mutation check, written down and
/// run by hand: call `config::local()` or `disks::mount_data(..)` from `main` and the first part
/// names it; put `File::open("/dev/sda")` into `main` and the second counts one more.
#[test]
fn init_main_thread_touches_no_disk_path() {
    gate::self_test(&disk_api_needles());
    // the finder of the first part takes its planted cases and not its clean ones
    let planted = "fn main() {\n    let m = disks::mount_data(1);\n}\n";
    assert_eq!(
        off_worker_disk_paths(planted),
        vec![(2, "disks::mount_data".to_string())]
    );
    let on_the_worker = "fn main() {\n    worker().ask(\"x\", L, || disks::mount_data(1));\n    let t = worker().submit(\"y\", config::local);\n}\n";
    assert!(off_worker_disk_paths(on_the_worker).is_empty());
    let listed = "fn main() {\n    let d = disks::mounted_data_dirs();\n    let s = crate::s3d::upgrade::cmdline_value(\"x\");\n}\n";
    assert!(off_worker_disk_paths(listed).is_empty());
    // the first part: the code of the modules the main thread runs
    let mut stray = Vec::new();
    for f in gate::files(&ROOTS) {
        if !MAIN_THREAD.contains(&f.rel.as_str()) {
            continue;
        }
        for (line, path) in off_worker_disk_paths(&f.text) {
            stray.push(format!("{}:{line}: {path}", f.rel));
        }
    }
    assert!(
        stray.is_empty(),
        "the main thread names a disk module's function outside a call of the disk worker:\n{}",
        stray.join("\n")
    );
    // the second part: the disk APIs, counted
    let wrong = gate::judge(&disk_api_hits(), &allows());
    assert!(
        wrong.is_empty(),
        "init_main_thread_touches_no_disk_path: {} finding(s):\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// REVIEW28 B7-16: two global `sync(2)` calls ran on init's main loop with no limit, and one disk
/// that cannot flush held both for good. The global flush is the shutdown's alone (`sys::sync_all`,
/// on a thread outside the pool); everything else flushes the one file system it wrote
/// (`sys::syncfs`).
#[test]
fn b7_16_no_code_of_init_flushes_every_disk_but_the_shutdown() {
    let needles = vec![
        Needle::text(
            "rustix::fs::sync(",
            &["rustix::fs::sync();"],
            &["rustix::fs::syncfs(&dir)?;"],
        ),
        Needle::text(
            "sys::sync()",
            &["super::sys::sync();"],
            &["super::sys::syncfs(path)?;"],
        ),
    ];
    gate::self_test(&needles);
    let files: Vec<_> = gate::files(&ROOTS)
        .into_iter()
        .filter(|f| f.rel.starts_with("iso/crates/azinit/src/init/"))
        .collect();
    assert!(files.len() >= 20, "init's files: {}", files.len());
    let allows = [Allow::exactly(
        "iso/crates/azinit/src/init/sys.rs",
        "rustix::fs::sync(",
        1,
        "the shutdown's flush of every file system, on a thread outside the pool (sync_all)",
    )];
    let wrong = gate::judge(&gate::hits(&files, &needles), &allows);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
