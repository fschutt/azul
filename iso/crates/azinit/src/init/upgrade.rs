//! init's half of an upgrade. s3d downloads and checks a new release, leaves the kernel and its
//! signed checksums in `/run/azlin/next/`, and writes `ready`. init checks them again, copies the
//! kernel into the other ESP slot, records the promotion as pending, loads the kernel with
//! `kexec_file_load` and kexecs into it.
//!
//! After a boot from the pending slot, ten healthy minutes make that slot the cold-boot default
//! (`default_entry` in `limine.conf`). Until then, a cold boot after a watchdog reset or a panic
//! starts the old slot again. That is the rollback, and init reports it when the old slot comes up
//! with a promotion still pending. A release whose s3d keeps crashing is rolled back too
//! ([`crash_loop_rollback`]).

use std::path::{Path, PathBuf};
use std::time::Duration;

use rustix::mount::MountFlags;

use super::config::ESP_MOUNT;
use super::sys;
use azlin_proto::release::HandoverFloor;

use crate::s3d::upgrade::{cmdline_value, DOWNGRADE_FILE, KERNEL_MAX, NEXT_DIR};
use crate::util::safe_fs;
use crate::{initlog, initwarn};

/// The largest kernel init stages: the same limit s3d downloads up to.
const KERNEL_CAP: u64 = KERNEL_MAX as u64;
/// `ready` and `file` hold one short line: a version or a file name.
const SMALL_CAP: u64 = 256;

fn current_slot() -> String {
    cmdline_value("azlin.slot").unwrap_or_else(|| "a".into())
}

fn other_slot(slot: &str) -> &'static str {
    if slot == "a" {
        "b"
    } else {
        "a"
    }
}

/// init's release floor in the ESP: one line, the highest release this node promoted. The ESP is
/// init's alone (s3d cannot write it), so this is the floor that decides a hand-over.
const FLOOR_FILE: &str = "release-floor";

