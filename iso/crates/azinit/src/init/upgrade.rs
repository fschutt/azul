//! The init half of an upgrade (§7.6, §7.7 rule 6, M7). s3d leaves the verified kernel and the version
//! in `/run/azlin/next/` and touches `ready`; init copies the kernel into the other ESP slot, records the
//! pending promotion, loads the kernel with `kexec_file_load` and kexecs into it. After a boot from the
//! pending slot, ten healthy minutes make that slot the cold-boot default (`default_entry` in
//! `limine.conf`); a boot from the old slot while a promotion is pending means the watchdog or a panic
//! threw the new release out, and init says so.

#![allow(unsafe_code)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::config::ESP_MOUNT;
use super::sys;
use crate::s3d::upgrade::{cmdline_value, NEXT_DIR};
use crate::util::safe_fs;
use crate::{initlog, initwarn};

const KEXEC_FILE_NO_INITRAMFS: libc::c_ulong = 0x4;
/// The largest kernel init stages (the images are under 16 MiB, kernel/README).
const KERNEL_CAP: u64 = 64 << 20;
/// `ready` and `version` hold a version string.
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

fn esp() -> Option<PathBuf> {
    let p = Path::new(ESP_MOUNT).join("azlin");
    p.is_dir().then_some(p)
}

/// Who has the ESP read-write: the promotion thread, the main loop's staging and node.toml changes
/// (REVIEW-INIT I12). The ESP is read-write while any holder has it and goes back read-only (synced)
/// when the last one leaves; a read-only remount that fails is logged and tried again at the next
/// release.
pub struct EspRw {
    state: std::sync::Mutex<(u32, bool)>,
    remount: fn(bool) -> std::io::Result<()>,
}

/// A hold of the ESP read-write; dropping it lets go.
pub struct EspHold<'a> {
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
        // the last holder: what was written goes to the disk, then read-only (FAT has no journal)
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

/// The ESP of this node (`/boot/esp`): hold it to write it.
pub static ESP: EspRw = EspRw::new(remount);

/// The mounted ESP read-write (`true`) or read-only again (`false`); only through [`ESP`].
fn remount(rw: bool) -> std::io::Result<()> {
    let flags = libc::MS_REMOUNT | libc::MS_NOATIME | if rw { 0 } else { libc::MS_RDONLY };
    sys::mount("", ESP_MOUNT, "", flags, "")
}

/// A handed-over release is waiting in `/run/azlin/next/ready` (s3d's directory: read through
/// `safe_fs`; anything but a small regular file there is refused and answered as a failure).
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

