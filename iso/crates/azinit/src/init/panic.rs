//! PID 1's panic hook. PID 1 never unwinds (the binary does, for s3d's requests only:
//! `util::panics`), and when PID 1 dies the kernel panics. So the hook tries to keep the node up
//! instead:
//!
//! 1. It records the panic where the next run and Turso find it: in `/dev/kmsg` at level 2, and in
//!    `panic-<run>.txt` next to the log ring, synced to disk.
//! 2. It kills the supervised children.
//! 3. It re-executes init as `/init --run=<n+1>`. The process stays PID 1, and the mounts and the
//!    network stay as they are. Every boot step is safe to run twice, so the boot simply goes on.
//!
//! After three re-executions in one boot it lets the abort happen. The kernel panics and
//! `panic=10` reboots the node. If a new release has not been promoted yet, that reboot starts the
//! old release again.

use std::ffi::CString;
use std::io::Write;
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use std::sync::OnceLock;

/// The child slots the hook kills (the supervisor keeps their pids here).
pub const S3D: usize = 0;
pub const LOGSHIP: usize = 1;

/// This run's number in the boot: 0 for the first start, one more for each re-execution.
static RUN: AtomicU32 = AtomicU32::new(0);
/// The pids of the supervised children, by slot. 0: not running. The supervisor writes them, the
/// hook kills them.
static CHILDREN: [AtomicI32; 2] = [AtomicI32::new(0), AtomicI32::new(0)];
/// The path and arguments for the next run, built at install time so the hook has less that can
/// fail. None when this boot's runs are used up.
static NEXT: OnceLock<Option<(CString, Vec<CString>)>> = OnceLock::new();

/// Records the pid in child `slot` (None: not running), for the hook to kill.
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
        // If even this fails there is nothing more to do. The panic file still has it.
        let _ = k.write_all(format!("<2>azlin-init: {line}\n").as_bytes());
    }
}

fn on_panic(info: &std::panic::PanicHookInfo<'_>) {
    // a guarded request's panic unwinds to its guard, whichever hook was put in last (C15)
    if crate::util::panics::catch_for_guard(info) {
        return;
    }
    let run = RUN.load(Ordering::Relaxed);
    let msg = format!("init panicked (run {run}): {info}");
    kmsg(&msg);
    // Next to the ring's segments, synced. The next run (or the next boot) reports it in the log,
    // and logship ships that.
    if let Some(dir) = super::ring::current_dir() {
        // kmsg has it too: a failed write changes nothing
        let _ = crate::util::durable::DurableFile::new(dir.join(format!("panic-{run}.txt")))
            .replace(msg.as_bytes());
    }
    // The next run starts new children and knows nothing of these, so they must go.
    for c in &CHILDREN {
        let pid = c.load(Ordering::Relaxed);
        if pid > 0 {
            let _ = super::sys::kill(pid, rustix::process::Signal::KILL); // gone already: fine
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
    // the re-exec did not happen: PID 1 ends here, it never unwinds
    std::process::abort();
}

#[cfg(test)]
mod tests {
    /// ARCH27 C15: init's hook replaces the one `main` put first, so it asks the guard's question
    /// itself before it records, kills and re-executes anything.
    #[test]
    fn c15_inits_hook_leaves_a_guarded_request_to_its_guard_before_anything_else() {
        let src = include_str!("panic.rs");
        let body = src
            .split("fn on_panic(")
            .nth(1)
            .and_then(|b| b.split("\n}\n").next())
            .unwrap();
        let ask = body
            .find("catch_for_guard(info)")
            .expect("on_panic asks the guard");
        for later in ["kmsg(", "kill(", "execv(", "abort()"] {
            let at = body
                .find(later)
                .unwrap_or_else(|| panic!("{later} in on_panic"));
            assert!(ask < at, "the guard is asked before {later}");
        }
    }
}
