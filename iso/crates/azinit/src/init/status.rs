//! The boot status (`node_boot`, REVIEW-INIT-2026-10.md I6): how far this boot got, which release
//! and slot it runs, the upgrade state, the newest warning. init sets it; the ring's writer puts
//! it next to the segments as `boot.json` whenever it changed (and every 10 s for the counters);
//! `azinit logship` upserts it into Turso.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// The kernel started init.
pub const KERNEL: &str = "kernel";
/// The network is configured.
pub const NET: &str = "net";
/// The clock is set (or SNTP is off).
pub const TIME: &str = "time";
/// The data disks are mounted (or none were found).
pub const DISKS: &str = "disks";
/// s3d was started.
pub const S3D_STARTED: &str = "s3d-started";
/// s3d answers /health.
pub const SERVING: &str = "serving";
/// A shutdown, a restart or a kexec is under way.
pub const STOPPING: &str = "stopping";

#[derive(Debug, Clone)]
struct Status {
    node_id: Option<u64>,
    boot: String,
    started_at: i64,
    phase: &'static str,
    release: String,
    slot: Option<String>,
    upgrade: Option<String>,
    last_error: Option<String>,
    clock_ok: bool,
}

static STATUS: Mutex<Option<Status>> = Mutex::new(None);
static DIRTY: AtomicBool = AtomicBool::new(false);

fn update(f: impl FnOnce(&mut Status)) {
    let mut g = STATUS.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(s) = g.as_mut() {
        f(s);
        DIRTY.store(true, Ordering::Relaxed);
    }
}

fn read<T>(f: impl FnOnce(&Status) -> T) -> Option<T> {
    let g = STATUS.lock().unwrap_or_else(|p| p.into_inner());
    g.as_ref().map(f)
}

/// The status of boot `boot` (the boot key), from the slot it booted.
pub fn init(boot: &str, slot: Option<String>) {
    let mut g = STATUS.lock().unwrap_or_else(|p| p.into_inner());
    *g = Some(Status {
        node_id: None,
        boot: boot.to_string(),
        started_at: crate::util::now(),
        phase: KERNEL,
        release: azlin_proto::version().to_string(),
        slot,
        upgrade: None,
        last_error: None,
        clock_ok: false,
    });
    DIRTY.store(true, Ordering::Relaxed);
}

pub fn set_phase(phase: &'static str) {
    update(|s| s.phase = phase);
}

pub fn phase() -> &'static str {
    read(|s| s.phase).unwrap_or(KERNEL)
}

pub fn set_node(id: u64) {
    update(|s| s.node_id = Some(id));
}

/// `None`, or `pending:<v>`, `handover:<v>`, `rollback:<v>`, `promoted:<v>`.
pub fn set_upgrade(upgrade: Option<String>) {
    update(|s| s.upgrade = upgrade);
}

pub fn upgrade() -> Option<String> {
    read(|s| s.upgrade.clone()).flatten()
}

pub fn set_clock_ok() {
    update(|s| s.clock_ok = true);
}

/// The newest warning of init (scrubbed already), at most 500 characters.
pub fn note_error(msg: &str) {
    let short: String = msg.chars().take(500).collect();
    update(|s| s.last_error = Some(short));
}

/// Whether the status changed since the last call.
pub fn take_dirty() -> bool {
    DIRTY.swap(false, Ordering::Relaxed)
}

/// `boot.json`: the status with the ring's counters.
pub fn json(lines: u64, dropped: u64) -> Option<String> {
    read(|s| {
        serde_json::json!({
            "node_id": s.node_id,
            "boot_id": s.boot,
            "started_at": s.started_at,
            "updated_at": crate::util::now(),
            "phase": s.phase,
            "release": s.release,
            "slot": s.slot,
            "upgrade": s.upgrade,
            "last_error": s.last_error,
            "clock_ok": s.clock_ok,
            "lines": lines,
            "dropped": dropped,
        })
        .to_string()
    })
}