/// The floor in `esp`. No ESP (a direct kernel boot) or no file yet (the first boot): open. A file
/// that does not read, or holds no ordered version, is unreadable, which refuses every hand-over.
pub fn esp_floor(esp: Option<&Path>) -> HandoverFloor {
    let Some(esp) = esp else {
        return HandoverFloor::Open;
    };
    let p = esp.join(FLOOR_FILE);
    match safe_fs::read_regular_string(&p, SMALL_CAP) {
        Ok(t) => {
            let v = t.trim();
            if azlin_proto::release::version_key(v).is_some() {
                HandoverFloor::At(v.to_string())
            } else {
                HandoverFloor::Unreadable(format!(
                    "{}: {v:?} is not a release version",
                    p.display()
                ))
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => HandoverFloor::Open,
        Err(e) => HandoverFloor::Unreadable(format!("{}: {e}", p.display())),
    }
}

/// Records `version`, just promoted, as the floor: the highest release this node ran, or an
/// allowed downgrade, which init checked before it staged it.
fn record_floor(esp: &Path, version: &str) -> Result<(), String> {
    if azlin_proto::release::version_key(version).is_none() {
        return Ok(());
    }
    let _hold = ESP.hold().map_err(|e| format!("remount rw: {e}"))?;
    safe_fs::write_atomic(&esp.join(FLOOR_FILE), format!("{version}\n").as_bytes())
        .map_err(|e| e.to_string())
}

fn esp() -> Option<PathBuf> {
    let p = Path::new(ESP_MOUNT).join("azlin");
    p.is_dir().then_some(p)
}

/// Shares the ESP's read-write mount between its writers: the promotion thread, the main loop's
/// staging of a new kernel, and node.toml changes. The ESP is read-write while anyone holds it and
/// goes back to read-only, synced, when the last holder lets go. FAT has no journal, so keeping it
/// read-only otherwise protects it from a crash in the middle of a write. A read-only remount that
/// fails is logged and tried again at the next release.
pub struct EspRw {
    /// How many [`EspHold`]s are alive, and whether the ESP is mounted read-write now.
    state: std::sync::Mutex<(u32, bool)>,
    /// Remounts the ESP read-write (`true`) or read-only (`false`): [`remount`] for [`ESP`], a fake
    /// in the tests.
    remount: fn(bool) -> std::io::Result<()>,
}

/// A hold of the ESP read-write; dropping it lets go.
pub struct EspHold<'a> {
    /// The [`EspRw`] the hold is given back to on drop.
    owner: &'a EspRw,
}

impl EspRw {
    pub const fn new(remount: fn(bool) -> std::io::Result<()>) -> EspRw {
        EspRw {
            state: std::sync::Mutex::new((0, false)),
            remount,
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, (u32, bool)> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The ESP read-write until the hold is dropped (remounted read-write by the first holder).
    pub fn hold(&self) -> std::io::Result<EspHold<'_>> {
        let mut st = self.state();
        let (holders, rw) = *st;
        if holders == 0 && !rw {
            (self.remount)(true)?;
            st.1 = true;
        }
        st.0 = holders.saturating_add(1);
        Ok(EspHold { owner: self })
    }

    fn release(&self) {
        let mut st = self.state();
        st.0 = st.0.saturating_sub(1);
        if st.0 > 0 || !st.1 {
            return;
        }
        // The last holder left: sync what was written, then go read-only.
        sys::sync();
        match (self.remount)(false) {
            Ok(()) => st.1 = false,
            Err(e) => initwarn!("the ESP stays read-write (tried again at the next release): {e}"),
        }
    }
}

impl Drop for EspHold<'_> {
    fn drop(&mut self) {
        self.owner.release();
    }
}

/// The liveness probe reaches s3d's `/health` through this re-export; the client is in health.rs.
pub(crate) use super::health::http_status;

/// The ESP of this node (`/boot/esp`): hold it to write it.
pub static ESP: EspRw = EspRw::new(remount);

/// The mounted ESP read-write (`true`) or read-only again (`false`); only through [`ESP`].
fn remount(rw: bool) -> std::io::Result<()> {
    let flags = if rw {
        MountFlags::NOATIME
    } else {
        MountFlags::NOATIME | MountFlags::RDONLY
    };
    sys::remount(ESP_MOUNT, flags, "")
}

/// The version s3d handed over in `/run/azlin/next/ready`, if any. The directory is s3d's, so the
/// file is read through `safe_fs`, and anything but a small regular file is refused and answered
/// as a failure.
pub fn pending_handoff() -> Option<String> {
    let ready = Path::new(NEXT_DIR).join("ready");
    match safe_fs::read_regular_string(&ready, SMALL_CAP) {
        Ok(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            initwarn!("upgrade: {}: {e}; refused", ready.display());
            record_failure(&format!("{}: {e}", ready.display()));
            None
        }
    }
}

/// Reads and checks the kernel s3d handed over in `dir`, the same way s3d checked it, and decides
/// the version itself: not below `running` or `floor` without a release key's permission in
/// `downgrade.sig`, and never a version that cannot be ordered
/// (`azlin_proto::release::handover_allowed`). `SHA256SUMS` must be signed for `version` by one
/// of `keys` (the image's release keys), and it must list the file named in `file` with the
/// kernel's SHA-256. s3d runs as uid 1000 and faces the internet, so init does not kexec a
/// kernel on its word.
pub fn verify_handover(
    dir: &Path,
    version: &str,
    keys: &[String],
    running: &str,
    floor: &HandoverFloor,
    target: Option<&str>,
) -> Result<Vec<u8>, String> {
    // the version goes into the ESP's `pending` and into log lines: a plain token only
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-');
    if version.is_empty() || version.len() > 64 || !version.chars().all(plain) || version == ".." {
        return Err(format!("{version:?} is not a release version"));
    }
    let read = |name: &str, cap: u64| {
        let p = dir.join(name);
        safe_fs::read_regular(&p, cap).map_err(|e| format!("{}: {e}", p.display()))
    };
    let permission = match safe_fs::read_regular_string(&dir.join(DOWNGRADE_FILE), 4096) {
        Ok(p) => Some(p),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("{DOWNGRADE_FILE}: {e}")),
    };
    azlin_proto::release::handover_allowed(version, running, floor, permission.as_deref(), keys)?;
    let sums = read("SHA256SUMS", 1 << 20)?;
    let sig = String::from_utf8(read("SHA256SUMS.sig", 4096)?)
        .map_err(|_| "SHA256SUMS.sig is not text".to_string())?;
    let file = String::from_utf8(read("file", SMALL_CAP)?)
        .map_err(|_| "`file` is not text".to_string())?;
    let file = file.trim();
    azlin_proto::release::kernel_is_for(file, target)?;
    azlin_proto::release::verify_release(keys, version, &sums, &sig)
        .map_err(|e| format!("SHA256SUMS signature for {version}: {e}"))?;
    let listed = azlin_proto::release::parse_sums(&String::from_utf8_lossy(&sums))
        .into_iter()
        .find(|e| e.file == file)
        .ok_or_else(|| format!("{file} is not in the signed SHA256SUMS"))?;
    let kernel = read("kernel", KERNEL_CAP)?;
    let got = crate::util::sha256_hex(&kernel);
    if !azlin_proto::ct_eq(got.as_bytes(), listed.sha256.as_bytes()) {
        return Err(format!(
            "{file}: SHA-256 {got} is not the signed {}",
            listed.sha256
        ));
    }
    Ok(kernel)
}

