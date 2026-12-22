//! The boot status: how far this boot got, which release and slot it runs, the upgrade state and
//! the newest warning. init updates it as the boot goes on. The ring's writer stores it next to the
//! log segments as `boot.json` whenever it changes (and every 10 s for the line counters), and
//! `azinit logship` copies it into Turso's `node_boot` table. That way one can see how far a node
//! got, even when it never came up.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// The kernel started init.
pub const KERNEL: &str = "kernel";
/// init has no node.toml yet and looks for it on every disk and at the metadata service; it gives the
/// boot up with a reboot an hour in ([`crate::contract::exit::CONFIG_WAIT_DEADLINE`], X-NODE-INIT-AWAIT-1).
pub const CONFIG: &str = "waiting-for-node-toml";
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

/// The status of this run of init. Every field goes into `boot.json` ([`json`]).
#[derive(Debug, Clone)]
struct Status {
    /// From node.toml, once it is read ([`set_node`]). None before that.
    node_id: Option<u64>,
    /// The boot key: the kernel's boot id, plus `.<run>` after init re-executed itself. It names
    /// the boot's row in Turso.
    boot: String,
    /// Unix seconds when this run of init started.
    started_at: i64,
    /// One of the phases above. The health poller moves it between [`S3D_STARTED`] and
    /// [`SERVING`].
    phase: &'static str,
    /// This binary's version.
    release: String,
    /// The boot slot from the kernel command line (`azlin.slot`). None when it is not set.
    slot: Option<String>,
    /// The upgrade state ([`set_upgrade`]). None when there was no upgrade in this boot.
    upgrade: Option<String>,
    /// The upgrade's bookkeeping could not read whether this boot's release is pending
    /// ([`set_pending_unknown`]): the node counts as pending until it can.
    pending_unknown: bool,
    /// init's newest warning, scrubbed, at most 500 characters.
    last_error: Option<String>,
    /// Whether the clock was set: SNTP answered, or SNTP is off.
    clock_ok: bool,
}

/// None until [`init`] runs.
static STATUS: Mutex<Option<Status>> = Mutex::new(None);
/// Set by every change and cleared by [`take_dirty`], so the ring's writer knows when to rewrite
/// `boot.json`.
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

/// Starts the status for boot key `boot`, booted from `slot`.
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
        pending_unknown: false,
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

/// Whether `upgrade` ([`set_upgrade`]'s state) says this boot's release is pending its promotion: the
/// cold-boot default is still the release before it, and init reboots into that one when this one
/// fails. Read with the one owner of the marks, [`azlin_proto::upgrade_mark::UpgradeMark`] (the
/// watcher reads them with it too); s3d is told through `admin_doc::UpgradeStatus` in init's network
/// status (X-DELTA-NODE2-4).
pub fn upgrade_is_pending(upgrade: Option<&str>) -> bool {
    use azlin_proto::upgrade_mark::UpgradeMark;
    matches!(
        upgrade.and_then(UpgradeMark::parse),
        Some(UpgradeMark::Pending(_))
    )
}

/// Whether the node tells its Raft group it is pending: the state says this boot's release is pending
/// its promotion ([`upgrade_is_pending`]), or the bookkeeping could not read whether it is
/// (`unknown`, [`set_pending_unknown`]): the safe side, which keeps entries of a newer format out of a
/// log the release before it may have to read again (X-DELTA-NODE3-5).
pub fn is_pending(upgrade: Option<&str>, unknown: bool) -> bool {
    unknown || upgrade_is_pending(upgrade)
}

/// Whether this boot's release is pending its promotion ([`is_pending`] of the state now).
/// Before [`init`] has started the state there is no upgrade to be in (`set_upgrade` needs it).
pub fn pending() -> bool {
    read(|s| is_pending(s.upgrade.as_deref(), s.pending_unknown)).unwrap_or(false)
}

/// The upgrade's bookkeeping could not read whether this boot's release is pending
/// ([`crate::contract::exit::Bookkeeping::Unknown`]) or now can ([`crate::contract::exit::Upgrade::unknown`]
/// is false again): the node counts as pending until it knows.
pub fn set_pending_unknown(unknown: bool) {
    update(|s| s.pending_unknown = unknown);
}

/// Sets the upgrade state. `pending:<v>`: release `v` booted and waits for its promotion.
/// `handover:<v>`: `v` is staged and init is about to kexec into it. `rollback:<v>`: `v` was
/// thrown out. `promoted:<v>`: `v` is the cold-boot default now.
pub fn set_upgrade(upgrade: Option<String>) {
    update(|s| s.upgrade = upgrade);
}

pub fn set_clock_ok() {
    update(|s| s.clock_ok = true);
}

/// Whether the clock was set in this boot (SNTP answered, or SNTP is off).
pub fn clock_ok() -> bool {
    read(|s| s.clock_ok).unwrap_or(false)
}

/// Records init's newest warning (scrubbed already), cut to 500 characters.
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

#[cfg(test)]
mod tests {
    use super::*;

    /// X-DELTA-NODE2-4: the states [`set_upgrade`] documents, read as "pending or not": only
    /// `pending:<v>` is; a promoted, rolled-back or handed-over release, and no upgrade, are not.
    #[test]
    fn x_delta_node2_4_only_the_pending_state_is_pending() {
        assert!(upgrade_is_pending(Some("pending:3.0.0")));
        for other in ["promoted:3.0.0", "rollback:3.0.0", "handover:3.0.0", ""] {
            assert!(!upgrade_is_pending(Some(other)), "{other:?}");
        }
        assert!(!upgrade_is_pending(None));
        // the marks as the one owner writes them (`UpgradeMark`'s text), the pending one only
        use azlin_proto::upgrade_mark::UpgradeMark;
        assert!(upgrade_is_pending(Some(
            &UpgradeMark::Pending("1.0.0".into()).to_string()
        )));
        assert!(!upgrade_is_pending(Some(
            &UpgradeMark::Promoted("1.0.0".into()).to_string()
        )));
    }

    /// X-DELTA-NODE3-5: the word the node tells its group counts a bookkeeping that could not read the
    /// ESP's `pending` file as pending (the state's mark was never set: nothing was found), and the
    /// states that are not pending stay not pending when the bookkeeping did read.
    #[test]
    fn x_delta_node3_5_an_unknown_bookkeeping_counts_as_pending() {
        assert!(
            is_pending(None, true),
            "an unreadable pending file told protocol 7"
        );
        assert!(is_pending(Some("promoted:3.0.0"), true));
        assert!(is_pending(Some("pending:3.0.0"), false));
        assert!(!is_pending(None, false));
        for other in ["promoted:3.0.0", "rollback:3.0.0", "handover:3.0.0", ""] {
            assert!(!is_pending(Some(other), false), "{other:?}");
        }
    }
}
