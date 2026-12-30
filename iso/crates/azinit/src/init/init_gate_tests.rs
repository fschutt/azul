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
    "iso/crates/azinit/src/init/config_source.rs",
    "iso/crates/azinit/src/init/installer.rs",
    "iso/crates/azinit/src/init/jobs.rs",
    "iso/crates/azinit/src/init/netx.rs",
    "iso/crates/azinit/src/init/reconcile.rs",
    "iso/crates/azinit/src/init/start.rs",
    "iso/crates/azinit/src/init/status.rs",
    "iso/crates/azinit/src/init/supervisor.rs",
    "iso/crates/azinit/src/init/sys.rs",
];

/// The disk modules: what they do with a disk runs on the disk worker.
const DISK_MODULES: &[&str] = &[
    "disk",
    "disks",
    "disk_reconcile",
    "config",
    "format",
    "upgrade",
];

/// The names of the disk modules the main thread may use directly, each with why it touches no
/// disk (or is bounded on the way down).
const MAIN_MAY_USE: &[(&str, &str, &str)] = &[
    (
        "disk",
        "OnDisk",
        "a type: what a look at a disk has found (installer.rs)",
    ),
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
    (
        "disk_reconcile",
        "DiskReconcilers",
        "the shared handle: its state behind a lock, asked whether a pass is due without waiting; the passes are the worker's",
    ),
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
        Allow::exactly("iso/crates/azinit/src/init/installer.rs", "std::fs::", 2, "the command line of the kernel, and /proc/<pid>/status of a program at the door"),
        Allow::exactly("iso/crates/azinit/src/init/mod.rs", "std::fs::", 9, "the run directories and node.toml's copy (tmpfs /run), the early mounts' table and targets, the boot id (procfs)"),
        Allow::exactly("iso/crates/azinit/src/init/netx.rs", "std::fs::", 1, "node.toml's copy in /run (tmpfs): its length and time"),
        Allow::exactly("iso/crates/azinit/src/init/supervisor.rs", "std::fs::", 2, "/proc/<pid>/status of a child just started, and the pipe with its settings"),
        Allow::exactly("iso/crates/azinit/src/init/supervisor.rs", "rustix::fs::", 1, "that pipe does not block"),
        Allow::exactly("iso/crates/azinit/src/init/sys.rs", "std::fs::", 3, TMPFS),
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

/// REVIEW28 X-AR4-27: four full passes over every block device ran in one boot (the ESP, the data
/// disks, the metadata SSD, the blank list), each with its own bounded calls. The devices are read
/// in one place now, `Census::take_of` (one bounded call per device, keyed), and everything init
/// wants to know comes out of its answer: the reader of a device's bytes (`read_at`) and of a
/// disk's two ends (`ends_are_blank`) are called by `census.rs` alone, and no pass of the old kind
/// (`probe_labels`, `find_fat_labels`, `probe_data_labels`) is left.
#[test]
fn x_ar4_27_the_devices_are_read_in_one_place() {
    let needles = vec![
        Needle::text(
            "read_at(",
            &["let s = disks::read_at(name, 0, 512)?;"],
            &["let s = safe_fs::read_regular(p, 512)?;"],
        ),
        Needle::text(
            "ends_are_blank(",
            &["super::format::ends_are_blank(name)"],
            &["parse::disk_is_blank(&h, &t)"],
        ),
        Needle::text(
            "probe_labels(",
            &["let all = probe_labels(&devs, xfs_label, limit);"],
            &["let all = census.xfs_labels();"],
        ),
        Needle::text(
            "find_fat_labels(",
            &["let esps = find_fat_labels(\"AZLINESP\");"],
            &["let esps = census.fat_volumes(\"AZLINESP\");"],
        ),
        Needle::text(
            "probe_data_labels(",
            &["let used = probe_data_labels();"],
            &["let used = census.data_labels();"],
        ),
    ];
    gate::self_test(&needles);
    let files: Vec<_> = gate::files(&ROOTS)
        .into_iter()
        .filter(|f| f.rel.starts_with("iso/crates/azinit/src/init/"))
        .collect();
    let allows = [
        Allow::exactly(
            "iso/crates/azinit/src/init/disks.rs",
            "read_at(",
            1,
            "the definition: a read of bytes of one device, called by the census only",
        ),
        Allow::exactly(
            "iso/crates/azinit/src/init/census.rs",
            "read_at(",
            1,
            "the census: the first sector of each device",
        ),
        Allow::exactly(
            "iso/crates/azinit/src/init/format.rs",
            "ends_are_blank(",
            1,
            "the definition: both ends of a whole disk, called by the census only",
        ),
        Allow::exactly(
            "iso/crates/azinit/src/init/census.rs",
            "ends_are_blank(",
            1,
            "the census: a whole disk whose first sector is zero",
        ),
    ];
    let wrong = gate::judge(&gate::hits(&files, &needles), &allows);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The needles of root's mutations by PATH. In a tree s3d owns, each is a check-then-act on names
/// s3d can swap; those go through [`Beneath`](super::beneath::Beneath) (REVIEW28 B7-10, X-AR4-29).
fn path_mutation_needles() -> Vec<Needle> {
    vec![
        Needle::text(
            "OpenOptions::new",
            &["let f = std::fs::OpenOptions::new().append(true).open(p)?;"],
            &["let f = tree.create_new(p, true, 0o644)?;"],
        ),
        Needle::text(
            "File::create",
            &["let f = std::fs::File::create(p)?;"],
            &["let f = tree.create_new(p, false, 0o644)?;"],
        ),
        Needle::text(
            "create_dir_all",
            &["std::fs::create_dir_all(p)?;"],
            &["tree.mkdir(p, 0o755)?;"],
        ),
        Needle::text(
            "remove_dir_all",
            &["let _ = std::fs::remove_dir_all(&d);"],
            &["tree.remove_all(&d)?;"],
        ),
        Needle::text(
            "fs::rename(",
            &["std::fs::rename(a, b)?;"],
            &["tree.rename(a, b)?;"],
        ),
        Needle::text(
            "rename_synced(",
            &["durable::rename_synced(&a, &b)?;"],
            &["tree.rename(&a, &b)?;"],
        ),
        Needle::text(
            "fs::remove_file(",
            &["std::fs::remove_file(p)?;"],
            &["tree.remove_file(p)?;"],
        ),
        // a replace by path creates a staging file in the directory of the path and renames it: in
        // a tree s3d owns, through a link s3d planted (X-DELTA-NODE-INIT-20: the panic hook did)
        Needle::text(
            "DurableFile",
            &["let _ = DurableFile::new(dir.join(\"panic-1.txt\")).replace(b\"x\");"],
            &["let f = sub.create_new(Path::new(\"panic-1.txt\"), false, 0o644)?;"],
        ),
    ]
}

/// RF33 stage 5, the `Beneath` allowances: root's mutations by path in `init/`, counted, each with
/// why no name s3d controls is resolved by them. What is left in a tree s3d owns goes through
/// `Beneath`: the log ring's segments, boot directories and status (`ring.rs`), the sweep of the
/// request directory (`config.rs`). Mutant, run by hand: put `std::fs::OpenOptions::new()` back
/// into `Store::rotate` and the first count names ring.rs.
#[test]
fn b7_10_root_mutates_nothing_in_a_tree_s3d_owns_by_path() {
    let needles = path_mutation_needles();
    gate::self_test(&needles);
    let files: Vec<_> = gate::files(&ROOTS)
        .into_iter()
        .filter(|f| f.rel.starts_with("iso/crates/azinit/src/init/"))
        .collect();
    assert!(files.len() >= 20, "init's files: {}", files.len());
    const DEVICE: &str = "a device (the console, /dev/kmsg, /dev/watchdog), not a file of a tree";
    const MOUNT: &str =
        "root's own path: a mount point made on the RAM root, or a directory of /run";
    const INSTALLER: &str =
        "the notes of a server that was started from the ISO, under /run/azlin/iso (root's tmpfs)";
    const REQUEST: &str = "the final name of a request s3d left in a directory under /run/azlin, which s3d cannot move (its parent is root's): an unlink never follows a link";
    let allows = [
        Allow::exactly("iso/crates/azinit/src/init/log.rs", "OpenOptions::new", 1, DEVICE),
        Allow::exactly("iso/crates/azinit/src/init/consoles.rs", "OpenOptions::new", 1, "the device of a console under /dev (devtmpfs, root's): its name comes from the kernel and has letters and digits only"),
        Allow::exactly("iso/crates/azinit/src/init/panic.rs", "OpenOptions::new", 1, DEVICE),
        Allow::exactly("iso/crates/azinit/src/init/watchdog.rs", "OpenOptions::new", 1, DEVICE),
        Allow::exactly("iso/crates/azinit/src/init/disks.rs", "create_dir_all", 4, MOUNT),
        Allow::exactly("iso/crates/azinit/src/init/data_disk.rs", "create_dir_all", 1, MOUNT),
        Allow::exactly("iso/crates/azinit/src/init/format.rs", "create_dir_all", 1, "the readings directory under /run/azlin (root's tmpfs)"),
        Allow::exactly("iso/crates/azinit/src/init/mod.rs", "create_dir_all", 2, MOUNT),
        Allow::exactly("iso/crates/azinit/src/init/config.rs", "create_dir_all", 3, "the mount points of the ESPs, under /boot and /run/azlin: root's own"),
        Allow::exactly("iso/crates/azinit/src/init/upgrade.rs", "create_dir_all", 1, "a slot's directory on the ESP (FAT, root's boot disk)"),
        Allow::exactly("iso/crates/azinit/src/init/ring.rs", "create_dir_all", 1, "the PARENT of the ring's root - the mount point of a data disk, /run/azlin - root's own path; the root itself and everything in it go through Beneath"),
        Allow::exactly("iso/crates/azinit/src/init/disks.rs", "fs::remove_file(", 1, REQUEST),
        Allow::exactly("iso/crates/azinit/src/init/smartd.rs", "fs::remove_file(", 1, REQUEST),
        Allow::exactly("iso/crates/azinit/src/init/pstore.rs", "fs::remove_file(", 1, "a record in the kernel's pstore, freed once read: root's pseudo file system"),
        Allow::exactly("iso/crates/azinit/src/init/upgrade.rs", "fs::remove_file(", 2, "files on the ESP and the hand-over's `ready` marker in /run/azlin/next: final names, never followed"),
        Allow::exactly("iso/crates/azinit/src/init/ring.rs", "fs::remove_file(", 2, "the TMPFS ring's own segment and status (root's /run/azlin/log), once they are copied into the disk ring"),
        Allow::exactly("iso/crates/azinit/src/init/disks.rs", "DurableFile", 1, "labels.json in the readings directory under /run/azlin (root's tmpfs)"),
        Allow::exactly("iso/crates/azinit/src/init/format.rs", "DurableFile", 2, "the blank list and the format answers in the readings directory under /run/azlin (root's tmpfs)"),
        Allow::exactly("iso/crates/azinit/src/init/logship.rs", "DurableFile", 2, "the shipped marker under /run/azlin (root's tmpfs)"),
        Allow::exactly("iso/crates/azinit/src/init/mod.rs", "DurableFile", 1, "init's copy of node.toml under /run/azlin (root's tmpfs)"),
        Allow::exactly("iso/crates/azinit/src/init/own_settings.rs", "DurableFile", 2, "the node.toml of a slot on the ESP (FAT, the boot disk: root's)"),
        Allow::exactly("iso/crates/azinit/src/init/net.rs", "DurableFile", 1, "/etc/resolv.conf on the initramfs"),
        Allow::exactly("iso/crates/azinit/src/init/netx.rs", "DurableFile", 1, "the network extras' status under /run/azlin (root's tmpfs)"),
        Allow::exactly("iso/crates/azinit/src/init/smartd.rs", "DurableFile", 1, "the disk health readings under /run/azlin (root's tmpfs)"),
        Allow::exactly("iso/crates/azinit/src/init/installer/disk.rs", "DurableFile", 2, "the mark of the ISO on the ESP (FAT, the boot disk: root's)"),
        Allow::exactly("iso/crates/azinit/src/init/installer/network.rs", "DurableFile", 2, INSTALLER),
        Allow::exactly("iso/crates/azinit/src/init/installer/orders.rs", "DurableFile", 3, INSTALLER),
        Allow::exactly("iso/crates/azinit/src/init/upgrade.rs", "DurableFile", 17, "the ESP (FAT, the boot disk: root's) and the hand-over's failure record under /run/azlin/next (root's directory)"),
    ];
    let wrong = gate::judge(&gate::hits(&files, &needles), &allows);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The top-level function `name` of `text` (code with comments and test items blanked, as
/// `gate::files` gives it): from its signature to the next item at the start of a line.
fn function_body<'a>(text: &'a str, signature: &str) -> Option<&'a str> {
    let start = text.find(signature)?;
    let rest = text.get(start..)?;
    // the next top-level item starts at the beginning of a line
    let end = [
        "\nfn ",
        "\npub fn ",
        "\npub(crate) fn ",
        "\nstruct ",
        "\nimpl ",
        "\n#[",
    ]
    .iter()
    .filter_map(|next| rest.get(signature.len()..)?.find(next))
    .min()
    .map_or(rest.len(), |at| at + signature.len());
    rest.get(..end)
}

/// Checks that `calls` each stand once in `body`, in this order. The first fault, in words.
fn in_this_order(body: &str, calls: &[&str]) -> Result<(), String> {
    let mut last = 0;
    for call in calls {
        let mut found = body.match_indices(call).map(|(at, _)| at);
        let at = found
            .next()
            .ok_or_else(|| format!("`{call}` is never called"))?;
        if found.next().is_some() {
            return Err(format!("`{call}` is called more than once"));
        }
        if at < last {
            return Err(format!(
                "`{call}` comes before the step the order puts first"
            ));
        }
        last = at;
    }
    Ok(())
}

/// X-DELTA-NODE-INIT-18: the tests of the sysctls pinned the partition of `SYSCTLS` and not the
/// order `main` runs them in, so deleting `sysctls_after_network();` or moving it above
/// `net::configure` kept every test green - and with the reverse-path filter set before the lease
/// is applied the kernel calls the DHCP offer a martian (X-DELTA-NODE-DATA-6). The order is read
/// from the code of `main`; the helper finds a planted misorder and not the right one.
#[test]
fn x_delta_node_init_18_main_sets_the_reverse_path_filter_after_the_network_is_configured() {
    let order = ["sysctls();", "net::configure(", "sysctls_after_network();"];
    let right = "pub fn main(a: &[String]) {\n    sysctls();\n    let x = net::configure(n, &d);\n    sysctls_after_network();\n}\n";
    assert_eq!(
        in_this_order(function_body(right, "pub fn main(").unwrap(), &order),
        Ok(())
    );
    for (planted, why) in [
        (
            "pub fn main(a: &[String]) {\n    sysctls();\n    sysctls_after_network();\n    net::configure(n, &d);\n}\n",
            "comes before",
        ),
        (
            "pub fn main(a: &[String]) {\n    sysctls();\n    net::configure(n, &d);\n}\n",
            "never called",
        ),
        (
            "pub fn main(a: &[String]) {\n    sysctls();\n    net::configure(n, &d);\n    sysctls_after_network();\n    sysctls_after_network();\n}\n",
            "more than once",
        ),
    ] {
        let err = in_this_order(function_body(planted, "pub fn main(").unwrap(), &order)
            .expect_err(planted);
        assert!(err.contains(why), "{err}");
    }
    // the code after main is not main's
    let after = "pub fn main(a: &[String]) {\n    sysctls();\n}\nfn other() {\n    net::configure(n, &d);\n}\n";
    assert!(!function_body(after, "pub fn main(")
        .unwrap()
        .contains("net::configure("));
    let files = gate::files(&ROOTS);
    let init = files
        .iter()
        .find(|f| f.rel == "iso/crates/azinit/src/init/mod.rs")
        .expect("init/mod.rs is compiled");
    let main = function_body(&init.text, "pub fn main(").expect("init has a main");
    assert_eq!(in_this_order(main, &order), Ok(()));
}

/// X-DELTA-NODE-INIT-23: `main` writes the per-interface settings of a static IPv6 interface before
/// the network is configured (its link comes up there) and reads the settings back once it is, and
/// each exactly once. Read from the code of `main`, as the order of the sysctls is.
#[test]
fn x_delta_node_init_23_main_writes_the_interface_settings_before_the_network_and_reads_them_back_after(
) {
    let order = [
        "apply_per_interface(",
        "net::configure(",
        "readback_per_interface(",
    ];
    let files = gate::files(&ROOTS);
    let init = files
        .iter()
        .find(|f| f.rel == "iso/crates/azinit/src/init/mod.rs")
        .expect("init/mod.rs is compiled");
    let main = function_body(&init.text, "pub fn main(").expect("init has a main");
    assert_eq!(in_this_order(main, &order), Ok(()));
    // the helper finds a read-back placed before the network, and one that is gone
    for (planted, why) in [
        (
            "pub fn main() {\n    readback_per_interface(&v);\n    apply_per_interface(&p);\n    net::configure(n, &d);\n}\n",
            "comes before",
        ),
        (
            "pub fn main() {\n    apply_per_interface(&p);\n    net::configure(n, &d);\n}\n",
            "never called",
        ),
    ] {
        let err = in_this_order(function_body(planted, "pub fn main(").unwrap(), &order)
            .expect_err(planted);
        assert!(err.contains(why), "{err}");
    }
}

/// X-DELTA-NODE-INIT-18: no test entered the wiring of the start gate in `main`: that the loop asks
/// `may_start_s3d` with the firewall's verdict, the disks' readiness and the clock's state, and
/// that s3d is started only in the arm that says Go. Read from the code of `main`.
#[test]
fn x_delta_node_init_18_s3d_is_started_only_where_the_start_gate_says_go() {
    let files = gate::files(&ROOTS);
    let init = files
        .iter()
        .find(|f| f.rel == "iso/crates/azinit/src/init/mod.rs")
        .expect("init/mod.rs is compiled");
    let main = function_body(&init.text, "pub fn main(").expect("init has a main");
    // s3d is started once, after the gate is asked, in the arm of its Go
    assert_eq!(
        in_this_order(
            main,
            &[
                "start::may_start_s3d(",
                "start::Gate::Go",
                "Some(start_s3d("
            ]
        ),
        Ok(())
    );
    // what the gate is asked with: the call, up to the `) {` that opens the match
    let at = main.find("start::may_start_s3d(").expect("asked");
    let call = main
        .get(at..)
        .and_then(|rest| rest.find(") {").and_then(|end| rest.get(..end)))
        .expect("the call of the start gate is closed");
    for source in [
        "extras.firewall.start_verdict()",
        "disks_ready",
        "status::clock_ok()",
        "sntp_began.elapsed()",
        "sntp::FIRST_SYNC",
    ] {
        assert!(
            call.contains(source),
            "the start gate is not asked with {source}: {call}"
        );
    }
    // and the gate has its Wait arm: a node that waits is not started
    assert!(
        main.contains("start::Gate::Wait("),
        "the Wait arm of the start gate is gone"
    );
}