/// Checks the hand-over ([`verify_handover`] with the image's release `keys`), copies the kernel
/// into the other slot, records the pending promotion and loads it for kexec.
pub fn stage_and_load(version: &str, keys: &[String]) -> Result<(), String> {
    // Read once, with a size cap. The bytes that are checked are the bytes that are staged and
    // loaded, whatever s3d does to its files afterwards.
    let esp = esp();
    let floor = esp_floor(esp.as_deref());
    if let HandoverFloor::Unreadable(why) = &floor {
        initwarn!("upgrade: the release floor does not read ({why}): hand-overs need a release key's downgrade permission");
    }
    let bytes = verify_handover(
        Path::new(NEXT_DIR),
        version,
        keys,
        azlin_proto::version(),
        &floor,
        crate::s3d::upgrade::image_target().as_deref(),
    )?;
    let cur = current_slot();
    let next = other_slot(&cur);
    if let Some(esp) = esp {
        let hold = ESP.hold().map_err(|e| format!("remount rw: {e}"))?;
        let slot_dir = esp.join(format!("slot-{next}"));
        let r = std::fs::create_dir_all(&slot_dir)
            .and_then(|_| safe_fs::write_atomic(&slot_dir.join("kernel"), &bytes))
            .and_then(|_| {
                safe_fs::write_atomic(
                    &esp.join("pending"),
                    format!("{next}\n{version}\n").as_bytes(),
                )
            });
        drop(hold);
        r.map_err(|e| format!("slot {next}: {e}"))?;
        initlog!("upgrade: {version} written to slot {next}, promotion pending");
    } else {
        initlog!("upgrade: no ESP (direct kernel boot); kexec without a slot");
    }
    let cmdline = crate::s3d::upgrade::kexec_cmdline(
        &std::fs::read_to_string("/proc/cmdline").unwrap_or_default(),
        next,
    );
    let c = std::ffi::CString::new(cmdline.clone()).map_err(|e| e.to_string())?;
    // kexec_file_load takes a file descriptor. Writing the checked bytes to a root-owned file
    // means s3d cannot swap the kernel between the check and the load.
    let staged = Path::new(super::RUN_DIR).join("kexec-kernel");
    safe_fs::write_atomic_mode(&staged, &bytes, 0o600)
        .map_err(|e| format!("{}: {e}", staged.display()))?;
    let f = safe_fs::open_regular(&staged).map_err(|e| format!("{}: {e}", staged.display()))?;
    use std::os::fd::AsFd;
    crate::util::sys_raw::kexec_file_load(f.as_fd(), &c)
        .map_err(|e| format!("kexec_file_load: {e}"))?;
    initlog!("upgrade: kernel {version} loaded for kexec ({cmdline})");
    Ok(())
}