/// The kernel of a hand-over in `dir` (s3d's `next/`), checked the way s3d checked it before it
/// handed over (I3): `SHA256SUMS` signed for `version` by one of `keys` (the image's release keys),
/// the kernel file `file` names listed in it with these bytes' SHA-256. s3d runs as uid 1000 and
/// faces the internet; init does not kexec on its word.
pub fn verify_handover(dir: &Path, version: &str, keys: &[String]) -> Result<Vec<u8>, String> {
    // the version goes into the ESP's `pending` and into log lines: a plain token only
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-');
    if version.is_empty() || version.len() > 64 || !version.chars().all(plain) || version == ".." {
        return Err(format!("{version:?} is not a release version"));
    }
    let read = |name: &str, cap: u64| {
        let p = dir.join(name);
        safe_fs::read_regular(&p, cap).map_err(|e| format!("{}: {e}", p.display()))
    };
    let sums = read("SHA256SUMS", 1 << 20)?;
    let sig = String::from_utf8(read("SHA256SUMS.sig", 4096)?)
        .map_err(|_| "SHA256SUMS.sig is not text".to_string())?;
    let file = String::from_utf8(read("file", SMALL_CAP)?)
        .map_err(|_| "`file` is not text".to_string())?;
    let file = file.trim();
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
    // read once, bounded: what is verified, staged and loaded are these bytes, whatever s3d does
    // to its files afterwards
    let bytes = verify_handover(Path::new(NEXT_DIR), version, keys)?;
    let cur = current_slot();
    let next = other_slot(&cur);
    if let Some(esp) = esp() {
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
    let cmdline = std::fs::read_to_string("/proc/cmdline")
        .unwrap_or_default()
        .split_whitespace()
        .filter(|kv| !kv.starts_with("azlin.slot="))
        .chain(std::iter::once(""))
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string()
        + &format!(" azlin.slot={next}");
    let c = std::ffi::CString::new(cmdline.clone()).map_err(|e| e.to_string())?;
    // kexec_file_load reads a file: the bytes above, in a file of root's
    let staged = Path::new(super::RUN_DIR).join("kexec-kernel");
    safe_fs::write_atomic_mode(&staged, &bytes, 0o600)
        .map_err(|e| format!("{}: {e}", staged.display()))?;
    let f = safe_fs::open_regular(&staged).map_err(|e| format!("{}: {e}", staged.display()))?;
    use std::os::unix::io::AsRawFd;
    let rc = unsafe {
        libc::syscall(
            SYS_KEXEC_FILE_LOAD,
            f.as_raw_fd() as libc::c_long,
            -1 as libc::c_long,
            (cmdline.len() + 1) as libc::c_ulong,
            c.as_ptr(),
            KEXEC_FILE_NO_INITRAMFS,
        )
    };
    if rc == -1 {
        return Err(format!(
            "kexec_file_load: {}",
            std::io::Error::last_os_error()
        ));
    }
    initlog!("upgrade: kernel {version} loaded for kexec ({cmdline})");
    Ok(())
}

/// `kexec_file_load(2)`. libc's aarch64 musl table stops short of it (its gnu table has it): the
/// number is the kernel's generic one there, 294.
#[cfg(target_arch = "aarch64")]
const SYS_KEXEC_FILE_LOAD: libc::c_long = 294;
#[cfg(not(target_arch = "aarch64"))]
const SYS_KEXEC_FILE_LOAD: libc::c_long = libc::SYS_kexec_file_load;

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

/// After boot: promote the slot we booted from once it has served healthily for the soak time and
/// logship has this boot's lines up to then (I6), or report a rollback when the old slot came up
/// with a promotion still pending. Both go into the boot status (`upgrade`).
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
    let spawned = std::thread::Builder::new()
        .name("promote".into())
        .spawn(move || {
            let mut retry = Duration::from_secs(10);
            let mut logs_checked = false;
            loop {
                std::thread::sleep(retry);
                if super::health::healthy_for().is_none_or(|h| h < Duration::from_secs(soak)) {
                    continue;
                }
                // the new release's first-boot lines reach Turso before the slot counts as good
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
                        super::status::set_upgrade(Some(format!("promoted:{version}")));
                        return;
                    }
                    Err(e) => {
                        // tried again: 1 min, 2 min, ... at most every hour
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
            return Err(std::io::Error::from_raw_os_error(libc::EBUSY));
        }
        Ok(())
    }

    static ESP_TEST: EspRw = EspRw::new(fake_remount);

    #[test]
    fn the_esp_stays_read_write_while_anyone_writes_and_goes_read_only_after_the_last() {
        CALLS.lock().unwrap().clear();
        {
            let a = ESP_TEST.hold().unwrap();
            let b = ESP_TEST.hold().unwrap(); // the promotion while a node.toml change writes
            drop(a);
            assert_eq!(
                *CALLS.lock().unwrap(),
                vec![true],
                "read-only under a writer"
            );
            drop(b);
        }
        assert_eq!(*CALLS.lock().unwrap(), vec![true, false]);
        // a read-only remount that fails is tried again when the next holder leaves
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
        let file = format!("azlin-{version}-cloud-x86.kernel");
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
            verify_handover(d.path(), "v2.1.0", &keys).as_deref(),
            Ok(&b"the kernel"[..])
        );
        // the kernel s3d leaves is not the one listed
        std::fs::write(d.path().join("kernel"), b"another kernel").unwrap();
        assert!(verify_handover(d.path(), "v2.1.0", &keys).is_err());
        // signed for another version
        handover(d.path(), "v2.0.9", b"the kernel", &k);
        assert!(verify_handover(d.path(), "v2.1.0", &keys).is_err());
        // a key the image does not trust
        let other = ed25519_dalek::SigningKey::from_bytes(&[8; 32]);
        handover(d.path(), "v2.1.0", b"the kernel", &other);
        assert!(verify_handover(d.path(), "v2.1.0", &keys).is_err());
        // no trusted key at all
        handover(d.path(), "v2.1.0", b"the kernel", &k);
        assert!(verify_handover(d.path(), "v2.1.0", &[]).is_err());
        // a file name SHA256SUMS does not list
        std::fs::write(d.path().join("file"), "azlin-unlisted.kernel").unwrap();
        assert!(verify_handover(d.path(), "v2.1.0", &keys).is_err());
    }

    #[test]
    fn a_handover_without_its_evidence_or_with_a_strange_version_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let (k, public) = key();
        let keys = vec![public];
        handover(d.path(), "v3", b"k", &k);
        std::fs::remove_file(d.path().join("SHA256SUMS.sig")).unwrap();
        assert!(verify_handover(d.path(), "v3", &keys).is_err());
        handover(d.path(), "v3", b"k", &k);
        std::fs::remove_file(d.path().join("SHA256SUMS")).unwrap();
        assert!(verify_handover(d.path(), "v3", &keys).is_err());
        for bad in ["v3\nslot b", "", "../v3", "v3 x"] {
            handover(d.path(), bad, b"k", &k);
            assert!(verify_handover(d.path(), bad, &keys).is_err(), "{bad:?}");
        }
    }
}
