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
    use super::*;
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Command, Stdio};
    use std::time::Duration;

    /// What the child of the hook test does: `guarded` or `loose`. The test runs in a process of its
    /// own, since the hook it installs re-executes or aborts the process on any other panic.
    const CHILD: &str = "AZLIN_INIT_PANIC_TEST_CHILD";
    /// The pid the child registers as s3d, for the hook to kill.
    const VICTIM: &str = "AZLIN_INIT_PANIC_TEST_VICTIM";

    /// The child half of [`b7_ts7_the_hook_leaves_a_guarded_request_to_its_guard_and_kills_the_children_for_any_other_panic`]:
    /// nothing unless [`CHILD`] says what to do.
    #[test]
    fn b7_ts7_hook_child() {
        let Ok(what) = std::env::var(CHILD) else {
            return;
        };
        let victim: u32 = std::env::var(VICTIM)
            .ok()
            .and_then(|v| v.parse().ok())
            .expect("the victim's pid");
        set_child(S3D, Some(victim));
        // the run after the last re-execution: the hook has nothing left to execute, so it ends
        // the process (the kernel then reboots the node)
        install(super::super::MAX_RUNS);
        match what.as_str() {
            "guarded" => {
                let got = crate::util::panics::guard_sync(|| {
                    if crate::util::panics::in_request() {
                        panic!("boom in a guarded request");
                    }
                    1
                });
                match got {
                    Err(p) => println!("survived: {}", p.0),
                    Ok(v) => println!("not caught: {v}"),
                }
                println!("after the guarded panic");
            }
            "loose" => {
                panic!("boom in init");
            }
            _ => {}
        }
    }

    /// ARCH27 C15, REVIEW28 B7-TS7: init's hook replaces the one `main` put first, so it asks the
    /// guard's question itself before it records, kills and ends anything. This was checked by
    /// reading the order of the calls in `fn on_panic` as text; it is checked by what the hook DOES
    /// now, in a process of its own: a guarded request's panic comes back as `Err` and the process
    /// goes on with s3d (a process standing in for it) left alone; any other panic kills s3d and
    /// ends the process with SIGABRT.
    #[test]
    fn b7_ts7_the_hook_leaves_a_guarded_request_to_its_guard_and_kills_the_children_for_any_other_panic(
    ) {
        let exe = std::env::current_exe().unwrap();
        let run = |what: &str| {
            let mut s3d = Command::new("/bin/sleep")
                .arg("60")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .spawn()
                .unwrap();
            let out = Command::new(&exe)
                .args([
                    "--exact",
                    "init::panic::tests::b7_ts7_hook_child",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env(CHILD, what)
                .env(VICTIM, s3d.id().to_string())
                .output()
                .unwrap();
            // the kill, if it was made, was made before the child ended; a dying process needs a moment
            let mut gone = false;
            for _ in 0..40 {
                if s3d.try_wait().unwrap().is_some() {
                    gone = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            let _ = s3d.kill();
            let _ = s3d.wait();
            (out, gone)
        };
        let (guarded, gone) = run("guarded");
        let out = String::from_utf8_lossy(&guarded.stdout);
        assert!(guarded.status.success(), "{:?}: {out}", guarded.status);
        assert!(
            out.contains("survived: ") && out.contains("boom in a guarded request"),
            "{out}"
        );
        assert!(out.contains("after the guarded panic"), "{out}");
        assert!(!gone, "a guarded request's panic killed s3d");
        let (loose, gone) = run("loose");
        let out = String::from_utf8_lossy(&loose.stdout);
        assert!(!loose.status.success(), "the process went on: {out}");
        assert_eq!(
            loose.status.signal(),
            Some(6),
            "SIGABRT: {:?}",
            loose.status
        );
        assert!(gone, "init's hook left s3d running");
    }
}
