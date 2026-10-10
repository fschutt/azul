//! PID 1's panic hook (REVIEW-INIT-2026-10.md I1). The binary aborts on a panic (`panic = "abort"`),
//! and an aborting PID 1 panics the kernel. The hook writes the panic where the next run and Turso
//! find it (`/dev/kmsg` at level 2, and `panic-<run>.txt` in the ring's directory, synced), kills
//! the supervised children, and re-executes init (`/init --run=<n+1>`): PID 1 stays, the mounts and
//! the network stay, and the boot goes on (every step is safe to run twice, I18). After the third
//! re-execution of a boot it lets the abort happen: the kernel panics and `panic=10` reboots the
//! node (a new release then falls back to the old slot).

use std::ffi::CString;
use std::io::Write;
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use std::sync::OnceLock;

/// The child slots the hook kills (the supervisor keeps their pids here).
pub const S3D: usize = 0;
pub const LOGSHIP: usize = 1;

static RUN: AtomicU32 = AtomicU32::new(0);
static CHILDREN: [AtomicI32; 2] = [AtomicI32::new(0), AtomicI32::new(0)];
/// The path and arguments of the next run, made before any panic (none: the runs are used up).
static NEXT: OnceLock<Option<(CString, Vec<CString>)>> = OnceLock::new();

/// The pid in child slot `slot` (none: not running).
pub fn set_child(slot: usize, pid: Option<u32>) {
    if let Some(c) = CHILDREN.get(slot) {
        let pid = pid.and_then(|p| i32::try_from(p).ok()).unwrap_or(0);
        c.store(pid, Ordering::Relaxed);
    }
}

/// Installs the hook for run `run` of this boot.
pub fn install(run: u32) {
    RUN.store(run, Ordering::Relaxed);
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "/init".into());
    let next = super::next_run_argv(&exe, run).and_then(|argv| {
        let path = CString::new(exe.clone()).ok()?;
        let args = argv
            .into_iter()
            .map(|a| CString::new(a).ok())
            .collect::<Option<Vec<CString>>>()?;
        Some((path, args))
    });
    let _ = NEXT.set(next); // installed once per run
    std::panic::set_hook(Box::new(on_panic));
}

fn kmsg(line: &str) {
    if let Ok(mut k) = std::fs::OpenOptions::new().write(true).open("/dev/kmsg") {
        // nothing to do when even this fails: the file below still holds it
        let _ = k.write_all(format!("<2>azlin-init: {line}\n").as_bytes());
    }
}

fn on_panic(info: &std::panic::PanicHookInfo<'_>) {
    let run = RUN.load(Ordering::Relaxed);
    let msg = format!("init panicked (run {run}): {info}");
    kmsg(&msg);
    // next to the ring's segments, synced: the next run (or boot) reports it, logship ships that
    if let Some(dir) = super::ring::current_dir() {
        if let Ok(mut f) = std::fs::File::create(dir.join(format!("panic-{run}.txt"))) {
            let _ = f.write_all(msg.as_bytes()).and_then(|()| f.sync_all()); // kmsg has it too
        }
    }
    // the children go with this run; the next one starts them again
    for c in &CHILDREN {
        let pid = c.load(Ordering::Relaxed);
        if pid > 0 {
            let _ = super::sys::kill(pid, libc::SIGKILL); // gone already: fine
        }
    }
    match NEXT.get() {
        Some(Some((path, argv))) => {
            let err = super::sys::execv(path, argv);
            kmsg(&format!(
                "re-executing init failed: {err}; the kernel will reboot the node"
            ));
        }
        _ => kmsg("init panicked three times this boot: the kernel will reboot the node"),
    }
}