/// What to do about a release whose s3d keeps crashing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rollback {
    /// Nothing to roll back to, or a rollback already happened lately: stay, and say why.
    Stay(String),
    /// The release came by kexec and is not promoted: the cold-boot default is still the old
    /// slot, a reboot is the rollback.
    Reboot,
    /// The release was promoted: make `slot` the default again, then reboot.
    SwitchTo(String),
}

/// A rollback is not repeated within this long (no ping-pong between two bad slots).
pub const ROLLBACK_QUIET_SECS: u64 = 86_400;

/// The rollback for a crash-looping s3d on slot `cur`: `pending` is the slot the ESP's `pending`
/// file names (a kexec'd release before its promotion), `other_bootable` whether the other slot
/// holds a kernel, `last_rollback_age` the seconds since the last rollback (none: never).
pub fn rollback_decision(
    pending: Option<&str>,
    cur: &str,
    other_bootable: bool,
    last_rollback_age: Option<u64>,
) -> Rollback {
    if let Some(age) = last_rollback_age.filter(|a| *a < ROLLBACK_QUIET_SECS) {
        return Rollback::Stay(format!(
            "rolled back {age} s ago already: staying on slot {cur} (no ping-pong between two bad \
             slots)"
        ));
    }
    if pending == Some(cur) {
        return Rollback::Reboot;
    }
    let other = other_slot(cur);
    if !other_bootable {
        return Rollback::Stay(format!(
            "slot {other} holds no kernel: nothing to roll back to"
        ));
    }
    Rollback::SwitchTo(other.to_string())
}

/// The ESP's record of the last rollback: `<unix secs> <from> <to>`.
const ROLLBACK_FILE: &str = "rollback";

/// Called when s3d crash-loops on this slot (`supervisor::CRASH_LOOP_STARTS` failed starts within
/// ten minutes). Decides with [`rollback_decision`] and returns how to go down, or None to stay;
/// the reason is logged. Without an ESP (a direct kernel boot) there is nothing to roll back to.
/// When the node goes down for a rollback, the boot status says `rollback:<release>`.
pub fn crash_loop_rollback(failures: usize) -> Option<sys::Power> {
    let esp = esp()?;
    let cur = current_slot();
    let pending = std::fs::read_to_string(esp.join("pending"))
        .ok()
        .and_then(|p| p.lines().next().map(|l| l.trim().to_string()));
    let other = other_slot(&cur);
    let other_bootable = esp.join(format!("slot-{other}")).join("kernel").is_file();
    let now = crate::util::now();
    let last_rollback_age = std::fs::read_to_string(esp.join(ROLLBACK_FILE))
        .ok()
        .and_then(|t| {
            t.split_whitespace()
                .next()
                .and_then(|n| n.parse::<i64>().ok())
        })
        .map(|at| now.saturating_sub(at).max(0) as u64);
    let decision = rollback_decision(pending.as_deref(), &cur, other_bootable, last_rollback_age);
    let record = |to: &str| -> Result<(), String> {
        let _hold = ESP.hold().map_err(|e| format!("remount rw: {e}"))?;
        safe_fs::write_atomic(
            &esp.join(ROLLBACK_FILE),
            format!("{now} {cur} {to}\n").as_bytes(),
        )
        .map_err(|e| e.to_string())
    };
    let release = azlin_proto::version();
    match decision {
        Rollback::Stay(why) => {
            initwarn!("upgrade: s3d failed {failures} starts on slot {cur}; no rollback: {why}");
            None
        }
        Rollback::Reboot => {
            initwarn!("upgrade: s3d failed {failures} starts on slot {cur} before its promotion: rebooting into the default slot {other}");
            if let Err(e) = record(other) {
                initwarn!("upgrade: recording the rollback: {e}");
            }
            super::status::set_upgrade(Some(format!("rollback:{release}")));
            Some(sys::Power::Reboot)
        }
        Rollback::SwitchTo(slot) => {
            initwarn!("upgrade: s3d failed {failures} starts on slot {cur}: slot {slot} becomes the default again, rebooting");
            match promote(&esp, &slot) {
                Ok(()) => {
                    if let Err(e) = record(&slot) {
                        initwarn!("upgrade: recording the rollback: {e}");
                    }
                    super::status::set_upgrade(Some(format!("rollback:{release}")));
                    Some(sys::Power::Reboot)
                }
                Err(e) => {
                    initwarn!("upgrade: making slot {slot} the default: {e}; staying");
                    None
                }
            }
        }
    }
}

