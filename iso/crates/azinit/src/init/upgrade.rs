//! The init half of an upgrade (§7.6, §7.7 rule 6, M7). s3d leaves the verified kernel and the version
//! in `/run/azlin/next/` and touches `ready`; init copies the kernel into the other ESP slot, records the
//! pending promotion, loads the kernel with `kexec_file_load` and kexecs into it. After a boot from the
//! pending slot, ten healthy minutes make that slot the cold-boot default (`default_entry` in
//! `limine.conf`); a boot from the old slot while a promotion is pending means the watchdog or a panic
//! threw the new release out, and init says so.

#![allow(unsafe_code)]

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::config::ESP_MOUNT;
use super::sys;
use crate::{initlog, initwarn};

pub const NEXT_DIR: &str = "/run/azlin/next";
const KEXEC_FILE_NO_INITRAMFS: libc::c_ulong = 0x4;

pub fn cmdline_value(key: &str) -> Option<String> {
    let text = std::fs::read_to_string("/proc/cmdline").ok()?;
    text.split_whitespace()
        .find_map(|kv| kv.strip_prefix(&format!("{key}=")).map(String::from))
}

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

/// The mounted ESP read-write (`true`) or read-only again (`false`).
pub(crate) fn remount(rw: bool) -> std::io::Result<()> {
    let flags = libc::MS_REMOUNT | libc::MS_NOATIME | if rw { 0 } else { libc::MS_RDONLY };
    sys::mount("", ESP_MOUNT, "", flags, "")
}

/// A handed-over release is waiting in `/run/azlin/next/ready`.
pub fn pending_handoff() -> Option<String> {
    std::fs::read_to_string(Path::new(NEXT_DIR).join("ready"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("new");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

/// Copies the kernel into the other slot, records the pending promotion and loads it for kexec.
pub fn stage_and_load(version: &str) -> Result<(), String> {
    let kernel = Path::new(NEXT_DIR).join("kernel");
    let bytes = std::fs::read(&kernel).map_err(|e| format!("{}: {e}", kernel.display()))?;
    let cur = current_slot();
    let next = other_slot(&cur);
    if let Some(esp) = esp() {
        remount(true).map_err(|e| format!("remount rw: {e}"))?;
        let slot_dir = esp.join(format!("slot-{next}"));
        let r = std::fs::create_dir_all(&slot_dir)
            .and_then(|_| write_atomic(&slot_dir.join("kernel"), &bytes))
            .and_then(|_| {
                write_atomic(
                    &esp.join("pending"),
                    format!("{next}\n{version}\n").as_bytes(),
                )
            });
        sys::sync();
        let _ = remount(false);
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
    let f = std::fs::File::open(&kernel).map_err(|e| e.to_string())?;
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

/// What a crash-looping release does (AZINITREVIEW gap 9).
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
    let _ = (pending, cur, other_bootable, last_rollback_age);
    Rollback::Stay("not built yet".into())
}

pub fn record_failure(why: &str) {
    let _ = std::fs::write(Path::new(NEXT_DIR).join("failed"), why);
    let _ = std::fs::remove_file(Path::new(NEXT_DIR).join("ready"));
}

fn health_ok(admin_port: u16) -> bool {
    let addr = format!("127.0.0.1:{admin_port}");
    let Ok(mut s) = std::net::TcpStream::connect_timeout(
        &match addr.parse() {
            Ok(a) => a,
            Err(_) => return false,
        },
        Duration::from_secs(3),
    ) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    if s.write_all(b"GET /health HTTP/1.0\r\nHost: localhost\r\n\r\n")
        .is_err()
    {
        return false;
    }
    let mut buf = Vec::new();
    let _ = s.read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).starts_with("HTTP/1.1 200")
        || String::from_utf8_lossy(&buf).starts_with("HTTP/1.0 200")
}

/// After boot: promote the slot we booted from once it has served healthily for the soak time, or
/// report a rollback when the old slot came up with a promotion still pending.
pub fn after_boot(admin_port: u16) {
    let Some(esp) = esp() else { return };
    let Ok(pending) = std::fs::read_to_string(esp.join("pending")) else {
        return;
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
        if remount(true).is_ok() {
            let _ = std::fs::remove_file(esp.join("pending"));
            sys::sync();
            let _ = remount(false);
        }
        return;
    }
    let soak = cmdline_value("azlin.soak")
        .and_then(|s| s.parse().ok())
        .unwrap_or(600u64);
    initlog!("upgrade: slot {cur} ({version}) is pending promotion after {soak} s of health");
    std::thread::Builder::new()
        .name("promote".into())
        .spawn(move || {
            let mut healthy_since: Option<std::time::Instant> = None;
            loop {
                std::thread::sleep(Duration::from_secs(10));
                if !health_ok(admin_port) {
                    healthy_since = None;
                    continue;
                }
                let since = *healthy_since.get_or_insert_with(std::time::Instant::now);
                if since.elapsed() < Duration::from_secs(soak) {
                    continue;
                }
                match promote(&esp, &cur) {
                    Ok(()) => initlog!("upgrade: slot {cur} ({version}) promoted to the default"),
                    Err(e) => initwarn!("upgrade: promoting slot {cur}: {e}"),
                }
                return;
            }
        })
        .ok();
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
    remount(true).map_err(|e| format!("remount rw: {e}"))?;
    let r =
        write_atomic(&conf, new.as_bytes()).and_then(|_| std::fs::remove_file(esp.join("pending")));
    sys::sync();
    let _ = remount(false);
    r.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