/// Tells s3d the hand-over failed (`next/failed`, written without following anything s3d planted)
/// and takes `ready` away, so the loop does not try again until s3d hands over anew.
pub fn record_failure(why: &str) {
    let failed = Path::new(NEXT_DIR).join("failed");
    if let Err(e) = safe_fs::create_new(&failed, why.as_bytes()) {
        initwarn!("upgrade: {}: {e}", failed.display());
    }
    let ready = Path::new(NEXT_DIR).join("ready");
    match std::fs::remove_file(&ready) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => initwarn!("upgrade: {}: {e}", ready.display()),
    }
}

/// Runs once the boot is up, and handles a promotion the ESP has pending.
///
/// If it is for the slot we booted from, a thread promotes that slot once s3d has been healthy for
/// the soak time (`azlin.soak`, 600 s by default) and logship has shipped this boot's lines up to
/// then (it waits at most 30 minutes for that). If the old slot came up instead, the new release
/// did not make it: init reports the rollback and clears the pending promotion. Both show in the
/// boot status (`upgrade`).
pub fn after_boot() {
    let Some(esp) = esp() else { return };
    let pending = match std::fs::read_to_string(esp.join("pending")) {
        Ok(p) => p,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(e) => {
            initwarn!("upgrade: {}/pending: {e}", esp.display());
            return;
        }
    };
    let mut lines = pending.lines();
    let (slot, version) = (
        lines.next().unwrap_or("").trim().to_string(),
        lines.next().unwrap_or("").trim().to_string(),
    );
    let cur = current_slot();
    if slot != cur {
        initwarn!(
            "upgrade: booted slot {cur} while slot {slot} ({version}) was pending: the new release did not come up; staying on {cur}"
        );
        super::status::set_upgrade(Some(format!("rollback:{version}")));
        let removed = ESP
            .hold()
            .and_then(|_hold| std::fs::remove_file(esp.join("pending")));
        if let Err(e) = removed {
            initwarn!("upgrade: clearing the pending promotion: {e}");
        }
        return;
    }
    let soak = cmdline_value("azlin.soak")
        .and_then(|s| s.parse().ok())
        .unwrap_or(600u64);
    super::status::set_upgrade(Some(format!("pending:{version}")));
    initlog!("upgrade: slot {cur} ({version}) is pending promotion after {soak} s of health");
    // the thread owns its copy; the slot is named again below if the thread cannot start
    let slot = cur.clone();
    let spawned = std::thread::Builder::new()
        .name("promote".into())
        .spawn(move || {
            let cur = slot;
            let mut retry = Duration::from_secs(10);
            let mut logs_checked = false;
            loop {
                std::thread::sleep(retry);
                if super::health::healthy_for().is_none_or(|h| h < Duration::from_secs(soak)) {
                    continue;
                }
                // The new release's first-boot lines reach Turso before the slot counts as good.
                if !logs_checked {
                    logs_checked = true;
                    let upto = super::ring::counters().0;
                    if !super::ring::wait_shipped(upto, Duration::from_secs(30 * 60)) {
                        initwarn!(
                            "upgrade: logship did not confirm this boot's lines within 30 minutes; promoting slot {cur} anyway"
                        );
                    }
                }
                match promote(&esp, &cur) {
                    Ok(()) => {
                        initlog!("upgrade: slot {cur} ({version}) promoted to the default");
                        if let Err(e) = record_floor(&esp, &version) {
                            initwarn!("upgrade: recording {version} as the release floor: {e}");
                        }
                        super::status::set_upgrade(Some(format!("promoted:{version}")));
                        return;
                    }
                    Err(e) => {
                        // Tried again after 1 min, 2 min, ..., at most every hour.
                        retry = (retry.max(Duration::from_secs(30)) * 2)
                            .min(Duration::from_secs(3600));
                        initwarn!(
                            "upgrade: promoting slot {cur}: {e}; again in {} s",
                            retry.as_secs()
                        );
                    }
                }
            }
        });
    if let Err(e) = spawned {
        initwarn!("upgrade: no promotion thread ({e}): slot {cur} stays pending");
    }
}

/// Makes `slot` the cold-boot default in limine.conf and clears the pending promotion.
fn promote(esp: &Path, slot: &str) -> Result<(), String> {
    let conf = Path::new(ESP_MOUNT).join("boot/limine/limine.conf");
    let text = std::fs::read_to_string(&conf).map_err(|e| format!("{}: {e}", conf.display()))?;
    let entry = if slot == "a" { 1 } else { 2 };
    let new: String = text
        .lines()
        .map(|l| {
            if l.trim_start().starts_with("default_entry:") {
                format!("default_entry: {entry}")
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    let hold = ESP.hold().map_err(|e| format!("remount rw: {e}"))?;
    let r = safe_fs::write_atomic(&conf, new.as_bytes())
        .and_then(|_| std::fs::remove_file(esp.join("pending")));
    drop(hold);
    r.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    static CALLS: std::sync::Mutex<Vec<bool>> = std::sync::Mutex::new(Vec::new());
    static FAIL_RO: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    fn fake_remount(rw: bool) -> std::io::Result<()> {
        CALLS.lock().unwrap().push(rw);
        if !rw && FAIL_RO.load(std::sync::atomic::Ordering::SeqCst) > 0 {
            FAIL_RO.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            return Err(std::io::Error::from(rustix::io::Errno::BUSY));
        }
        Ok(())
    }

    static ESP_TEST: EspRw = EspRw::new(fake_remount);

    #[test]
    fn a_crash_looping_release_before_its_promotion_reboots_into_the_old_default() {
        assert_eq!(
            rollback_decision(Some("b"), "b", true, None),
            Rollback::Reboot
        );
    }

    #[test]
    fn a_crash_looping_promoted_release_makes_the_other_slot_the_default_again() {
        assert_eq!(
            rollback_decision(None, "b", true, None),
            Rollback::SwitchTo("a".into())
        );
        assert_eq!(
            rollback_decision(None, "a", true, Some(ROLLBACK_QUIET_SECS + 1)),
            Rollback::SwitchTo("b".into())
        );
    }

    #[test]
    fn no_rollback_without_a_kernel_in_the_other_slot_or_right_after_one() {
        assert!(matches!(
            rollback_decision(None, "b", false, None),
            Rollback::Stay(_)
        ));
        let Rollback::Stay(why) = rollback_decision(Some("b"), "b", true, Some(3600)) else {
            panic!("a second rollback within a day");
        };
        assert!(why.contains("rolled back"), "{why}");
    }

    #[test]
    fn the_esp_stays_read_write_while_anyone_writes_and_goes_read_only_after_the_last() {
        CALLS.lock().unwrap().clear();
        {
            let a = ESP_TEST.hold().unwrap();
            let b = ESP_TEST.hold().unwrap(); // The promotion, while a node.toml change writes.
            drop(a);
            assert_eq!(
                *CALLS.lock().unwrap(),
                vec![true],
                "read-only under a writer"
            );
            drop(b);
        }
        assert_eq!(*CALLS.lock().unwrap(), vec![true, false]);
        // A read-only remount that fails is tried again when the next holder leaves.
        CALLS.lock().unwrap().clear();
        FAIL_RO.store(1, std::sync::atomic::Ordering::SeqCst);
        drop(ESP_TEST.hold().unwrap());
        drop(ESP_TEST.hold().unwrap());
        assert_eq!(*CALLS.lock().unwrap(), vec![true, false, false]);
    }

    fn key() -> (ed25519_dalek::SigningKey, String) {
        let k = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
        let public = azlin_proto::b64(k.verifying_key().as_bytes());
        (k, public)
    }

    /// A hand-over as s3d leaves it: the kernel, SHA256SUMS, its signature and the file name.
    fn handover(dir: &Path, version: &str, kernel: &[u8], signer: &ed25519_dalek::SigningKey) {
        let file = "cloud-x86.bzImage".to_string();
        let sums = azlin_proto::release::format_sums(&[
            azlin_proto::release::SumEntry {
                sha256: crate::util::sha256_hex(kernel),
                file: file.clone(),
            },
            azlin_proto::release::SumEntry {
                sha256: crate::util::sha256_hex(b"other"),
                file: "azlin-other.kernel".into(),
            },
        ]);
        std::fs::write(dir.join("kernel"), kernel).unwrap();
        std::fs::write(dir.join("SHA256SUMS"), &sums).unwrap();
        let sig = azlin_proto::release::sign_release(signer, version, sums.as_bytes());
        std::fs::write(dir.join("SHA256SUMS.sig"), sig).unwrap();
        std::fs::write(dir.join("file"), &file).unwrap();
    }

    #[test]
    fn init_kexecs_only_a_kernel_the_release_key_signed_for_that_version() {
        let d = tempfile::tempdir().unwrap();
        let (k, public) = key();
        handover(d.path(), "v2.1.0", b"the kernel", &k);
        let keys = vec![public.clone()];
        assert_eq!(
            verify_handover(
                d.path(),
                "v2.1.0",
                &keys,
                "v1",
                &HandoverFloor::Open,
                Some("cloud-x86")
            )
            .as_deref(),
            Ok(&b"the kernel"[..])
        );
        // the kernel s3d leaves is not the one listed
        std::fs::write(d.path().join("kernel"), b"another kernel").unwrap();
        assert!(verify_handover(
            d.path(),
            "v2.1.0",
            &keys,
            "v1",
            &HandoverFloor::Open,
            Some("cloud-x86")
        )
        .is_err());
        // signed for another version
        handover(d.path(), "v2.0.9", b"the kernel", &k);
        assert!(verify_handover(
            d.path(),
            "v2.1.0",
            &keys,
            "v1",
            &HandoverFloor::Open,
            Some("cloud-x86")
        )
        .is_err());
        // a key the image does not trust
        let other = ed25519_dalek::SigningKey::from_bytes(&[8; 32]);
        handover(d.path(), "v2.1.0", b"the kernel", &other);
        assert!(verify_handover(
            d.path(),
            "v2.1.0",
            &keys,
            "v1",
            &HandoverFloor::Open,
            Some("cloud-x86")
        )
        .is_err());
        // no trusted key at all
        handover(d.path(), "v2.1.0", b"the kernel", &k);
        assert!(verify_handover(
            d.path(),
            "v2.1.0",
            &[],
            "v1",
            &HandoverFloor::Open,
            Some("cloud-x86")
        )
        .is_err());
        // a file name SHA256SUMS does not list
        std::fs::write(d.path().join("file"), "azlin-unlisted.kernel").unwrap();
        assert!(verify_handover(
            d.path(),
            "v2.1.0",
            &keys,
            "v1",
            &HandoverFloor::Open,
            Some("cloud-x86")
        )
        .is_err());
    }

    /// s3d is the half that asks; init has the last word on which version runs. A validly signed
    /// older release is refused against what runs and against the ESP floor, unless the release
    /// key's permission for that version is handed over with it.
    #[test]
    fn init_refuses_a_validly_signed_older_release_without_a_downgrade_permission() {
        let d = tempfile::tempdir().unwrap();
        let (k, public) = key();
        let keys = vec![public];
        handover(d.path(), "v2.0.9", b"the old kernel", &k);
        let open = HandoverFloor::Open;
        let why = verify_handover(
            d.path(),
            "v2.0.9",
            &keys,
            "v2.1.0",
            &open,
            Some("cloud-x86"),
        )
        .unwrap_err();
        assert!(why.contains("below"), "{why}");
        let floor = HandoverFloor::At("v2.1.0".into());
        assert!(verify_handover(
            d.path(),
            "v2.0.9",
            &keys,
            "v2.0.0",
            &floor,
            Some("cloud-x86")
        )
        .is_err());
        std::fs::write(
            d.path().join(DOWNGRADE_FILE),
            azlin_proto::release::sign_downgrade(&k, "v2.0.9"),
        )
        .unwrap();
        assert_eq!(
            verify_handover(
                d.path(),
                "v2.0.9",
                &keys,
                "v2.1.0",
                &floor,
                Some("cloud-x86")
            )
            .as_deref(),
            Ok(&b"the old kernel"[..])
        );
        // a label the floor cannot order, even signed
        handover(d.path(), "v-chaos-3", b"k", &k);
        assert!(verify_handover(
            d.path(),
            "v-chaos-3",
            &keys,
            "v2.1.0",
            &open,
            Some("cloud-x86")
        )
        .is_err());
    }

    #[test]
    fn the_esp_floor_is_open_only_when_no_file_was_ever_written() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(esp_floor(None), HandoverFloor::Open);
        assert_eq!(esp_floor(Some(d.path())), HandoverFloor::Open);
        std::fs::write(d.path().join(FLOOR_FILE), "v2.1\n").unwrap();
        assert_eq!(esp_floor(Some(d.path())), HandoverFloor::At("v2.1".into()));
        std::fs::write(d.path().join(FLOOR_FILE), "\u{0}garbage").unwrap();
        assert!(matches!(
            esp_floor(Some(d.path())),
            HandoverFloor::Unreadable(_)
        ));
    }

    #[test]
    fn a_handover_without_its_evidence_or_with_a_strange_version_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let (k, public) = key();
        let keys = vec![public];
        handover(d.path(), "v3", b"k", &k);
        std::fs::remove_file(d.path().join("SHA256SUMS.sig")).unwrap();
        assert!(verify_handover(
            d.path(),
            "v3",
            &keys,
            "v1",
            &HandoverFloor::Open,
            Some("cloud-x86")
        )
        .is_err());
        handover(d.path(), "v3", b"k", &k);
        std::fs::remove_file(d.path().join("SHA256SUMS")).unwrap();
        assert!(verify_handover(
            d.path(),
            "v3",
            &keys,
            "v1",
            &HandoverFloor::Open,
            Some("cloud-x86")
        )
        .is_err());
        for bad in ["v3\nslot b", "", "../v3", "v3 x"] {
            handover(d.path(), bad, b"k", &k);
            assert!(
                verify_handover(
                    d.path(),
                    bad,
                    &keys,
                    "v1",
                    &HandoverFloor::Open,
                    Some("cloud-x86")
                )
                .is_err(),
                "{bad:?}"
            );
        }
    }
}
